//! Arc 6's pure schedule and freshness contract (`ADR-0024`, A4-A14 and A22).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    AttributedProcess, CardId, CardState, HarnessKind, PaneId, Placement, SessionId,
    SessionListing, TabId, TickId, Timestamp, TrackingState, TrackingStateParts, VerifiedPane,
    WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::plan::{Command, SpawnKind, SpawnRequest};
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, HarnessObservation, HarnessReach, PaneObservation, Pid, ProcessObservation,
    TtyName,
};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
use agentlemancer_core::tick_schedule::{
    ActionBatch, CadenceDecision, CommandBatchOutcome, DISCOVERY_INTERVAL_MILLIS, ElapsedMillis,
    FrameBatch, FrameOutcome, GatherCacheAction, GatherCause, GatherCompletion, GatherEnvelope,
    HandledKey, SampleReach, SuccessfulCadence, TickSchedule, TickTraceRecord, TraceShutdown,
    trace_shutdown,
};

fn request(
    schedule: &mut TickSchedule,
    cause: GatherCause,
) -> agentlemancer_core::tick_schedule::GatherRequest {
    match schedule.request(cause) {
        Some(request) => request,
        None => panic!("an idle schedule must issue the requested gather"),
    }
}

#[test]
fn one_envelope_cannot_mix_two_gathers_facts() {
    let mut schedule = TickSchedule::new();
    let first_snapshot = (vec!["pane at t0"], vec!["process at t0"]);
    let second_snapshot = (vec!["pane at t1"], vec!["process at t1"]);
    let forbidden_mixes = [
        (vec!["pane at t0"], vec!["process at t1"]),
        (vec!["pane at t1"], vec!["process at t0"]),
    ];

    let first = request(&mut schedule, GatherCause::Startup);
    let published_first = match schedule.complete(GatherEnvelope {
        request: first,
        snapshot: first_snapshot.clone(),
    }) {
        GatherCompletion::Accepted { snapshot, .. } => snapshot,
        GatherCompletion::DroppedStale { .. } => panic!("an unchanged generation is fresh"),
    };
    let second = request(&mut schedule, GatherCause::Tick);
    let published_second = match schedule.complete(GatherEnvelope {
        request: second,
        snapshot: second_snapshot.clone(),
    }) {
        GatherCompletion::Accepted { snapshot, .. } => snapshot,
        GatherCompletion::DroppedStale { .. } => panic!("an unchanged generation is fresh"),
    };

    assert_eq!(published_first, first_snapshot);
    assert_eq!(published_second, second_snapshot);
    assert!(!forbidden_mixes.contains(&published_first));
    assert!(!forbidden_mixes.contains(&published_second));
}

#[test]
fn unchanged_generation_accepts_and_changed_generation_drops_with_an_immediate_replacement() {
    let mut schedule = TickSchedule::new();
    let fresh = request(&mut schedule, GatherCause::Startup);
    assert!(matches!(
        schedule.complete(GatherEnvelope {
            request: fresh,
            snapshot: "fresh"
        }),
        GatherCompletion::Accepted {
            snapshot: "fresh",
            cache: GatherCacheAction::Commit(id),
            ..
        } if id == fresh.id()
    ));

    let stale = request(&mut schedule, GatherCause::Tick);
    let commands = [Command::SaveTracking(TrackingState::default())];
    schedule.finish_action_batch(ActionBatch::Attempted {
        commands: &commands,
        outcome: CommandBatchOutcome::Succeeded,
    });
    match schedule.complete(GatherEnvelope {
        request: stale,
        snapshot: "stale",
    }) {
        GatherCompletion::DroppedStale { replacement, cache } => {
            assert_eq!(replacement.cause(), GatherCause::StaleReplacement);
            assert_eq!(replacement.generation(), schedule.generation());
            assert_eq!(cache, GatherCacheAction::Discard(stale.id()));
        }
        GatherCompletion::Accepted { .. } => panic!("pre-action truth must not be accepted"),
    }
}

