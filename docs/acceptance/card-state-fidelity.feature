Feature: Every Card reads what its agent is doing, whatever else is open and however large its repository
  An empty pane cwd is an absence; an opencode spawn run is ordered by pid (ADR-0039's addendum);
  the fact lane keeps answers per fact and stops paying a poll quantum (ADR-0032's revision notes);
  Claude Code's own records end a refused Waiting (ADR-0040); a Session that signalled before its
  newest start reads its silence's age; a kept answer draws no age (ADR-0035's addendum); the live
  omp and opencode checks run sandboxed; a worktree removal runs through the common interpreter
  (ADR-0020's addendum), and three hygiene fixes. One scenario per acceptance item and boundary
  test, each naming its oracle. A "before the fix" step says what the code did before the change
  the oracle pins.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs and data dir
    And every e2e journey runs in a private headless WezTerm with a cleared environment
    And every live omp and opencode check (J18, J19, J21, J40) runs its real agent in a sandbox with private homes, against a local model named by `AGENTLEMANCER_E2E_LOCAL_MODEL`, and skips without it

  Scenario: the battery is green
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  Scenario: the e2e suite is green on a real WezTerm
    Then every ignored e2e test passes, serially, with `AGENTLEMANCER_E2E_LOCAL_MODEL` set for the live arms
    And the oracle is green — Oracle: `cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1`

  Scenario: one pane with an empty cwd leaves the mux readable
    Given a pane listing in which one configuration-error pane has `"cwd": ""`
    When the tick reads the listing
    Then that pane reads with no folder
    And every other pane reads exactly as it did without that pane
    And a cwd this parser does not understand, such as "/no/scheme", still fails the listing loudly
    And before the fix, `pane_cwd` returned Unrecognized for "" and the whole listing was unreadable
    And the oracle is green — Oracle: `crates/agentlemancer/src/gather.rs` tests (`one_pane_with_an_empty_cwd_leaves_the_mux_readable`, with its "/no/scheme" negative control), `crates/agentlemancer-system/src/wezterm.rs` (`a_configuration_error_pane_with_an_empty_cwd_records_the_absence`, `an_empty_cwd_leaves_every_other_pane_as_it_was` over `fixtures/wezterm/list_held_pane.json`; unchanged: `a_cwd_this_parser_does_not_understand_fails_loudly_instead_of_becoming_none`, `a_pane_without_a_cwd_records_the_absence`)

  # ADR-0039's addendum: opencode's spawn runs
  Scenario: an opencode attach pair inverted on disk reads Busy
    Given the live file's three opencode lines: a levelled busy attach with pid 2754815, then the level-less identity attach with pid 2754814 at the same `at`, then `session.idle` 19.4 s later
    When the shell reads them through the event log and its production `hook_event`, on events alone
    Then their order keys are (0,1,0,1), (0,1,-1,2) and (0,3,0,3)
    And the Card reads Busy until the idle, never `Unknown · no signal ever`
    And the same lines without pids read `Unknown / NoSignal { age }` (`no signal <age>`), Unknown as before
    And an ask appended before the busy it followed reads Waiting, and an idle appended before the turn's last busy reads the turn's end
    And a forced inversion through the installed plugin and the real reporter reads Busy and stays Busy for two more ticks, and the journey fails if the inversion was not forced
    And before the fix, `run_pid` was omp-only, so the keys were (0,1,0,1), (0,2,0,2) and the Card read Unknown
    And the oracle is green — Oracle: `crates/agentlemancer-event-log/tests/event_log.rs` (`the_live_inverted_attach_pair_is_ordered_by_pid`, `consecutive_opencode_lines_with_close_pids_form_one_run_ordered_by_pid`), `crates/agentlemancer-core/tests/opencode_edges.rs` (`an_attach_pair_inverted_on_disk_reads_busy_by_its_run_place`, `an_attach_pair_inverted_without_pids_reads_unknown_as_before`, `an_ask_appended_before_the_busy_it_followed_reads_waiting`, `an_inverted_idle_and_last_busy_read_the_turn_end`), `crates/agentlemancer/src/run.rs` `spawn_run_seam` (`an_inverted_opencode_attach_pair_reads_busy_with_pids_and_unknown_without`), J39 `crates/agentlemancer-e2e/tests/opencode_attach_order_journey.rs` (`j39_an_attach_pair_inverted_on_disk_reads_busy`), J40 `crates/agentlemancer-e2e/tests/opencode_new_session_journey.rs` (`j40_every_new_opencode_session_reads_busy_during_its_first_turn`, live)

  # ADR-0039's addendum: opencode's spawn runs
  Scenario: omp and opencode lines never share a spawn run
    Given an omp line and an opencode line with pids one apart at the same `at`, in either order
    Or a Claude Code line with a pid, or a line of a program this build does not know, between or beside them
    Then each Harness heads its own run, and a following line of the same Harness continues the right one
    And a Claude Code line, and an unknown program's line, never heads or joins a run
    And opencode runs keep omp's guards: a pid step of 1025 heads a new run and 1024 does not, a step of 0 and a wrap are line order, 1001 ms heads a new run and 1000 ms does not
    And a run split across incremental reads, and a rotation, give the keys one full read gives
    And before the fix, a run of opencode lines was never formed, so `consecutive_opencode_lines_with_close_pids_form_one_run_ordered_by_pid` and `opencode_runs_keep_the_same_three_guards` failed; a naive extension without the Harness check fails `another_harness_between_two_omp_lines_breaks_the_run`
    And the oracle is green — Oracle: `crates/agentlemancer-event-log/tests/event_log.rs` (`an_omp_and_an_opencode_line_never_share_a_run`, `a_claude_code_line_with_a_pid_never_heads_or_joins_a_run`, `a_line_of_a_program_this_build_does_not_know_never_joins_a_run`, `opencode_runs_keep_the_same_three_guards`, `a_keyless_opencode_line_between_two_stamped_ones_breaks_the_run`, `a_rotation_starts_a_new_opencode_run`, `another_harness_between_two_omp_lines_breaks_the_run`, `a_run_split_across_incremental_reads_gets_the_same_keys_as_one_read_all`)

  # ADR-0039's addendum: opencode's spawn runs
  Scenario: an opencode line without pid reads exactly as before
    Given opencode lines an older reporter wrote, or a reporter that could not prove a prompt start, without `pid`
    Then they are read in line order and fold as they did before the fix
    And the plugin is unchanged and nothing is reinstalled
    And before the fix, the plugin test host answered `{ type: "unknown" }` for an absent status and ignored scripted permissions, so a switch back to a Session with a pending ask did not re-attach at `waiting`
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/opencode_edges.rs` (`an_attach_pair_inverted_without_pids_reads_unknown_as_before`), `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs` (`an_absent_status_at_attach_writes_no_level`, `a_new_sessions_busy_while_another_is_shown_hydrates_busy_on_the_switch`, `only_the_selected_root_reaches_the_wire_and_switching_back_reuses_nothing` with its `level:"waiting"` assertion)

  # ADR-0032's revision notes
  Scenario: a slow worktree row resumes instead of restarting
    Given a worktree row whose whole probe needs more than the fact lane's 100 ms
    Then each gather asks only the facts the row does not hold yet
    And the row is whole within as many whole-lane attempts as it has facts
    And every answer keeps the instant git answered it; refreshing answers (status, the reflog-derived merge, every Unknown) are asked again at their TTL; Known OID-keyed answers are held while their keys hold, the graph-dependent ones (in_base, landed state, lines, ahead/behind) only while the shallow answer is Known false, and a Known last commit while HEAD holds, shallow or not
    And an answer read from an OID the refs lane no longer samples, or about an older HEAD, is never served, nor a graph-dependent answer while history is shallow
    And before the fix, a cut row was never cached, so every gather asked it again from its first call
    And the oracle is green — Oracle: `crates/agentlemancer/src/worktree_gather_tests.rs` (`a_cut_row_resumes_without_asking_what_it_answered`, `a_whole_row_assembled_across_gathers_is_refreshed_from_its_oldest_answer`, `a_moved_base_tip_asks_again_only_the_answers_read_from_it`, `a_refresh_asks_only_what_expires`, `a_kept_graph_answer_is_never_served_while_history_is_shallow`, `an_answer_about_an_older_head_is_never_offered`, `a_row_assembled_from_kept_answers_costs_no_row_of_the_lane`, `an_ended_worktrees_answers_are_retired_with_it`)

  # ADR-0032's revision notes
  Scenario: a fact that alone outlasts the lane is asked once per TTL
    Given one fact whose call exceeds the whole lane, cut while it is the first thing the gather's first row asks
    Then it reads Unknown — cut short by the fact lane's deadline — and is asked again once per 10 s
    And the row's other facts are answered and every other row is still refreshed
    And a fact cut after its row's own answers used the lane is not backed off, and is asked next gather
    And an answer, or a new key, clears the back-off
    And a backed-off fact of a row the lane does not reach, before the row is whole, still reads its reason, never not asked
    And before the fix, the fact was asked every gather
    And the oracle is green — Oracle: `crates/agentlemancer/src/worktree_gather_tests.rs` (`a_fact_that_alone_exhausts_the_whole_lane_is_asked_once_per_ttl`, `a_fact_cut_after_its_rows_own_answers_is_asked_again_next_gather`, `a_backed_off_fact_is_cleared_by_an_answer_and_by_a_new_key`, `a_backed_off_row_the_lane_does_not_reach_reads_its_reason_never_not_asked`, `a_row_that_never_fits_the_lane_does_not_starve_the_refreshes` with its per-TTL assertion)

  # ADR-0035's addendum: an answer kept by its OIDs draws no age
  Scenario: an answer kept by its OIDs draws no age in the detail pane
    Given a worktree whose lines, ahead/behind and last commit were answered 40 minutes ago, and whose OIDs the refs lane still samples
    When the detail pane draws it
    Then lines, each remote's ahead/behind and the last commit draw no `· <age> ago`
    And the uncommitted counts (status), learned more than twice the 10 s refresh ago, still draw their age
    And the base and the cells line still draw their age once it is older than twice their lane's refresh (ADR-0035)
    And before the fix, `answer_spans` aged every Known answer past twice `GIT_REFRESH_MILLIS`
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cockpit.rs` (`an_answer_kept_by_its_oids_draws_no_age_and_status_keeps_its_age`; `a_gone_upstream_is_said_and_a_stale_fact_says_its_age_while_fresh_ones_do_not` now ages the status counts, since lines no longer age)

  # ADR-0032's revision notes
  Scenario: a subprocess costs what it costs
    Then a git call's wait ends when its pipes close, not on a poll quantum
    And the exit is re-read one 1 ms poll interval apart only until it is readable, and a spent deadline reads it once
    And a timed-out call is still killed with its whole group before it is reaped
    And no test asserts a duration
    And before the fix, `run_with_timeout` polled `try_wait` every 5 ms from the start, and there was no `await_completion` seam
    And the oracle is green — Oracle: `crates/agentlemancer-system/src/lib.rs` (`the_wait_reads_both_pipes_before_the_exit`, `no_pause_is_taken_when_the_exit_is_readable_as_the_pipes_close`, `the_exit_is_re_read_one_poll_interval_apart_until_readable`, `a_spent_deadline_reads_the_exit_once_and_pauses_never`, `a_pipe_open_at_the_deadline_leaves_the_exit_unread_so_the_group_is_killed_before_the_reap`, `a_child_that_closes_its_pipes_and_lingers_is_still_waited_for`)

  # ADR-0040
  Scenario: a refused Claude permission reads Idle (`refused`) once Claude Code's transcript and every live pid's status file record it, and stays Waiting otherwise
    Given a Claude Code Session whose newest hooks are `UserPromptSubmit`, `PermissionRequest` and the `permission_prompt` Notification
    When its transcript ends with `[Request interrupted by user for tool use]` and `turn_duration`, stamped after the newest hook
    And every status file of a live pid says `idle` with `statusUpdatedAt` after the newest hook
    Then the Card reads `Idle · refused`, never Done, and stays Idle past the 30 min attention window until the state window lapses
    And either record alone keeps Waiting
    And a live pid's status file still saying `waiting` keeps Waiting, as a queued subagent dialog does, and so does a live pid whose status file is unreadable or missing
    And a refusal older than the newest hook, a future stamp, a dead Session, a screen-corroborated Waiting or a hook's Waiting beside a dialog on its own fresh screen, a status file whose pid is now another Harness's or an unattributed helper's, an `IdleSince` at or before the newest hook or independently expired, a Busy Card, and opencode and omp Cards are never touched
    And before the fix, the Card read Waiting for 30 min, then `Unknown · no signal`
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/transcript_ends_refused_wait.rs` (`a_refused_bash_permission_reads_idle_not_done`, `a_refused_question_and_a_refused_plan_read_idle`, `a_queued_subagent_dialog_keeps_waiting`, `either_record_alone_keeps_waiting`, `a_refusal_older_than_the_newest_hook_keeps_waiting`, `the_idle_outlives_the_attention_window_and_lapses_with_the_state_window`, `a_dead_pids_idle_status_file_is_ignored_and_a_live_waiting_one_blocks`, `a_live_pid_with_an_unreadable_status_file_keeps_waiting`, `a_live_pid_with_no_status_file_keeps_waiting`, `a_future_stamp_proves_nothing`, `a_fresh_hook_waiting_beside_a_dialog_on_its_own_fresh_screen_is_not_ended`, `a_status_files_pid_held_by_another_harness_or_a_helper_keeps_waiting`, `an_idle_status_at_or_before_the_newest_hook_proves_nothing`, `an_independently_expired_idle_status_keeps_the_reading_before_rule_tr`, `opencode_and_omp_cards_are_never_touched`, `a_busy_card_is_not_ended_by_a_refusal_record`), `crates/agentlemancer-agents` (`a_refusal_ending_yields_one_refusal_signal_stamped_by_the_marker`, `an_idle_status_with_its_stamp_yields_idle_since_the_stamp`), J20 `crates/agentlemancer-e2e/tests/claude_title_journey.rs` (`j20_a_refused_dialog_reads_idle_refused_and_a_queued_one_stays_waiting`: `refuse` and `refuse-queued`)

  Scenario: J18's and J19's live arms cannot write files outside their sandbox
    Given an opted-in live arm (`AGENTLEMANCER_E2E_LOCAL_MODEL` set)
    When it starts the real omp
    Then omp runs under bwrap with only the sandbox writable
    And before omp starts, a child of the test inside the same sandbox fails to create a canary file under `CARGO_TARGET_TMPDIR`, outside the sandbox, and the canary does not exist
    And an opted-in arm on a machine where bwrap is absent or cannot create a namespace fails, naming bwrap and the preflight's stderr
    And the residuals the sandbox accepts — the host `/dev` (a terminal write, not a file), the shared network namespace, unconfined reads — are recorded in the module documentation of `crates/agentlemancer-e2e/src/live_sandbox.rs`
    And J21's and J40's real opencode run in the same sandbox, after the same canary, and fail the same way without a working bwrap, while J21's plugin replay is not a live arm and is unchanged
    And the preflight and the canary, direct children of the test, run sealed: the canary with the harness's environment, the preflight with only a fixed `PATH`
    And before the fix, omp was spawned unsandboxed, so the canary was created
    And the oracle is green — Oracle: the sandbox canary in J18's and J19's live arms (`crates/agentlemancer-e2e/tests/omp_title_journey.rs`, `crates/agentlemancer-e2e/tests/omp_fresh_journey.rs`) and in J21's and J40's real opencode (`crates/agentlemancer-e2e/tests/opencode_states_journey.rs`, `crates/agentlemancer-e2e/tests/opencode_new_session_journey.rs`), via `crates/agentlemancer-e2e/src/live_sandbox.rs`, `crates/agentlemancer-e2e/tests/omp_sandbox.rs` (`#[ignore]` mechanics check)

  # ADR-0020's addendum: `RemoveWorktree` runs through `execute`; ADR-0043's outcome rule
  Scenario: a worktree removal runs through the common interpreter
    Given a `RemoveWorktree` command
    When the shell runs it through `execute`, like every other command
    Then a success says the worktree was removed
    And a failure reads the world back (git's worktree listing and the folder) and says only what it read, then what git or the runner wrote
    And no failure the code cannot reach is fabricated
    And J12 and J13 are unchanged and green
    And before the fix, `Effects` carried no worktree remover, and the shell ran removals on a second path beside `execute`
    And the oracle is green — Oracle: `crates/agentlemancer/src/execute.rs` `worktree_removal_tests` (`a_success_names_the_worktree_and_earns_no_degradation`, `a_removal_that_removes_and_then_fails_reports_the_world_never_the_error_as_a_claim`, `a_refused_removal_says_what_was_read_back_and_what_git_wrote`, `every_error_with_every_world_earns_a_notice_stating_only_what_was_read`); through the real shell, `crates/agentlemancer/src/run/archive_undo_tests.rs` (`the_offers_removal_clears_the_undo_slot_whatever_its_outcome`); end to end, J12 and J13 `crates/agentlemancer-e2e/tests/git_archive.rs` (`j12_the_destructive_path`, `j13_the_refusal_path`) and J42 `crates/agentlemancer-e2e/tests/remove_journey.rs` (`j42_the_offers_removal_reads_git_back_and_leaves_nothing_for_u`); unchanged: J16

  Scenario: every Spell group kill runs the system kill with nothing of ours
    When a Spell is cancelled, shut down, or exits naturally
    Then its process group is killed by `/bin/kill` by absolute path, in a cleared environment
    And before the fix, `spell::kill_process_group` ran `Command::new("kill")` with agentlemancer's PATH and environment
    And the oracle is green — Oracle: `crates/agentlemancer-system/src/spell.rs` `group_kill_tests` (`every_spell_group_kill_runs_the_system_kill_with_nothing_of_ours`); unchanged: `a8_and_a32_cancel_shutdown_and_natural_exit_all_kill_the_process_group`, `the_group_kill_runs_in_an_environment_of_nothing_of_ours`, `the_group_kill_is_an_absolute_path`

  Scenario: a reporter that never reads leaves nothing behind
    Given the plugin test host's reporter that never reads its stdin
    When the test ends
    Then every reporter it spawned was recorded, killed and is gone — no `sleep 600` survives
    And the kill uses the helper `omp_extension.rs` shares
    And before the fix, none was killed
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs` (`a_reporter_that_closes_stdin_or_never_reads_harms_nothing`), `crates/agentlemancer-agents/tests/omp_extension.rs` (`the_reporter_cleanup_signals_through_the_system_kill_with_nothing_of_ours`, over `tests/support/mod.rs`)

  # ADR-0006: an event file's lines are ordered by `(generation, line)`
  Scenario: doctor lists a rotated Session archive first, then live
    Given a Session whose event file was rotated by the real `rotate()`
    When `gentle doctor` lists it, with `--full` and with `--explain`
    Then its lines appear in `(generation, line)` order
    And `lines:` counts the newest generation, and every line of a group that spans generations carries its generation label
    And a Session never rotated prints as before
    And before the fix, the listing sorted by line alone and interleaved the generations
    And the oracle is green — Oracle: `crates/agentlemancer/src/doctor.rs` tests (`a_rotated_sessions_listing_reads_archive_then_live`)

  Scenario: a Session that signalled before its newest start reads its silence's age, never "ever"
    Given an opencode Session whose file holds `session.idle`, then a level-less `agentlemancer.session.attached` (the idle resume)
    Or a Claude Code Session whose `Stop` is followed by `SessionStart`
    Or an omp Session whose `agent_end` is followed by `session_start`
    When no claim resolves
    Then the Card reads `Unknown · no signal <age>`, with the age of the newest state-bearing signal
    And its state is Unknown, as before; no claim survives the start
    And a Session whose only event is its start reads `Unknown · no signal ever`
    And an older claim followed by a newer claim-bearing transition reads as before
    And before the fix, `silence_reason` counted only the newest transition and answered `NeverSignalled` after any start
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/reconcile.rs` tests through `reconcile`, events alone (`an_opencode_idle_resume_reads_no_signal_with_the_idles_age`, `a_claude_session_start_after_stop_reads_no_signal_with_the_stops_age`, `an_omp_session_start_after_agent_end_reads_no_signal_with_its_age`; already green before the fix and kept: `a_lone_start_reads_no_signal_ever`, `an_older_claim_then_a_newer_claim_bearing_transition_reads_as_before`), `crates/agentlemancer-core/src/events_fold.rs` (the fold-law proptests `any_permutation_and_duplication_folds_to_the_same_value`, `absorb_all_equals_absorbing_one_at_a_time`, `backfill_then_live_equals_all_at_once` compare whole `FoldedEvents` values and so cover the new maximum; the table test `the_second_maximum_is_the_newest_claim_bearing_transition_by_position`)
