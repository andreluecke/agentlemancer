//! J16: six production wirings through a running, private agentlemancer.

use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_e2e::snappy_tick::SnappyTickHarness;
use anyhow::Result;

macro_rules! harness {
    () => {
        match SnappyTickHarness::start()? {
            Some(harness) => harness,
            None => return Ok(()),
        }
    };
}

fn keys_land_while_startup_and_later_gathers_are_blocked() -> Result<()> {
    let mut harness = harness!();
    let observed = harness.blocked_gather_input()?;
    assert!(observed.boundary.key_visible_before_release);
    assert!(observed.startup.placeholder_visible);
    assert!(!observed.startup.card_visible);
    assert!(observed.action_used_latest_accepted_snapshot);
    assert!(observed.whole_snapshots_only);
    assert!(
        observed.screens_installed_observable,
        "the screens field must leave its own trace in the installed shell state"
    );
    assert!(observed.boundary.screen_probe_blocked_with_gather);
    Ok(())
}

fn repo_cache_is_used_and_cleared_whole_after_both_write_outcomes() -> Result<()> {
    let mut harness = harness!();
    let observed = harness.repo_cache_use_and_invalidation(ElapsedMillis::new(9_999))?;
    assert!(observed.reused_without_git);
    assert!(observed.success.cleared_all);
    assert!(observed.failure.cleared_all);
    assert!(observed.success.cleared_before_report);
    assert!(observed.failure.cleared_before_report);
    Ok(())
}

fn the_running_sidebar_emits_standalone_json_trace_lines() -> Result<()> {
    let mut harness = harness!();
    let observed = harness.trace_lines()?;
    assert!(
        !observed.lines.is_empty(),
        "`observed.lines` must not be empty"
    );
    assert!(!observed.file_created_without_environment);
    assert!(observed.existing_lines_preserved);
    assert!(observed.delivery.stale_snapshot_omitted);
    assert!(observed.delivery.stale_snapshot_counted);
    assert_eq!(observed.failures.startup_failure_notices, 1);
    assert_eq!(observed.failures.write_failure_notices, 1);
    assert!(observed.failures.failures_shared_wording);
    assert!(observed.delivery.no_op_key_reached_first_redraw);
    for line in observed.lines {
        assert!(
            serde_json::from_str::<serde_json::Value>(&line).is_ok(),
            "invalid JSON line: {line}"
        );
    }
    Ok(())
}

fn discovery_cadence_is_identical_across_materially_different_worlds() -> Result<()> {
    let mut harness = harness!();
    let observed =
        harness.discovery_cadence(ElapsedMillis::new(4_999), ElapsedMillis::new(5_000))?;
    assert_eq!(
        [
            observed.no_panes_calls,
            observed.panes_present_calls,
            observed.paned_sessions_calls,
            observed.paneless_raised_calls,
            observed.unreadable_pane_list_calls,
        ],
        [1; 5],
        "the production cadence must have no world-fact precondition"
    );
    assert_eq!(observed.after_interval_calls, 2);
    assert!(observed.failed_attempt_was_visible);
    assert!(observed.per_tty_ran_every_gather);
    assert!(observed.shared_tty_was_deduplicated);
    Ok(())
}

fn blocked_finder_git_cannot_delay_input_or_break_publication_semantics() -> Result<()> {
    let mut harness = harness!();
    let observed = harness.blocked_finder_enrichment()?;
    assert!(observed.key_visible_before_release);
    assert!(observed.opening.cache_reused);
    assert!(observed.published_only_on_query_mutation);
    assert!(observed.opening.old_opening_facts_ignored);
    Ok(())
}

fn failed_action_drops_stale_truth_requests_one_replacement_and_folds_event_once() -> Result<()> {
    let mut harness = harness!();
    let observed = harness.failed_action_during_gather()?;
    assert!(!observed.stale_truth_rendered);
    assert_eq!(observed.replacement_gathers, 1);
    assert_eq!(observed.event_fold_count, 1);
    assert!(observed.replacement_cache.discovery_reprobed);
    assert!(observed.replacement_cache.repositories_reprobed);
    assert!(!observed.stale_screen_rendered);
    assert!(
        observed
            .generation
            .ordinary_failed_batch_advanced_generation
    );
    assert!(
        observed
            .generation
            .failed_worktree_remove_advanced_generation
    );
    Ok(())
}

#[test]
#[ignore = "needs real wezterm and controllable subprocess shims"]
fn j16_the_snappy_tick() -> Result<()> {
    keys_land_while_startup_and_later_gathers_are_blocked()?;
    repo_cache_is_used_and_cleared_whole_after_both_write_outcomes()?;
    the_running_sidebar_emits_standalone_json_trace_lines()?;
    discovery_cadence_is_identical_across_materially_different_worlds()?;
    blocked_finder_git_cannot_delay_input_or_break_publication_semantics()?;
    failed_action_drops_stale_truth_requests_one_replacement_and_folds_event_once()
}