#[test]
fn a_stale_snapshot_is_omitted_and_counted_by_the_next_accepted_snapshot() {
    let mut schedule = TickSchedule::new();
    let stale = request(&mut schedule, GatherCause::Startup);
    let commands = [Command::SaveTracking(TrackingState::default())];
    schedule.finish_action_batch(ActionBatch::Attempted {
        commands: &commands,
        outcome: CommandBatchOutcome::Failed,
    });
    let replacement = match schedule.complete(GatherEnvelope {
        request: stale,
        snapshot: "must not be traced",
    }) {
        GatherCompletion::DroppedStale { replacement, .. } => replacement,
        GatherCompletion::Accepted { .. } => {
            panic!("a stale snapshot must emit no accepted payload")
        }
    };
    match schedule.complete(GatherEnvelope {
        request: replacement,
        snapshot: "accepted",
    }) {
        GatherCompletion::Accepted {
            snapshot,
            dropped_as_stale,
            ..
        } => {
            assert_eq!(snapshot, "accepted");
            assert_eq!(dropped_as_stale, 1);
        }
        GatherCompletion::DroppedStale { .. } => panic!("the replacement generation is current"),
    }
}

#[test]
fn stale_drop_is_independent_of_every_clock_reading() {
    for _wall_clock in [
        Timestamp::new(9_000),
        Timestamp::new(-2_000),
        Timestamp::new(9_000),
    ] {
        let mut schedule = TickSchedule::new();
        let stale = request(&mut schedule, GatherCause::Tick);
        let commands = [Command::SaveTracking(TrackingState::default())];
        schedule.finish_action_batch(ActionBatch::Attempted {
            commands: &commands,
            outcome: CommandBatchOutcome::Failed,
        });
        assert!(matches!(
            schedule.complete(GatherEnvelope {
                request: stale,
                snapshot: ()
            }),
            GatherCompletion::DroppedStale { .. }
        ));
    }
}

#[test]
fn command_variants_and_not_the_outcome_or_user_gesture_decide_generation() {
    let mut schedule = TickSchedule::new();
    for batch in [
        ActionBatch::Refused,
        ActionBatch::ConfirmationArmed,
        ActionBatch::UiOnly,
    ] {
        schedule.finish_action_batch(batch);
    }
    assert_eq!(schedule.generation().as_u64(), 0);

    let activate = [Command::Activate(VerifiedPane::for_test(
        PaneId::new(4),
        TickId::new(1),
    ))];
    schedule.finish_action_batch(ActionBatch::Attempted {
        commands: &activate,
        outcome: CommandBatchOutcome::Succeeded,
    });
    assert_eq!(schedule.generation().as_u64(), 0);

    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("mutating".to_owned()),
    };
    let target = agentlemancer_core::domain::WorktreeTarget::for_test(
        PathBuf::from("/repo"),
        PathBuf::from("/repo/worktree"),
    )
    .unwrap_or_else(|| panic!("distinct root and worktree must mint a test target"));
    let mutating = vec![
        // A shell opened at a worktree makes a pane appear, exactly as a Harness spawn does.
        Command::SpawnShell(agentlemancer_core::plan::ShellSpawnRequest {
            cwd: PathBuf::from("/repo/worktree"),
            placement: agentlemancer_core::plan::ShellPlacement::NewTab,
        }),
        Command::Spawn(SpawnRequest {
            harness: HarnessKind::ClaudeCode,
            cwd: PathBuf::from("/work"),
            kind: SpawnKind::Fresh,
            placement: Placement::SplitRight,
            gone_folder: None,
        }),
        Command::MovePane {
            pane: VerifiedPane::for_test(PaneId::new(4), TickId::new(1)),
            placement: Placement::SplitRight,
        },
        Command::SignalAgent {
            process: AttributedProcess::for_test(
                Pid::new(7),
                TickId::new(1),
                HarnessKind::ClaudeCode,
            ),
        },
        Command::SaveTracking(TrackingState::default()),
        Command::RenameNative {
            card,
            title: "renamed".to_owned(),
        },
        Command::RemoveWorktree { target },
    ];
    for command in mutating {
        for outcome in [CommandBatchOutcome::Succeeded, CommandBatchOutcome::Failed] {
            let before = schedule.generation().as_u64();
            schedule.finish_action_batch(ActionBatch::Attempted {
                commands: std::slice::from_ref(&command),
                outcome,
            });
            assert_eq!(schedule.generation().as_u64(), before + 1, "{command:?}");
        }
    }

    let before = schedule.generation().as_u64();
    let mixed = [
        Command::SaveTracking(TrackingState::default()),
        Command::SaveTracking(TrackingState::default()),
    ];
    schedule.finish_action_batch(ActionBatch::Attempted {
        commands: &mixed,
        outcome: CommandBatchOutcome::Failed,
    });
    assert_eq!(schedule.generation().as_u64(), before + 1);
}

