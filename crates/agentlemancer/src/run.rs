//! The run loop: the threads and the tick of ARCHITECTURE.md "Threads", wired up.
//!
//! ```text
//!   ~1s ticker ─┐        file watchers ─┐         input reader ─┐
//!               ▼                       ▼                       ▼
//!  ┌──────────────────────── Wake channel (mpsc) ───────────────────────┐
//!  │                                                                    │
//!  Tick / Events / State                                        Key / Mouse
//!  │                                                                    │
//!  gather(ports) → TickSnapshot   (impure, zero decisions)   handle_key / handle_mouse → Intent
//!  │                                                                    │
//!  folded.absorb(new events)      (pure)                    plan(intent, …) → Planned
//!  │                                                                    │
//!  reconcile(snap, folded, …)     (pure)                Do → execute(Command)  (impure)
//!  │                                            NeedsConfirm → arm modal / Refuse → flash
//!  save iff changed; draw
//! ```
//!
//! Parse, then decide, then act — never interleaved (Pure Core, Imperative Shell). Everything
//! this module contributes is sequencing: not one Card state, refusal, or Crypt order is decided
//! here.
//!
//! # What survives a tick, and what does not
//!
//! [`Shell`] holds exactly four things that outlive a pass — the tracking state, the folded
//! events, the event-log cursor, and the ephemeral `UiState` — plus the last frame's `Derived`
//! so a keystroke arriving between ticks acts on what is actually on screen. Everything else is
//! rebuilt from the ports every pass, which is why a Card cannot keep a state whose evidence has
//! expired.
//!
//! # Startup backfill
//!
//! Before the first tick, the whole event log is read and folded
//! (`docs/acceptance/persistence.feature`: "Startup backfill reconstructs state from disk").
//! Hooks fire while agentlemancer is not running — that is the entire point of the fire-and-forget
//! design (ADR-0002) — so a fresh process must reconstruct the present from the files rather
//! than start blank and pretend nothing happened.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;

use agentlemancer_core::domain::{
    Card, InertText, PaneId, Placement, TickId, Timestamp, TrackingState,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::plan::{
    Command, GoChoice, Intent, OwnPaneFact, PlanFacts, Planned, Refusal, RefusalReason, RepoRoot,
    UndoCandidate, plan,
};
use agentlemancer_core::ports::{
    DrawLimit, FocusReading, PaneObservation, ProcessObservation, SpawnReceipt,
};
use agentlemancer_core::raise::RaiseWait;
use agentlemancer_core::reconcile::{Derived, PortReach, Reconciled, TickSnapshot, reconcile};
use agentlemancer_core::screen;
use agentlemancer_core::target::TargetFacts;
use agentlemancer_core::tick_schedule::{
    ActionBatch, CommandBatchOutcome, ElapsedMillis, FrameBatch, GatherCacheAction, GatherCause,
    GatherCompletion, GatherEnvelope, GatherRequest, GatherRequestId, HandledKey, SnapshotTrace,
    TickSchedule, TickTraceRecord, TraceShutdown,
};
use agentlemancer_event_log::{Cursor, DeliveredEvent, EventLog, EventLogError, SkippedLine};
use agentlemancer_store::Store;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::wezterm::{self, WeztermCli};
use agentlemancer_ui::{
    ActionOutcome, CatalogView, Flash, FooterMessage, Glyphs, KeyCode, KeyEvent, KeyModifiers,
    KeyOutcome, MouseEvent, Notice, NoticeScope, NoticeSeverity, Notices, Overlay, PaneFocus,
    PaneOccupant, SHAKE_FRAMES, TerminalSession, UiState, UiView, handle_key, handle_mouse,
    handle_mouse_as_drawn, load_design, terminal,
};

use crate::config::{self, ArrivalMode, Config, HintMode};
use crate::execute::{self, Effects};
use crate::gather::{self, Ports};
use crate::harnesses::{adapters, hook_event};
use crate::poll::{self, KEY_POLL_INTERVAL, SHAKE_FRAME_INTERVAL, TICK_INTERVAL, Wake};
use crate::portal::{TickContext, portal_gone_notice, validate_portal};
use crate::sidecar::{self, HintKind, Hints, Portal, refusal_kind};
use crate::{clock, paths, watch};

/// How many standing degradation notices are kept before the list stops growing.
///
/// Standing notices (a watcher that died, an event-log line that could not be parsed) have no
/// tick that clears them, so an unbounded list would grow forever behind a broken producer.
/// The cap is announced when it is reached rather than silently applied — an elided notice is
/// still a notice (No Silent Failures).
const MAX_STANDING_NOTICES: usize = 50;

/// Route-specific work surrounding one accepted snapshot installation.
enum InstallationMode {
    /// The worker already performed Finder and screen observations.
    Worker {
        finder: Option<gather::FinderEnrichment>,
        draw_limit: Option<DrawLimit>,
        screen_cursor: Option<agentlemancer_core::domain::CardId>,
        /// The gather request the answer belongs to: the freshness of its focus reading.
        request: GatherRequestId,
    },
    /// The fallback must perform its existing UI-side screen and Finder work.
    Inline { portal_before: Option<PaneId> },
}

/// Production uses `Instant`; the e2e probe selects the file-backed arm before startup to drive
/// boundaries without sleeping (`e2e_probe`). Neither arm reads wall-clock time.
#[derive(Debug, Clone)]
enum ElapsedSource {
    System(Instant),
    #[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
    Controlled(PathBuf),
}

impl ElapsedSource {
    /// Reads one monotonic elapsed value as data for a gather request.
    fn read(&self) -> ElapsedMillis {
        match self {
            Self::System(origin) => {
                // The one place `Instant` is actually read: production measures since the
                // run-local origin. Never `SystemTime` — this is monotonic elapsed data
                // (`ADR-0024`, D5/D7).
                let millis = u64::try_from(origin.elapsed().as_millis()).unwrap_or(u64::MAX);
                ElapsedMillis::new(millis)
            }
            #[cfg(any(test, debug_assertions, feature = "e2e-probe"))]
            Self::Controlled(path) => e2e_probe::controlled_elapsed(path),
        }
    }
}

/// The preview lane reads the shell's own clock (`ADR-0024`), so a reading's age and a target's
/// permit are measured on the tick's time line; both arms wait in real time, since a J16 sandbox
/// moves its file clock from outside the process.
impl crate::preview_lane::LaneClock for ElapsedSource {
    fn now(&self) -> ElapsedMillis {
        self.read()
    }

    fn wait_for(&self, deadline: ElapsedMillis) -> Option<std::time::Duration> {
        Some(std::time::Duration::from_millis(
            deadline.as_u64().saturating_sub(self.read().as_u64()),
        ))
    }
}

/// Commands sent to the single subprocess worker, in UI-observed order.
enum GatherCommand {
    /// Perform one complete gather request.
    Gather(Box<gather::GatherInput>),
    /// Commit successful samples only after the UI accepts their complete envelope.
    CommitSamples(GatherRequestId),
    /// Discard successful samples before replacing a stale complete envelope.
    DiscardSamples(GatherRequestId),
    /// Stop after commands already received.
    Stop,
}

/// UI-thread handle for the single gather worker.
struct GatherWorker {
    command: mpsc::Sender<GatherCommand>,
}

/// Production-only ownership for asynchronous gathering and trace lifecycle state.
struct TickRuntime {
    worker: GatherWorker,
    /// Clear-only handle; probes and cache reads remain exclusively on the worker.
    repo_cache_invalidator: agentlemancer_system::repo_cache::RepoCacheInvalidator,
    schedule: TickSchedule,
    elapsed: ElapsedSource,
    trace: Option<agentlemancer_system::tick_trace::TickTraceWriter>,
    /// Every key handled since the last frame, ended together at that frame's endpoint (D9).
    ///
    /// `FrameBatch` cannot grow, so the keys are accumulated here and wrapped only at the first
    /// redraw attempt after handling, giving every key of one drained batch that shared endpoint.
    pending_keys: Vec<HandledKey>,
    /// The e2e probe (`e2e_probe`): observes production compositions and cannot control them.
    /// Always `None` outside an e2e sandbox, and zero-sized in a release build without the
    /// `e2e-probe` feature; every debug build carries the probe.
    observer: Option<e2e_probe::Probe>,
    /// The cockpit's shell-side state: its facts lent to every frame — among them the monotonic
    /// instant ([`Self::elapsed`]) at which the shell accepted the snapshot whose pane list it now
    /// holds (R30; a direction read from that list is as old as this, `OwnPaneFact::observe`) —
    /// and the preview lane.
    cockpit: Cockpit,
}

/// What [`Shell::start_runtime_with`] installs a runtime from: production's own parts
/// ([`Shell::start_runtime`]), or a test's.
struct RuntimeParts {
    /// The gather worker's one gatherer.
    gatherer: Box<dyn gather::Gatherer>,
    /// Its repository cache's clear-only handle.
    repo_cache_invalidator: agentlemancer_system::repo_cache::RepoCacheInvalidator,
    /// The shell's monotonic clock.
    elapsed: ElapsedSource,
    /// Starts the preview lane on the wake channel; `None` for a test shell with none.
    preview: Option<Box<dyn FnOnce(mpsc::Sender<Wake>) -> crate::preview_lane::PreviewLane>>,
    /// Starts the `gh` lane on the wake channel — called only when `[github] pull_requests` is
    /// on.
    github: Box<dyn FnOnce(mpsc::Sender<Wake>) -> crate::github_lane::GithubLane>,
    /// Starts the ledger lane on the wake channel; `None` for a test shell with none.
    ledger: Option<Box<dyn FnOnce(mpsc::Sender<Wake>) -> crate::ledger_lane::LedgerLane>>,
    /// The tick trace writer, if one was asked for.
    trace: Option<agentlemancer_system::tick_trace::TickTraceWriter>,
    /// The e2e probe, outside an e2e sandbox `None`.
    observer: Option<e2e_probe::Probe>,
}

/// The cockpit's state in the shell: what it lends the UI, and its two lanes.
#[derive(Debug, Default)]
struct Cockpit {
    /// Lent to every frame through [`UiView::cockpit`](agentlemancer_ui::UiView::cockpit).
    facts: agentlemancer_ui::CockpitFacts,
    /// The preview lane, `None` until the runtime starts one.
    preview: Option<crate::preview_lane::PreviewLane>,
    /// The target last sent to the lane with `Watch`, `None` after a `Stop` (R40).
    sent: Option<agentlemancer_core::preview::PreviewTarget>,
    /// Whether the lane has been seen gone (R34): never sent to again, said once.
    preview_gone: bool,
    /// The `gh` lane, `None` until the runtime starts one — and always `None` when
    /// `[github] pull_requests = false`: then no `gh` process ever starts (Q1 b).
    github: Option<crate::github_lane::GithubLane>,
    /// The ask last sent to the `gh` lane (R23, R40): another value is sent, the same one never.
    github_sent: Option<agentlemancer_core::github::GhAsk>,
    /// Whether the `gh` lane has been seen gone (R34): never sent to again, said once.
    github_gone: bool,
    /// The ledger lane (ADR-0050), `None` until the runtime starts one. The book it fills is
    /// `facts.ledger`.
    ledger: Option<crate::ledger_lane::LedgerLane>,
    /// The targets last sent to the ledger lane in a `Demand`: another set is sent, and on every
    /// accepted tick the same set again (a renewal changes nothing in the book).
    ledger_sent: Option<Vec<agentlemancer_core::ledger::LedgerTarget>>,
    /// The id of the newest demand sent.
    ledger_request: agentlemancer_core::ledger::LedgerRequestId,
    /// The accepted tick the last renewal was sent for.
    ledger_renewed_at: Option<ElapsedMillis>,
    /// Whether the ledger lane has been seen gone: never sent to again, said once.
    ledger_gone: bool,
}

impl TickRuntime {
    /// Posts to the real worker first, then announces that exact production request to J16.
    fn post_gather(&self, input: gather::GatherInput) {
        let request = input.request.id();
        // Read before the input is moved: the elapsed value this exact request was built with is
        // what lets J16 tell a request posted *after* an injected write from one already in
        // flight when that write landed (R55-T5-05).
        let elapsed = input.elapsed;
        self.worker.request(input);
        if let Some(observer) = &self.observer {
            observer.gather_requested(request, elapsed);
        }
    }
}

impl GatherWorker {
    /// Starts one worker owning the injected gatherer and returning results through `Wake`.
    fn spawn(gatherer: Box<dyn gather::Gatherer>, wake: mpsc::Sender<Wake>) -> Self {
        let (command, command_rx) = mpsc::channel::<GatherCommand>();
        std::thread::spawn(move || {
            let mut gatherer = gatherer;
            // The worker is the only thread that touches `gatherer` (and so the only thread that
            // runs `Ports` or the worker-owned caches). Requests, commits and discards all arrive
            // on this channel, in the order the UI observed them, and each is handled here.
            for command in command_rx {
                match command {
                    GatherCommand::Gather(input) => {
                        let envelope = gatherer.gather(*input);
                        // The one complete answer travels over the existing `Wake` channel as one
                        // value; a disconnected receiver costs a failed send and nothing else.
                        let _ = wake.send(Wake::Gathered(Box::new(envelope)));
                    }
                    GatherCommand::CommitSamples(request_id) => gatherer.commit_samples(request_id),
                    GatherCommand::DiscardSamples(request_id) => {
                        gatherer.discard_samples(request_id);
                    }
                    GatherCommand::Stop => {
                        // Everything queued before the stop request has already been received and
                        // handled in order; leave after it.
                        break;
                    }
                }
            }
        });
        Self { command }
    }

    /// Posts one owned gather request without waiting for its result.
    fn request(&self, input: gather::GatherInput) {
        let _ = self.command.send(GatherCommand::Gather(Box::new(input)));
    }

    /// Makes one accepted request's successful samples reusable by later gathers.
    fn commit_samples(&self, request_id: GatherRequestId) {
        let _ = self.command.send(GatherCommand::CommitSamples(request_id));
    }

    /// Forgets one stale request's successful samples before its replacement runs.
    fn discard_samples(&self, request_id: GatherRequestId) {
        let _ = self.command.send(GatherCommand::DiscardSamples(request_id));
    }
}

impl Drop for GatherWorker {
    fn drop(&mut self) {
        let _ = self.command.send(GatherCommand::Stop);
    }
}

/// Whether the loop keeps going.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    /// Wait for the next wake.
    Continue,
    /// The user asked to leave.
    Quit,
}

/// What handling one key or mouse event did, as [`Shell::serve_input`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Served {
    /// Whether the loop keeps going.
    flow: Flow,
    /// Whether the event reached past the UI's own state — an Intent acted on, a Portal
    /// designated, a Spellbook action settled, the Finder's late facts published — so what the
    /// next frame draws may have changed even where [`UiState`] did not.
    beyond_ui: bool,
}

/// Whether acting on `outcome` reaches past the UI's own state ([`Served::beyond_ui`]).
///
/// Exhaustive, no `_` arm: a new outcome must say whether it can change what is drawn behind the
/// UI's back.
const fn reaches_past_the_ui(outcome: &KeyOutcome) -> bool {
    match outcome {
        KeyOutcome::Ignored | KeyOutcome::Handled => false,
        KeyOutcome::Quit
        | KeyOutcome::DesignatePortal(_)
        | KeyOutcome::Act(_)
        | KeyOutcome::CreateWorktree { .. }
        | KeyOutcome::SurveySweep { .. }
        | KeyOutcome::SurveyPrune { .. }
        | KeyOutcome::RunPrune { .. }
        | KeyOutcome::Spellbook(_) => true,
    }
}

/// A frame that reached the terminal ([`Shell::drawn`]): its layout, and the UI state it was drawn
/// from — together, what a click queued behind a change landed on
/// ([`agentlemancer_ui::handle_mouse_as_drawn`]).
#[derive(Debug)]
struct Drawn {
    /// The frame's layout as drawn.
    layout: agentlemancer_ui::FrameLayout,
    /// The UI state it was drawn from.
    ui: UiState,
}

/// One input wake, kept apart from the "re-derive" and "reload" wakes so [`drain_wakes`] can
/// hold key and mouse events in a single sequence rather than splitting them into two.
///
/// The split into two vectors is exactly the bug this type exists to make impossible: a batch
/// containing a click followed by a keystroke must replay click-then-key, not every key before
/// every click, or the keystroke acts on the Card selected before the click rather than the one
/// the click just chose.
#[derive(Debug, Clone, PartialEq, Eq)]
enum InputEvent {
    /// The user pressed a key.
    Key(KeyEvent),
    /// The user clicked or scrolled the wheel.
    Mouse(MouseEvent),
}

/// What one call to [`drain_wakes`] found, ready for [`Shell::serve`] to act on.
struct Drained {
    /// The one complete worker result delivered in this batch, if any.
    gathered: Option<agentlemancer_core::tick_schedule::GatherEnvelope<gather::Gathered>>,
    /// A re-derive pass ([`Shell::pass`]) is owed.
    derive: bool,
    /// The strongest reason in this batch for posting another gather.
    gather_cause: Option<GatherCause>,
    /// Every periodic tick in this drained batch; cardinality is retained for trace diagnostics.
    tick_wakes: u64,
    /// `state.json` must be reloaded before that pass.
    reload: bool,
    /// Every key and mouse event, in the exact order they arrived.
    input: Vec<InputEvent>,
    /// Notices raised by wakes that carry their own report ([`Wake::InputFailed`],
    /// [`Wake::InputEnded`], [`Wake::WatchFailed`]) rather than changing what the pass does.
    notices: Vec<Notice>,
    /// The last focus change in the batch, if any ([`Wake::Focus`]).
    ///
    /// The *last*, not every one: focus is a level, so a burst of alt-tabs leaves the pane in
    /// exactly one of two states and replaying the intermediate ones would only cost redraws.
    focus: Option<PaneFocus>,
    /// How many shake beats arrived ([`Wake::Shake`]).
    ///
    /// Counted rather than coalesced into a flag: beats that piled up while the loop was busy
    /// must advance the animation by that many frames, so a slow tick ends the shake *early*
    /// instead of leaving it running (`ADR-0005`: a missed frame ends the animation).
    shakes: u8,
    /// Every preview reading delivered in this batch, in the order the lane sent them
    /// ([`Wake::Previewed`]).
    previewed: Vec<agentlemancer_core::preview::PreviewReading>,
    /// Every `gh` lane round delivered in this batch, in the order the lane sent them
    /// ([`Wake::Github`]).
    github: Vec<agentlemancer_core::github::GhRound>,
    /// Every creation the `n` key started that finished in this batch ([`Wake::Created`]), in
    /// the order they arrived. At most one is ever in flight, so at most one arrives.
    created: Vec<crate::creation::Finished>,
    /// Every sweep job answer delivered in this batch ([`Wake::Swept`]), in arrival order.
    swept: Vec<crate::sweep::SweepWake>,
    /// Every prune thread answer delivered in this batch ([`Wake::Pruned`]), in arrival order.
    pruned: Vec<crate::prune::PruneWake>,
    /// Every ledger lane wake delivered in this batch ([`Wake::Ledger`]), in the order the lane
    /// sent them: an answer always precedes a `Dirty` drained after it, and a `Dirty` precedes the
    /// answer of a read begun after it.
    ledger: Vec<agentlemancer_core::ledger_driver::LedgerWake>,
    /// Every Spell file worker answer delivered in this batch ([`Wake::Spell`]), in arrival order.
    spell: Vec<crate::spell_steps::SpellWake>,
    /// Every Spell catalog scan answer delivered in this batch ([`Wake::SpellCatalog`]).
    spell_catalog: Vec<crate::spell_catalog::CatalogAnswer>,
    /// Every executable repository-ask answer delivered in this batch ([`Wake::SpellRepo`]).
    spell_repo: Vec<crate::spell_repo::RepoAnswer>,
}

/// Drains `first` and everything already queued behind it on `woken`, coalescing repeats
/// ([`Shell::serve`]'s doc comment) while preserving the arrival order of key and mouse events.
///
/// A free function independent of [`Shell`] on purpose: draining is pure sequencing over the
/// channel, so it is testable without a real store, event log, or terminal.
fn drain_wakes(first: Wake, woken: &mpsc::Receiver<Wake>) -> Drained {
    let mut drained = Drained {
        gathered: None,
        derive: false,
        gather_cause: None,
        tick_wakes: 0,
        reload: false,
        input: Vec::new(),
        notices: Vec::new(),
        focus: None,
        shakes: 0,
        previewed: Vec::new(),
        github: Vec::new(),
        created: Vec::new(),
        swept: Vec::new(),
        pruned: Vec::new(),
        ledger: Vec::new(),
        spell: Vec::new(),
        spell_catalog: Vec::new(),
        spell_repo: Vec::new(),
    };

    for wake in std::iter::once(first).chain(woken.try_iter()) {
        match wake {
            Wake::Gathered(snapshot) => drained.gathered = Some(*snapshot),
            Wake::Tick => {
                drained.derive = true;
                drained.gather_cause.get_or_insert(GatherCause::Tick);
                drained.tick_wakes = drained.tick_wakes.saturating_add(1);
            }
            Wake::Events => {
                drained.derive = true;
                drained.gather_cause = Some(GatherCause::FilesChanged);
            }
            Wake::State => {
                drained.reload = true;
                drained.derive = true;
                drained.gather_cause = Some(GatherCause::FilesChanged);
            }
            Wake::Key(key) => drained.input.push(InputEvent::Key(key)),
            Wake::Mouse(mouse) => drained.input.push(InputEvent::Mouse(mouse)),
            Wake::Focus(focus) => drained.focus = Some(focus),
            Wake::InputFailed(detail) => drained.notices.push(input_failed(&detail)),
            Wake::InputEnded(detail) => drained.notices.push(input_ended(&detail)),
            Wake::WatchFailed(detail) => {
                drained.notices.push(degradation(
                    NoticeScope::EventLog,
                    "watcher failed",
                    &detail,
                ));
            }
            Wake::Shake => drained.shakes = drained.shakes.saturating_add(1),
            // A frame owes nothing but the draw every wake ends in: no pass, no gather.
            Wake::Frame => {}
            Wake::Previewed(reading) => drained.previewed.push(reading),
            Wake::Github(round) => drained.github.push(round),
            Wake::Created(finished) => drained.created.push(*finished),
            Wake::Swept(wake) => drained.swept.push(*wake),
            Wake::Pruned(wake) => drained.pruned.push(*wake),
            Wake::Ledger(wake) => drained.ledger.push(*wake),
            Wake::Spell(wake) => drained.spell.push(*wake),
            Wake::SpellCatalog(answer) => drained.spell_catalog.push(*answer),
            Wake::SpellRepo(answer) => drained.spell_repo.push(*answer),
        }
    }

    drained
}

/// How the terminal stands when the cockpit ([`run`]) exits with an error — what `dispatch`
/// reads to decide whether it may hold the pane open on the message (bugfix-1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalAtExit {
    /// Nothing was changed: the error came before `TerminalSession::init`, or `init`'s first
    /// step, raw mode, was refused.
    Untouched,
    /// The terminal was changed and the **full** restore then returned `Ok`.
    Restored,
    /// The full restore failed, so the terminal may still be raw or on the alternate screen.
    Uncertain,
}

/// An error exit of the cockpit: the error to report, and how it left the terminal.
#[derive(Debug)]
pub struct CockpitError {
    /// What went wrong, reported as every other command's error is.
    pub error: anyhow::Error,
    /// Whether the terminal is back in the user's hands.
    pub terminal: TerminalAtExit,
}

/// Starts the sidebar and runs until the user quits.
///
/// # Errors
///
/// Anything that makes the sidebar impossible or dishonest to run: an unresolvable data dir, a
/// `state.json` that is corrupt or from a newer agentlemancer (which is reported and **never**
/// overwritten — `docs/acceptance/persistence.feature`), an event root that cannot be opened,
/// or a terminal that cannot be taken over or handed back — each with the [`TerminalAtExit`] it
/// left behind.
pub fn run() -> Result<(), CockpitError> {
    let shell = Shell::open().map_err(|error| CockpitError {
        error,
        terminal: TerminalAtExit::Untouched,
    })?;

    install_panic_hook();
    let terminal = match TerminalSession::init() {
        Ok(terminal) => terminal,
        Err(error) => return Err(refused_init(error, terminal::restore_terminal)),
    };
    run_taken(shell, terminal)
}

/// What a refused `TerminalSession::init` left the terminal as: untouched when raw mode itself
/// was refused; otherwise `restore` — the full [`terminal::restore_terminal`] in production — is
/// run on top of `init`'s own partial rollback, because a failed step may still have written some
/// of its bytes, and only the full sequence counts as handing the terminal back.
fn refused_init(
    error: agentlemancer_ui::TerminalError,
    restore: impl FnOnce() -> Result<(), agentlemancer_ui::TerminalError>,
) -> CockpitError {
    // Exhaustive, no `_` arm. `init` only ever answers `Setup`; any other variant is treated as
    // the conservative case, a terminal that may have been changed.
    let changed = match &error {
        agentlemancer_ui::TerminalError::Setup {
            step: agentlemancer_ui::SetupStep::RawMode,
            ..
        } => false,
        agentlemancer_ui::TerminalError::Setup {
            step: agentlemancer_ui::SetupStep::AfterRawMode,
            ..
        }
        | agentlemancer_ui::TerminalError::Restore { .. }
        | agentlemancer_ui::TerminalError::Draw { .. }
        | agentlemancer_ui::TerminalError::Input { .. } => true,
    };
    if !changed {
        return CockpitError {
            error: error.into(),
            terminal: TerminalAtExit::Untouched,
        };
    }
    match restore() {
        Ok(()) => CockpitError {
            error: error.into(),
            terminal: TerminalAtExit::Restored,
        },
        Err(restore) => CockpitError {
            error: anyhow::Error::new(error).context(restore),
            terminal: TerminalAtExit::Uncertain,
        },
    }
}

/// Everything after `TerminalSession::init`: the watchers, the ticker and the input reader
/// started, then the one exit path ([`leave_taken`]).
fn run_taken(mut shell: Shell, terminal: TerminalSession) -> Result<(), CockpitError> {
    let (wake, woken) = mpsc::channel();
    shell.wake = Some(wake.clone());
    let watchers = watch::start(shell.log.root(), shell.store.state_path(), wake.clone());
    let _watchers = match watchers {
        Ok(watchers) => Some(watchers),
        Err(error) => {
            shell.note(degradation(
                NoticeScope::EventLog,
                "file watchers unavailable",
                &format!(
                    "expected to watch {:?}, found: {error}; \
                     changes are still picked up by the ~1s tick",
                    watch::watched(shell.log.root(), shell.store.state_path())
                ),
            ));
            None
        }
    };
    let ticker = poll::spawn_ticker(wake.clone(), TICK_INTERVAL);
    let input = poll::spawn_input_reader(wake.clone(), KEY_POLL_INTERVAL);

    leave_taken(RunningCockpit {
        shell,
        terminal,
        wake,
        woken,
        input: Some(input),
        ticker: Some(ticker),
        frames: None,
    })
}

/// How long a pending effect waits for the installed tick that shows its result before it is
/// dropped with nothing drawn (its outcome's notices already said what happened).
const EFFECT_WAIT_MILLIS: i64 = 15_000;

#[cfg(test)]
thread_local! {
    /// How many frames this test thread settled before a paint ([`Shell::settle_before_paint`]):
    /// what lets a test prove a settle precedes **each** draw of one `draw_then_reconcile`, the
    /// redraw after a lane reconcile included. Compiled only into tests; nothing reads it in the
    /// product.
    static SETTLES_BEFORE_PAINT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What an effect that waits for an install is waiting to see.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EffectWatch {
    /// A Card in this pane that is not Dead.
    Pane(PaneId),
    /// This Card, Dead.
    Dead(agentlemancer_core::domain::CardId),
}

/// An effect an outcome earned, waiting for the installed tick that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingEffect {
    /// Which effect it is.
    kind: agentlemancer_ui::EffectKind,
    /// What it waits to see.
    watch: EffectWatch,
    /// When the outcome landed.
    asked: agentlemancer_core::domain::Timestamp,
}

/// The intents whose outcome can earn an own-row effect (`ADR-0054`), read off the intent
/// before `plan` consumes it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EffectIntent {
    /// A fresh Session: `Summon` or `SummonWithChamber`.
    Summon,
    /// A resumed Session.
    Resurrect,
    /// A Slay of this Card.
    Slay(agentlemancer_core::domain::CardId),
}

