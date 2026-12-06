//! One snapshot installation for the worker and inline routes (`ADR-0024`): installed counts
//! after a touch, Portal notice stages, Finder openings, publication between keystrokes, and the
//! attendance reach wiring.

use super::e2e_probe::{InstalledState, SnapshotMarkers};
use super::{ElapsedSource, GatherWorker, Shell, TickRuntime};
use crate::gather::{self, ProductionGatherer};
use crate::sidecar::Portal;
use crate::test_doubles::StubAdapter;
use agentlemancer_core::domain::{
    CardId, HarnessKind, PaneId, SessionId, SessionListing, Standing, TabId, TickId, Timestamp,
    TrackingState, TrackingStateParts, VerifiedPane, WindowId,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::finder::FolderFacts;
use agentlemancer_core::lineage::LineageFacts;
use agentlemancer_core::plan::Intent;
use agentlemancer_core::ports::fakes::MuxCall;
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
use agentlemancer_core::ports::{
    Argv, DrawLimit, Evidence, HarnessAdapter, HarnessObservation, InstallPlan, IntegrationError,
    PaneObservation, Pid, ProcessObservation, RenameError, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{
    Derived, PortReach, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach,
};
use agentlemancer_core::screen::{NotProbed, ScreenProbe};
use agentlemancer_core::tick_schedule::{
    GatherCause, GatherEnvelope, ProbeCosts, SampleReach, TickSchedule,
};
use agentlemancer_event_log::{Cursor, EventLog, HookEventV1};
use agentlemancer_store::Store;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_ui::{
    CatalogView, FinderRequest, KeyCode, KeyEvent, KeyModifiers, Overlay, UiView,
    finder_body_height, visible_finder_cards,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use tempfile::TempDir;

#[derive(Debug)]
struct LineageFixtureAdapter {
    inner: StubAdapter,
    lineage: Vec<LineageFacts>,
}

impl HarnessAdapter for LineageFixtureAdapter {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn observe(&self, now: Timestamp) -> HarnessObservation {
        let mut observation = self.inner.observe(now);
        observation.lineage.clone_from(&self.lineage);
        observation
    }

    fn resume_argv(&self, session: &SessionId) -> Argv {
        self.inner.resume_argv(session)
    }

    fn summon_argv(&self, prompt: Option<&agentlemancer_core::ports::SummonPrompt>) -> Argv {
        self.inner.summon_argv(prompt)
    }

    fn session_in_argv(&self, args: &str) -> Option<SessionId> {
        self.inner.session_in_argv(args)
    }

    fn rename_session(&self, session: &SessionId, title: &str) -> Result<(), RenameError> {
        self.inner.rename_session(session, title)
    }

    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError> {
        self.inner.plan_integration_install()
    }

    fn apply_integration(&self, plan: &InstallPlan) -> Result<(), IntegrationError> {
        self.inner.apply_integration(plan)
    }

    fn uninstall_integration(&self) -> Result<(), IntegrationError> {
        self.inner.uninstall_integration()
    }
}

thread_local! {
    static INLINE_SNAPSHOT_CAPTURE: std::cell::RefCell<Option<TickSnapshot>> = const {
        std::cell::RefCell::new(None)
    };
    static INLINE_INPUT_CAPTURE: std::cell::RefCell<Option<InlineInstallationInputs>> = const {
        std::cell::RefCell::new(None)
    };
    static INSTALLATION_OBSERVATIONS: std::cell::RefCell<Vec<InstallationObservation>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

#[derive(Clone)]
struct InlineInstallationInputs {
    tracking: TrackingState,
    folded: FoldedEvents,
    cursor: Cursor,
    catalog: CatalogView,
    derived: Derived,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct InstallationObservation {
    route: InstallationRoute,
    first_reconciled_changed: bool,
    merged_reconciled_changed: bool,
    save_attempted: bool,
}

/// Identifies which real route reached the capture-only installation observation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InstallationRoute {
    /// The runtime-absent `pass` tail.
    Inline,
    /// The accepted runtime-present worker tail.
    Worker,
}

/// Captures only what the fallback already produced; the signature cannot alter installation.
pub(super) fn capture_snapshot(snapshot: TickSnapshot) {
    INLINE_SNAPSHOT_CAPTURE.with(|capture| capture.replace(Some(snapshot)));
}

/// Captures the fallback's post-preamble inputs; the signature cannot mutate or replace them.
pub(super) fn capture_installation_inputs(
    tracking: &TrackingState,
    folded: &FoldedEvents,
    cursor: &Cursor,
    catalog: &CatalogView,
    derived: &Derived,
) {
    INLINE_INPUT_CAPTURE.with(|capture| {
        capture.replace(Some(InlineInstallationInputs {
            tracking: tracking.clone(),
            folded: folded.clone(),
            cursor: cursor.clone(),
            catalog: catalog.clone(),
            derived: derived.clone(),
        }))
    });
}

/// Observes one installer reaching its save stage; the signature cannot alter any outcome.
pub(super) fn capture_installation_observation(
    route: InstallationRoute,
    first_reconciled_changed: bool,
    merged_reconciled_changed: bool,
    save_attempted: bool,
) {
    INSTALLATION_OBSERVATIONS.with(|observations| {
        observations.borrow_mut().push(InstallationObservation {
            route,
            first_reconciled_changed,
            merged_reconciled_changed,
            save_attempted,
        });
    });
}

fn fixture_processes() -> FakeProcessTable {
    let processes = FakeProcessTable::new();
    processes.set_tty(
        TtyName::new("ttys007".to_owned()),
        vec![ProcessObservation {
            pid: Pid::new(700),
            tty: Some(TtyName::new("ttys007".to_owned())),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: Some(HarnessKind::ClaudeCode),
            forwards_sessions: false,
            names_session: None,
        }],
    );
    processes
}

fn fixture_adapter(folder: &Path, card: CardId) -> LineageFixtureAdapter {
    let inner = StubAdapter::new(HarnessKind::ClaudeCode)
        .with_sessions(vec![
            SessionListing {
                id: card.clone(),
                title: "snapshot route".to_owned(),
                title_is_derived: false,
                folder: folder.to_path_buf(),
                last_active: None,
            },
            SessionListing {
                id: CardId {
                    harness: HarnessKind::ClaudeCode,
                    session: SessionId::new("catalog-shared".to_owned()),
                },
                title: "snapshot catalog".to_owned(),
                title_is_derived: false,
                folder: folder.to_path_buf(),
                last_active: None,
            },
        ])
        .with_signals(vec![SessionSignal {
            session: SessionId::new("snapshot-route".to_owned()),
            source: SignalSource::StatusFile,
            observed_at: Some(crate::clock::now()),
            evidence: Evidence::Process { pid: Pid::new(700) },
        }]);
    LineageFixtureAdapter {
        inner,
        lineage: vec![LineageFacts {
            id: card,
            candidates: Vec::new(),
            rooted_here: true,
        }],
    }
}

fn shell_over(dir: &TempDir, folder: &Path) -> (Shell, Arc<FakeMux>) {
    let data_dir = dir.path().to_path_buf();
    let store = Store::open(data_dir.clone())
        .unwrap_or_else(|error| panic!("opening fixture store: {error:?}"));
    let log = EventLog::open(store.events_root())
        .unwrap_or_else(|error| panic!("opening fixture event log: {error:?}"));
    let mux = Arc::new(FakeMux::new());
    mux.set_panes(vec![PaneObservation {
        is_active: true,
        pane: PaneId::new(7),
        tab: TabId::new(2),
        window: WindowId::new(3),
        workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
        cwd: Some(folder.to_path_buf()),
        tty: Some(TtyName::new("ttys007".to_owned())),
        tab_title: Some("accepted evidence".to_owned()),
        pane_title: None,
        is_zoomed: false,
    }]);
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("snapshot-route".to_owned()),
    };
    let processes = fixture_processes();
    let adapter = fixture_adapter(folder, card.clone());
    let (repos, worktrees) = crate::test_doubles::fixture_probes(dir.path());
    let shell = Shell {
        tracking: TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([card]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        }),
        ..Shell::for_test(crate::run::TestParts {
            ports: gather::Ports {
                mux: Box::new(Arc::clone(&mux)),
                processes: Box::new(processes),
                adapters: vec![Box::new(adapter)],
                repos,
                worktrees,
                ..crate::run::TestParts::quiet_ports(&data_dir)
            },
            store,
            log,
            data_dir,
        })
    };
    (shell, mux)
}

fn route_tick(
    inline: &mut Shell,
    worker: &mut Shell,
) -> (TickSnapshot, [InstallationObservation; 2]) {
    INSTALLATION_OBSERVATIONS.with(|observations| observations.borrow_mut().clear());
    inline.pass();
    let inputs = INLINE_INPUT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("the actual fallback route must capture installation inputs"));
    assert_eq!(
        worker.tracking, inputs.tracking,
        "equal authoritative tracking at installation"
    );
    assert_eq!(
        worker.folded, inputs.folded,
        "equal folded event input after the inline preamble"
    );
    assert_eq!(
        worker.cursor == Cursor::default(),
        inputs.cursor == Cursor::default(),
        "the routes carry equivalent event-cursor coverage from their independent logs"
    );
    assert_eq!(
        worker.catalog.enrichment, inputs.catalog.enrichment,
        "equal Catalog enrichment at installation"
    );
    assert_eq!(
        worker.derived, inputs.derived,
        "equal pre-install Derived input"
    );
    let request = FinderRequest {
        query: "",
        scope: None,
        sort: worker.ui.finder_sort(),
    };
    assert_eq!(
        worker.catalog.finder_cards(&request, &worker.derived),
        inputs.catalog.finder_cards(&request, &inputs.derived),
        "equal Catalog rows and standing at installation; independent refresh timestamps are not installed state"
    );
    let snapshot = INLINE_SNAPSHOT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("the actual runtime-absent route must capture its snapshot"));
    accept(worker, snapshot.clone(), None, inline.screen_cursor.clone());
    let observations = INSTALLATION_OBSERVATIONS.with(|captured| {
            std::mem::take(&mut *captured.borrow_mut())
                .try_into()
                .unwrap_or_else(|observations: Vec<InstallationObservation>| {
                    panic!(
                        "the two actual routes must perform exactly one installation each, got {observations:?}"
                    )
                })
        });
    (snapshot, observations)
}