#[test]
fn many_ticks_during_one_gather_cost_exactly_one_follow_up() {
    let mut schedule = TickSchedule::new();
    let first = request(&mut schedule, GatherCause::Startup);
    assert_eq!(schedule.request(GatherCause::Tick), None);
    assert_eq!(schedule.request(GatherCause::Tick), None);
    assert_eq!(schedule.request(GatherCause::Tick), None);
    match schedule.complete(GatherEnvelope {
        request: first,
        snapshot: (),
    }) {
        GatherCompletion::Accepted {
            next: Some(next), ..
        } => {
            assert_eq!(next.coalesced_ticks(), 3);
            assert_eq!(
                schedule.request(GatherCause::Tick),
                None,
                "the replacement is already in flight"
            );
        }
        other => panic!("exactly one follow-up was owed, got {other:?}"),
    }
}

#[test]
fn one_drained_batch_preserves_every_tick_in_the_follow_up_count() {
    let mut schedule = TickSchedule::new();
    let first = request(&mut schedule, GatherCause::Startup);
    assert_eq!(schedule.request_batch(GatherCause::FilesChanged, 4), None);
    match schedule.complete(GatherEnvelope {
        request: first,
        snapshot: (),
    }) {
        GatherCompletion::Accepted {
            next: Some(next), ..
        } => assert_eq!(next.coalesced_ticks(), 4),
        other => panic!("one follow-up must retain all four tick wakes, got {other:?}"),
    }
}

#[test]
fn input_keeps_the_latest_accepted_snapshot_while_a_newer_gather_is_in_flight() {
    let mut schedule = TickSchedule::new();
    let first = request(&mut schedule, GatherCause::Startup);
    let mut visible = match schedule.complete(GatherEnvelope {
        request: first,
        snapshot: "waiting",
    }) {
        GatherCompletion::Accepted { snapshot, .. } => snapshot,
        GatherCompletion::DroppedStale { .. } => panic!("the startup snapshot is current"),
    };
    assert_eq!(visible, "waiting");
    let second = request(&mut schedule, GatherCause::Tick);
    visible = match schedule.complete(GatherEnvelope {
        request: second,
        snapshot: "idle",
    }) {
        GatherCompletion::Accepted { snapshot, .. } => snapshot,
        GatherCompletion::DroppedStale { .. } => panic!("the second snapshot is current"),
    };
    let _newer = request(&mut schedule, GatherCause::Tick);

    assert_eq!(
        visible, "idle",
        "input planning must retain the latest accepted truth, not pending or startup truth"
    );
}

#[test]
fn discovery_reuses_one_success_inside_five_seconds_and_probes_at_the_boundary() {
    let mut cadence = SuccessfulCadence::new(DISCOVERY_INTERVAL_MILLIS);
    assert_eq!(
        cadence.decide(ElapsedMillis::new(0)),
        CadenceDecision::Probe
    );
    let fresh = cadence.record_success(ElapsedMillis::new(0), vec!["pid 7"]);
    assert_eq!(fresh.reach, SampleReach::Fresh);
    assert!(matches!(
        cadence.decide(ElapsedMillis::new(4_999)),
        CadenceDecision::Reuse(sample) if sample.value == vec!["pid 7"] && sample.reach == SampleReach::Reused
    ));
    assert_eq!(
        cadence.decide(ElapsedMillis::new(5_000)),
        CadenceDecision::Probe
    );
}

