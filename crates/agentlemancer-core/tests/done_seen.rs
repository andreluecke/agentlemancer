//! Arc 14, criteria 1, 2, 5 and 41 — Done's derivation and the seen test (`ADR-0029`).
//!
//! Done is Idle plus *unseen*: a turn-end edge (the first `Finished` of the trailing run of
//! `Finished` transitions) whose stamp postdates the Session's seen mark, or — for a Card with no
//! mark — whose delivery position sits after that Card's process-local delivery watermark.
//! Every world here is plain data through the real `reconcile`; nothing is mocked.

use std::collections::BTreeMap;

use agentlemancer_core::domain::{CardId, CardState, HarnessKind, Timestamp, TrackingState};
use agentlemancer_core::events_fold::{DeliveryIndex, HookEvent};

mod support;

use support::{NOW, PANE, PID, World, ago, card, claude, event, state_of};

use agentlemancer_core::domain::TrackingStateParts;
use std::collections::BTreeSet;

/// Tracking that records `marks` and nothing else.
fn marked(marks: &[(CardId, i64)]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: marks.iter().map(|(id, _)| id.clone()).collect(),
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

/// A watermark captured with no delivery for any Card: every edge delivered later is unseen.
fn empty_watermark() -> BTreeMap<CardId, DeliveryIndex> {
    BTreeMap::new()
}

/// A turn that ran and ended: `UserPromptSubmit` at line 1, `Stop` at line 2, `finished_at`.
fn finished_turn(world: &mut World, finished_at: i64) {
    world.hook("UserPromptSubmit", finished_at - 20_000, 1);
    world.hook("Stop", finished_at, 2);
}

/// A restart: the persisted tracking reloaded, the retained events re-folded, no watermark yet.
fn restarted(world: &World) -> World {
    let mut again = World::one_claude();
    again.now = world.now;
    again.events = world.events.clone();
    again.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: world.tracking.tracked(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: world.tracking.seen_marks().clone(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    again
}

// ---- criterion 1: Done is alive ---------------------------------------------------------------

#[test]
fn done_counts_as_alive_for_burial_confirmation() {
    assert!(CardState::Done.is_alive());
}

#[test]
fn a_finished_turn_whose_agent_is_gone_is_dead_not_done() {
    let mut world = World::one_claude();
    world.processes.clear();
    world.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([claude("s1")]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    world.delivery_watermark = Some(empty_watermark());
    finished_turn(&mut world, ago(5_000));

    assert_eq!(
        state_of(&world.tick(), &claude("s1")),
        Some(CardState::Dead)
    );
}

#[test]
fn done_is_never_a_stand_in_for_unknown_or_for_idle() {
    // A live Card nothing was heard about is Unknown, never Done.
    let mut silent = World::one_claude();
    silent.delivery_watermark = Some(empty_watermark());
    assert_eq!(
        state_of(&silent.tick(), &claude("s1")),
        Some(CardState::Unknown)
    );

    // A turn the operator already saw (its mark is at the edge) is Idle, never Done.
    let mut seen = World::one_claude();
    seen.tracking = marked(&[(claude("s1"), ago(5_000))]);
    finished_turn(&mut seen, ago(5_000));
    assert_eq!(state_of(&seen.tick(), &claude("s1")), Some(CardState::Idle));
}

// ---- criterion 2: the derivation table ----------------------------------------------------------

#[test]
fn idle_reached_from_a_busy_claim_nobody_looked_at_reads_done() {
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    world.hook("UserPromptSubmit", ago(30_000), 1);
    assert_eq!(
        state_of(&world.tick(), &claude("s1")),
        Some(CardState::Busy)
    );

    world.hook("Stop", ago(5_000), 2);
    let outcome = world.tick();
    assert_eq!(state_of(&outcome, &claude("s1")), Some(CardState::Done));
    assert!(
        !outcome.changed,
        "deriving Done writes nothing: marks move only on a clear"
    );
}

#[test]
fn idle_reached_from_a_waiting_claim_nobody_looked_at_reads_done() {
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    world.hook("PermissionRequest", ago(30_000), 1);
    world.hook("Stop", ago(5_000), 2);
    assert_eq!(
        state_of(&world.tick(), &claude("s1")),
        Some(CardState::Done)
    );
}

#[test]
fn a_real_finished_edge_after_unknown_still_reads_done_when_unseen() {
    // Q9: the turn ended and nobody looked; the prior state does not matter, the edge does.
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    world.hook("Stop", ago(5_000), 1);
    assert_eq!(
        state_of(&world.tick(), &claude("s1")),
        Some(CardState::Done)
    );
}

#[test]
fn a_first_sighting_with_no_edge_is_never_done() {
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    world.hook("SessionStart", ago(5_000), 1);
    assert_ne!(
        state_of(&world.tick(), &claude("s1")),
        Some(CardState::Done)
    );
}

#[test]
fn a_mark_that_predates_the_edge_and_a_later_clear_reads_idle_forever_after() {
    // The seen-arithmetic row (Q7 seq 2, 6b987081/M44's shape): mark 100 < edge 150, the look
    // clears at a later stamp, and nothing afterwards may move the mark back below the edge.
    // EDITED (ADR-0041): the look is a completed Jump; a focused pane no longer clears.
    let id = claude("s1");
    let mut world = World::one_claude();
    world.tracking = marked(&[(id.clone(), ago(60_000))]);
    finished_turn(&mut world, ago(10_000));
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));

    world.attended = vec![id.clone()];
    let cleared = world.tick();
    assert_eq!(state_of(&cleared, &id), Some(CardState::Idle));
    assert!(
        cleared.changed,
        "a clear is the one write the seen map gets"
    );
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));

    world.attended.clear();
    for later in 1..=3 {
        world.now = NOW + later * 1_000;
        assert_eq!(
            state_of(&world.tick(), &id),
            Some(CardState::Idle),
            "tick +{later}"
        );
        assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(NOW)));
    }
}

