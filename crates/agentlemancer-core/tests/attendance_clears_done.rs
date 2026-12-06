//! Arc 14, criteria 3, 4 and 16, as `ADR-0041` amends them — **attendance** clears Done: a
//! completed agentlemancer Jump or a **read** (a click on one of the Card's rows, `Reach::Read`). Every
//! other reach clears nothing, and so does every focus reading: a focused pane no longer clears a
//! Done, because `list-clients` keeps naming a pane after its window lost OS focus. A clear writes
//! the maximum of the existing mark, the tick's `now` and the cleared edge's stamp.
//!
//! RENAMED from `focus_clears_done.rs` (`ADR-0041`): its focus and zoom tests became the focus
//! test below, its look tests read.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionListing, TickId, Timestamp, TrackingState,
};
use agentlemancer_core::events_fold::{DeliveryIndex, FoldedEvents, HookEvent};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    Evidence, FocusReading, HarnessObservation, HarnessReach, PaneObservation, Pid,
    ProcessObservation, SessionSignal, SignalSource,
};
use agentlemancer_core::reconcile::{
    PortReach, Reach, Reached, Reconciled, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::screen::ScreenObservation;
use agentlemancer_core::tick_schedule::SampleReach;

mod support;

use support::{NOW, PANE, PID, PROJ, TAB, ago, claude, event, pane, process, state_of};

/// One Session on one pane: everything one tick observed, as plain data.
struct World {
    now: i64,
    sessions: Vec<(CardId, u64, u64)>,
    panes: Vec<PaneObservation>,
    processes: Vec<ProcessObservation>,
    events: FoldedEvents,
    screens: Vec<ScreenObservation>,
    focus: FocusReading,
    /// Completed Jumps since the last tick.
    attended: Vec<CardId>,
    /// Every other completed action that reached a pane since the last tick.
    reached: Vec<Reached>,
    delivery_watermark: Option<BTreeMap<CardId, DeliveryIndex>>,
    tracking: TrackingState,
    rules: RuleSet,
}

impl World {
    /// `sessions` are `(card, pane, pid)`: each catalogued, its pid named by a fresh status file
    /// and running on its pane's tty — alive, with nothing said about what it is doing.
    fn new(sessions: &[(CardId, u64, u64)]) -> Self {
        let mut panes = Vec::new();
        let mut processes = Vec::new();
        for (id, pane_id, pid) in sessions {
            let tty = format!("ttys{pane_id:03}");
            panes.push(pane(*pane_id, TAB, &tty, None, false));
            let command = match id.harness {
                HarnessKind::ClaudeCode => "claude",
                HarnessKind::Opencode => "opencode",
                HarnessKind::Omp => "omp",
            };
            processes.push(process(
                u32::try_from(*pid).unwrap_or(PID),
                &tty,
                Some(id.harness),
                command,
            ));
        }
        Self {
            now: NOW,
            sessions: sessions.to_vec(),
            panes,
            processes,
            events: FoldedEvents::new(),
            screens: Vec::new(),
            focus: FocusReading::NoClients,
            attended: Vec::new(),
            reached: Vec::new(),
            delivery_watermark: None,
            tracking: TrackingState::default(),
            rules: RuleSet::new(Vec::new()),
        }
    }

    /// The ordinary single Claude Code Session `s1` on pane 1.
    fn one_claude() -> Self {
        Self::new(&[(claude("s1"), PANE, u64::from(PID))])
    }

    fn absorb(&mut self, event: HookEvent) {
        self.events.absorb(event);
    }

    /// `kind` for the first Session, from its own pane.
    fn hook(&mut self, kind: &str, at: i64, position: u64) {
        let (id, pane_id, _) = self.sessions[0].clone();
        self.events.absorb(event(&id, kind, at, position, pane_id));
    }

    fn snapshot(&self) -> TickSnapshot {
        let mut programs: BTreeMap<HarnessKind, HarnessObservation> = BTreeMap::new();
        for (id, _pane, pid) in &self.sessions {
            let observation = programs
                .entry(id.harness)
                .or_insert_with(|| HarnessObservation {
                    harness: id.harness,
                    at: Timestamp::new(self.now),
                    reach: HarnessReach::Read,
                    sessions: Vec::new(),
                    signals: Vec::new(),
                    skipped: Vec::new(),
                    lineage: Vec::new(),
                    non_sessions: Vec::new(),
                });
            observation.sessions.push(SessionListing {
                id: id.clone(),
                title: id.session.as_str().to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(PROJ),
                last_active: Some(Timestamp::new(self.now)),
            });
            observation.signals.push(SessionSignal {
                session: id.session.clone(),
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(self.now - 1_000)),
                evidence: Evidence::Process {
                    pid: Pid::new(u32::try_from(*pid).unwrap_or(PID)),
                },
            });
        }
        TickSnapshot {
            tick: TickId::new(7),
            now: Timestamp::new(self.now),
            panes: self.panes.clone(),
            panes_reach: PortReach::Read,
            processes: self.processes.clone(),
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: programs.into_values().collect(),
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: LineageResolution::default(),
            screens: self.screens.clone(),
            focus: self.focus,
            attended: self
                .attended
                .iter()
                .map(|card| Reached {
                    card: card.clone(),
                    by: Reach::Jump,
                })
                .chain(self.reached.iter().cloned())
                .collect(),
            delivery_watermark: self.delivery_watermark.clone(),
            plain_folders: std::collections::BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    /// One reconcile; the world's tracking becomes the result's, as the shell's loop does.
    fn tick(&mut self) -> Reconciled {
        let outcome = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &self.rules,
        );
        self.tracking = outcome.tracking.clone();
        outcome
    }

    /// The shell's two-pass tick: a first pass with no screens, a second with `screens`, chained
    /// on the first pass's own tracking and merged exactly as `run.rs` merges them.
    fn two_pass(&mut self, screens: Vec<ScreenObservation>) -> (Reconciled, Reconciled) {
        let saved = std::mem::take(&mut self.screens);
        let first = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &self.rules,
        );
        self.screens = screens;
        let second = reconcile(
            &self.snapshot(),
            &self.events,
            first.tracking.clone(),
            &self.rules,
        );
        let _ = saved;
        let merged = first.clone().merge(second);
        self.tracking = merged.tracking.clone();
        (first, merged)
    }
}

