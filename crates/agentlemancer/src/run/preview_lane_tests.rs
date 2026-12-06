//! Arc 16 slice 4 (R9, R24, R30, R34, R35, R37, R40): the live preview through
//! the **real shell and the real preview lane**, over a `FakeMux` and a controlled clock.
//!
//! Every case reaches the lane the way production does: ticks are real worker gathers delivered
//! as [`Wake::Gathered`], keys and wheel steps are [`Wake::Key`] / [`Wake::Mouse`] through
//! [`Shell::serve`] (which ends every wake in `reconcile_lanes`), and readings come back as
//! [`Wake::Previewed`]. Time moves only when a test writes the clock file; the lane's clock waits
//! for a message rather than for real time, and [`Rig::settle`] asks the lane to answer once it
//! has applied everything sent before and has nothing left to do at this instant — so no test
//! sleeps, and every "no read" is asserted after the lane has provably caught up.
//!
//! Inline under `run` because it drives `Shell`'s private fields and methods.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, Timestamp,
};
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable, MuxCall};
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, MuxError, PaneObservation, Pid, ProcessObservation, SessionSignal,
    SignalSource, TtyName,
};
use agentlemancer_core::preview::PreviewReading;
use agentlemancer_core::tick_schedule::{ElapsedMillis, GatherCause, TickSchedule};
use agentlemancer_system::open_files::ProcFd;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_ui::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind, PaneFocus, Selection,
};
use tempfile::TempDir;

use super::archive_undo_tests::shell_over;
use super::{Cockpit, ElapsedSource, GatherWorker, Shell, TickRuntime};
use crate::gather::{self, ProductionGatherer};
use crate::poll::Wake;
use crate::preview_lane::{LaneClock, LaneInput, PreviewLane};
use crate::test_doubles::StubAdapter;

/// The folder every fixture agent lives in.
const FOLDER: &str = "/w/proj";

/// A frame tall and wide enough for an agent's facts, actions and a preview: the capped 92-column
/// list and a pane whose detail text is 78 wide, as Arc 16's 120-column cockpit's was (`ADR-0035`,
/// `ADR-0037`; Arc 18 slice 2 — was 161 beside an 80-column list).
pub(super) const WIDE: (u16, u16) = (173, 40);

/// The lane's clock in a test: the shell's clock file, and no real waiting — time moves only when
/// the test writes the file, and the lane learns of it from the next message.
struct HeldClock(PathBuf);

impl LaneClock for HeldClock {
    fn now(&self) -> ElapsedMillis {
        ElapsedSource::Controlled(self.0.clone()).read()
    }

    fn wait_for(&self, _deadline: ElapsedMillis) -> Option<Duration> {
        None
    }
}

/// One fixture agent: a Claude Code Session whose own store names its pid.
#[derive(Debug, Clone, Copy)]
pub(super) struct Agent {
    /// The Session id.
    pub(super) session: &'static str,
    /// Its pane id (and the tty `ttys<pane>`).
    pub(super) pane: u64,
    /// Whether the mux lists the pane.
    pub(super) listed: bool,
    /// Whether the process the store names is running.
    pub(super) running: bool,
}

impl Agent {
    /// A live agent in its own listed pane.
    pub(super) const fn live(session: &'static str, pane: u64) -> Self {
        Self {
            session,
            pane,
            listed: true,
            running: true,
        }
    }

    fn tty(self) -> TtyName {
        TtyName::new(format!("ttys{:03}", self.pane))
    }

    fn pid(self) -> Pid {
        Pid::new(u32::try_from(4_000 + self.pane).unwrap_or(4_000))
    }
}

/// The Card id of a fixture Session.
pub(super) fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// The run loop's draw after a wake, through the production boundary
/// [`Shell::draw_then_reconcile`]: a real draw of `size` whose layout the lanes are told of, or —
/// with `fails` — a draw the terminal refuses (`TerminalError::Draw`), which must withdraw every
/// lane permit.
pub(super) fn draw_frame_into(
    shell: &mut Shell,
    size: (u16, u16),
    fails: bool,
) -> Result<(), agentlemancer_ui::TerminalError> {
    shell.draw_then_reconcile(|shell| {
        if fails {
            return Err(agentlemancer_ui::TerminalError::Draw {
                source: std::io::Error::other("the test terminal refuses this frame"),
            });
        }
        Ok(agentlemancer_ui::render::drawn_frame(
            &shell.ui_view(),
            &shell.ui,
            size.0,
            size.1,
        ))
    })
}

/// A real shell with a running gather worker and a running preview lane, both over one
/// `FakeMux`, on a controlled clock, with the wake channel in the test's hand.
pub(super) struct Rig {
    _dir: TempDir,
    clock: PathBuf,
    pub(super) shell: Shell,
    pub(super) mux: Arc<FakeMux>,
    pub(super) wakes: Receiver<Wake>,
    pub(super) size: Cell<(u16, u16)>,
    /// A sender into the shell's wake channel, to queue input behind the wake a test serves.
    pub(super) sender: mpsc::Sender<Wake>,
    /// The area the terminal actually hands the draw, when it differs from [`Self::size`] (what
    /// `serve` measured): a resize between the wake's measurement and the draw.
    pub(super) drawn: Cell<Option<(u16, u16)>>,
    /// Every draw fails, as a terminal that refuses a frame does (lanes-r1 F-2).
    pub(super) draw_fails: Cell<bool>,
}

impl Rig {
    /// The shell over `agents`, with the production preview lane.
    pub(super) fn new(agents: &[Agent]) -> Self {
        let mux = Arc::new(FakeMux::new());
        Self::with_lane(agents, &mux, |clock, wake| {
            PreviewLane::spawn(
                Box::new(Arc::clone(&mux)),
                Box::new(HeldClock(clock.to_path_buf())),
                wake,
            )
        })
    }