#[test]
fn an_edge_stamped_ahead_of_the_clearing_tick_stays_cleared_and_survives_a_restart() {
    // The future-edge row (Q7 seq 3, 6b987081/M46's shape): fresh within the skew tolerance,
    // Done-able, cleared by a look — the mark must reach the edge's own stamp.
    let id = claude("s1");
    let edge = NOW + 1_500;
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    finished_turn(&mut world, edge);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));

    world.attended = vec![id.clone()];
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Idle));
    assert_eq!(world.tracking.seen(&id), Some(Timestamp::new(edge)));

    world.attended.clear();
    for later in 1..=3 {
        world.now = NOW + later * 500;
        assert_eq!(
            state_of(&world.tick(), &id),
            Some(CardState::Idle),
            "tick +{later}"
        );
    }

    let mut again = restarted(&world);
    again.delivery_watermark = Some(empty_watermark());
    assert_eq!(
        state_of(&again.tick(), &id),
        Some(CardState::Idle),
        "the persisted mark and the retained record agree after a restart"
    );
}

#[test]
fn a_card_with_a_mark_is_seen_exactly_when_the_mark_is_at_or_after_the_edge() {
    let id = claude("s1");
    for (mark, expected) in [
        (ago(5_000), CardState::Idle),
        (ago(4_000), CardState::Idle),
        (ago(5_001), CardState::Done),
    ] {
        let mut world = World::one_claude();
        world.tracking = marked(&[(id.clone(), mark)]);
        // A captured watermark must not override a mark: the stamp test governs marked Cards.
        world.delivery_watermark = Some(BTreeMap::from([(id.clone(), DeliveryIndex::new(99))]));
        finished_turn(&mut world, ago(5_000));
        assert_eq!(state_of(&world.tick(), &id), Some(expected), "mark {mark}");
    }
}

#[test]
fn a_card_with_no_mark_is_seen_exactly_when_its_edge_sits_at_or_below_its_watermark() {
    let id = claude("s1");
    for (watermark, expected) in [
        // The edge's first `Finished` is line 2.
        (
            Some(BTreeMap::from([(id.clone(), DeliveryIndex::new(2))])),
            CardState::Idle,
        ),
        (
            Some(BTreeMap::from([(id.clone(), DeliveryIndex::new(3))])),
            CardState::Idle,
        ),
        (
            Some(BTreeMap::from([(id.clone(), DeliveryIndex::new(1))])),
            CardState::Done,
        ),
        (Some(BTreeMap::new()), CardState::Done),
        (None, CardState::Idle),
    ] {
        let mut world = World::one_claude();
        world.delivery_watermark = watermark.clone();
        finished_turn(&mut world, ago(5_000));
        assert_eq!(
            state_of(&world.tick(), &id),
            Some(expected),
            "{watermark:?}"
        );
    }
}

#[test]
fn a_watermark_is_never_compared_across_sessions() {
    // Another Session's huge position says nothing about this one's delivery.
    let id = claude("s1");
    let mut world = World::one_claude();
    world.delivery_watermark = Some(BTreeMap::from([(
        claude("someone-else"),
        DeliveryIndex::at(9, 9_999),
    )]));
    finished_turn(&mut world, ago(5_000));
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
}

#[test]
fn the_edge_is_stamped_by_the_first_finished_of_its_run() {
    // Two `Finished` with nothing between are one edge, stamped by the FIRST: a mark between the
    // two stamps is at or after the edge, so the Card is seen. Stamping by the last would read
    // it Done.
    let id = claude("s1");
    for (mark, expected) in [
        (ago(5_000), CardState::Idle),
        (ago(11_000), CardState::Done),
    ] {
        let mut world = World::one_claude();
        world.tracking = marked(&[(id.clone(), mark)]);
        world.hook("UserPromptSubmit", ago(30_000), 1);
        world.hook("Stop", ago(10_000), 2);
        world.hook("Stop", ago(1_000), 3);
        assert_eq!(state_of(&world.tick(), &id), Some(expected), "mark {mark}");
    }
}