impl EffectIntent {
    /// The effect `intent` can earn, exhaustive with no `_` arm so a new intent is classified.
    fn of(intent: &Intent) -> Option<Self> {
        match intent {
            Intent::Summon { .. } | Intent::SummonWithChamber { .. } => Some(Self::Summon),
            Intent::Resurrect { .. } => Some(Self::Resurrect),
            Intent::Slay { card, .. } => Some(Self::Slay(card.clone())),
            Intent::Jump { .. }
            | Intent::Call { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom
            | Intent::Sweep { .. } => None,
        }
    }
}

/// Whether `intent`'s outcome is a removal-class report — ranked as progress in the footer beside
/// the sweep's (`ADR-0054`): a worktree's removal, the post-Bury offer's removal and a sweep.
/// Exhaustive, no `_` arm.
fn is_progress_intent(intent: &Intent) -> bool {
    match intent {
        Intent::RemoveWorktree { .. }
        | Intent::ForceRemoveWorktree { .. }
        | Intent::ArchiveWorktree { .. }
        | Intent::Sweep { .. } => true,
        Intent::Summon { .. }
        | Intent::Resurrect { .. }
        | Intent::Jump { .. }
        | Intent::Call { .. }
        | Intent::Slay { .. }
        | Intent::Bury { .. }
        | Intent::Undo { .. }
        | Intent::Raise { .. }
        | Intent::Rename { .. }
        | Intent::SetFold { .. }
        | Intent::AddCrypt { .. }
        | Intent::HideCrypt { .. }
        | Intent::UnhideCrypt { .. }
        | Intent::GoToChamber { .. }
        | Intent::Zoom
        | Intent::SummonWithChamber { .. } => false,
    }
}

/// The next wake: the frame clock's and every other producer's, or — when nothing is queued and a
/// one-shot cosmetic deadline is pending (a tip's turn, the mascot's next drawn change) — the
/// timeout that stands for the deadline, answered as [`Wake::Frame`] (a draw, no pass, no gather).
/// No thread is started for a deadline; with none, this is a plain blocking `recv`.
fn next_wake(
    woken: &mpsc::Receiver<Wake>,
    deadline: Option<agentlemancer_core::domain::Timestamp>,
) -> Result<Wake, mpsc::RecvError> {
    let Some(at) = deadline else {
        return woken.recv();
    };
    let wait = at
        .as_millis()
        .saturating_sub(clock::now().as_millis())
        .max(0);
    match woken.recv_timeout(std::time::Duration::from_millis(
        u64::try_from(wait).unwrap_or(0),
    )) {
        Ok(wake) => Ok(wake),
        Err(mpsc::RecvTimeoutError::Timeout) => Ok(Wake::Frame),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err(mpsc::RecvError),
    }
}

/// Starts or stops the animation frame clock after a frame (`ADR-0041`): held exactly while the
/// state just drawn moves with the clock alone ([`Shell::animating`]), so the loop wakes every
/// [`agentlemancer_ui::FRAME_MILLIS`] then and not at all otherwise. Stopping drops the clock rather
/// than joining it: the thread notices within one frame and the next frame is never waited on.
fn animate(shell: &Shell, frames: &mut Option<poll::Stopper>, wake: &mpsc::Sender<Wake>) {
    match (shell.animating(), frames.is_some()) {
        (true, false) => {
            let interval = std::time::Duration::from_millis(
                u64::try_from(agentlemancer_ui::FRAME_MILLIS).unwrap_or(100),
            );
            *frames = Some(poll::spawn_frames(wake.clone(), interval));
        }
        (false, true) => *frames = None,
        (true, true) | (false, false) => {}
    }
}

/// The cockpit once the terminal is taken, as [`leave_taken`] orders it.
///
/// The seam exists for one test (the exit path's order, `exit_path_tests`): production has the
/// one implementation, [`RunningCockpit`]; the test's stand-in records the order of the calls.
/// It is not a seam over crossterm — `restore` is the whole `TerminalSession::restore`.
trait TakenCockpit {
    /// Starts the runtime's workers; the only failure is `worker_ports`' adapters.
    fn start_runtime(&mut self) -> anyhow::Result<()>;
    /// Draws the first frame and serves wakes until the user quits; answers the last draw's
    /// result.
    fn serve(&mut self) -> anyhow::Result<()>;
    /// Stops the input reader and waits for it, so no read is in flight once this returns.
    fn stop_input_reader(&mut self);
    /// Stops the ticker.
    fn stop_ticker(&mut self);
    /// Drains and stops the runtime's workers.
    fn shutdown_runtime(&mut self);
    /// Hands the terminal back, fully.
    fn restore(self) -> Result<(), agentlemancer_ui::TerminalError>;
}

/// The one exit every path after `TerminalSession::init` takes, success or error: stop and join
/// the input reader, stop the ticker, shut the runtime down, then restore the terminal.
///
/// The reader is stopped *before* the terminal is handed back and waited for (`stop` joins), so
/// no read is in flight while the restore runs: without the join it could still be inside a
/// bounded `read_event`, swallowing an input meant for the user's own shell or reading from a
/// half-restored terminal. Restore first, then report: a draw or start error is worth telling the
/// user about, but not at the cost of leaving their shell in raw mode. A failed restore is the
/// error reported, with what failed before it as its cause.
fn leave_taken(mut cockpit: impl TakenCockpit) -> Result<(), CockpitError> {
    let outcome = cockpit.start_runtime().and_then(|()| cockpit.serve());

    cockpit.stop_input_reader();
    cockpit.stop_ticker();
    cockpit.shutdown_runtime();

    match (cockpit.restore(), outcome) {
        (Ok(()), Ok(())) => Ok(()),
        (Ok(()), Err(error)) => Err(CockpitError {
            error,
            terminal: TerminalAtExit::Restored,
        }),
        (Err(restore), Ok(())) => Err(CockpitError {
            error: restore.into(),
            terminal: TerminalAtExit::Uncertain,
        }),
        (Err(restore), Err(error)) => Err(CockpitError {
            error: error.context(restore),
            terminal: TerminalAtExit::Uncertain,
        }),
    }
}

/// The production [`TakenCockpit`]: the shell, the taken terminal, and the threads feeding it.
struct RunningCockpit {
    /// Everything the loop carries between wakes.
    shell: Shell,
    /// The terminal `init` took.
    terminal: TerminalSession,
    /// Handed to the runtime when it starts.
    wake: mpsc::Sender<Wake>,
    /// Every wake the loop serves.
    woken: mpsc::Receiver<Wake>,
    /// The input reader, until it is stopped.
    input: Option<poll::Stopper>,
    /// The ticker, until it is stopped.
    ticker: Option<poll::Stopper>,
    /// The animation frame clock, while anything on screen moves (`ADR-0041`).
    frames: Option<poll::Stopper>,
}

impl TakenCockpit for RunningCockpit {
    fn start_runtime(&mut self) -> anyhow::Result<()> {
        // Startup is a request, never an inline gather. The diagnostic frame is drawable
        // immediately.
        self.shell.start_runtime(self.wake.clone())
    }

    fn serve(&mut self) -> anyhow::Result<()> {
        let Self {
            shell,
            terminal,
            woken,
            wake,
            frames,
            ..
        } = self;
        let mut result = shell.redraw(terminal);
        shell.finish_trace_frame(result.is_ok());
        animate(shell, frames, wake);

        while let Ok(first) = next_wake(woken, shell.ui.next_deadline()) {
            if shell.serve(first, woken, &|| terminal.size().ok()) == Flow::Quit {
                shell.finish_trace_quit();
                break;
            }
            result = shell.redraw(terminal);
            shell.finish_trace_frame(result.is_ok());
            animate(shell, frames, wake);
        }
        // Dropped, not joined: the clock notices within one frame, and the loop is leaving.
        frames.take();
        result.map_err(Into::into)
    }

    fn stop_input_reader(&mut self) {
        if let Some(input) = self.input.take() {
            input.stop();
        }
    }

    fn stop_ticker(&mut self) {
        if let Some(ticker) = self.ticker.take() {
            ticker.stop();
        }
    }

    fn shutdown_runtime(&mut self) {
        self.shell.shutdown_runtime();
    }

    fn restore(self) -> Result<(), agentlemancer_ui::TerminalError> {
        self.terminal.restore()
    }
}

/// Everything the loop carries between wakes.
struct Shell {
    /// The three ports plus the `git` probe.
    ports: Ports,
    /// agentlemancer's own tracking store.
    store: Store,
    /// The hook event log.
    log: EventLog,
    /// How far the log has been read.
    cursor: Cursor,
    /// The order-tolerant fold of every event read so far.
    folded: FoldedEvents,
    /// The user's persisted choices, as last reconciled or reloaded.
    tracking: TrackingState,
    /// The last frame's truth. Keystrokes act on this, so they act on what is on screen.
    derived: Derived,
    /// The Catalog, refreshed when the search overlay opens.
    catalog: CatalogView,
    /// Selection, overlay, flash.
    ui: UiState,
    /// One-at-a-time Spell process, transcript, and spawn replacement state, and the Spell files'
    /// coordinator (`ADR-0057`).
    spells: crate::spell::SpellRuns,
    /// Resolved once with the rest of startup paths; environment changes cannot move an open run.
    spells_dir: PathBuf,
    /// What a Spell file's Step threads read from the configuration, resolved once at startup.
    spell_services: crate::spell_steps::SpellServices,
    /// Where `gentle integration install wezterm` writes the bridge module, resolved once at startup
    /// (`None` when agentlemancer's config directory could not be). Its version line is read at each
    /// Jump — never cached, so an install or upgrade while agentlemancer runs counts at the next one —
    /// to decide whether the Jump may ask `WezTerm` to raise another window (`ADR-0036`).
    bridge_module: Option<PathBuf>,
    /// A Jump's raise request waiting for the client's report (`ADR-0038`); its whole lifecycle is
    /// [`RaiseWatch`], tested on its own with time as data.
    raise_watch: RaiseWatch,
    /// The cross-window raise a Spell's final focus asked of the bridge, waiting for the client's report.
    spell_raise: Option<PendingSpellRaise>,
    /// This frame's degradations.
    notices: Notices,
    /// Degradations with no tick to clear them.
    standing: Vec<Notice>,
    /// How many standing degradations were recorded past [`MAX_STANDING_NOTICES`] — counted so
    /// the cap can say how much it is not listing, rather than merely that it is capping.
    dropped_notices: usize,
    /// Every failure of the most recent action — and every degradation it worked around — kept
    /// on screen past its one-line flash.
    ///
    /// Replaced wholesale by the next action, so it always describes exactly one action — and
    /// holds *all* of that action's failures, because a Rename whose alias save failed and whose
    /// native write-through also failed has two things wrong with it, not one. A Portal
    /// arrival that fell back to the right edge lands here too: it is not a failure (the pane
    /// arrived), but it is agentlemancer having done something other than what the config asked for,
    /// which must not be silent.
    action_failures: Vec<Notice>,
    /// The tick counter. Per-run, never persisted.
    tick: u64,
    /// `config.toml`, loaded once at startup (`Self::open`) and held for the rest of the run —
    /// there is no reload, unlike `state.json`, because nothing currently watches it for
    /// changes. Threaded into [`execute::Effects`] on every [`Self::act`].
    config: Config,
    /// `config.toml`'s `[worktrees] hide`, compiled once at load and handed to every gather.
    hide: crate::hide::HideSet,
    /// The `n` key's creation seat (`ADR-0044`): the one creation in flight, its runner, and
    /// `[worktrees] path`, read once at startup.
    creation: crate::creation::Seat,
    /// `R`'s sweep seat (`ADR-0045`): the survey and the run in flight, and the runner and
    /// spawner that do the git work off the UI thread.
    sweep: crate::sweep::Seat,
    /// The prune's seat (`ADR-0056`): the survey and the run, one at a time, off the UI thread.
    prune: crate::prune::Seat,
    /// agentlemancer's own data directory, kept so the two sidecars beside `state.json`
    /// (`crate::sidecar`) can be re-read and rewritten without resolving a path twice.
    data_dir: PathBuf,
    /// The user's home directory, resolved **once** here at construction
    /// (`paths::home().ok()`) and carried unchanged onto every tick's [`TickSnapshot::home`] —
    /// never a per-tick environment read (contract ruling, CONTEXT.md "Crypt": `reconcile`'s `~`
    /// Crypt title is the only thing that reads this). `None` when it could not be resolved,
    /// which simply means no folder is ever read as `~`.
    home: Option<PathBuf>,
    /// The Portal, re-read from the sidecar every pass.
    ///
    /// Re-read rather than watched: `gentle portal` (or a `WezTerm` keybinding running it) writes that
    /// file from *another process*, and the file lives in the data dir, which the watcher does
    /// see — but the watcher's classifier deliberately reports only `state.json` from there, so
    /// this stays a plain per-tick read of a two-field file. Latency is one tick, which is the
    /// same latency everything else in the sidebar has.
    portal: Portal,
    /// The last sidecar read error, so a permanently unreadable sidecar reports **once** rather
    /// than once per tick. `None` while the sidecar reads cleanly.
    portal_error: Option<String>,
    /// Which kinds of refusal have already explained themselves in full
    /// ([`HintMode::Once`]). Loaded at startup and written only when a new kind is shown.
    hints: Hints,
    /// This tick's pane observations, kept for the Portal picker — the one thing on screen
    /// that is not derived from Cards (see [`UiView::panes`](agentlemancer_ui::UiView::panes)).
    panes: Vec<PaneObservation>,
    /// This tick's process observations, kept only to recompute [`Self::occupants`] — nothing
    /// else in the shell needs them a second time, since `reconcile` already consumed its own
    /// copy while producing [`Self::derived`].
    processes: Vec<ProcessObservation>,
    /// "Who lives there" for every pane in [`Self::panes`], recomputed alongside it every pass
    /// (see [`pane_occupants`]) — threaded into every [`UiView`] as
    /// [`UiView::occupants`](agentlemancer_ui::UiView::occupants) for the Portal picker.
    occupants: Vec<PaneOccupant>,
    /// This tick's **Lineage** resolution (`ADR-0012`), kept only so [`Self::refresh_catalog`]
    /// can join the Finder's `superseded` badge onto it without a second
    /// [`agentlemancer_core::lineage::resolve`] pass or a second read of every harness's files —
    /// [`Self::derived`]'s Cards already carry the same answer, this is the same resolution that
    /// produced it. One tick stale by the time the Finder opens, exactly like every other field
    /// here that is not re-read for it.
    lineage: agentlemancer_core::lineage::LineageResolution,
    /// The last Card whose pane this run read the screen of — screen corroboration's fairness
    /// cursor (`ADR-0013`).
    ///
    /// Read and written in exactly one place ([`Self::corroborate_screens`]) and never persisted:
    /// it decides only *which* of several equally eligible panes a capped tick reads first, so a
    /// restart forgetting it costs one tick's ordering and nothing else. `None` until this run has
    /// probed anything, which is what makes the very first probing tick start at the top.
    screen_cursor: Option<agentlemancer_core::domain::CardId>,
    /// This TUI process's own pane, read once from `$WEZTERM_PANE` at startup — `None` when it
    /// could not be determined. Threaded into every [`UiView`] so the picker excludes it (FIX 5);
    /// [`Self::act`] also refuses a rotation whose Portal equals it, defense in depth.
    own_pane: Option<PaneId>,
    /// The mux's standing report that this pane may draw only so wide (`ADR-0025`'s 2026-09-08
    /// addendum): installed with every worker snapshot, `None` until one says otherwise. Read by
    /// [`Self::draw_columns`], which every draw and every mouse hit-test goes through, and said
    /// once as a notice when it first engages — a sidebar drawn narrower than its pty is a fact
    /// the user is owed, together with the remedy.
    draw_limit: Option<DrawLimit>,
    /// Whether the tracking data in memory is newer than what is on disk because the last
    /// `SaveTracking` **failed** (`ADR-0020` D4, amended 2026-09-08).
    ///
    /// A failed save leaves the user's just-made choice standing in memory (D4's own promise),
    /// but `state.json` still holds the *previous* state. [`Self::reload_tracking`] exists for
    /// the honest case where **another** agentlemancer wrote `state.json`; while this flag is set it
    /// must not run, or it would read that stale on-disk copy back over the user's live choice
    /// and silently undo it — measured on Linux as the cause of J16's cross-platform flake
    /// (a read-only data dir makes every save fail and `inotify` then floods reload wakes; macOS
    /// `FSEvents` simply did not deliver them inside the test window). Set true on a failed
    /// tracking save, cleared on a successful one and on a genuine reload.
    tracking_unsaved: bool,
    /// Every spawn agentlemancer performed and still remembers — the run's own
    /// [`SpawnReceipt`]s (`ADR-0007`), pruned at the head of every [`Self::pass`].
    ///
    /// **In memory, per run, never persisted.** A receipt's whole life is
    /// [`SPAWN_RECEIPT_VALIDITY_MILLIS`](agentlemancer_core::reconcile::SPAWN_RECEIPT_VALIDITY_MILLIS),
    /// which is shorter than the restart that would need it, and the data-dir layout is a one-way
    /// door — so this is not a third sidecar (`crate::sidecar`, `ADR-0007`).
    ///
    /// Two readers, one rule (`SpawnReceipt::is_fresh`): [`Self::just_spawned`] answers the
    /// keystroke that is about to be planned, and `gather` carries the list onto the tick's
    /// snapshot for `reconcile`'s Rule D. Written in exactly one place — [`Self::act`], adopting
    /// what `execute` reported — so a receipt can never exist for a spawn that did not happen.
    spawns: Vec<SpawnReceipt>,
    /// Every **completed** action that reached a Card's pane since the last accepted tick, in the
    /// order it happened (Q7 seq 4, `ADR-0029`).
    ///
    /// Written only where an action is known to have landed ([`Self::act`], plus the arming the UI
    /// just performed) and consumed whole by the next installed snapshot — the shell records each
    /// reach as plain fact and filters nothing, because which of them is *attendance* is
    /// [`Reach::is_attendance`]'s decision in the core, pinned by a test rather than by which
    /// actions this file happened to forward.
    ///
    /// This list is the shell-side half of attendance and the only place a unit test can pin
    /// which completed action became which [`Reach`](agentlemancer_core::reconcile::Reach) without
    /// a live mux.
    reached: Vec<agentlemancer_core::reconcile::Reached>,
    /// Each Session's greatest delivery position **at the end of the initial backfill**
    /// (Q8 seq 3): captured once by [`Self::backfill`] and fed unchanged onto every later tick,
    /// never re-read from the live fold — a watermark that moved with each new edge would mark
    /// the very next turn-end as already seen and hide the Done the operator is owed.
    /// `None` until the backfill has been read, which reads every unmarked edge as seen.
    delivery_watermark: Option<
        std::collections::BTreeMap<
            agentlemancer_core::domain::CardId,
            agentlemancer_core::events_fold::DeliveryIndex,
        >,
    >,
    /// The terminal size the last frame was drawn into, so [`Self::enrich_finder`] can ask the
    /// renderer which Finder rows are **actually on screen**, and [`Self::planned_fact_rows`]
    /// which worktree rows the list viewport showed.
    ///
    /// Both dimensions, because the footer's height depends on the width it wrapped its text to
    /// and the Finder's body is what is left over
    /// ([`agentlemancer_ui::finder_body_height`]) — a height alone is one to three
    /// rows out, which is one or two whole Finder cards.
    ///
    /// Written in [`Self::redraw`], from the size that frame used, and read one tick later. It is
    /// a fact about a frame that already happened, which is the only honest thing a remembered
    /// size can be: a resize between the two costs one tick of probing the wrong rows, and the
    /// tick after it probes the right ones.
    finder_frame_size: (u16, u16),
    /// The last frame that reached the terminal — what the screen shows until the next draw
    /// lands — or `None` when the last draw failed (the screen is then not known).
    ///
    /// Written by [`Self::draw_then_reconcile`]; read by [`Self::on_mouse`] for a mouse event
    /// queued behind an earlier input of its batch that changed what is drawn, which is
    /// hit-tested against this frame because it is the one the user clicked on
    /// ([`agentlemancer_ui::handle_mouse_as_drawn`], Arc 17 final F-1).
    drawn: Option<Drawn>,
    /// Run-local identity of the current refreshed Finder opening.
    ///
    /// Worker results carry the value captured with their request. A result for a closed or
    /// replaced opening is ignored rather than entering the new `CatalogView`'s cache.
    finder_opening: crate::gather::FinderOpeningId,
    /// The wake channel, so an action can start a bounded shake ([`poll::spawn_shake`]).
    ///
    /// `None` until [`run`] has built the channel: [`Self::open`] runs before it, and a refusal
    /// during startup would simply not shake, which is honest — there is no frame to shake in
    /// yet either.
    wake: Option<mpsc::Sender<Wake>>,
    /// The refusal shake's one producer: the thread posting its [`Wake::Shake`] beats
    /// ([`poll::spawn_shake`]). Held so it can be stopped the moment the UI no longer holds the
    /// shake — cancelled by an overlay, a resize, a lost focus or a hidden row (Rule C), never left
    /// to run out. `None` while no shake runs.
    shake_stop: Option<poll::Stopper>,
    /// Effects an outcome earned that wait for the installed tick showing their result — a clean
    /// arrival's pane, a delivered Slay's Dead Card — each dropped after [`EFFECT_WAIT_MILLIS`]
    /// with nothing drawn (`ADR-0054`).
    pending_effects: Vec<PendingEffect>,
    /// Every Raised Card's **linked** worktree this tick, keyed by `CardId`
    /// ([`agentlemancer_core::reconcile::Derived::linked_chamber_of`]): Rule G's own ownership,
    /// restricted to linked worktrees, so the main checkout is never in it (`ADR-0031`).
    ///
    /// Recomputed at the head of every [`Self::pass`] from the `Derived` it just accepted, so it
    /// can never disagree with the rows Rule G produced. Handed to [`Self::plan_facts`] for
    /// [`Intent::ArchiveWorktree`] (`PlanFacts::chamber_of`).
    chamber_of: std::collections::BTreeMap<
        agentlemancer_core::domain::CardId,
        agentlemancer_core::domain::ChamberId,
    >,
    /// When this process first saw each Card in its current state (`ADR-0031`'s section order,
    /// design R1): shell memory, never persisted, fed every accepted tick and read by the two
    /// sections through [`UiView::since`](agentlemancer_ui::UiView::since). A test shell with no
    /// runtime has no clock and leaves it empty, so every Card ties and the tree order stands.
    since: agentlemancer_ui::StateSince,
    /// The go-to picker's focus counter and its bridge-versus-tick rule (`ADR-0031` "Ranking"):
    /// shell memory, never persisted. The ranking it numbers lives on
    /// [`UiState::note_focus`](agentlemancer_ui::UiState::note_focus).
    focus: FocusClock,
    /// The one-step undo memory a successfully persisted Bury or header-key project hide leaves
    /// behind (`ADR-0020`, D3; `ADR-0031`, R3). Lives only here — never `state.json` — so it dies
    /// with the process, and holds only the latest such write: the next successful one replaces
    /// it, and one `u` consumes it.
    undo: Option<UndoCandidate>,
    /// The removal write: `Command::RemoveWorktree`'s and `Command::RemoveRequestedWorktree`'s
    /// port (`ADR-0020`, `ADR-0043`) — one of agentlemancer's four git writes — lent to every
    /// action's `Effects`.
    worktree_remover: Box<dyn agentlemancer_core::ports::WorktreeRemover>,
    /// The branch write: `git branch -D` behind a proven-merged removal (`ADR-0043`), lent to
    /// every action's `Effects`.
    branch_deleter: Box<dyn agentlemancer_core::ports::BranchDeleter>,
    /// The latest reconcile's Sessions with no Card that are not observed Dead (`ADR-0043`):
    /// the removal's L21 gate and `ADR-0020`'s offer read it; nothing draws it.
    uncarded_agents: Vec<agentlemancer_core::domain::UncardedAgent>,
    /// Rule L1's confirmed pids of the latest reconcile's folderless Claude Code Sessions
    /// (`ADR-0043`'s 2026-11-16 amendment): the removal reads their working folders at its decision
    /// through `ports.fd_probe`; nothing draws or stores them, and the folders are never kept.
    working_folder_pids: std::collections::BTreeMap<
        agentlemancer_core::domain::CardId,
        Vec<agentlemancer_core::ports::Pid>,
    >,
    /// The `reach` of every Harness the latest reconcile's snapshot observed (`ADR-0043`): the
    /// removal's gate 6c reads whether the Catalog that bounds `uncarded_agents` was read.
    catalogs: Vec<(
        agentlemancer_core::domain::HarnessKind,
        agentlemancer_core::ports::HarnessReach,
    )>,
    /// Present only in a running sidebar; injected unit-test shells retain synchronous `pass()`.
    runtime: Option<TickRuntime>,
}

/// The one monotonic, in-memory counter the go-to picker's ranking is numbered from (`ADR-0031`
/// "Ranking"), plus the two facts the client's focus readings are judged against (`ADR-0038`).
///
/// Every accepted tick's `FocusReading::Known` takes the next number when the tick is accepted. The
/// bridge's focus feed is retired (`ADR-0025`'s 2026-11-13 amendment): `wezterm cli list-clients` is the
/// only source of a focused pane id, so nothing else is numbered and no wall-clock value is ever read.
#[derive(Debug, Default)]
struct FocusClock {
    /// The last number handed out — `FocusSeq::default()` before the first.
    issued: agentlemancer_ui::FocusSeq,
    /// The highest gather request posted so far, delivered or not: the one freshness clock of the touch and
    /// of the raise report — a reading whose gather was requested at or before it may predate what it is
    /// judged against.
    posted: Option<GatherRequestId>,
    /// The last accepted tick's reading; `None` before the first (read as [`FocusReading::NoClients`]).
    last: Option<FocusReading>,
}

impl FocusClock {
    /// The next number: what the observation arriving now takes.
    fn next(&mut self) -> agentlemancer_ui::FocusSeq {
        self.issued = self.issued.next();
        self.issued
    }

    /// A gather was posted: the barrier moves up to it.
    fn gather_posted(&mut self, request: GatherRequestId) {
        self.posted = Some(self.posted.map_or(request, |posted| posted.max(request)));
    }

    /// The reading the latest accepted tick carried.
    fn last_reading(&self) -> FocusReading {
        self.last.unwrap_or(FocusReading::NoClients)
    }
}

/// A cross-window raise a Spell's final focus asked of the bridge, waiting for the client's report
/// (`ADR-0038`): the transcript says what the client reports — never that a window was raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingSpellRaise {
    asked: crate::spell_steps::AskedRaise,
    report: agentlemancer_core::raise::RaiseReport,
}

/// A Jump's (or a landing's) request to raise another window, waiting for the client's report
/// (`ADR-0038`). Two consecutive fresh `list-clients` readings naming the pane inside
/// [`agentlemancer_core::raise::RAISE_REPORT_MILLIS`] replace the flash with `reported`; the deadline replaces it
/// with `unreported`. Neither says a window was raised.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingRaise {
    /// The wait itself, time as data.
    report: agentlemancer_core::raise::RaiseReport,
    /// The Jump's own flash: the verdict words replace it only while it is still the one up.
    shown: Flash,
    /// The words when the client reports the pane focused (`execute::reported`).
    reported: ActionOutcome,
    /// The words when it does not (`execute::unreported`).
    unreported: ActionOutcome,
}

/// The whole lifecycle of a raise report (`ADR-0038`), time as data: a Jump [starts](Self::start) it, a key
/// [cancels](Self::cancel) it, and each accepted tick's reading [delivers](Self::deliver) to it. A key, a newer
/// flash or the verdict ends the wait.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RaiseWatch {
    /// The raise waiting for its report, or `None`.
    pending: Option<PendingRaise>,
}

impl RaiseWatch {
    /// Starts waiting on `report`; `shown` is the Jump's own flash, the only one a verdict may ever
    /// replace. Replaces any earlier wait.
    fn start(
        &mut self,
        report: agentlemancer_core::raise::RaiseReport,
        shown: Flash,
        reported: ActionOutcome,
        unreported: ActionOutcome,
    ) {
        self.pending = Some(PendingRaise {
            report,
            shown,
            reported,
            unreported,
        });
    }

    /// Drops the wait: a key is the user moving on, and a verdict after it would change a flash they
    /// are no longer reading.
    fn cancel(&mut self) {
        self.pending = None;
    }

    /// Answers the wait from one accepted tick's `reading` (its gather requested as `request`), at `now`, with
    /// `flash_up` the flash on screen: the verdict's words when the report is made or the deadline passed while
    /// the Jump's flash is still up — the wait then ends. Once another flash (or none) is up the wait ends without
    /// words; otherwise it keeps waiting.
    fn deliver(
        &mut self,
        reading: FocusReading,
        request: GatherRequestId,
        now: Timestamp,
        flash_up: Option<&Flash>,
    ) -> Option<ActionOutcome> {
        let pending = self.pending.as_mut()?;
        if flash_up != Some(&pending.shown) {
            self.pending = None;
            return None;
        }
        match pending.report.deliver(reading, request, now) {
            RaiseWait::Waiting => None,
            RaiseWait::Reported => self.pending.take().map(|pending| pending.reported),
            RaiseWait::Unreported => self.pending.take().map(|pending| pending.unreported),
        }
    }
}

/// `ADR-0038`: the words say what the client reports and never "raised" — two consecutive fresh readings
/// naming the pane, inside the wait, while the Jump's flash is still up, are the report; the deadline is its
/// absence.
#[cfg(test)]
mod raise_report_tests {
    use agentlemancer_core::domain::{PaneId, Timestamp};
    use agentlemancer_core::ports::FocusReading;
    use agentlemancer_core::raise::RaiseReport;
    use agentlemancer_core::tick_schedule::GatherRequestId;
    use agentlemancer_ui::{ActionOutcome, Flash, FlashTone, FooterMessage};

    use super::RaiseWatch;

    const PANE: PaneId = PaneId::new(46);
    /// When the Jump started the wait; the barrier is gather request 5.
    const START: Timestamp = Timestamp::new(10_000);

    /// `millis` after [`START`].
    const fn at(millis: i64) -> Timestamp {
        Timestamp::new(START.as_millis() + millis)
    }

    fn request(id: u64) -> GatherRequestId {
        GatherRequestId::new(id)
    }

    fn flash(text: &str) -> Flash {
        Flash {
            text: FooterMessage::same(text.to_owned()),
            tone: FlashTone::Done,
        }
    }

    /// The Jump's own flash; the words are the fixture's, not the shell's.
    fn asked() -> Flash {
        flash("the Jump's flash")
    }

    fn done(text: &str) -> ActionOutcome {
        ActionOutcome::Done {
            summary: FooterMessage::same(text.to_owned()),
        }
    }

    /// A watch started at [`START`] for pane 46, behind gather request 5.
    fn watching() -> RaiseWatch {
        let mut watch = RaiseWatch::default();
        watch.start(
            RaiseReport::new(PANE, request(5), START),
            asked(),
            done("reported"),
            done("unreported"),
        );
        watch
    }

    #[test]
    fn two_fresh_readings_naming_the_pane_say_what_the_client_reports() {
        let mut watch = watching();
        let up = asked();
        assert_eq!(
            watch.deliver(FocusReading::Known(PANE), request(6), at(200), Some(&up)),
            None
        );
        assert_eq!(
            watch.deliver(FocusReading::Known(PANE), request(7), at(400), Some(&up)),
            Some(done("reported"))
        );
        assert_eq!(
            watch.deliver(FocusReading::Known(PANE), request(8), at(600), Some(&up)),
            None,
            "the wait ended with its verdict"
        );
    }

    #[test]
    fn the_deadline_says_the_client_does_not_report_it() {
        let mut watch = watching();
        let up = asked();
        assert_eq!(
            watch.deliver(FocusReading::NoClients, request(6), at(3_000), Some(&up)),
            None
        );
        assert_eq!(
            watch.deliver(FocusReading::NoClients, request(7), at(4_001), Some(&up)),
            Some(done("unreported"))
        );
    }

    #[test]
    fn a_newer_flash_or_none_ends_the_wait_without_words() {
        for other in [Some(flash("something newer")), None] {
            let mut watch = watching();
            assert_eq!(
                watch.deliver(
                    FocusReading::Known(PANE),
                    request(6),
                    at(200),
                    other.as_ref()
                ),
                None
            );
            assert_eq!(
                watch.deliver(
                    FocusReading::Known(PANE),
                    request(7),
                    at(400),
                    Some(&asked())
                ),
                None,
                "the wait is over: {other:?}"
            );
        }
    }

    #[test]
    fn a_key_cancels_the_wait() {
        let mut watch = watching();
        watch.cancel();
        assert_eq!(
            watch.deliver(
                FocusReading::Known(PANE),
                request(6),
                at(200),
                Some(&asked())
            ),
            None
        );
    }

    #[test]
    fn readings_that_predate_the_request_are_history() {
        let mut watch = watching();
        let up = asked();
        for id in [4, 5] {
            assert_eq!(
                watch.deliver(FocusReading::Known(PANE), request(id), at(200), Some(&up)),
                None
            );
        }
        assert_eq!(
            watch.deliver(FocusReading::Known(PANE), request(6), at(400), Some(&up)),
            None,
            "history counted for nothing: one fresh reading is no pair"
        );
    }
}

fn awaiting_first_snapshot(mut ui: UiState) -> UiState {
    ui.await_first_snapshot();
    ui
}

/// Constructs the worker's independent observation adapters over the same external world.
///
/// Mirrors the action path's [`Shell::open`] construction exactly: a second, independent bundle
/// of the same production adapters, so the worker and the action path hold separate bundles over
/// the same authoritative world and never share a mutable one (`ADR-0024`).
fn worker_ports(
    log: &EventLog,
    programs: &crate::config::HarnessesConfig,
) -> anyhow::Result<Ports> {
    // Mirrors `Shell::open`'s own mux resolution exactly: `WeztermCli::on_path()` (PATH first,
    // then `$WEZTERM_EXECUTABLE_DIR`) with the same bare-name `WeztermCli::at` fallback when
    // neither source resolves. The two bundles are constructed in the same process over the same
    // environment, so they resolve the same binary; on the supported macOS case where `wezterm`
    // is absent from PATH but `$WEZTERM_EXECUTABLE_DIR` names the app binaries, the worker's mux
    // must agree with the action path's or every worker tick would report the mux unreadable
    // while actions still resolved (`ADR-0024`). The degradation notice for "neither source
    // resolves" is already `Shell::open`'s, emitted once at startup for the action bundle; this
    // bundle only needs the same fallback underneath it.
    Ok(Ports {
        mux: production_mux(),
        processes: Box::new(agentlemancer_system::ps::PsShellOut::new()),
        adapters: adapters(log.root(), programs)?,
        repos: RepoProbe::on_path(),
        fd_probe: agentlemancer_system::open_files::platform_open_file_probe(),
        omp_agent_dir: paths::omp_agent_dir().ok(),
        worktrees: crate::gather::production_worktree_probe(),
        worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
    })
}