    /// The shell over `agents`, with whatever lane `lane` starts (a test's own driver, R34).
    pub(super) fn with_lane(
        agents: &[Agent],
        mux: &Arc<FakeMux>,
        lane: impl FnOnce(&Path, mpsc::Sender<Wake>) -> PreviewLane,
    ) -> Self {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let clock = dir.path().join("elapsed");
        set_clock(&clock, 0);
        let processes = FakeProcessTable::new();
        let mut panes = Vec::new();
        let mut sessions = Vec::new();
        let mut signals = Vec::new();
        let mut unlisted = Vec::new();
        let now = crate::clock::now();
        for agent in agents {
            let process = ProcessObservation {
                pid: agent.pid(),
                tty: Some(agent.tty()),
                command: "claude".to_owned(),
                args: "claude".to_owned(),
                harness: Some(HarnessKind::ClaudeCode),
                forwards_sessions: false,
                names_session: None,
            };
            if agent.listed {
                panes.push(PaneObservation {
                    pane: PaneId::new(agent.pane),
                    tab: agentlemancer_core::domain::TabId::new(1),
                    window: agentlemancer_core::domain::WindowId::new(1),
                    workspace: DEFAULT_WORKSPACE.to_owned(),
                    cwd: Some(PathBuf::from(FOLDER)),
                    tty: Some(agent.tty()),
                    tab_title: None,
                    is_active: false,
                    is_zoomed: false,
                    pane_title: None,
                });
                if agent.running {
                    processes.set_tty(agent.tty(), vec![process]);
                }
            } else if agent.running {
                unlisted.push(process);
            }
            sessions.push(SessionListing {
                id: card(agent.session),
                title: format!("agent {}", agent.session),
                title_is_derived: false,
                folder: PathBuf::from(FOLDER),
                last_active: None,
            });
            signals.push(SessionSignal {
                session: SessionId::new(agent.session.to_owned()),
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(now.as_millis() - 1_000)),
                evidence: Evidence::Process { pid: agent.pid() },
            });
        }
        mux.set_panes(panes);
        processes.set_without_tty(unlisted);
        let adapter = StubAdapter::new(HarnessKind::ClaudeCode)
            .with_sessions(sessions)
            .with_signals(signals);

        // Every fixture Session is Raised, so a Dead one keeps its row.
        let ids: Vec<CardId> = agents.iter().map(|agent| card(agent.session)).collect();
        let raised: Vec<&CardId> = ids.iter().collect();
        let mut shell = shell_over(&dir, &raised);
        // These tests pin the Preview's gates and words as plain draws them (`ADR-0052`: the
        // immersive agent's sheet draws a Journal instead); plain is configured explicitly.
        shell.ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
        // No git child of this rig can run, nor inherit the process's HOME or XDG roots (F-4):
        // the action path's probe too, not only the worker's.
        shell.ports.worktrees = sealed_worktree_probe();
        let ports = gather::Ports {
            mux: Box::new(Arc::clone(mux)),
            processes: Box::new(processes),
            adapters: vec![Box::new(adapter)],
            repos: RepoProbe::at(PathBuf::from("/nonexistent-git-binary-agentlemancer-test")),
            fd_probe: Box::new(ProcFd::new("/nonexistent")),
            omp_agent_dir: None,
            worktrees: sealed_worktree_probe(),
            worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
        };
        let (gatherer, repo_cache_invalidator) = ProductionGatherer::new(ports);
        let (wake, wakes) = mpsc::channel();
        let preview = lane(&clock, wake.clone());
        let sender = wake.clone();
        shell.runtime = Some(TickRuntime {
            worker: GatherWorker::spawn(Box::new(gatherer), wake),
            repo_cache_invalidator,
            schedule: TickSchedule::new(),
            elapsed: ElapsedSource::Controlled(clock.clone()),
            trace: None,
            pending_keys: Vec::new(),
            observer: None,
            cockpit: Cockpit {
                preview: Some(preview),
                ..Cockpit::default()
            },
        });
        Self {
            _dir: dir,
            clock,
            shell,
            mux: Arc::clone(mux),
            wakes,
            size: Cell::new(WIDE),
            sender,
            drawn: Cell::new(None),
            draw_fails: Cell::new(false),
        }
    }

    /// Moves the controlled clock to `millis`.
    pub(super) fn at(&self, millis: u64) {
        set_clock(&self.clock, millis);
    }

    /// Hands one wake to the shell exactly as the run loop does: `serve`, then a real draw into
    /// the terminal's actual area, whose layout the lanes are told of (design R22, R40) — or a
    /// draw that fails, when [`Self::draw_fails`] is set.
    pub(super) fn serve(&mut self, wake: Wake) {
        let size = self.size.get();
        let _ = self.shell.serve(wake, &self.wakes, &|| Some(size));
        let (width, height) = self.drawn.get().unwrap_or(size);
        let _ = draw_frame_into(&mut self.shell, (width, height), self.draw_fails.get());
    }

    /// A wake that changes nothing the preview depends on — the shell still reconciles on it.
    pub(super) fn nudge(&mut self) {
        self.serve(Wake::Focus(PaneFocus::Focused));
    }

    /// One real gather, requested now and served when the worker delivers it, plus whatever
    /// arrived beside it; returns once a new tick is installed.
    pub(super) fn tick(&mut self) {
        let before = self.shell.derived.tick;
        self.shell.request_async_pass(GatherCause::Tick, 1);
        while self.shell.derived.tick == before {
            let wake = self
                .wakes
                .recv_timeout(Duration::from_secs(30))
                .unwrap_or_else(|error| panic!("the worker delivers its gather: {error:?}"));
            self.serve(wake);
        }
    }

    /// Wakes the lane so it reads the moved clock, without waiting for it to finish — for a read
    /// the test is about to hold in the mux.
    pub(super) fn poke(&self) {
        if let Some(lane) = self
            .shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.preview.as_ref())
        {
            let (answer, _unheard) = mpsc::channel();
            let _ = lane.sender().send(LaneInput {
                command: None,
                settle: Some(answer),
            });
        }
    }

    /// Waits until the lane has applied everything sent to it so far and done every read due at
    /// this instant, then serves every wake that produced. A lane that has ended answers at once.
    pub(super) fn settle(&mut self) {
        let Some(lane) = self
            .shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.preview.as_ref())
        else {
            return;
        };
        let (answer, answered) = mpsc::channel();
        let asked = lane.sender().send(LaneInput {
            command: None,
            settle: Some(answer),
        });
        if asked.is_ok()
            && let Err(mpsc::RecvTimeoutError::Timeout) =
                answered.recv_timeout(super::github_lane_tests::HANG_GUARD)
        {
            panic!("the preview lane did not settle within the hang guard");
        }
        while let Ok(wake) = self.wakes.try_recv() {
            self.serve(wake);
        }
    }

    /// Presses `key` on the sidebar.
    pub(super) fn key(&mut self, key: KeyEvent) {
        self.serve(Wake::Key(key));
    }

    /// Selects `session`'s Card directly (a fixture step, not the input under test) and lets the
    /// shell reconcile on a neutral wake.
    pub(super) fn select(&mut self, session: &str) {
        self.shell.ui.select(Selection::Card(card(session)));
        self.nudge();
    }

    /// Every pane a preview read started on, in order.
    pub(super) fn reads(&self) -> Vec<u64> {
        self.mux
            .calls()
            .into_iter()
            .filter_map(|call| match call {
                MuxCall::ReadPreview { pane, .. } => Some(pane.as_u64()),
                MuxCall::ListPanes
                | MuxCall::Spawn(_)
                | MuxCall::Activate { .. }
                | MuxCall::SetZoom { .. }
                | MuxCall::MovePane { .. }
                | MuxCall::SpawnIntoPortal { .. }
                | MuxCall::MovePaneIntoPortal { .. }
                | MuxCall::ReleaseShadowrealm
                | MuxCall::SetTabTitle { .. }
                | MuxCall::SpawnLayout(_)
                | MuxCall::ActivateSpawned { .. }
                | MuxCall::ReadScreen { .. } => None,
            })
            .collect()
    }

    /// The frame the shell would draw now, line by line.
    pub(super) fn screen(&self) -> Vec<String> {
        let (width, height) = self.drawn.get().unwrap_or_else(|| self.size.get());
        agentlemancer_ui::frame_lines(&self.shell.ui_view(), &self.shell.ui, width, height)
    }

    /// The frame as one string.
    pub(super) fn text(&self) -> String {
        self.screen().join("\n")
    }

    /// The preview reading the shell holds.
    pub(super) fn reading(&self) -> Option<PreviewReading> {
        self.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.facts.preview.clone())
    }
}

