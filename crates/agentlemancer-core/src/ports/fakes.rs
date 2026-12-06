//! Scripted test adapters for the two OS-facing ports (`Mux`, `ProcessInspector`) and for
//! `LedgerReader`, shared by every downstream crate's tests. Behind the `fakes` feature, so
//! nothing here can be reached from a production build.
//!
//! Why the two OS-facing ports get fakes (ARCHITECTURE.md "Dependency strategy"): there is no
//! local substitute for a running `WezTerm` or for the OS process table, and tests must never
//! touch either. [`FakeLedgerReader`] scripts read outcomes per Session and can hold a read in
//! flight, so a ledger lane's tests (`ADR-0049`) can change the world mid-read. Everything else is
//! locally substituted with the real thing — temp data dirs, temp `git` repositories, temp
//! fixture stores inside each `HarnessAdapter` — because a temp directory exercises
//! more real behavior than a mock does.
//!
//! The scripting model of [`FakeMux`] and [`FakeProcessTable`], deliberately two crisp
//! mechanisms rather than one clever queue:
//!
//! - A **standing answer** that every call returns until it is changed. Most tests describe
//!   one steady world and then advance ticks over it.
//! - A **one-shot failure** consumed by the next matching call, after which the standing
//!   answer resumes. This is what a transient port failure actually looks like, and it keeps
//!   a scripted error honest: an error cannot be handed out twice, because it wraps an
//!   `io::Error`, which is not `Clone`.
//!
//! One mechanism beyond those two, for one port method: [`FakeMux::block_next_read_preview`]
//! parks the next `read_preview` until the test fires or drops the [`ReadRelease`] it was handed,
//! which is how a test holds a preview read *in flight* without a sleep.
//!
//! Both take `&self` for scripting as well as for calls: once a fake is behind
//! `&dyn Mux` there is no `&mut` to be had, so the interior `Mutex` is what makes mid-test
//! rescripting possible (the one place PRINCIPLES.md's "no interior mutability at seams" is
//! deliberately set aside — these are test doubles, and `Mutex` rather than `RefCell` keeps
//! them `Send + Sync` like the ports require). Lock poisoning is absorbed rather than
//! unwrapped: a fake must never turn another test's panic into a second, confusing one.

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::{
    FocusReading, LayoutSpawn, LedgerReadError, LedgerReader, LedgerRequest, LedgerStep,
    LedgerWatchPlan, Mux, MuxError, OwnPane, PaneObservation, PortalArrival, PortalArrived,
    ProcessInspectError, ProcessInspector, ProcessObservation, ShadowrealmRelease, SpawnSpec,
    TerminateError, TtyName, Zoom,
};
use crate::domain::{
    AttributedProcess, HarnessKind, PaneId, Placement, SessionId, TickId, VerifiedPane, WindowId,
};

/// Locks without ever panicking: a poisoned mutex means some *other* test panicked while
/// holding it, and its data is still exactly what was scripted.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One call made on a `FakeMux`, recorded in order.
///
/// `Activate` records the pane *and the tick it was verified in*, flattened out of the
/// `VerifiedPane` that cannot be constructed outside this crate — so a test can assert not
/// just "the right pane" but "the pane verified in the right tick", which is the invariant
/// that keeps Jump off stale panes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxCall {
    /// `list_panes` was called.
    ListPanes,
    /// `spawn` was called with this specification.
    Spawn(SpawnSpec),
    /// `activate` was called on a pane verified in `tick`.
    Activate {
        /// The pane that was focused.
        pane: PaneId,
        /// The tick that pane had been verified in.
        tick: TickId,
    },
    /// `set_zoom` was called on agentlemancer's own pane — `z`'s one effect (`ADR-0033`).
    SetZoom {
        /// The own pane `plan` minted.
        pane: PaneId,
        /// The absolute direction asked for.
        zoom: Zoom,
    },
    /// `move_pane` was called on a pane verified in `tick` — Call's one effect.
    MovePane {
        /// The pane that was moved.
        pane: PaneId,
        /// The tick that pane had been verified in.
        tick: TickId,
        /// Where it was moved to.
        placement: Placement,
    },
    /// `spawn_into_portal` was called: a Portal arrival that starts a new pane.
    SpawnIntoPortal {
        /// The specification the pane was started from.
        spec: SpawnSpec,
        /// The Portal the shell handed in.
        arrival: PortalArrival,
    },
    /// `move_pane_into_portal` was called: a Portal arrival that moves an existing pane.
    MovePaneIntoPortal {
        /// The pane that was moved into the Portal.
        pane: PaneId,
        /// The tick that pane had been verified in.
        tick: TickId,
        /// The Portal the shell handed in.
        arrival: PortalArrival,
    },
    /// `release_shadowrealm` was called — `gentle shadowrealm release`'s one effect.
    ReleaseShadowrealm,
    /// `set_tab_title` was called — a new tab `gentle summon` opened at a worktree (`ADR-0042`).
    SetTabTitle {
        /// The pane whose tab was titled.
        pane: PaneId,
        /// The title, as presented.
        title: String,
    },
    /// `read_screen` was called on a pane verified in `tick` — one screen corroboration probe
    /// (`ADR-0013`). Recorded like every other call, because "was this pane probed at all?" is
    /// the question the cost bound is made of.
    ReadScreen {
        /// The pane whose screen was read.
        pane: PaneId,
        /// The tick that pane had been verified in.
        tick: TickId,
    },
    /// `read_preview` was called on a pane verified in `tick` — one cockpit preview read
    /// (`ADR-0034`). Recorded when the read **starts**, before any scripted block, so a test can
    /// ask which reads started while one is still parked.
    ReadPreview {
        /// The pane whose screen was read for the preview.
        pane: PaneId,
        /// The tick that pane had been verified in.
        tick: TickId,
    },
    /// `spawn_layout` was called with this request — one Spell Step's pane.
    SpawnLayout(LayoutSpawn),
    /// `activate_spawned` was called on a pane the Spell itself created.
    ActivateSpawned {
        /// The pane that was brought to the front.
        pane: PaneId,
    },
}