fn open_finder_and_publish(shell: &mut Shell) {
    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert!(matches!(shell.ui.overlay(), Overlay::Finder { .. }));
    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE));
}

fn finder_cards(shell: &Shell, query: &str) -> Vec<agentlemancer_ui::FinderCard> {
    shell.catalog.finder_cards(
        &FinderRequest {
            query,
            scope: None,
            sort: shell.ui.finder_sort(),
        },
        &shell.derived,
    )
}

fn rendered_finder_ids(shell: &Shell, query: &str) -> Vec<CardId> {
    let cards = finder_cards(shell, query);
    let view = shell.ui_view();
    let height = finder_body_height(&view, &shell.ui, 80, 24);
    let items: Vec<agentlemancer_ui::FinderItem> = cards
        .into_iter()
        .map(agentlemancer_ui::FinderItem::Session)
        .collect();
    visible_finder_cards(&items, None, height)
        .into_iter()
        .filter_map(|item| item.pick().session().cloned())
        .collect()
}

fn action_calls(mux: &FakeMux) -> Vec<MuxCall> {
    mux.calls()
        .into_iter()
        .filter(|call| !matches!(call, MuxCall::ListPanes | MuxCall::ReadScreen { .. }))
        .collect()
}

fn screen_reads(mux: &FakeMux) -> usize {
    mux.calls()
        .iter()
        .filter(|call| matches!(call, MuxCall::ReadScreen { .. }))
        .count()
}

fn seed_folded_event(shell: &mut Shell, folder: &Path) {
    shell
        .log
        .append(&HookEventV1 {
            v: HookEventV1::VERSION,
            program: "claude-code".to_owned(),
            session: SessionId::new("snapshot-route".to_owned()),
            kind: "PostToolUse".to_owned(),
            cwd: folder.to_path_buf(),
            pane: Some(PaneId::new(7)),
            at: Timestamp::new(1_700_000_000_000),
            note: None,
            tool: Some("Bash".to_owned()),
            aborted: None,
            level: None,
            pid: None,
            tool_use_id: None,
            duration_ms: None,
            agent_id: None,
        })
        .unwrap_or_else(|error| panic!("append fixture event: {error:?}"));
    shell.backfill();
}

fn initialize_repo(folder: &Path) {
    std::fs::create_dir(folder).unwrap_or_else(|error| panic!("fixture folder: {error:?}"));
    // A cleared environment bound to the fixture's parent folder (slice7-r6 F-2).
    let home = folder.parent().unwrap_or(folder);
    let status = crate::test_doubles::fixture_git(home)
        .args(["init", "--quiet"])
        .arg(folder)
        .status()
        .unwrap_or_else(|error| panic!("run fixture git: {error:?}"));
    assert!(status.success(), "fixture repository must initialize");
}

fn exercise_touch(inline: &mut Shell, worker: &mut Shell, inline_mux: &FakeMux, folder: &Path) {
    let inactive_target = PaneObservation {
        is_active: false,
        pane: PaneId::new(8),
        tab: TabId::new(2),
        window: WindowId::new(3),
        workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
        cwd: None,
        tty: None,
        tab_title: Some("touch target".to_owned()),
        pane_title: None,
        is_zoomed: false,
    };
    inline.panes.push(inactive_target.clone());
    worker.panes.push(inactive_target);
    let card = inline.derived.cards[0].id.clone();
    inline.ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card.clone()),
        "snapshot route",
        &inline.panes,
    );
    worker.ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card),
        "snapshot route",
        &worker.panes,
    );
    let mut touched = inline.panes.clone();
    for pane in &mut touched {
        pane.is_active = pane.pane == PaneId::new(8);
    }
    assert_eq!(
        agentlemancer_ui::touched_pane(
            inline
                .ui
                .armed()
                .unwrap_or_else(|| panic!("fixture is armed")),
            &UiView {
                derived: &inline.derived,
                tracking: &inline.tracking,
                catalog: &inline.catalog,
                notices: &inline.notices,
                panes: &touched,
                own_pane: inline.own_pane,
                occupants: &inline.occupants,
                since: &inline.since,
                now: None,
                cockpit: &agentlemancer_ui::CockpitFacts::EMPTY,
            },
        ),
        Some(PaneId::new(8)),
        "fixture supplies an inactive-to-active touch in {}",
        folder.display()
    );
    inline_mux.set_panes(touched);
    let (touched_snapshot, observations) = route_tick(inline, worker);
    assert_eq!(
        observations,
        [
            InstallationObservation {
                route: InstallationRoute::Inline,
                first_reconciled_changed: false,
                merged_reconciled_changed: false,
                save_attempted: false,
            },
            InstallationObservation {
                route: InstallationRoute::Worker,
                first_reconciled_changed: false,
                merged_reconciled_changed: false,
                save_attempted: false,
            },
        ],
        "an unchanged touch tick installs once per route and reaches, but does not attempt, the save stage"
    );
    assert!(
        touched_snapshot
            .panes
            .iter()
            .any(|pane| pane.pane == PaneId::new(8) && pane.is_active),
        "the accepted snapshot carries the focus transition"
    );
}

fn install_runtime(shell: &mut Shell) {
    let (repos, worktrees) = crate::test_doubles::fixture_probes(&shell.data_dir);
    let ports = gather::Ports {
        mux: Box::new(FakeMux::new()),
        processes: Box::new(FakeProcessTable::new()),
        adapters: Vec::new(),
        repos,
        fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
            "/nonexistent",
        )),
        omp_agent_dir: None,
        worktrees,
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
}

fn accept(
    shell: &mut Shell,
    snapshot: TickSnapshot,
    draw_limit: Option<DrawLimit>,
    screen_cursor: Option<CardId>,
) {
    accept_with_finder(shell, snapshot, None, draw_limit, screen_cursor);
}