/// A worktree probe that can start no git child and carries no ambient environment: its runner
/// names a binary that does not exist, and its child environment is built from an empty parent —
/// so nothing of the process's `HOME` or `XDG_*` reaches it (F-4). The preview rig's folders are
/// synthetic and never need git.
pub(super) fn sealed_worktree_probe() -> agentlemancer_system::worktree_probe::WorktreeProbe<
    Box<dyn agentlemancer_system::worktree_probe::GitRunner + Send>,
> {
    agentlemancer_system::worktree_probe::WorktreeProbe::new(
        Box::new(agentlemancer_system::worktree_probe::ProcessGitRunner::at(
            PathBuf::from("/nonexistent-git-binary-agentlemancer-test"),
        )),
        agentlemancer_system::worktree_probe::ChildEnv::from_parent(Vec::new()),
    )
}

pub(super) fn set_clock(clock: &Path, millis: u64) {
    std::fs::write(clock, millis.to_string())
        .unwrap_or_else(|error| panic!("the controlled clock must be writable: {error:?}"));
}

/// Two live agents, `a` on pane 5 and `b` on pane 6, with distinct screens to preview.
pub(super) fn two_agents() -> Rig {
    let rig = Rig::new(&[Agent::live("a", 5), Agent::live("b", 6)]);
    rig.mux
        .set_preview(PaneId::new(5), "alpha first\nalpha last row\n".to_owned());
    rig.mux
        .set_preview(PaneId::new(6), "bravo first\nbravo last row\n".to_owned());
    rig
}

fn plain(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

/// The key that moves the list selection from `from`'s row to `to`'s, one row away.
fn step_key(rig: &Rig, from: &str, to: &str) -> KeyEvent {
    let rows = agentlemancer_ui::rows(
        &rig.shell.ui_view(),
        agentlemancer_ui::ListChoices::default(),
    );
    let index = |session: &str| {
        rows.iter()
            .position(|row| row.is_selected_by(&Selection::Card(card(session))))
            .unwrap_or_else(|| panic!("{session}'s Card is a row"))
    };
    let (from, to) = (index(from), index(to));
    assert_eq!(
        from.abs_diff(to),
        1,
        "the fixture lists the two agents next to each other"
    );
    if to > from { plain('j') } else { plain('k') }
}

fn wheel(rig: &Rig, from: &str, to: &str) -> MouseEvent {
    let kind = if step_key(rig, from, to).code == KeyCode::Char('j') {
        MouseEventKind::ScrollDown
    } else {
        MouseEventKind::ScrollUp
    };
    MouseEvent {
        kind,
        column: 5,
        row: 3,
        modifiers: KeyModifiers::NONE,
    }
}

fn reads_after(rig: &Rig, mark: usize) -> Vec<u64> {
    rig.reads().into_iter().skip(mark).collect()
}

// ---------------------------------------------------------------------------------------------
// Slice 2 r2: every input judged against the current state's frame
// ---------------------------------------------------------------------------------------------

/// Slice-2 r2 F-1: a key is judged against the current state's frame at the terminal's size as
/// it reports it now — never against a frame kept from before a shrink.
/// REWRITTEN (Arc 17, R5): a Card row is one line now and a one-line list viewport
/// still shows the selected row, so a two-row terminal draws the Card; the shrink goes to one
/// row, where only the footer is drawn and the Card is off screen again.
#[test]
fn a_key_after_a_shrink_is_judged_against_the_frame_the_terminal_has_now() {
    let mut rig = Rig::new(&[Agent::live("shrunk", 11)]);
    rig.tick();
    rig.select("shrunk");
    // The terminal shrinks to one row: the Card's one line no longer fits beside the footer,
    // only the footer is drawn. `b` must not bury a Card the screen does not show.
    rig.size.set((WIDE.0, 1));
    rig.key(plain('b'));
    let screen = rig.text();
    assert!(
        !screen.contains("shrunk"),
        "the shrunk terminal does not show the selected Card:\n{screen}"
    );
    assert_ne!(
        rig.shell.tracking.standing(&card("shrunk")),
        Some(agentlemancer_core::domain::Standing::Buried),
        "a Card not on screen now is not Buried"
    );
    // The control: the same key on the same selection at a size that draws it buries it.
    rig.size.set(WIDE);
    rig.key(plain('b'));
    assert_eq!(
        rig.shell.tracking.standing(&card("shrunk")),
        Some(agentlemancer_core::domain::Standing::Buried)
    );
}

/// Slice-2 r2 F-1: `esc` closing an overlay and `s` queued behind it in one wake — the `s` is
/// judged against the list the closed overlay uncovered, so Summon opens for the selected Card.
#[test]
fn a_key_queued_behind_an_overlays_esc_acts_on_the_list_it_uncovered() {
    let mut rig = Rig::new(&[Agent::live("batched", 11)]);
    rig.tick();
    rig.select("batched");
    rig.key(plain('I'));
    assert!(matches!(
        rig.shell.ui.overlay(),
        agentlemancer_ui::Overlay::Info { .. }
    ));
    rig.sender
        .send(Wake::Key(plain('s')))
        .unwrap_or_else(|error| panic!("the wake channel is open: {error:?}"));
    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            agentlemancer_ui::Overlay::Summon { .. }
        ),
        "{:?}\n{}",
        rig.shell.ui.overlay(),
        rig.text()
    );
}