/// A `Mux` that answers from a script and records every call.
///
/// Defaults are the quiet ones: no panes, spawns succeed reporting pane 1, activations
/// succeed. A test therefore scripts only what it is about.
#[derive(Debug)]
pub struct FakeMux {
    panes: Mutex<Vec<PaneObservation>>,
    spawned_pane: Mutex<PaneId>,
    next_list_error: Mutex<Option<MuxError>>,
    next_spawn_error: Mutex<Option<MuxError>>,
    next_activate_error: Mutex<Option<MuxError>>,
    next_set_zoom_error: Mutex<Option<MuxError>>,
    next_set_tab_title_error: Mutex<Option<MuxError>>,
    next_move_pane_error: Mutex<Option<MuxError>>,
    next_portal_error: Mutex<Option<MuxError>>,
    portal_witness: Mutex<(Option<TtyName>, Option<PathBuf>)>,
    screens: Mutex<BTreeMap<PaneId, String>>,
    next_read_screen_error: Mutex<Option<MuxError>>,
    previews: Mutex<BTreeMap<PaneId, String>>,
    next_read_preview_error: Mutex<Option<MuxError>>,
    next_read_preview_block: Mutex<Option<ParkedRead>>,
    focus: Mutex<FocusReading>,
    calls: Mutex<Vec<MuxCall>>,
}

impl Default for FakeMux {
    /// A mux reporting no panes, accepting every action, with nothing recorded yet.
    fn default() -> Self {
        Self {
            panes: Mutex::new(Vec::new()),
            spawned_pane: Mutex::new(PaneId::new(1)),
            next_list_error: Mutex::new(None),
            next_spawn_error: Mutex::new(None),
            next_activate_error: Mutex::new(None),
            next_set_zoom_error: Mutex::new(None),
            next_set_tab_title_error: Mutex::new(None),
            next_move_pane_error: Mutex::new(None),
            next_portal_error: Mutex::new(None),
            portal_witness: Mutex::new((None, None)),
            screens: Mutex::new(BTreeMap::new()),
            next_read_screen_error: Mutex::new(None),
            previews: Mutex::new(BTreeMap::new()),
            next_read_preview_error: Mutex::new(None),
            next_read_preview_block: Mutex::new(None),
            focus: Mutex::new(FocusReading::NoClients),
            calls: Mutex::new(Vec::new()),
        }
    }
}

impl FakeMux {
    /// A mux reporting no panes and accepting every action.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the standing answer for `list_panes`: every call returns this until it is set
    /// again. Advancing a test to the next tick is therefore just calling this with the new
    /// world.
    pub fn set_panes(&self, panes: Vec<PaneObservation>) {
        *lock(&self.panes) = panes;
    }

    /// Sets the pane id the next and every following `spawn` reports.
    pub fn set_spawned_pane(&self, pane: PaneId) {
        *lock(&self.spawned_pane) = pane;
    }

    /// Makes the next `list_panes` fail with `error`, once. Any later call returns the
    /// standing pane list again. Replaces an already-pending one-shot failure.
    pub fn fail_next_list_panes(&self, error: MuxError) {
        *lock(&self.next_list_error) = Some(error);
    }

    /// Makes the next `spawn` fail with `error`, once — the pane is *not* recorded as
    /// spawned by the mux, but the call is still recorded.
    pub fn fail_next_spawn(&self, error: MuxError) {
        *lock(&self.next_spawn_error) = Some(error);
    }

    /// Makes the next `activate` fail with `error`, once — the honest stand-in for a pane
    /// that vanished between verification and the action.
    pub fn fail_next_activate(&self, error: MuxError) {
        *lock(&self.next_activate_error) = Some(error);
    }

    /// Makes the next `set_tab_title` fail with `error`, once — a mux that refused to title the
    /// tab. The call is still recorded.
    pub fn fail_next_set_tab_title(&self, error: MuxError) {
        *lock(&self.next_set_tab_title_error) = Some(error);
    }

    /// Makes the next `set_zoom` fail with `error`, once — the stand-in for a mux that refused
    /// or could not be reached. The call is still recorded.
    pub fn fail_next_set_zoom(&self, error: MuxError) {
        *lock(&self.next_set_zoom_error) = Some(error);
    }

    /// Makes the next `move_pane` fail with `error`, once — the honest stand-in for a pane
    /// that closed between verification and the Call.
    pub fn fail_next_move_pane(&self, error: MuxError) {
        *lock(&self.next_move_pane_error) = Some(error);
    }

    /// Makes the next Portal arrival — either [`Mux::spawn_into_portal`] or
    /// [`Mux::move_pane_into_portal`] — fail with `error`, once.
    pub fn fail_next_portal_arrival(&self, error: MuxError) {
        *lock(&self.next_portal_error) = Some(error);
    }