fn accept_with_finder(
    shell: &mut Shell,
    snapshot: TickSnapshot,
    finder: Option<gather::FinderEnrichment>,
    draw_limit: Option<DrawLimit>,
    screen_cursor: Option<CardId>,
) {
    let request = shell
        .runtime
        .as_mut()
        .and_then(|runtime| runtime.schedule.request(GatherCause::Startup))
        .unwrap_or_else(|| panic!("runtime route must schedule one accepted request"));
    shell.accept_async_gather(GatherEnvelope {
        request,
        snapshot: gather::Gathered {
            snapshot,
            finder,
            draw_limit,
            costs: ProbeCosts::default(),
            // A new named field of `Gathered` (criterion 26's trace naming); the neutral value.
            list_clients_ms: 0,
            screen_cursor,
            worktree_costs: crate::gather::WorktreeCosts::default(),
        },
    });
}

fn empty_snapshot() -> TickSnapshot {
    TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(1),
        panes: Vec::new(),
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
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    }
}

fn normalize_owned_path(text: &str, root: &Path) -> String {
    text.replace(&root.display().to_string(), "<fixture-root>")
}

fn normalized_notices(
    notices: &[agentlemancer_ui::Notice],
    root: &Path,
) -> Vec<agentlemancer_ui::Notice> {
    notices
        .iter()
        .cloned()
        .map(|mut notice| {
            notice.detail = normalize_owned_path(&notice.detail, root);
            notice
        })
        .collect()
}

fn sidecar_bytes(path: &Path) -> Option<Vec<u8>> {
    if path.exists() {
        Some(
            std::fs::read(path)
                .unwrap_or_else(|error| panic!("read sidecar {}: {error:?}", path.display())),
        )
    } else {
        None
    }
}

fn assert_shared_installation_effects(
    inline: &Shell,
    worker: &Shell,
    inline_mux: &FakeMux,
    worker_mux: &FakeMux,
) {
    assert_eq!(worker.panes, inline.panes);
    assert_eq!(worker.processes, inline.processes);
    assert_eq!(worker.lineage, inline.lineage);
    assert_eq!(worker.tracking, inline.tracking);
    assert_eq!(worker.derived, inline.derived);
    assert_eq!(worker.catalog, inline.catalog);
    assert_eq!(worker.ui, inline.ui);
    assert_eq!(worker.occupants, inline.occupants);
    assert_eq!(worker.chamber_of, inline.chamber_of);
    assert_eq!(worker.screen_cursor, inline.screen_cursor);
    assert_eq!(worker.draw_limit, inline.draw_limit);
    assert_eq!(worker.dropped_notices, inline.dropped_notices);
    assert_eq!(worker.hints, inline.hints);
    assert_eq!(worker.tracking_unsaved, inline.tracking_unsaved);
    assert_eq!(worker.portal, inline.portal);
    assert_eq!(
        worker
            .portal_error
            .as_deref()
            .map(|error| normalize_owned_path(error, &worker.data_dir)),
        inline
            .portal_error
            .as_deref()
            .map(|error| normalize_owned_path(error, &inline.data_dir))
    );
    assert_eq!(
        normalized_notices(&worker.standing, &worker.data_dir),
        normalized_notices(&inline.standing, &inline.data_dir)
    );
    assert_eq!(
        normalized_notices(&worker.action_failures, &worker.data_dir),
        normalized_notices(&inline.action_failures, &inline.data_dir)
    );
    assert_eq!(
        normalized_notices(&worker.notices.items, &worker.data_dir),
        normalized_notices(&inline.notices.items, &inline.data_dir)
    );
    assert_eq!(action_calls(worker_mux), action_calls(inline_mux));
    assert_eq!(
        sidecar_bytes(&crate::sidecar::hints_path_in(&worker.data_dir)),
        sidecar_bytes(&crate::sidecar::hints_path_in(&inline.data_dir))
    );
    assert_eq!(
        sidecar_bytes(&crate::sidecar::portal_path_in(&worker.data_dir)),
        sidecar_bytes(&crate::sidecar::portal_path_in(&inline.data_dir))
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One exhaustive equal-route state and effect comparison."
)]
fn accepted_routes_agree() {
    let inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = inline_dir.path().join("plain-folder");
    initialize_repo(&folder);
    let (mut inline, inline_mux) = shell_over(&inline_dir, &folder);
    let (mut worker, worker_mux) = shell_over(&worker_dir, &folder);
    install_runtime(&mut worker);
    seed_folded_event(&mut inline, &folder);
    seed_folded_event(&mut worker, &folder);
    assert_ne!(
        inline.cursor,
        Cursor::default(),
        "inline fixture event input is nonempty"
    );
    assert_ne!(
        worker.cursor,
        Cursor::default(),
        "worker fixture event input is nonempty"
    );
    assert!(inline.runtime.is_none());
    assert!(worker.runtime.is_some());

    assert_eq!(
        worker.tracking, inline.tracking,
        "equal pre-install tracking"
    );
    assert_eq!(worker.catalog, inline.catalog, "equal pre-install Catalog");
    inline.ui.await_first_snapshot();
    worker.ui.await_first_snapshot();
    assert!(inline.ui.waiting_for_first_snapshot());
    assert!(worker.ui.waiting_for_first_snapshot());
    let (installed_snapshot, changed_observations) = route_tick(&mut inline, &mut worker);
    assert_eq!(
        changed_observations,
        [
            InstallationObservation {
                route: InstallationRoute::Inline,
                first_reconciled_changed: true,
                merged_reconciled_changed: true,
                save_attempted: true,
            },
            InstallationObservation {
                route: InstallationRoute::Worker,
                first_reconciled_changed: true,
                merged_reconciled_changed: true,
                save_attempted: true,
            },
        ],
        "both actual routes preserve first/merged change and perform exactly one changed save-stage attempt"
    );
    assert_ne!(
        installed_snapshot.lineage,
        agentlemancer_core::lineage::LineageResolution::default(),
        "accepted evidence carries non-default lineage"
    );

    assert!(
        !inline.processes.is_empty(),
        "fixture carries process evidence"
    );
    assert!(
        !inline.derived.cards.is_empty(),
        "fixture carries a real Card"
    );
    assert!(
        !inline.derived.crypts.is_empty(),
        "fixture resolves a real Crypt"
    );

    exercise_touch(&mut inline, &mut worker, &inline_mux, &folder);

    assert_shared_installation_effects(&inline, &worker, &inline_mux, &worker_mux);
    assert_eq!(inline.lineage, installed_snapshot.lineage);
    assert!(
        screen_reads(&inline_mux) > 0,
        "the fallback route performs its planned UI screen probes"
    );
    assert_eq!(
        screen_reads(&worker_mux),
        0,
        "the accepted worker route must not perform a second UI screen probe"
    );
    let armed = inline
        .ui
        .armed()
        .unwrap_or_else(|| panic!("a refused cast remains armed"));
    assert!(
        !armed.was_inactive(PaneId::new(8)),
        "final touch handling consumes this tick's transition as the next baseline"
    );
    let worker_saved = worker
        .store
        .load()
        .unwrap_or_else(|error| panic!("worker store must load: {error:?}"));
    let inline_saved = inline
        .store
        .load()
        .unwrap_or_else(|error| panic!("inline store must load: {error:?}"));
    assert_eq!(worker_saved, inline_saved);
    assert!(inline.store.state_path().is_file(), "changed install saves");
    assert!(
        worker.store.state_path().is_file(),
        "worker changed install saves"
    );
    std::fs::remove_file(inline.store.state_path())
        .unwrap_or_else(|error| panic!("remove inline state: {error:?}"));
    std::fs::remove_file(worker.store.state_path())
        .unwrap_or_else(|error| panic!("remove worker state: {error:?}"));
    let (_, unchanged_observations) = route_tick(&mut inline, &mut worker);
    assert!(
        unchanged_observations
            .iter()
            .all(|observation| !observation.first_reconciled_changed
                && !observation.merged_reconciled_changed
                && !observation.save_attempted),
        "unchanged accepted installations still occur once but do not attempt a save"
    );
    assert!(
        !inline.store.state_path().exists(),
        "unchanged inline install does not save"
    );
    assert!(
        !worker.store.state_path().exists(),
        "unchanged worker install does not save"
    );
    assert!(!worker.ui.waiting_for_first_snapshot());
    assert!(!inline.ui.waiting_for_first_snapshot());
}