/// Slice2-r3 F-1 / slice4-r2 F-1: the preview lane is authorised only by the frame actually
/// drawn. Each wake `serve` measures a [`WIDE`] terminal, in whose layout the selected agent's
/// preview has room; the terminal then hands the draw a 79-column area (a resize between the
/// measurement and the draw), whose sidebar draws no preview.
#[test]
fn a_preview_only_the_undrawn_layout_would_show_is_never_read() {
    let mut rig = two_agents();
    let sidebar = Some((79, WIDE.1));
    rig.drawn.set(sidebar);
    rig.tick();
    rig.select("a");
    rig.settle();
    assert_eq!(rig.reads(), Vec::<u64>::new(), "no preview drawn, no read");
    assert!(!rig.text().contains("Preview · pane"), "{}", rig.text());

    // The control: the same state, drawn at the measured size, reads at once.
    rig.drawn.set(None);
    rig.nudge();
    rig.settle();
    assert_eq!(rig.reads(), vec![5], "the drawn preview reads");

    // A permit the drawn frame granted is withdrawn by the next frame drawn without it, even
    // though the measured layout still shows it: no read starts after the cadence elapses.
    rig.drawn.set(sidebar);
    rig.nudge();
    rig.at(600);
    rig.settle();
    assert_eq!(rig.reads(), vec![5], "nothing drawn, nothing read");
}

/// Lanes-r1 F-1/F-2: a draw the terminal refuses shows nothing, so it withdraws the preview
/// permit the previous drawn frame granted — the next message to the lane is `Stop` and no read
/// starts after it, however much time passes. The control: the next draw that succeeds grants
/// it again and the lane reads.
#[test]
fn a_failed_draw_withdraws_the_preview_and_the_next_drawn_frame_grants_it_again() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();
    assert_eq!(rig.reads(), vec![5], "the drawn preview reads");

    rig.draw_fails.set(true);
    rig.nudge();
    let sent = rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.sent.clone());
    assert_eq!(sent, None, "the failed draw sent Stop: no target is held");
    rig.at(600);
    rig.settle();
    rig.at(1_200);
    rig.settle();
    assert_eq!(rig.reads(), vec![5], "nothing drawn, nothing read");

    rig.draw_fails.set(false);
    rig.nudge();
    rig.settle();
    assert_eq!(rig.reads(), vec![5, 5], "drawn again, read again");
}

// ---------------------------------------------------------------------------------------------
// The gate planner
// ---------------------------------------------------------------------------------------------

#[test]
fn the_selected_agents_last_rows_are_drawn_under_a_header_naming_its_pane() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);
    let text = rig.text();
    assert!(text.contains("Preview · pane 5 · read "), "{text}");
    assert!(text.contains("alpha last row"), "{text}");
    assert!(!text.contains("bravo"), "{text}");
}

#[test]
fn below_125_columns_nothing_is_read_and_at_125_the_same_frame_reads() {
    // R36: only the width changes. Below 105 no detail pane is drawn and from 105 to 124 its
    // short form draws no preview, so nothing is read; 125 draws the curated detail and its
    // preview (ADR-0034, ADR-0037).
    // EDITED (Arc 18 slice 2; was `below_120_columns_nothing_is_read_and_at_120_the_same_frame_
    // reads` at 79, 119 and 120): the cut moved to 124/125, and the short form's widths are added.
    for (width, expected) in [
        (79_u16, Vec::<u64>::new()),
        (104, Vec::new()),
        (105, Vec::new()),
        (124, Vec::new()),
        (125, vec![5]),
    ] {
        let mut rig = two_agents();
        rig.size.set((width, WIDE.1));
        rig.tick();
        rig.select("a");
        rig.settle();
        assert_eq!(rig.reads(), expected, "at {width} columns");
    }
}

#[test]
fn an_overlay_over_the_detail_pane_stops_the_reads() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);
    rig.at(200);
    rig.key(plain('I'));
    assert!(
        !matches!(rig.shell.ui.overlay(), agentlemancer_ui::Overlay::None),
        "I opened the info overlay"
    );
    for millis in [600, 1_100, 1_600] {
        rig.at(millis);
        rig.settle();
    }
    assert_eq!(
        rig.reads(),
        vec![5],
        "no read while the overlay covers the preview"
    );
}

#[test]
fn a_dead_or_paneless_agent_is_never_read_and_says_why() {
    let mut rig = Rig::new(&[
        Agent {
            session: "gone",
            pane: 7,
            listed: false,
            running: false,
        },
        Agent {
            session: "loose",
            pane: 8,
            listed: false,
            running: true,
        },
    ]);
    rig.tick();
    let state = |rig: &Rig, session: &str| {
        rig.shell
            .derived
            .cards
            .iter()
            .find(|found| found.id == card(session))
            .map(|found| (found.state, found.pane.is_some()))
    };
    assert_eq!(state(&rig, "gone"), Some((CardState::Dead, false)));
    let Some((loose, has_pane)) = state(&rig, "loose") else {
        panic!("the running Session is a Card");
    };
    assert_ne!(loose, CardState::Dead, "its process runs");
    assert!(!has_pane, "the mux lists no pane for it");

    rig.select("gone");
    rig.settle();
    assert!(rig.text().contains("no verified pane"), "{}", rig.text());
    rig.select("loose");
    rig.settle();
    assert!(rig.text().contains("no verified pane"), "{}", rig.text());
    assert_eq!(rig.reads(), Vec::<u64>::new());
}

/// The tallest frame height at [`WIDE`]'s width whose detail pane leaves the selected agent no room
/// for the preview, found by drawing — so the no-room cases vary the height and nothing else.
fn no_room_height(rig: &mut Rig) -> u16 {
    let original = rig.size.get();
    let height = (10..WIDE.1)
        .rev()
        .find(|height| {
            rig.size.set((WIDE.0, *height));
            rig.text().contains("Preview needs more room")
        })
        .unwrap_or_else(|| panic!("some frame height leaves no room for the Preview"));
    rig.size.set(original);
    height
}

#[test]
fn a_wide_but_short_frame_reads_nothing_and_resizing_stops_and_resumes_the_reads() {
    let mut rig = two_agents();
    rig.tick();
    rig.shell.ui.select(Selection::Card(card("a")));
    let short = no_room_height(&mut rig);

    // Short from the start: no read at all.
    rig.size.set((WIDE.0, short));
    rig.nudge();
    rig.settle();
    assert_eq!(rig.reads(), Vec::<u64>::new(), "no room, no read");

    // Grown back: reading starts; shrunk while reading: it stops; grown again: it resumes.
    rig.size.set(WIDE);
    rig.nudge();
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);
    rig.at(500);
    rig.size.set((WIDE.0, short));
    rig.nudge();
    rig.settle();
    rig.at(1_000);
    rig.settle();
    assert_eq!(
        rig.reads(),
        vec![5],
        "a frame with no room reads nothing more"
    );
    rig.size.set(WIDE);
    rig.nudge();
    rig.settle();
    assert_eq!(rig.reads(), vec![5, 5], "room again: reading resumes");
}

