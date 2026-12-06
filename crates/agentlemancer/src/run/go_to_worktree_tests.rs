//! Going to a worktree end to end through `Shell::on_key` → `plan` → the fake mux, and the go-to
//! ranking fed through the shell/gather boundary (`ADR-0031`): `prepare_async_gather` posts a
//! request and `accept_async_gather` accepts a tick — never a direct `note_focus` call.

use super::archive_undo_tests::shell_over;
use super::{ElapsedSource, GatherWorker, Shell, TickRuntime};
use crate::gather::{self, ProductionGatherer};
use agentlemancer_core::domain::{
    Chamber, ChamberId, Crypt, CryptId, CryptKind, ListingProvenance, PaneId, TabId, TickId,
    Timestamp, TrackingState, TrackingStateParts, WindowId,
};
use agentlemancer_core::git_facts::{ChamberFacts, FolderPresence, GitAnswer, GitFailure};
use agentlemancer_core::plan::GoChoice;
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable, MuxCall};
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, FocusReading, PaneObservation, SHADOWREALM_WORKSPACE, SpawnProgram,
};
use agentlemancer_core::reconcile::{Derived, PortReach, TickSnapshot, TtyProcessReach};
use agentlemancer_core::tick_schedule::{
    ElapsedMillis, GatherCause, GatherEnvelope, GatherRequest, ProbeCosts, SampleReach,
    TickSchedule,
};
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_ui::{FlashTone, KeyCode, KeyEvent, KeyModifiers, Overlay, Selection};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use tempfile::TempDir;

/// The one plain-folder project every fixture adds; its single worktree row is itself.
const PLAIN: &str = "/w/plain";

fn temp_dir() -> TempDir {
    TempDir::new().unwrap_or_else(|error| panic!("a temp dir must be creatable: {error:?}"))
}

fn plain() -> ChamberId {
    ChamberId::new(PathBuf::from(PLAIN))
}

/// Tracking that adds the plain folder (and nothing else), so `reconcile` draws its row.
fn adding(added: bool) -> TrackingState {
    adding_paths(if added { &[PLAIN] } else { &[] })
}

/// Tracking that adds exactly `paths` as projects.
fn adding_paths(paths: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: paths
            .iter()
            .map(|path| CryptId::new(PathBuf::from(path)))
            .collect(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

/// A shell over a fresh temp dir whose mux is a fake the test keeps a handle on, with the
/// plain folder added and a gather runtime installed (its worker is never posted to: every
/// request is prepared and accepted by hand, so nothing runs in the background).
pub(super) fn shell(dir: &TempDir) -> (Shell, Arc<FakeMux>) {
    let mut shell = shell_over(dir, &[]);
    let mux = Arc::new(FakeMux::new());
    shell.ports.mux = Box::new(Arc::clone(&mux));
    shell.tracking = adding(true);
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
        elapsed: ElapsedSource::Controlled(PathBuf::from("/missing-elapsed")),
        trace: None,
        pending_keys: Vec::new(),
        observer: None,
        cockpit: super::Cockpit::default(),
    });
    (shell, mux)
}

fn pane(id: u64, tab: u64, cwd: Option<&str>, workspace: &str) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(tab),
        window: WindowId::new(1),
        workspace: workspace.to_owned(),
        cwd: cwd.map(PathBuf::from),
        tty: None,
        tab_title: Some("work".to_owned()),
        is_active: false,
        is_zoomed: false,
        pane_title: None,
    }
}

/// Two places of the plain folder: pane 7 first in (window, tab, pane) order, then pane 8.
fn two_places() -> Vec<PaneObservation> {
    vec![
        pane(7, 1, Some(PLAIN), DEFAULT_WORKSPACE),
        pane(8, 2, Some("/w/plain/src"), DEFAULT_WORKSPACE),
    ]
}

/// One tick's observation: `panes`, `focus`, and the plain folder known present.
fn snapshot(panes: Vec<PaneObservation>, focus: FocusReading, now: i64) -> TickSnapshot {
    TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(now),
        panes,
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
        focus,
        plain_folders: BTreeMap::from([(
            plain(),
            GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(1)),
        )]),
        crypts: Vec::new(),
    }
}

/// Posts one gather request through the shell's own preparation step.
fn request(shell: &mut Shell) -> GatherRequest {
    let request = shell
        .runtime
        .as_mut()
        .and_then(|runtime| runtime.schedule.request(GatherCause::Startup))
        .unwrap_or_else(|| panic!("the schedule grants a request"));
    let _input = shell.prepare_async_gather(request, ElapsedMillis::new(1));
    request
}