#[test]
fn a_failed_fresh_discovery_keeps_old_rows_reused_and_remains_due() {
    let mut cadence = SuccessfulCadence::new(DISCOVERY_INTERVAL_MILLIS);
    cadence.record_success(ElapsedMillis::new(0), vec!["pid 7"]);
    assert_eq!(
        cadence.decide(ElapsedMillis::new(5_000)),
        CadenceDecision::Probe
    );
    let Some(reused) = cadence.record_failure() else {
        panic!("a failed attempt must retain the previous successful rows");
    };
    assert_eq!(reused.reach, SampleReach::Reused);
    assert_eq!(reused.value, vec!["pid 7"]);
    assert_eq!(
        cadence.decide(ElapsedMillis::new(5_001)),
        CadenceDecision::Probe
    );
}

fn detached_world(
    reach: SampleReach,
    process_present: bool,
) -> (CardId, TickSnapshot, TrackingState) {
    let id = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("detached".to_owned()),
    };
    let processes = if process_present {
        vec![ProcessObservation {
            pid: Pid::new(7),
            tty: None,
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: Some(HarnessKind::ClaudeCode),
            forwards_sessions: false,
            names_session: Some(id.clone()),
        }]
    } else {
        Vec::new()
    };
    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(100),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes,
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: reach,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(100),
            reach: HarnessReach::Read,
            sessions: vec![SessionListing {
                id: id.clone(),
                title: "detached".to_owned(),
                title_is_derived: false,
                folder: PathBuf::from("/work/detached"),
                last_active: Some(Timestamp::new(100)),
            }],
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos: Vec::new(),
        spawns: Vec::new(),
        home: None,
        lineage: LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    };
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([id.clone()]),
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
    });
    (id, snapshot, tracking)
}

