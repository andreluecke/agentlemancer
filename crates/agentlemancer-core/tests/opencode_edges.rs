//! Arc 14, criteria 20 and 21 — opencode's measured event sequences, as the v2 TUI plugin
//! writes them, through the real fold and `reconcile` (P1–P10; Q12).
//!
//! The v2 plugin reports one aggregate level per selected root family, edges only: a busy
//! `session.status` is `TurnWorking`, `permission.asked`/`question.asked` ask for the human, a
//! reply that brings the family's pending asks to zero is `TurnWorking` again, the first
//! `session.idle` ends the turn (`Finished`, the Done edge), and `session.error` is the unit
//! `TurnErrored` (Idle, never an edge). P9's child events are absent: the plugin folds them.

use std::collections::BTreeMap;

use agentlemancer_core::domain::{CardId, CardState, HarnessKind, StateReason};
use agentlemancer_core::events_fold::{DeliveryIndex, HookEvent};

mod support;

use support::{NOW, PANE, PID, World, card, event, reason_of, state_of};

fn oc() -> CardId {
    card(HarnessKind::Opencode, "ses_ee0be05b1ffekr1Yd1QuX66Hnb")
}

/// One opencode Session on pane 1, Done possible (a watermark captured with no delivery).
fn oc_world() -> World {
    let mut world = World::new(&[(oc(), PANE, u64::from(PID))]);
    world.delivery_watermark = Some(BTreeMap::new());
    world
}

/// One line of the v2 plugin's wire for the root Session.
fn wire(kind: &str, at: i64, position: u64) -> HookEvent {
    event(&oc(), kind, at, position, PANE)
}

/// Replays `steps` one event per tick, stamping each `t` ms after `start`, and returns the state
/// read after each.
fn replay(world: &mut World, start: i64, steps: &[(i64, HookEvent)]) -> Vec<Option<CardState>> {
    let mut states = Vec::new();
    for (t, event) in steps {
        world.now = start + t + 100;
        world.absorb(event.clone());
        states.push(state_of(&world.tick(), &oc()));
    }
    states
}

fn at(start: i64, t: i64, kind: &str, position: u64) -> (i64, HookEvent) {
    (t, wire(kind, start + t, position))
}

const START: i64 = NOW - 100_000;

#[test]
fn p1_permission_then_a_tool_reads_busy_waiting_busy_done() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 542, "session.created", 1),
            at(START, 570, "session.status", 2),
            at(START, 5_249, "permission.asked", 3),
            at(START, 14_655, "permission.replied", 4),
            at(START, 35_049, "session.idle", 5),
        ],
    );
    assert_eq!(
        states[1..],
        [
            Some(CardState::Busy),
            Some(CardState::Waiting),
            Some(CardState::Busy),
            Some(CardState::Done),
        ]
    );
}

#[test]
fn p2_a_busy_tool_run_reads_busy_then_done() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 627, "session.status", 1),
            at(START, 26_832, "session.idle", 2),
        ],
    );
    assert_eq!(states, [Some(CardState::Busy), Some(CardState::Done)]);
}

#[test]
fn p3_a_question_reads_waiting_until_it_is_answered() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 538, "session.status", 1),
            at(START, 2_250, "question.asked", 2),
            at(START, 22_978, "question.replied", 3),
            at(START, 23_374, "session.idle", 4),
        ],
    );
    assert_eq!(
        states,
        [
            Some(CardState::Busy),
            Some(CardState::Waiting),
            Some(CardState::Busy),
            Some(CardState::Done),
        ]
    );
}

#[test]
fn p10_a_dismissed_question_is_busy_again_then_done() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 500, "session.status", 1),
            at(START, 1_818, "question.asked", 2),
            at(START, 6_072, "question.rejected", 3),
            at(START, 6_091, "session.idle", 4),
        ],
    );
    assert_eq!(
        states,
        [
            Some(CardState::Busy),
            Some(CardState::Waiting),
            Some(CardState::Busy),
            Some(CardState::Done),
        ]
    );
}

#[test]
fn p4_an_esc_esc_abort_reads_idle_never_done() {
    let mut world = oc_world();
    let aborted = HookEvent {
        aborted: true,
        ..wire("session.error", START + 9_302, 2)
    };
    let states = replay(
        &mut world,
        START,
        &[at(START, 668, "session.status", 1), (9_302, aborted)],
    );
    assert_eq!(states, [Some(CardState::Busy), Some(CardState::Idle)]);
}

#[test]
fn a_non_abort_session_error_reads_idle_never_done() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 600, "session.status", 1),
            at(START, 4_000, "session.error", 2),
        ],
    );
    assert_eq!(states, [Some(CardState::Busy), Some(CardState::Idle)]);
}

#[test]
fn p5_a_rejected_permission_ends_the_turn() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 600, "session.status", 1),
            at(START, 1_083, "permission.asked", 2),
            at(START, 10_580, "permission.replied", 3),
            at(START, 10_605, "session.idle", 4),
        ],
    );
    assert_eq!(
        states,
        [
            Some(CardState::Busy),
            Some(CardState::Waiting),
            Some(CardState::Busy),
            Some(CardState::Done),
        ]
    );
}

#[test]
fn p9_the_parent_family_reads_busy_then_done_and_no_child_card_exists() {
    let mut world = oc_world();
    let states = replay(
        &mut world,
        START,
        &[
            at(START, 546, "session.status", 1),
            at(START, 26_573, "session.idle", 2),
        ],
    );
    assert_eq!(states, [Some(CardState::Busy), Some(CardState::Done)]);
    let outcome = world.tick();
    assert_eq!(
        outcome.derived.cards.len(),
        1,
        "the wire names the root only"
    );
}