/// Accepts `request`'s envelope carrying `snapshot`.
fn accept(shell: &mut Shell, request: GatherRequest, snapshot: TickSnapshot) {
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

/// One whole tick: requested, then accepted with nothing in between.
fn tick(shell: &mut Shell, snapshot: TickSnapshot) {
    let posted = request(shell);
    accept(shell, posted, snapshot);
}

/// One whole tick over an empty world, for a test that only needs a snapshot accepted after
/// something it did to the shell.
pub(super) fn empty_tick(shell: &mut Shell) {
    tick(shell, snapshot(Vec::new(), FocusReading::NoClients, 1));
}

fn enter(shell: &mut Shell) {
    let _ = shell.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
}

/// Selects the plain folder's row and presses `enter` on it.
fn enter_on_plain(shell: &mut Shell) {
    shell.ui.select(Selection::Chamber(plain()));
    enter(shell);
}

fn picker_on(selected: u64) -> Overlay {
    Overlay::GoToPicker {
        chamber: plain(),
        selected: GoChoice::Place(PaneId::new(selected)),
    }
}

/// The mux calls that would change what the user sees: a spawn, an activation, a move.
fn effects(mux: &FakeMux) -> Vec<MuxCall> {
    mux.calls()
        .into_iter()
        .filter(|call| !matches!(call, MuxCall::ListPanes | MuxCall::ReadScreen { .. }))
        .collect()
}

fn new_tab_at(folder: &str) -> MuxCall {
    MuxCall::Spawn(agentlemancer_core::ports::SpawnSpec {
        cwd: PathBuf::from(folder),
        program: SpawnProgram::Default,
        placement: agentlemancer_core::domain::Placement::NewTab,
    })
}

#[test]
fn no_place_opens_a_new_tab_and_a_pane_without_a_cwd_is_no_place() {
    // An ssh pane reports no cwd: it is nobody's place, so the row has none and enter opens a
    // new tab at the folder running the default program.
    let dir = temp_dir();
    let (mut shell, mux) = shell(&dir);
    tick(
        &mut shell,
        snapshot(
            vec![
                pane(5, 1, None, DEFAULT_WORKSPACE),
                pane(6, 1, Some("/w/elsewhere"), DEFAULT_WORKSPACE),
            ],
            FocusReading::NoClients,
            1_000,
        ),
    );
    let Some((_, row)) = agentlemancer_ui::find_chamber(&shell.derived, &plain()) else {
        panic!("the added plain folder is drawn");
    };
    assert_eq!(row.places.len(), 0, "a pane with no cwd is no place");

    enter_on_plain(&mut shell);

    assert_eq!(effects(&mux), vec![new_tab_at(PLAIN)]);
    assert_eq!(shell.ui.overlay(), &Overlay::None);
}

#[test]
fn one_place_is_activated_and_a_parked_one_is_called() {
    for (workspace, parked) in [(DEFAULT_WORKSPACE, false), (SHADOWREALM_WORKSPACE, true)] {
        let dir = temp_dir();
        let (mut shell, mux) = shell(&dir);
        tick(
            &mut shell,
            snapshot(
                vec![pane(7, 1, Some(PLAIN), workspace)],
                FocusReading::NoClients,
                1_000,
            ),
        );

        enter_on_plain(&mut shell);

        let calls = effects(&mux);
        assert_eq!(calls.len(), 1, "parked: {parked}: {calls:?}");
        if parked {
            assert!(
                matches!(&calls[0], MuxCall::MovePane { pane, .. } if *pane == PaneId::new(7)),
                "a parked place is Called, never Jumped to: {calls:?}"
            );
        } else {
            assert!(
                matches!(&calls[0], MuxCall::Activate { pane, .. } if *pane == PaneId::new(7)),
                "{calls:?}"
            );
        }
    }
}

#[test]
fn two_places_open_the_picker_and_choosing_one_goes_there() {
    let dir = temp_dir();
    let (mut shell, mux) = shell(&dir);
    tick(
        &mut shell,
        snapshot(two_places(), FocusReading::NoClients, 1_000),
    );

    enter_on_plain(&mut shell);
    assert_eq!(shell.ui.overlay(), &picker_on(7), "tab order: nothing seen");
    assert!(effects(&mux).is_empty(), "opening the picker moves nothing");

    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
    enter(&mut shell);

    let calls = effects(&mux);
    assert!(
        matches!(calls.as_slice(), [MuxCall::Activate { pane, .. }] if *pane == PaneId::new(8)),
        "{calls:?}"
    );
}

#[test]
fn every_accepted_reading_ranks_by_arrival_and_a_vanished_pane_is_forgotten() {
    // `list-clients` is the only source of a focused pane (`ADR-0038`): each accepted tick's `Known`
    // reading takes the next number when it arrives, whatever the tick's own clock says. Pane 7 is first
    // in tab order, so 8 can only win by its number.
    let dir = temp_dir();
    let (mut shell, _mux) = shell(&dir);
    tick(
        &mut shell,
        snapshot(two_places(), FocusReading::NoClients, 5_000),
    );
    enter_on_plain(&mut shell);
    assert_eq!(shell.ui.overlay(), &picker_on(7), "tab order: nothing seen");
    shell.ui.close_overlay();

    tick(
        &mut shell,
        snapshot(two_places(), FocusReading::Known(PaneId::new(8)), 5_000),
    );
    enter_on_plain(&mut shell);
    assert_eq!(shell.ui.overlay(), &picker_on(8), "the reading ranks");
    shell.ui.close_overlay();

    tick(
        &mut shell,
        snapshot(two_places(), FocusReading::Known(PaneId::new(7)), 1_000),
    );
    enter_on_plain(&mut shell);
    assert_eq!(
        shell.ui.overlay(),
        &picker_on(7),
        "arrival decides, never the tick's own clock (it went back here)"
    );
    shell.ui.close_overlay();

    // A pane missing from the next tick's list is forgotten.
    tick(
        &mut shell,
        snapshot(
            vec![pane(7, 1, Some(PLAIN), DEFAULT_WORKSPACE)],
            FocusReading::NoClients,
            6_000,
        ),
    );
    assert_eq!(shell.ui.focus_seq(PaneId::new(8)), None);
    assert!(shell.ui.focus_seq(PaneId::new(7)).is_some());
}

#[test]
fn a_choice_from_an_older_frame_reaches_plan_and_nothing_spawns() {
    // r5 F-5 through the shell: the picker opens on one frame, the next observation no longer
    // draws the row while its folder still exists, and the held choice is refused.
    for choice in [KeyCode::Enter, KeyCode::Char('j')] {
        let dir = temp_dir();
        let (mut shell, mux) = shell(&dir);
        tick(
            &mut shell,
            snapshot(two_places(), FocusReading::NoClients, 1_000),
        );
        enter_on_plain(&mut shell);
        if choice == KeyCode::Char('j') {
            // Move to the create rows: `＋ new tab here`.
            for _ in 0..2 {
                let _ = shell.on_key(KeyEvent::new(choice, KeyModifiers::NONE));
            }
        }
        let held = shell.ui.overlay().clone();

        shell.tracking = adding(false);
        tick(
            &mut shell,
            snapshot(two_places(), FocusReading::NoClients, 2_000),
        );
        assert!(agentlemancer_ui::find_chamber(&shell.derived, &plain()).is_none());
        assert_eq!(
            shell.ui.overlay(),
            &held,
            "the picker still holds the choice"
        );
        enter(&mut shell);

        assert!(effects(&mux).is_empty(), "{held:?}: {:?}", mux.calls());
        assert_eq!(
            shell.ui.flash().map(|flash| flash.tone),
            Some(FlashTone::Refused),
            "{held:?}"
        );
    }
}

#[test]
fn a_held_choice_is_refused_while_another_drawn_row_now_holds_its_pane() {
    // Slice-6 review F-3 through the shell: `/w` is a second added folder, so while
    // `/w/plain` is drawn its panes are `/w/plain`'s places, and once `/w/plain` is no longer
    // drawn the same panes are `/w`'s. Every held choice — each place, a new tab, the
    // Portal — names the row that left, and is refused as `UnknownChamber` with no mux effect,
    // though a folder-present row holding the chosen pane is still on screen.
    const OUTER: &str = "/w";
    let both_present = |now| {
        let mut tick = snapshot(two_places(), FocusReading::NoClients, now);
        tick.plain_folders.insert(
            ChamberId::new(PathBuf::from(OUTER)),
            GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(1)),
        );
        tick
    };
    for steps in 0..4 {
        let dir = temp_dir();
        let (mut shell, mux) = shell(&dir);
        shell.tracking = adding_paths(&[PLAIN, OUTER]);
        tick(&mut shell, both_present(1_000));
        enter_on_plain(&mut shell);
        for _ in 0..steps {
            let _ = shell.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        }
        let held = shell.ui.overlay().clone();

        shell.tracking = adding_paths(&[OUTER]);
        tick(&mut shell, both_present(2_000));
        assert!(agentlemancer_ui::find_chamber(&shell.derived, &plain()).is_none());
        let Some((_, outer)) =
            agentlemancer_ui::find_chamber(&shell.derived, &ChamberId::new(PathBuf::from(OUTER)))
        else {
            panic!("the other folder stays drawn");
        };
        assert_eq!(
            outer
                .places
                .iter()
                .map(|place| place.pane.pane())
                .collect::<Vec<_>>(),
            vec![PaneId::new(7), PaneId::new(8)],
            "the surviving row now holds the chosen panes"
        );
        enter(&mut shell);

        assert_eq!(effects(&mux), Vec::new(), "{held:?}");
        let Some(flash) = shell.ui.flash() else {
            panic!("{held:?}: the refusal must say why");
        };
        assert_eq!(flash.tone, FlashTone::Refused, "{held:?}");
        assert_eq!(
            flash.text.full,
            agentlemancer_core::plan::RefusalReason::UnknownChamber { chamber: plain() }
                .full_in(shell.ui.words()),
            "{held:?}"
        );
    }
}