use agentlemancer_core::domain::TrackingStateParts;
use std::collections::BTreeSet;

const A: u64 = 1;
const B: u64 = 2;

fn tracking(marks: &[(CardId, i64)], tracked: &[CardId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: tracked.iter().cloned().collect(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: marks
            .iter()
            .map(|(id, at)| (id.clone(), Timestamp::new(*at)))
            .collect(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

/// Two Claude Sessions in one tab, `a` on pane 1 and `b` on pane 2, each having ended a turn
/// nobody has looked at: both read Done.
fn two_done_in_one_tab() -> World {
    let mut world = World::new(&[
        (claude("a"), A, u64::from(PID)),
        (claude("b"), B, u64::from(PID) + 1),
    ]);
    world.delivery_watermark = Some(BTreeMap::new());
    for (id, pane_id) in [(claude("a"), A), (claude("b"), B)] {
        world.absorb(event(&id, "UserPromptSubmit", ago(30_000), 1, pane_id));
        world.absorb(event(&id, "Stop", ago(5_000), 2, pane_id));
    }
    world
}

fn one_done() -> World {
    let mut world = World::one_claude();
    world.delivery_watermark = Some(BTreeMap::new());
    world.hook("UserPromptSubmit", ago(30_000), 1);
    world.hook("Stop", ago(5_000), 2);
    world
}

impl World {
    /// One tick with `cards` read (`Reach::Read`) since the last one; the reads are spent.
    fn tick_reading(&mut self, cards: &[CardId]) -> Reconciled {
        self.reached = cards
            .iter()
            .map(|card| Reached {
                card: card.clone(),
                by: Reach::Read,
            })
            .collect();
        let outcome = self.tick();
        self.reached.clear();
        outcome
    }
}

// ---- criterion 3, ADR-0041: a read clears ------------------------------------------------------

#[test]
fn a_read_clears_done_to_idle_and_writes_its_mark() {
    let id = claude("s1");
    let mut world = one_done();
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));

    let cleared = world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(state_of(&cleared, &id), Some(CardState::Idle));
    assert!(cleared.changed);
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
}

#[test]
fn a_read_of_one_card_attends_that_card_only() {
    let mut world = two_done_in_one_tab();
    assert_eq!(state_of(&world.tick(), &claude("a")), Some(CardState::Done));
    let outcome = world.tick_reading(&[claude("b")]);
    assert_eq!(state_of(&outcome, &claude("a")), Some(CardState::Done));
    assert_eq!(state_of(&outcome, &claude("b")), Some(CardState::Idle));
}

/// `ADR-0041`: no focus reading clears a Done — not the Card's own pane, not a pane beside it in
/// its tab, zoomed or not, and no absence either — and none writes a mark.
#[test]
fn no_focus_reading_clears_done_not_even_the_cards_own_pane() {
    let readings = [
        FocusReading::Known(PaneId::new(A)),
        FocusReading::Known(PaneId::new(B)),
        FocusReading::Known(PaneId::new(77)),
        FocusReading::NoClients,
        FocusReading::NoFocusField,
        FocusReading::Ambiguous,
        FocusReading::Unreachable,
    ];
    for zoomed in [false, true] {
        for focus in readings {
            let mut world = two_done_in_one_tab();
            world.panes[0].is_zoomed = zoomed;
            // A first tick settles first-start adoption and the orders; the next is the one judged.
            world.tick();
            world.focus = focus;
            let outcome = world.tick();
            for card in [claude("a"), claude("b")] {
                assert_eq!(
                    state_of(&outcome, &card),
                    Some(CardState::Done),
                    "{focus:?}, zoomed {zoomed}: {card:?}"
                );
                assert_eq!(world.tracking.seen(&card), None, "{focus:?}: no mark");
            }
            assert!(!outcome.changed, "{focus:?}: a focus is never a look");
        }
    }
}

#[test]
fn a_turn_that_ends_while_its_own_pane_is_focused_shows_done() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.delivery_watermark = Some(BTreeMap::new());
    world.focus = FocusReading::Known(PaneId::new(PANE));
    world.hook("UserPromptSubmit", ago(30_000), 1);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Busy));
    world.hook("Stop", ago(500), 2);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
}