// ---- criterion 5: the 60 s nag does not resurrect Done ---------------------------------------------

/// Claude Code's `idle_prompt` nag: a `Notification` whose note says so, folded as `Finished`.
fn idle_prompt(id: &CardId, at: i64, position: u64) -> HookEvent {
    HookEvent {
        note: Some("idle_prompt".to_owned()),
        ..event(id, "Notification", at, position, PANE)
    }
}

#[test]
fn the_idle_prompt_nag_after_a_cleared_done_leaves_the_card_idle() {
    let id = claude("s1");
    let stop_at = ago(70_000);
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    finished_turn(&mut world, stop_at);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));

    world.attended = vec![id.clone()];
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Idle));
    world.attended.clear();

    // Measured: the nag arrives at Stop + 60.01 s with nothing between.
    world.absorb(idle_prompt(&id, stop_at + 60_010, 3));
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Idle));
}

#[test]
fn the_first_finished_after_real_work_still_raises_done_after_a_nag() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.delivery_watermark = Some(empty_watermark());
    // The clear and the nag happen a while before the next turn.
    world.now = NOW - 100_000;
    finished_turn(&mut world, ago(200_000));
    world.attended = vec![id.clone()];
    world.tick();
    world.attended.clear();
    world.absorb(idle_prompt(&id, ago(140_000), 3));
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Idle));

    world.now = NOW;
    world.hook("UserPromptSubmit", ago(30_000), 4);
    world.hook("Stop", ago(5_000), 5);
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Done));
}

// ---- criterion 41: an interrupted omp turn is never Done -----------------------------------------

fn omp() -> CardId {
    card(HarnessKind::Omp, "01a108c8-1111-4aaa-8bbb-cccccccccccc")
}

fn omp_world() -> World {
    World::new(&[(omp(), PANE, u64::from(PID))])
}

/// omp's `agent_end`, stamped as a proved abort when `aborted`.
fn agent_end(at: i64, position: u64, aborted: bool) -> HookEvent {
    HookEvent {
        aborted,
        ..event(&omp(), "agent_end", at, position, PANE)
    }
}

#[test]
fn an_aborted_omp_turn_claims_idle_and_never_shows_done() {
    let mut world = omp_world();
    world.delivery_watermark = Some(empty_watermark());
    world.absorb(event(&omp(), "agent_start", ago(30_000), 1, PANE));
    world.absorb(agent_end(ago(5_000), 2, true));
    assert_eq!(
        state_of(&world.tick(), &omp()),
        Some(CardState::Idle),
        "fresh"
    );

    // Not with a mark older than its stamp either.
    let mut marked_world = omp_world();
    marked_world.tracking = marked(&[(omp(), ago(60_000))]);
    marked_world.events = world.events.clone();
    assert_eq!(
        state_of(&marked_world.tick(), &omp()),
        Some(CardState::Idle),
        "marked"
    );

    // Nor after a restart through the retained record.
    let mut again = omp_world();
    again.events = world.events.clone();
    again.tracking = marked_world.tracking.clone();
    again.delivery_watermark = Some(empty_watermark());
    for later in 0..3 {
        again.now = NOW + later * 1_000;
        assert_eq!(
            state_of(&again.tick(), &omp()),
            Some(CardState::Idle),
            "restart +{later}"
        );
    }
}

#[test]
fn an_unstamped_omp_agent_end_mints_done_exactly_as_arc_13_mints_finished() {
    let mut world = omp_world();
    world.delivery_watermark = Some(empty_watermark());
    world.absorb(event(&omp(), "agent_start", ago(30_000), 1, PANE));
    world.absorb(agent_end(ago(5_000), 2, false));
    assert_eq!(state_of(&world.tick(), &omp()), Some(CardState::Done));
}

#[test]
fn a_successful_omp_turn_after_an_abort_is_done_able_again() {
    let mut world = omp_world();
    world.delivery_watermark = Some(empty_watermark());
    world.absorb(event(&omp(), "agent_start", ago(60_000), 1, PANE));
    world.absorb(agent_end(ago(50_000), 2, true));
    assert_eq!(state_of(&world.tick(), &omp()), Some(CardState::Idle));
    world.absorb(event(&omp(), "agent_start", ago(30_000), 3, PANE));
    world.absorb(agent_end(ago(5_000), 4, false));
    assert_eq!(state_of(&world.tick(), &omp()), Some(CardState::Done));
}