#[test]
fn enter_on_a_gathered_card_proven_row_with_no_place_opens_a_new_tab_there() {
    // r8 / slice-6 review F-5: the real estates — a failed first listing, and a retained
    // listing that predates the worktree — gathered from a sandboxed repository with a Raised
    // Card in the worktree and a matching or a non-matching hide glob. The gathered snapshot
    // is accepted by a shell; enter on the Card-proven row (folder Known Present, no pane
    // there) opens `WezTerm`'s default program in a new tab at that folder, writes nothing,
    // and no listing entry appears for the row.
    for gap in [false, true] {
        for matching in [true, false] {
            let label = format!("gap {gap}, matching glob {matching}");
            let mut checked = false;
            crate::worktree_gather_tests::a_card_proven_row_missing_from_every_listing(
                gap,
                matching,
                &mut |estate| {
                    checked = true;
                    enter_on_the_gathered_row(estate, &label);
                },
            );
            assert!(checked, "{label}: the estate reached its Raised phase");
        }
    }
}

/// F-5's per-estate half: accept the gathered snapshot, then enter on its Card-proven row.
fn enter_on_the_gathered_row(estate: &crate::worktree_gather_tests::RaisedEstate<'_>, label: &str) {
    let no_listing_entry = |snapshot: &TickSnapshot| {
        snapshot
            .crypts
            .iter()
            .filter(|crypt| crypt.root.as_path() == estate.repo)
            .flat_map(|crypt| crypt.listing.entries())
            .all(|entry| entry.path != estate.row)
    };
    assert!(no_listing_entry(estate.snapshot), "{label}");
    let dir = temp_dir();
    let (mut shell, mux) = shell(&dir);
    shell.tracking = estate.tracking.clone();
    let posted = request(&mut shell);
    accept(&mut shell, posted, estate.snapshot.clone());

    let id = ChamberId::new(estate.row.to_path_buf());
    let Some((_, drawn)) = agentlemancer_ui::find_chamber(&shell.derived, &id) else {
        panic!("{label}: the shell draws the gathered row");
    };
    assert_eq!(
        Some(drawn),
        agentlemancer_ui::find_chamber(estate.derived, &id).map(|(_, gathered)| gathered),
        "{label}: the shell's row is the gathered one"
    );
    assert_eq!(drawn.cards, vec![estate.agent.clone()], "{label}");
    assert!(drawn.places.is_empty(), "{label}: no pane is there");
    assert!(
        matches!(
            drawn.folder,
            GitAnswer::Known {
                value: FolderPresence::Present,
                ..
            }
        ),
        "{label}"
    );
    let tracking_before = shell.tracking.clone();
    let state_before = std::fs::read(shell.store.state_path()).ok();

    shell.ui.select(Selection::Chamber(id.clone()));
    enter(&mut shell);

    assert_eq!(
        effects(&mux),
        vec![MuxCall::Spawn(agentlemancer_core::ports::SpawnSpec {
            cwd: estate.row.to_path_buf(),
            program: SpawnProgram::Default,
            placement: agentlemancer_core::domain::Placement::NewTab,
        })],
        "{label}"
    );
    assert_eq!(shell.tracking, tracking_before, "{label}: nothing recorded");
    assert_eq!(
        std::fs::read(shell.store.state_path()).ok(),
        state_before,
        "{label}: nothing written"
    );
    assert_eq!(
        agentlemancer_ui::find_chamber(&shell.derived, &id).map(|(_, row)| &row.listing),
        Some(&ListingProvenance::Resolved),
        "{label}: still Card-proven"
    );
    assert!(no_listing_entry(estate.snapshot), "{label}");
}