#[test]
fn a_selection_change_never_reads_the_old_pane_again() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);

    rig.at(100);
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    let mark = rig.reads().len();
    for millis in [499, 500, 1_000, 1_500, 2_000] {
        rig.at(millis);
        rig.settle();
    }
    let after = reads_after(&rig, mark);
    assert!(
        !after.contains(&5),
        "the old pane is never read again: {after:?}"
    );
    assert_eq!(after.first(), Some(&6));
    let text = rig.text();
    assert!(text.contains("bravo last row"), "{text}");
    assert!(!text.contains("alpha"), "{text}");
}

#[test]
fn a_failed_read_shows_exactly_the_fixed_label_and_none_of_the_previous_rows() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();
    assert!(rig.text().contains("alpha last row"));

    rig.mux.fail_next_read_preview(MuxError::CommandFailed {
        argv: vec!["cli".to_owned(), "get-text".to_owned()],
        stderr: "2026-10-16T12:00:00Z ERROR wezterm > no such pane 5".to_owned(),
    });
    rig.at(500);
    rig.settle();
    let screen = rig.screen();
    // EDITED (Arc 17 slice 6): the detail pane is a box; its right border ends the line.
    assert!(
        screen.iter().any(|line| line
            .trim_end()
            .trim_end_matches('│')
            .trim_end()
            .ends_with("pane 5 not readable")),
        "{screen:#?}"
    );
    let text = rig.text();
    assert!(
        !text.contains("alpha"),
        "the previous rows are dropped: {text}"
    );
    for stderr in ["ERROR", "no such pane", "wezterm >"] {
        assert!(
            !text.contains(stderr),
            "the mux's own text is never shown: {text}"
        );
    }
}

#[test]
fn a_late_reading_for_the_old_target_is_dropped_on_arrival() {
    let mut rig = two_agents();
    rig.tick();
    rig.select("a");
    rig.settle();

    // The next read of `a` is held in the mux while the selection moves to `b`.
    let release = rig.mux.block_next_read_preview();
    rig.at(500);
    rig.poke();
    release.wait_until_started();
    rig.mux
        .set_preview(PaneId::new(5), "alpha LATE row\n".to_owned());
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    release.release();
    rig.settle();

    let text = rig.text();
    assert!(!text.contains("alpha LATE row"), "{text}");
    assert!(
        rig.reading()
            .is_none_or(|reading| reading.identity().pane == PaneId::new(6)),
        "the shell kept no reading of the old target: {:?}",
        rig.reading()
    );
}

// ---------------------------------------------------------------------------------------------
// The canaries (step0 F-12, R28): the engine's read and the preview's read never cross
// ---------------------------------------------------------------------------------------------

#[test]
fn only_the_preview_canary_is_drawn_and_neither_canary_leaves_its_surface() {
    const ENGINE: &str = "ENGINE-CANARY-7f3a";
    const PREVIEW: &str = "PREVIEW-CANARY-c41d";
    let mut rig = Rig::new(&[Agent::live("a", 5)]);
    rig.mux.set_screen(PaneId::new(5), format!("{ENGINE}\n"));
    rig.mux.set_preview(PaneId::new(5), format!("{PREVIEW}\n"));
    rig.tick();
    rig.select("a");
    rig.settle();
    rig.at(500);
    rig.tick();
    rig.settle();

    assert!(
        rig.mux.calls().iter().any(
            |call| matches!(call, MuxCall::ReadScreen { pane, .. } if *pane == PaneId::new(5))
        ),
        "the engine read the selected Card's pane: {:?}",
        rig.mux.calls()
    );
    assert!(rig.reads().contains(&5), "the preview read it too");

    let text = rig.text();
    assert!(
        text.contains(PREVIEW),
        "the preview canary is drawn: {text}"
    );
    assert!(
        !text.contains(ENGINE),
        "the engine canary is never drawn: {text}"
    );

    for found in &rig.shell.derived.cards {
        let words = format!("{:?} {}", found.reason, found.title);
        assert!(
            !words.contains(ENGINE) && !words.contains(PREVIEW),
            "{words}"
        );
    }
    let notices = format!(
        "{:?} {:?} {:?}",
        rig.shell.standing, rig.shell.notices, rig.shell.action_failures
    );
    assert!(
        !notices.contains(ENGINE) && !notices.contains(PREVIEW),
        "{notices}"
    );
    let state = std::fs::read_to_string(rig.shell.store.state_path()).unwrap_or_default();
    assert!(
        !state.contains(ENGINE) && !state.contains(PREVIEW),
        "{state}"
    );
}

#[test]
fn neither_canary_reaches_the_tick_trace() {
    const ENGINE: &str = "ENGINE-CANARY-trace";
    const PREVIEW: &str = "PREVIEW-CANARY-trace";
    let mut rig = Rig::new(&[Agent::live("a", 5)]);
    let trace_path = rig.clock.with_file_name("trace.jsonl");
    let writer = agentlemancer_system::tick_trace::TickTraceWriter::open(&trace_path, 64)
        .unwrap_or_else(|error| panic!("a trace file in the temp dir: {error:?}"));
    if let Some(runtime) = rig.shell.runtime.as_mut() {
        runtime.trace = Some(writer);
    }
    rig.mux.set_screen(PaneId::new(5), format!("{ENGINE}\n"));
    rig.mux.set_preview(PaneId::new(5), format!("{PREVIEW}\n"));
    rig.tick();
    rig.select("a");
    rig.settle();
    rig.at(500);
    rig.tick();
    rig.settle();
    assert!(rig.text().contains(PREVIEW));
    rig.shell.shutdown_runtime();
    let trace = std::fs::read_to_string(&trace_path).unwrap_or_default();
    assert!(!trace.is_empty(), "the trace recorded the ticks");
    assert!(
        !trace.contains(ENGINE) && !trace.contains(PREVIEW),
        "{trace}"
    );
}

// ---------------------------------------------------------------------------------------------
// (g) stale ticks (step0-r2 F-1, R30, R37): only a tick makes a pane fresh
// ---------------------------------------------------------------------------------------------

