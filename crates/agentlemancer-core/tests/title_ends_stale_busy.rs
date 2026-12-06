//! Arc 14, criteria 6, 7, 8 and 10 — a title ends a stale Busy; Rule Tl (`ADR-0030`).
//!
//! The engine's pick acts through two bounded post-resolution transforms only: IDLE ends Q5's
//! stale Reported Busy to Idle (never Done, `StateReason::TitleEndsStaleBusy`), and only on the
//! second pass over a fresh screen; BLOCKED lifts an eligible Unknown to Waiting. WORKING is an
//! ordinary corroborating claim. A title that outlived its program testifies to nothing.

use std::collections::BTreeMap;

use agentlemancer_core::domain::{CardState, StateReason, Timestamp};
use agentlemancer_core::reconcile::{Reconciled, TITLE_STALE_BUSY_MILLIS};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::screen::{SCREEN_VALIDITY_MILLIS, ScreenObservation};

mod support;

use support::{
    NOW, PANE, PID, TTY, World, ago, claude, claude_like_rules, dialog_screen, interrupted_screen,
    process, reason_of, screen, state_of, working_screen,
};

const IDLE_TITLE: &str = "✳ Sleep 8 and echo ok";
const BUSY_TITLE: &str = "◑ Sleep 8 and echo ok";

/// A Claude Card Busy from a Reported `UserPromptSubmit` at line 1, its newest event of any kind
/// (`PostToolUse`, line 2) stamped `newest_at`, its pane now titled `title`, Done possible.
fn stale_busy(newest_at: i64, title: Option<&str>) -> World {
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.delivery_watermark = Some(BTreeMap::new());
    world.hook("UserPromptSubmit", ago(120_000), 1);
    world.hook("PostToolUse", newest_at, 2);
    world.panes[0].pane_title = title.map(str::to_owned);
    world
}

/// The second pass over a fresh interrupted-turn screen: the only pass that may end a Busy.
fn corrected(world: &mut World) -> Reconciled {
    let screens = vec![screen(world, PANE, interrupted_screen())];
    world.two_pass(screens).1
}

// ---- criterion 6 ------------------------------------------------------------------------------

#[test]
fn an_idle_title_with_no_hook_for_the_window_ends_a_stale_busy_to_idle_not_done() {
    let id = claude("s1");
    let mut world = stale_busy(ago(TITLE_STALE_BUSY_MILLIS), Some(IDLE_TITLE));
    let outcome = corrected(&mut world);
    assert_eq!(state_of(&outcome, &id), Some(CardState::Idle));
    assert_eq!(
        reason_of(&outcome, &id),
        Some(StateReason::TitleEndsStaleBusy)
    );
}

#[test]
fn the_window_is_measured_from_the_newest_event_selected_by_delivery_position() {
    let id = claude("s1");
    // Line 2 is the newest delivery, and its stamp is old: stale, so Idle — even though line 1
    // carries a younger stamp. Selecting by stamp would read it fresh and keep Busy.
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.delivery_watermark = Some(BTreeMap::new());
    world.hook("UserPromptSubmit", ago(5_000), 1);
    world.hook("PostToolUse", ago(40_000), 2);
    world.panes[0].pane_title = Some(IDLE_TITLE.to_owned());
    assert_eq!(state_of(&corrected(&mut world), &id), Some(CardState::Idle));

    // And the converse: the newest delivery is young, so the Busy stands.
    let mut young = World::one_claude();
    young.rules = claude_like_rules();
    young.hook("UserPromptSubmit", ago(60_000), 1);
    young.hook("PostToolUse", ago(TITLE_STALE_BUSY_MILLIS - 1), 2);
    young.panes[0].pane_title = Some(IDLE_TITLE.to_owned());
    assert_eq!(state_of(&corrected(&mut young), &id), Some(CardState::Busy));
}

#[test]
fn a_future_stamp_is_never_stale() {
    let id = claude("s1");
    let mut world = stale_busy(NOW + 1_000, Some(IDLE_TITLE));
    assert_eq!(state_of(&corrected(&mut world), &id), Some(CardState::Busy));
}

#[test]
fn a_genuinely_new_finished_after_the_correction_may_raise_done() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    assert_eq!(state_of(&corrected(&mut world), &id), Some(CardState::Idle));
    world.hook("UserPromptSubmit", ago(20_000), 3);
    world.hook("Stop", ago(1_000), 4);
    assert_eq!(state_of(&corrected(&mut world), &id), Some(CardState::Done));
}

#[test]
fn no_matching_title_means_no_correction() {
    let id = claude("s1");
    // Never set / CLAUDE_CODE_DISABLE_TERMINAL_TITLE (the process basename), an OSC 1 icon title,
    // a title with no glyph, and no title at all.
    for title in [
        Some("claude"),
        Some("icon-title"),
        Some("Sleep 8 and echo ok"),
        None,
    ] {
        let mut world = stale_busy(ago(60_000), title);
        assert_eq!(
            state_of(&corrected(&mut world), &id),
            Some(CardState::Busy),
            "{title:?}"
        );
    }
}

#[test]
fn no_verified_live_claude_process_means_no_correction() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    // The pane's foreground is now a shell: the pid the store named still runs, so the Card stays
    // alive, but nothing on the pane is a Claude process.
    world.processes = vec![process(PID, TTY, None, "sh")];
    assert_ne!(state_of(&corrected(&mut world), &id), Some(CardState::Idle));
}

// ---- criterion 7: an interrupted turn is not Done ----------------------------------------------