#[test]
fn a_card_proven_hidden_row_with_its_folder_present_and_no_place_opens_a_new_tab() {
    // r8, the go-to half: the row a failed first listing leaves (Card-proven, marked hidden,
    // its listing facts Unknown) with the folder known present and no place. Enter opens a
    // new tab there; nothing is written and the row is not turned into a listing entry.
    let dir = temp_dir();
    let (mut shell, mux) = shell(&dir);
    let failed = || GitFailure {
        expected: "git worktree list to answer".to_owned(),
        found: "fatal: not a git repository".to_owned(),
        at: ElapsedMillis::new(1),
    };
    let path = "/w/repo-wt";
    let row = Chamber {
        id: ChamberId::new(PathBuf::from(path)),
        short: "repo-wt".to_owned(),
        title: "repo-wt".to_owned(),
        branch: None,
        main: false,
        tree: agentlemancer_core::domain::TreeKind::Working,
        folder: GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(1)),
        hidden: true,
        created: GitAnswer::NotAsked,
        head: GitAnswer::Unknown(failed()),
        locked: GitAnswer::Unknown(failed()),
        prunable: GitAnswer::Unknown(failed()),
        listing: ListingProvenance::Resolved,
        location: GitAnswer::NotAsked,
        upstream: GitAnswer::NotAsked,
        facts: ChamberFacts::not_asked(),
        cards: Vec::new(),
        places: Vec::new(),
    };
    shell.derived = Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from("/w/repo")),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: agentlemancer_core::domain::ListingState::Never { failed: failed() },
            },
            hidden: false,
            chambers: vec![row.clone()],
            cards: Vec::new(),
        }],
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    };
    let tracking_before = shell.tracking.clone();
    let state_before = std::fs::read(shell.store.state_path()).ok();

    shell.ui.select(Selection::Chamber(row.id.clone()));
    enter(&mut shell);

    assert_eq!(effects(&mux), vec![new_tab_at(path)]);
    assert_eq!(
        shell.tracking, tracking_before,
        "no project or row is recorded"
    );
    assert_eq!(std::fs::read(shell.store.state_path()).ok(), state_before);
    assert_eq!(
        agentlemancer_ui::find_chamber(&shell.derived, &row.id).map(|(_, found)| &found.listing),
        Some(&ListingProvenance::Resolved),
        "the row is still Card-proven, not a fabricated listing entry"
    );
}

