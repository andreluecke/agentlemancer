//! ADR-0028 (stale-argv items 1, 2 and 4): the open-file owner of an
//! omp pid decides that pid's Session for **every** channel, the hook channel included.
//!
//! Stale-argv items 1, 2 and 4 (ADR-0028): an `OmpFd` signal names the Session a pid owns *now*;
//! `names_session` is a stale hint the fd overrides. QA's composition — pid 123 with stale argv A,
//! an earlier `session_start`/`agent_end` for A on pane 7, and the current fd owner B — left A
//! `Idle` holding pane 7 and agent pid 123 (so Slay on A could signal B's process), or, with B
//! catalogued, made A and B contest the pane so neither got it. The proven owner gets the pane and
//! the process; the Session the process moved away from keeps neither, and no hook claim on the
//! pane's tty keeps it alive off another Session's process.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId,
    Timestamp, TrackingState, TrackingStateParts, WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, PaneObservation, Pid,
    ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{PortReach, TickSnapshot, TtyProcessReach, reconcile};
use agentlemancer_core::tick_schedule::SampleReach;

const NOW: i64 = 1_000_000;
const PANE: u64 = 7;
const PID: u32 = 123;
const TTY: &str = "pts/7";
const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

fn omp(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Omp,
        session: SessionId::new(session.to_owned()),
    }
}

fn folder() -> PathBuf {
    PathBuf::from("/work/proj")
}

fn listing(id: &CardId) -> SessionListing {
    SessionListing {
        id: id.clone(),
        title: id.session.as_str().to_owned(),
        title_is_derived: false,
        folder: folder(),
        last_active: Some(Timestamp::new(NOW - 60_000)),
    }
}

/// One omp hook event for `session` on pane 7, as the generated extension reports it.
fn hook(session: &str, kind: HookEventKind, position: u64, at: i64) -> HookEvent {
    HookEvent {
        harness: HookHarness::Known(HarnessKind::Omp),
        session: SessionId::new(session.to_owned()),
        kind,
        cwd: folder(),
        pane: Some(PaneId::new(PANE)),
        at: Timestamp::new(at),
        position: DeliveryIndex::new(position),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    }
}

/// QA's composition. `b_catalogued` decides whether the fd owner B has a depth-2 file this tick.
fn world(b_catalogued: bool) -> (TickSnapshot, FoldedEvents, TrackingState) {
    let (a, b) = (omp(A), omp(B));
    let mut events = FoldedEvents::new();
    // A's own earlier statements about pane 7: it started there and finished a turn (Idle).
    events.absorb(hook(A, HookEventKind::OmpSessionStart, 1, NOW - 5_000));
    events.absorb(hook(A, HookEventKind::OmpAgentEnd, 2, NOW - 4_000));

    let mut sessions = vec![listing(&a)];
    if b_catalogued {
        sessions.push(listing(&b));
    }
    let snapshot = TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: vec![PaneObservation {
            is_active: false,
            pane: PaneId::new(PANE),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(folder()),
            tty: Some(TtyName::new(TTY.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }],
        panes_reach: PortReach::Read,
        // The interactive omp on pane 7's tty, its kernel argv still naming A (`omp --resume A`):
        // an in-process switch rewrote nothing the process table shows.
        processes: vec![ProcessObservation {
            pid: Pid::new(PID),
            tty: Some(TtyName::new(TTY.to_owned())),
            command: "omp".to_owned(),
            args: format!("omp --resume {A}"),
            harness: Some(HarnessKind::Omp),
            forwards_sessions: false,
            names_session: Some(a.clone()),
        }],
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::from_failures(BTreeMap::new()),
        ttyless_processes_reach: SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::Omp,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions,
            // The pid's one open depth-2 session file is B's: B is the current owner.
            signals: vec![SessionSignal {
                session: SessionId::new(B.to_owned()),
                source: SignalSource::OmpFd,
                observed_at: Some(Timestamp::new(NOW)),
                evidence: Evidence::Process { pid: Pid::new(PID) },
            }],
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
    let mut tracked = BTreeSet::from([a]);
    if b_catalogued {
        tracked.insert(b);
    }
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked,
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

fn card<'a>(cards: &'a [Card], session: &str) -> Option<&'a Card> {
    cards.iter().find(|card| card.id == omp(session))
}

/// The Session the process moved away from keeps no pane, no process and no life off it: Slay
/// on A can never reach B's process. Shared by both shapes of the composition.
fn assert_a_holds_nothing_of_bs_process(cards: &[Card]) {
    let Some(a) = card(cards, A) else {
        panic!("A is tracked, so it must still have a Card: {cards:#?}");
    };
    assert_eq!(
        a.pane
            .as_ref()
            .map(agentlemancer_core::domain::VerifiedPane::pane),
        None,
        "A's stale hook claim on pane 7 must not give it the pane B's process owns: {a:#?}"
    );
    assert_eq!(
        a.agent
            .as_ref()
            .map(agentlemancer_core::domain::AttributedProcess::pid),
        None,
        "A must not be attributed pid {PID}: Slay on A would signal B's process: {a:#?}"
    );
    assert_eq!(
        a.state,
        CardState::Dead,
        "A's only evidence of life was pid {PID}'s tty, and that process is B's now: {a:#?}"
    );
}

/// B has no depth-2 file this tick (an uncatalogued switch target, stale-argv item 4): no Card
/// is minted for B, and A is unlinked from the pid on the hook channel as well as on argv.
#[test]
fn a_stale_hook_claim_does_not_keep_the_old_session_on_an_uncatalogued_owners_process() {
    let (snapshot, events, tracking) = world(false);
    let outcome = reconcile(
        &snapshot,
        &events,
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    let cards = &outcome.derived.cards;
    assert!(
        card(cards, B).is_none(),
        "an fd owner absent from the Catalog never mints a Card: {cards:#?}"
    );
    assert_a_holds_nothing_of_bs_process(cards);
}

/// B is catalogued: the pane and the process go to the proven owner B instead of being lost to
/// a contest with A's stale hook claim.
#[test]
fn the_proven_fd_owner_gets_the_pane_a_stale_hook_claim_contests() {
    let (snapshot, events, tracking) = world(true);
    let outcome = reconcile(
        &snapshot,
        &events,
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    let cards = &outcome.derived.cards;
    let Some(b) = card(cards, B) else {
        panic!("B is catalogued and tracked, so it must have a Card: {cards:#?}");
    };
    assert_eq!(
        b.pane
            .as_ref()
            .map(agentlemancer_core::domain::VerifiedPane::pane),
        Some(PaneId::new(PANE)),
        "the fd-proven owner B is the Session living in pane 7: {b:#?}"
    );
    assert_eq!(
        b.agent
            .as_ref()
            .map(agentlemancer_core::domain::AttributedProcess::pid),
        Some(Pid::new(PID)),
        "pid {PID} is B's process: {b:#?}"
    );
    assert_ne!(b.state, CardState::Dead, "B's process is alive: {b:#?}");
    assert_a_holds_nothing_of_bs_process(cards);
}