fn state_of(id: &CardId, snapshot: &TickSnapshot, tracking: TrackingState) -> CardState {
    let outcome = reconcile(
        snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    match outcome.derived.cards.iter().find(|card| &card.id == id) {
        Some(card) => card.state,
        None => panic!("the explicitly Raised detached Session must have a Card"),
    }
}

#[test]
fn a_reused_positive_row_outlives_the_process_until_a_fresh_absence() {
    let (id, reused_positive, tracking) = detached_world(SampleReach::Reused, true);
    assert_ne!(
        state_of(&id, &reused_positive, tracking.clone()),
        CardState::Dead,
        "the retained positive row remains liveness even after the process itself has exited"
    );
    let (_, fresh_absence, _) = detached_world(SampleReach::Fresh, false);
    assert_eq!(state_of(&id, &fresh_absence, tracking), CardState::Dead);
}

#[test]
fn a_new_session_absent_from_an_older_reused_sample_stays_non_dead() {
    let (id, reused_absence, tracking) = detached_world(SampleReach::Reused, false);
    assert_ne!(
        state_of(&id, &reused_absence, tracking),
        CardState::Dead,
        "an old sample cannot answer a new Session's liveness question"
    );
}

#[test]
fn fresh_per_tty_absence_can_still_settle_a_paned_session_during_discovery_reuse() {
    let (id, mut snapshot, tracking) = detached_world(SampleReach::Reused, false);
    snapshot.panes.push(PaneObservation {
        is_active: true,
        pane: PaneId::new(9),
        tab: TabId::new(1),
        window: WindowId::new(1),
        workspace: DEFAULT_WORKSPACE.to_owned(),
        cwd: Some(PathBuf::from("/work/detached")),
        tty: Some(TtyName::new("ttys009".to_owned())),
        tab_title: None,
        pane_title: None,
        is_zoomed: false,
    });
    let mut events = FoldedEvents::new();
    events.absorb(HookEvent {
        harness: HookHarness::Known(HarnessKind::ClaudeCode),
        session: id.session.clone(),
        kind: HookEventKind::SessionStart,
        cwd: PathBuf::from("/work/detached"),
        pane: Some(PaneId::new(9)),
        at: Timestamp::new(100),
        position: DeliveryIndex::new(1),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    });

    let outcome = reconcile(
        &snapshot,
        &events,
        tracking.clone(),
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    let card = outcome
        .derived
        .cards
        .iter()
        .find(|card| card.id == id)
        .unwrap_or_else(|| panic!("the explicitly Raised Session must have a Card"));
    assert_eq!(
        card.state,
        CardState::Dead,
        "fresh per-tty absence must not inherit tty-less discovery's reuse window"
    );

    snapshot.processes_reach = PortReach::Unreadable {
        expected: "the tty-less process listing".to_owned(),
        found: "fixture failure".to_owned(),
    };
    let failed_discovery = reconcile(
        &snapshot,
        &events,
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    let card = failed_discovery
        .derived
        .cards
        .iter()
        .find(|card| card.id == id)
        .unwrap_or_else(|| panic!("the explicitly Raised Session must have a Card"));
    assert_eq!(
        card.state,
        CardState::Dead,
        "a failed tty-less retry must not erase the fresh per-tty answer"
    );
}

#[test]
fn discovery_decision_has_no_world_precondition() {
    let worlds = [
        "no cards",
        "every card paned",
        "paneless raised",
        "mux unreadable",
    ];
    for _world in worlds {
        let cadence = SuccessfulCadence::<Vec<u32>>::new(DISCOVERY_INTERVAL_MILLIS);
        assert_eq!(
            cadence.decide(ElapsedMillis::new(0)),
            CadenceDecision::Probe
        );
    }
}

#[test]
fn no_op_and_batched_keys_each_end_at_the_same_successful_redraw_attempt() {
    let records = FrameBatch::new(vec![
        HandledKey {
            event_at: Timestamp::new(10),
            handled_at: ElapsedMillis::new(2),
        },
        HandledKey {
            event_at: Timestamp::new(11),
            handled_at: ElapsedMillis::new(3),
        },
    ])
    .redrawn(ElapsedMillis::new(7));
    assert_eq!(records.len(), 2);
    assert!(records.into_iter().all(|record| matches!(
        record,
        TickTraceRecord::Key(agentlemancer_core::tick_schedule::KeyTrace {
            outcome: FrameOutcome::Drawn { .. },
            ..
        })
    )));
}

#[test]
fn quit_and_draw_failure_are_the_only_typed_no_frame_outcomes() {
    let key = HandledKey {
        event_at: Timestamp::new(1),
        handled_at: ElapsedMillis::new(1),
    };
    let quit = FrameBatch::new(vec![key]).quit();
    let failed = FrameBatch::new(vec![key]).draw_failed();
    assert!(matches!(&quit[..], [TickTraceRecord::Key(key)] if key.outcome == FrameOutcome::Quit));
    assert!(
        matches!(&failed[..], [TickTraceRecord::Key(key)] if key.outcome == FrameOutcome::DrawFailed)
    );
}

#[test]
fn trace_shutdown_completion_and_timeout_are_controlled_observations() {
    assert_eq!(trace_shutdown(true), TraceShutdown::Drained);
    assert_eq!(trace_shutdown(false), TraceShutdown::TimedOut);
}

#[test]
fn a_zoom_changes_the_world_so_a_gather_requested_before_it_is_dropped_and_replaced() {
    // `z` resizes agentlemancer's tab (`ADR-0033`): a listing taken before it reports the old
    // `is_zoomed` and widths, so it must not stand as the latest truth. Like a move, the zoom
    // advances the generation whether it succeeded or failed, once per batch.
    let mut schedule = TickSchedule::new();
    let zoom = [Command::SetZoom {
        pane: agentlemancer_core::ports::OwnPane::for_test(PaneId::new(4)),
        zoom: agentlemancer_core::ports::Zoom::In,
    }];
    for outcome in [CommandBatchOutcome::Succeeded, CommandBatchOutcome::Failed] {
        let before = schedule.generation().as_u64();
        schedule.finish_action_batch(ActionBatch::Attempted {
            commands: &zoom,
            outcome,
        });
        assert_eq!(schedule.generation().as_u64(), before + 1, "{outcome:?}");
    }

    let stale = request(&mut schedule, GatherCause::Tick);
    schedule.finish_action_batch(ActionBatch::Attempted {
        commands: &zoom,
        outcome: CommandBatchOutcome::Succeeded,
    });
    match schedule.complete(GatherEnvelope {
        request: stale,
        snapshot: "before the zoom",
    }) {
        GatherCompletion::DroppedStale { replacement, cache } => {
            assert_eq!(replacement.cause(), GatherCause::StaleReplacement);
            assert_eq!(replacement.generation(), schedule.generation());
            assert_eq!(cache, GatherCacheAction::Discard(stale.id()));
        }
        GatherCompletion::Accepted { .. } => panic!("a pre-zoom listing must not be accepted"),
    }
}