/// bugfix-1 slice 2 (ADR-0039), **the shell seam**: the reordered JSONL of repro F, read
/// through the real `EventLog`, mapped by the production [`hook_event`](crate::harnesses::hook_event),
/// folded and reconciled on events alone. With the reporters' pids the sibling's end sorts
/// before the `ask` and the Card reads Waiting; without them line order stands and it reads
/// Busy. So the event log's and the core's tests cannot pass while this seam still builds
/// `DeliveryIndex::at(generation, line)`.
mod spawn_run_seam {
    use super::{FocusReading, TickSnapshot, Timestamp, pane, snapshot, temp_dir};
    use agentlemancer_core::domain::{
        CardId, CardState, HarnessKind, SessionId, SessionListing, TrackingState,
    };
    use agentlemancer_core::events_fold::FoldedEvents;
    use agentlemancer_core::ports::{
        DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, Pid, ProcessObservation,
        SessionSignal, SignalSource, TtyName,
    };
    use agentlemancer_event_log::EventLog;
    use std::path::PathBuf;

    const NOW: i64 = 1_000_000_000;
    const PANE: u64 = 7;
    const TTY: &str = "ttys007";
    const PID: u32 = 4_242;
    const SESSION: &str = "01a108c8-1111-4aaa-8bbb-cccccccccccc";
    const OPENCODE_SESSION: &str = "ses_ee0be05b1ffekr1Yd1QuX66Hnb";

