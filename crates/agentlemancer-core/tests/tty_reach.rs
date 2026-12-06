//! Arc 6, `R55-CORE-001`: the per-tty liveness listing's reach is **keyed by tty**, so one
//! pane's failed `ps` answers for that pane and for nobody else.
//!
//! The witness the arc-6 review named and the shipped code did not have: a tick in which *this*
//! Card's tty was inspected successfully while *another* pane's tty failed. The Card whose
//! process is absent on its own freshly-read tty reads `Dead`; the Card on the failed tty does
//! not, and the two answers are decided by which tty each Card's pane sits on rather than by any
//! aggregate over the listing.
//!
//! Both directions are driven, with the failing tty swapped between them, because a rule that
//! read the wrong tty — or the first entry, or a fold — would still pass one of them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, CardState, DegradedSurface, HarnessKind, PaneId, SessionId, SessionListing,
    StateReason, TabId, TickId, Timestamp, TrackingState, TrackingStateParts, WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, HarnessObservation, HarnessReach, PaneObservation, TtyName,
};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
use agentlemancer_core::tick_schedule::SampleReach;

const NOW: i64 = 100;

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn folder(session: &str) -> PathBuf {
    PathBuf::from(format!("/work/{session}"))
}

fn pane(id: u64, tty: &str, cwd: &Path) -> PaneObservation {
    PaneObservation {
        is_active: false,
        pane: PaneId::new(id),
        tab: TabId::new(1),
        window: WindowId::new(1),
        workspace: DEFAULT_WORKSPACE.to_owned(),
        cwd: Some(cwd.to_path_buf()),
        tty: Some(TtyName::new(tty.to_owned())),
        tab_title: None,
        pane_title: None,
        is_zoomed: false,
    }
}

fn claimed(events: &mut FoldedEvents, id: &CardId, pane: u64, position: u64) {
    events.absorb(HookEvent {
        harness: HookHarness::Known(HarnessKind::ClaudeCode),
        session: id.session.clone(),
        kind: HookEventKind::SessionStart,
        cwd: folder(id.session.as_str()),
        pane: Some(PaneId::new(pane)),
        at: Timestamp::new(NOW),
        position: DeliveryIndex::new(position),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    });
}

/// Two tracked Sessions, each with a hook-claimed pane of its own, on its own tty, and no live
/// process anywhere — the shape Rule D settles from an absence.
///
/// `failing_tty` is the one tty the per-tty listing could not read this tick. The whole-table
/// reach degrades with it, exactly as `gather` computes it, which is what makes this a *mixed*
/// reach rather than two separate ticks.
fn mixed_reach_world(
    failing_tty: &str,
    discovery: SampleReach,
) -> (TickSnapshot, FoldedEvents, TrackingState) {
    let (a, b) = (card("alpha"), card("bravo"));
    let mut events = FoldedEvents::new();
    claimed(&mut events, &a, 1, 1);
    claimed(&mut events, &b, 2, 2);

    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: vec![
            pane(1, "ttys001", &folder("alpha")),
            pane(2, "ttys002", &folder("bravo")),
        ],
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        // One tty failed, so the folded whole-table reach is degraded — and must not be what
        // either Card is answered by.
        processes_reach: PortReach::Unreadable {
            expected: "the processes on all 2 inspected ttys (1 unreadable), and the tty-less ones"
                .to_owned(),
            found: "ps: illegal option".to_owned(),
        },
        tty_processes_reach: TtyProcessReach::from_failures(BTreeMap::from([(
            TtyName::new(failing_tty.to_owned()),
            "ps: illegal option".to_owned(),
        )])),
        ttyless_processes_reach: discovery,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: vec![
                SessionListing {
                    id: a.clone(),
                    title: "alpha".to_owned(),
                    title_is_derived: false,
                    folder: folder("alpha"),
                    last_active: Some(Timestamp::new(NOW)),
                },
                SessionListing {
                    id: b.clone(),
                    title: "bravo".to_owned(),
                    title_is_derived: false,
                    folder: folder("bravo"),
                    last_active: Some(Timestamp::new(NOW)),
                },
            ],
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
        tracked: BTreeSet::from([a, b]),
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
    (snapshot, events, tracking)
}

fn state_and_reason(
    id: &CardId,
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    tracking: TrackingState,
) -> (CardState, StateReason) {
    let outcome = reconcile(
        snapshot,
        events,
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    match outcome.derived.cards.iter().find(|card| &card.id == id) {
        Some(card) => (card.state, card.reason),
        None => panic!("every tracked Session in this world must have a Card"),
    }
}

/// The witness: `bravo`'s tty failed, `alpha`'s did not, and only `alpha` may be settled.
#[test]
fn a_failure_on_another_panes_tty_does_not_hold_this_card_out_of_dead() {
    let (snapshot, events, tracking) = mixed_reach_world("ttys002", SampleReach::Fresh);

    assert_eq!(
        state_and_reason(&card("alpha"), &snapshot, &events, tracking.clone()).0,
        CardState::Dead,
        "alpha's own tty was inspected and answered; a failure on bravo's tty is not an answer \
         about alpha and must not hold it out of Dead"
    );
    assert_eq!(
        state_and_reason(&card("bravo"), &snapshot, &events, tracking),
        (
            CardState::Unknown,
            StateReason::ReachDegraded {
                surface: DegradedSurface::ProcessTable,
            }
        ),
        "bravo's own tty could not be read, so its absence proves nothing"
    );
}

/// The same tick with the failure swapped: the answer follows the tty, not the row order.
#[test]
fn the_settled_card_is_the_one_whose_own_tty_answered() {
    let (snapshot, events, tracking) = mixed_reach_world("ttys001", SampleReach::Fresh);

    assert_eq!(
        state_and_reason(&card("bravo"), &snapshot, &events, tracking.clone()).0,
        CardState::Dead,
        "bravo's own tty answered this time"
    );
    assert_eq!(
        state_and_reason(&card("alpha"), &snapshot, &events, tracking).0,
        CardState::Unknown,
        "alpha's own tty is the failed one now"
    );
}

/// The keying is independent of discovery's cadence: a paned Card is answered by its own tty
/// whether the tty-less listing was sampled afresh this gather or reused (D5/D6).
#[test]
fn keying_holds_while_tty_less_discovery_is_reused() {
    let (snapshot, events, tracking) = mixed_reach_world("ttys002", SampleReach::Reused);

    assert_eq!(
        state_and_reason(&card("alpha"), &snapshot, &events, tracking.clone()).0,
        CardState::Dead,
        "the per-tty listing runs on every gather, so alpha's own tty still answers"
    );
    assert_eq!(
        state_and_reason(&card("bravo"), &snapshot, &events, tracking).0,
        CardState::Unknown,
        "and bravo's own tty still does not"
    );
}