#[test]
fn a_selection_change_after_the_list_went_stale_reads_nothing_until_a_tick_verifies_again() {
    let mut rig = two_agents();
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick(); // accepted at t = 0, verifying both panes
    rig.settle();
    let mark = rig.reads().len();

    rig.at(3_000);
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    rig.settle();
    assert_eq!(reads_after(&rig, mark), Vec::<u64>::new());
    let text = rig.text();
    assert!(
        text.contains("preview stale · the list last refreshed 3s ago"),
        "{text}"
    );
    assert!(
        !text.contains("bravo") && !text.contains("alpha"),
        "no rows: {text}"
    );

    // Reopening a surface or resizing carries the same old permit.
    rig.at(3_200);
    rig.key(plain('I'));
    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    rig.settle();
    rig.at(3_300);
    rig.size.set((WIDE.0 + 10, WIDE.1));
    rig.nudge();
    rig.settle();
    assert_eq!(reads_after(&rig, mark), Vec::<u64>::new());

    // A tick accepted at t = 3500 verifies the pane again: reading resumes.
    rig.at(3_500);
    rig.tick();
    rig.settle();
    assert_eq!(reads_after(&rig, mark), vec![6]);
}

#[test]
fn the_same_selection_change_while_the_list_is_fresh_reads_at_once() {
    // The control of the case above: only the instant of the change differs.
    let mut rig = two_agents();
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick();
    rig.settle();
    let mark = rig.reads().len();
    rig.at(1_000);
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    rig.settle();
    assert_eq!(reads_after(&rig, mark), vec![6]);
}

// ---------------------------------------------------------------------------------------------
// (h) the production driver (step0-r2 F-6, R35): commands queued behind a blocked read
// ---------------------------------------------------------------------------------------------

/// A shell reading pane 5, its next read blocked in the mux at t = 500.
fn blocked_on_a(rig: &mut Rig) -> agentlemancer_core::ports::fakes::ReadRelease {
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick();
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);
    let release = rig.mux.block_next_read_preview();
    rig.at(500);
    rig.poke();
    release.wait_until_started();
    release
}

#[test]
fn a_stop_queued_behind_a_blocked_read_is_applied_before_any_further_read() {
    let mut rig = two_agents();
    let release = blocked_on_a(&mut rig);
    // Watch(A) again (a neutral wake: no send), Watch(A renewed) (an accepted tick), then Stop
    // (an overlay) — all queued while the read is held.
    rig.at(600);
    rig.nudge();
    rig.shell.request_async_pass(GatherCause::Tick, 1);
    let gathered = rig
        .wakes
        .recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|error| panic!("the worker delivers its gather: {error:?}"));
    rig.serve(gathered);
    rig.key(plain('I'));
    let held = rig.reads().len();
    release.release();
    for millis in [1_100, 1_600, 2_100] {
        rig.at(millis);
        rig.settle();
    }
    assert_eq!(
        rig.reads().len(),
        held,
        "no read of pane 5 starts after the release: {:?}",
        rig.reads()
    );
}

#[test]
fn a_new_target_queued_behind_a_blocked_read_is_read_next_and_no_sooner_than_the_deadline() {
    let mut rig = two_agents();
    let release = blocked_on_a(&mut rig);
    rig.at(700);
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    let held = rig.reads().len();
    release.release();
    rig.at(999);
    rig.settle();
    assert_eq!(rig.reads().len(), held, "nothing before A's start + 500 ms");
    rig.at(1_000);
    rig.settle();
    assert_eq!(reads_after(&rig, held), vec![6], "the next read is of B");
}

// ---------------------------------------------------------------------------------------------
// (i) a gone lane (R34): a send that fails
// ---------------------------------------------------------------------------------------------

#[test]
fn a_lane_whose_receiver_is_gone_reads_preview_stopped_never_the_last_rows() {
    let mux = Arc::new(FakeMux::new());
    let (keep_alive, kept) = mpsc::channel::<()>();
    let mut rig = Rig::with_lane(&[Agent::live("a", 5), Agent::live("b", 6)], &mux, |_, _| {
        // The lane drops its receiver at once but its thread lives on, so only a send can tell.
        PreviewLane::spawn_with(move |inputs| {
            drop(inputs);
            let _ = kept.recv();
        })
    });
    rig.tick();
    rig.select("a");
    let text = rig.text();
    assert!(
        text.contains("preview stopped — restart agentlemancer"),
        "{text}"
    );
    let notices = |rig: &Rig| {
        rig.shell
            .standing
            .iter()
            .filter(|notice| notice.summary == "preview stopped")
            .count()
    };
    assert_eq!(notices(&rig), 1);
    rig.at(500);
    rig.tick();
    let key = step_key(&rig, "a", "b");
    rig.key(key);
    assert_eq!(notices(&rig), 1, "said once");
    assert!(
        rig.text()
            .contains("preview stopped — restart agentlemancer")
    );
    drop(keep_alive);
}

// ---------------------------------------------------------------------------------------------
// step0-r4 (R40): every input path reaches the lane, gather held, every step before t = 2500
// ---------------------------------------------------------------------------------------------

#[test]
fn a_wheel_step_and_a_click_on_an_action_zone_reach_the_lane_in_their_own_wake() {
    let mut rig = two_agents();
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick(); // t = 0, the only tick
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);

    // A wheel step to B at t = 100: the shell sends Watch(B) in that wake.
    rig.at(100);
    let wheel = wheel(&rig, "a", "b");
    rig.serve(Wake::Mouse(wheel));
    assert_eq!(
        rig.shell.ui.selection(),
        Some(&Selection::Card(card("b"))),
        "the wheel moved the selection"
    );
    let sent = rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.sent.as_ref())
        .map(agentlemancer_core::preview::PreviewTarget::identity);
    assert_eq!(sent.map(|identity| identity.pane), Some(PaneId::new(6)));
    let mark = rig.reads().len();
    rig.at(500);
    rig.settle();
    assert_eq!(
        reads_after(&rig, mark),
        vec![6],
        "the next read names B, never A"
    );

    // A click on B's `I every fact` zone at t = 600: Stop in that wake, no read after it.
    rig.at(600);
    let screen = rig.screen();
    let (row, column) = screen
        .iter()
        .enumerate()
        .find_map(|(row, line)| {
            line.find("I every fact")
                .map(|byte| (row, line[..byte].chars().count()))
        })
        .unwrap_or_else(|| panic!("B's actions offer I: {screen:#?}"));
    rig.serve(Wake::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: u16::try_from(column).unwrap_or(u16::MAX),
        row: u16::try_from(row).unwrap_or(u16::MAX),
        modifiers: KeyModifiers::NONE,
    }));
    assert!(
        !matches!(rig.shell.ui.overlay(), agentlemancer_ui::Overlay::None),
        "the click opened the info overlay"
    );
    assert!(
        rig.shell
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.cockpit.sent.is_none()),
        "the shell sent Stop in the click's wake"
    );
    let mark = rig.reads().len();
    for millis in [1_100, 1_600, 2_100, 2_400] {
        rig.at(millis);
        rig.settle();
    }
    assert!(
        reads_after(&rig, mark).len() <= 1,
        "at most the one read already decided (R40): {:?}",
        reads_after(&rig, mark)
    );
    assert!(
        reads_after(&rig, mark).is_empty(),
        "with reads completing at once, none was in flight: {:?}",
        reads_after(&rig, mark)
    );
}