    fn card_of(harness: HarnessKind) -> CardId {
        let session = match harness {
            HarnessKind::Omp => SESSION,
            HarnessKind::Opencode | HarnessKind::ClaudeCode => OPENCODE_SESSION,
        };
        CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        }
    }

    /// One omp line as the reporter writes it: `pid` only when given.
    fn line(kind: &str, tool: Option<&str>, at: i64, pid: Option<u32>) -> String {
        let tool = tool.map_or_else(String::new, |tool| format!(r#","tool":"{tool}""#));
        let pid = pid.map_or_else(String::new, |pid| format!(r#","pid":{pid}"#));
        format!(
            r#"{{"v":1,"program":"omp","session":"{SESSION}","kind":"{kind}","cwd":"{}","pane":{PANE},"at":{at}{tool}{pid}}}"#,
            super::PLAIN
        )
    }

    /// An omp, fd-proven, or an opencode, named by a fresh status file, on pane 7's tty,
    /// catalogued, with no pane title: its events are its only state signal (ADR-0028's
    /// events-only fallback).
    fn world(harness: HarnessKind) -> TickSnapshot {
        let id = card_of(harness);
        let mut card_pane = pane(PANE, 1, Some(super::PLAIN), DEFAULT_WORKSPACE);
        card_pane.tty = Some(TtyName::new(TTY.to_owned()));
        let mut tick = snapshot(vec![card_pane], FocusReading::NoClients, NOW);
        let (source, names_session) = match harness {
            HarnessKind::Omp => (SignalSource::OmpFd, Some(id.clone())),
            HarnessKind::Opencode | HarnessKind::ClaudeCode => (SignalSource::StatusFile, None),
        };
        tick.processes = vec![ProcessObservation {
            pid: Pid::new(PID),
            tty: Some(TtyName::new(TTY.to_owned())),
            command: harness.wire_name().to_owned(),
            args: harness.wire_name().to_owned(),
            harness: Some(harness),
            forwards_sessions: false,
            names_session,
        }];
        tick.programs = vec![HarnessObservation {
            harness,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: id.clone(),
                title: format!("{} session", harness.wire_name()),
                title_is_derived: false,
                folder: PathBuf::from(super::PLAIN),
                last_active: Some(Timestamp::new(NOW)),
            }],
            signals: vec![SessionSignal {
                session: id.session,
                source,
                observed_at: Some(Timestamp::new(NOW)),
                evidence: Evidence::Process { pid: Pid::new(PID) },
            }],
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }];
        tick
    }

    /// Repro F's file, read, mapped, folded and reconciled: the Card's state.
    fn state_from_file(pids: [Option<u32>; 3]) -> Option<CardState> {
        let text = [
            line("agent_start", None, NOW - 3_000, pids[0]),
            line("tool_execution_start", Some("ask"), NOW - 2_000, pids[1]),
            line("tool_execution_end", None, NOW - 2_000, pids[2]),
        ]
        .map(|line| format!("{line}\n"))
        .concat();
        state_of_text(HarnessKind::Omp, &text)
    }

    /// `text` written as `harness`'s event file for its Card, read through `EventLog`,
    /// mapped by the production `hook_event`, folded and reconciled on events alone.
    fn state_of_text(harness: HarnessKind, text: &str) -> Option<CardState> {
        let id = card_of(harness);
        let dir = temp_dir();
        let log = match EventLog::open(dir.path().join("events")) {
            Ok(log) => log,
            Err(error) => panic!("the event root must open: {error:?}"),
        };
        let path = log.event_file(harness.wire_name(), &id.session);
        if let Err(error) = std::fs::write(&path, text) {
            panic!("the event file must be writable: {error:?}");
        }
        let read = match log.read_all() {
            Ok(read) => read,
            Err(error) => panic!("the event file must be readable: {error:?}"),
        };
        assert_eq!(read.skipped, Vec::new());
        let mut folded = FoldedEvents::new();
        for delivered in &read.events {
            folded.absorb(crate::harnesses::hook_event(delivered));
        }
        let reconciled = agentlemancer_core::reconcile::reconcile(
            &world(harness),
            &folded,
            TrackingState::default(),
            &agentlemancer_core::rules::RuleSet::new(Vec::new()),
        );
        reconciled
            .derived
            .cards
            .iter()
            .find(|found| found.id == id)
            .map(|found| found.state)
    }

    #[test]
    fn a_siblings_end_appended_after_an_ask_reads_waiting_with_pids_and_busy_without() {
        // The `ask`'s reporter was forked after the sibling end's (4 102 > 4 101) but won
        // the race to the file.
        assert_eq!(
            state_from_file([Some(4_100), Some(4_102), Some(4_101)]),
            Some(CardState::Waiting),
            "the pids put the end before the ask"
        );
        assert_eq!(
            state_from_file([None, None, None]),
            Some(CardState::Busy),
            "without pids, line order stands: the honest fallback"
        );
    }

    /// The live inverted attach pair (bugfix-2 slice 2): the levelled attach appended
    /// first, with the higher pid when `pids`, then the level-less identity.
    fn opencode_attach_pair(pids: bool) -> String {
        let pid = |pid: u32| {
            if pids {
                format!(r#","pid":{pid}"#)
            } else {
                String::new()
            }
        };
        let attached = |level: &str, pid: String| {
            format!(
                r#"{{"v":1,"program":"opencode","session":"{OPENCODE_SESSION}","kind":"agentlemancer.session.attached","cwd":"{}","pane":{PANE},"at":{}{level}{pid}}}"#,
                super::PLAIN,
                NOW - 2_000
            ) + "\n"
        };
        attached(r#","level":"busy""#, pid(2_754_815)) + &attached("", pid(2_754_814))
    }

    #[test]
    fn an_inverted_opencode_attach_pair_reads_busy_with_pids_and_unknown_without() {
        assert_eq!(
            state_of_text(HarnessKind::Opencode, &opencode_attach_pair(true)),
            Some(CardState::Busy),
            "the pids put the identity before the level"
        );
        assert_eq!(
            state_of_text(HarnessKind::Opencode, &opencode_attach_pair(false)),
            Some(CardState::Unknown),
            "without pids, line order stands: the honest fallback"
        );
    }
}

/// The shell's selection and arrival-effect tests, in one world: a Claude Session on pane 7 (tab 1) whose unseen
/// turn end reads `Done`, pane 8 in tab 2, and — only when `listed` — pane 99 in tab 1.
mod selection_and_arrival_effects {
    use super::{FocusReading, PaneId, Timestamp, pane, plain, temp_dir};
    use super::{Shell, TickSnapshot, shell, snapshot, tick};
    use agentlemancer_core::domain::{CardId, CardState, HarnessKind, SessionId, SessionListing};
    use agentlemancer_core::events_fold::{DeliveryIndex, HookEvent, HookEventKind, HookHarness};
    use agentlemancer_core::ports::{
        DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, Pid, ProcessObservation,
        SessionSignal, SignalSource, TtyName,
    };
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    const NOW: i64 = 1_000_000_000;
    const CARD_PANE: u64 = 7;
    const OTHER_TAB_PANE: u64 = 8;
    const DUMMY: u64 = 99;
    const TTY: &str = "ttys007";
    const PID: u32 = 4_242;

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    fn hook(kind: &str, at: i64, position: u64) -> HookEvent {
        HookEvent {
            harness: HookHarness::Known(HarnessKind::ClaudeCode),
            session: card().session,
            kind: HookEventKind::from_wire(kind),
            cwd: PathBuf::from(super::PLAIN),
            pane: Some(PaneId::new(CARD_PANE)),
            at: Timestamp::new(at),
            position: DeliveryIndex::new(position),
            note: None,
            tool: None,
            aborted: false,
            level: None,
        }
    }

    /// One tick of the world: the Card alive on pane 7, pane 8 in tab 2, pane 99 in tab 1 only
    /// when `listed`, and `focus` as this tick's `list-clients` reading.
    fn world(listed: bool, focus: FocusReading, now: i64) -> TickSnapshot {
        let mut card_pane = pane(CARD_PANE, 1, Some(super::PLAIN), DEFAULT_WORKSPACE);
        card_pane.tty = Some(TtyName::new(TTY.to_owned()));
        let mut panes = vec![
            card_pane,
            pane(OTHER_TAB_PANE, 2, Some("/w/plain/src"), DEFAULT_WORKSPACE),
        ];
        if listed {
            panes.push(pane(DUMMY, 1, Some(super::PLAIN), DEFAULT_WORKSPACE));
        }
        let mut tick = snapshot(panes, focus, now);
        tick.processes = vec![ProcessObservation {
            pid: Pid::new(PID),
            tty: Some(TtyName::new(TTY.to_owned())),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: Some(HarnessKind::ClaudeCode),
            forwards_sessions: false,
            names_session: None,
        }];
        tick.programs = vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(now),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: card(),
                title: "fix the parser".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(super::PLAIN),
                last_active: Some(Timestamp::new(now)),
            }],
            signals: vec![SessionSignal {
                session: card().session,
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(now - 1_000)),
                evidence: Evidence::Process { pid: Pid::new(PID) },
            }],
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }];
        tick
    }

    fn state_of(shell: &Shell) -> Option<CardState> {
        shell
            .derived
            .cards
            .iter()
            .find(|found| found.id == card())
            .map(|found| found.state)
    }

    /// A shell whose Card reads `Done`: a turn ended after the (empty) backfill watermark and
    /// nobody has looked at it.
    fn shell_with_a_done_card(listed: bool) -> (tempfile::TempDir, Shell) {
        let dir = temp_dir();
        let (mut shell, _mux) = shell(&dir);
        shell.delivery_watermark = Some(BTreeMap::new());
        shell
            .folded
            .absorb(hook("UserPromptSubmit", NOW - 30_000, 1));
        shell.folded.absorb(hook("Stop", NOW - 5_000, 2));
        tick(&mut shell, world(listed, FocusReading::NoClients, NOW));
        assert_eq!(
            state_of(&shell),
            Some(CardState::Done),
            "the fixture's Card reads Done before the record (listed: {listed})"
        );
        assert!(
            agentlemancer_ui::find_chamber(&shell.derived, &plain()).is_some(),
            "the plain folder is drawn"
        );
        (dir, shell)
    }

    /// s3-rows F-2: installing a tick rebinds a selected agent to its new row before anything
    /// reads the selection — Done in Needs you, Busy in Working, Done again.
    #[test]
    fn a_tick_that_moves_the_selected_agent_to_another_row_keeps_it_selected() {
        use agentlemancer_ui::{Section, Selection};
        let (_dir, mut shell) = shell_with_a_done_card(false);
        shell
            .ui
            .select(Selection::Attention(card(), Section::NeedsYou));

        shell
            .folded
            .absorb(hook("UserPromptSubmit", NOW + 1_000, 3));
        tick(
            &mut shell,
            world(false, FocusReading::NoClients, NOW + 2_000),
        );
        assert_eq!(state_of(&shell), Some(CardState::Busy));
        assert_eq!(
            shell.ui.selection(),
            Some(&Selection::Attention(card(), Section::Working)),
            "the Busy agent's Working row is selected"
        );

        shell.folded.absorb(hook("Stop", NOW + 3_000, 4));
        tick(
            &mut shell,
            world(false, FocusReading::NoClients, NOW + 4_000),
        );
        assert_eq!(state_of(&shell), Some(CardState::Done));
        assert_eq!(
            shell.ui.selection(),
            Some(&Selection::Attention(card(), Section::NeedsYou)),
            "the Done agent's Needs you row is selected again"
        );
    }

    /// The fixture's Card (Done, on pane 7) under the immersive presentation with the motion
    /// gate open, so a started effect is observable through `effect_of`.
    fn immersive_shell_with_a_card() -> (tempfile::TempDir, Shell) {
        let (dir, mut shell) = shell_with_a_done_card(false);
        shell.ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
        shell.ui.set_animation(agentlemancer_ui::Animation::On);
        shell.ui.set_focus(agentlemancer_ui::PaneFocus::Focused);
        (dir, shell)
    }

    fn batch_of(
        outcomes: Vec<agentlemancer_ui::ActionOutcome>,
        degradations: Vec<agentlemancer_ui::Notice>,
        arrivals: Vec<crate::execute::SpawnArrival>,
    ) -> crate::execute::Batch {
        crate::execute::Batch {
            outcomes,
            portal: None,
            degradations,
            receipts: Vec::new(),
            arrivals,
            removal: None,
            force_offer: None,
        }
    }

    fn done_outcome() -> agentlemancer_ui::ActionOutcome {
        agentlemancer_ui::ActionOutcome::Done {
            summary: agentlemancer_ui::FooterMessage::same("done".to_owned()),
        }
    }

    #[test]
    fn only_a_clean_arrival_or_a_whole_slay_queues_an_effect() {
        use crate::run::{EffectIntent, EffectWatch};
        use agentlemancer_ui::ActionOutcome;
        let clean = crate::execute::SpawnArrival {
            pane: PaneId::new(9),
            clean: true,
        };
        let partial = crate::execute::SpawnArrival {
            pane: PaneId::new(10),
            clean: false,
        };
        let (_dir, mut shell) = immersive_shell_with_a_card();

        shell.queue_effects(
            Some(&EffectIntent::Summon),
            &batch_of(vec![done_outcome()], Vec::new(), vec![partial]),
        );
        assert!(
            shell.pending_effects.is_empty(),
            "a partial arrival (arrived, not activated, a failed title) pushes nothing"
        );
        shell.queue_effects(
            Some(&EffectIntent::Resurrect),
            &batch_of(vec![done_outcome()], Vec::new(), vec![clean, partial]),
        );
        assert_eq!(
            shell
                .pending_effects
                .iter()
                .map(|pending| (pending.kind, pending.watch.clone()))
                .collect::<Vec<_>>(),
            vec![(
                agentlemancer_ui::EffectKind::Resurrect,
                EffectWatch::Pane(PaneId::new(9))
            )],
            "exactly the clean newcomer, watched by its pane"
        );
        shell.pending_effects.clear();

        let notice = agentlemancer_ui::Notice::action_failed(
            "slay".to_owned(),
            "the process stayed".to_owned(),
        );
        let failed = ActionOutcome::Failed {
            action: "slay".to_owned(),
            detail: "no such process".to_owned(),
        };
        let unavailable = ActionOutcome::Unavailable {
            action: "slay".to_owned(),
            reason: "not alive".to_owned(),
        };
        for (outcomes, degradations, why) in [
            (vec![failed], Vec::new(), "a failed Slay"),
            (vec![unavailable], Vec::new(), "an unavailable Slay"),
            (
                vec![done_outcome()],
                vec![notice],
                "a Slay that says it is partial",
            ),
            (Vec::new(), Vec::new(), "no outcome at all"),
        ] {
            shell.queue_effects(
                Some(&EffectIntent::Slay(card())),
                &batch_of(outcomes, degradations, Vec::new()),
            );
            assert!(shell.pending_effects.is_empty(), "{why} earns no effect");
        }
        shell.queue_effects(
            Some(&EffectIntent::Slay(card())),
            &batch_of(vec![done_outcome()], Vec::new(), Vec::new()),
        );
        assert_eq!(
            shell
                .pending_effects
                .iter()
                .map(|pending| (pending.kind, pending.watch.clone()))
                .collect::<Vec<_>>(),
            vec![(
                agentlemancer_ui::EffectKind::Slay,
                EffectWatch::Dead(card())
            )],
            "a whole Slay waits to see its Card Dead"
        );
        shell.pending_effects.clear();
        shell.queue_effects(
            None,
            &batch_of(vec![done_outcome()], Vec::new(), vec![clean]),
        );
        assert!(
            shell.pending_effects.is_empty(),
            "an intent that cannot earn an effect queues none"
        );
    }

    #[test]
    fn a_pending_effect_older_than_its_wait_is_dropped_before_it_can_match_the_world() {
        use crate::run::{EFFECT_WAIT_MILLIS, EffectWatch, PendingEffect};
        for (age, starts) in [
            (0, true),
            (EFFECT_WAIT_MILLIS - 1, true),
            (EFFECT_WAIT_MILLIS, false),
            (EFFECT_WAIT_MILLIS + 45_000, false),
        ] {
            let (_dir, mut shell) = immersive_shell_with_a_card();
            let now = Timestamp::new(NOW + age);
            shell.ui.set_clock(now);
            shell.pending_effects.push(PendingEffect {
                kind: agentlemancer_ui::EffectKind::Summon,
                watch: EffectWatch::Pane(PaneId::new(CARD_PANE)),
                asked: Timestamp::new(NOW),
            });
            shell.resolve_effects(now);
            assert!(
                shell.pending_effects.is_empty(),
                "matched or expired, nothing stays pending (age {age})"
            );
            assert_eq!(
                shell.ui.effect_of(&card()).is_some(),
                starts,
                "the Card in the pane starts its effect only inside the wait (age {age})"
            );
        }
        // A watch that never matches stays pending until the wait ends, and no further.
        for (age, stays) in [(EFFECT_WAIT_MILLIS - 1, true), (EFFECT_WAIT_MILLIS, false)] {
            let (_dir, mut shell) = immersive_shell_with_a_card();
            shell.pending_effects.push(PendingEffect {
                kind: agentlemancer_ui::EffectKind::Slay,
                watch: EffectWatch::Dead(card()),
                asked: Timestamp::new(NOW),
            });
            shell.resolve_effects(Timestamp::new(NOW + age));
            assert_eq!(
                shell.pending_effects.len(),
                usize::from(stays),
                "a Card not Dead yet keeps the Slay waiting inside its wait only (age {age})"
            );
        }
        // An outcome that lands while the surface is closed (focus lost) draws nothing and
        // nothing waits to be replayed when focus returns.
        let (_dir, mut shell) = immersive_shell_with_a_card();
        shell.ui.set_focus(agentlemancer_ui::PaneFocus::Unfocused);
        let now = Timestamp::new(NOW);
        shell.ui.set_clock(now);
        shell.pending_effects.push(PendingEffect {
            kind: agentlemancer_ui::EffectKind::Summon,
            watch: EffectWatch::Pane(PaneId::new(CARD_PANE)),
            asked: now,
        });
        shell.resolve_effects(now);
        shell.ui.set_focus(agentlemancer_ui::PaneFocus::Focused);
        assert!(
            shell.pending_effects.is_empty(),
            "nothing waits to be replayed"
        );
        assert_eq!(
            shell.ui.effect_of(&card()),
            None,
            "an effect resolved while unfocused is never drawn afterwards"
        );
    }
}