/// One more production mux, resolved exactly as [`worker_ports`] resolves the worker's (its
/// comment says why): `WeztermCli::on_path()`, else the bare-name fallback.
fn production_mux() -> Box<dyn agentlemancer_core::ports::Mux> {
    match WeztermCli::on_path() {
        Ok(mux) => Box::new(mux),
        Err(_) => Box::new(WeztermCli::at(PathBuf::from(wezterm::WEZTERM_BIN))),
    }
}

/// The worktree folder a batch removes, when the batch is one worktree removal — the only shape a
/// removal is ever planned in. `None` for every other batch.
fn removal_row(commands: &[Command]) -> Option<PathBuf> {
    let target = match commands {
        [Command::RemoveWorktree { target }] => target,
        [Command::RemoveRequestedWorktree { removal }] => removal.target(),
        [Command::ForceRemoveWorktree { force }] => force.removal().target(),
        _ => return None,
    };
    Some(target.toplevel().to_path_buf())
}

/// This instant on the shell's monotonic clock (`ADR-0024`), or `None` for a shell with no
/// runtime — an injected test shell, which has no clock to read and says so rather than inventing
/// an instant. A free function over the one field, so a [`UiView`] built beside `&mut self.ui`
/// can still read it.
fn elapsed_now(runtime: Option<&TickRuntime>) -> Option<ElapsedMillis> {
    runtime.map(|runtime| runtime.elapsed.read())
}

/// The cockpit facts every frame borrows ([`UiView::cockpit`](agentlemancer_ui::UiView::cockpit)), or
/// [`CockpitFacts::EMPTY`](agentlemancer_ui::CockpitFacts::EMPTY) for a shell with no runtime. A free
/// function for [`elapsed_now`]'s reason.
fn cockpit_facts(runtime: Option<&TickRuntime>) -> &agentlemancer_ui::CockpitFacts {
    runtime.map_or(&agentlemancer_ui::CockpitFacts::EMPTY, |runtime| {
        &runtime.cockpit.facts
    })
}

/// How many records the bounded trace writer holds for its own thread.
///
/// A handful of accepted snapshots and keys covers a busy tick; the queue is bounded so the UI
/// thread never performs file I/O and a slow writer drops records rather than blocking input.
const TRACE_WRITER_CAPACITY: usize = 256;

/// Opens the optional bounded trace writer from `AGENTLEMANCER_TICK_TRACE`.
///
/// An invalid or unopenable path exercises the ordinary startup failure. Only the e2e probe may
/// replace the regular-file sink with one whose first write fails
/// ([`e2e_probe::failing_trace_sink`]), giving the running-binary witness deterministic access to
/// the otherwise-unreachable first-write failure.
fn trace_writer_from_environment() -> Result<
    Option<agentlemancer_system::tick_trace::TickTraceWriter>,
    agentlemancer_system::tick_trace::TraceDiagnostic,
> {
    let Some(path) = std::env::var_os("AGENTLEMANCER_TICK_TRACE") else {
        return Ok(None);
    };
    let writer = match e2e_probe::failing_trace_sink() {
        Some(sink) => agentlemancer_system::tick_trace::TickTraceWriter::with_sink(
            sink,
            TRACE_WRITER_CAPACITY,
        ),
        None => agentlemancer_system::tick_trace::TickTraceWriter::open(
            Path::new(&path),
            TRACE_WRITER_CAPACITY,
        )?,
    };
    Ok(Some(writer))
}

/// Maps both startup/open and first-write failures into the one trace diagnostic notice class.
///
/// One wording for both failures, through the existing footer-notice mechanism: a requested trace
/// never disappears without saying so, and never says it twice under a different summary.
fn trace_unavailable(diagnostic: &agentlemancer_system::tick_trace::TraceDiagnostic) -> Notice {
    degradation(
        NoticeScope::Action,
        "tick trace unavailable",
        &diagnostic.detail,
    )
}

/// What a frame handed to [`Shell::reconcile_lanes`] may do to the lanes (slice4-r2 F-1): only a
/// frame that was actually drawn may authorise a read; a frame not (yet) drawn may only withdraw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Authority {
    /// The layout drawn this wake: it may grant or renew a preview `Watch` and send a PR `Ask`,
    /// and withdraw either.
    Drawn,
    /// The current state's layout before its frame is drawn: it may send a `Stop`, an empty
    /// ask, and observe a lane that ended — never a new or renewed permit.
    Withdraw,
    /// A draw that failed: nothing reached the terminal, so nothing is shown — every permit is
    /// withdrawn (a preview `Stop`, the empty PR ask), exactly as for a frame that draws neither
    /// (lanes-r1 F-1). The frame passed is ignored.
    NotDrawn,
}

impl Shell {
    /// Installs the production worker, trace writer and monotonic source and the cockpit's lanes
    /// ([`Self::start_runtime_with`]), then posts the first gather without waiting for it.
    fn start_runtime(&mut self, wake: mpsc::Sender<Wake>) -> anyhow::Result<()> {
        let ports = worker_ports(&self.log, &self.config.programs)?;
        let (gatherer, repo_cache_invalidator) = gather::ProductionGatherer::new(ports);
        let elapsed = e2e_probe::elapsed_source();
        let trace = match trace_writer_from_environment() {
            Ok(trace) => trace,
            Err(diagnostic) => {
                self.note(trace_unavailable(&diagnostic));
                None
            }
        };
        let preview_clock = elapsed.clone();
        let github_clock = elapsed.clone();
        let github_hosts = self.config.github.known_hosts();
        let ledger_clock = elapsed.clone();
        let ledger_events_root = self.log.root().to_path_buf();
        let claude_home = paths::claude_home()?;
        let ledger_readers = agentlemancer_core::ports::LedgerReaders::new(vec![
            Box::new(agentlemancer_agents::claude_code::ClaudeLedgerReader::new(
                claude_home,
            )),
            Box::new(agentlemancer_agents::opencode::OpencodeLedgerReader::new(
                paths::opencode_ledger_roots()?,
            )),
            Box::new(agentlemancer_agents::omp::OmpLedgerReader::new(
                agentlemancer_agents::omp::OmpLedgerRoots {
                    agent_dir: paths::omp_agent_dir()?,
                },
            )),
        ])?;
        self.start_runtime_with(
            wake,
            RuntimeParts {
                gatherer: Box::new(gatherer),
                repo_cache_invalidator,
                elapsed,
                // The preview lane holds its own mux, resolved exactly as the worker's and the
                // action path's are, and the shell's own clock (`ADR-0034`).
                preview: Some(Box::new(move |wake| {
                    crate::preview_lane::PreviewLane::spawn(
                        production_mux(),
                        Box::new(preview_clock),
                        wake,
                    )
                })),
                // The `gh` lane holds its own guarded git probe, the hosts `config.toml` names as
                // GitHub hosts, and the user's `gh`, on the same clock.
                github: Box::new(move |wake| {
                    crate::github_lane::GithubLane::spawn(crate::github_lane::GhLaneParts {
                        resolver: Box::new(crate::github_lane::ProbeResolver {
                            probe: crate::gather::production_worktree_probe(),
                            hosts: github_hosts,
                        }),
                        gh: agentlemancer_system::github::GhCli::on_path(),
                        clock: Box::new(github_clock),
                        wall: clock::now,
                        wake,
                    })
                }),
                // The ledger lane reads Claude Code's transcripts, opencode's database and omp's
                // session files through their own readers and the shell's clock (ADR-0050); it
                // never writes and runs no harness.
                ledger: Some(Box::new(move |wake| {
                    crate::ledger_lane::LedgerLane::spawn(
                        ledger_readers,
                        Some(ledger_events_root),
                        Box::new(ledger_clock),
                        wake,
                    )
                })),
                trace,
                observer: e2e_probe::Probe::from_environment(),
            },
        );
        Ok(())
    }

    /// Installs a runtime from `parts` and posts the first gather: the worker, and the cockpit's
    /// lanes. **The one place `[github] pull_requests` decides the `gh` lane** (Q1 b): with it
    /// `false`, `parts.github` is never called — no lane, so no `gh` process can ever start — and
    /// every frame's facts say the lane is off. Production's parts come from
    /// [`Self::start_runtime`]; a test passes its own (a stand-in `gh`, a controlled clock) and
    /// so reaches the decision exactly as production does.
    fn start_runtime_with(&mut self, wake: mpsc::Sender<Wake>, parts: RuntimeParts) {
        let RuntimeParts {
            gatherer,
            repo_cache_invalidator,
            elapsed,
            preview,
            github,
            ledger,
            trace,
            observer,
        } = parts;
        let preview = preview.map(|spawn| spawn(wake.clone()));
        let ledger = ledger.map(|spawn| spawn(wake.clone()));
        let pull_requests = self.config.github.pull_requests;
        let github = pull_requests.then(|| github(wake.clone()));
        let worker = GatherWorker::spawn(gatherer, wake);
        let mut cockpit = Cockpit {
            preview,
            github,
            ledger,
            ..Cockpit::default()
        };
        cockpit.facts.github = Some(agentlemancer_core::github::GithubFacts {
            pull_requests,
            ..agentlemancer_core::github::GithubFacts::NONE
        });
        self.runtime = Some(TickRuntime {
            worker,
            repo_cache_invalidator,
            schedule: TickSchedule::new(),
            elapsed,
            trace,
            pending_keys: Vec::new(),
            observer,
            cockpit,
        });
        self.request_async_pass(GatherCause::Startup, 0);
    }

    /// Performs UI-owned tick bookkeeping and posts one schedule-approved gather request.
    fn request_async_pass(&mut self, cause: GatherCause, tick_wakes: u64) {
        let request = {
            let Some(runtime) = self.runtime.as_mut() else {
                return;
            };
            runtime.schedule.request_batch(cause, tick_wakes)
        };
        if let Some(request) = request {
            self.post_scheduled_gather(request);
        }
    }

    /// Performs UI-owned bookkeeping and captures the owned input for one scheduled request.
    ///
    /// Mirrors the head of the synchronous `pass()`: advance the tick, prune spawn receipts,
    /// read and fold new event lines and rotate, re-read the Portal sidecar, and plan the
    /// Finder's already-visible enrichment folders — all without spawning a single subprocess
    /// (D1). The event-log lines folded here are folded before the request is posted, so dropping
    /// the request's stale result later loses nothing that was already read and folds nothing
    /// twice (A9).
    fn prepare_async_gather(
        &mut self,
        request: GatherRequest,
        elapsed: agentlemancer_core::tick_schedule::ElapsedMillis,
    ) -> gather::GatherInput {
        self.tick = self.tick.saturating_add(1);
        // The freshness clock of the focus touch and of the raise report (`ADR-0038`): the
        // highest gather request posted, so a reading whose gather was requested before an arming or
        // a raise request is told from one requested after it.
        self.focus.gather_posted(request.id());
        let now = clock::now();
        self.spawns.retain(|receipt| receipt.is_fresh(now));
        match self.log.read_since(&self.cursor) {
            Ok(read) => self.absorb(read.events, read.skipped, read.cursor),
            Err(error) => self.note(degradation(
                NoticeScope::EventLog,
                "event log unreadable",
                &format!("expected new lines, found: {error}"),
            )),
        }
        self.rotate_events();

        let extra_folders: Vec<PathBuf> = self
            .folded
            .sessions()
            .map(|(_card, session)| session.cwd().to_path_buf())
            .collect();
        // The same captured-before-read pair `pass()` uses, so a designation another process made
        // between ticks is still announced with the previous pane on record (D1).
        let portal_before = self.portal.pane;
        self.reload_portal();
        self.note_portal_designated(portal_before);
        self.note_portal_mode_mismatch_once();

        // The two Arc 14 facts the worker cannot observe (Q7 seq 4, Q8 seq 3), cloned — a gather
        // whose answer is later dropped as stale must not have spent them; the accepted envelope
        // is what consumes them.
        let attended = self.reached.clone();
        let delivery_watermark = self.delivery_watermark.clone();
        let finder = self.finder_enrichment_plan();
        gather::GatherInput {
            request,
            tick: TickId::new(self.tick),
            now,
            elapsed,
            extra_folders,
            spawns: self.spawns.clone(),
            home: self.home.clone(),
            own_pane: self.own_pane,
            finder,
            folded: self.folded.clone(),
            tracking: self.tracking.clone(),
            screen_after: self.screen_cursor.clone(),
            // The same engine every reconcile in this process is handed — the worker's provisional
            // pass plans its `get-text`s with it, so it can never plan against rules the
            // authoritative pass does not use (`ADR-0030`).
            rules: crate::rules::shared_manifest().rules.clone(),
            attended,
            delivery_watermark,
            hide: self.hide.clone(),
            planned_facts: self.planned_fact_rows(),
        }
    }

    /// The worktree rows the fact lane may ask about next gather (`ADR-0032`): only rows on
    /// screen in the last drawn frame's size ([`agentlemancer_ui::planned_fact_rows`], over the current
    /// state's layout at that size) — the info overlay's worktree alone while it is open, the list
    /// viewport's rows while no overlay is, none under any other overlay — never a row scrolled
    /// out of view or inside a collapsed project. The lane intersects them with its own gather's
    /// drawn rows and asks about at most four.
    fn planned_fact_rows(&self) -> Vec<agentlemancer_core::domain::ChamberId> {
        let (width, height) = self.finder_frame_size;
        let frame = agentlemancer_ui::render::frame_at(&self.ui_view(), &self.ui, width, height);
        agentlemancer_ui::planned_fact_rows(&self.ui, &frame)
    }

    /// Supplies one schedule-approved request to the sole worker/observation boundary.
    fn post_scheduled_gather(&mut self, request: GatherRequest) {
        let elapsed = match self.runtime.as_ref() {
            Some(runtime) => runtime.elapsed.read(),
            None => return,
        };
        let input = self.prepare_async_gather(request, elapsed);
        if let Some(runtime) = self.runtime.as_ref() {
            runtime.post_gather(input);
        }
    }

    /// Installs every field of one accepted worker answer before publication is observed.
    ///
    /// Delegates to the same accepted-snapshot operation as synchronous `pass()`. The worker
    /// already appended screens, so this route performs no second UI-side observation crossing.
    fn install_async_gather(&mut self, gathered: gather::Gathered, request: GatherRequestId) {
        let gather::Gathered {
            snapshot,
            finder,
            draw_limit,
            costs: _,
            list_clients_ms: _,
            worktree_costs: _,
            screen_cursor,
        } = gathered;
        self.install_snapshot(
            snapshot,
            InstallationMode::Worker {
                finder,
                draw_limit,
                screen_cursor,
                request,
            },
        );
    }