/// step0-r4's `gh` half (R40, slice 6), rewritten for Arc 17 R9 (ADR-0035: the visible worktree
/// rows are asked whatever is selected, so the ask no longer empties): a **wheel** step from a
/// worktree to an agent changes the shell's ask in that wake — `w`'s `PR:` line is no longer
/// drawn, so its branch no longer leads, and the rows are asked in list order — and a wheel step
/// back sends the earlier ask again. Asserted on the shell's sent ask and the stand-in's log,
/// never on time.
#[test]
fn a_wheel_step_from_a_worktree_to_an_agent_changes_the_gh_ask_in_its_own_wake_and_back() {
    use super::github_lane_tests::{GhRig, Setup, answer, ok, one_worktree};
    use agentlemancer_core::domain::ChamberId;

    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = GhRig::new(
        &estate,
        Setup {
            agents: vec![("s1", w.clone())],
            ..Setup::default()
        },
    );
    // This test pins the plain detail pane, whose agent subject draws no PR line (`ADR-0052`: the
    // immersive sheet does, see the twin below); plain is configured explicitly.
    rig.shell.ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
    rig.gh
        .answers("common", "project", &answer("common/project", &[(7, "a")]));
    rig.select_worktree(&w);
    rig.tick();
    rig.settle();
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    let asked = rig.sent();
    assert_eq!(
        rig.asked_branches(),
        ["a", "main"],
        "the drawn PR line first"
    );

    let step = |kind| MouseEvent {
        kind,
        column: 5,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    rig.serve(Wake::Mouse(step(MouseEventKind::ScrollDown)));
    assert_eq!(
        rig.shell.ui.selection(),
        Some(&Selection::Card(card("s1"))),
        "the wheel moved the selection to the worktree's agent"
    );
    assert_eq!(
        rig.asked_branches(),
        ["main", "a"],
        "the ask changed in the wheel's own wake: no PR line, the rows in list order"
    );
    // Past the TTL: the visible rows are still asked, and refreshed in one call.
    let later = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(later);
    rig.settle();
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[1].contains("=a ") || calls[1].ends_with("=a"),
        "{calls:?}"
    );
    assert!(calls[1].contains("=main"), "{calls:?}");

    rig.serve(Wake::Mouse(step(MouseEventKind::ScrollUp)));
    assert_eq!(
        rig.shell.ui.selection(),
        Some(&Selection::Chamber(ChamberId::new(w.clone())))
    );
    // The same branches, tips and epochs as before: no tick came in between.
    assert_eq!(rig.sent(), asked, "the earlier ask is sent again");
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 2, "nothing due: {:?}", rig.gh.calls());
}

/// The immersive twin of the wheel test (`ADR-0052`): the agent's character sheet draws its
/// worktree's `PR` facts, so that worktree stays the drawn PR line and the ask does not change
/// when the wheel moves the selection from the worktree to its agent.
#[test]
fn an_immersive_agent_sheet_keeps_its_worktrees_pr_line_first_in_the_gh_ask() {
    use super::github_lane_tests::{GhRig, Setup, answer, ok, one_worktree};

    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = GhRig::new(
        &estate,
        Setup {
            agents: vec![("s1", w.clone())],
            ..Setup::default()
        },
    );
    rig.gh
        .answers("common", "project", &answer("common/project", &[(7, "a")]));
    rig.select_worktree(&w);
    rig.tick();
    rig.settle();
    rig.run(3);
    assert_eq!(rig.asked_branches(), ["a", "main"]);

    rig.serve(Wake::Mouse(MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 5,
        row: 3,
        modifiers: KeyModifiers::NONE,
    }));
    assert_eq!(
        rig.shell.ui.selection(),
        Some(&Selection::Card(card("s1"))),
        "the wheel moved the selection to the worktree's agent"
    );
    assert_eq!(
        rig.asked_branches(),
        ["a", "main"],
        "the sheet draws the worktree's PR, so it is still asked first"
    );
}

/// The pane the shell last sent the preview lane to watch, `None` after a `Stop`.
fn watched(rig: &Rig) -> Option<u64> {
    rig.shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.sent.as_ref())
        .map(|target| target.identity().pane.as_u64())
}

/// [`two_agents`], with the Catalog the Finder opens over: `a` the newer of the two, so it is the
/// Finder's first row.
pub(super) fn finder_rig() -> Rig {
    let mut rig = two_agents();
    let listing = |session: &str, ago: i64| SessionListing {
        id: card(session),
        title: format!("agent {session}"),
        title_is_derived: false,
        folder: PathBuf::from(FOLDER),
        last_active: Some(Timestamp::new(crate::clock::now().as_millis() - ago)),
    };
    rig.shell.ports.adapters = vec![Box::new(
        StubAdapter::new(HarnessKind::ClaudeCode)
            .with_sessions(vec![listing("a", 60_000), listing("b", 120_000)]),
    )];
    rig
}

/// Whether the full-screen Finder's detail pane has room for the preview at `height`, the width
/// and everything else as the rig holds them.
fn finder_has_room(rig: &Rig, height: u16) -> bool {
    agentlemancer_ui::render::frame_at(&rig.shell.ui_view(), &rig.shell.ui, WIDE.0, height)
        .finder
        .and_then(|wide| wide.detail)
        .is_some_and(|detail| detail.preview.is_some())
}

