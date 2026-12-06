Feature: omp reads true through every tool and every parallel batch; hygiene; a refusal stays readable
  Only an unrecognized kind supersedes a claim, and the reporter's pid orders an omp spawn run
  (ADR-0039). One scenario per acceptance item, each naming its oracle.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs and data dir
    And every e2e journey runs in a headless WezTerm of its own with a cleared environment

  Scenario: the battery is green
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  Scenario: the e2e suite is green
    Then every ignored e2e test passes, serially
    And the oracle is green — Oracle: `cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1`

  Scenario: a recognized liveness-only event never removes a claim
    Given an omp agent with no title channel, whose events are its only signal
    When it starts a turn, starts a `bash` tool, ends it, and ends the turn
    Then it reads Busy, Busy, Busy, then Idle
    And a Claude Code `PreToolUse` for `Bash` after a prompt, and its `PostToolUse`, leave it Busy
    And a tool start after a finished turn leaves Idle, its turn-end edge and a Done as they were
    And a tool start after an expired claim reads `Unknown · no signal` at the claim's age
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/reconcile.rs` (`an_omp_agent_reads_busy_through_a_tool_on_its_events_alone`, `a_claude_pre_tool_use_for_another_tool_leaves_the_prompt_busy`, `a_tool_start_after_a_finished_omp_turn_leaves_it_finished`, `a_fresh_tool_start_after_an_expired_omp_claim_reads_no_signal`), `crates/agentlemancer-core/src/events_fold.rs` (`only_an_unrecognized_kind_sits_after_a_claim`)

  Scenario: an unrecognized kind still supersedes a claim
    Given an agent with a fresh claim
    When a kind this build does not know follows it
    Then it reads Unknown with reason SupersededByUnreadableEvent
    And an unreadable line before the claim does not, whatever the order of absorption
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/reconcile.rs` (`an_unrecognized_kind_after_a_prompt_still_supersedes_it`, `only_an_unrecognized_kind_after_the_claim_supersedes_it`, `an_unknown_card_says_which_kind_of_unknown_it_is`), `crates/agentlemancer-core/src/events_fold.rs` (`the_newest_unrecognized_kind_is_the_one_kept`)

  Scenario: an approval survives a tool start appended after it
    Given an omp agent with no title channel
    When `tool_approval_requested` and a `bash` start arrive in either order
    Then it reads Waiting
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/reconcile.rs` (`an_omp_approval_after_a_tool_start_reads_waiting`, `a_tool_start_appended_after_an_omp_approval_keeps_it_waiting`, `a_tool_start_forked_before_its_omp_approval_keeps_it_waiting`)

  Scenario: the reporters' pids put a parallel batch back in omp's order
    Given the lines `end, start wait, start todo, end, start todo` from omp, with pids in omp's order
    When the shell reads them through the event log and its production `hook_event`, on events alone
    Then the fold sees omp's order
    And an `ask` start followed in the file by a lower-pid sibling's end reads Waiting
    And the same lines without pids read Busy, as before
    And the oracle is green — Oracle: `crates/agentlemancer/src/run.rs` (`a_siblings_end_appended_after_an_ask_reads_waiting_with_pids_and_busy_without`), `crates/agentlemancer-core/src/reconcile.rs` (`the_dossiers_live_line_order_folds_to_omps_order_by_pid`, `a_siblings_end_appended_after_an_omp_ask_with_a_lower_pid_keeps_it_waiting`, `without_pids_repro_f_reads_line_order_as_before`), `crates/agentlemancer-core/src/events_fold.rs` (`a_spawn_run_orders_its_lines_by_pid_and_a_line_in_none_keeps_line_order`)

  Scenario: a spawn run never invents an order
    Given two omp lines whose pids differ by more than 1024, or a line that would make its run's `at` values span more than 1000 ms (1000 continues, 1001 heads a new run, also when the run's lines lie on both sides of its first)
    Or another Harness's line, a keyless omp line, a blank or an unreadable line between two omp lines
    Then each is read in line order
    And an ordinary pid wrap starts a new run, and a repeated pid is ordered by its line
    And a run split across two incremental reads, a truncated or replaced file re-read from its start and a rotation all give the keys one full read gives
    And the oracle is green — Oracle: `crates/agentlemancer-event-log/tests/event_log.rs` (`consecutive_omp_lines_with_close_pids_form_one_run_ordered_by_pid`, `another_harness_between_two_omp_lines_breaks_the_run`, `a_keyless_omp_line_between_two_stamped_ones_breaks_the_run`, `an_empty_or_skipped_line_between_two_omp_lines_breaks_the_run`, `a_pid_step_of_1025_heads_a_new_run_and_1024_does_not`, `a_line_1001_ms_from_the_runs_earliest_at_heads_a_new_run`, `a_runs_span_counts_both_sides_of_its_first_at`, `an_ordinary_pid_wrap_is_a_new_run_never_a_reorder`, `a_pid_repeated_inside_a_run_is_ordered_by_its_line`, `two_omp_processes_of_one_session_interleaved_within_a_second_are_ordered_by_pid`, `a_run_split_across_incremental_reads_gets_the_same_keys_as_one_read_all`, `a_truncated_stamped_file_reread_from_the_start_keeps_its_first_lines_keys`, `a_replaced_stamped_file_reread_from_the_start_keeps_its_lines_keys`, `a_rotation_starts_a_new_run`, `a_spawn_runs_keys_are_unchanged_by_the_rotation_that_archives_it`)

  Scenario: a line without pid reads as before
    Given a line an older reporter, or a reporter that could not prove a prompt start, wrote without `pid`, or with `"pid":null`
    Then it is read in line order and folds as it did at `84652bb`
    And a wrong-typed `pid` skips the line
    And the oracle is green — Oracle: `crates/agentlemancer-event-log/tests/event_log.rs` (`a_pid_is_written_only_when_present_and_read_back`, `a_line_without_a_pid_reads_none_and_a_wrong_typed_pid_skips_the_line`, `an_explicit_null_pid_reads_as_absent_and_a_written_pid_is_an_integer`)

  Scenario: the reporter stamps its pid when it started promptly
    When a reporter writes a record on Linux
    Then its `at` is sampled before its payload is read, and its `pid` is its own when its start is proven within 1 s, for every Harness
    And a reporter whose start was 1.5 s before it ran, a stall after `at` was sampled, an unreadable or hostile `/proc` text, or a bound past 100 ticks after quantization writes no `pid`
    And the real `/proc` files parse, so a permanently missing `pid` fails a test
    And the oracle is green — Oracle: `crates/agentlemancer/src/reporter.rs` (`only_a_proved_prompt_start_earns_the_pid`, `the_kernels_two_values_parse_as_written`, `the_acquisition_stamps_the_first_sampled_at_and_the_earned_pid`, `a_stall_after_at_was_sampled_costs_the_pid_and_keeps_the_early_at`, `the_test_processes_own_proc_files_parse`, `every_harnesss_record_carries_the_earned_pid_through_the_production_path`, `a_record_whose_start_was_not_proved_prompt_carries_no_pid`, `the_stamp_is_sampled_before_the_payload_is_read`), `crates/agentlemancer/tests/omp_hook_reporter.rs` (`a_real_run_stamps_at_between_spawn_and_read_and_its_own_pid_when_present`, `a_reporter_started_more_than_a_second_before_it_runs_writes_no_pid`), `crates/agentlemancer/src/doctor.rs` (`explain_event_lines_name_the_reporters_pid_when_the_line_carries_one`)

  Scenario: omp's channels hold at 18.12.1, or are fixed
    Then the session-file depth, the fd timing, the breadcrumb format and the title grammar the fixture phases use are checked against a real `omp` by the live arms below
    And with `AGENTLEMANCER_E2E_LOCAL_MODEL` set and no Integration installed (no event file for the Session at any step), J19's live arm shows a fresh omp holding no session file, tracked by the id its real breadcrumb names, alive by that breadcrumb alone, not alive while the breadcrumb is moved aside, and Dead after omp exits; and J18's reads Busy by the title on a frame known to include its FIFO-blocked `bash` tool's start, then Idle after release
    And with the Integration installed and titles off, J18's live arm reads Busy on events alone while the newest delivery by the order key is that tool's start, then Done, then Idle after a completed Jump
    And without the variable each live arm says it is skipped and the fixture phases run as before
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/omp_title_journey.rs` (`j18_live_a_real_omp_turn_reads_busy_by_title_then_by_events_alone`), `crates/agentlemancer-e2e/tests/omp_fresh_journey.rs` (`j19_live_a_real_fresh_omp_is_alive_by_its_real_breadcrumb`), `crates/agentlemancer-e2e/src/live_omp.rs` (`only_cat_of_the_journeys_own_fifo_is_the_fifo_read`, `only_a_frame_drawn_after_a_snapshot_begun_after_the_moment_is_fresh`, `releasing_a_fifo_nobody_reads_fails_at_its_deadline_with_the_reason`, `a_pid_that_does_not_exist_is_an_unobserved_fd_set_not_an_empty_one`)

  Scenario: no test reaches outside its sandbox
    Then the timeout runner's `kill` child and the omp oracle's reporter cleanup run the absolute `kill` in a cleared environment
    And no doctor run in `bridge_integration.rs` reaches the developer's `gh`
    And the oracle is green — Oracle: `crates/agentlemancer-system/src/lib.rs` (`the_group_kill_runs_in_an_environment_of_nothing_of_ours`, `the_group_kill_is_an_absolute_path`), `crates/agentlemancer-agents/tests/omp_extension.rs` (`the_reporter_cleanup_signals_through_the_system_kill_with_nothing_of_ours`), `crates/agentlemancer/tests/bridge_integration.rs` (`doctor_runs_the_stand_in_gh_and_never_the_developers`)

  Scenario: the load-sensitive bounds hold under load without losing their red
    Then the plugin oracles time the Integration on node's own clock, net of CPU waits, and pass under four times the cores' worth of load
    And a handler that blocks the render thread, a disposer that blocks, a timer retained past dispose, a blocking import, a blocking `session_start` handler and an extension that waits for its reporter are each still caught, also by a late observer
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs` (`a_handler_that_blocks_the_render_thread_is_caught`, `a_disposer_that_blocks_is_caught`, `a_timer_retained_past_the_dispose_bound_is_caught_by_a_late_observer`, `a_plugin_whose_import_blocks_is_caught`), `crates/agentlemancer-agents/tests/omp_extension.rs` (`a_reporter_that_never_reads_does_not_hold_omp_open`, `an_extension_whose_session_start_handler_blocks_is_caught`, `an_extension_that_waits_for_its_reporter_is_caught_by_a_late_observer`)

  Scenario: an error exit of the cockpit stays on screen (J38)
    Given a WezTerm of the test's own that execs agentlemancer directly with a refused `[programs]` path
    Then the refusal and `press Enter to close` are on screen and the pane is alive
    And one Enter closes the pane
    And with stdin from a pipe the pane closes at once, as before
    And an error after the terminal was taken holds only once the input reader is joined and the terminal restored, a failed restore never holds, and a read error ends a hold at once
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/refusal_hold_journey.rs` (`j38_a_refused_start_holds_the_pane_until_enter_and_never_with_a_pipe`), `crates/agentlemancer/src/lib.rs` (`hold_follows_the_design_table_for_every_tty_combination`, `a_hold_prompts_then_ends_on_one_line`, `a_hold_ends_at_once_at_end_of_input`, `a_hold_ends_at_once_on_a_read_error`), `crates/agentlemancer/src/run.rs` (`a_failed_runtime_start_joins_the_reader_then_restores_then_returns_restored`, `a_failed_runtime_start_whose_restore_fails_returns_uncertain_with_both_errors`, `refused_raw_mode_is_untouched_and_never_restores`)