    /// Installs one accepted snapshot after its route-specific observation stage.
    ///
    /// The signature cannot combine worker and fallback-only inputs: the exhaustive mode keeps
    /// screen corroboration and Finder observation at their existing route stages while all
    /// installation-owned state changes have one ordering.
    #[expect(
        clippy::too_many_lines,
        reason = "the installation stages stay visible, in order, in one operation"
    )]
    fn install_snapshot(&mut self, mut snapshot: TickSnapshot, mode: InstallationMode) {
        let inline = matches!(&mode, InstallationMode::Inline { .. });
        // The client's focus reading rides only a worker's answer: it is judged by the gather request that took it.
        let focus_touch = match &mode {
            InstallationMode::Worker { request, .. } => Some((snapshot.focus, *request)),
            InstallationMode::Inline { .. } => None,
        };
        #[cfg(test)]
        if inline {
            snapshot_installation_tests::capture_installation_inputs(
                &self.tracking,
                &self.folded,
                &self.cursor,
                &self.catalog,
                &self.derived,
            );
        }
        if let InstallationMode::Worker { draw_limit, .. } = &mode {
            self.install_draw_limit(*draw_limit);
        }
        self.panes.clone_from(&snapshot.panes);
        // R30: the instant this tick's pane list became the shell's, on the gather clock. Every
        // freshness bound that reads `self.panes` (zoom's direction, the preview's permit) is as
        // old as this.
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.cockpit.facts.accepted_at = Some(runtime.elapsed.read());
        }
        self.processes.clone_from(&snapshot.processes);
        self.lineage.clone_from(&snapshot.lineage);

        if let InstallationMode::Inline { portal_before } = &mode {
            self.note_portal_designated(*portal_before);
            self.note_portal_mode_mismatch_once();
        }
        // The two facts the observation boundary could not observe are installed here, at the one
        // place a snapshot becomes this tick — and the reaches are **spent** here, so an action
        // the operator took once is attendance once (`ADR-0029`). The worker's copy of both rode
        // its request for its own provisional pass only; this is the authoritative one.
        snapshot.attended = std::mem::take(&mut self.reached);
        // An arming is a reach the *UI* knows about and `act` never sees (no `Intent` is planned
        // for a click on a row), so it joins the same list here, as the same kind of plain fact
        // (`Reach::Arm`, Q7 seq 4) — pointing at a Card is not looking at one, and saying so is
        // the core's job, not this filter-free list's.
        snapshot
            .attended
            .extend(self.ui.take_armings().into_iter().map(|card| {
                agentlemancer_core::reconcile::Reached {
                    card,
                    by: agentlemancer_core::reconcile::Reach::Arm,
                }
            }));
        // A read is the other reach only the UI knows about: a click on a Card's row, or `enter`
        // on it (`ADR-0041`). Unlike an arming, it is attendance — the core clears a `Done` on it.
        snapshot
            .attended
            .extend(self.ui.take_reads().into_iter().map(|card| {
                agentlemancer_core::reconcile::Reached {
                    card,
                    by: agentlemancer_core::reconcile::Reach::Read,
                }
            }));
        snapshot
            .delivery_watermark
            .clone_from(&self.delivery_watermark);

        let reconciled = reconcile(
            &snapshot,
            &self.folded,
            std::mem::take(&mut self.tracking),
            &crate::rules::shared_manifest().rules,
        );
        #[cfg(test)]
        let first_reconciled_changed = reconciled.changed;
        let reconciled = match &mode {
            InstallationMode::Worker { .. } => reconciled,
            InstallationMode::Inline { .. } => self.corroborate_screens(&mut snapshot, reconciled),
        };
        #[cfg(test)]
        if inline {
            snapshot_installation_tests::capture_snapshot(snapshot.clone());
        }
        self.tracking = reconciled.tracking;
        self.derived = reconciled.derived;
        self.uncarded_agents = reconciled.uncarded_agents;
        self.working_folder_pids = reconciled.working_folder_pids;
        self.catalogs = snapshot
            .programs
            .iter()
            .map(|observation| (observation.harness, observation.reach.clone()))
            .collect();
        // R46: the worktrees this tick shows on another branch take a new epoch, and every PR
        // answer that is no longer its worktree's — another branch, or an older epoch — is
        // dropped, whatever is drawn. No process starts here.
        if let Some(runtime) = self.runtime.as_mut() {
            let facts = &mut runtime.cockpit.facts;
            let epochs = facts
                .epochs
                .get_or_insert_with(agentlemancer_core::github::BranchEpochs::new);
            epochs.observe(&self.derived);
            facts
                .github
                .get_or_insert_with(agentlemancer_core::github::GithubFacts::default)
                .observe(&self.derived, epochs.map());
        }
        self.ui.accept_first_snapshot();

        self.catalog
            .enrichment
            .replace_raised(&self.derived.cards, &snapshot.repos);
        match mode {
            InstallationMode::Worker {
                finder,
                draw_limit: _,
                screen_cursor,
                request: _,
            } => {
                // Worker-earned facts land only if their opening still names the Catalog.
                if let Some(enrichment) = finder
                    && enrichment.opening == self.finder_opening
                {
                    for (folder, facts) in enrichment.facts {
                        self.catalog.enrichment.record(folder, facts);
                    }
                }
                self.screen_cursor = screen_cursor;
            }
            InstallationMode::Inline { .. } => {}
        }
        self.occupants = pane_occupants(&self.panes, &self.processes, &self.derived.cards);
        self.chamber_of = self.derived.linked_chamber_of();
        if let Some(now) = elapsed_now(self.runtime.as_ref()) {
            self.since.observe(&self.derived.cards, now);
        }
        // A selection whose row this state no longer holds moves to the same agent's other row
        // or up the tree (`ADR-0037`), before any frame, lane plan or key reads it.
        let rows = self.ui.list_rows(&self.ui_view());
        self.ui.follow_selection(&rows, &self.derived);
        // What entered Needs you since the last install is unread, and sweeps (`ADR-0041`).
        let installed_at = clock::now();
        self.ui.note_needs_you(&self.derived, installed_at);
        self.resolve_effects(installed_at);

        #[cfg(test)]
        let mut save_attempted = false;
        if reconciled.changed {
            #[cfg(test)]
            {
                save_attempted = true;
            }
            if let Err(error) = self.store.save(&self.tracking) {
                self.note(save_failed(self.store.state_path(), &error));
            }
        }
        #[cfg(test)]
        snapshot_installation_tests::capture_installation_observation(
            if inline {
                snapshot_installation_tests::InstallationRoute::Inline
            } else {
                snapshot_installation_tests::InstallationRoute::Worker
            },
            first_reconciled_changed,
            reconciled.changed,
            save_attempted,
        );

        if inline {
            // The fallback's budgeted probe remains after persistence and against installed state.
            self.enrich_finder();
        }

        self.notices = self.notices_for(&snapshot);

        // **Touch-to-target** (`ADR-0017`), positioned exactly as `pass()` positions it: last,
        // against settled truth.
        self.follow_a_touch(focus_touch);
    }

    /// Accepts or drops one worker envelope atomically, including its provisional cache effects.
    fn accept_async_gather(&mut self, envelope: GatherEnvelope<gather::Gathered>) {
        // Read before the envelope is consumed: the stamp a *dropped* envelope would have written
        // into the tick trace is only knowable here, and it is what makes the trace's silence
        // about that exact envelope observable rather than inferred from a count (R55-T5-06).
        let envelope_started_at = envelope.snapshot.snapshot.now;
        let completion = match self.runtime.as_mut() {
            Some(runtime) => runtime.schedule.complete(envelope),
            None => return,
        };
        match completion {
            GatherCompletion::Accepted {
                snapshot,
                coalesced_ticks,
                dropped_as_stale,
                next,
                cache,
            } => {
                let request = match cache {
                    GatherCacheAction::Commit(request) => {
                        if let Some(runtime) = self.runtime.as_ref() {
                            runtime.worker.commit_samples(request);
                        }
                        request
                    }
                    GatherCacheAction::Discard(request) => {
                        if let Some(runtime) = self.runtime.as_ref() {
                            runtime.worker.discard_samples(request);
                        }
                        request
                    }
                };
                // One nonblocking enqueue attempt per accepted snapshot (D9, R44). The stale and
                // coalesced counts are the schedule's own; the probe-class costs travel with the
                // snapshot. A dropped snapshot emits no record here — its stale count rides the
                // next accepted record instead (A22). This must precede `install_async_gather`
                // only because the record consumes the `Gathered` value's costs.
                if let Some(runtime) = self.runtime.as_mut()
                    && let Some(writer) = runtime.trace.as_mut()
                {
                    // The tick's one `list-clients` crossing rides the same line by name
                    // (`ADR-0029`, criterion 26): its cost and the reading's arm, add-only.
                    let _ = writer.enqueue_snapshot(
                        SnapshotTrace {
                            started_at: snapshot.snapshot.now,
                            gather_ms: snapshot.costs.total_ms,
                            probes: snapshot.costs,
                            coalesced_ticks,
                            dropped_as_stale,
                        },
                        agentlemancer_system::tick_trace::ListClientsTrace {
                            millis: snapshot.list_clients_ms,
                            reading: snapshot.snapshot.focus,
                        },
                        // The two worktree lanes' costs ride the same line by name (`ADR-0032`).
                        agentlemancer_system::tick_trace::WorktreeLaneTrace {
                            per_project_git_ms: snapshot.worktree_costs.per_project_git_ms,
                            worktree_facts_ms: snapshot.worktree_costs.worktree_facts_ms,
                        },
                    );
                }
                let markers = self
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.observer.as_ref())
                    .map(|_| e2e_probe::SnapshotMarkers::of(&snapshot));
                // Read before the snapshot is consumed: the tick's focus level and whether its pane
                // list is a positive claim, for the go-to ranking below.
                let focus = snapshot.snapshot.focus;
                let panes_read = matches!(snapshot.snapshot.panes_reach, PortReach::Read);
                self.install_async_gather(snapshot, request);
                self.rank_accepted_focus(focus, panes_read);
                self.report_raises(focus, request);
                // The probe reads what was installed back out of the shell, after the fact.
                if let (Some(observer), Some(markers)) = (
                    self.runtime
                        .as_ref()
                        .and_then(|runtime| runtime.observer.as_ref()),
                    markers,
                ) {
                    observer.snapshot_published(self, request, envelope_started_at, &markers);
                }
                if let Some(next) = next {
                    self.post_scheduled_gather(next);
                }
            }
            GatherCompletion::DroppedStale { replacement, cache } => {
                let request = match cache {
                    GatherCacheAction::Discard(request) => {
                        if let Some(runtime) = self.runtime.as_ref() {
                            runtime.worker.discard_samples(request);
                        }
                        request
                    }
                    GatherCacheAction::Commit(request) => {
                        if let Some(runtime) = self.runtime.as_ref() {
                            runtime.worker.commit_samples(request);
                        }
                        request
                    }
                };
                if let Some(observer) = self
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.observer.as_ref())
                {
                    observer.snapshot_dropped(request, envelope_started_at);
                }
                self.post_scheduled_gather(replacement);
            }
        }
    }

    /// Surfaces the trace writer's one first-write failure through the same diagnostic class as
    /// startup, once; the writer disables itself thereafter (D9).
    fn poll_trace_diagnostic(&mut self) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let Some(writer) = runtime.trace.as_mut() else {
            return;
        };
        if let Some(diagnostic) = writer.take_diagnostic() {
            self.note(trace_unavailable(&diagnostic));
        }
    }

    /// Makes one nonblocking enqueue attempt per record (R44); a full queue's omission is the
    /// writer's own accounting, never a retry here.
    fn enqueue_trace_records(&mut self, records: Vec<TickTraceRecord>) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let Some(writer) = runtime.trace.as_mut() else {
            return;
        };
        for record in records {
            let _ = writer.enqueue(record);
        }
    }

    /// Records one key immediately before handling, without performing file I/O.
    fn begin_trace_key(&mut self) {
        if self.runtime.is_none() {
            return;
        }
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        runtime.pending_keys.push(HandledKey {
            event_at: clock::now(),
            handled_at: runtime.elapsed.read(),
        });
    }

    /// Ends all keys handled since the preceding frame at this redraw attempt.
    fn finish_trace_frame(&mut self, draw_succeeded: bool) {
        if self.runtime.is_none() {
            return;
        }
        self.poll_trace_diagnostic();
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let keys = std::mem::take(&mut runtime.pending_keys);
        if keys.is_empty() {
            return;
        }
        let records = if draw_succeeded {
            // The first redraw attempt after handling ends every pending key at one endpoint,
            // whether or not any cell changed (D9).
            FrameBatch::new(keys).redrawn(runtime.elapsed.read())
        } else {
            // A failed draw is a typed no-frame outcome, never an invented figure (D9); `quit`
            // and `draw_failed` are the only two no-frame outcomes.
            FrameBatch::new(keys).draw_failed()
        };
        self.enqueue_trace_records(records);
    }

    /// Emits typed no-frame outcomes for keys whose handling quits the loop.
    fn finish_trace_quit(&mut self) {
        if self.runtime.is_none() {
            return;
        }
        self.poll_trace_diagnostic();
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let keys = std::mem::take(&mut runtime.pending_keys);
        if keys.is_empty() {
            return;
        }
        self.enqueue_trace_records(FrameBatch::new(keys).quit());
    }

    /// Performs the writer's bounded best-effort drain without changing terminal restoration.
    fn shutdown_runtime(&mut self) {
        if self.runtime.is_none() {
            return;
        }
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        let TickRuntime {
            trace, observer, ..
        } = runtime;
        let drained = match trace {
            Some(writer) => writer.shutdown(),
            None => TraceShutdown::TimedOut,
        };
        // The all-records-drained guarantee holds only when the writer confirmed completion; a
        // blocked writer detaches instead, and J16 observes no drain in that case (D9).
        if drained == TraceShutdown::Drained
            && let Some(observer) = observer.as_ref()
        {
            observer.trace_drained();
        }
    }

    /// Advances the action generation exactly once for this attempted command batch.
    fn finish_action_generation(&mut self, commands: &[Command], succeeded: bool) {
        if self.runtime.is_none() {
            return;
        }
        let outcome = if succeeded {
            CommandBatchOutcome::Succeeded
        } else {
            CommandBatchOutcome::Failed
        };
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        // Keyed on the attempted `Command` variants, never the user's verb or the batch's outcome:
        // a batch containing any mutating variant advances the generation once, success or failure
        // (D3/R53), and the schedule owns that decision.
        runtime
            .schedule
            .finish_action_batch(ActionBatch::Attempted { commands, outcome });
    }

    /// Orders whole-cache invalidation after every worktree-removal attempt and before reporting;
    /// `row` is the worktree folder the attempt removes.
    fn invalidate_repo_cache_after_worktree_remove(&mut self, row: &Path) {
        let Some(runtime) = self.runtime.as_ref() else {
            return;
        };
        runtime
            .repo_cache_invalidator
            .invalidate_after_worktree_remove_attempt();
        if let Some(observer) = &runtime.observer {
            observer.repo_cache_invalidated(row);
        }
    }

    /// Tells the e2e probe a removal of the worktree at `row` begins, without changing ordinary
    /// action execution.
    fn begin_removal_observation(&mut self, row: &Path) {
        if let Some(observer) = self
            .runtime
            .as_mut()
            .and_then(|runtime| runtime.observer.as_mut())
        {
            observer.removal_began(row);
        }
    }

    /// Observes the removal result at the last point before the ordinary report surface.
    fn observe_removal_reported(&mut self, row: &Path, succeeded: bool) {
        if let Some(observer) = self
            .runtime
            .as_mut()
            .and_then(|runtime| runtime.observer.as_mut())
        {
            observer.removal_reported(row, succeeded);
        }
    }

    /// Resolves every path, opens every file, and backfills the event log.
    ///
    /// # Errors
    ///
    /// See [`run`]. Everything that can degrade instead of failing does: a missing `wezterm` is
    /// a standing notice and a tick that reports `Unreadable`, not a refusal to start, because
    /// the mux may come back while agentlemancer runs.
    #[expect(
        clippy::too_many_lines,
        reason = "one start-up: every path, file and backfill in the order they are opened"
    )]
    fn open() -> anyhow::Result<Self> {
        let data_dir = paths::data_dir()?;
        let store = Store::open(data_dir.clone())?;
        let tracking = store.load()?;
        let log = EventLog::open(store.events_root())?;
        let config_path = paths::config_path()?;
        let loaded_config = config::load(&config_path)?;
        // The design is resolved before anything is drawn, and a refused theme costs the user
        // their preference rather than their sidebar: `load_design` always answers with something
        // drawable, and hands back the reason it fell back (`ADR-0014`).
        let design = load_design(
            loaded_config.config.theme.name,
            Glyphs::new(
                loaded_config.config.theme.tier,
                loaded_config.config.theme.per_state,
            ),
        );

        let spell_services = crate::spell_steps::SpellServices {
            template: loaded_config.worktree_path.clone(),
            hide: loaded_config.hide.clone(),
            events_root: log.root().to_path_buf(),
            programs: loaded_config.config.programs.clone(),
        };
        let mut shell = Self {
            ports: Ports {
                mux: Box::new(WeztermCli::at(PathBuf::from(wezterm::WEZTERM_BIN))),
                processes: Box::new(agentlemancer_system::ps::PsShellOut::new()),
                adapters: adapters(log.root(), &loaded_config.config.programs)?,
                repos: RepoProbe::on_path(),
                fd_probe: agentlemancer_system::open_files::platform_open_file_probe(),
                omp_agent_dir: paths::omp_agent_dir().ok(),
                worktrees: crate::gather::production_worktree_probe(),
                worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
            },
            store,
            log,
            cursor: Cursor::default(),
            folded: FoldedEvents::new(),
            tracking,
            derived: Derived {
                tick: TickId::new(0),
                crypts: Vec::new(),
                cards: Vec::new(),
                hidden_crypts: Vec::new(),
            },
            catalog: CatalogView::unloaded(),
            ui: awaiting_first_snapshot(UiState::with_design(design.design)),
            spells: crate::spell::SpellRuns::new(),
            spells_dir: paths::spells_dir()?,
            spell_services,
            bridge_module: paths::config_dir().ok().map(|config_dir| {
                agentlemancer_system::bridge::BridgeIntegration::new(config_dir).module_path()
            }),
            raise_watch: RaiseWatch::default(),
            spell_raise: None,
            notices: Notices::none(),
            standing: Vec::new(),
            dropped_notices: 0,
            action_failures: Vec::new(),
            tick: 0,
            hide: loaded_config.hide.clone(),
            creation: crate::creation::Seat::new(loaded_config.worktree_path.clone()),
            sweep: crate::sweep::Seat::default(),
            prune: crate::prune::Seat::default(),
            config: loaded_config.config,
            data_dir,
            home: paths::home().ok(),
            portal: Portal::default(),
            portal_error: None,
            hints: Hints::default(),
            panes: Vec::new(),
            processes: Vec::new(),
            occupants: Vec::new(),
            lineage: agentlemancer_core::lineage::LineageResolution::default(),
            screen_cursor: None,
            finder_frame_size: (0, 0),
            drawn: None,
            draw_limit: None,
            tracking_unsaved: false,
            own_pane: own_pane_from_environment(),
            spawns: Vec::new(),
            reached: Vec::new(),
            // Not yet: the watermark exists only once the backfill has read the log, and a
            // `Some(empty)` here would claim a backfill that has not happened.
            delivery_watermark: None,
            wake: None,
            shake_stop: None,
            pending_effects: Vec::new(),
            chamber_of: std::collections::BTreeMap::new(),
            since: agentlemancer_ui::StateSince::default(),
            focus: FocusClock::default(),
            undo: None,
            worktree_remover: Box::new(
                agentlemancer_system::worktree_remove::GitWorktreeRemover::on_path(),
            ),
            branch_deleter: Box::new(
                agentlemancer_system::branch_delete::GitBranchDeleter::on_path(),
            ),
            uncarded_agents: Vec::new(),
            working_folder_pids: std::collections::BTreeMap::new(),
            catalogs: Vec::new(),
            finder_opening: crate::gather::FinderOpeningId::ZERO,
            runtime: None,
        };
        // The one place `[theme] mode` reaches the sidebar (`ADR-0051`): the presentation and the
        // words, set once, here, from the config this same call already loaded — never a
        // constructor parameter, so `UiState::new` keeps working with no setup (it starts plain).
        shell.ui.set_mode(shell.config.theme.mode);
        // The classes and avatars the immersive character sheet draws (`ADR-0052`): set once, here,
        // beside the mode; plain draws none of them.
        shell
            .ui
            .set_decorations(shell.config.theme.harnesses.clone());
        // `[list] dead` (`ADR-0035`'s 2026-10-18 note): where `.` starts this session. Set once,
        // here, like the vocabulary; the toggle is never written back.
        shell.ui.set_dead_agents(shell.config.list.dead);
        // `[list] sections` (`ADR-0037`, C1): whether the list draws Needs you and Working. Set
        // once, here; no key changes it.
        shell.ui.set_sections(shell.config.list.sections);
        // `[list] animation` (`ADR-0041`): the shimmer and the entry sweep. Set once, here.
        shell.ui.set_animation(shell.config.list.animation);
        // `NO_COLOR` set and non-empty: crossterm draws no colour, so a colour-only change is no
        // visible change and wakes nothing (`ADR-0054`).
        shell
            .ui
            .set_monochrome(std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty()));

        shell.reload_portal();
        match sidecar::load_hints(&sidecar::hints_path_in(&shell.data_dir)) {
            Ok(hints) => shell.hints = hints,
            Err(error) => shell.note(degradation(
                NoticeScope::Store,
                "hints not read",
                &format!("{error}; every refusal will explain itself in full this run"),
            )),
        }

        match WeztermCli::on_path() {
            Ok(mux) => shell.ports.mux = Box::new(mux),
            Err(not_found) => shell.note(degradation(
                NoticeScope::Mux,
                "wezterm not found",
                &format!(
                    "{not_found}; every tick will report the mux as unreadable rather than \
                     declaring your agents Dead — start agentlemancer inside WezTerm, or put \
                     `wezterm` on PATH"
                ),
            )),
        }

        // Every unknown key is surfaced once, at startup, on both channels the config module's
        // own doc comment promises: stderr (visible even if the first frame never draws) and a
        // standing notice (visible on screen for the rest of the run). Neither refuses to start
        // — an unrecognized key is forward-compat or a typo, not the invalid-value case that
        // does (`config::load`'s own doc comment).
        for key in &loaded_config.unknown_keys {
            let path = InertText::from_untrusted(&config_path.display().to_string());
            let key = InertText::from_untrusted(key);
            let message = config::unknown_key_message(Path::new(path.as_str()), key.as_str());
            let _ = writeln!(crate::terminal::stderr(), "agentlemancer: {message}");
            shell.note(config_unknown_key(&message));
        }

        for (summary, message) in cosmetic_refusal_messages(&shell.config, &config_path) {
            let _ = writeln!(crate::terminal::stderr(), "agentlemancer: {message}");
            shell.note(cosmetic_refused(summary, &message));
        }

        // The presentation's own notices (`ADR-0051`): an invalid mode, a harness customization
        // that did not take. Their text is already inert; the config path is minted here like the
        // unknown key's.
        for notice in shell.config.theme_notices() {
            let path = InertText::from_untrusted(&config_path.display().to_string());
            let _ = writeln!(
                crate::terminal::stderr(),
                "agentlemancer: {}: {}",
                path.as_str(),
                notice.text
            );
            shell.note(cosmetic_refused(&notice.text, &notice.detail));
        }

        // A refused theme *file* is never silent either: the sidebar is drawing the built-in
        // default, which does not look broken, so nothing but this notice would tell the user
        // their `[theme]` key did not take (No Silent Failures). The message is the loader's own
        // — it names the theme and the failing key or pair. Distinct from the loop above: this is
        // a theme that named a real shipped theme but that theme itself failed a contrast or
        // uniqueness check, not a value `config::load` could not even recognize.
        if let Some(refusal) = design.refusal {
            let refusal = InertText::from_untrusted(&refusal.to_string());
            let message = format!("{}; drawing the built-in default instead", refusal.as_str());
            let _ = writeln!(crate::terminal::stderr(), "agentlemancer: {message}");
            shell.note(cosmetic_refused(THEME_REFUSED, &message));
        }

        shell.backfill();
        Ok(shell)
    }

    /// Reads the whole event log into the fold, before the first tick.
    ///
    /// Line numbers become `DeliveryIndex`es here, which is what makes at-least-once delivery
    /// safe: a re-read hands the fold the same positions for the same lines, so duplicates are
    /// absorbed rather than counted twice.
    fn backfill(&mut self) {
        match self.log.read_all() {
            Ok(read) => {
                self.absorb(read.events, read.skipped, read.cursor);
                // **Once**, here, and never again this run (Q8 seq 3): the greatest delivery
                // position each Session had when the backfill ended is the boundary between
                // "already shown to me" and "this turn ended while I was watching". Re-reading it
                // from the live fold each tick would move the boundary with every new edge and
                // quietly un-make the Done of the turn that just crossed it.
                self.delivery_watermark = Some(self.folded.delivery_watermark());
            }
            Err(error) => {
                let cards = match self.ui.words() {
                    Words::Necromancer => "Cards",
                    Words::Plain => "rows",
                };
                self.note(degradation(
                    NoticeScope::EventLog,
                    "event log unreadable",
                    &format!(
                        "expected to backfill from {}, found: {error}; \
                         {cards} will show Unknown until it can be read",
                        self.log.root().display()
                    ),
                ));
            }
        }
    }

    /// Folds one read's events and records the lines it could not read.
    fn absorb(&mut self, events: Vec<DeliveredEvent>, skipped: Vec<SkippedLine>, cursor: Cursor) {
        for delivered in events {
            self.folded.absorb(hook_event(&delivered));
            if let Some(observer) = self
                .runtime
                .as_ref()
                .and_then(|runtime| runtime.observer.as_ref())
            {
                observer.event_folded(&delivered);
            }
        }
        for line in skipped {
            self.note(degradation(
                NoticeScope::EventLog,
                "event line skipped",
                &format!(
                    "{}:{}: expected {}, found: {}",
                    line.path.display(),
                    line.line,
                    line.expected,
                    line.found
                ),
            ));
        }
        self.cursor = cursor;
    }

    /// Rotates oversized event files, ADR-0006's "policy in full" — the **one** call site per
    /// tick, yielding **one** outcome: [`EventLog::rotate`] either archives every live family
    /// over the size cap (and prunes what is beyond the kept window) and returns the list of what
    /// it did, or the attempt itself failed and that is the whole tick's rotation news, surfaced
    /// as a single [`NoticeScope::EventLog`] degradation. `EventLog::rotate` already owns
    /// check-size, rename, and prune together as one operation, so there is nothing to split
    /// here, and nothing here decides which files qualify — that policy lives in
    /// `agentlemancer-event-log` alone.
    ///
    /// The delivery cursor is **never** touched here. `DeliveryIndex` is `(generation,
    /// head_line, offset, line)`, every part computed from a line and the lines before it in its
    /// own file, and rotation only ever mints a higher generation and only ever prunes archives
    /// below the kept window (ADR-0006), so a line's position is identical before and after the
    /// rotation
    /// that archives it — there is no pre-rotation cursor state to carry forward or rebuild, and
    /// attempting to would be the exact bug three prior waves already made in glue like this.
    /// [`Self::pass`]'s next [`EventLog::read_since`] simply re-lists the (now renamed) families
    /// on its own next call; any lines it re-delivers under the archive's name land on the
    /// positions they always had and are absorbed as duplicates ([`FoldedEvents::absorb_all`]).
    fn rotate_events(&mut self) {
        if let Err(error) = self.log.rotate() {
            self.note(event_log_not_rotated(&error));
        }
    }

    /// One whole pass: read what is new, cross the ports, fold, persist iff changed.
    fn pass(&mut self) {
        self.tick = self.tick.saturating_add(1);
        let now = clock::now();
        // Expired receipts are dropped here and nowhere else, at the head of the pass whose `now`
        // every later judgement in this tick uses — so the list `gather` carries onto the snapshot
        // and the list `Self::just_spawned` reads cannot describe two different moments. Dropping
        // is the whole of expiry: what is left behind is exactly today's behaviour (`ADR-0007`).
        self.spawns.retain(|receipt| receipt.is_fresh(now));

        match self.log.read_since(&self.cursor) {
            Ok(read) => self.absorb(read.events, read.skipped, read.cursor),
            Err(error) => self.note(degradation(
                NoticeScope::EventLog,
                "event log unreadable",
                &format!("expected new lines, found: {error}"),
            )),
        }
        self.rotate_events();

        let folders: Vec<PathBuf> = self
            .folded
            .sessions()
            .map(|(_card, session)| session.cwd().to_path_buf())
            .collect();
        // Captured before `reload_portal` so a change made by another process (`gentle portal`, the
        // CTRL+ALT+. / CMD+. keybinding — `docs/wezterm.md`) between the last pass and this one is
        // detectable; a designation this shell made itself (`Self::designate_portal`) already
        // updated `self.portal.pane` in memory, so the sidecar read below finds no diff and stays
        // silent, exactly as it should.
        let portal_before = self.portal.pane;
        self.reload_portal();
        let snapshot = gather::gather(
            &self.ports,
            TickId::new(self.tick),
            now,
            &folders,
            &self.spawns,
            self.home.clone(),
        );
        // Requested and accepted in this one call on the UI thread: the reading always ranks
        // (`ADR-0031` "Ranking").
        let focus = snapshot.focus;
        let panes_read = matches!(snapshot.panes_reach, PortReach::Read);
        self.install_snapshot(snapshot, InstallationMode::Inline { portal_before });
        self.rank_accepted_focus(focus, panes_read);
    }

    /// The accepted tick's half of the go-to ranking (`ADR-0031` "Ranking"): its
    /// `list-clients` reading takes the next number when it is `Known`, and is remembered as the latest
    /// ([`FocusClock::last`], the baseline a fresh arming is stamped with); then every pane this tick's
    /// list does not hold is forgotten. A pane list the mux did not answer prunes nothing: an
    /// empty vector there is an absence, not a claim that every pane closed.
    fn rank_accepted_focus(&mut self, focus: FocusReading, panes_read: bool) {
        self.focus.last = Some(focus);
        match focus {
            FocusReading::Known(pane) => {
                let seq = self.focus.next();
                self.ui.note_focus(pane, seq);
            }
            FocusReading::NoClients
            | FocusReading::NoFocusField
            | FocusReading::Ambiguous
            | FocusReading::Unreachable => {}
        }
        if panes_read {
            self.ui.retain_focus(&self.panes);
        }
    }

    /// Answers the raise waits from one accepted tick's `list-clients` reading (`ADR-0038`): a Jump's or a
    /// landing's flash ([`RaiseWatch::deliver`]) and a Spell's Final focus transcript. Each says what the client
    /// reports — two consecutive fresh readings naming the pane, or the deadline's absence — and never "raised".
    fn report_raises(&mut self, reading: FocusReading, request: GatherRequestId) {
        let now = clock::now();
        if let Some(outcome) = self
            .raise_watch
            .deliver(reading, request, now, self.ui.flash())
        {
            self.ui.report(outcome);
        }
        if let Some(mut pending) = self.spell_raise.take() {
            match pending.report.deliver(reading, request, now) {
                RaiseWait::Waiting => self.spell_raise = Some(pending),
                RaiseWait::Reported => {
                    self.spells.note_focus_reported(&pending.asked);
                    self.spells.repin_open_transcript(&mut self.ui);
                }
                RaiseWait::Unreported => {
                    self.spells.note_focus_unreported(&pending.asked);
                    self.spells.repin_open_transcript(&mut self.ui);
                }
            }
        }
    }

    /// Casts the armed Session at the pane the user has focused since arming, if they have
    /// (`ADR-0017`).
    ///
    /// **Observed, never captured.** Nothing is intercepted and no key is grabbed: the user
    /// focuses a pane with their own `WezTerm` bindings or their mouse, and the ordinary tick
    /// notices. The whole rule is `agentlemancer_ui::touched_pane`'s, and the whole decision about
    /// whether that pane may be *taken* is `agentlemancer_ui::cast_at`'s — the same function the
    /// picker's own `enter` calls, so the two paths cannot answer differently.
    ///
    /// One cast per tick at most, and one per arming: `cast_at` disarms as it emits, so a second
    /// tick sees nothing armed and does nothing.
    ///
    /// `focus` is the accepted worker tick's `list-clients` reading with the gather request that took it, the
    /// second way a touch is seen (`ADR-0038`): consumed **after** the polled rule and only when that found
    /// no pane, it is a *transition* between consecutive `Known` readings from a gather requested after the arming
    /// ([`agentlemancer_ui::input::focus_touched_pane`]). An inline pass carries none.
    fn follow_a_touch(&mut self, focus: Option<(FocusReading, GatherRequestId)>) {
        if self.ui.armed().is_none() {
            return;
        }
        // Resolved against a clone of the arming, so `cast_at`'s own mutable borrow of `self.ui`
        // below does not have to coexist with a `UiView` borrowing the fields beside it.
        let mut target = self
            .ui
            .armed()
            .cloned()
            .and_then(|armed| agentlemancer_ui::touched_pane(&armed, &self.ui_view()));
        if let Some((reading, request)) = focus {
            // The baseline advances on every reading, a polled touch or not; the pane it finds counts only when the
            // polled rule found none. Spelled out beside the cast below for the same borrow reason.
            let view = UiView {
                derived: &self.derived,
                tracking: &self.tracking,
                catalog: &self.catalog,
                notices: &self.notices,
                panes: &self.panes,
                own_pane: self.own_pane,
                occupants: &self.occupants,
                since: &self.since,
                now: elapsed_now(self.runtime.as_ref()),
                cockpit: cockpit_facts(self.runtime.as_ref()),
            };
            let by_focus = self.ui.touch_by_focus(reading, request, &view);
            target = target.or(by_focus);
        }
        if let Some(target) = target {
            // `ui_view` borrows `self` whole, so the bundle is spelled out here rather than
            // reused: `cast_at` needs `self.ui` mutably beside a view of every field *except*
            // `ui`, which is a split the borrow checker can only see written out.
            let outcome = {
                let view = UiView {
                    derived: &self.derived,
                    tracking: &self.tracking,
                    catalog: &self.catalog,
                    notices: &self.notices,
                    panes: &self.panes,
                    own_pane: self.own_pane,
                    occupants: &self.occupants,
                    since: &self.since,
                    now: elapsed_now(self.runtime.as_ref()),
                    cockpit: cockpit_facts(self.runtime.as_ref()),
                };
                agentlemancer_ui::cast_at(&mut self.ui, &view, target)
            };
            match outcome {
                KeyOutcome::Act(intent) => self.act(intent),
                // A refused target has already reported itself and started its own shake, and the
                // Session stays armed: the user missed, their intent did not change. The shake
                // needs this shell's own frame driver, exactly as `Self::refuse` schedules one.
                // The last two are structurally unreachable — `cast_at` returns neither — and are
                // named rather than swept into a `_` arm.
                KeyOutcome::Handled
                | KeyOutcome::Ignored
                | KeyOutcome::DesignatePortal(_)
                | KeyOutcome::Spellbook(_)
                | KeyOutcome::CreateWorktree { .. }
                | KeyOutcome::SurveySweep { .. }
                | KeyOutcome::SurveyPrune { .. }
                | KeyOutcome::RunPrune { .. }
                | KeyOutcome::Quit => self.drive_shake(),
            }
        }
        // **Last, and after the cast** (`ADR-0017`, B2): this tick becomes the baseline the *next*
        // tick's inactive→active transition is measured against. Doing it first would make every
        // tick compare an observation with itself and therefore never see a transition at all. A
        // no-op once a landed cast has disarmed.
        self.ui.observe_panes(&self.panes);
    }

    /// This tick's [`UiView`] — the one bundle `draw`, `on_key`, `on_mouse` and the touch driver
    /// all read, built in one place so no two of them can disagree about what a frame may see.
    fn ui_view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: self.own_pane,
            occupants: &self.occupants,
            since: &self.since,
            now: elapsed_now(self.runtime.as_ref()),
            cockpit: cockpit_facts(self.runtime.as_ref()),
        }
    }

    /// **Screen corroboration** (`ADR-0013`), as the one place a tick may cross the mux twice.
    ///
    /// Three steps, and the order is the cost bound:
    ///
    /// 1. [`plan_probes`](agentlemancer_core::screen::plan_probes) reads the truth `reconcile` just
    ///    produced and names at most [`SCREEN_PROBES_PER_TICK`] panes — claude-code Cards that
    ///    read `Unknown` and have a pane verified *this* tick. **The gate is measured here, before
    ///    any process exists**, so a tick with no such Card returns having spent nothing at all.
    /// 2. [`gather::probe_screens`] spends one `wezterm cli get-text` per named pane, for as long
    ///    as [`gather::SCREEN_BUDGET_MILLIS`] allows — the cap bounds how many processes a tick
    ///    starts, that bounds how long they may keep it.
    /// 3. The screens go onto this tick's own snapshot and `reconcile` runs **again**, on the same
    ///    inputs plus that one field.
    ///
    /// **What this costs, stated honestly rather than as rarity.** A user with no Integration
    /// installed has claude-code Cards that read `Unknown` *permanently* — that is exactly the
    /// population this channel exists for — so for them a probing tick is the steady state, not an
    /// exception. The cost story is therefore the cap, the budget and the rotation, and not "this
    /// hardly ever happens": at most four `get-text` spawns per second, bounded in wall time,
    /// shared fairly among however many such Cards there are. A user whose Cards all carry hook
    /// reports plans nothing, spends nothing, and does not re-reconcile.
    ///
    /// **Why a second pure pass rather than carrying the screens into the next tick.** `reconcile`
    /// is a pure function over vectors and running it twice costs microseconds; a one-tick lag
    /// would cost a *second* of latency on the one state whose whole job is to summon a human, and
    /// would mean a screen read against tick N's panes being weighed against tick N+1's. The
    /// second pass is also strictly monotone — a screen can only turn `Unknown` into `Waiting` —
    /// so it cannot change which panes the first pass would have chosen and cannot oscillate.
    ///
    /// The second pass is handed the *first* pass's tracking, and the two `Reconciled` values are
    /// folded by [`Reconciled::merge`], which owns the "or the `changed` flags" fact structurally
    /// now rather than in this comment alone (a review finding on type honesty).
    fn corroborate_screens(
        &mut self,
        snapshot: &mut TickSnapshot,
        mut reconciled: Reconciled,
    ) -> Reconciled {
        let plan = screen::plan_probes(
            &reconciled.derived,
            self.screen_cursor.as_ref(),
            screen::SCREEN_PROBES_PER_TICK,
        );
        if plan.probe.is_empty() {
            return reconciled;
        }

        let read = gather::probe_screens(
            self.ports.mux.as_ref(),
            &plan.probe,
            snapshot.tick,
            snapshot.now,
            std::time::Duration::from_millis(gather::SCREEN_BUDGET_MILLIS),
        );
        // The rotation advances past the last pane actually **asked about**, not the last one
        // planned: a pane the budget skipped was never read, so starting the next tick after it
        // would make the budget a starvation instead of the deferral it is meant to be.
        if let Some(attempted) = plan
            .probe
            .iter()
            .rev()
            .find(|entry| !read.declined.iter().any(|(card, _why)| card == &entry.card))
        {
            self.screen_cursor = Some(attempted.card.clone());
        }

        if read.screens.is_empty() {
            // Not one reading came back — every probe was refused. The snapshot is therefore
            // byte-identical to the one already reconciled, and re-reconciling identical inputs
            // would produce an identical answer, so the pass is skipped rather than repeated —
            // and the failures themselves are not surfaced here on purpose: a pane that closed
            // between Rule V and the read costs exactly what an unrecognized screen costs, which
            // is nothing (`ADR-0013`). `gentle doctor` prints them.
            return reconciled;
        }
        snapshot.screens = read.screens;

        // Moved out, not cloned (review finding L-c): `Reconciled::merge` never reads
        // `self.tracking` — it is `second.tracking` that
        // wins outright — so there is nothing left to preserve in `reconciled.tracking` once this
        // second pass has consumed it. `std::mem::take` leaves a `TrackingState::default()`
        // behind, which is never observed: `merge`, below, overwrites the field unconditionally.
        // The same rule set as the first pass — Rule Tl's transforms are what the screens change,
        // and a second pass over a different engine would be a different rule engine (`ADR-0030`).
        let second = reconcile(
            snapshot,
            &self.folded,
            std::mem::take(&mut reconciled.tracking),
            &crate::rules::shared_manifest().rules,
        );
        reconciled.merge(second)
    }

    /// Handles one wake, plus everything already queued behind it.
    ///
    /// Coalescing matters: a burst of filesystem events (one per appended line) must cost one
    /// pass, not one per event. Every queued wake is drained first ([`drain_wakes`]), folded
    /// into "what has to happen", and then it happens once. `size` reads the terminal's size
    /// (`None` when it cannot be read) — only that is needed, to hit-test a mouse event against the
    /// layout it was last drawn into and to plan the frame about to be drawn.
    ///
    /// Input replay preserves the drain's arrival order: a batch containing a click followed by
    /// a keystroke must act on the Card the click just selected, never on whatever was selected
    /// before the batch arrived ([`InputEvent`]).
    ///
    /// The running Spell is polled **first, on every wake**, not at the head of a gather. Under
    /// `ADR-0024` a tick wake no longer guarantees a gather request (`request_batch` folds a tick
    /// into a gather already in flight), so a poll that rode the request could miss the wake on
    /// which a key arrives — and a Cast would then be refused as "already running" for a Spell
    /// whose child had already exited (measured: `J15`'s post-reservation step, regressed at
    /// `f677803`). The poll is a non-blocking queue drain; a key must see the child's exit if the
    /// supervisor has seen it.
    ///
    /// **Every** wake that does not quit ends in [`Self::reconcile_lanes`], whatever caused it
    /// (design R40): no input path can change what is drawn without the lanes hearing of it
    /// before the frame is drawn.
    fn serve(
        &mut self,
        first: Wake,
        woken: &mpsc::Receiver<Wake>,
        size: &dyn Fn() -> Option<(u16, u16)>,
    ) -> Flow {
        self.ui.set_spellbook_frame_height(self.finder_frame_size.1);
        self.spells.poll(&mut self.ui);
        self.poll_spell_file();
        let drained = drain_wakes(first, woken);

        for notice in drained.notices {
            self.note(notice);
        }
        for reading in drained.previewed {
            self.on_previewed(reading);
        }
        for round in drained.github {
            self.on_github(round);
        }
        for wake in drained.ledger {
            self.on_ledger(wake);
        }
        // A finished creation is settled before this wake's input is served, as a gathered
        // envelope is: a key typed after the Summon picker opened reaches the picker.
        // Sweep answers are settled the same way, before this wake's input (`ADR-0045`).
        for wake in drained.swept {
            self.settle_sweep(wake);
        }
        for wake in drained.pruned {
            self.settle_prune(wake);
        }
        for finished in drained.created {
            self.settle_creation(finished);
        }
        // A Spell file's worker answers settle before this wake's input, as a creation's do.
        for answer in &drained.spell_catalog {
            self.on_spell_catalog(answer);
        }
        for answer in drained.spell_repo {
            self.on_spell_repo(answer);
        }
        for wake in drained.spell {
            self.on_spell_wake(wake);
        }
        if drained.reload {
            self.reload_tracking();
        }
        if let Some(gathered) = drained.gathered {
            self.accept_async_gather(gathered);
        }
        if drained.derive {
            if self.runtime.is_some() {
                self.request_async_pass(
                    drained.gather_cause.unwrap_or(GatherCause::Tick),
                    drained.tick_wakes,
                );
            } else {
                self.pass();
            }
        }
        if let Some(focus) = drained.focus {
            // Focus is the one terminal report cosmetics follow: losing it cancels every finite
            // motion at once and gaining it restarts the idle wait (`ADR-0054`).
            self.ui.focus_changed(focus, clock::now());
            self.sync_producers();
        }
        if drained.shakes > 0 && self.ui.shake().is_some() {
            self.ui.advance_shake(drained.shakes);
            self.sync_producers();
        }
        if self.serve_input(&drained.input, size) == Flow::Quit {
            return Flow::Quit;
        }
        // The catalog the open surfaces draw is refreshed on a thread, never here (ADR-0024).
        self.pump_spell_catalog();
        let frame = size().map_or(self.finder_frame_size, |(width, height)| {
            (self.draw_columns(width), height)
        });
        self.plan_lanes(frame);
        Flow::Continue
    }

    /// Handles one batch's keys and mouse events in arrival order, each at the terminal's size as
    /// it reports it now.
    ///
    /// A key is judged against the current state's frame (design R22): a Card a shrink pushed off
    /// screen, or a row an overlay the previous key closed now shows, is judged as the screen now
    /// draws it. A mouse event names a place on the screen, so one queued behind an earlier input
    /// of the batch **that changed what is drawn** — the UI's own state, or anything past it (an
    /// Intent acted, a Portal designated, a Spellbook action, the Finder's late facts published)
    /// — is hit-tested against the frame last drawn, the one the user clicked on
    /// ([`Self::on_mouse`], Arc 17 final F-1, final-r2 F-1). An input that changed nothing (a
    /// button release, an unbound key) leaves the next mouse event judged exactly as an unqueued
    /// one. The UI state is compared only while a mouse event is still to come and nothing has
    /// changed yet, so a batch without one pays nothing for the comparison.
    fn serve_input(&mut self, input: &[InputEvent], size: &dyn Fn() -> Option<(u16, u16)>) -> Flow {
        let mut changed = false;
        for (index, event) in input.iter().enumerate() {
            if let Some((width, height)) = size() {
                self.ui.set_frame_size(self.draw_columns(width), height);
            }
            let mouse_follows = input
                .get(index + 1..)
                .is_some_and(|rest| rest.iter().any(|next| matches!(next, InputEvent::Mouse(_))));
            // A local key or button is the user acting: idle restarts and a running bout ends
            // (mouse motion never reaches the shell). Before the comparison's snapshot, so only
            // what the input itself changed makes a queued click judged against the drawn frame.
            self.ui.note_input(clock::now());
            let before = (mouse_follows && !changed).then(|| self.ui.clone());
            let served = match *event {
                InputEvent::Key(key) => {
                    self.begin_trace_key();
                    self.on_key(key)
                }
                InputEvent::Mouse(mouse) => self.on_mouse(mouse, size(), changed),
            };
            if served.flow == Flow::Quit {
                return Flow::Quit;
            }
            self.stamp_fresh_arming();
            if let Some(before) = before {
                changed = served.beyond_ui || self.ui != before;
            }
        }
        Flow::Continue
    }

    /// Stamps a newly-created arming with the client focus it was created under (`ADR-0038`).
    ///
    /// Runs after every drained input event, so a click or `ctrl-t` that armed on this wake is stamped
    /// before any reading of the next tick is considered: the last accepted tick's `list-clients` reading is
    /// the baseline the next one is a transition away from, and the highest gather request posted so far is the
    /// barrier — a reading whose gather was requested before the arming (a slow GUI's, in flight at the click) is
    /// history, never a gesture. A stamped arming keeps its stamp, so it names the instant the arming was created,
    /// and an unstamped one admits no focus touch at all (`agentlemancer_ui::focus_touched_pane` fails closed).
    /// Pure memory: no file, no process.
    fn stamp_fresh_arming(&mut self) {
        self.ui
            .stamp_focus(self.focus.last_reading(), self.focus.posted);
    }

    /// The barrier of a raise request about to be written: the highest gather request posted so far, which a
    /// reading must exceed to count as made after the request (`ADR-0038`). `None` before any gather was
    /// posted — nothing then waits.
    const fn raise_barrier(&self) -> Option<GatherRequestId> {
        self.focus.posted
    }

    /// Starts waiting for the client's report of the raise a Jump (or a landing) just asked for, remembering
    /// the flash the Jump raised: only that flash is ever replaced. With no flash up there is nothing to replace,
    /// so nothing waits.
    fn await_raise(&mut self, asked: &execute::RaiseAsked, barrier: GatherRequestId) {
        match self.ui.flash().cloned() {
            Some(shown) => {
                self.raise_watch.start(
                    agentlemancer_core::raise::RaiseReport::new(asked.pane, barrier, clock::now()),
                    shown,
                    asked.reported.clone(),
                    asked.unreported.clone(),
                );
            }
            None => self.raise_watch.cancel(),
        }
    }

    /// Re-reads `state.json` after another instance wrote it (last-write-wins).
    ///
    /// A failed reload keeps the tracking data already in memory and says so: overwriting the
    /// user's choices with `TrackingState::default()` because a file could not be parsed is
    /// exactly the silent reset `agentlemancer_store` refuses to perform.
    fn reload_tracking(&mut self) {
        // While a failed save has left memory ahead of disk (`ADR-0020` D4), the on-disk copy is
        // known-stale: reading it back would silently undo the user's standing choice. Skip until
        // a save succeeds. `tracking_unsaved` is only ever set by this shell's own failed save,
        // so a genuine cross-instance write still reloads in the ordinary case.
        if self.tracking_unsaved {
            return;
        }
        match self.store.load() {
            Ok(tracking) => {
                self.tracking = tracking;
                self.tracking_unsaved = false;
                self.drop_stale_hide_slot();
            }
            Err(error) => {
                let notice = reload_failed(self.store.state_path(), &error);
                self.note(notice);
            }
        }
    }

    /// Maps one keystroke to what the shell must do about it, and says whether it reached past
    /// the UI's own state ([`Served`]).
    fn on_key(&mut self, key: KeyEvent) -> Served {
        // A key is the user moving on: a raise confirmed after it would change a flash they
        // are no longer reading (`ADR-0038` C3).
        self.raise_watch.cancel();
        let armed_bare_escape = self.ui.armed().is_some()
            && key.code == KeyCode::Esc
            && key.modifiers == KeyModifiers::NONE;
        if !armed_bare_escape
            && let Some(action) = self.spells.sidebar_action(key, self.ui.overlay())
        {
            return Served {
                flow: self.on_spellbook_action(action),
                beyond_ui: true,
            };
        }
        let was_open = is_finder(self.ui.overlay());
        let was_held = holds_finder(self.ui.overlay());
        // **The seam** (`ADR-0016`): enrichment recorded since the last keystroke becomes visible
        // to filtering and ranking *here*, before this keystroke's own re-anchor and before the
        // frame that follows it — so one keystroke sees one set of facts.
        //
        // Gated on the keystroke actually **changing what the query selects**
        // ([`agentlemancer_ui::mutates_finder_query`]) and not merely on a key having been pressed.
        // `ADR-0016`: a late probe answer must never reorder results *under the user's
        // caret*, and `↓` is exactly when the caret is being aimed: publishing there would let a
        // fact that arrived while the user was reading move the row they were stepping onto. A
        // user who is retyping the query has already given up the row they were on.
        let publishes = was_open && agentlemancer_ui::mutates_finder_query(key);
        if publishes {
            self.catalog.enrichment.publish();
        }
        let view = UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: self.own_pane,
            occupants: &self.occupants,
            since: &self.since,
            now: elapsed_now(self.runtime.as_ref()),
            cockpit: cockpit_facts(self.runtime.as_ref()),
        };
        // Judged against the current state's frame (design R22), at the size `serve` recorded
        // from the terminal just before this key.
        let outcome = handle_key(key, &mut self.ui, &view);

        self.settle_finder(was_held);
        // The UI may have refused something on its own and started a shake for it (`cast_at`,
        // `ADR-0017` D12). Only this crate can make time pass for one.
        self.drive_shake();

        let beyond_ui = publishes || reaches_past_the_ui(&outcome);
        // Exhaustive: a new outcome must be given a place here, not defaulted into "redraw".
        let flow = match outcome {
            KeyOutcome::Quit => {
                self.spells.shutdown();
                Flow::Quit
            }
            KeyOutcome::Ignored | KeyOutcome::Handled => Flow::Continue,
            // Before the first gather nothing that reaches the world is let through (`ADR-0054`):
            // the UI's allowlist makes these unreachable, and this is the defence under it.
            KeyOutcome::DesignatePortal(_)
            | KeyOutcome::Spellbook(_)
            | KeyOutcome::SurveySweep { .. }
            | KeyOutcome::SurveyPrune { .. }
            | KeyOutcome::RunPrune { .. }
            | KeyOutcome::CreateWorktree { .. }
                if self.world_held() =>
            {
                self.ui.flash_still_reading();
                Flow::Continue
            }
            KeyOutcome::DesignatePortal(pane) => {
                self.designate_portal(pane);
                Flow::Continue
            }
            KeyOutcome::Spellbook(action) => self.on_spellbook_action(action),
            KeyOutcome::SurveySweep { crypt, folders } => {
                self.start_survey(crypt, folders);
                Flow::Continue
            }
            KeyOutcome::SurveyPrune { crypt } => {
                self.start_prune_survey(&crypt);
                Flow::Continue
            }
            KeyOutcome::RunPrune { preview } => {
                self.start_prune_run(preview);
                Flow::Continue
            }
            KeyOutcome::CreateWorktree { crypt, name } => {
                self.start_creation(&crypt, &name);
                Flow::Continue
            }
            KeyOutcome::Act(intent) => {
                self.act(intent);
                Flow::Continue
            }
        };
        Served { flow, beyond_ui }
    }

    /// Settles every Spellbook effect at the shell boundary that owns filesystem and process I/O.
    fn on_spellbook_action(&mut self, action: agentlemancer_ui::SpellbookAction) -> Flow {
        match action {
            agentlemancer_ui::SpellbookAction::Open => {
                let opening = self.spellbook_opening();
                let asked =
                    opening.context.selected.as_ref().and_then(|selected| {
                        Some((selected.card.clone(), selected.folder.clone()?))
                    });
                let spellbook = self.spells.open_spellbook(&self.ui, opening);
                self.ui.open_spellbook(spellbook);
                // The executable's repository is asked off the input path; its `enter` waits for it.
                if let (Some((card, folder)), Some(wake)) = (asked, self.wake.clone()) {
                    self.spells.request_repo_ask(
                        &mut self.ui,
                        &card,
                        folder,
                        self.ports.repos.clone(),
                        &wake,
                    );
                }
                // The height has to be supplied *here*, and the transcript re-pinned against it,
                // because opening is the one path that computes a scroll before the overlay knows
                // how tall it is: `SpellRuns::open_spellbook` re-projects the most recent retained
                // transcript over a state whose viewport is still the one-line placeholder
                // `SpellbookState::from_snapshot` starts with. Reopening onto a *completed* run
                // would otherwise draw exactly that run's last line and nothing else — `poll`,
                // which re-pins every tick, returns early once nothing is running.
                self.ui.set_spellbook_frame_height(self.finder_frame_size.1);
                self.spells.repin_open_transcript(&mut self.ui);
            }
            agentlemancer_ui::SpellbookAction::Close => self.ui.close_overlay(),
            agentlemancer_ui::SpellbookAction::Summon(folder) => self.ui.open_summon_at(folder),
            agentlemancer_ui::SpellbookAction::SummonUnavailable => {
                let words = self.ui.words();
                let reason = match words {
                    Words::Necromancer => {
                        "no Crypt is selected, so there is no folder to Summon in — select a Crypt or one of its Cards first"
                    }
                    Words::Plain => {
                        "no folder is selected, so there is nowhere to start in — select a folder or one of its rows first"
                    }
                };
                self.ui.report(ActionOutcome::Unavailable {
                    action: Term::Summon.display(words).to_owned(),
                    reason: reason.to_owned(),
                });
            }
            agentlemancer_ui::SpellbookAction::Quit => {
                self.spells.shutdown();
                return Flow::Quit;
            }
            agentlemancer_ui::SpellbookAction::Begin { spell } => self.begin_spell_file(&spell),
            agentlemancer_ui::SpellbookAction::CastKey { key } => self.begin_spell_key(key),
            agentlemancer_ui::SpellbookAction::Answered { spell, answers } => {
                self.answer_spell_file(&spell, answers);
            }
            agentlemancer_ui::SpellbookAction::CancelCast => self.cancel_spell_cast(),
            agentlemancer_ui::SpellbookAction::Ignored
            | agentlemancer_ui::SpellbookAction::DigitFeedback(_)
            | agentlemancer_ui::SpellbookAction::Handled
            | agentlemancer_ui::SpellbookAction::Cast { .. }
            | agentlemancer_ui::SpellbookAction::Refuse(_)
            | agentlemancer_ui::SpellbookAction::CancelRunning
            | agentlemancer_ui::SpellbookAction::RefuseQuit(_) => {
                self.ui.set_spellbook_frame_height(self.finder_frame_size.1);
                self.spells
                    .settle_action(action, &mut self.ui, self.config.words());
            }
        }
        Flow::Continue
    }

    /// Freezes the selected Card, Summon folder, vocabulary, and resolved Spellbook path together.
    fn spellbook_opening(&self) -> crate::spell::SpellbookOpening {
        let view = self.ui_view();
        let selected = self.selected_spell_card(&self.ui, &view);
        let summon_folder = agentlemancer_ui::summon_folder_for_selection(&self.ui, &view);
        crate::spell::SpellbookOpening {
            context: agentlemancer_core::spell::SpellContext { selected },
            summon_folder,
            project: agentlemancer_ui::spell_project_for_selection(&self.ui, &view),
        }
    }

    /// The selected Card's facts as a Spell's context. A Card selected in a section or under its
    /// worktree is the same Card; a header or a worktree row selects no Card, and neither does a
    /// Card row the list does not draw whole (slice5-r3 F-1): the context is what the user can
    /// see selected. The Card's repository root is **not** read here: it stays `None`, "not read
    /// yet", and the Spellbook's repository ask fills it off the input path (`ADR-0058`;
    /// `ADR-0057`, D10).
    fn selected_spell_card(
        &self,
        ui: &UiState,
        view: &UiView<'_>,
    ) -> Option<agentlemancer_core::spell::SelectedSpellContext> {
        let on_screen = agentlemancer_ui::selected_card_on_screen(ui, view)?;
        let id = &on_screen;
        let card = self.derived.cards.iter().find(|card| &card.id == id)?;
        let crypt = self
            .derived
            .crypts
            .iter()
            .find(|crypt| crypt.cards.contains(id))
            .map(|crypt| crypt.id.clone())
            .filter(|crypt| !crypt.as_path().as_os_str().is_empty());
        let folder = (!card.folder.as_os_str().is_empty()).then(|| card.folder.clone());
        Some(agentlemancer_core::spell::SelectedSpellContext {
            card: card.id.clone(),
            folder,
            crypt,
            chamber: self.chamber_of.get(id).cloned(),
            repo_root: None,
        })
    }

    /// Maps one mouse event to what the shell must do about it.
    ///
    /// **A click can open the Finder too** — the detail pane's action labels are dispatched as
    /// their keys (design R32); the Crypt header's `f` strip that first did so (wave 23) is gone
    /// (ADR-0035, design R8) — so this path runs [`Self::settle_finder`] on exactly the same
    /// transition [`Self::on_key`] does. It did not, for one wave, and the consequence was precise:
    /// the only mouse way into
    /// the Finder rendered "Catalog not loaded" until some later keystroke happened to warm it
    /// (QA finding, wave 23). The paragraph that used to stand here said a click never opens the
    /// overlay; it was true when it was written and became false in the change that added the
    /// glyph, which is why the rule now lives in one method both paths call rather than in prose
    /// next to one of them.
    ///
    /// Hit-testing needs the terminal size the frame was actually drawn into
    /// ([`agentlemancer_ui::handle_mouse`]'s own contract), read for this event as `size`; a failed
    /// [`TerminalSession::size`] (`None`) is treated as "drop this one event" rather than a
    /// notice — it is a momentary read, the next successful draw already reports terminal trouble
    /// on its own ([`Self::redraw`]), and a notice per dropped mouse event would drown that one
    /// out.
    ///
    /// **A mouse event `behind_change` — queued behind an earlier input of its batch that changed
    /// what is drawn ([`Self::serve_input`]) — is hit-tested against the frame last drawn**
    /// ([`Self::drawn`], [`agentlemancer_ui::handle_mouse_as_drawn`]), not the current state's: that
    /// input may have moved a row (a selection growing a row, a fold) or opened, closed or changed
    /// an overlay, and no frame has shown it, so the place the user clicked names what was drawn
    /// there — and acts only while that is still there (Arc 17 final F-1, final-r2 F-1). With no
    /// frame known at the size it arrived in (the last draw failed, or the terminal resized since)
    /// the screen it landed on is unknown, and it is dropped like an unread size.
    fn on_mouse(
        &mut self,
        mouse: MouseEvent,
        size: Option<(u16, u16)>,
        behind_change: bool,
    ) -> Served {
        let Some((width, height)) = size else {
            return Served {
                flow: Flow::Continue,
                beyond_ui: false,
            };
        };
        let width = self.draw_columns(width);
        let was_open = holds_finder(self.ui.overlay());
        let view = UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: self.own_pane,
            occupants: &self.occupants,
            since: &self.since,
            now: elapsed_now(self.runtime.as_ref()),
            cockpit: cockpit_facts(self.runtime.as_ref()),
        };
        let outcome = if behind_change {
            match self.drawn.as_ref() {
                Some(drawn)
                    if (drawn.layout.area.width, drawn.layout.area.height) == (width, height) =>
                {
                    handle_mouse_as_drawn(mouse, &mut self.ui, &view, &drawn.layout, &drawn.ui)
                }
                Some(_) | None => KeyOutcome::Ignored,
            }
        } else {
            // Resolved against the current state's frame (design R22) at the size the click
            // arrived in: no earlier input of this batch has changed anything since the last draw.
            handle_mouse(mouse, &mut self.ui, &view, width, height)
        };

        self.settle_finder(was_open);
        // As in `on_key`: the UI may have started a shake this crate must drive (D12).
        self.drive_shake();

        let beyond_ui = reaches_past_the_ui(&outcome);
        // Exhaustive: a new outcome must be given a place here, not defaulted into "redraw".
        let flow = match outcome {
            KeyOutcome::Quit => Flow::Quit,
            KeyOutcome::Ignored | KeyOutcome::Handled => Flow::Continue,
            // Before the first gather nothing that reaches the world is let through (`ADR-0054`):
            // the UI's allowlist makes these unreachable, and this is the defence under it.
            KeyOutcome::DesignatePortal(_)
            | KeyOutcome::Spellbook(_)
            | KeyOutcome::SurveySweep { .. }
            | KeyOutcome::SurveyPrune { .. }
            | KeyOutcome::RunPrune { .. }
            | KeyOutcome::CreateWorktree { .. }
                if self.world_held() =>
            {
                self.ui.flash_still_reading();
                Flow::Continue
            }
            // No mouse gesture is bound inside the Portal picker (`agentlemancer_ui::handle_mouse`), so
            // this is unreachable today; it is answered rather than ignored so that binding one
            // later cannot silently do nothing.
            KeyOutcome::DesignatePortal(pane) => {
                self.designate_portal(pane);
                Flow::Continue
            }
            KeyOutcome::SurveySweep { crypt, folders } => {
                self.start_survey(crypt, folders);
                Flow::Continue
            }
            KeyOutcome::SurveyPrune { crypt } => {
                self.start_prune_survey(&crypt);
                Flow::Continue
            }
            KeyOutcome::RunPrune { preview } => {
                self.start_prune_run(preview);
                Flow::Continue
            }
            KeyOutcome::CreateWorktree { crypt, name } => {
                self.start_creation(&crypt, &name);
                Flow::Continue
            }
            KeyOutcome::Act(intent) => {
                self.act(intent);
                Flow::Continue
            }
            KeyOutcome::Spellbook(action) => self.on_spellbook_action(action),
        };
        Served { flow, beyond_ui }
    }

    /// What a Bury must remember about the world it saw, or `None` for every other `Intent`.
    ///
    /// `ADR-0020`, D4: read *before* `plan` runs and before `self.tracking` is adopted, because
    /// both the Card and its standing "before" must describe the world this Bury actually saw —
    /// never the tracking value `SaveTracking` is about to replace. Lives here rather than inline
    /// in [`Shell::act`] so that `act` stays under the line limit while the match below keeps
    /// naming every `Intent` variant: a fourteenth variant must not compile until it has decided
    /// whether a Bury completion is one of its facts.
    fn bury_completion_facts(
        &self,
        intent: &Intent,
    ) -> Option<(
        agentlemancer_core::domain::CardId,
        Option<agentlemancer_core::domain::Standing>,
        String,
    )> {
        match intent {
            Intent::Bury { card } => {
                // A3/D17(e): the Card's own *stored* title, captured now — never re-read from
                // native state at the footer seam below (`bury_done_summary`'s own doc).
                let title = self
                    .derived
                    .cards
                    .iter()
                    .find(|found| &found.id == card)
                    .map_or_else(String::new, |found| found.title.clone());
                Some((card.clone(), self.tracking.standing(card), title))
            }
            Intent::Summon { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Resurrect { .. }
            | Intent::Jump { .. }
            | Intent::Call { .. }
            | Intent::Slay { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom => None,
        }
    }

    /// The reaches one `Intent` earns **if it lands** (Q7 seq 4, `ADR-0029`).
    ///
    /// One fact per action, named by what the action was; which of them is *attendance* is
    /// [`Reach::is_attendance`]'s, in the core. Three of the five arms are obvious from the
    /// `Intent`; the fourth, [`Reach::Banish`], is not an `Intent` at all but a side effect of a
    /// Portal rotation, so [`Self::act`] mints it from the pane that lost the Portal.
    ///
    /// A **Cast** arrival is a `Reach::PortalArrival` for the Session that arrived: a Summon has
    /// no Card yet — the harness mints that id and a later observation learns it — so a fresh
    /// Session's arrival records no reach at all, which is the honest absence rather than a Card
    /// this command cannot name.
    fn action_reaches(
        intent: &Intent,
        derived: &Derived,
    ) -> Vec<agentlemancer_core::reconcile::Reached> {
        use agentlemancer_core::reconcile::{Reach, Reached};
        let reached = |card: &agentlemancer_core::domain::CardId, by| {
            vec![Reached {
                card: card.clone(),
                by,
            }]
        };
        match intent {
            Intent::Jump { card } => reached(card, Reach::Jump),
            Intent::Call { card, .. } => reached(card, Reach::Call),
            Intent::Resurrect { card, .. } if Self::cast_placement(intent).is_some() => {
                reached(card, Reach::PortalArrival)
            }
            // The place a worktree go reaches is a Card's pane when one holds it: activating it
            // is a Jump, bringing a parked one here is a Call (`ADR-0029`'s attendance).
            Intent::GoToChamber {
                chamber,
                choice: GoChoice::Place(pane),
            } => derived
                .crypts
                .iter()
                .flat_map(|crypt| &crypt.chambers)
                .filter(|row| row.id == *chamber)
                .flat_map(|row| &row.places)
                .find(|place| place.pane.pane() == *pane)
                .and_then(|place| {
                    place.card.as_ref().map(|card| {
                        reached(
                            card,
                            if place.parked {
                                Reach::Call
                            } else {
                                Reach::Jump
                            },
                        )
                    })
                })
                .unwrap_or_default(),
            Intent::Summon { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Resurrect { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            // A zoom reaches no Card's pane: it resizes agentlemancer's own.
            | Intent::Zoom => Vec::new(),
        }
    }

    /// Records that one **completed** action reached `card`'s pane (Q7 seq 4).
    ///
    /// No predicate, no deduplication, no filtering: the list is the shell's own record of what
    /// it did, and `agentlemancer_core` alone decides what any of it means.
    fn note_reach(
        &mut self,
        card: &agentlemancer_core::domain::CardId,
        by: agentlemancer_core::reconcile::Reach,
    ) {
        self.reached.push(agentlemancer_core::reconcile::Reached {
            card: card.clone(),
            by,
        });
    }

    /// Records what one finished batch reached (Q7 seq 4, `ADR-0029`).
    ///
    /// **Completed** is the word: a batch that failed at a port reached nothing, so no reach of any
    /// kind is recorded for it — a Jump the mux refused must not read as somebody having looked at a
    /// pane. Besides the reaches the `Intent` itself named, a rotation reaches one more Card than the
    /// user pointed at: it lands a newcomer in the Portal's place and **Banishes** whoever was there
    /// (`ADR-0009` — alive, still working, out of sight), and the pane that lost the Portal is the
    /// fact. The Card whose verified pane that was is whose Card this is; a pane no Card holds is
    /// nobody's Card, and nothing is invented for it.
    fn note_landed_reaches(
        &mut self,
        reaches: &[agentlemancer_core::reconcile::Reached],
        batch: &crate::execute::Batch,
        portal_before: Option<PaneId>,
        succeeded: bool,
    ) {
        if !succeeded {
            return;
        }
        for reach in reaches {
            self.note_reach(&reach.card, reach.by);
        }
        if let Some(rotated) = batch.portal.as_ref()
            && rotated.pane != portal_before
            && let Some(banished) = self.card_owning_pane(portal_before)
        {
            self.note_reach(&banished, agentlemancer_core::reconcile::Reach::Banish);
        }
    }

    /// The Card whose pane `pane` was this tick, `None` when no Card holds it.
    ///
    /// Read off [`Self::derived`] — the same Cards the sidebar is drawing, with the verified pane
    /// `reconcile`'s Rule V minted for them — so the answer cannot disagree with what the user is
    /// looking at. Never a guess: a pane two Cards contest, a pane no Card has, and a pane that
    /// closed since all simply answer `None`.
    fn card_owning_pane(&self, pane: Option<PaneId>) -> Option<agentlemancer_core::domain::CardId> {
        let wanted = pane?;
        self.derived
            .cards
            .iter()
            .find(|card| {
                card.pane
                    .as_ref()
                    .is_some_and(|verified| verified.pane() == wanted)
            })
            .map(|card| card.id.clone())
    }

    /// Plans one `Intent` against this tick's truth and carries out whatever it decided.
    ///
    /// Every branch reports: `Do` reports once per `Command`, `NeedsConfirm` arms the modal the
    /// user answers, `Refuse` renders the reason `plan` wrote. Nothing here is silent.
    #[expect(
        clippy::too_many_lines,
        reason = "One `plan` verdict, four arms, and every consequence of the command batch stays visible next to the command that earned it."
    )]
    fn act(&mut self, intent: Intent) {
        // Before the first gather there is no world to act on (`ADR-0054`): the UI's startup
        // allowlist makes this unreachable, and this is the defence under it.
        if self.world_held() {
            self.ui.flash_still_reading();
            return;
        }
        // What the outcome may earn, read off the intent before `plan` consumes it.
        let effect_intent = EffectIntent::of(&intent);
        let progress = is_progress_intent(&intent);
        // `ADR-0020`, D3/D6: `Intent::Undo`/`Intent::ArchiveWorktree` cannot carry shell-private
        // state (the undo slot, a fresh D10 probe) from the keystroke that raised them — this is
        // the one place both are attached, fresh, immediately before anything below reads them.
        let intent = self.enrich(intent);
        let action = action_label(&intent, self.ui.words());
        let facts = self.plan_facts(&intent);
        // **A cast settles on its outcome, never on the keypress** (`ADR-0017`, B3). Eligibility
        // is only the first of three defence lines; `plan`'s `TargetUnobserved` and the mux's own
        // orphan guard both answer down here, and a Session disarmed at the keystroke would leave
        // those refusals landing on a plain Finder with the user's intent already thrown away.
        //
        // **The predicate is the placement, not the facts** (D4). It read
        // `cast_target_facts(..).is_some()` first, which is `None` in *exactly* the case
        // `TargetUnobserved` fires — so the settle seam was bypassed on its own primary trigger:
        // the arming stayed pending forever, and the mismatch sub-case shook twice. What makes an
        // `Intent` a cast is that it carries `Placement::AtPane`, and nothing else.
        let casting = Self::cast_placement(&intent).is_some();
        // `enter` on an unraised Finder row Raises **and stays open** (`ADR-0016`), so the row the
        // user is still looking at must show the badge the keystroke just earned. Nothing else
        // re-reads the Catalog inside an open Finder, and a Raise is exactly the moment the answer
        // changed. Cheap by construction: it fires on one `Intent` and only while the overlay is
        // open. It does cost the enrichment cache — a refresh is a new `CatalogView` — which is
        // the honest trade: a Raise changed the world, so what was probed about it is re-earned.
        let refresh_after = matches!(intent, Intent::Raise { .. }) && is_finder(self.ui.overlay());

        let bury_completion_facts = self.bury_completion_facts(&intent);
        // `ADR-0020`, D3: "one `u` consumes it" — a *successful* Undo's own `SaveTracking`
        // clears the slot it just spent, below, once the batch is known to be landed.
        let is_undo = matches!(intent, Intent::Undo { .. });
        // `ADR-0031`, R3: a project hide from the sidebar (the header key — the CLI's runs in
        // another process) joins the same one-step slot, earned only once its save lands. The
        // title is read now, for the success line, while this tick still draws the header.
        let hidden_crypt = if let Intent::HideCrypt { crypt } = &intent {
            let title = self
                .derived
                .crypts
                .iter()
                .find(|drawn| drawn.id == *crypt)
                .map(|drawn| drawn.title.clone())
                .unwrap_or_default();
            Some((crypt.clone(), title))
        } else {
            None
        };
        // The reaches this action earns **if it lands** (Q7 seq 4, `ADR-0029`), read off the intent
        // and this tick's Cards before `plan` moves it, and spent by `note_landed_reaches` below once
        // the batch is known to have landed — including the Banish a Portal rotation performs.
        let reaches = Self::action_reaches(&intent, &self.derived);
        let portal_before = self.portal.pane;

        // Rule Ar's step 3b (`ADR-0043`, L21): the offer's Yes runs the removal's scope gates on
        // fresh facts, so an offer made on an older tick refuses when the world changed under it.
        let scope_gate = if let Intent::ArchiveWorktree { folder, .. } = &intent {
            agentlemancer_core::worktree_remove::scope_refusal(
                folder,
                &self.removal_facts(folder),
                &self.derived.cards,
            )
        } else {
            None
        };
        let planned = match scope_gate {
            Some(reason) => Planned::Refuse(agentlemancer_core::plan::Refusal {
                refused: intent,
                reason: RefusalReason::RemovalRefused(reason),
            }),
            None => plan(intent, &self.derived, &self.tracking, &facts),
        };
        // A sweep's Yes: the shell starts it and runs its rows off the UI thread one at a time,
        // each decided by Rule Rw at its own turn (`ADR-0045`); nothing is executed here.
        let planned = match planned {
            Planned::Do(Command::StartSweep { project, picks, .. }, rest) if rest.is_empty() => {
                self.start_sweep(project, picks);
                return;
            }
            other => other,
        };
        match planned {
            Planned::Do(first, rest) => {
                // `Planned::Do(Command, Vec<Command>)` (L3): flattened back into one `Vec` here,
                // the shape `execute_all` and the loop below both still want — the type's job was
                // only to rule out an empty batch at the `plan` boundary, not to change what runs.
                let commands: Vec<Command> = std::iter::once(first).chain(rest).collect();
                let generation_commands = commands.clone();
                // A worktree removal is never batched (Rule Ar, Rule Rw): the batch is exactly
                // this one command, and its folder names the attempt from here to its report.
                let removal_row = removal_row(&commands);
                if let Some(row) = &removal_row {
                    self.begin_removal_observation(row);
                }
                // `plan` hands back the edited tracking data inside the command; adopting it
                // here is what makes the user's choice take effect *this* tick rather than after
                // the next reconcile. If the write below fails the choice still stands in this
                // session, and the failure is surfaced — never swallowed.
                for command in &commands {
                    if let Command::SaveTracking(tracking) = command {
                        self.tracking = tracking.clone();
                    }
                }
                let (batch, raised) = {
                    // `ADR-0036`, `ADR-0044`: only a Jump or a landing beside a place reads the
                    // bridge module's version line, and only then may it write the focus request
                    // — here, on the UI thread, between the frame already drawn and the next.
                    let raises = commands.iter().any(|command| {
                        matches!(
                            command,
                            Command::Activate(_)
                                | Command::SpawnLanding(agentlemancer_core::plan::LandingSpawn {
                                    at: agentlemancer_core::plan::LandingAt::Beside(_),
                                    ..
                                })
                        )
                    });
                    let bridge_module = self.bridge_module.as_deref();
                    let focus_token = if raises {
                        bridge_focus_token(bridge_module)
                    } else {
                        None
                    };
                    // `ADR-0038`: the highest gather request posted, noted **before** the
                    // request is written, so only a reading requested after it can report the raise.
                    let raise_barrier = if focus_token.is_some() {
                        self.raise_barrier()
                    } else {
                        None
                    };
                    // One clock reading for the whole action, taken here rather than inside
                    // `execute`, so a receipt's `at` is data the caller stamped (Time is data)
                    // and `execute` stays clock-free and testable.
                    let validated_portal = self.validated_portal();
                    // M-c: the assertion `ValidatedPortal::tick` exists to let a consumer make —
                    // trivially true today, since `Self::validated_portal` mints fresh from
                    // `self.tick` on every call, but a future refactor that starts caching or
                    // threading a `ValidatedPortal` across a tick boundary (the exact shape of the
                    // wave-18 regression this whole type was built to close) trips it immediately.
                    debug_assert_eq!(
                        validated_portal.tick(),
                        TickId::new(self.tick),
                        "a ValidatedPortal handed to this action must describe this tick"
                    );
                    let tick = TickContext::new(
                        validated_portal,
                        self.own_pane,
                        &self.panes,
                        &self.occupants,
                        clock::now(),
                    );
                    // The request writer, remembering the one request whose write landed — the
                    // shell's whole evidence that a raise is now worth confirming. The request
                    // carries its own window and confirmed words (`ADR-0044`): a spawned
                    // newcomer is in no listing taken before the batch, so nothing here looks
                    // one up.
                    let requested: std::cell::Cell<Option<execute::RaiseAsked>> =
                        std::cell::Cell::new(None);
                    let raise = focus_token.as_ref().map(|token| {
                        let requested = &requested;
                        move |asked: &execute::RaiseAsked| {
                            let written = crate::terminal::request_window_raise(token, asked.pane);
                            if written.is_ok() {
                                requested.set(Some(asked.clone()));
                            }
                            written
                        }
                    });
                    let window_raise = match &raise {
                        Some(raise) => execute::WindowRaise::Bridge(raise),
                        None => execute::WindowRaise::Unavailable,
                    };
                    let effects = Effects {
                        mux: self.ports.mux.as_ref(),
                        processes: self.ports.processes.as_ref(),
                        adapters: &self.ports.adapters,
                        store: &self.store,
                        config: &self.config,
                        portal: tick.portal,
                        portal_disqualified: tick.portal_disqualified,
                        own_pane: tick.own_pane,
                        panes: tick.panes,
                        occupants: tick.occupants,
                        now: tick.now,
                        words: self.ui.words(),
                        window_raise,
                        worktree_remover: self.worktree_remover.as_ref(),
                        branch_deleter: self.branch_deleter.as_ref(),
                        removal_reader: &self.ports.worktrees,
                    };
                    let batch = execute::execute_all(&effects, action, commands);
                    let unconfirmed = requested.take().zip(raise_barrier);
                    (batch, unconfirmed)
                };
                // The cache clear is ordered after the attempt but before its outcome is exposed
                // to any reporting surface, on both success and failure (`ADR-0024`).
                if let Some(row) = &removal_row {
                    self.invalidate_repo_cache_after_worktree_remove(row);
                }
                let mut batch = batch;
                let succeeded = batch.failures().next().is_none();
                self.note_landed_reaches(&reaches, &batch, portal_before, succeeded);

                // A batch that tried to persist tracking and failed leaves memory ahead of disk;
                // record that so a reload wake cannot read the stale disk back over it (D4, the
                // field's own doc). A successful one brings disk level with memory again.
                if generation_commands
                    .iter()
                    .any(|command| matches!(command, Command::SaveTracking(_)))
                {
                    self.tracking_unsaved = !succeeded;
                }
                self.finish_action_generation(&generation_commands, succeeded);
                if let Some(ref portal) = batch.portal {
                    self.portal = portal.clone();
                    self.save_portal();
                }
                // The one place a receipt is ever recorded, adopting exactly what `execute`
                // reported for the `Command`s that actually succeeded (`ADR-0007`'s one-outcome
                // invariant). Nothing here re-derives which spawns happened, and there is no other
                // writer: a receipt for a spawn that failed is not something this shell can spell.
                self.spawns.extend(batch.receipts.iter().cloned());
                self.queue_effects(effect_intent.as_ref(), &batch);
                if casting {
                    // Landed iff something was actually done and nothing failed at a port. A
                    // refusal never reaches here at all — `plan` answers those in the arm below.
                    self.settle_cast(batch.failures().next().is_none());
                }
                if bury_completion_facts.is_some() {
                    self.step_off_buried();
                }
                // `ADR-0020`, D4: "completed" is defined by `SaveTracking`'s own outcome, never
                // by having reached this line — a failed save earns neither the undo slot nor
                // an archive evaluation, and any earlier valid slot is left exactly as it was
                // (this branch simply does not touch `self.undo` in that case).
                self.settle_undo_slot(bury_completion_facts, is_undo, hidden_crypt, &mut batch);
                self.adopt_removal(&generation_commands, batch.removal.as_ref());
                // Only a landed write is an observation of the record: a failed one left memory
                // ahead of disk, and its unpersisted state must not spend the slot (slice4-r2 F-2),
                // and a later batch that writes nothing is no observation either while memory is
                // still ahead of disk (slice4-r3 F-2).
                if succeeded && !self.tracking_unsaved {
                    self.drop_stale_hide_slot();
                }
                if let Some(row) = &removal_row {
                    self.observe_removal_reported(row, succeeded);
                }
                self.report(&batch, progress);
                // `ADR-0055`: git's completed refusal of `d`'s plain attempt, with what it
                // protects known, opens the second, typed dialog over the same report.
                if let Some(offer) = batch.force_offer.take() {
                    self.ui.open_force_remove(offer);
                }
                // A written raise request now waits for the client's report (`ADR-0038`);
                // until two fresh readings (or the deadline) say, the flash says what was asked.
                if let Some((asked, barrier)) = raised {
                    self.await_raise(&asked, barrier);
                }
            }
            // A confirmation is not an answer yet, and the `Intent` it carries holds the target,
            // so the arming has done its job: `arm_confirmation` clears it with every other
            // overlay change, and the confirmed re-submission carries `Placement::AtPane` on its
            // own (`ADR-0017`).
            Planned::NeedsConfirm(confirmation) => self.ui.arm_confirmation(confirmation),
            // A cast's refusal shakes **once**: `settle_cast` starts the shake on the armed
            // Session (which is the row the refusal is about) and `refuse` would start a second
            // one on the same Card. Whichever runs, exactly one does — and `refuse` still owns the
            // words, the hint budget and the notice for every refusal, cast or not.
            Planned::Refuse(refusal) => {
                if casting {
                    let effect = self.settle_cast(false);
                    self.report_refusal(&refusal, effect);
                } else {
                    self.refuse(&refusal);
                }
            }
        }
        if refresh_after {
            self.refresh_catalog();
        }
    }

    /// Settles a cast that has been answered: clears the arming when it landed, keeps it and
    /// shakes when it did not (`ADR-0017`, B3).
    ///
    /// The shake needs the shell's own frame driver, which is why this is not simply
    /// [`UiState::settle_cast`]: that method starts the animation, and [`Self::drive_shake`]
    /// schedules the bounded wakes that advance it — the same pair [`Self::refuse`] already keeps.
    fn settle_cast(&mut self, landed: bool) -> RefusalEffect {
        let started = self.ui.settle_cast(landed);
        self.drive_shake();
        RefusalEffect::of(started)
    }

    /// Schedules the bounded wakes that advance whatever shake is currently running
    /// (`ADR-0017`, D12).
    ///
    /// **A shake is two halves that live in two crates**: `UiState::start_shake` sets frame zero,
    /// and *only* the shell can make time pass — [`poll::spawn_shake`] posts [`SHAKE_FRAMES`]
    /// bounded wakes and then stops (`ADR-0005`: no loop, no timer to cancel, nothing to leak).
    /// Until this wave the only site that started a shake was [`Self::refuse`], which scheduled
    /// its own; `agentlemancer_ui::cast_at` is the first shake this crate does **not** start, and its
    /// refusals came back through the ordinary `KeyOutcome::Handled` path with nobody scheduling
    /// anything. QA measured the consequence byte-precisely: the armed banner shifted one column
    /// on the refusal tick and **stayed there for the rest of the arming**, while the sidebar's own
    /// Card rows decayed correctly in the same session — a permanent "something just went wrong"
    /// on a surface where nothing was still going wrong.
    ///
    /// Idempotent in the safe direction: scheduling twice for one shake makes it end *sooner*,
    /// never later, because [`UiState::advance_shake`] coalesces the wakes it was sent and a shake
    /// that has run its course ignores the rest.
    fn drive_shake(&mut self) {
        if self.ui.shake().is_some()
            && let Some(wake) = self.wake.clone()
        {
            // One producer at a time: a newer shake replaces the older one in the UI, so the older
            // thread stops with it.
            if let Some(older) =
                self.shake_stop
                    .replace(poll::spawn_shake(wake, SHAKE_FRAMES, SHAKE_FRAME_INTERVAL))
            {
                older.stop();
            }
        }
    }

    /// Answers one refusal: the shake of the Card or header it names, and the words as
    /// [`HintMode`] says **only while that shake is seen** (`ADR-0005`, "Refusal hints", amended
    /// 2026-11-15 by bugfix-3).
    ///
    /// The effect is the answer when it is on screen: a refusal that names a Card (or is a
    /// refused `h`) and whose shake starts and is painted displaced explains itself as `hints`
    /// says — `once` shows each *kind* in full the first time, `always` every time, `never` the
    /// effect alone. Any other refusal — one that names nothing to shake, or whose shake could not
    /// start or was not displaced by the first painted frame — always shows its words, in every
    /// mode ([`Self::report_refusal`]). Nothing here touches degradation notices, which stay
    /// verbose forever because a degraded reading is not something a user learns once and then
    /// stops needing.
    fn refuse(&mut self, refusal: &Refusal) {
        let effect = if let Some(card) = refused_card(refusal) {
            let started = self.ui.start_shake(card);
            self.drive_shake();
            RefusalEffect::of(started)
        } else if let Intent::HideCrypt { crypt } = &refusal.refused {
            // A refused `h` names no Card — `(no folder)` has no path to hide (`ADR-0031`, r7
            // F-3), or the project is already hidden — so the header the key was pressed on is
            // the row that shakes.
            let started = self.ui.start_header_shake(crypt.clone());
            self.drive_shake();
            RefusalEffect::of(started)
        } else {
            RefusalEffect::Nothing
        };
        self.report_refusal(refusal, effect);
    }

    /// The **words** half of a refusal, given what its effect did — for [`Self::refuse`] and the
    /// one caller that has already started a shake ([`Self::settle_cast`], `ADR-0017` D4).
    ///
    /// **The one place the hint rule lives** (`ADR-0005`, bugfix-3 amendment): the hint gates the
    /// words of a refusal whose shake started ([`RefusalEffect::Shook`]); the words then wait on
    /// that shake ([`UiState::hold_words`]) and are shown at the first settle that does not
    /// paint it displaced. A refusal whose effect is [`RefusalEffect::Nothing`] shows its words
    /// every time. Split out rather than guarded inside [`Self::refuse`]: a cast whose arming was
    /// refused has already had its effect, on the row the refusal is about, and running `refuse`
    /// whole would shake the same Card a second time.
    ///
    /// A worktree-removal refusal is also kept in Notices (`ADR-0055`'s convention).
    fn report_refusal(&mut self, refusal: &Refusal, effect: RefusalEffect) {
        // The typed confirmation's refusals answer something the operator just typed and spent a
        // dialog on (`ADR-0055`): never a tutorial the hint budget could have used up.
        let typed = matches!(refusal.refused, Intent::ForceRemoveWorktree { .. });
        // Evaluated in every case, so the sidecar records a kind exactly when it did before.
        let due = typed || self.hint_is_due(refusal_kind(&refusal.reason));
        if due || effect == RefusalEffect::Nothing {
            self.ui.report(ActionOutcome::Refused(refusal.clone()));
        } else {
            self.ui.hold_words(refusal.clone());
        }
        if typed
            || matches!(
                refusal.reason,
                RefusalReason::RemovalRefused(_) | RefusalReason::ArchiveRefused(_)
            )
        {
            // The flash is one line and the next outcome replaces it: the explanation is kept as
            // a notice (`ADR-0055`, Q10), beside git's own refusal where there is one.
            let words = self.ui.words();
            let notice = Notice {
                severity: NoticeSeverity::Failed,
                scope: NoticeScope::Action,
                summary: refusal.reason.compact_in(words),
                detail: refusal.reason.full_in(words),
            };
            if !self.action_failures.contains(&notice) {
                self.action_failures.push(notice);
            }
        }
    }

    /// Whether this refusal explains itself in full, and remembers that it did.
    ///
    /// The decision itself is [`hint_decision`], pulled out so it is exercised by a test without
    /// a whole `Shell`; this method is left with exactly the IO that decision earns: writing the
    /// sidecar, and only when the seen-set actually changed, so a user who keeps pressing the
    /// same refused key writes it once.
    fn hint_is_due(&mut self, kind: HintKind) -> bool {
        let (due, changed) = hint_decision(self.config.hints, &mut self.hints, kind);
        if changed {
            let path = sidecar::hints_path_in(&self.data_dir);
            if let Err(error) = sidecar::save_hints(&path, &self.hints) {
                let notice = degradation(
                    NoticeScope::Store,
                    "hints not saved",
                    &format!("{error}; this hint will be shown again next time"),
                );
                self.note(notice);
            }
        }
        due
    }

    /// Records one action's whole batch: every failure in the notices, one line on the flash.
    ///
    /// The flash has room for one outcome and `UiState::report` replaces what is there, so
    /// reporting command by command would let a later success erase an earlier failure —
    /// `Batch::surfaced` makes that choice once, and prefers the first failure. Every failure is
    /// still recorded, so nothing is lost to the line that did not fit.
    fn report(&mut self, batch: &execute::Batch, progress: bool) {
        self.action_failures = batch
            .failures()
            .filter_map(|outcome| match outcome {
                ActionOutcome::Failed { action, detail } => {
                    Some(Notice::action_failed(action.clone(), detail.clone()))
                }
                ActionOutcome::Refused(_)
                | ActionOutcome::Unavailable { .. }
                | ActionOutcome::Done { .. } => None,
            })
            .collect();
        self.action_failures
            .extend(batch.degradations.iter().cloned());
        if let Some(outcome) = batch.surfaced() {
            // A removal-class outcome ranks as progress in the immersive footer, beside the sweep's
            // clause, whatever path carries it; every other action stays an ordinary flash.
            if progress {
                self.ui.report_progress(outcome.clone());
            } else {
                self.ui.report(outcome.clone());
            }
        }
    }

    /// Whether the immersive title screen is up: the first gather has not been accepted, so no
    /// world exists to act on (`ADR-0054`).
    fn world_held(&self) -> bool {
        self.ui.immersive() && self.ui.waiting_for_first_snapshot()
    }

    /// Records the effects `batch` earned (`ADR-0054`): for a Summon or Resurrect one per
    /// **clean** arrival — a refusal, a failed spawn and every partial arrival earn none and keep
    /// their notices — and for a Slay one iff its single signal was delivered with no degradation.
    /// Each waits for the installed tick that shows its result.
    fn queue_effects(&mut self, intent: Option<&EffectIntent>, batch: &execute::Batch) {
        let asked = clock::now();
        match intent {
            Some(kind @ (EffectIntent::Summon | EffectIntent::Resurrect)) => {
                let effect = if matches!(kind, EffectIntent::Summon) {
                    agentlemancer_ui::EffectKind::Summon
                } else {
                    agentlemancer_ui::EffectKind::Resurrect
                };
                for arrival in batch.arrivals.iter().filter(|arrival| arrival.clean) {
                    self.pending_effects.push(PendingEffect {
                        kind: effect,
                        watch: EffectWatch::Pane(arrival.pane),
                        asked,
                    });
                }
            }
            Some(EffectIntent::Slay(card))
                if matches!(batch.outcomes.as_slice(), [ActionOutcome::Done { .. }])
                    && batch.degradations.is_empty() =>
            {
                self.pending_effects.push(PendingEffect {
                    kind: agentlemancer_ui::EffectKind::Slay,
                    watch: EffectWatch::Dead(card.clone()),
                    asked,
                });
            }
            Some(EffectIntent::Slay(_)) | None => {}
        }
    }

    /// On every install: starts the effect of each pending one whose result this tick shows — a
    /// Card in the arrival's pane that is not Dead, the slain Card Dead — and drops any older than
    /// [`EFFECT_WAIT_MILLIS`] with nothing drawn.
    fn resolve_effects(&mut self, now: agentlemancer_core::domain::Timestamp) {
        let cards = &self.derived.cards;
        let mut started = Vec::new();
        self.pending_effects.retain(|pending| {
            if now.as_millis().saturating_sub(pending.asked.as_millis()) >= EFFECT_WAIT_MILLIS {
                return false;
            }
            let found = match &pending.watch {
                EffectWatch::Pane(pane) => cards
                    .iter()
                    .find(|card| {
                        card.pane
                            .as_ref()
                            .map(agentlemancer_core::domain::VerifiedPane::pane)
                            == Some(*pane)
                            && card.state != agentlemancer_core::domain::CardState::Dead
                    })
                    .map(|card| card.id.clone()),
                EffectWatch::Dead(card) => cards
                    .iter()
                    .find(|found| {
                        found.id == *card
                            && found.state == agentlemancer_core::domain::CardState::Dead
                    })
                    .map(|found| found.id.clone()),
            };
            if let Some(card) = found {
                started.push((card, pending.kind));
                return false;
            }
            true
        });
        for (card, kind) in started {
            self.ui.start_effect(card, kind, now);
        }
    }

    /// The filesystem facts `plan` needs, for the folder *this* `Intent` concerns.
    ///
    /// Exhaustive, no `_` arm: an `Intent` that gains a folder must be given a stat here, and
    /// statting the wrong folder would resurrect a Session somewhere nobody chose.
    fn plan_facts(&self, intent: &Intent) -> PlanFacts {
        let just_spawned = self.just_spawned(intent);
        let folder = match intent {
            Intent::Summon { folder, .. } => self.facts_for(folder),
            Intent::SummonWithChamber { chamber, .. } => self.facts_for(chamber.as_path()),
            Intent::Resurrect { card, .. } => match self
                .derived
                .cards
                .iter()
                .find(|candidate| &candidate.id == card)
            {
                Some(found) => self.facts_for(&found.folder),
                // `plan` refuses an unknown Card before it ever reads these.
                None => PlanFacts {
                    target: None,
                    folder: PathBuf::new(),
                    folder_exists: false,
                    repo_root: RepoRoot::NotARepository,
                    just_spawned: None,
                    chamber_of: std::collections::BTreeMap::new(),
                    own_pane: OwnPaneFact::NotInWezterm,
                },
            },
            Intent::Jump { .. }
            | Intent::Call { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom => PlanFacts {
                target: None,
                folder: PathBuf::new(),
                folder_exists: false,
                repo_root: RepoRoot::NotARepository,
                just_spawned: None,
                chamber_of: std::collections::BTreeMap::new(),
                own_pane: OwnPaneFact::NotInWezterm,
            },
            // `ADR-0020`: the shell re-derives, never trusting the offer that led here (D6) —
            // `facts_for` gives `folder_exists`/`repo_root` under this Intent's own stricter
            // contract (`PlanFacts::repo_root`'s doc), `chamber_of` is this tick's own map (for
            // D5's repopulation check). D10's gate travels on the `Intent` itself, not here —
            // see [`Intent::ArchiveWorktree`]'s own doc for why; [`Self::enrich`] is what
            // attaches a fresh probe before `plan` is ever called.
            Intent::ArchiveWorktree { folder, .. } => {
                let mut facts = self.facts_for(folder);
                facts.chamber_of = self.chamber_of.clone();
                facts
            }
        };
        PlanFacts {
            target: self.cast_target_facts(intent),
            just_spawned,
            own_pane: self.own_pane_fact(),
            ..folder
        }
    }

    /// agentlemancer's own pane as the latest accepted tick listed it, and that tick's age — built at
    /// every action like the cast target, never cached (Rule Z, R30). The age is read
    /// on the same monotonic clock the shell stamped the tick with (`CockpitFacts::accepted_at`);
    /// a shell with no runtime has no such clock, so its list is undated.
    fn own_pane_fact(&self) -> OwnPaneFact {
        let age = self.runtime.as_ref().and_then(|runtime| {
            let accepted = runtime.cockpit.facts.accepted_at?;
            Some(
                runtime
                    .elapsed
                    .read()
                    .as_u64()
                    .saturating_sub(accepted.as_u64()),
            )
        });
        OwnPaneFact::observe(self.own_pane, &self.panes, age)
    }

    /// Attaches the shell-private data an `Intent` cannot itself carry, freshly, immediately
    /// before it is handed to `plan` (`ADR-0020`, D3, D6): `Intent::Undo`'s `candidate` from
    /// `self.undo`, and `Intent::ArchiveWorktree`'s `detached_head` and `toplevel` from
    /// brand-new probes. Every other `Intent` passes through unchanged. Called once per keystroke
    /// and again, with its own fresh values, at the confirmed seam — never cached, never reused,
    /// exactly the discipline [`Intent::ArchiveWorktree`]'s own doc names.
    fn enrich(&self, intent: Intent) -> Intent {
        match intent {
            Intent::Undo { .. } => Intent::Undo {
                candidate: self.undo.clone(),
            },
            Intent::ArchiveWorktree { folder, .. } => {
                let detached_head = self.archive_safety_probe(&folder);
                let toplevel = self.worktree_toplevel_probe(&folder);
                Intent::ArchiveWorktree {
                    folder,
                    detached_head,
                    toplevel,
                }
            }
            // `ADR-0043`: every fact the removal is decided from, observed fresh at the key and
            // again at the dialog's Yes (`ADR-0020` D6's discipline).
            Intent::RemoveWorktree { folder, answer, .. } => {
                let facts = Some(Box::new(self.removal_facts(&folder)));
                Intent::RemoveWorktree {
                    folder,
                    facts,
                    answer,
                }
            }
            // `ADR-0055`: the typed confirmation re-observes everything from the offer's own
            // minted target — Rule Rw's facts, what the worktree holds now and its lock — and
            // never from a path rebuilt from the cockpit's rows.
            Intent::ForceRemoveWorktree { offer, typed, .. } => {
                let facts = Some(Box::new(self.removal_facts(offer.target().toplevel())));
                let loss = Some(Box::new(self.worktree_remover.read_loss(offer.target())));
                let locked = Some(crate::removal::RemovalReader::lock(
                    &self.ports.worktrees,
                    offer.target().root(),
                    offer.target().toplevel(),
                ));
                Intent::ForceRemoveWorktree {
                    offer,
                    typed,
                    facts,
                    loss,
                    locked,
                }
            }
            intent @ (Intent::Summon { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Resurrect { .. }
            | Intent::Jump { .. }
            | Intent::Call { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Sweep { .. }
            | Intent::Zoom) => intent,
        }
    }

    /// The pane an `Intent`'s own placement names, or `None` for every ordinary arrival — the one
    /// question "is this a cast" has (`ADR-0017`, D4).
    ///
    /// Deliberately **not** derived from [`Self::cast_target_facts`], whose `None` also means "the
    /// pane was not observed" — which is exactly when `TargetUnobserved` fires, and so exactly
    /// when the settle seam most needs to run.
    fn cast_placement(intent: &Intent) -> Option<PaneId> {
        let placement = match intent {
            Intent::Summon { placement, .. }
            | Intent::Resurrect { placement, .. }
            | Intent::Call { placement, .. } => *placement,
            Intent::Jump { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom => return None,
        };
        match placement {
            Placement::AtPane(pane) => Some(pane),
            Placement::SplitRight | Placement::NewTab | Placement::NewWindow => None,
        }
    }

    /// The pane a **cast** is aimed at, as this tick observed it — [`PlanFacts::target`]
    /// (`ADR-0017`).
    ///
    /// `None` for every ordinary arrival, which is every `Intent` whose placement is not
    /// [`Placement::AtPane`]. `None` **also** for a cast whose target this tick's `panes` do not
    /// hold, and that is not a hole: `plan` reads `None` as
    /// [`RefusalReason::TargetUnobserved`](agentlemancer_core::plan::RefusalReason::TargetUnobserved),
    /// which is exactly the claim — nobody observed that pane.
    ///
    /// Filled from this tick's own observations, never from the arming: an arming can be minutes
    /// old, and a pane's `cwd` is exactly the kind of fact that changes underneath one.
    ///
    /// Deliberately **not** where eligibility is decided ([`agentlemancer_core::target::eligibility`],
    /// asked before the `Intent` exists). This builder fills `commands`, `harness` and
    /// `raised_card` all the same, because a `TargetFacts` with holes in it would be a value whose
    /// meaning depended on who built it.
    fn cast_target_facts(&self, intent: &Intent) -> Option<TargetFacts> {
        let pane = Self::cast_placement(intent)?;
        let observed = self.panes.iter().find(|observed| observed.pane == pane)?;
        let occupant = self.occupants.iter().find(|occupant| occupant.pane == pane);
        Some(TargetFacts {
            pane,
            cwd: observed.cwd.clone(),
            commands: occupant
                .map(|occupant| occupant.commands.clone())
                .unwrap_or_default(),
            harness: occupant.and_then(|occupant| occupant.harness),
            raised_card: self
                .derived
                .cards
                .iter()
                .find(|card| {
                    card.pane
                        .as_ref()
                        .is_some_and(|verified| verified.pane() == pane)
                })
                .map(|card| card.id.clone()),
        })
    }

    /// How long ago agentlemancer itself resumed the Session this `Intent` names, when a receipt for it
    /// is still fresh — [`PlanFacts::just_spawned`] (`ADR-0007`).
    ///
    /// **Recomputed at every single action and never cached, deliberately.** The whole point of
    /// the receipt is to make the *second press* safe rather than the second tick: a receipt minted
    /// a hundred milliseconds ago cannot be in `self.derived`, which is up to one poll old. A value
    /// remembered anywhere between [`Self::act`] calls would be exactly the wave-18 defect this
    /// project already paid for once in this glue (a per-tick cache of the validated Portal,
    /// see [`Self::validated_portal`]).
    ///
    /// Exhaustive on `Intent`, no `_` arm, and only the two halves of the come-here gesture are
    /// answered: Jump is deliberately left alone, because `RefusalReason::PaneNotVerified`'s own
    /// remedy — "the next tick may verify one" — is already exactly true for a Session whose pane
    /// agentlemancer started a moment ago. Everything else concerns no spawn at all.
    fn just_spawned(&self, intent: &Intent) -> Option<i64> {
        let card = match intent {
            Intent::Resurrect { card, .. } | Intent::Call { card, .. } => card,
            Intent::Summon { .. }
            | Intent::SummonWithChamber { .. }
            | Intent::Jump { .. }
            | Intent::Slay { .. }
            | Intent::Bury { .. }
            | Intent::Undo { .. }
            | Intent::ArchiveWorktree { .. }
            | Intent::RemoveWorktree { .. }
            | Intent::ForceRemoveWorktree { .. }
            | Intent::Sweep { .. }
            | Intent::Raise { .. }
            | Intent::Rename { .. }
            | Intent::SetFold { .. }
            | Intent::AddCrypt { .. }
            | Intent::HideCrypt { .. }
            | Intent::UnhideCrypt { .. }
            | Intent::GoToChamber { .. }
            | Intent::Zoom => return None,
        };
        let now = clock::now();
        self.spawns
            .iter()
            .filter(|receipt| receipt.card == *card && receipt.is_fresh(now))
            .map(|receipt| receipt.age_millis(now))
            .min()
    }

    /// Whether a folder is there, and which repository it belongs to.
    ///
    /// `is_dir` rather than `exists`: a pane starts *in* a directory, and a file at that path
    /// would fail at the mux with a worse message. `false` therefore means "not confirmed to be
    /// a usable folder", which is exactly what `PlanFacts::folder_exists` documents.
    fn facts_for(&self, folder: &std::path::Path) -> PlanFacts {
        PlanFacts {
            target: None,
            folder: folder.to_path_buf(),
            folder_exists: folder.is_dir(),
            repo_root: self.repo_root_for(folder),
            // Filled by the one caller, [`Self::plan_facts`], which knows which Card the `Intent`
            // names; this function knows only a folder.
            just_spawned: None,
            // Summon/Resurrect never read it; `Intent::ArchiveWorktree`'s own caller overrides
            // this with `self.chamber_of` immediately after calling `facts_for`.
            chamber_of: std::collections::BTreeMap::new(),
            // Overridden by `Intent::ArchiveWorktree`'s own caller with a fresh D10 probe;
            // Summon/Resurrect never read this field.
            // Filled by `Self::plan_facts` for every `Intent`; only `Intent::Zoom` reads it.
            own_pane: OwnPaneFact::NotInWezterm,
        }
    }

    /// The repository root a folder belongs to, walking up when the folder itself is gone.
    ///
    /// The walk is the point: Resurrect's fallback exists *because* a worktree was deleted, and
    /// `git` cannot answer about a directory that is not there. Asking the nearest surviving
    /// ancestor is how the repository is found without inventing one — if no ancestor resolves
    /// `Root`, `plan` refuses honestly rather than spawning somewhere arbitrary.
    ///
    /// [`RepoRoot::Unknown`] rather than [`RepoRoot::NotARepository`] the moment any ancestor's
    /// own probe errors (M6): a `git` failure partway up the walk is not the same fact as every
    /// ancestor definitively answering "not a repository", even though `plan` refuses identically
    /// either way today — the two are no longer silently the same *claim*.
    fn repo_root_for(&self, folder: &std::path::Path) -> RepoRoot {
        let mut unresolved = false;
        for candidate in folder.ancestors() {
            match self.ports.repos.resolve(candidate) {
                Ok(Some(info)) => return RepoRoot::Root(info.root),
                Ok(None) => {}
                Err(_) => unresolved = true,
            }
        }
        if unresolved {
            RepoRoot::Unknown
        } else {
            RepoRoot::NotARepository
        }
    }

    /// This frame's degradations, rebuilt from the tick's own reaches so a resolved one
    /// disappears on its own.
    ///
    /// Called exactly once by the shared accepted-snapshot installer, so
    /// [`portal_gone_notice`]'s own `validate_portal` call below reads `self.portal` as either
    /// route finally settled it.
    fn notices_for(&self, snapshot: &TickSnapshot) -> Notices {
        let mut notices = Notices::none();
        for (scope, reach) in [
            (NoticeScope::Mux, &snapshot.panes_reach),
            (NoticeScope::Processes, &snapshot.processes_reach),
        ] {
            if let Some(notice) = Notice::from_port_reach(scope, reach, self.ui.words()) {
                notices.push(notice);
            }
        }
        for observation in &snapshot.programs {
            if let Some(notice) =
                Notice::from_harness_reach(observation.harness, &observation.reach)
            {
                notices.push(notice);
            }
            for skipped in &observation.skipped {
                notices.push(Notice::from_skipped(skipped));
            }
        }
        for resolution in &snapshot.repos {
            if let Some(notice) = Notice::from_repo_outcome(resolution) {
                notices.push(notice);
            }
        }
        for skipped in &self.catalog.skipped {
            notices.push(Notice::from_skipped(skipped));
        }
        // The one `validate_portal` call this notice needs — computed fresh right here rather than
        // read from anywhere cached, so it reflects `self.portal` exactly as this call to
        // `notices_for` finds it (this method's own doc comment).
        let portal_validated = validate_portal(&self.portal, &self.panes, TickId::new(self.tick));
        if let Some(notice) = portal_gone_notice(
            &self.portal,
            &portal_validated,
            self.config.arrivals.mode,
            &self.panes,
            &self.occupants,
            self.ui.words(),
        ) {
            notices.push(notice);
        }
        for notice in &self.standing {
            notices.push(notice.clone());
        }
        if self.dropped_notices > 0 {
            // Built here rather than stored, so the count is this frame's real one: a stored
            // notice would freeze at the number that happened to trip the cap.
            notices.push(degradation(
                NoticeScope::Action,
                &format!("{} more notices not listed", self.dropped_notices),
                &format!(
                    "{} standing degradations have been recorded this run; the first \
                     {MAX_STANDING_NOTICES} are listed above and {} further ones are counted \
                     here rather than listed",
                    self.standing.len() + self.dropped_notices,
                    self.dropped_notices
                ),
            ));
        }
        for notice in &self.action_failures {
            notices.push(notice.clone());
        }
        notices
    }

    /// Records a degradation that no tick will clear, up to [`MAX_STANDING_NOTICES`].
    ///
    /// Past the cap the notice is not kept but **is** counted, and `notices_for` reports the
    /// count: "we are not showing you N of these" is a much smaller silence than dropping them
    /// without a word, and it is bounded in memory, which an unbounded list behind a broken
    /// producer is not.
    fn note(&mut self, notice: Notice) {
        if self.standing.len() < MAX_STANDING_NOTICES {
            self.standing.push(notice);
        } else {
            self.dropped_notices = self.dropped_notices.saturating_add(1);
        }
    }

    /// Records the size the next frame is drawn into: the terminal's, with the draw width the mux's
    /// limit allows. A terminal that will not report its size is `(0, 0)` — no row is placed in
    /// it, so [`Self::settle_before_paint`] cancels every live motion, as the failed-draw branch
    /// of [`Self::draw_then_reconcile`] already treats such a frame (`ADR-0054`, R2).
    fn record_terminal_size(&mut self, size: Option<(u16, u16)>) {
        match size {
            Some((width, height)) => {
                self.finder_frame_size = (self.draw_columns(width), height);
                self.ui.set_frame_size(self.draw_columns(width), height);
            }
            None => self.ui.set_frame_size(0, 0),
        }
    }

    /// Draws one frame and records a failure, so a dropped frame is never merely forgotten.
    ///
    /// A `TerminalError::Draw` is retriable and the next frame redraws the whole world from
    /// scratch, so one dropped frame costs nothing — but *silence* about it does: a terminal
    /// that intermittently refuses frames is showing the user a stale sidebar while looking
    /// exactly like a fresh one, which is the lie this project exists not to tell. The failure
    /// therefore becomes a standing notice (visible on the next frame that does land) as well as
    /// this call's result.
    fn redraw(
        &mut self,
        terminal: &mut TerminalSession,
    ) -> Result<(), agentlemancer_ui::TerminalError> {
        self.record_terminal_size(terminal.size().ok());
        // The pane opens on something to describe (`ADR-0037` C3): after this draw's size is
        // recorded, before the frame is laid out, so the gate is this frame's width.
        let rows = self.ui.list_rows(&self.ui_view());
        self.ui.select_initial(&rows);
        // The clock this frame's shimmer and sweeps are drawn at (`ADR-0041`).
        self.ui.set_clock(clock::now());
        let view = UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: self.own_pane,
            occupants: &self.occupants,
            since: &self.since,
            now: elapsed_now(self.runtime.as_ref()),
            cockpit: cockpit_facts(self.runtime.as_ref()),
        };
        self.ui.advance_cosmetics(&view);
        self.draw_then_reconcile(|shell| shell.draw(terminal))
    }

    /// Before each paint: lays out the frame about to be drawn and lets the UI decide — before a
    /// cell exists — which cosmetic motion that frame no longer shows (`ADR-0054`, R2).
    /// No I/O: one more layout. Before any terminal size was ever read nothing is drawn, so nothing
    /// is settled. The settled frame is a plan: it acknowledges no refusal's shake
    /// ([`Self::draw_then_reconcile`] does, on the frame drawn); the words of a shake Rule C or time
    /// ended are reported here.
    fn settle_before_paint(&mut self) {
        let Some((width, height)) = self.ui.frame_size() else {
            return;
        };
        let layout = agentlemancer_ui::render::frame_at(&self.ui_view(), &self.ui, width, height);
        self.ui.settle_frame(&layout);
        self.report_unpainted_words();
        self.sync_producers();
        #[cfg(test)]
        SETTLES_BEFORE_PAINT.with(|settles| settles.set(settles.get() + 1));
    }

    /// Reports the words of a refusal whose shake no painted frame displaced (`ADR-0005`, bugfix-3
    /// amendment): the one place both callers share.
    fn report_unpainted_words(&mut self) {
        if let Some(refusal) = self.ui.take_unpainted_words() {
            self.ui.report(ActionOutcome::Refused(refusal));
        }
    }

    /// Stops the producers the UI no longer holds state for (Rule C): the refusal shake's beat
    /// thread once the shake is gone. The frame clock is [`animate`]'s and already stops when
    /// nothing moves; deadlines are derived from state and hold nothing.
    fn sync_producers(&mut self) {
        if self.ui.shake().is_none()
            && let Some(stopper) = self.shake_stop.take()
        {
            stopper.stop();
        }
    }

    /// Whether the state just drawn moves with the clock alone, so the loop must wake for the
    /// next frame ([`agentlemancer_ui::UiState::animating`], `ADR-0041`).
    fn animating(&self) -> bool {
        let rows = self.ui.list_rows(&self.ui_view());
        self.ui.animating(&rows, &self.derived)
    }

    /// Draws one frame with `draw` and then tells the lanes of **exactly the layout drawn** — the
    /// only place a lane is authorised (a preview `Watch`, a PR `Ask`): a lane may read only for a
    /// surface that was actually drawn this wake (design R22, R40; slice4-r2 F-1). The frame is
    /// laid out inside the draw, from the area actually drawn. That same layout decides whether a
    /// refusal's shake was seen ([`agentlemancer_ui::UiState::acknowledge_painted`]); a shake the
    /// frame did not displace owes its words, which are reported and drawn in the redraw. When
    /// telling the lanes changed a fact the frame draws (a lane seen gone: its Unknown lines and
    /// its notice) or words are owed, the frame is drawn again from the new facts — one redraw
    /// serves both, at most two draws — and the lanes follow that one. A failed draw authorises
    /// nothing, decides no words and is recorded as a notice.
    fn draw_then_reconcile(
        &mut self,
        mut draw: impl FnMut(
            &Self,
        )
            -> Result<agentlemancer_ui::FrameLayout, agentlemancer_ui::TerminalError>,
    ) -> Result<(), agentlemancer_ui::TerminalError> {
        self.settle_before_paint();
        let mut result = draw(self);
        if let Ok(drawn) = &result {
            let owed = self.ui.acknowledge_painted(drawn);
            let again = self.reconcile_lanes(drawn, Authority::Drawn);
            if owed {
                self.report_unpainted_words();
            }
            if owed || again {
                self.settle_before_paint();
                result = draw(self);
                if let Ok(drawn) = &result {
                    self.reconcile_lanes(drawn, Authority::Drawn);
                }
            }
        }
        match result {
            Ok(drawn) => {
                self.finder_frame_size = (drawn.area.width, drawn.area.height);
                // The UI state the frame was drawn from, beside its layout: the drawn overlay,
                // its sort and arming are what a queued click on it is resolved against.
                self.drawn = Some(Drawn {
                    layout: drawn,
                    ui: self.ui.clone(),
                });
                Ok(())
            }
            Err(error) => {
                // Nothing reached the terminal: every permit a lane holds is withdrawn — a
                // preview `Stop`, the empty PR ask — exactly as for a frame that draws neither
                // (lanes-r1 F-1). Still a reconcile, so a lane that ended is observed (R34).
                let nothing = agentlemancer_ui::render::frame_at(&self.ui_view(), &self.ui, 0, 0);
                self.reconcile_lanes(&nothing, Authority::NotDrawn);
                self.note(frame_not_drawn(&error));
                // What the screen shows now is not known: a queued click is not hit-tested
                // against a frame that may not be on it.
                self.drawn = None;
                Err(error)
            }
        }
    }

    /// Installs the worker's [`DrawLimit`] for the frames until the next snapshot, and says so
    /// once per engagement: a limit that newly appears, or names a different neighbour or width,
    /// earns [`drawing_clamped`]'s notice; the same standing limit repeating, or a limit lifting
    /// (the user resized the window, the mux recomputed the tab), says nothing.
    fn install_draw_limit(&mut self, limit: Option<DrawLimit>) {
        if let Some(engaged) = limit
            && self.draw_limit != Some(engaged)
        {
            self.note(drawing_clamped(&engaged));
        }
        self.draw_limit = limit;
    }

    /// The width every frame is drawn into and every mouse event is hit-tested against: the
    /// terminal's own, unless the mux says the pane's room is narrower ([`DrawLimit`]).
    fn draw_columns(&self, terminal_width: u16) -> u16 {
        match self.draw_limit {
            Some(limit) => terminal_width.min(limit.columns),
            None => terminal_width,
        }
    }

    /// Draws one frame, no wider than [`Self::draw_columns`] allows, laid out inside the draw from
    /// the frame's actual area; returns that layout as drawn.
    fn draw(
        &self,
        terminal: &mut TerminalSession,
    ) -> Result<agentlemancer_ui::FrameLayout, agentlemancer_ui::TerminalError> {
        terminal.draw_within(
            self.draw_limit.map(|limit| limit.columns),
            &UiView {
                derived: &self.derived,
                tracking: &self.tracking,
                catalog: &self.catalog,
                notices: &self.notices,
                panes: &self.panes,
                own_pane: self.own_pane,
                occupants: &self.occupants,
                since: &self.since,
                now: elapsed_now(self.runtime.as_ref()),
                cockpit: cockpit_facts(self.runtime.as_ref()),
            },
            &self.ui,
        )
    }
}

/// The focus token of the bridge module at `module`, when it answers a focus request: read the way
/// `gentle doctor` reads the module (`agentlemancer_system::bridge::installed_focus_token`), so only a
/// v6 or later module with a well-formed token yields one (`ADR-0036`, `ADR-0025`'s 2026-12-03
/// amendment). Read at each Jump, not at startup, so an install or upgrade counts at the next one;
/// `None` (no config directory), an absent or unreadable file and an older module send no request.
fn bridge_focus_token(module: Option<&Path>) -> Option<agentlemancer_system::bridge::FocusToken> {
    module.and_then(agentlemancer_system::bridge::installed_focus_token)
}

/// This TUI process's own pane, read once at startup from `$WEZTERM_PANE` (FIX 5).
///
/// `None` on anything short of a clean decimal pane id — not running inside a `WezTerm` pane
/// (most often a test, or a terminal agentlemancer was launched from directly), the variable unset, or
/// unparseable. Never fatal: agentlemancer's own pane is used only to *exclude* a candidate from the
/// Portal picker, and the honest fallback for "I don't know which pane I am" is excluding
/// nothing, not refusing to start (`gentle doctor`/`gentle portal` have their own, stricter reads of this
/// same variable for their own purposes — this one asks nothing more of the caller than a look).
fn own_pane_from_environment() -> Option<PaneId> {
    std::env::var(wezterm::WEZTERM_PANE_VAR)
        .ok()?
        .trim()
        .parse::<u64>()
        .ok()
        .map(PaneId::new)
}

/// The Card a refusal is about, or `None` when it is about a Crypt, a folder, or nothing on
/// screen — there is then no row to shake.
///
/// Exhaustive, no `_` arm: a new [`RefusalReason`] must say whether it names a Card, because a
/// refusal that shakes nothing and (under [`HintMode::Once`]) says nothing the second time would
/// be a keystroke that appears to have been swallowed.
fn refused_card(refusal: &Refusal) -> Option<agentlemancer_core::domain::CardId> {
    match &refusal.reason {
        RefusalReason::UnknownCard { card }
        | RefusalReason::NotDead { card, .. }
        | RefusalReason::CardIsDead { card, .. }
        | RefusalReason::PaneNotVerified { card, .. }
        | RefusalReason::Detached { card, .. }
        | RefusalReason::JustSpawned { card, .. }
        | RefusalReason::CallJustSpawned { card, .. }
        | RefusalReason::Contested { card, .. }
        | RefusalReason::JumpIntoShadowrealm { card, .. }
        | RefusalReason::NothingToCall { card, .. }
        | RefusalReason::CallPaneNotVerified { card, .. }
        | RefusalReason::NothingToSlay { card, .. }
        | RefusalReason::NoAttributableProcess { card, .. }
        | RefusalReason::ResurrectionFolderGone { card, .. }
        | RefusalReason::AlreadyRaised { card }
        | RefusalReason::BlankAlias { card, .. }
        | RefusalReason::NothingFolded { card, .. }
        | RefusalReason::FoldUnchanged {
            fold: agentlemancer_core::domain::Fold::Lineage(card),
            ..
        }
        | RefusalReason::NotRaised { card, .. }
        | RefusalReason::TargetUnobserved { card, .. } => Some(card.clone()),
        RefusalReason::FolderUnavailable { .. }
        | RefusalReason::UnknownCrypt { .. }
        | RefusalReason::FoldUnchanged {
            fold: agentlemancer_core::domain::Fold::Crypt(_) | agentlemancer_core::domain::Fold::Chamber(_),
            ..
        }
        | RefusalReason::FoldUnsavable { .. }
        | RefusalReason::AlreadyAdded { .. }
        | RefusalReason::AlreadyHidden { .. }
        | RefusalReason::NotHidden { .. }
        | RefusalReason::CannotHideNoFolder
        | RefusalReason::UnknownChamber { .. }
        | RefusalReason::PlaceGone { .. }
        | RefusalReason::PlaceParked { .. }
        | RefusalReason::ChamberFolderUnavailable { .. }
        // A zoom is about agentlemancer's own pane, never a Card.
        | RefusalReason::NotInsideWezterm
        | RefusalReason::OwnPaneUnobserved { .. }
        | RefusalReason::OwnPaneStale { .. }
        // Neither carries a Card: `u`'s slot has no on-screen row to shake, and a re-planned
        // archive offer is not a keystroke against a selected Card either (`ADR-0020`).
        | RefusalReason::NothingToUndo
        | RefusalReason::ArchiveRefused(_)
        // A removal is about a worktree row, never a Card (`ADR-0043`).
        | RefusalReason::RemovalRefused(_)
        // A sweep names a project, never a Card (`ADR-0045`).
        | RefusalReason::SweepNothingChecked => None,
    }
}

/// The user's word for what an `Intent` does, for every outcome phrasing — in `words`
/// (`ADR-0015`).
///
/// CONTEXT.md's vocabulary verbatim, exhaustive and by hand: a new `Intent` must be named in the
/// user's terms rather than reported by its debug spelling. `Collapse`/`Expand`/`Move` are not
/// CONTEXT.md entries with a lexicon row of their own — they are the record-level verbs
/// `TrackingState` uses — and do not translate.
const fn action_label(intent: &Intent, words: Words) -> &'static str {
    match intent {
        Intent::Summon { .. } | Intent::SummonWithChamber { .. } => Term::Summon.display(words),
        Intent::Resurrect { .. } => Term::Resurrect.display(words),
        // Going to a worktree is the user's Jump word: "Go to" in plain.
        Intent::Jump { .. } | Intent::GoToChamber { .. } => Term::Jump.display(words),
        Intent::Call { .. } => Term::Call.display(words),
        Intent::Slay { .. } => Term::Slay.display(words),
        Intent::Bury { .. } => Term::Bury.display(words),
        Intent::Raise { .. } => Term::Raise.display(words),
        Intent::Rename { .. } => Term::Rename.display(words),
        // One fold, one pair of words (`ADR-0037`): the Crypt header's own, whose gesture the
        // user already knows, for a project, a worktree and a Lineage alike.
        Intent::SetFold { folded, .. } => {
            if *folded {
                "Collapse"
            } else {
                "Expand"
            }
        }
        // Neither is a CONTEXT.md action with a lexicon row of its own (`ADR-0020`, D17e/A12):
        // "Undo" reads the same in both vocabularies, and the archive dialog's only domain noun
        // is *worktree*, already translated where D7's sentence names it.
        Intent::Undo { .. } => "Undo",
        Intent::ArchiveWorktree { .. }
        | Intent::RemoveWorktree { .. }
        | Intent::ForceRemoveWorktree { .. } => "Delete",
        Intent::Sweep { .. } => "Sweep",
        // The project verbs (`ADR-0031`): "hide" is the same word in both vocabularies (Q3), and
        // add and unhide have no necromancer spelling either.
        Intent::AddCrypt { .. } => "Add",
        Intent::HideCrypt { .. } => "Hide",
        Intent::UnhideCrypt { .. } => "Unhide",
        // `zoom` is `zoom` in both vocabularies; the Term itself lands with the
        // cockpit's vocabulary (slice 2).
        Intent::Zoom => "Zoom",
    }
}

/// Whether **this input opened the Finder** — the transition [`Shell::settle_finder`] fires on,
/// and the only one it may fire on.
///
/// `was_open` is [`is_finder`] read before the input was dispatched, `overlay` is the state after.
/// The two `false` cases carry weight of their own: an input inside an already-open Finder must
/// not pay for a full re-read of every harness's store *and* must not have the selection it just
/// moved re-anchored underneath it, and an input that opened something else must not refresh
/// anything at all.
///
/// Its own named function, tested by truth table, because the bug it guards was two paths
/// disagreeing about this rule (QA findings, wave 23) — a rule that lives in one place cannot be
/// half-applied.
const fn finder_just_opened(was_open: bool, overlay: &Overlay) -> bool {
    !was_open && is_finder(overlay)
}

/// Whether the Finder is open — the one overlay whose opening costs a Catalog refresh.
///
/// Exhaustive, no `_` arm: a new overlay must be considered here rather than silently counting
/// as "not the Finder".
const fn is_finder(overlay: &Overlay) -> bool {
    match overlay {
        Overlay::Finder { .. } => true,
        Overlay::None
        | Overlay::Rename { .. }
        | Overlay::Summon { .. }
        | Overlay::NewWorktree { .. }
        | Overlay::LandingPicker { .. }
        | Overlay::Spellbook(_)
        | Overlay::Confirm(_)
        | Overlay::ForceRemove { .. }
        | Overlay::Prune { .. }
        | Overlay::PortalPicker { .. }
        | Overlay::Notices
        | Overlay::Help
        | Overlay::Info { .. }
        | Overlay::GoToPicker { .. } => false,
    }
}

/// Whether the Finder is open, or covered by the info overlay `ctrl-o` opened over it (design
/// R31): `esc` there returns to that same Finder, which is a return and not an opening — no
/// Catalog refresh, no re-anchor ([`Shell::settle_finder`]).
const fn holds_finder(overlay: &Overlay) -> bool {
    match overlay {
        Overlay::Info { back: Some(_), .. } => true,
        other => is_finder(other),
    }
}

/// One degradation the shell observed, in the scope it really belongs to.
///
/// The shell's own causes have no constructor on `Notice` (those map core's reach types), so
/// this is where they are phrased — once, so a cause cannot appear in two wordings.
///
/// **Resolution of an earlier compromise, recorded rather than forgotten.** The `git` probe and
/// the event log had no `NoticeScope` variant, and this helper briefly tagged both `Catalog` —
/// an inaccurate field, chosen because dropping the notices would have left a real degradation
/// invisible, which the acceptance criteria forbid outright. `agentlemancer-ui` now has
/// [`NoticeScope::Repositories`] and [`NoticeScope::EventLog`], and every such site names its
/// true scope — the repository ones through
/// [`Notice::from_repo_outcome`](agentlemancer_ui::Notice::from_repo_outcome), so that policy now
/// lives beside every other scope decision rather than here.
///
/// **Second resolution, recorded rather than forgotten.** [`NoticeScope::Store`] and
/// [`NoticeScope::Terminal`] now exist and are used at every site this doc comment used to name
/// as a compromise: a `state.json` write or reload that failed is now [`NoticeScope::Store`]; a
/// frame that would not draw and the input reader's own failures (one poll failing, or the
/// reader giving up after [`poll::MAX_CONSECUTIVE_INPUT_FAILURES`] in a row) are now
/// [`NoticeScope::Terminal`].
///
/// One cause keeps [`NoticeScope::Action`], honestly: the notice cap's own count
/// (`Self::notices_for`'s "N more notices not listed"). It is not a degraded reading of anything
/// — it is a fact about the notice list itself — so neither `Store` nor `Terminal` nor any other
/// scope is the exact fit, and `Action` remains the least inaccurate tag available.
///
/// **Third case, same honesty.** An unknown key in `config.toml` ([`config_unknown_key`]) is
/// tagged [`NoticeScope::Store`] too. It is not `state.json` — no [`NoticeScope::Config`] exists
/// to name it exactly — but it is agentlemancer's *own* on-disk file in the same sense `state.json`
/// is: not another harness's store ([`NoticeScope::Harness`]), not the Catalog, and closer in
/// kind to the tracking store than to any other existing scope. Adding a dedicated variant would
/// mean touching `agentlemancer-ui`, out of scope for the change that introduced `config.toml`; if a
/// future change finds `Store`'s doc comment ("owned by the `agentlemancer_store` crate") actively
/// misleading once read beside this notice, that is the moment to add one, not before.
///
/// Two causes cannot be reported *through the UI* at all, structurally, and neither is a
/// `degradation` call: [`Store::open`](agentlemancer_store::Store::open)'s and
/// [`Store::load`](agentlemancer_store::Store::load)'s failures during [`Shell::open`] happen before
/// the terminal is taken over — there is no frame to draw a notice into — so they propagate out
/// of [`run`] and are printed on the command line (`main.rs`'s `report`), same as a `state.json`
/// from a newer agentlemancer refusing to start. `TerminalSession::init`'s and
/// `TerminalSession::restore`'s failures are the same shape at the other two edges: `init` fails
/// before any frame is ever drawn, and `restore` runs after the loop has already stopped drawing,
/// so both propagate to `main.rs` rather than becoming a `Notice` too. This is not a gap left to
/// close — a notice that cannot be seen because the thing that would show it is the thing that
/// broke is not a smaller notice, it is no notice, and the command line is the honest fallback.
fn degradation(scope: NoticeScope, summary: &str, detail: &str) -> Notice {
    Notice {
        severity: agentlemancer_ui::NoticeSeverity::Degraded,
        scope,
        summary: summary.to_owned(),
        detail: detail.to_owned(),
    }
}

/// Best-effort "who lives there" for every pane this tick observed — the Portal picker's
/// enrichment ([`UiView::occupants`](agentlemancer_ui::UiView::occupants)), built once per tick
/// alongside `self.panes` rather than inside `agentlemancer-ui`: attributing a process to a
/// Harness, and a pane to a tracked Card, is knowledge this crate already has from
/// `TickSnapshot::processes` and `Derived::cards`, and re-deriving it a second time inside the UI
/// crate would risk the two disagreeing about what a pane holds.
///
/// Pulled out of [`Shell`] for the same reason [`validate_portal`] and [`disqualification`] are:
/// exercised by a test without a whole `Shell`. Two independent joins, each an honest `None` on
/// anything less than certain:
///
/// - `harness`: the Harness attributed to a process on the pane's tty, when the process
///   table named **exactly one** distinct harness there — mirroring `core::reconcile`'s Rule P
///   refusal to guess among several candidates. `None` on no tty, no attributed process there, or
///   more than one distinct harness.
/// - `card_title`: the display title of the tracked Card whose verified pane is this one, this
///   tick, if any — the strongest identifier a user has, rendered exactly as the sidebar itself
///   would ([`agentlemancer_ui::theme::display_title`]).
///
/// A pane earning neither is left out of the returned slice entirely — an honest omission, never
/// a placeholder entry with both fields `None` (`UiView::occupants`'s own docs).
fn pane_occupants(
    panes: &[PaneObservation],
    processes: &[ProcessObservation],
    cards: &[Card],
) -> Vec<PaneOccupant> {
    panes
        .iter()
        .filter_map(|pane| {
            let harness = pane.tty.as_ref().and_then(|tty| {
                let mut attributed = processes
                    .iter()
                    // FIX B: `Some(tty)`, like every other pane-to-process join — a tty-less
                    // process is in no pane and names no pane's occupant.
                    .filter(|process| process.tty.as_ref() == Some(tty))
                    .filter_map(|process| process.harness);
                let first = attributed.next()?;
                attributed.all(|other| other == first).then_some(first)
            });
            let card_title = cards.iter().find_map(|card| {
                let verified = card.pane.as_ref()?;
                (verified.pane() == pane.pane)
                    .then(|| agentlemancer_ui::theme::display_title(&card.title, &card.folder))
            });
            // The weakest join, on the same "exactly one, or nothing" discipline (`ADR-0007`):
            // a tty running a login shell and nothing else names `zsh`, and a tty running a shell
            // *and* something under it names neither — picking one would be a guess about which
            // the user means.
            let command = pane.tty.as_ref().and_then(|tty| {
                let mut commands = processes
                    .iter()
                    .filter(|process| process.tty.as_ref() == Some(tty))
                    .map(|process| process.command.as_str());
                let first = commands.next()?;
                commands
                    .all(|other| other == first)
                    .then(|| first.to_owned())
            });
            // Every **distinct** name on the tty, in the process table's own order — the material
            // a cast's eligibility rule decides from (`ADR-0017`). Deliberately *not* derived
            // from `command` above: that field collapses "more than one" to `None`, which is the
            // right answer to "what is this pane, in one word" and exactly the wrong answer to
            // "what would taking this pane hide".
            let mut commands: Vec<String> = Vec::new();
            if let Some(tty) = pane.tty.as_ref() {
                for process in processes
                    .iter()
                    .filter(|process| process.tty.as_ref() == Some(tty))
                {
                    if !commands.iter().any(|seen| seen == &process.command) {
                        commands.push(process.command.clone());
                    }
                }
            }
            if harness.is_none() && card_title.is_none() && command.is_none() && commands.is_empty()
            {
                return None;
            }
            Some(PaneOccupant {
                pane: pane.pane,
                harness,
                card_title,
                command,
                commands,
            })
        })
        .collect()
}

/// What a refusal's effect did (`ADR-0005`, amended 2026-11-15 by bugfix-3): the hint gates the
/// words only of a refusal whose shake started, and then only once a painted frame has displaced
/// its target: the words are held until the first successful paint and suppressed only after
/// that displacement, otherwise released ([`UiState::hold_words`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RefusalEffect {
    /// A Card or a Crypt header shake **started** (`UiState` answered `true`).
    Shook,
    /// No shake started: the words are the refusal's only answer.
    Nothing,
}

impl RefusalEffect {
    /// `Shook` when the UI answered that a shake started.
    const fn of(started: bool) -> Self {
        if started { Self::Shook } else { Self::Nothing }
    }
}

/// Whether one refusal `kind` explains itself in full under `mode`, and whether `hints` changed
/// answering that (FIX 9, [`Shell::hint_is_due`]'s pure half).
///
/// Exhaustive on [`HintMode`], no `_` arm: a new mode must decide what it does with a kind rather
/// than inheriting whichever answer was written first. `changed` is `true` only the *first* time
/// a kind is seen under `Once` — every later refusal of the same kind neither shows the full
/// remedy again nor touches the seen-set, which is what makes the caller's "write only when it
/// changed" rule the same thing as "write the sidecar at most once per kind".
fn hint_decision(mode: HintMode, hints: &mut Hints, kind: HintKind) -> (bool, bool) {
    match mode {
        HintMode::Always => (true, false),
        HintMode::Never => (false, false),
        HintMode::Once => {
            if hints.has_seen(kind) {
                (false, false)
            } else {
                (true, hints.mark_seen(kind))
            }
        }
    }
}

/// The flash text for a Portal designation the shell did not already know about, or `None`
/// when nothing changed — [`Shell::note_portal_designated`]'s pure half, pulled out for the
/// same reason [`validate_portal`] and [`disqualification`] are: exercised by a test without
/// needing a whole `Shell`.
///
/// `None` when nothing is designated, or when the designation equals `previous` — the ordinary
/// case every ~1s tick, and also a designation the shell made itself through
/// [`Shell::designate_portal`], which already updated the in-memory Portal before the sidecar was
/// ever re-read, so the next read of the file
/// finds no diff. The pane is named the way the picker does
/// ([`agentlemancer_ui::describe_pane`], `ADR-0007`), from `panes` and `occupants` — this tick's own
/// observations, never a fresh read of its own.
fn portal_designated_summary(
    previous: Option<PaneId>,
    designated: Option<PaneId>,
    panes: &[PaneObservation],
    occupants: &[PaneOccupant],
    words: Words,
) -> Option<FooterMessage> {
    let pane = designated.filter(|pane| Some(*pane) != previous)?;
    let observed = panes.iter().find(|observed| observed.pane == pane);
    let occupant = occupants.iter().find(|occupant| occupant.pane == pane);
    let described = agentlemancer_ui::describe_pane(pane, observed, occupant);
    let bare = agentlemancer_ui::bare_pane(pane);
    Some(match words {
        Words::Necromancer => FooterMessage::tiered(
            format!("portal set: {described}"),
            format!("portal set: {bare}"),
        ),
        Words::Plain => FooterMessage::tiered(
            format!("landing pane set: {described}"),
            format!("landing pane set: {bare}"),
        ),
    })
}

/// Whether the Portal / `arrivals.mode` mismatch notice is due, and whether `hints` changed
/// answering that — [`Shell::note_portal_mode_mismatch_once`]'s pure half, the same shape
/// [`hint_decision`] has, pulled out for the same "exercised without a whole `Shell`" reason.
///
/// Due when a Portal is designated and `mode` is still [`ArrivalMode::AppendRight`], and this is
/// the first time this build has seen it — mirroring `hint_decision`'s own `Once` arm, but
/// **not** parameterised by [`HintMode`]: this mismatch is a standing fact about the config, not
/// a refusal a user might have turned the tutorial off for.
fn portal_mode_mismatch_decision(
    designated: Option<PaneId>,
    mode: ArrivalMode,
    hints: &mut Hints,
) -> (bool, bool) {
    if designated.is_none() || !matches!(mode, ArrivalMode::AppendRight) {
        return (false, false);
    }
    if hints.has_seen(HintKind::PortalAppendRightMismatch) {
        (false, false)
    } else {
        (true, hints.mark_seen(HintKind::PortalAppendRightMismatch))
    }
}

/// A `NoticeScope::Store` notice for a `state.json` save that failed mid-session
/// ([`Shell::pass`]).
///
/// Pulled out of `pass` itself so the wording is exercised by a test without needing a whole
/// `Shell`: a `Store` pointed at an unwritable directory raises the same [`StoreError`] this
/// function is handed in production.
fn save_failed(path: &std::path::Path, error: &agentlemancer_store::StoreError) -> Notice {
    degradation(
        NoticeScope::Store,
        "tracking not saved",
        &format!(
            "expected to write {}, found: {error}; \
             this session's changes are on screen but not on disk",
            path.display()
        ),
    )
}

/// A `NoticeScope::Store` notice for a `state.json` reload that failed after another instance
/// wrote it ([`Shell::reload_tracking`]). See [`save_failed`] for why this is a free function.
fn reload_failed(path: &std::path::Path, error: &agentlemancer_store::StoreError) -> Notice {
    degradation(
        NoticeScope::Store,
        "tracking not reloaded",
        &format!(
            "expected to re-read {}, found: {error}; \
             this instance keeps the tracking data it already had",
            path.display()
        ),
    )
}

/// A `NoticeScope::Store` notice for one unknown key found in `config.toml` ([`Shell::open`]) —
/// see [`degradation`]'s doc comment for why this reuses `Store` rather than a dedicated scope.
/// `message` is [`config::unknown_key_message`]'s own wording, the same text this notice's
/// caller also writes to stderr, so the two channels agree word for word.
fn config_unknown_key(message: &str) -> Notice {
    degradation(NoticeScope::Store, "unknown config key", message)
}

/// Every `[theme]` name, tier or `per_state` value `config::load` could not honour, paired with the
/// notice summary it answers to, in the order the file reads.
///
/// The cosmetic carve-out (`config`'s module doc, "Failure honesty"; `ADR-0014` QA round 2,
/// widened from one table to the *kind* of table by `ADR-0015`): an invalid `theme.name`,
/// `theme.tier` or `theme.per_state` already degraded to that key's own default
/// inside `config::load` rather than refusing to start, so all that is left is what every other
/// degradation does — say so, on both channels, naming the rejected value and the accepted set.
///
/// The mode's and the harness customization's notices are `Config::theme_notices`'s
/// (`ADR-0051`).
fn cosmetic_refusal_messages(
    config: &config::Config,
    config_path: &Path,
) -> Vec<(&'static str, String)> {
    config
        .theme
        .refusals
        .iter()
        .map(|refusal| (THEME_REFUSED, refusal))
        .map(|(summary, refusal)| {
            let path = InertText::from_untrusted(&config_path.display().to_string());
            let found = InertText::from_untrusted(&refusal.found);
            let refusal = config::CosmeticRefusal {
                key: refusal.key,
                found: found.as_str().to_owned(),
                accepted: refusal.accepted,
                fallback: refusal.fallback,
            };
            (
                summary,
                config::cosmetic_refusal_message(Path::new(path.as_str()), &refusal),
            )
        })
        .collect()
}

/// The summary line for a `[theme]` key that did not take — see [`cosmetic_refused`].
const THEME_REFUSED: &str = "theme refused";

/// A `NoticeScope::Store` notice for something in a **cosmetic table** that did not take
/// (`ADR-0014` for `[theme]`; `ADR-0051` for the mode and the harness customization).
///
/// The same scope as [`config_unknown_key`], and for the same reason: this is a fact about the
/// user's `config.toml` and the files it points at, not about a port that stopped answering.
/// Three distinct callers share it: a `[theme]` value `config::load` could not even recognize
/// (`config::CosmeticRefusal::message`'s own wording — the carve-out in `config`'s module doc), a
/// presentation notice (`config::ThemeNotice`), and a recognized theme whose *file* then failed
/// its own load checks (`agentlemancer_ui::ThemeError`'s wording). All are "a cosmetic key did not
/// take", worded by their own source with the consequence appended by the caller, so the notice
/// and stderr say one sentence either way.
///
/// `summary` is the source's own short label ([`THEME_REFUSED`] or a notice's text) rather than
/// one shared word, because the notices list is read at a glance and "a colour did not take"
/// and "a word did not take" are two different things to go and fix.
fn cosmetic_refused(summary: &str, message: &str) -> Notice {
    degradation(NoticeScope::Store, summary, message)
}

/// A `NoticeScope::EventLog` notice for a rotation attempt that failed
/// ([`Shell::rotate_events`]). See [`save_failed`] for why this is a free function.
///
/// A rotation that did not happen costs disk space and nothing else (ADR-0006: "the event log's
/// failure model is unchanged"): the log stays perfectly readable, and the next tick tries again
/// — `EventLog::rotate`'s own errors are retriable, never terminal.
fn event_log_not_rotated(error: &EventLogError) -> Notice {
    degradation(
        NoticeScope::EventLog,
        "event log not rotated",
        &format!(
            "expected to archive oversized event files, found: {error}; \
             growth is unbounded until the next tick can rotate it"
        ),
    )
}

/// A `NoticeScope::Terminal` notice for one input poll that failed
/// ([`Wake::InputFailed`]). Retriable: the input reader keeps trying.
fn input_failed(detail: &str) -> Notice {
    degradation(NoticeScope::Terminal, "input failed", detail)
}

/// A `NoticeScope::Terminal` notice for the input reader giving up for good after
/// [`poll::MAX_CONSECUTIVE_INPUT_FAILURES`] consecutive failures ([`Wake::InputEnded`]) — the
/// last message the input reader ever sends.
fn input_ended(detail: &str) -> Notice {
    degradation(
        NoticeScope::Terminal,
        "input has ended",
        &format!(
            "{detail}; after {} consecutive failures the input reader stopped, so no key or \
             mouse event — including `q` and `ctrl+c` — will reach agentlemancer again. The sidebar \
             keeps refreshing and keeps observing honestly; to leave it, close the pane or kill \
             the process from elsewhere.",
            poll::MAX_CONSECUTIVE_INPUT_FAILURES
        ),
    )
}

/// A `NoticeScope::Terminal` notice for one frame that could not be drawn ([`Shell::redraw`]).
/// See [`save_failed`] for why this is a free function.
/// The mux reports this pane wider than the room its tab gives it, so agentlemancer is drawing only
/// the room (`ADR-0025`'s 2026-09-08 addendum). Mechanism wording, identical in both
/// vocabularies: every noun here is `WezTerm`'s own. The remedy is the measured one — a window
/// resize makes the GUI recompute every tab from its true size (`docs/wezterm-notes.md`, Follow-up 3).
fn drawing_clamped(limit: &DrawLimit) -> Notice {
    degradation(
        NoticeScope::Mux,
        "drawing narrower than the pane",
        &format!(
            "WezTerm reports this pane {} columns wide, but pane {} starts at column {} of the \
             same tab; drawing {} columns so nothing is painted over it — resize the window a \
             little to make WezTerm recompute the tab",
            limit.reported,
            limit.neighbour.as_u64(),
            limit.neighbour_left,
            limit.columns
        ),
    )
}

/// The `gh` lane has ended (design R34): said once for the life of the process; every asked
/// branch reads `Unknown — the GitHub lane stopped`. Nothing restarts it.
fn github_stopped() -> Notice {
    degradation(
        NoticeScope::Repositories,
        "GitHub lane stopped",
        "the cockpit's GitHub lane has ended and nothing restarts it; PR and checks read Unknown \
         until agentlemancer is restarted",
    )
}

/// The ledger lane has ended (ADR-0050): said once for the life of the process. Nothing restarts
/// a lane; every held reading is `last read` and an unread Session reads `unknown`.
fn ledger_stopped() -> Notice {
    degradation(
        NoticeScope::LedgerLane,
        "ledger stopped",
        "restart agentlemancer to read the ledger again",
    )
}

/// Whether `card`'s ledger failure is told quietly (`ADR-0052`, I24): the Card was demanded
/// (`sent`) only because its row is drawn — neither the selected agent nor the subject of the open
/// info overlay. Its row draws `♥ ?`, and `I` names the reason; a notice for every unreadable row
/// would bury the ones that matter. A Card the shell never demanded keeps today's notice.
fn is_quiet_ledger_card(
    card: &agentlemancer_core::domain::CardId,
    (selected, subject): (
        Option<&agentlemancer_core::domain::CardId>,
        Option<&agentlemancer_core::domain::CardId>,
    ),
    sent: &[agentlemancer_core::ledger::LedgerTarget],
) -> bool {
    selected != Some(card)
        && subject != Some(card)
        && sent.iter().any(|target| target.card == *card)
}

/// A ledger source failed (`Some(reason)`) or was read again (`None`): the transition, never the
/// tick. The Session's title is minted inert at its interpolation (`ADR-0026`).
fn ledger_failed(
    derived: &Derived,
    card: &agentlemancer_core::domain::CardId,
    reason: Option<(
        agentlemancer_core::ledger::Reason,
        Option<&crate::ledger_lane::LaneError>,
    )>,
) -> Notice {
    let title = derived
        .cards
        .iter()
        .find(|c| c.id == *card)
        .map_or_else(|| card.session.as_str(), |c| c.title.as_str());
    let title = agentlemancer_core::domain::InertText::from_untrusted(title);
    let scope = NoticeScope::Ledger(card.harness);
    match reason {
        Some((reason, failure)) => {
            let again = match failure.map(crate::ledger_lane::LaneError::retry) {
                Some(agentlemancer_core::ports::Retry::Retriable) => {
                    "; it is read again when its source changes"
                }
                Some(agentlemancer_core::ports::Retry::Terminal) => {
                    "; the same bytes fail the same way"
                }
                None => "",
            };
            degradation(
                scope,
                "ledger source failed",
                &format!(
                    "{}: {}; its facts read unknown{again}",
                    title.as_str(),
                    reason.words()
                ),
            )
        }
        None => degradation(
            scope,
            "ledger source read again",
            &format!("{}: its facts are current again", title.as_str()),
        ),
    }
}

/// The preview lane has ended (design R34): said once for the life of the process. Nothing
/// restarts a lane — an ended lane is a defect to see, not to paper over.
fn preview_stopped() -> Notice {
    degradation(
        NoticeScope::Mux,
        "preview stopped",
        "the cockpit's preview lane has ended and nothing restarts it; restart agentlemancer to read \
         the preview again",
    )
}

fn frame_not_drawn(error: &agentlemancer_ui::TerminalError) -> Notice {
    degradation(
        NoticeScope::Terminal,
        "frame not drawn",
        &format!(
            "{error}; what is on screen is from an earlier tick — it is not this tick's truth"
        ),
    )
}

/// Restores the terminal before the default hook prints.
///
/// Rust runs `Drop` while unwinding, but a panic message printed onto the alternate screen
/// vanishes with it. Restoring first means a crash leaves a usable terminal *and* a readable
/// backtrace (`agentlemancer_ui::terminal`, "A panic hook — the shell's job"). agentlemancer dying must
/// affect nothing it observed; this makes sure it does not even harm the user's own shell.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Err(error) = terminal::restore_terminal() {
            let error = InertText::from_untrusted(&error.to_string());
            let _ = writeln!(
                crate::terminal::stderr(),
                "agentlemancer: {}",
                error.as_str()
            );
        }
        previous(info);
    }));
}