#[test]
fn a_repeat_clear_moves_the_mark_forward_only() {
    let id = claude("s1");
    let mut world = one_done();
    world.now = NOW - 2_000;
    world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW - 2_000)));

    // A newer turn ends; the second clear keeps the later mark.
    world.now = NOW;
    world.hook("UserPromptSubmit", NOW - 1_500, 3);
    world.hook("Stop", NOW - 1_000, 4);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
    world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
}

#[test]
fn reading_a_card_that_is_not_done_writes_nothing_and_flips_nothing() {
    let id = claude("s1");
    let mut world = one_done();
    world.tracking = tracking(&[(id.clone(), NOW)], std::slice::from_ref(&id));
    // A first tick settles the Crypt and card orders, so the read's tick has nothing else to write.
    world.tick();
    let outcome = world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
    assert!(!outcome.changed, "an equal or later mark changes nothing");
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
}

/// The mark is written only when a Done clears (A4) — never because a seen Card was read.
/// Unlike the test above, the existing mark is *earlier* than the tick's clock (but at or after
/// the edge), so a read that wrongly rewrote it would move it to `max(mark, now, edge) = now` and
/// report `changed`: state.json rewritten every tick a read, already-seen Card sits Idle.
/// (Operator saboteur pass, 2026-10-12: moving the unseen gate behind the look test stayed green.)
#[test]
fn reading_an_already_seen_card_never_rewrites_its_earlier_mark() {
    let id = claude("s1");
    let mut world = one_done();
    world.tracking = tracking(&[(id.clone(), ago(2_000))], std::slice::from_ref(&id));
    world.tick();
    for _ in 0..2 {
        let outcome = world.tick_reading(std::slice::from_ref(&id));
        assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
        assert!(!outcome.changed, "a seen Card read writes nothing");
        assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(ago(2_000))));
    }
}

/// The same for a Card with no mark whose edge the delivery watermark reads as seen: reading it
/// must not mint a mark for a Card that was never Done.
#[test]
fn reading_a_card_seen_by_the_watermark_mints_no_mark() {
    let id = claude("s1");
    let mut world = one_done();
    world.delivery_watermark = Some(BTreeMap::from([(id.clone(), DeliveryIndex::new(2))]));
    world.tick();
    for _ in 0..2 {
        let outcome = world.tick_reading(std::slice::from_ref(&id));
        assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
        assert!(!outcome.changed, "a seen Card read writes nothing");
        assert_eq!(
            world.tracking.seen(&id),
            None,
            "no mark for a Card that was never Done"
        );
    }
}

#[test]
fn no_clear_ever_writes_an_earlier_mark() {
    // An existing mark ahead of the tick's clock (a previous future-edge clear), and a newer
    // edge still within the skew tolerance: the clear may only move the mark to that edge.
    let id = claude("s1");
    let mut world = World::one_claude();
    world.tracking = tracking(&[(id.clone(), NOW + 1_800)], std::slice::from_ref(&id));
    world.hook("UserPromptSubmit", NOW - 30_000, 1);
    world.hook("Stop", NOW + 1_900, 2);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
    world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW + 1_900)));
}