/// The Finder's height-only stop and resume (`preview_lane_tests`: "in the cockpit and
/// in the Finder at ≥ 80; in each, only the frame height changes"), through the real shell and
/// lane, gather held after t = 0 and every step before t = 2500: the Finder open on `a` reads it;
/// shrunk to a height with no room, the shell sends `Stop` and no read starts; grown back, the
/// reads resume — width, selection, Card state, Catalog and ticks unchanged.
#[test]
fn the_finder_shrunk_to_no_room_stops_the_reads_and_grown_back_resumes_them() {
    let mut rig = finder_rig();
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick(); // t = 0, the only tick
    rig.settle();
    rig.at(100);
    rig.key(plain('f'));
    assert_eq!(watched(&rig), Some(5), "the Finder's detail watches a");
    let short = (10..WIDE.1)
        .rev()
        .find(|height| !finder_has_room(&rig, *height))
        .unwrap_or_else(|| panic!("some height leaves the Finder's pane no room"));
    assert!(finder_has_room(&rig, WIDE.1));

    rig.at(600);
    rig.settle();
    let reading = rig.reads().len();
    assert!(reading >= 2, "the Finder's pane is read: {:?}", rig.reads());

    // Shrunk: Stop in the resize's own wake, then no read at all.
    rig.size.set((WIDE.0, short));
    rig.nudge();
    assert_eq!(watched(&rig), None, "no room: Stop");
    assert!(
        rig.text().contains("Preview needs more room"),
        "{}",
        rig.text()
    );
    let mark = rig.reads().len();
    for millis in [1_100, 1_600] {
        rig.at(millis);
        rig.settle();
    }
    assert!(
        reads_after(&rig, mark).is_empty(),
        "a Finder with no room reads nothing: {:?}",
        reads_after(&rig, mark)
    );

    // Grown back at t = 2000: Watch(a) again and the next read names a.
    rig.at(2_000);
    rig.size.set(WIDE);
    rig.nudge();
    assert_eq!(watched(&rig), Some(5), "room again: Watch");
    rig.settle();
    assert_eq!(reads_after(&rig, mark), vec![5], "reading resumes");
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            agentlemancer_ui::Overlay::Finder { .. }
        ),
        "only the height changed"
    );
}

/// step0-r4's Finder and `ctrl-o` steps (R40, slice 7), gather held after t = 0 and every step
/// before t = 2500: the full-screen Finder's detail pane on a live agent is a drawn preview, so
/// the shell sends `Watch` for the row `↓` lands on in that key's own wake and the next read names
/// it; `ctrl-o` covers the pane with the info overlay, and the shell sends `Stop` in that wake and
/// nothing is read after it; `esc` returns to the same Finder, which watches its row again.
#[test]
fn the_finders_detail_and_ctrl_o_reach_the_lane_in_their_own_wake() {
    let mut rig = finder_rig();
    rig.shell.ui.select(Selection::Card(card("a")));
    rig.tick(); // t = 0, the only tick
    rig.settle();
    assert_eq!(rig.reads(), vec![5]);

    // `f` at t = 800: the full-screen Finder on its first row, `a`, draws `a`'s preview.
    rig.at(800);
    rig.key(plain('f'));
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            agentlemancer_ui::Overlay::Finder { .. }
        ),
        "{:?}",
        rig.shell.ui.overlay()
    );
    assert_eq!(watched(&rig), Some(5), "{}", rig.text());
    rig.settle();
    assert_eq!(rig.reads(), vec![5, 5], "the Finder's detail reads A");

    // `↓` to `b`: Watch(B) in that wake, and the next read names B, never A.
    rig.key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            agentlemancer_ui::Overlay::Finder { selected: Some(agentlemancer_ui::FinderPick::Session(id)), .. }
                if *id == card("b")
        ),
        "{:?}",
        rig.shell.ui.overlay()
    );
    assert_eq!(
        watched(&rig),
        Some(6),
        "the shell watches B in the key's own wake"
    );
    let mark = rig.reads().len();
    rig.at(1_300);
    rig.settle();
    assert_eq!(reads_after(&rig, mark), vec![6], "the next read names B");
    assert!(
        rig.text().contains("Preview · pane 6"),
        "the Finder's detail draws B's preview: {}",
        rig.text()
    );
    let finder = rig.shell.ui.overlay().clone();
    let opening = rig.shell.finder_opening;

    // `ctrl-o` at t = 1400: the overlay covers the pane, the shell sends Stop in that wake, and
    // no read starts after it.
    rig.at(1_400);
    rig.key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL));
    assert!(
        matches!(
            rig.shell.ui.overlay(),
            agentlemancer_ui::Overlay::Info { .. }
        ),
        "{:?}",
        rig.shell.ui.overlay()
    );
    assert_eq!(watched(&rig), None, "Stop in the ctrl-o's own wake");
    let mark = rig.reads().len();
    for millis in [1_900, 2_300] {
        rig.at(millis);
        rig.settle();
    }
    assert!(
        reads_after(&rig, mark).is_empty(),
        "with reads completing at once, none was in flight: {:?}",
        reads_after(&rig, mark)
    );

    // `esc` at t = 2400 returns to the same Finder, which watches B again.
    rig.at(2_400);
    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(rig.shell.ui.overlay(), &finder, "the exact Finder");
    assert_eq!(watched(&rig), Some(6));
    assert_eq!(
        rig.shell.finder_opening, opening,
        "a return to the Finder is not a new opening: no Catalog refresh"
    );
}

/// step0-r4's notice step (R40, slice 7): in the cockpit on B, a message that wraps the footer to
/// three lines in a frame where that leaves the preview fewer than four rows makes the shell send
/// `Stop` in that wake, and dismissing it (`esc`) sends `Watch(B)` again — only the footer
/// changes, gather held after t = 0, every step before t = 2500.
#[test]
fn a_message_that_takes_the_preview_rows_stops_the_reads_and_its_dismissal_resumes_them() {
    let mut rig = two_agents();
    rig.shell.ui.select(Selection::Card(card("b")));
    rig.tick(); // t = 0, the only tick
    rig.settle();
    assert_eq!(watched(&rig), Some(6));
    let message = agentlemancer_ui::ActionOutcome::Unavailable {
        action: "call".to_owned(),
        reason: "a reason long enough to wrap the footer to its three lines at this width, \
                 every word of it said, so the content above it is two lines shorter"
            .repeat(2),
    };
    let mut told = rig.shell.ui.clone();
    told.report(message.clone());
    let room = |ui: &agentlemancer_ui::UiState, height: u16| {
        agentlemancer_ui::render::frame_at(&rig.shell.ui_view(), ui, WIDE.0, height)
            .detail
            .is_some_and(|detail| detail.preview.is_some())
    };
    let height = (10..WIDE.1)
        .find(|height| room(&rig.shell.ui, *height) && !room(&told, *height))
        .unwrap_or_else(|| panic!("some height loses its preview rows to a 3-line footer"));
    rig.size.set((WIDE.0, height));
    rig.nudge();
    rig.settle();
    assert_eq!(
        watched(&rig),
        Some(6),
        "room at this height without the message"
    );

    rig.at(1_500);
    rig.shell.ui.report(message);
    rig.nudge();
    assert_eq!(watched(&rig), None, "Stop in the message's own wake");
    let mark = rig.reads().len();
    rig.at(1_700);
    rig.settle();
    assert!(
        reads_after(&rig, mark).is_empty(),
        "{:?}",
        reads_after(&rig, mark)
    );

    rig.at(1_800);
    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    assert_eq!(watched(&rig), Some(6), "dismissed: Watch(B) again");
}