#[test]
fn accepted_routes_report_equivalent_save_failures() {
    let inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = inline_dir.path().join("folder");
    let (mut inline, inline_mux) = shell_over(&inline_dir, &folder);
    let (mut worker, worker_mux) = shell_over(&worker_dir, &folder);
    install_runtime(&mut worker);
    for shell in [&inline, &worker] {
        std::fs::create_dir(shell.store.state_path())
            .unwrap_or_else(|error| panic!("block fixture state path: {error:?}"));
    }

    let (_, observations) = route_tick(&mut inline, &mut worker);
    assert_eq!(observations.len(), 2, "one installation per actual route");
    assert!(
        observations.iter().all(|observation| {
            observation.first_reconciled_changed
                && observation.merged_reconciled_changed
                && observation.save_attempted
        }),
        "both changed routes reach and attempt the save stage even when persistence fails"
    );

    for (route, shell) in [("runtime absent", &inline), ("runtime present", &worker)] {
        let failures: Vec<_> = shell
            .standing
            .iter()
            .filter(|notice| notice.summary == "tracking not saved")
            .collect();
        assert_eq!(failures.len(), 1, "{route}: exactly one save attempt fails");
        assert_eq!(failures[0].scope, agentlemancer_ui::NoticeScope::Store);
        assert!(
            failures[0]
                .detail
                .contains(&shell.store.state_path().display().to_string()),
            "{route}: failure names its owned state path"
        );
    }
    assert_shared_installation_effects(&inline, &worker, &inline_mux, &worker_mux);
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One cohesive DL field, notice, draw, and hit-test inventory."
)]
fn draw_limit_effects() {
    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = worker_dir.path().join("folder");
    let (mut worker, _worker_mux) = shell_over(&worker_dir, &folder);
    let (mut inline, _inline_mux) = shell_over(&inline_dir, &folder);
    install_runtime(&mut worker);
    let limit = DrawLimit {
        columns: 40,
        reported: 100,
        neighbour: PaneId::new(8),
        neighbour_left: 41,
    };
    accept(&mut worker, empty_snapshot(), Some(limit), None);
    accept(&mut worker, empty_snapshot(), Some(limit), None);
    assert_eq!(
        worker.draw_limit,
        Some(limit),
        "DL is the worker-owned field"
    );
    assert_eq!(
        worker.draw_columns(100),
        40,
        "DL controls draw and hit-test width"
    );
    assert_eq!(
        worker.standing,
        vec![super::drawing_clamped(&limit)],
        "DL records exactly the engagement notice once and in order"
    );
    assert_eq!(worker.dropped_notices, 0);
    accept(&mut worker, empty_snapshot(), None, None);
    assert_eq!(
        worker.draw_columns(100),
        100,
        "lifting DL restores terminal width silently"
    );
    accept(
        &mut worker,
        empty_snapshot(),
        Some(DrawLimit {
            columns: 50,
            ..limit
        }),
        None,
    );
    let changed = DrawLimit {
        columns: 50,
        ..limit
    };
    assert_eq!(
        worker.standing,
        vec![
            super::drawing_clamped(&limit),
            super::drawing_clamped(&changed)
        ],
        "DL change after lift appends exactly one ordered engagement notice"
    );
    inline.draw_limit = Some(limit);
    inline.pass();
    assert_eq!(
        inline.draw_limit,
        Some(limit),
        "DL: the runtime-absent route retains its prior value because it has no producer"
    );
    assert!(
        inline.standing.is_empty(),
        "DL: retaining an inline value creates no worker engagement notice"
    );

    worker.standing = vec![super::drawing_clamped(&limit); super::MAX_STANDING_NOTICES];
    worker.dropped_notices = 0;
    accept(
        &mut worker,
        empty_snapshot(),
        Some(DrawLimit {
            columns: 60,
            ..limit
        }),
        None,
    );
    assert_eq!(worker.standing.len(), super::MAX_STANDING_NOTICES);
    assert_eq!(worker.dropped_notices, 1, "DL obeys bounded notice storage");
    assert_eq!(
        worker.standing,
        vec![super::drawing_clamped(&limit); super::MAX_STANDING_NOTICES],
        "DL drops only the new changed-limit notice and preserves every prior entry in order"
    );
    assert!(
        worker
            .notices
            .items
            .iter()
            .any(|notice| { notice.summary == "1 more notices not listed" })
    );
    let production = include_str!("../run.rs");
    assert!(
        production.contains(
            "terminal.draw_within(\n            self.draw_limit.map(|limit| limit.columns),"
        ),
        "DL's installed columns must remain the actual frame-width argument"
    );
    assert!(
        production.contains("let width = self.draw_columns(width);\n        let was_open"),
        "DL's installed columns must remain the actual mouse hit-test width"
    );
}