#[test]
fn a_doubled_session_idle_folds_to_one_edge() {
    let mut world = oc_world();
    replay(
        &mut world,
        START,
        &[
            at(START, 600, "session.status", 1),
            at(START, 9_304, "session.idle", 2),
        ],
    );
    world.attended = vec![oc()];
    assert_eq!(state_of(&world.tick(), &oc()), Some(CardState::Idle));
    world.attended.clear();
    let states = replay(&mut world, START, &[at(START, 9_325, "session.idle", 3)]);
    assert_eq!(
        states,
        [Some(CardState::Idle)],
        "the duplicate is the same edge"
    );
}

// ---- criterion 21: a resume is not Unknown for a whole turn -----------------------------------------

fn attached(level: Option<&str>, position: u64) -> HookEvent {
    HookEvent {
        level: level.map(str::to_owned),
        ..wire("agentlemancer.session.attached", START + 2_866, position)
    }
}

#[test]
fn the_level_read_on_attach_places_a_resumed_session() {
    for (level, expected) in [
        ("busy", CardState::Busy),
        ("waiting", CardState::Waiting),
        ("idle", CardState::Idle),
    ] {
        let mut world = oc_world();
        world.absorb(wire("session.idle", START - 50_000, 1));
        world.absorb(attached(Some(level), 2));
        world.now = START + 3_000;
        assert_eq!(state_of(&world.tick(), &oc()), Some(expected), "{level}");
    }
}

#[test]
fn an_idle_level_on_attach_is_idle_never_done() {
    let mut world = oc_world();
    world.absorb(attached(Some("idle"), 1));
    world.now = START + 3_000;
    assert_eq!(state_of(&world.tick(), &oc()), Some(CardState::Idle));
}

#[test]
fn an_absent_or_unrecognized_level_invents_nothing() {
    for level in [None, Some("streaming"), Some("BUSY"), Some("")] {
        let mut world = oc_world();
        world.absorb(attached(level, 1));
        world.now = START + 3_000;
        assert_eq!(
            state_of(&world.tick(), &oc()),
            Some(CardState::Unknown),
            "{level:?}"
        );
    }
}

// ---- bugfix-2 slice 2 (ADR-0039's addendum): an opencode spawn run, on events alone ----------

/// `event` placed where the event log's order key puts it: generation 0, the run's head line,
/// this line's pid minus the head's, and its physical line.
fn in_run(event: HookEvent, head_line: u64, offset: i64, line: u64) -> HookEvent {
    HookEvent {
        position: DeliveryIndex::in_spawn_run(0, head_line, offset, line),
        ..event
    }
}

#[test]
fn an_attach_pair_inverted_on_disk_reads_busy_by_its_run_place() {
    // The levelled attach landed first (pid n+1), the level-less identity second (pid n): the
    // run places the identity before the level, as the plugin decided them.
    let mut world = oc_world();
    world.absorb(in_run(attached(Some("busy"), 1), 1, 0, 1));
    world.absorb(in_run(attached(None, 2), 1, -1, 2));
    world.now = START + 3_000;
    let outcome = world.tick();
    assert_eq!(state_of(&outcome, &oc()), Some(CardState::Busy));
    assert_eq!(reason_of(&outcome, &oc()), Some(StateReason::SignalsAgree));
}

#[test]
fn an_attach_pair_inverted_without_pids_reads_unknown_as_before() {
    // The honest fallback: no pid, no run, line order — the level-less identity is newest, so
    // the state stays Unknown. Since slice 8 its reason counts the levelled attach
    // the identity followed: `no signal <age>`, never `no signal ever`.
    let mut world = oc_world();
    world.absorb(attached(Some("busy"), 1));
    world.absorb(attached(None, 2));
    world.now = START + 3_000;
    let outcome = world.tick();
    assert_eq!(state_of(&outcome, &oc()), Some(CardState::Unknown));
    assert!(
        matches!(
            reason_of(&outcome, &oc()),
            Some(StateReason::NoSignal { .. })
        ),
        "the older levelled attach is a signal: {:?}",
        reason_of(&outcome, &oc())
    );
}

#[test]
fn an_ask_appended_before_the_busy_it_followed_reads_waiting() {
    // `permission.asked` physically first with pid n+1, then the turn's `session.status` with
    // pid n: the ask is newer, so the open dialog holds.
    let mut world = oc_world();
    world.absorb(in_run(wire("permission.asked", START + 1_000, 1), 1, 0, 1));
    world.absorb(in_run(wire("session.status", START + 1_000, 2), 1, -1, 2));
    world.now = START + 3_000;
    assert_eq!(state_of(&world.tick(), &oc()), Some(CardState::Waiting));
}

#[test]
fn an_inverted_idle_and_last_busy_read_the_turn_end() {
    // `session.idle` (pid n+1) appended before the turn's last `session.status` (pid n).
    let mut world = oc_world();
    world.absorb(wire("session.status", START, 1));
    world.absorb(in_run(wire("session.idle", START + 1_000, 2), 2, 0, 2));
    world.absorb(in_run(wire("session.status", START + 1_000, 3), 2, -1, 3));
    world.now = START + 3_000;
    let state = state_of(&world.tick(), &oc());
    assert!(
        matches!(state, Some(CardState::Done | CardState::Idle)),
        "the turn ended, never Busy after it: {state:?}"
    );
}