/// A test shell's UI in the immersive presentation: the words the shell tests pin. `UiState::new`
/// starts plain (the library's neutral state, `ADR-0051`); only `Shell::open` applies the config's
/// mode, which these hand-built shells never pass through.
#[cfg(test)]
pub(crate) fn immersive_ui() -> UiState {
    let mut ui = UiState::new();
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    ui
}

/// What a test `Shell` cannot default: the ports it observes through, its own store and event log,
/// and the data directory the sidecars live in. Every other field starts as a fresh run's would.
#[cfg(test)]
pub(crate) struct TestParts {
    pub(crate) ports: Ports,
    pub(crate) store: Store,
    pub(crate) log: EventLog,
    pub(crate) data_dir: PathBuf,
}

#[cfg(test)]
impl TestParts {
    /// Ports that observe nothing: an empty mux and process table, no Harness, a `git` that
    /// cannot run, an `/proc` that does not exist, and a worktree probe whose git children see
    /// `home`'s roots, never the runner's.
    pub(crate) fn quiet_ports(home: &Path) -> Ports {
        Ports {
            mux: Box::new(agentlemancer_core::ports::fakes::FakeMux::new()),
            processes: Box::new(agentlemancer_core::ports::fakes::FakeProcessTable::new()),
            adapters: Vec::new(),
            repos: RepoProbe::at(PathBuf::from("/nonexistent-git-binary-agentlemancer-test")),
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees: crate::test_doubles::fixture_probes(home).1,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        }
    }
}