    /// Sets the tty and cwd the next and every following Portal arrival reports witnessing
    /// for the newcomer (`PortalArrived::portal_tty`/`portal_cwd`, FIX 3). Defaults to `(None, None)`,
    /// matching a mux that could not observe either.
    pub fn set_portal_witness(&self, tty: Option<TtyName>, cwd: Option<PathBuf>) {
        *lock(&self.portal_witness) = (tty, cwd);
    }

    /// Sets the standing screen text `read_screen` answers with for `pane`. A pane with nothing
    /// set answers with the empty string — a screen that says nothing, which is what an
    /// unrecognized pane is (`ADR-0013`), rather than a failure.
    pub fn set_screen(&self, pane: PaneId, text: String) {
        lock(&self.screens).insert(pane, text);
    }

    /// Makes the next `read_screen` fail with `error`, once — the honest stand-in for a pane that
    /// closed between Rule V's verification and the probe.
    pub fn fail_next_read_screen(&self, error: MuxError) {
        *lock(&self.next_read_screen_error) = Some(error);
    }

    /// Sets the standing text `read_preview` answers with for `pane` — a script of its own,
    /// apart from [`Self::set_screen`]'s (R8: the engine's read never feeds the preview,
    /// nor the preview's the engine). A pane with nothing set answers with the empty string.
    pub fn set_preview(&self, pane: PaneId, text: String) {
        lock(&self.previews).insert(pane, text);
    }

    /// Makes the next `read_preview` fail with `error`, once. The call is still recorded.
    pub fn fail_next_read_preview(&self, error: MuxError) {
        *lock(&self.next_read_preview_error) = Some(error);
    }

    /// Parks the next `read_preview`: it records its call, then waits until the returned handle
    /// is fired ([`ReadRelease::release`]) or dropped, and only then answers as it would have
    /// (the one-shot failure if one is pending, else the standing text). Later reads do not
    /// park. Replaces an already-pending block, whose handle then has nothing to release.
    ///
    /// The parked read holds no lock on the fake, so every other call — [`Self::calls`]
    /// included — answers while it waits.
    #[must_use = "dropping the handle releases the read at once"]
    pub fn block_next_read_preview(&self) -> ReadRelease {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        *lock(&self.next_read_preview_block) = Some(ParkedRead {
            started: started_tx,
            release: release_rx,
        });
        ReadRelease {
            started: started_rx,
            release: release_tx,
        }
    }

    /// Sets the standing answer for `focus`. The default is [`FocusReading::NoClients`] — a
    /// headless mux, which is what every test that is not about focus runs against.
    pub fn set_focus(&self, reading: FocusReading) {
        *lock(&self.focus) = reading;
    }

    /// Every call made so far, in order — including the ones that were scripted to fail,
    /// because "was it even attempted?" is the question most action tests ask.
    #[must_use]
    pub fn calls(&self) -> Vec<MuxCall> {
        lock(&self.calls).clone()
    }
}

impl Mux for FakeMux {
    fn list_panes(&self) -> Result<Vec<PaneObservation>, MuxError> {
        lock(&self.calls).push(MuxCall::ListPanes);
        match lock(&self.next_list_error).take() {
            Some(error) => Err(error),
            None => Ok(lock(&self.panes).clone()),
        }
    }

    fn spawn(&self, spec: &SpawnSpec) -> Result<PaneId, MuxError> {
        lock(&self.calls).push(MuxCall::Spawn(spec.clone()));
        match lock(&self.next_spawn_error).take() {
            Some(error) => Err(error),
            None => Ok(*lock(&self.spawned_pane)),
        }
    }