#[test]
fn the_two_pass_tick_cannot_undo_a_clear() {
    let id = claude("s1");
    let mut world = one_done();
    world.reached = vec![Reached {
        card: id.clone(),
        by: Reach::Read,
    }];
    let (first, merged) = world.two_pass(Vec::new());
    assert!(first.changed, "the first pass cleared");
    assert_eq!(first.tracking.seen(&id), Some(Timestamp::new(NOW)));
    assert!(merged.changed, "`changed` still reports a pass-1 clear");
    assert_eq!(merged.tracking.seen(&id), Some(Timestamp::new(NOW)));
    assert_eq!(state_of(&merged, &id), Some(CardState::Idle));
}

#[test]
fn a_pass_that_clears_nothing_keeps_every_mark_it_was_handed() {
    let id = claude("s1");
    let stranger = claude("not-here-this-tick");
    let mut world = World::one_claude();
    world.tracking = tracking(
        &[(id.clone(), ago(1_000)), (stranger.clone(), ago(9_000))],
        std::slice::from_ref(&id),
    );
    world.tick();
    let outcome = world.tick();
    assert_eq!(outcome.tracking.seen(&id), Some(Timestamp::new(ago(1_000))));
    assert_eq!(
        outcome.tracking.seen(&stranger),
        Some(Timestamp::new(ago(9_000))),
        "a mark for a Card absent this tick is never forgotten"
    );
    assert!(!outcome.changed);
}

#[test]
fn a_read_future_edge_stays_cleared_whatever_the_focus_does_after() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.delivery_watermark = Some(BTreeMap::new());
    world.hook("UserPromptSubmit", NOW - 30_000, 1);
    world.hook("Stop", NOW + 1_500, 2);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
    assert_eq!(
        state_of(&world.tick_reading(std::slice::from_ref(&id)), &id),
        Some(CardState::Idle)
    );
    for (step, focus) in [
        FocusReading::NoClients,
        FocusReading::Known(PaneId::new(99)),
        FocusReading::Known(PaneId::new(PANE)),
        FocusReading::Ambiguous,
    ]
    .into_iter()
    .enumerate()
    {
        world.focus = focus;
        world.now = NOW + 200 * (i64::try_from(step).unwrap_or(0) + 1);
        assert_eq!(
            state_of(&world.tick(), &id),
            Some(CardState::Idle),
            "{focus:?}"
        );
    }
}

// ---- criterion 16: attendance is a Jump or a read ------------------------------------------------

#[test]
fn a_completed_jump_clears_done() {
    let id = claude("s1");
    let mut world = one_done();
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
    world.attended = vec![id.clone()];
    let outcome = world.tick();
    assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
    assert!(outcome.changed);
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
}

#[test]
fn a_jump_to_one_card_attends_that_card_only() {
    let mut world = two_done_in_one_tab();
    world.attended = vec![claude("b")];
    let outcome = world.tick();
    assert_eq!(state_of(&outcome, &claude("a")), Some(CardState::Done));
    assert_eq!(state_of(&outcome, &claude("b")), Some(CardState::Idle));
}

/// Criterion 16 (Q7 seq 4, `ADR-0041`): a Call, a Portal arrival, a Banish and an arming each
/// reach the Card's pane — the shell records every one — and each clears nothing, alone or all
/// together, writing no mark; only a completed Jump and a read are attendance.
#[test]
fn call_portal_arrival_banish_and_arming_clear_nothing_and_only_jump_and_read_attend() {
    let id = claude("s1");
    let not_looking = [Reach::Call, Reach::PortalArrival, Reach::Banish, Reach::Arm];
    for by in not_looking {
        let mut world = one_done();
        // A first tick settles the Crypt and card orders, so the reached tick has nothing else
        // to write.
        assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
        world.reached = vec![Reached {
            card: id.clone(),
            by,
        }];
        let outcome = world.tick();
        assert_eq!(state_of(&outcome, &id), Some(CardState::Done), "{by:?}");
        assert!(!outcome.changed, "{by:?} writes nothing");
        assert_eq!(world.tracking.seen(&id), None, "{by:?} writes no mark");
    }

    let mut world = one_done();
    world.reached = not_looking
        .iter()
        .map(|by| Reached {
            card: id.clone(),
            by: *by,
        })
        .collect();
    assert_eq!(
        state_of(&world.tick(), &id),
        Some(CardState::Done),
        "all four together are still not a look"
    );
    let outcome = world.tick_reading(std::slice::from_ref(&id));
    assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
}