#[cfg(test)]
impl Shell {
    /// A `Shell` over `parts` with every other field as [`Self::open`] would start it, minus the
    /// startup reads: no runtime, no wake channel, an immersive UI, inert Spell services, and stub
    /// git writes. Tests override what they need with struct-update syntax.
    pub(crate) fn for_test(parts: TestParts) -> Self {
        let TestParts {
            ports,
            store,
            log,
            data_dir,
        } = parts;
        Self {
            ports,
            store,
            log,
            cursor: Cursor::default(),
            folded: FoldedEvents::new(),
            tracking: TrackingState::default(),
            derived: Derived {
                tick: TickId::new(0),
                crypts: Vec::new(),
                cards: Vec::new(),
                hidden_crypts: Vec::new(),
            },
            catalog: CatalogView::unloaded(),
            ui: immersive_ui(),
            spells: crate::spell::SpellRuns::new(),
            spells_dir: PathBuf::from("/nonexistent/agentlemancer-spells"),
            spell_services: crate::spell_steps::SpellServices::inert(),
            bridge_module: None,
            raise_watch: RaiseWatch::default(),
            spell_raise: None,
            notices: Notices::none(),
            standing: Vec::new(),
            dropped_notices: 0,
            action_failures: Vec::new(),
            tick: 0,
            config: Config::default(),
            hide: crate::hide::HideSet::empty(),
            creation: crate::creation::Seat::default(),
            sweep: crate::sweep::Seat::default(),
            prune: crate::prune::Seat::default(),
            data_dir,
            home: None,
            portal: Portal::default(),
            portal_error: None,
            hints: Hints::default(),
            panes: Vec::new(),
            processes: Vec::new(),
            occupants: Vec::new(),
            lineage: agentlemancer_core::lineage::LineageResolution::default(),
            screen_cursor: None,
            own_pane: None,
            draw_limit: None,
            tracking_unsaved: false,
            spawns: Vec::new(),
            reached: Vec::new(),
            delivery_watermark: None,
            finder_frame_size: (0, 0),
            drawn: None,
            finder_opening: gather::FinderOpeningId::ZERO,
            wake: None,
            shake_stop: None,
            pending_effects: Vec::new(),
            chamber_of: std::collections::BTreeMap::new(),
            since: agentlemancer_ui::StateSince::default(),
            focus: FocusClock::default(),
            undo: None,
            worktree_remover: Box::new(crate::test_doubles::StubWorktreeRemover),
            branch_deleter: Box::new(crate::test_doubles::StubBranchDeleter),
            uncarded_agents: Vec::new(),
            working_folder_pids: std::collections::BTreeMap::new(),
            catalogs: Vec::new(),
            runtime: None,
        }
    }
}