    fn activate(&self, pane: &VerifiedPane) -> Result<(), MuxError> {
        lock(&self.calls).push(MuxCall::Activate {
            pane: pane.pane(),
            tick: pane.tick(),
        });
        match lock(&self.next_activate_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn set_tab_title(
        &self,
        pane: PaneId,
        title: &crate::domain::InertText,
    ) -> Result<(), MuxError> {
        lock(&self.calls).push(MuxCall::SetTabTitle {
            pane,
            title: title.as_str().to_owned(),
        });
        match lock(&self.next_set_tab_title_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn move_pane(&self, pane: &VerifiedPane, placement: Placement) -> Result<(), MuxError> {
        lock(&self.calls).push(MuxCall::MovePane {
            pane: pane.pane(),
            tick: pane.tick(),
            placement,
        });
        match lock(&self.next_move_pane_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn spawn_into_portal(
        &self,
        spec: &SpawnSpec,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        lock(&self.calls).push(MuxCall::SpawnIntoPortal {
            spec: spec.clone(),
            arrival,
        });
        self.portal_answer(*lock(&self.spawned_pane))
    }

    fn move_pane_into_portal(
        &self,
        pane: &VerifiedPane,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        lock(&self.calls).push(MuxCall::MovePaneIntoPortal {
            pane: pane.pane(),
            tick: pane.tick(),
            arrival,
        });
        self.portal_answer(pane.pane())
    }

    fn release_shadowrealm(&self) -> Result<ShadowrealmRelease, MuxError> {
        lock(&self.calls).push(MuxCall::ReleaseShadowrealm);
        let banished = || {
            lock(&self.panes)
                .clone()
                .into_iter()
                .filter(|observed| observed.workspace == crate::ports::SHADOWREALM_WORKSPACE)
                .collect::<Vec<_>>()
        };
        let mut panes: Vec<PaneId> = banished().iter().map(|observed| observed.pane).collect();
        panes.sort_unstable();
        panes.dedup();
        if panes.is_empty() {
            return Ok(ShadowrealmRelease::Empty);
        }
        let mut windows: Vec<WindowId> =
            banished().iter().map(|observed| observed.window).collect();
        windows.sort_unstable();
        windows.dedup();
        Ok(ShadowrealmRelease::Released { panes, windows })
    }

    fn read_screen(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        lock(&self.calls).push(MuxCall::ReadScreen {
            pane: pane.pane(),
            tick: pane.tick(),
        });
        if let Some(error) = lock(&self.next_read_screen_error).take() {
            return Err(error);
        }
        Ok(lock(&self.screens)
            .get(&pane.pane())
            .cloned()
            .unwrap_or_default())
    }

    fn read_preview(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        lock(&self.calls).push(MuxCall::ReadPreview {
            pane: pane.pane(),
            tick: pane.tick(),
        });
        // Taken out of its slot first, so no lock on the fake is held while the read is parked.
        let parked = lock(&self.next_read_preview_block).take();
        if let Some(parked) = parked {
            parked.park();
        }
        if let Some(error) = lock(&self.next_read_preview_error).take() {
            return Err(error);
        }
        Ok(lock(&self.previews)
            .get(&pane.pane())
            .cloned()
            .unwrap_or_default())
    }

    fn set_zoom(&self, pane: &OwnPane, zoom: Zoom) -> Result<(), MuxError> {
        lock(&self.calls).push(MuxCall::SetZoom {
            pane: pane.pane(),
            zoom,
        });
        match lock(&self.next_set_zoom_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn focus(&self) -> Result<FocusReading, MuxError> {
        Ok(*lock(&self.focus))
    }

    fn spawn_layout(&self, request: &LayoutSpawn) -> Result<PaneId, MuxError> {
        lock(&self.calls).push(MuxCall::SpawnLayout(request.clone()));
        match lock(&self.next_spawn_error).take() {
            Some(error) => Err(error),
            None => Ok(*lock(&self.spawned_pane)),
        }
    }

    fn activate_spawned(&self, pane: PaneId) -> Result<(), MuxError> {
        lock(&self.calls).push(MuxCall::ActivateSpawned { pane });
        match lock(&self.next_activate_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// A [`FakeMux`] behind an [`Arc`](std::sync::Arc) **is** a `Mux`, so a test can hand one to a
/// shell (which takes `Box<dyn Mux>` and owns it) and keep a handle on the same fake to re-script
/// it between ticks and to read [`FakeMux::calls`] afterwards.
///
/// Every method forwards verbatim: this adds no behaviour and no second scripting model, only
/// shared ownership. Written out rather than made generic over `T: Mux` — a blanket impl would be
/// a permanent widening of the port's own surface for one test convenience.
impl Mux for std::sync::Arc<FakeMux> {
    fn list_panes(&self) -> Result<Vec<PaneObservation>, MuxError> {
        FakeMux::list_panes(self)
    }

    fn spawn(&self, spec: &SpawnSpec) -> Result<PaneId, MuxError> {
        FakeMux::spawn(self, spec)
    }

    fn activate(&self, pane: &VerifiedPane) -> Result<(), MuxError> {
        FakeMux::activate(self, pane)
    }

    fn set_tab_title(
        &self,
        pane: PaneId,
        title: &crate::domain::InertText,
    ) -> Result<(), MuxError> {
        FakeMux::set_tab_title(self, pane, title)
    }

    fn move_pane(&self, pane: &VerifiedPane, placement: Placement) -> Result<(), MuxError> {
        FakeMux::move_pane(self, pane, placement)
    }

    fn spawn_into_portal(
        &self,
        spec: &SpawnSpec,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        FakeMux::spawn_into_portal(self, spec, arrival)
    }

    fn move_pane_into_portal(
        &self,
        pane: &VerifiedPane,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        FakeMux::move_pane_into_portal(self, pane, arrival)
    }

    fn release_shadowrealm(&self) -> Result<ShadowrealmRelease, MuxError> {
        FakeMux::release_shadowrealm(self)
    }

    fn read_screen(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        FakeMux::read_screen(self, pane)
    }

    fn read_preview(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        FakeMux::read_preview(self, pane)
    }

    fn set_zoom(&self, pane: &OwnPane, zoom: Zoom) -> Result<(), MuxError> {
        FakeMux::set_zoom(self, pane, zoom)
    }

    fn focus(&self) -> Result<FocusReading, MuxError> {
        FakeMux::focus(self)
    }

    fn spawn_layout(&self, request: &LayoutSpawn) -> Result<PaneId, MuxError> {
        FakeMux::spawn_layout(self, request)
    }

    fn activate_spawned(&self, pane: PaneId) -> Result<(), MuxError> {
        FakeMux::activate_spawned(self, pane)
    }
}

impl FakeMux {
    /// The answer both Portal arrivals give: the newcomer is the Portal.
    fn portal_answer(&self, newcomer: PaneId) -> Result<PortalArrived, MuxError> {
        if let Some(error) = lock(&self.next_portal_error).take() {
            return Err(error);
        }
        let (portal_tty, portal_cwd) = lock(&self.portal_witness).clone();
        Ok(PortalArrived {
            portal: newcomer,
            portal_tty,
            portal_cwd,
        })
    }
}

/// The fake's half of a [`FakeMux::block_next_read_preview`]: what the parked read signals
/// through and waits on.
#[derive(Debug)]
struct ParkedRead {
    started: Sender<()>,
    release: Receiver<()>,
}

impl ParkedRead {
    /// Signals that the read has started, then waits until the [`ReadRelease`] fires or is
    /// dropped. A test that has already let go of its handle finds both channels closed, which
    /// releases at once rather than failing.
    fn park(self) {
        // A closed channel only means nobody is waiting to hear it.
        let _ = self.started.send(());
        drop(self.started);
        // `Err` is the handle dropped: a release like any other.
        let _ = self.release.recv();
    }
}

/// The test's half of a [`FakeMux::block_next_read_preview`]: it releases the parked read when
/// fired or dropped.
#[derive(Debug)]
pub struct ReadRelease {
    started: Receiver<()>,
    release: Sender<()>,
}

impl ReadRelease {
    /// Blocks until the parked read has been recorded and is parked — the synchronization point a
    /// test needs before asserting on what is in flight. Returns at once if that already happened
    /// and was observed, or if the fake is gone (the read can then never start).
    pub fn wait_until_started(&self) {
        // `Err` is the sender gone: either already signalled and dropped, or the fake dropped.
        let _ = self.started.recv();
    }

    /// Lets the parked read answer. Dropping the handle does the same; this names the act.
    pub fn release(self) {
        // A closed channel means the read already finished or the fake is gone: nothing to free.
        let _ = self.release.send(());
    }
}

/// A `ProcessInspector` answering from a per-tty script and recording every lookup.
///
/// Keyed by tty rather than sequenced, because that is how the real port is shaped: the
/// answer depends on which tty was asked about, not on how many times it has been asked.
/// A tty that was never scripted reports no processes, exactly as the real inspector does
/// for an empty or vanished tty — absence is data.
#[derive(Debug, Default)]
pub struct FakeProcessTable {
    processes: Mutex<BTreeMap<TtyName, Vec<ProcessObservation>>>,
    detached: Mutex<Vec<ProcessObservation>>,
    next_errors: Mutex<BTreeMap<TtyName, ProcessInspectError>>,
    next_detached_error: Mutex<Option<ProcessInspectError>>,
    calls: Mutex<Vec<TtyName>>,
    detached_calls: Mutex<usize>,
    signalled: Mutex<Vec<AttributedProcess>>,
    next_terminate_error: Mutex<Option<TerminateError>>,
}

impl FakeProcessTable {
    /// A process table where every tty reports no processes.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the standing answer for one tty, replacing any previous one.
    pub fn set_tty(&self, tty: TtyName, processes: Vec<ProcessObservation>) {
        lock(&self.processes).insert(tty, processes);
    }

    /// Makes the next lookup of `tty` fail with `error`, once; later lookups of that tty
    /// return its standing answer again. Scoped to the tty, so a test can have one broken
    /// tty next to healthy ones — the case where "could not look" must not become "no
    /// processes".
    pub fn fail_next_lookup(&self, tty: TtyName, error: ProcessInspectError) {
        lock(&self.next_errors).insert(tty, error);
    }

    /// Sets the standing answer for the tty-less processes, replacing any previous one.
    ///
    /// The observations are taken verbatim — a test that puts a tty on one of them is scripting
    /// a table that contradicts itself, and the fake reports contradictions rather than
    /// smoothing them over.
    pub fn set_without_tty(&self, processes: Vec<ProcessObservation>) {
        *lock(&self.detached) = processes;
    }

    /// Makes the next tty-less lookup fail with `error`, once; later lookups return the standing
    /// answer again.
    pub fn fail_next_without_tty(&self, error: ProcessInspectError) {
        *lock(&self.next_detached_error) = Some(error);
    }

    /// Every tty looked up so far, in order — including duplicates, so a test can assert a
    /// tick did not inspect the same tty twice.
    #[must_use]
    pub fn calls(&self) -> Vec<TtyName> {
        lock(&self.calls).clone()
    }

    /// How many times the tty-less processes have been asked for — one per tick, and a test can
    /// say so.
    #[must_use]
    pub fn calls_without_tty(&self) -> usize {
        *lock(&self.detached_calls)
    }

    /// Makes the next `terminate` fail with `error`, once.
    pub fn fail_next_terminate(&self, error: TerminateError) {
        *lock(&self.next_terminate_error) = Some(error);
    }

    /// Every process this fake was asked to signal, in order — including the ones scripted to
    /// fail, because "was anything signalled at all?" is the question every Slay test asks,
    /// and an empty answer is the assertion that matters most.
    #[must_use]
    pub fn signalled(&self) -> Vec<AttributedProcess> {
        lock(&self.signalled).clone()
    }
}

impl ProcessInspector for FakeProcessTable {
    fn processes_on_tty(
        &self,
        tty: &TtyName,
    ) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
        lock(&self.calls).push(tty.clone());
        match lock(&self.next_errors).remove(tty) {
            Some(error) => Err(error),
            None => Ok(lock(&self.processes).get(tty).cloned().unwrap_or_default()),
        }
    }

    fn processes_without_tty(&self) -> Result<Vec<ProcessObservation>, ProcessInspectError> {
        *lock(&self.detached_calls) += 1;
        match lock(&self.next_detached_error).take() {
            Some(error) => Err(error),
            None => Ok(lock(&self.detached).clone()),
        }
    }

    fn terminate(&self, process: &AttributedProcess) -> Result<(), TerminateError> {
        lock(&self.signalled).push(process.clone());
        match lock(&self.next_terminate_error).take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

/// What a [`FakeLedgerReader`] was asked and what it will answer: shared with the
/// [`FakeLedgerHandle`] a test keeps after the reader moved into a lane.
type Hold = (Arc<Mutex<Receiver<()>>>, Sender<()>);

#[derive(Default)]
struct LedgerScript {
    steps: BTreeMap<SessionId, VecDeque<Result<LedgerStep, LedgerReadError>>>,
    requests: Vec<LedgerRequest>,
    forgets: Vec<SessionId>,
    plans: BTreeMap<SessionId, LedgerWatchPlan>,
    hold: Option<Hold>,
}

/// A scripted [`LedgerReader`]: one queue of outcomes per Session, a log of every request and
/// `forget`, scripted watch plans, and an optional hold *inside* `read` so a test can change the
/// world while a chunk is in flight. A read nothing was scripted for answers `Absent`.
pub struct FakeLedgerReader {
    script: Arc<Mutex<LedgerScript>>,
    harness: HarnessKind,
}

/// The test's side of a [`FakeLedgerReader`].
#[derive(Clone)]
pub struct FakeLedgerHandle {
    script: Arc<Mutex<LedgerScript>>,
}

impl FakeLedgerReader {
    /// A reader and the handle that scripts and inspects it.
    #[must_use]
    pub fn new() -> (Self, FakeLedgerHandle) {
        Self::speaking_for(HarnessKind::ClaudeCode)
    }

    /// A reader that speaks for `harness`, and the handle that scripts and inspects it.
    #[must_use]
    pub fn speaking_for(harness: HarnessKind) -> (Self, FakeLedgerHandle) {
        let script = Arc::new(Mutex::new(LedgerScript::default()));
        (
            Self {
                script: Arc::clone(&script),
                harness,
            },
            FakeLedgerHandle { script },
        )
    }
}

impl FakeLedgerHandle {
    /// Queues the next answers for `session`, in order.
    pub fn script(
        &self,
        session: &SessionId,
        steps: impl IntoIterator<Item = Result<LedgerStep, LedgerReadError>>,
    ) {
        lock(&self.script)
            .steps
            .entry(session.clone())
            .or_default()
            .extend(steps);
    }

    /// Sets what `watch_plan` answers for `session`.
    pub fn set_watch_plan(&self, session: &SessionId, plan: LedgerWatchPlan) {
        lock(&self.script).plans.insert(session.clone(), plan);
    }

    /// Every request `read` has been given, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<LedgerRequest> {
        lock(&self.script).requests.clone()
    }

    /// Every Session `forget` has been called for, in order.
    #[must_use]
    pub fn forgets(&self) -> Vec<SessionId> {
        lock(&self.script).forgets.clone()
    }

    /// From now on every `read` announces itself on the returned receiver (it is *in flight*) and
    /// waits for a `()` on the returned sender — or for the sender to be dropped — before it
    /// answers. Replaces an earlier hold.
    #[must_use]
    pub fn hold(&self) -> (Sender<()>, Receiver<()>) {
        let (release, wait) = mpsc::channel();
        let (entered, entry) = mpsc::channel();
        lock(&self.script).hold = Some((Arc::new(Mutex::new(wait)), entered));
        (release, entry)
    }

    /// Ends the hold: reads answer at once again.
    pub fn unhold(&self) {
        lock(&self.script).hold = None;
    }
}

impl LedgerReader for FakeLedgerReader {
    fn harness(&self) -> HarnessKind {
        self.harness
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let hold = {
            let mut script = lock(&self.script);
            script.requests.push(request.clone());
            script
                .hold
                .as_ref()
                .map(|(wait, entered)| (Arc::clone(wait), entered.clone()))
        };
        if let Some((wait, entered)) = hold {
            // A closed announcement channel means nobody is watching: not an error.
            let _ = entered.send(());
            let _ = lock(&wait).recv();
        }
        lock(&self.script)
            .steps
            .get_mut(&request.session)
            .and_then(VecDeque::pop_front)
            .unwrap_or(Err(LedgerReadError::Absent))
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        lock(&self.script)
            .plans
            .get(&request.session)
            .cloned()
            .unwrap_or_default()
    }

    fn forget(&mut self, session: &SessionId) {
        lock(&self.script).forgets.push(session.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::{FakeMux, FakeProcessTable, MuxCall};
    use crate::domain::{PaneId, Placement, TabId, TickId, VerifiedPane, WindowId};
    use crate::ports::{
        Argv, Mux, MuxError, Pid, ProcessInspectError, ProcessInspector, ProcessObservation,
        SpawnSpec, TtyName,
    };
    use std::io;
    use std::path::PathBuf;
    use std::sync::{Arc, mpsc};
    use std::thread;
    use std::time::Duration;

    fn pane(id: u64) -> crate::ports::PaneObservation {
        crate::ports::PaneObservation {
            is_active: false,
            pane: PaneId::new(id),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: crate::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from("/home/u/proj")),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    fn tty(name: &str) -> TtyName {
        TtyName::new(name.to_owned())
    }

    fn process(pid: u32, on: &TtyName) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(on.clone()),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            // Unattributed, like every observation a `ProcessInspector` produces: attribution is
            // the shell's, applied once in `agentlemancer::gather`.
            harness: None,
            forwards_sessions: false,
            names_session: None,
        }
    }

    fn spawn_spec() -> SpawnSpec {
        SpawnSpec {
            cwd: PathBuf::from("/home/u/proj"),
            program: crate::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                vec!["--resume".to_owned()],
            )),
            placement: Placement::SplitRight,
        }
    }

    fn mux_error() -> MuxError {
        MuxError::Unavailable {
            bin: PathBuf::from("/usr/bin/wezterm"),
            source: io::Error::new(io::ErrorKind::NotFound, "not found"),
        }
    }

    #[test]
    fn a_fresh_mux_reports_no_panes_and_records_the_call() {
        let mux = FakeMux::new();

        assert_eq!(mux.list_panes().ok(), Some(Vec::new()));
        assert_eq!(mux.calls(), vec![MuxCall::ListPanes]);
    }

    #[test]
    fn the_standing_pane_list_answers_every_tick_until_it_is_changed() {
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(7)]);

        assert_eq!(mux.list_panes().ok(), Some(vec![pane(7)]));
        assert_eq!(
            mux.list_panes().ok(),
            Some(vec![pane(7)]),
            "a steady world is scripted once, not per tick"
        );

        mux.set_panes(vec![pane(7), pane(8)]);
        assert_eq!(mux.list_panes().ok(), Some(vec![pane(7), pane(8)]));
    }

    #[test]
    fn a_one_shot_list_failure_is_consumed_and_the_standing_answer_resumes() {
        let mux = FakeMux::new();
        mux.set_panes(vec![pane(7)]);
        mux.fail_next_list_panes(mux_error());

        let failed = mux.list_panes();
        assert!(matches!(failed, Err(MuxError::Unavailable { .. })));
        assert_eq!(
            mux.list_panes().ok(),
            Some(vec![pane(7)]),
            "a transient port failure does not poison every later tick"
        );
        assert_eq!(mux.calls().len(), 2, "both attempts are recorded");
    }

    #[test]
    fn spawn_reports_the_configured_pane_and_records_the_whole_spec() {
        let mux = FakeMux::new();
        mux.set_spawned_pane(PaneId::new(42));

        assert_eq!(mux.spawn(&spawn_spec()).ok(), Some(PaneId::new(42)));
        assert_eq!(mux.calls(), vec![MuxCall::Spawn(spawn_spec())]);
    }

    #[test]
    fn a_failed_spawn_is_still_recorded_as_attempted() {
        let mux = FakeMux::new();
        mux.fail_next_spawn(mux_error());

        assert!(mux.spawn(&spawn_spec()).is_err());
        assert_eq!(
            mux.calls(),
            vec![MuxCall::Spawn(spawn_spec())],
            "\"was it attempted?\" must be answerable after a failure"
        );
        assert_eq!(
            mux.spawn(&spawn_spec()).ok(),
            Some(PaneId::new(1)),
            "the one-shot failure was consumed"
        );
    }

    #[test]
    fn activate_records_the_pane_together_with_the_tick_it_was_verified_in() {
        let mux = FakeMux::new();
        let target = VerifiedPane::for_test(PaneId::new(9), TickId::new(3));

        assert!(mux.activate(&target).is_ok());
        assert_eq!(
            mux.calls(),
            vec![MuxCall::Activate {
                pane: PaneId::new(9),
                tick: TickId::new(3),
            }],
            "asserting on the tick is how a test pins Jump to a fresh verification"
        );
    }

    #[test]
    fn a_one_shot_activate_failure_stands_in_for_a_pane_that_vanished() {
        let mux = FakeMux::new();
        let target = VerifiedPane::for_test(PaneId::new(9), TickId::new(3));
        mux.fail_next_activate(mux_error());

        assert!(mux.activate(&target).is_err());
        assert!(mux.activate(&target).is_ok());
    }

    #[test]
    fn calls_are_recorded_in_the_order_they_were_made() {
        let mux = FakeMux::new();
        let target = VerifiedPane::for_test(PaneId::new(9), TickId::new(3));

        let _ = mux.list_panes();
        let _ = mux.spawn(&spawn_spec());
        let _ = mux.activate(&target);

        assert_eq!(
            mux.calls(),
            vec![
                MuxCall::ListPanes,
                MuxCall::Spawn(spawn_spec()),
                MuxCall::Activate {
                    pane: PaneId::new(9),
                    tick: TickId::new(3),
                },
            ]
        );
    }

    /// Starts one `read_preview` of pane 9 on its own thread, handing its result back.
    fn read_in_background(
        mux: &Arc<FakeMux>,
    ) -> (
        mpsc::Receiver<Result<String, MuxError>>,
        thread::JoinHandle<()>,
    ) {
        let (results_tx, results_rx) = mpsc::channel();
        let mux = Arc::clone(mux);
        let reader = thread::spawn(move || {
            let target = VerifiedPane::for_test(PaneId::new(9), TickId::new(3));
            let _ = results_tx.send(mux.read_preview(&target));
        });
        (results_rx, reader)
    }

    /// Generous, and only ever reached by a regression: a read that never returns fails the test
    /// instead of hanging the suite.
    const NEVER: Duration = Duration::from_secs(10);

    #[test]
    fn a_blocked_read_preview_is_recorded_at_once_and_answers_only_when_released() {
        let mux = Arc::new(FakeMux::new());
        mux.set_preview(PaneId::new(9), "PREVIEW".to_owned());
        let handle = mux.block_next_read_preview();

        let (results, reader) = read_in_background(&mux);
        handle.wait_until_started();

        assert_eq!(
            mux.calls(),
            vec![MuxCall::ReadPreview {
                pane: PaneId::new(9),
                tick: TickId::new(3),
            }],
            "recorded when it starts, and `calls` answers while the read is parked"
        );
        let other = VerifiedPane::for_test(PaneId::new(10), TickId::new(3));
        assert!(
            mux.read_screen(&other).is_ok(),
            "the parked read holds no lock on the fake"
        );
        assert!(
            matches!(results.try_recv(), Err(mpsc::TryRecvError::Empty)),
            "a blocked read does not return before its release"
        );

        handle.release();
        assert_eq!(
            results.recv_timeout(NEVER).ok().and_then(Result::ok),
            Some("PREVIEW".to_owned())
        );
        assert!(reader.join().is_ok());

        let target = VerifiedPane::for_test(PaneId::new(9), TickId::new(3));
        assert_eq!(
            mux.read_preview(&target).ok(),
            Some("PREVIEW".to_owned()),
            "only the next read parks"
        );
    }

    #[test]
    fn dropping_the_release_handle_releases_the_read_with_its_scripted_answer() {
        let mux = Arc::new(FakeMux::new());
        mux.fail_next_read_preview(mux_error());
        let handle = mux.block_next_read_preview();

        let (results, reader) = read_in_background(&mux);
        handle.wait_until_started();
        assert!(matches!(results.try_recv(), Err(mpsc::TryRecvError::Empty)));

        drop(handle);
        assert!(
            matches!(
                results.recv_timeout(NEVER),
                Ok(Err(MuxError::Unavailable { .. }))
            ),
            "a dropped handle releases, and the read then answers as scripted"
        );
        assert!(reader.join().is_ok());
    }

    #[test]
    fn an_unscripted_tty_reports_no_processes_because_absence_is_data() {
        let table = FakeProcessTable::new();
        let ttys004 = tty("ttys004");

        assert_eq!(table.processes_on_tty(&ttys004).ok(), Some(Vec::new()));
        assert_eq!(table.calls(), vec![ttys004]);
    }

    #[test]
    fn each_tty_answers_from_its_own_script() {
        let table = FakeProcessTable::new();
        let busy = tty("ttys004");
        let quiet = tty("ttys005");
        table.set_tty(busy.clone(), vec![process(1234, &busy)]);

        assert_eq!(
            table.processes_on_tty(&busy).ok(),
            Some(vec![process(1234, &busy)])
        );
        assert_eq!(table.processes_on_tty(&quiet).ok(), Some(Vec::new()));
        assert_eq!(
            table.processes_on_tty(&busy).ok(),
            Some(vec![process(1234, &busy)]),
            "the answer depends on the tty, not on the call count"
        );
    }

    #[test]
    fn re_scripting_a_tty_replaces_its_standing_answer() {
        let table = FakeProcessTable::new();
        let ttys004 = tty("ttys004");
        table.set_tty(ttys004.clone(), vec![process(1234, &ttys004)]);
        table.set_tty(ttys004.clone(), Vec::new());

        assert_eq!(
            table.processes_on_tty(&ttys004).ok(),
            Some(Vec::new()),
            "a process exiting between ticks is scripted by replacing the answer"
        );
    }

    #[test]
    fn a_one_shot_lookup_failure_is_scoped_to_its_own_tty() {
        let table = FakeProcessTable::new();
        let broken = tty("ttys004");
        let healthy = tty("ttys005");
        table.set_tty(broken.clone(), vec![process(1234, &broken)]);
        table.set_tty(healthy.clone(), vec![process(5678, &healthy)]);
        table.fail_next_lookup(
            broken.clone(),
            ProcessInspectError::Unparseable {
                tty: broken.clone(),
                expected: "pid tty command per line".to_owned(),
                found: "a banner".to_owned(),
            },
        );

        assert!(matches!(
            table.processes_on_tty(&broken),
            Err(ProcessInspectError::Unparseable { .. })
        ));
        assert_eq!(
            table.processes_on_tty(&healthy).ok(),
            Some(vec![process(5678, &healthy)]),
            "one broken tty must not blind the others"
        );
        assert_eq!(
            table.processes_on_tty(&broken).ok(),
            Some(vec![process(1234, &broken)]),
            "the one-shot failure was consumed"
        );
    }

    #[test]
    fn lookups_are_recorded_in_order_including_repeats() {
        let table = FakeProcessTable::new();
        let first = tty("ttys004");
        let second = tty("ttys005");

        let _ = table.processes_on_tty(&first);
        let _ = table.processes_on_tty(&second);
        let _ = table.processes_on_tty(&first);

        assert_eq!(
            table.calls(),
            vec![first.clone(), second, first],
            "duplicate inspection of one tty in a tick is a defect a test must be able to see"
        );
    }

    #[test]
    fn the_fakes_satisfy_the_ports_own_thread_bounds() {
        fn assert_shareable<T: Send + Sync>() {}

        assert_shareable::<FakeMux>();
        assert_shareable::<FakeProcessTable>();
    }
}