#[test]
fn screen_cursor_attempts() {
    let success_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = success_dir.path().join("folder");
    let (mut success, success_mux) = shell_over(&success_dir, &folder);
    success_mux.set_screen(PaneId::new(7), "unrecognized screen".to_owned());
    success.pass();
    let success_snapshot = INLINE_SNAPSHOT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("successful inline attempt captures its accepted snapshot"));
    let card = success.derived.cards[0].id.clone();
    assert_eq!(
        success.screen_cursor,
        Some(card.clone()),
        "SC advances after a successful attempt even when its screen says nothing"
    );

    let failed_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let (mut failed, failed_mux) = shell_over(&failed_dir, &folder);
    failed_mux.fail_next_read_screen(agentlemancer_core::ports::MuxError::CommandFailed {
        argv: vec!["wezterm".to_owned(), "get-text".to_owned()],
        stderr: "pane closed".to_owned(),
    });
    failed.pass();
    assert_eq!(
        failed.screen_cursor,
        Some(card.clone()),
        "SC advances past an attempted but unsuccessful read"
    );

    let empty_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let (mut empty, empty_mux) = shell_over(&empty_dir, &folder);
    empty.tracking = TrackingState::default();
    empty.ports.adapters.clear();
    empty.pass();
    assert_eq!(
        empty.screen_cursor, None,
        "SC does not move for an empty plan"
    );
    assert!(
        empty_mux
            .calls()
            .iter()
            .all(|call| !matches!(call, MuxCall::ReadScreen { .. })),
        "an empty plan performs no attempt"
    );
    let stale = gather::probe_screens(
        success_mux.as_ref(),
        &[ScreenProbe {
            card: success.derived.cards[0].id.clone(),
            pane: VerifiedPane::for_test(PaneId::new(7), TickId::new(1)),
        }],
        TickId::new(2),
        Timestamp::new(2),
        std::time::Duration::from_millis(1),
    );
    assert_eq!(
        stale.declined,
        vec![(
            success.derived.cards[0].id.clone(),
            NotProbed::PaneNotVerified
        )],
        "SC: a stale planned pane is declined and therefore is not an attempted cursor step"
    );
    assert!(
        stale.screens.is_empty(),
        "expected `stale.screens` to be empty, got {:?}",
        stale.screens
    );
    assert!(
        success.derived.cards.iter().all(|card| !matches!(
            card.reason,
            agentlemancer_core::domain::StateReason::ScreenCorroborated
        )),
        "SC never exempts screen truth"
    );

    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let (mut worker, worker_mux) = shell_over(&worker_dir, &folder);
    install_runtime(&mut worker);
    accept(&mut worker, success_snapshot, None, Some(card.clone()));
    assert_eq!(
        worker.screen_cursor,
        Some(card),
        "SC installs the worker-returned rotation position without a UI-side probe"
    );
    assert_eq!(
        worker.derived, success.derived,
        "SC equal screen evidence installs equal Derived truth"
    );
    assert_eq!(
        worker.tracking, success.tracking,
        "SC equal screen evidence installs equal tracking"
    );
    assert_eq!(
        screen_reads(&worker_mux),
        0,
        "SC worker installation never repeats the UI screen attempt"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one fixture world, installed once and counted"
)]
fn installed_counts_after_touch() {
    let producer_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let receiver_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = producer_dir.path().join("folder");
    std::fs::create_dir(&folder).unwrap_or_else(|error| panic!("fixture folder: {error:?}"));
    let (mut producer, _producer_mux) = shell_over(&producer_dir, &folder);
    producer.pass();
    let mut snapshot = INLINE_SNAPSHOT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("fallback produces the report fixture snapshot"));
    let (mut shell, _receiver_mux) = shell_over(&receiver_dir, &folder);
    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("snapshot-route".to_owned()),
    };
    let inactive_target = PaneObservation {
        is_active: false,
        pane: PaneId::new(8),
        tab: TabId::new(2),
        window: WindowId::new(3),
        workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
        cwd: None,
        tty: None,
        tab_title: Some("touch target".to_owned()),
        pane_title: None,
        is_zoomed: false,
    };
    shell.panes = snapshot.panes.clone();
    shell.panes.push(inactive_target.clone());
    shell.ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card),
        "snapshot route",
        &shell.panes,
    );
    let mut active_target = inactive_target;
    active_target.is_active = true;
    snapshot.panes.push(active_target);
    let worker_only_folder = receiver_dir.path().join("worker-finder-fact");
    let gathered = gather::Gathered {
        snapshot,
        finder: Some(gather::FinderEnrichment {
            opening: gather::FinderOpeningId::ZERO,
            facts: vec![(
                worker_only_folder.clone(),
                FolderFacts {
                    exists: true,
                    repo_root: agentlemancer_core::plan::RepoRoot::NotARepository,
                },
            )],
        }),
        draw_limit: None,
        costs: ProbeCosts::default(),
        // A new named field of `Gathered` (criterion 26's trace naming); the neutral value.
        list_clients_ms: 0,
        screen_cursor: None,
        worktree_costs: crate::gather::WorktreeCosts::default(),
    };
    let markers = SnapshotMarkers::of(&gathered);
    shell.install_async_gather(
        gathered,
        agentlemancer_core::tick_schedule::GatherRequestId::new(1),
    );
    let InstalledState {
        panes,
        processes,
        cards,
        crypts,
        enriched_folders,
        screen_corroborated,
        touch_baseline_inactive,
    } = InstalledState::read(&shell, &markers);
    assert_eq!(
        (
            panes,
            processes,
            cards,
            crypts,
            enriched_folders,
            screen_corroborated,
            touch_baseline_inactive
        ),
        (2, 1, 1, 1, 1, 0, 0),
        "J16 is return-only and reads installed state after touch"
    );
    assert_eq!(
        shell.catalog.enrichment.len(),
        2,
        "J16's one Raised answer is counted before a distinct worker Finder fact is recorded"
    );
    assert!(
        shell
            .catalog
            .enrichment
            .all()
            .facts(&worker_only_folder)
            .is_some(),
        "the worker Finder fact itself still installs"
    );
    let armed = shell
        .ui
        .armed()
        .unwrap_or_else(|| panic!("the refused touch remains armed"));
    assert!(
        !armed.was_inactive(PaneId::new(8)),
        "J16's other counts are sampled only after final touch handling consumes the transition"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One cohesive PT report, ordering, sidecar, and error inventory."
)]
fn portal_notice_stages() {
    let inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = inline_dir.path().join("folder");
    let (mut inline, _inline_mux) = shell_over(&inline_dir, &folder);
    let (mut worker, _worker_mux) = shell_over(&worker_dir, &folder);
    let portal = Portal {
        pane: Some(PaneId::new(7)),
        witness: None,
    };
    for shell in [&inline, &worker] {
        crate::sidecar::save_portal(&crate::sidecar::portal_path_in(&shell.data_dir), &portal)
            .unwrap_or_else(|error| panic!("save fixture Portal: {error:?}"));
        std::fs::create_dir(shell.store.state_path())
            .unwrap_or_else(|error| panic!("block fixture state save: {error:?}"));
    }

    inline.pass();
    let snapshot = INLINE_SNAPSHOT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("inline route captures its accepted snapshot"));
    install_runtime(&mut worker);
    let request = worker
        .runtime
        .as_mut()
        .and_then(|runtime| runtime.schedule.request(GatherCause::Startup))
        .unwrap_or_else(|| panic!("worker route schedules its request"));
    let input = worker.prepare_async_gather(
        request,
        agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
    );
    worker.accept_async_gather(GatherEnvelope {
        request: input.request,
        snapshot: gather::Gathered {
            snapshot: snapshot.clone(),
            finder: None,
            draw_limit: None,
            costs: ProbeCosts::default(),
            // A new named field of `Gathered` (criterion 26's trace naming); the neutral value.
            list_clients_ms: 0,
            screen_cursor: inline.screen_cursor.clone(),
            worktree_costs: crate::gather::WorktreeCosts::default(),
        },
    });

    let inline_expected = super::portal_designated_summary(
        None,
        Some(PaneId::new(7)),
        &snapshot.panes,
        &[],
        agentlemancer_core::lexicon::Words::Necromancer,
    )
    .unwrap_or_else(|| panic!("changed Portal produces an inline report"));
    let worker_expected = super::portal_designated_summary(
        None,
        Some(PaneId::new(7)),
        &[],
        &[],
        agentlemancer_core::lexicon::Words::Necromancer,
    )
    .unwrap_or_else(|| panic!("changed Portal produces a worker report"));
    assert_eq!(
        inline.ui.flash().map(|flash| &flash.text),
        Some(&inline_expected),
        "PT: inline designation report is computed against newly cloned panes"
    );
    assert_eq!(
        worker.ui.flash().map(|flash| &flash.text),
        Some(&worker_expected),
        "PT: worker preparation report is computed against old panes"
    );
    assert_ne!(
        inline_expected, worker_expected,
        "PT is one exact report difference"
    );
    let mismatch = super::degradation(
        agentlemancer_ui::NoticeScope::Store,
        "Portal set, arrivals still append-right",
        "a Portal is designated but `arrivals.mode` is \"append-right\" in config.toml, so \
             arrivals still land at the right edge instead of rotating through it — set \
             `arrivals.mode = \"portal\"` in config.toml to use it",
    );
    for (route, shell) in [("inline", &inline), ("worker", &worker)] {
        assert_eq!(
            shell.standing.first(),
            Some(&mismatch),
            "PT: {route} records the exact mismatch notice before persistence"
        );
        assert_eq!(
            shell.standing.len(),
            2,
            "PT: {route} has exactly mismatch then save failure"
        );
        assert_eq!(
            shell.standing[1].scope,
            agentlemancer_ui::NoticeScope::Store,
            "PT: {route} save report has Store scope"
        );
        assert_eq!(
            shell.standing[1].summary, "tracking not saved",
            "PT: {route} save report follows the mismatch"
        );
        assert!(
            shell.standing[1]
                .detail
                .contains(&shell.store.state_path().display().to_string()),
            "PT: {route} save report detail names its exact owned state path"
        );
    }
    assert_eq!(
        normalized_notices(&worker.standing, &worker.data_dir),
        normalized_notices(&inline.standing, &inline.data_dir),
        "PT: every ordered standing notice field agrees after normalizing only owned roots"
    );
    assert!(
        crate::sidecar::hints_path_in(&inline.data_dir).is_file()
            && crate::sidecar::hints_path_in(&worker.data_dir).is_file(),
        "PT: both stages persist the same once-only mismatch hint"
    );
    assert_eq!(worker.action_failures, Vec::new());
    assert_eq!(inline.action_failures, Vec::new());
    assert_eq!(worker.dropped_notices, 0);
    assert_eq!(inline.dropped_notices, 0);
    assert_eq!(worker.hints, inline.hints);
    assert_eq!(
        sidecar_bytes(&crate::sidecar::hints_path_in(&worker.data_dir)),
        sidecar_bytes(&crate::sidecar::hints_path_in(&inline.data_dir)),
        "PT: exact persisted hint side effects agree"
    );

    let error_inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let error_worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let (mut error_inline, _mux) = shell_over(&error_inline_dir, &folder);
    let (mut error_worker, _mux) = shell_over(&error_worker_dir, &folder);
    for shell in [&error_inline, &error_worker] {
        let path = crate::sidecar::portal_path_in(&shell.data_dir);
        std::fs::create_dir(path)
            .unwrap_or_else(|error| panic!("make unreadable Portal fixture: {error:?}"));
    }
    error_inline.pass();
    install_runtime(&mut error_worker);
    let request = error_worker
        .runtime
        .as_mut()
        .and_then(|runtime| runtime.schedule.request(GatherCause::Startup))
        .unwrap_or_else(|| panic!("worker error route schedules its request"));
    let _ = error_worker.prepare_async_gather(
        request,
        agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
    );
    for (route, shell) in [("inline", &error_inline), ("worker", &error_worker)] {
        let error = shell
            .portal_error
            .as_ref()
            .unwrap_or_else(|| panic!("PT: {route} retains the Portal read error"));
        let expected = super::degradation(
            agentlemancer_ui::NoticeScope::Store,
            "Portal not read",
            &format!(
                "{error}; arrivals fall back to the right edge until it can be read — run \
                     `gentle portal` in the pane you want, or press `p`"
            ),
        );
        assert_eq!(
            shell.standing,
            vec![expected],
            "PT: {route} records every exact Portal error notice field and no extra report"
        );
        assert_eq!(shell.action_failures, Vec::new());
        assert_eq!(shell.dropped_notices, 0, "PT: {route} loses no notice");
    }
    assert_eq!(
        normalize_owned_path(
            error_worker
                .portal_error
                .as_deref()
                .unwrap_or_else(|| panic!("worker Portal error")),
            &error_worker.data_dir,
        ),
        normalize_owned_path(
            error_inline
                .portal_error
                .as_deref()
                .unwrap_or_else(|| panic!("inline Portal error")),
            &error_inline.data_dir,
        ),
        "PT: the exact retained Portal error agrees after normalizing only owned roots"
    );
    assert_eq!(
        normalized_notices(&error_worker.standing, &error_worker.data_dir),
        normalized_notices(&error_inline.standing, &error_inline.data_dir),
        "PT: exact Portal error reporting agrees across preamble stages"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One cohesive FP identity, overlap, and route-timing scenario."
)]
fn finder_openings_and_raised_overlap() {
    let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = dir.path().join("folder");
    let (mut shell, _mux) = shell_over(&dir, &folder);
    std::fs::create_dir(&folder).unwrap_or_else(|error| panic!("fixture folder: {error:?}"));
    shell.ports.repos = RepoProbe::at(PathBuf::from("/missing-arc10-git"));
    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    for key in "catalog".chars() {
        let _ = shell.on_key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE));
    }
    shell.finder_frame_size = (80, 24);
    let planned = shell
        .finder_enrichment_plan()
        .unwrap_or_else(|| panic!("the open Finder must produce an inline plan"));
    assert_eq!(planned.folders, vec![folder.clone()]);
    shell.pass();
    let catalog_rows = finder_cards(&shell, "catalog");
    assert_eq!(catalog_rows.len(), 1, "shared Catalog-only fixture row");
    assert!(
        !shell
            .catalog
            .is_raised_now(&catalog_rows[0].id, &shell.derived),
        "the shared row must remain Catalog-only after installation"
    );
    let after_plan = shell
        .finder_enrichment_plan()
        .unwrap_or_else(|| panic!("the installed Finder must still produce a plan"));
    assert!(
        after_plan.folders.is_empty(),
        "the inline probe must consume its planned folder, got {:?}",
        after_plan.folders
    );
    let inline_facts = shell.catalog.enrichment.all().facts(&folder).cloned();
    assert!(
        inline_facts.as_ref().is_some_and(|facts| facts.exists),
        "FP: the actual inline route withdraws the unresolved Raised answer, then replans the shared Catalog-only row and records independent current evidence; got {inline_facts:?}"
    );
    let snapshot = INLINE_SNAPSHOT_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_else(|| panic!("fallback route captures its accepted snapshot"));
    let matching_opening = shell.finder_opening;
    install_runtime(&mut shell);
    let facts = |exists| gather::FinderEnrichment {
        opening: matching_opening,
        facts: vec![(
            folder.clone(),
            FolderFacts {
                exists,
                repo_root: agentlemancer_core::plan::RepoRoot::NotARepository,
            },
        )],
    };
    let mut answered = snapshot.clone();
    answered.repos = vec![RepoResolution {
        folder: folder.clone(),
        outcome: RepoOutcome::PlainFolder,
    }];
    accept_with_finder(&mut shell, answered, Some(facts(false)), None, None);
    assert_eq!(
        shell
            .catalog
            .enrichment
            .all()
            .facts(&folder)
            .map(|facts| facts.exists),
        Some(false),
        "FP: matching-open worker facts record after successful Raised replacement and win the overlapping key"
    );

    let _ = shell.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    shell.catalog.enrichment.record(
        folder.clone(),
        FolderFacts {
            exists: false,
            repo_root: agentlemancer_core::plan::RepoRoot::Unknown,
        },
    );
    let mut missing = snapshot.clone();
    missing.repos.clear();
    accept_with_finder(&mut shell, missing, Some(facts(true)), None, None);
    assert!(
        shell
            .catalog
            .enrichment
            .all()
            .facts(&folder)
            .is_some_and(|facts| facts.exists),
        "FP: closed-with-same-ID facts land after missing-answer W1 withdrawal and win the Raised overlap"
    );

    let _ = shell.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    assert_ne!(
        shell.finder_opening, matching_opening,
        "reopening mints a new ID"
    );
    shell.catalog.enrichment.record(
        folder.clone(),
        FolderFacts {
            exists: false,
            repo_root: agentlemancer_core::plan::RepoRoot::Unknown,
        },
    );
    let mut unresolved = snapshot;
    unresolved.repos = vec![RepoResolution {
        folder: folder.clone(),
        outcome: RepoOutcome::Unresolved {
            expected: "git answer".to_owned(),
            found: "fixture refusal".to_owned(),
        },
    }];
    accept_with_finder(&mut shell, unresolved, Some(facts(true)), None, None);
    assert!(
        !shell
            .catalog
            .enrichment
            .all()
            .facts(&folder)
            .is_some_and(|facts| facts.exists),
        "FP: unresolved W1 withdrawal occurs, and a reopened-ID worker answer is rejected rather than reintroducing its independent fact"
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One cohesive two-route publication and W1 scenario."
)]
fn publication_between_keystrokes() {
    let inline_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let worker_dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
    let folder = inline_dir.path().join("published");
    initialize_repo(&folder);
    let (mut inline, _inline_mux) = shell_over(&inline_dir, &folder);
    let (mut worker, _worker_mux) = shell_over(&worker_dir, &folder);
    install_runtime(&mut worker);

    let _ = route_tick(&mut inline, &mut worker);
    open_finder_and_publish(&mut inline);
    open_finder_and_publish(&mut worker);
    let _ = route_tick(&mut inline, &mut worker);
    let _ = inline.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    let _ = worker.on_key(KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE));
    let before_inline = finder_cards(&inline, "snapshot");
    let before_worker = finder_cards(&worker, "snapshot");
    assert_eq!(before_worker, before_inline);
    assert_eq!(
        before_inline.len(),
        2,
        "Raised and Catalog-only shared-folder rows"
    );
    assert!(before_inline.iter().all(|card| card.repo.is_some()));
    let rendered_before_inline = rendered_finder_ids(&inline, "snapshot");
    let rendered_before_worker = rendered_finder_ids(&worker, "snapshot");
    assert_eq!(rendered_before_worker, rendered_before_inline);

    let _ = route_tick(&mut inline, &mut worker);
    let after_inline = finder_cards(&inline, "snapshot");
    let after_worker = finder_cards(&worker, "snapshot");
    assert_eq!(
        after_inline, before_inline,
        "runtime-absent fresh view keeps rank input/order"
    );
    assert_eq!(
        after_worker, before_worker,
        "runtime-present fresh view keeps rank input/order"
    );
    assert_eq!(
        rendered_finder_ids(&inline, "snapshot"),
        rendered_before_inline,
        "runtime-absent renderer-visible row identities remain stable"
    );
    assert_eq!(
        rendered_finder_ids(&worker, "snapshot"),
        rendered_before_worker,
        "runtime-present renderer-visible row identities remain stable"
    );

    for (route, shell) in [("runtime absent", &inline), ("runtime present", &worker)] {
        let rows = finder_cards(shell, "snapshot");
        assert!(
            rows.iter().all(|card| card.repo.is_some()),
            "{route}: repo rank input remains published"
        );
        assert!(
            shell.catalog.enrichment.all().facts(&folder).is_some(),
            "{route}: marker truth remains independently visible through all()"
        );
    }

    let raised = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("snapshot-route".to_owned()),
    };
    for shell in [&mut inline, &mut worker] {
        shell.act(Intent::Bury {
            card: raised.clone(),
        });
        assert_eq!(
            shell.tracking.standing(&raised),
            Some(Standing::Buried),
            "the publication witness must cross a real Standing transition"
        );
    }
    let _ = route_tick(&mut inline, &mut worker);
    for (route, shell) in [("runtime absent", &inline), ("runtime present", &worker)] {
        assert!(
            shell.derived.cards.iter().all(|card| card.id != raised),
            "{route}: the Buried Session has no Raised Card fallback"
        );
        assert!(
            finder_cards(shell, "snapshot")
                .iter()
                .all(|card| card.repo.is_some()),
            "{route}: published repo rank input survives Raised to Buried without a Card fallback"
        );
    }
    for shell in [&mut inline, &mut worker] {
        shell.act(Intent::Raise {
            session: raised.clone(),
        });
        assert_eq!(
            shell.tracking.standing(&raised),
            Some(Standing::Raised),
            "restore the Raised fixture for the answered-to-absent cases below"
        );
    }

    std::fs::remove_dir_all(&folder)
        .unwrap_or_else(|error| panic!("remove fixture repository: {error:?}"));
    for shell in [&mut inline, &mut worker] {
        let _ = shell.on_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        let _ = shell.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE));
    }
    let _ = route_tick(&mut inline, &mut worker);
    for (route, shell) in [("runtime absent", &inline), ("runtime present", &worker)] {
        assert!(
            shell
                .catalog
                .enrichment
                .published()
                .facts(&folder)
                .is_none(),
            "{route}: newly answered FolderGone remains unpublished"
        );
        assert!(
            finder_cards(shell, "snapshot")
                .iter()
                .all(|card| card.folder_missing),
            "{route}: FolderGone marker reads current all(), independently of publication"
        );
    }

    std::fs::create_dir(&folder)
        .unwrap_or_else(|error| panic!("recreate unresolved fixture folder: {error:?}"));
    inline.ports.repos = RepoProbe::at(PathBuf::from("/missing-arc10-git"));
    let _ = route_tick(&mut inline, &mut worker);
    for (route, shell) in [("runtime absent", &inline), ("runtime present", &worker)] {
        assert!(
            shell.catalog.enrichment.all().facts(&folder).is_none(),
            "{route}: unresolved covered facts withdraw in the same accepted pass"
        );
        assert!(
            finder_cards(shell, "snapshot")
                .iter()
                .all(|card| !card.folder_missing),
            "{route}: unresolved is not fabricated as FolderGone"
        );
    }
    assert!(
        agentlemancer_core::finder::evaluate(
            &agentlemancer_core::finder::Query::parse("zebrarepo"),
            &agentlemancer_core::finder::RowFacts {
                title: "other",
                native_title: "other",
                alias: None,
                folder: "/w/published",
                placeholder: None,
                crypt_title: "crypt",
                branch: None,
                repo: Some("zebrarepo"),
                state: agentlemancer_core::domain::CardState::Idle,
                harness: HarnessKind::ClaudeCode,
                badges: agentlemancer_core::finder::RowBadges::default(),
                age_millis: Some(0)
            }
        )
        .is_none(),
        "repo-only ordinary text remains a negative matching control"
    );
    assert!(
        finder_cards(&inline, "r:zebrarepo").is_empty(),
        "r: is also a negative control"
    );
}