#[cfg(test)]
mod tests;

/// Acceptance coverage for A2's shell/input lifecycle (`ADR-0020`, D3), which a plan-level test
/// cannot reach: `self.undo`'s own slot, `Shell::act`'s `enrich` step, and `Shell::refuse`'s
/// wiring for `RefusalReason::NothingToUndo`. Reaches `Shell`'s private fields directly, exactly
/// like the other test modules here — a new module, never the pre-existing `mod tests`.
#[cfg(test)]
mod archive_undo_tests;

/// The project header's `h` through the shell (`ADR-0031`).
#[cfg(test)]
mod header_hide_tests;

/// Going to a worktree end to end through the shell, and the go-to ranking fed through the
/// shell/gather boundary (`ADR-0031`).
#[cfg(test)]
mod go_to_worktree_tests;

/// One snapshot installation for the worker and inline routes (`ADR-0024`).
#[cfg(test)]
mod snapshot_installation_tests;

/// The J16 observer's line discipline: the observation log is appended to concurrently by the
/// fixture, its PATH shims and this observer, so each fact must reach the file as one write.
#[cfg(test)]
mod j16_observer_tests {
    use super::e2e_probe::Probe;

    /// A sink recording every write call it is handed, each accepted whole.
    #[derive(Default)]
    struct WriteCalls(Vec<Vec<u8>>);