#[test]
fn a_ctrl_c_turn_reads_busy_then_idle_and_never_done() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.delivery_watermark = Some(BTreeMap::new());
    let start = NOW - 100_000;
    world.hook("UserPromptSubmit", start, 1);
    world.hook("PostToolUse", start + 1_000, 2);
    let mut seen = Vec::new();
    // Working, then the interrupt (`✳` within 0.2 s, no Stop, no idle_prompt), then quiet.
    for (offset, title, screen_text) in [
        (2_000, BUSY_TITLE, working_screen()),
        (6_200, IDLE_TITLE, interrupted_screen()),
        (20_000, IDLE_TITLE, interrupted_screen()),
        (31_500, IDLE_TITLE, interrupted_screen()),
        (90_000, IDLE_TITLE, interrupted_screen()),
    ] {
        world.now = start + offset;
        world.panes[0].pane_title = Some(title.to_owned());
        let screens = vec![screen(&world, PANE, screen_text)];
        let state = state_of(&world.two_pass(screens).1, &id);
        assert_ne!(state, Some(CardState::Done), "+{offset} ms");
        seen.push(state);
    }
    assert_eq!(seen.first(), Some(&Some(CardState::Busy)));
    assert_eq!(seen.last(), Some(&Some(CardState::Idle)));
}

// ---- criterion 8: a dialog under an idle title is Waiting, and only the second pass decides ------

#[test]
fn a_permission_dialog_under_an_idle_title_reads_waiting_never_idle() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.panes[0].pane_title = Some(IDLE_TITLE.to_owned());
    let screens = vec![screen(&world, PANE, dialog_screen())];
    let outcome = world.two_pass(screens).1;
    assert_eq!(state_of(&outcome, &id), Some(CardState::Waiting));
    assert_eq!(
        reason_of(&outcome, &id),
        Some(StateReason::ScreenCorroborated)
    );
}

#[test]
fn working_rules_outrank_the_idle_title_and_the_prompt_box() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    let screens = vec![screen(&world, PANE, working_screen())];
    assert_eq!(
        state_of(&world.two_pass(screens).1, &id),
        Some(CardState::Busy)
    );

    // With nothing reported, the working screen is an ordinary corroborating Busy claim.
    let mut silent = World::one_claude();
    silent.rules = claude_like_rules();
    silent.panes[0].pane_title = Some(IDLE_TITLE.to_owned());
    let screens = vec![screen(&silent, PANE, working_screen())];
    assert_eq!(
        state_of(&silent.two_pass(screens).1, &id),
        Some(CardState::Busy)
    );
}

#[test]
fn a_spinner_title_alone_corroborates_busy_when_nothing_was_reported() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.panes[0].pane_title = Some(BUSY_TITLE.to_owned());
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Busy));
}

#[test]
fn a_blocker_on_a_stale_busy_leaves_busy_and_the_first_pass_never_ends_it() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    let screens = vec![screen(&world, PANE, dialog_screen())];
    let (first, merged) = world.two_pass(screens);
    assert_eq!(
        state_of(&first, &id),
        Some(CardState::Busy),
        "first pass: no IDLE transform"
    );
    assert_eq!(
        state_of(&merged, &id),
        Some(CardState::Busy),
        "BLOCKED never overrides a report"
    );
}

#[test]
fn a_declined_or_failed_probe_keeps_the_first_pass_state() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    // Declined by cap or budget, or the read failed: the second pass has no screen at all.
    assert_eq!(
        state_of(&world.two_pass(Vec::new()).1, &id),
        Some(CardState::Busy)
    );
}

#[test]
fn a_stale_screen_is_excluded_before_evaluation() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    let stale = ScreenObservation {
        at: Timestamp::new(world.now - SCREEN_VALIDITY_MILLIS - 1),
        ..screen(&world, PANE, interrupted_screen())
    };
    assert_eq!(
        state_of(&world.two_pass(vec![stale]).1, &id),
        Some(CardState::Busy)
    );
}

#[test]
fn a_screen_of_another_pane_says_nothing_about_this_card() {
    let id = claude("s1");
    let mut world = stale_busy(ago(60_000), Some(IDLE_TITLE));
    let screens = vec![screen(&world, PANE + 9, interrupted_screen())];
    assert_eq!(
        state_of(&world.two_pass(screens).1, &id),
        Some(CardState::Busy)
    );
}

// ---- criterion 10: a title that outlived its program testifies to nothing ------------------------

#[test]
fn a_title_left_behind_by_an_exited_program_produces_no_claim() {
    let id = claude("s1");
    // Measured: `✳ stale claude title` survives with `sh` in the foreground; a
    // spinner title left behind would otherwise mint Busy, an idle one end a Busy.
    for (title, screen_text) in [
        ("◐ stale claude title", working_screen()),
        ("✳ stale claude title", interrupted_screen()),
    ] {
        let mut world = World::one_claude();
        world.rules = claude_like_rules();
        world.processes = vec![process(PID, TTY, None, "sh")];
        world.panes[0].pane_title = Some(title.to_owned());
        let before = World {
            rules: RuleSet::new(Vec::new()),
            ..World::one_claude()
        };
        let mut before = before;
        before.processes = world.processes.clone();
        let baseline = state_of(&before.tick(), &id);
        let screens = vec![screen(&world, PANE, screen_text)];
        assert_eq!(
            state_of(&world.two_pass(screens).1, &id),
            baseline,
            "{title}"
        );
    }
}

#[test]
fn a_basename_title_produces_no_claim() {
    let id = claude("s1");
    let mut world = World::one_claude();
    world.rules = claude_like_rules();
    world.panes[0].pane_title = Some("claude".to_owned());
    assert_eq!(state_of(&world.tick(), &id), Some(CardState::Unknown));
}