mod arc14_shell_wiring {
    //! **The shell half of Arc 14, through a real [`Shell`]** (QA finding C1): which completed
    //! action becomes which [`Reach`] (Q7 seq 4, `ADR-0029`), and the one-time delivery
    //! watermark the initial backfill leaves behind (Q8 seq 3). The core decides what any of
    //! it *means*; these tests pin only that the shell hands it the right plain facts.

    use super::super::Shell;
    use super::{INLINE_SNAPSHOT_CAPTURE, shell_over};
    use crate::sidecar::Portal;
    use agentlemancer_core::domain::{
        CardId, CryptId, HarnessKind, PaneId, Placement, SessionId, Timestamp,
    };
    use agentlemancer_core::events_fold::DeliveryIndex;
    use agentlemancer_core::plan::Intent;
    use agentlemancer_core::ports::MuxError;
    use agentlemancer_core::reconcile::{Reach, Reached, TickSnapshot};
    use agentlemancer_core::tick_schedule::{ElapsedMillis, GatherCause, TickSchedule};
    use agentlemancer_event_log::HookEventV1;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    /// The fixture's one live, tracked Session — on pane 7 once a pass has verified it.
    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("snapshot-route".to_owned()),
        }
    }

    fn other() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("somebody-else".to_owned()),
        }
    }

    fn reached(card: CardId, by: Reach) -> Reached {
        Reached { card, by }
    }

    /// A shell whose first pass has verified the fixture Card on pane 7.
    fn verified_shell(
        dir: &TempDir,
    ) -> (
        Shell,
        std::sync::Arc<agentlemancer_core::ports::fakes::FakeMux>,
    ) {
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap_or_else(|error| panic!("fixture folder: {error:?}"));
        let (mut shell, mux) = shell_over(dir, &folder);
        shell.pass();
        let pane = shell
            .derived
            .cards
            .iter()
            .find(|found| found.id == card())
            .and_then(|found| {
                found
                    .pane
                    .as_ref()
                    .map(agentlemancer_core::domain::VerifiedPane::pane)
            });
        assert_eq!(pane, Some(PaneId::new(7)), "the fixture Card holds pane 7");
        (shell, mux)
    }

    /// The snapshot the last inline pass installed — `attended` and `delivery_watermark`
    /// included, exactly as `reconcile` was handed them.
    fn installed() -> TickSnapshot {
        INLINE_SNAPSHOT_CAPTURE
            .with(|capture| capture.borrow_mut().take())
            .unwrap_or_else(|| panic!("the inline pass captures the snapshot it installed"))
    }

    fn append(shell: &Shell, folder: &Path, kind: &str, at: i64) {
        shell
            .log
            .append(&HookEventV1 {
                v: HookEventV1::VERSION,
                program: "claude-code".to_owned(),
                session: SessionId::new("snapshot-route".to_owned()),
                kind: kind.to_owned(),
                cwd: folder.to_path_buf(),
                pane: Some(PaneId::new(7)),
                at: Timestamp::new(at),
                note: None,
                tool: Some("Bash".to_owned()),
                aborted: None,
                level: None,
                pid: None,
                tool_use_id: None,
                duration_ms: None,
                agent_id: None,
            })
            .unwrap_or_else(|error| panic!("append fixture event: {error:?}"));
    }

    /// Every `Intent` names its own reach and no other: a Jump is a Jump, a Call a Call, a
    /// cast Resurrect a Portal arrival — and nothing that does not bring a Card's pane in
    /// front of the operator earns any reach at all.
    /// A `Derived` with no rows: the reaches every non-worktree `Intent` earns read none.
    fn no_rows() -> agentlemancer_core::reconcile::Derived {
        agentlemancer_core::reconcile::Derived {
            tick: agentlemancer_core::domain::TickId::new(1),
            crypts: Vec::new(),
            cards: Vec::new(),
            hidden_crypts: Vec::new(),
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "One assertion per intent, every intent named."
    )]
    fn each_intent_earns_its_own_reach_and_only_jump_is_a_jump() {
        let card = card();
        let at_pane = Placement::AtPane(PaneId::new(9));
        let cases = [
            (
                Intent::Jump { card: card.clone() },
                vec![reached(card.clone(), Reach::Jump)],
            ),
            (
                Intent::Call {
                    card: card.clone(),
                    placement: Placement::SplitRight,
                },
                vec![reached(card.clone(), Reach::Call)],
            ),
            (
                Intent::Call {
                    card: card.clone(),
                    placement: at_pane,
                },
                vec![reached(card.clone(), Reach::Call)],
            ),
            (
                Intent::Resurrect {
                    card: card.clone(),
                    placement: at_pane,
                    confirmed: false,
                },
                vec![reached(card.clone(), Reach::PortalArrival)],
            ),
            (
                Intent::Resurrect {
                    card: card.clone(),
                    placement: Placement::SplitRight,
                    confirmed: true,
                },
                Vec::new(),
            ),
            (
                Intent::Summon {
                    harness: HarnessKind::ClaudeCode,
                    folder: PathBuf::from("/w/proj"),
                    placement: at_pane,
                },
                Vec::new(),
            ),
            (
                Intent::Slay {
                    card: card.clone(),
                    confirmed: true,
                },
                Vec::new(),
            ),
            (Intent::Bury { card: card.clone() }, Vec::new()),
            (Intent::Undo { candidate: None }, Vec::new()),
            (
                Intent::ArchiveWorktree {
                    folder: PathBuf::from("/w/proj"),
                    detached_head: None,
                    toplevel: None,
                },
                Vec::new(),
            ),
            (
                Intent::Raise {
                    session: card.clone(),
                },
                Vec::new(),
            ),
            (
                Intent::Rename {
                    card: card.clone(),
                    alias: "renamed".to_owned(),
                },
                Vec::new(),
            ),
            (
                Intent::SetFold {
                    fold: agentlemancer_core::domain::Fold::Crypt(CryptId::new(PathBuf::from(
                        "/w/proj",
                    ))),
                    folded: true,
                },
                Vec::new(),
            ),
            (
                Intent::SetFold {
                    fold: agentlemancer_core::domain::Fold::Lineage(card),
                    folded: false,
                },
                Vec::new(),
            ),
            (
                Intent::SetFold {
                    fold: agentlemancer_core::domain::Fold::Chamber(
                        agentlemancer_core::domain::ChamberId::new(PathBuf::from("/w/proj")),
                    ),
                    folded: true,
                },
                Vec::new(),
            ),
        ];
        for (intent, expected) in cases {
            assert_eq!(
                Shell::action_reaches(&intent, &no_rows()),
                expected,
                "{intent:?}"
            );
        }
    }

    /// A Jump the mux performed is exactly one `Reach::Jump` for that Card, carried by the
    /// next installed snapshot once and then spent; a Jump the mux refused, and one `plan`
    /// refused, reach nothing at all.
    #[test]
    fn a_landed_jump_is_one_jump_reach_and_a_failed_or_refused_one_is_none() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
        let (mut shell, mux) = verified_shell(&dir);
        assert!(shell.reached.is_empty(), "a pass alone reaches nothing");

        shell.act(Intent::Jump { card: card() });
        assert_eq!(shell.reached, vec![reached(card(), Reach::Jump)]);
        shell.pass();
        assert_eq!(
            installed().attended,
            vec![reached(card(), Reach::Jump)],
            "the next installed snapshot carries the Jump"
        );
        assert!(shell.reached.is_empty(), "installing spends the reach");
        shell.pass();
        assert!(
            installed().attended.is_empty(),
            "one action is attendance once, never on every later tick"
        );

        mux.fail_next_activate(MuxError::Unavailable {
            bin: PathBuf::from("/usr/bin/wezterm"),
            source: std::io::Error::new(std::io::ErrorKind::NotFound, "not found"),
        });
        shell.act(Intent::Jump { card: card() });
        assert!(
            shell.reached.is_empty(),
            "a Jump the mux refused reached nobody: {:?}",
            shell.reached
        );

        shell.act(Intent::Jump { card: other() });
        assert!(
            shell.reached.is_empty(),
            "a Jump `plan` refused reached nobody: {:?}",
            shell.reached
        );
    }

    /// A landed rotation reaches one more Card than the operator pointed at: whoever held the
    /// Portal is Banished. A failed batch reaches nobody, and a "rotation" that left the
    /// Portal where it was Banishes nobody.
    #[test]
    fn a_landed_rotation_banishes_the_portal_holder_and_a_failed_batch_reaches_nobody() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
        let (mut shell, _mux) = verified_shell(&dir);
        let arrival = [reached(other(), Reach::PortalArrival)];
        let batch = |pane| crate::execute::Batch {
            outcomes: Vec::new(),
            portal: Some(Portal {
                pane: Some(PaneId::new(pane)),
                witness: None,
            }),
            degradations: Vec::new(),
            receipts: Vec::new(),
            arrivals: Vec::new(),
            removal: None,
            force_offer: None,
        };

        shell.note_landed_reaches(&arrival, &batch(9), Some(PaneId::new(7)), false);
        assert!(shell.reached.is_empty(), "a failed batch reached nobody");

        shell.note_landed_reaches(&arrival, &batch(7), Some(PaneId::new(7)), true);
        assert_eq!(
            shell.reached,
            vec![reached(other(), Reach::PortalArrival)],
            "the Portal did not move, so nobody was Banished"
        );
        shell.reached.clear();

        shell.note_landed_reaches(&arrival, &batch(9), Some(PaneId::new(7)), true);
        assert_eq!(
            shell.reached,
            vec![
                reached(other(), Reach::PortalArrival),
                reached(card(), Reach::Banish)
            ],
            "the arrival, then the Banish of pane 7's Card"
        );
    }

    /// Arming a Card is one `Reach::Arm` on the snapshot the next pass installs, and none on
    /// the pass after it.
    #[test]
    fn an_arming_is_one_arm_reach_on_the_next_installed_snapshot() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
        let (mut shell, _mux) = verified_shell(&dir);
        let panes = shell.panes.clone();
        shell.ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card()),
            "snapshot route",
            &panes,
        );
        shell.pass();
        assert_eq!(installed().attended, vec![reached(card(), Reach::Arm)]);
        shell.pass();
        assert!(
            installed().attended.is_empty(),
            "an arming is drained, never carried twice"
        );
    }

    /// A read — a click on a Card's row, `enter` on it (`ADR-0041`) — is one `Reach::Read`
    /// on the snapshot the next pass installs, beside an arming of the same click, and none on
    /// the pass after it: the reach that clears a `Done`.
    #[test]
    fn a_read_is_one_read_reach_on_the_next_installed_snapshot() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
        let (mut shell, _mux) = verified_shell(&dir);
        let panes = shell.panes.clone();
        shell.ui.read(&card());
        shell.ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card()),
            "snapshot route",
            &panes,
        );
        shell.pass();
        assert_eq!(
            installed().attended,
            vec![reached(card(), Reach::Arm), reached(card(), Reach::Read)]
        );
        shell.pass();
        assert!(
            installed().attended.is_empty(),
            "a read is drained, never carried twice"
        );
    }

    /// The watermark is `None` until the backfill, then exactly the greatest position the
    /// backfill folded — and it stays that value on every later tick and gather input, even
    /// after the live fold has moved past it.
    #[test]
    fn the_delivery_watermark_is_captured_once_after_the_backfill_and_fed_unchanged() {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("temp dir: {error:?}"));
        let folder = dir.path().join("folder");
        std::fs::create_dir(&folder).unwrap_or_else(|error| panic!("fixture folder: {error:?}"));
        let (mut shell, _mux) = shell_over(&dir, &folder);
        assert_eq!(shell.delivery_watermark, None, "no backfill, no watermark");

        append(&shell, &folder, "UserPromptSubmit", 1_700_000_000_000);
        append(&shell, &folder, "PostToolUse", 1_700_000_000_001);
        shell.backfill();
        let expected = BTreeMap::from([(card(), DeliveryIndex::new(2))]);
        assert_eq!(
            shell.delivery_watermark.as_ref(),
            Some(&expected),
            "the backfill's own greatest position, per Card"
        );

        shell.pass();
        assert_eq!(installed().delivery_watermark.as_ref(), Some(&expected));

        append(&shell, &folder, "Stop", 1_700_000_000_002);
        shell.pass();
        assert_eq!(
            shell.folded.delivery_watermark().get(&card()),
            Some(&DeliveryIndex::new(3)),
            "the live fold moved past the backfill"
        );
        assert_eq!(
            installed().delivery_watermark.as_ref(),
            Some(&expected),
            "a later tick is fed the backfill's watermark, never a re-capture"
        );
        assert_eq!(shell.delivery_watermark.as_ref(), Some(&expected));

        let request = TickSchedule::new()
            .request(GatherCause::Startup)
            .unwrap_or_else(|| panic!("a fresh schedule requests the startup gather"));
        let input = shell.prepare_async_gather(request, ElapsedMillis::new(0));
        assert_eq!(
            input.delivery_watermark.as_ref(),
            Some(&expected),
            "the worker's provisional pass is handed the same watermark"
        );
    }
}