    impl std::io::Write for WriteCalls {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.push(buf.to_vec());
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// Measured in J16's stale episode: a `Value` written through `writeln!` reaches the file
    /// token by token, the fixture's `command_applied` landed between two of those tokens, and
    /// the `event_folded` the episode was waiting for became an unparseable line — "the
    /// injected hook event never reached the fold". One fact, one write, newline included.
    #[test]
    fn one_observation_is_one_write_newline_included() -> std::io::Result<()> {
        let mut calls = WriteCalls::default();
        let fact = serde_json::json!({ "observation": "event_folded", "event": 1 });
        Probe::write_line(&mut calls, &fact)?;
        assert_eq!(calls.0, vec![format!("{fact}\n").into_bytes()]);
        Ok(())
    }
}

/// Zoom's age guard at the boundary that owns it (R37, r3 F-2): the shell stamps each
/// accepted tick (`TickRuntime::accepted_at`, R30), builds `PlanFacts::own_pane` from it at the
/// keystroke, and `plan` decides. A controlled clock, a real key, the real accept path, and a
/// `FakeMux` recording the one effect. Inline because it reads `Shell`'s private fields.
#[cfg(test)]
mod zoom_age_tests {
    use super::archive_undo_tests::shell_over;
    use super::{ElapsedSource, GatherWorker, Shell, TickRuntime};
    use crate::gather::{self, ProductionGatherer};
    use agentlemancer_core::domain::{PaneId, TabId, TickId, Timestamp, WindowId};
    use agentlemancer_core::plan::RefusalReason;
    use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable, MuxCall};
    use agentlemancer_core::ports::{DEFAULT_WORKSPACE, FocusReading, PaneObservation, Zoom};
    use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach};
    use agentlemancer_core::tick_schedule::{
        ElapsedMillis, GatherCause, GatherEnvelope, ProbeCosts, SampleReach, TickSchedule,
    };
    use agentlemancer_system::repo_probe::RepoProbe;
    use agentlemancer_ui::{FlashTone, KeyCode, KeyEvent, KeyModifiers};
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, mpsc};
    use tempfile::TempDir;

    /// agentlemancer's own pane, as `$WEZTERM_PANE` would name it.
    const OWN: u64 = 4;

    /// A shell whose gather runtime reads `clock` (a file holding milliseconds) and whose mux is
    /// a fake the test keeps a handle on; its worker is never posted to.
    fn shell(dir: &TempDir, clock: &Path) -> (Shell, Arc<FakeMux>) {
        let mut shell = shell_over(dir, &[]);
        let mux = Arc::new(FakeMux::new());
        shell.ports.mux = Box::new(Arc::clone(&mux));
        shell.own_pane = Some(PaneId::new(OWN));
        let ports = gather::Ports {
            mux: Box::new(FakeMux::new()),
            processes: Box::new(FakeProcessTable::new()),
            adapters: Vec::new(),
            repos: RepoProbe::at(PathBuf::from("/nonexistent-git-binary-agentlemancer-test")),
            fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
                "/nonexistent",
            )),
            omp_agent_dir: None,
            worktrees: crate::test_doubles::fixture_probes(dir.path()).1,
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        };
        let (gatherer, repo_cache_invalidator) = ProductionGatherer::new(ports);
        let (wake, _wakes) = mpsc::channel();
        shell.runtime = Some(TickRuntime {
            worker: GatherWorker::spawn(Box::new(gatherer), wake),
            repo_cache_invalidator,
            schedule: TickSchedule::new(),
            elapsed: ElapsedSource::Controlled(clock.to_path_buf()),
            trace: None,
            pending_keys: Vec::new(),
            observer: None,
            cockpit: super::Cockpit::default(),
        });
        (shell, mux)
    }

    fn set_clock(clock: &Path, millis: u64) {
        std::fs::write(clock, millis.to_string())
            .unwrap_or_else(|error| panic!("the controlled clock must be writable: {error:?}"));
    }

    /// One tick listing agentlemancer's own pane, zoomed or not, accepted through the shell's own
    /// request-and-accept path at whatever the clock reads now.
    fn accept_tick(shell: &mut Shell, own_zoomed: bool) {
        let request = shell
            .runtime
            .as_mut()
            .and_then(|runtime| runtime.schedule.request(GatherCause::Tick))
            .unwrap_or_else(|| panic!("the schedule grants a request"));
        let _input = shell.prepare_async_gather(request, ElapsedMillis::new(0));
        let snapshot = TickSnapshot {
            tick: TickId::new(1),
            now: Timestamp::new(0),
            panes: vec![PaneObservation {
                pane: PaneId::new(OWN),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: None,
                tty: None,
                tab_title: None,
                is_active: true,
                is_zoomed: own_zoomed,
                pane_title: None,
            }],
            panes_reach: PortReach::Read,
            processes: Vec::new(),
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: Vec::new(),
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: agentlemancer_core::lineage::LineageResolution::default(),
            screens: Vec::new(),
            attended: Vec::new(),
            delivery_watermark: None,
            focus: FocusReading::NoClients,
            plain_folders: BTreeMap::new(),
            crypts: Vec::new(),
        };
        shell.accept_async_gather(GatherEnvelope {
            request,
            snapshot: gather::Gathered {
                snapshot,
                finder: None,
                draw_limit: None,
                costs: ProbeCosts::default(),
                list_clients_ms: 0,
                screen_cursor: None,
                worktree_costs: crate::gather::WorktreeCosts::default(),
            },
        });
    }

    fn zooms(mux: &FakeMux) -> Vec<Zoom> {
        mux.calls()
            .into_iter()
            .filter_map(|call| match call {
                MuxCall::SetZoom { pane, zoom } => {
                    assert_eq!(
                        pane,
                        PaneId::new(OWN),
                        "only agentlemancer's own pane is zoomed"
                    );
                    Some(zoom)
                }
                MuxCall::ListPanes
                | MuxCall::Spawn(_)
                | MuxCall::Activate { .. }
                | MuxCall::MovePane { .. }
                | MuxCall::SpawnIntoPortal { .. }
                | MuxCall::MovePaneIntoPortal { .. }
                | MuxCall::ReleaseShadowrealm
                | MuxCall::SetTabTitle { .. }
                | MuxCall::ReadScreen { .. }
                | MuxCall::SpawnLayout(_)
                | MuxCall::ActivateSpawned { .. }
                | MuxCall::ReadPreview { .. } => None,
            })
            .collect()
    }

    fn press_z(shell: &mut Shell) {
        let _ = shell.on_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
    }

    #[test]
    fn zoom_reads_only_a_tick_younger_than_the_bound_and_the_newest_ticks_direction() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let clock = dir.path().join("elapsed");
        let (mut shell, mux) = shell(&dir, &clock);

        // A tick accepted at t = 0 observes the own pane unzoomed.
        set_clock(&clock, 0);
        accept_tick(&mut shell, false);

        // t = 2499: one millisecond inside the bound — zoom in, once.
        set_clock(&clock, 2_499);
        press_z(&mut shell);
        assert_eq!(zooms(&mux), vec![Zoom::In]);
        assert_eq!(
            shell.ui.flash().map(|flash| flash.tone),
            Some(FlashTone::Done)
        );

        // t = 2500: the same tick is now exactly at the bound — refused, said, nothing sent.
        set_clock(&clock, 2_500);
        press_z(&mut shell);
        assert_eq!(zooms(&mux), vec![Zoom::In], "no SetZoom from a stale tick");
        let Some(flash) = shell.ui.flash() else {
            panic!("the stale refusal must say why");
        };
        assert_eq!(flash.tone, FlashTone::Refused);
        assert_eq!(
            flash.text.full,
            RefusalReason::OwnPaneStale { age_millis: 2_500 }.full_in(shell.ui.words())
        );

        // A tick accepted at t = 2600 observes it zoomed: its direction, not the old one, wins.
        set_clock(&clock, 2_600);
        accept_tick(&mut shell, true);
        press_z(&mut shell);
        assert_eq!(zooms(&mux), vec![Zoom::In, Zoom::Out]);
    }

    #[test]
    fn a_zoom_the_mux_refuses_is_reported_failed_and_the_next_press_still_zooms() {
        // The `SetZoom` error arm (r1 F-1): a mux failure must read as a failure, never as a
        // zoom that happened, and must leave nothing behind that stops the next fresh press.
        let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let clock = dir.path().join("elapsed");
        let (mut shell, mux) = shell(&dir, &clock);
        set_clock(&clock, 0);
        accept_tick(&mut shell, false);

        mux.fail_next_set_zoom(agentlemancer_core::ports::MuxError::Unavailable {
            bin: PathBuf::from("/usr/bin/wezterm"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "wezterm went away"),
        });
        set_clock(&clock, 100);
        press_z(&mut shell);
        assert_eq!(zooms(&mux), vec![Zoom::In], "the zoom was attempted once");
        let Some(flash) = shell.ui.flash() else {
            panic!("a failed zoom must say so");
        };
        assert_eq!(flash.tone, FlashTone::Failed);
        assert!(
            !flash.text.full.contains("zoomed agentlemancer's pane"),
            "a refused zoom never claims success: {:?}",
            flash.text.full
        );
        assert!(
            flash.text.full.contains("wezterm went away"),
            "the mux's own reason is carried: {:?}",
            flash.text.full
        );

        // Still inside the bound, nothing new observed: the same direction, now landing.
        set_clock(&clock, 200);
        press_z(&mut shell);
        assert_eq!(zooms(&mux), vec![Zoom::In, Zoom::In]);
        assert_eq!(
            shell.ui.flash().map(|flash| flash.tone),
            Some(FlashTone::Done)
        );
    }
}

/// Arc 16 slice 4: the live preview through the real shell and lane.
#[cfg(test)]
mod preview_lane_tests;

/// Arc 16 slice 6: the `gh` lane through the real shell, gather worker and lane.
#[cfg(test)]
mod github_lane_tests;

/// Arc 16 (R34): a lane that ends while nothing changes — both lanes' halves.
#[cfg(test)]
mod lane_life_tests;

#[cfg(test)]
mod ledger_lane_tests;

/// Arc 17 final F-1: a click queued behind other input is hit-tested against the frame drawn.
#[cfg(test)]
mod queued_click_tests;

/// `ADR-0045`: the shell around `R` — the survey and the run, driven by `sweep::Seat`.
mod sweep_shell;

/// The Portal: its sidecar, its designation, and its validation against this tick.
mod portal_shell;

/// The preview, `gh` and ledger lanes, told what the frame shows.
mod lanes_shell;

/// Creation, removal facts, the post-Bury archive offer and the undo slot.
mod creation_shell;

/// The Finder's settling on open and its budgeted enrichment.
mod finder_shell;

mod spell_shell;

/// `ADR-0056`: the shell around `P`, driven from the prune seat.
mod prune_shell;

/// The e2e journeys' observer, file clock and failing trace sink: in every debug build, and in a
/// release build only with the `e2e-probe` feature.
mod e2e_probe;

/// `ADR-0045`: the shell's sweep over a scripted runner and spawner.
#[cfg(test)]
mod sweep_tests;

/// `ADR-0044`: the shell around the `n` key, over a scripted creation runner.
#[cfg(test)]
mod creation_tests;

/// `ADR-0005`'s bugfix-3 amendment (S1-A1): a refusal that shakes nothing always says why, and the
/// hint gates only the words of a shake a painted frame displaces.
#[cfg(test)]
mod refusal_words_tests;

/// `ADR-0054`: the shell's motion contract over the real `Shell` — which scripted
/// outcomes earn an effect, and that every cancellation is decided before the paint.
#[cfg(test)]
mod motion_shell_tests;

/// bugfix-1, after the reader started: the one exit every path after
/// `TerminalSession::init` takes ([`leave_taken`]), driven with a runtime start that fails and
/// stand-ins that record the order of the calls; and the mapping from a refused `init` to the
/// [`TerminalAtExit`] it left ([`refused_init`]).
#[cfg(test)]
mod exit_path_tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc;
    use std::thread::JoinHandle;

    use agentlemancer_ui::{SetupStep, TerminalError};

    use super::{CockpitError, TakenCockpit, TerminalAtExit, leave_taken, refused_init};

    /// One call the exit path made on the stand-in.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Step {
        StartRuntime,
        Serve,
        ReaderJoined,
        TickerStopped,
        RuntimeShutDown,
        Restore,
    }

    /// A taken cockpit that records each call, with a real reader thread to stop and join.
    struct StandIn {
        steps: Rc<RefCell<Vec<Step>>>,
        start_fails: bool,
        restore_fails: bool,
        /// The reader's stop signal (its existence is the signal, as `poll::Stopper`'s) and the
        /// thread, blocked until the signal goes.
        reader: Option<(mpsc::Sender<()>, JoinHandle<()>)>,
    }

    impl StandIn {
        fn new(start_fails: bool, restore_fails: bool) -> (Self, Rc<RefCell<Vec<Step>>>) {
            let (connected, stopped) = mpsc::channel::<()>();
            let thread = std::thread::spawn(move || {
                // Blocks until the sender is dropped: the reader is running until it is stopped.
                let _ = stopped.recv();
            });
            let steps = Rc::new(RefCell::new(Vec::new()));
            let stand_in = Self {
                steps: Rc::clone(&steps),
                start_fails,
                restore_fails,
                reader: Some((connected, thread)),
            };
            (stand_in, steps)
        }

        fn record(&self, step: Step) {
            self.steps.borrow_mut().push(step);
        }
    }

    impl TakenCockpit for StandIn {
        fn start_runtime(&mut self) -> anyhow::Result<()> {
            self.record(Step::StartRuntime);
            if self.start_fails {
                anyhow::bail!("the runtime's adapters could not be built");
            }
            Ok(())
        }

        fn serve(&mut self) -> anyhow::Result<()> {
            self.record(Step::Serve);
            Ok(())
        }

        fn stop_input_reader(&mut self) {
            if let Some((connected, thread)) = self.reader.take() {
                drop(connected);
                if let Err(error) = thread.join() {
                    panic!("the stand-in reader must join, got {error:?}");
                }
                self.record(Step::ReaderJoined);
            }
        }

        fn stop_ticker(&mut self) {
            self.record(Step::TickerStopped);
        }

        fn shutdown_runtime(&mut self) {
            self.record(Step::RuntimeShutDown);
        }

        fn restore(self) -> Result<(), TerminalError> {
            assert!(
                self.reader.is_none(),
                "the terminal was restored while the input reader was still running"
            );
            self.record(Step::Restore);
            if self.restore_fails {
                return Err(TerminalError::Restore {
                    source: std::io::Error::other("the terminal hung up"),
                });
            }
            Ok(())
        }
    }

    /// The order every exit after `init` takes when the runtime start fails: no serve.
    const FAILED_START: [Step; 5] = [
        Step::StartRuntime,
        Step::ReaderJoined,
        Step::TickerStopped,
        Step::RuntimeShutDown,
        Step::Restore,
    ];

    fn error_of(result: Result<(), CockpitError>) -> CockpitError {
        match result {
            Ok(()) => panic!("a failed runtime start must exit with an error"),
            Err(error) => error,
        }
    }

    #[test]
    fn a_failed_runtime_start_joins_the_reader_then_restores_then_returns_restored() {
        let (stand_in, steps) = StandIn::new(true, false);

        let error = error_of(leave_taken(stand_in));

        assert_eq!(*steps.borrow(), FAILED_START);
        assert_eq!(error.terminal, TerminalAtExit::Restored);
        assert!(
            format!("{:#}", error.error).contains("the runtime's adapters could not be built"),
            "the start's own error must be the one reported, got {:#}",
            error.error
        );
    }

    #[test]
    fn a_failed_runtime_start_whose_restore_fails_returns_uncertain_with_both_errors() {
        let (stand_in, steps) = StandIn::new(true, true);

        let error = error_of(leave_taken(stand_in));

        assert_eq!(*steps.borrow(), FAILED_START);
        assert_eq!(error.terminal, TerminalAtExit::Uncertain);
        let reported = format!("{:#}", error.error);
        assert!(
            reported.contains("could not restore the terminal")
                && reported.contains("the runtime's adapters could not be built"),
            "both the restore's and the start's errors must be reported, got {reported}"
        );
    }

    #[test]
    fn a_served_run_takes_the_same_exit_and_succeeds() {
        let (stand_in, steps) = StandIn::new(false, false);

        if let Err(error) = leave_taken(stand_in) {
            panic!("a clean run must succeed, got {:#}", error.error);
        }

        assert_eq!(
            *steps.borrow(),
            [
                Step::StartRuntime,
                Step::Serve,
                Step::ReaderJoined,
                Step::TickerStopped,
                Step::RuntimeShutDown,
                Step::Restore,
            ]
        );
    }

    #[test]
    fn a_clean_run_whose_restore_fails_returns_uncertain() {
        let (stand_in, _steps) = StandIn::new(false, true);

        let error = match leave_taken(stand_in) {
            Ok(()) => panic!("a failed restore must exit with an error"),
            Err(error) => error,
        };

        assert_eq!(error.terminal, TerminalAtExit::Uncertain);
    }

    fn setup(step: SetupStep) -> TerminalError {
        TerminalError::Setup {
            step,
            source: std::io::Error::other("not a tty"),
        }
    }

    #[test]
    fn refused_raw_mode_is_untouched_and_never_restores() {
        let error = refused_init(setup(SetupStep::RawMode), || {
            panic!("nothing was changed, so nothing may be restored")
        });

        assert_eq!(error.terminal, TerminalAtExit::Untouched);
    }

    #[test]
    fn a_later_refused_step_runs_the_full_restore_and_reads_restored_when_it_succeeds() {
        let mut restored = false;
        let error = refused_init(setup(SetupStep::AfterRawMode), || {
            restored = true;
            Ok(())
        });

        assert!(restored, "the full restore must run after a later step");
        assert_eq!(error.terminal, TerminalAtExit::Restored);
        assert!(format!("{:#}", error.error).contains("could not take over the terminal"));
    }

    #[test]
    fn a_later_refused_step_whose_full_restore_fails_reads_uncertain() {
        let error = refused_init(setup(SetupStep::AfterRawMode), || {
            Err(TerminalError::Restore {
                source: std::io::Error::other("the terminal hung up"),
            })
        });

        assert_eq!(error.terminal, TerminalAtExit::Uncertain);
        let reported = format!("{:#}", error.error);
        assert!(
            reported.contains("could not restore the terminal")
                && reported.contains("could not take over the terminal"),
            "both errors must be reported, got {reported}"
        );
    }
}

#[cfg(test)]
mod motion_tests {
    //! The shell's pure motion seams: which intents can earn an effect or rank as progress, and
    //! how a deadline becomes a wake.

    use super::*;

    fn card(session: &str) -> agentlemancer_core::domain::CardId {
        agentlemancer_core::domain::CardId {
            harness: agentlemancer_core::domain::HarnessKind::ClaudeCode,
            session: agentlemancer_core::domain::SessionId::new(session.to_owned()),
        }
    }

    #[test]
    fn only_summon_resurrect_and_slay_can_earn_an_effect() {
        let slay = Intent::Slay {
            card: card("a"),
            confirmed: true,
        };
        assert_eq!(
            EffectIntent::of(&slay),
            Some(EffectIntent::Slay(card("a"))),
            "a Slay is asked for its own Card"
        );
        assert_eq!(EffectIntent::of(&Intent::Zoom), None);
        assert_eq!(
            EffectIntent::of(&Intent::Jump { card: card("a") }),
            None,
            "a Jump is no outcome worth an animation"
        );
    }

    #[test]
    fn a_removal_class_intent_ranks_as_progress_and_nothing_else_does() {
        assert!(!is_progress_intent(&Intent::Zoom));
        assert!(!is_progress_intent(&Intent::Jump { card: card("a") }));
    }

    #[test]
    fn a_deadline_in_the_past_answers_once_as_a_frame_and_none_blocks() {
        let (wake, woken) = mpsc::channel::<Wake>();
        let past = agentlemancer_core::domain::Timestamp::new(clock::now().as_millis() - 5_000);
        assert!(matches!(next_wake(&woken, Some(past)), Ok(Wake::Frame)));
        // A queued wake is always preferred to the deadline that stands for nothing.
        wake.send(Wake::Tick).ok();
        assert!(matches!(next_wake(&woken, Some(past)), Ok(Wake::Tick)));
        drop(wake);
        assert!(
            next_wake(&woken, None).is_err(),
            "a closed channel ends the loop"
        );
    }
}
