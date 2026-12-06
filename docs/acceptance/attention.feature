Feature: Attention: Done, the rule engine, list-clients focus and the opencode v2 plugin
  agentlemancer tells the user which agent needs them. Done is a finished turn nobody has looked
  at (ADR-0029; who may clear it is amended by ADR-0041). The rule engine reads Claude Code's pane
  title and screen as one more input channel (ADR-0030, ADR-0013). `wezterm cli list-clients` gives
  the focus reading (ADR-0029). The opencode TUI plugin reports the shown Session's turn (ADR-0011's
  2026-10-12 addendum). Each scenario keeps its criterion number, which the tests cite, and names
  its oracle.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, agent roots and data dir
    And nothing the rule engine reads off a pane is ever rendered; the cockpit preview is ADR-0034's one surface (ADR-0013, ADR-0026, ADR-0034)

  Scenario: criterion 1: Done is alive
    Given a Claude Code Card whose turn ended and nobody has looked at it
    Then its state, Done, counts as alive wherever agentlemancer asks whether a Card is alive
    And a finished turn whose agent process is gone reads Dead, not Done
    And a live Card nothing was heard about reads Unknown, never Done
    And a finished turn whose seen mark is at its edge reads Idle, never Done
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/done_seen.rs` (`done_counts_as_alive_for_burial_confirmation`, `a_finished_turn_whose_agent_is_gone_is_dead_not_done`, `done_is_never_a_stand_in_for_unknown_or_for_idle`)

  Scenario: criterion 2: Done's derivation
    Given a live Claude Code Card, its turn-end edge, its seen mark and its delivery watermark
    Then its state follows this table, every row a test in done_seen.rs or state_file.rs:
      | prior claim      | turn-end edge           | seen mark            | watermark          | state |
      | Busy (reported)  | Stop after it           | none                 | captured, empty    | Done  |
      | Waiting          | Stop after it           | none                 | captured, empty    | Done  |
      | Unknown          | Stop                    | none                 | captured, empty    | Done  |
      | first sighting   | none (SessionStart)     | none                 | captured, empty    | not Done |
      | any              | Stop at T               | at or after T        | any                | Idle  |
      | any              | Stop at T               | before T             | any                | Done  |
      | any              | first Finished at line L| none                 | at or above L      | Idle  |
      | any              | first Finished at line L| none                 | below L / no entry | Done  |
      | any              | any                     | none                 | not captured       | Idle  |
      | seen-arithmetic  | Stop at T, mark < T     | cleared at now > T   | any                | Idle in the clear's tick and every later one |
      | future edge      | Stop at now+1.5 s       | cleared at now       | any                | Idle, mark = the edge's stamp, Idle after restart |
    And the turn-end edge is the first `Finished` of the run of `Finished` transitions that ends the fold, and that first one stamps it
    And a watermark is compared DeliveryIndex to DeliveryIndex of one Session only, never as a duration
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/done_seen.rs` (`idle_reached_from_a_busy_claim_nobody_looked_at_reads_done`, `idle_reached_from_a_waiting_claim_nobody_looked_at_reads_done`, `a_real_finished_edge_after_unknown_still_reads_done_when_unseen`, `a_first_sighting_with_no_edge_is_never_done`, `a_mark_that_predates_the_edge_and_a_later_clear_reads_idle_forever_after`, `an_edge_stamped_ahead_of_the_clearing_tick_stays_cleared_and_survives_a_restart`, `a_card_with_a_mark_is_seen_exactly_when_the_mark_is_at_or_after_the_edge`, `a_card_with_no_mark_is_seen_exactly_when_its_edge_sits_at_or_below_its_watermark`, `a_watermark_is_never_compared_across_sessions`, `the_edge_is_stamped_by_the_first_finished_of_its_run`), `crates/agentlemancer-store/tests/state_file.rs` (`with_no_watermark_captured_no_unmarked_edge_raises_done`)

  Scenario: criterion 3: Looking clears (amended by ADR-0041: a completed Jump or a read — a click on one of the Card's rows — clears; a focused pane clears nothing)
    Given a Claude Code Card that reads Done
    When a read of it reaches the tick (a plain left click on one of its rows, or enter on it; a Done's read is applied once the selection leaves it)
    Then it reads Idle, and its seen mark becomes the maximum of the existing mark, the tick's time and the cleared edge's stamp
    And reading one Card leaves another Done Card in the same tab Done
    And a repeat clear only moves the mark forward, and no clear writes an earlier mark
    And reading a Card that is not Done, or one already seen by its mark or by the delivery watermark, writes nothing
    And the shell's second pass in the same tick cannot undo a clear, and a pass that clears nothing keeps every mark, also those of Cards absent this tick
    And an edge stamped ahead of the clock stays cleared after a read, whatever the focus reads afterwards
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/attendance_clears_done.rs` (`a_read_clears_done_to_idle_and_writes_its_mark`, `a_read_of_one_card_attends_that_card_only`, `a_repeat_clear_moves_the_mark_forward_only`, `reading_a_card_that_is_not_done_writes_nothing_and_flips_nothing`, `reading_an_already_seen_card_never_rewrites_its_earlier_mark`, `reading_a_card_seen_by_the_watermark_mints_no_mark`, `no_clear_ever_writes_an_earlier_mark`, `the_two_pass_tick_cannot_undo_a_clear`, `a_pass_that_clears_nothing_keeps_every_mark_it_was_handed`, `a_read_future_edge_stays_cleared_whatever_the_focus_does_after`)

  Scenario: criterion 4: The zoom clause — withdrawn by ADR-0041
    Given two Claude Code Cards in one tab that read Done
    When any focus reading arrives — `Known` naming either Card's pane or another pane, `NoClients`, `NoFocusField`, `Ambiguous` or `Unreachable` — with the tab zoomed or not
    Then no focus reading, zoomed or not, clears a Done
    And no seen mark is written
    And a turn that ends while its own pane is focused shows Done
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/attendance_clears_done.rs` (`no_focus_reading_clears_done_not_even_the_cards_own_pane`, `a_turn_that_ends_while_its_own_pane_is_focused_shows_done`)

  Scenario: criterion 5: The 60 s nag does not resurrect Done
    Given a Claude Code turn that ended with Stop and was read, so its Card reads Idle
    When Claude Code's `idle_prompt` Notification arrives 60 s after the Stop, with nothing between
    Then the Card stays Idle: the nag folds as `Finished` into the cleared edge's run and keeps its stamp
    And when a new prompt and a new Stop follow later, the Card reads Done again
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/done_seen.rs` (`the_idle_prompt_nag_after_a_cleared_done_leaves_the_card_idle`, `the_first_finished_after_real_work_still_raises_done_after_a_nag`)

  Scenario: criterion 6: A title ends a stale Busy
    Given a Claude Code Card that reads Busy from a reported UserPromptSubmit, with a live Claude process on its verified pane
    And its newest event, chosen by delivery position, is at least 30 s old (`TITLE_STALE_BUSY_MILLIS`)
    And its pane title starts with Claude Code's idle glyph `✳`
    When the second pass reads the pane's screen this tick
    Then the Card reads Idle with reason `TitleEndsStaleBusy`, never Done
    And the age comes from the newest event by delivery position, not by stamp: a newest event younger than 30 s keeps Busy
    And an event stamped in the future is never stale
    And a new turn that ends after the correction may raise Done
    And the process name `claude` as title, an icon title, a title with no glyph, or no title corrects nothing
    And with no Claude process on the pane (a shell in the foreground) nothing is corrected
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/title_ends_stale_busy.rs` (`an_idle_title_with_no_hook_for_the_window_ends_a_stale_busy_to_idle_not_done`, `the_window_is_measured_from_the_newest_event_selected_by_delivery_position`, `a_future_stamp_is_never_stale`, `a_genuinely_new_finished_after_the_correction_may_raise_done`, `no_matching_title_means_no_correction`, `no_verified_live_claude_process_means_no_correction`)

  Scenario: criterion 7: An interrupted turn is not Done
    Given a Claude Code turn that is working under a spinner title
    When the user interrupts it with Ctrl+C: the title turns `✳`, and no Stop and no `idle_prompt` follow
    Then the Card reads Busy at first and Idle once the 30 s correction window has passed
    And it never reads Done at any point
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/title_ends_stale_busy.rs` (`a_ctrl_c_turn_reads_busy_then_idle_and_never_done`)

  Scenario: criterion 8: A dialog under an idle title is Waiting — and only the second pass decides
    Given a live Claude Code Card nothing was reported about, whose pane title is `✳`
    When the second pass reads a permission dialog on its screen
    Then the Card reads Waiting with reason `ScreenCorroborated`, never Idle
    And a working screen outranks the idle title and the prompt box: a stale reported Busy stays Busy, and an unreported Card reads Busy
    And a spinner title alone corroborates Busy when nothing was reported
    And on a stale reported Busy the first pass never ends the Busy, and a dialog never overrides the report: the Card stays Busy
    And a probe that was declined or failed keeps the first pass's state
    And a screen older than `SCREEN_VALIDITY_MILLIS`, or the screen of another pane, is not evaluated for this Card
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/title_ends_stale_busy.rs` (`a_permission_dialog_under_an_idle_title_reads_waiting_never_idle`, `working_rules_outrank_the_idle_title_and_the_prompt_box`, `a_spinner_title_alone_corroborates_busy_when_nothing_was_reported`, `a_blocker_on_a_stale_busy_leaves_busy_and_the_first_pass_never_ends_it`, `a_declined_or_failed_probe_keeps_the_first_pass_state`, `a_stale_screen_is_excluded_before_evaluation`, `a_screen_of_another_pane_says_nothing_about_this_card`)

  Scenario: criterion 9: No match proves nothing
    Given screens no rule matches: a zsh prompt, the yazi file manager, agentlemancer's own sidebar, an empty screen and blank rows
    Then the engine makes no pick at all for any of them
    And a live Card whose screen matches nothing reads Unknown with the same reason it had without the screen, never Idle
    And a screen that matches nothing withdraws nothing another signal established
    And a refused manifest contributes nothing either
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/rule_engine.rs` (`a_screen_no_rule_matches_is_no_pick_at_all`, `a_live_card_whose_screen_matches_nothing_reads_unknown_never_idle`, `a_screen_that_matches_nothing_withdraws_nothing_another_signal_established`, `a_refused_manifest_contributes_nothing_either`)

  Scenario: criterion 10: A title outlives its program and testifies to nothing
    Given a pane whose Claude Code process has exited and a shell is in the foreground
    And the pane still carries a spinner title or a `✳` title Claude Code left behind
    When both passes run over it with a working or an after-turn screen
    Then the Card reads exactly what it reads with no rules at all: no Busy is minted and no Busy is ended
    And a title that is only the process name `claude` produces no claim, so the Card reads Unknown
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/title_ends_stale_busy.rs` (`a_title_left_behind_by_an_exited_program_produces_no_claim`, `a_basename_title_produces_no_claim`)

  Scenario: criterion 11: Engine semantics
    Given a rule set evaluated over one pane's title and screen
    Then the highest-priority match wins wherever it sits in the file, and a tie goes to the earlier rule in file order
    And no match is no pick
    And a winning rule with `skip_state_update` is reported as one that changes nothing
    And nested `all`, `any` and `not` gates behave as herdr's do
    And `contains` is case-insensitive on both sides
    And a manifest over a limit, or holding an invalid rule, is refused whole, never partly applied; a refused set resolves no rule and evaluates to nothing
    And a rule index resolves to the manifest's own rule
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/rules.rs` (`rules_acceptance_tests`: `the_highest_priority_match_wins_wherever_it_sits_in_the_file`, `a_tie_goes_to_the_earlier_rule_in_file_order`, `no_match_is_no_pick`, `a_winning_skip_rule_is_reported_as_one_that_changes_nothing`, `nested_all_any_and_not_gates_behave_as_herdrs`, `contains_is_case_insensitive_on_both_sides`, `an_over_limit_manifest_is_refused_whole_never_partially_applied`, `an_invalid_rule_is_refused_whole`, `a_refused_set_resolves_no_rule_and_evaluates_to_nothing`, `a_rule_index_resolves_to_the_manifests_own_rule`)

  Scenario: criterion 12: The matcher subset, honestly
    Given the shipped literal matcher subset and herdr's regions
    Then `whole_recent` reads the whole screen, `bottom_lines` the last N lines, `bottom_non_empty_lines` counts only non-blank lines, and `top_non_empty_lines` stops at the Nth non-blank line
    And the prompt-box regions follow herdr's definition: the box is bounded by the last two horizontal rules, and a rule with a title in it counts
    And a region that cannot be found matches nothing
    And `osc_title` reads the title channel only
    And the spinner class is a Braille glyph or one of the four half circles, followed by a space
    And line matchers trim each line and are case-sensitive
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/rules.rs` (`rules_acceptance_tests`: `whole_recent_reads_the_whole_screen`, `bottom_lines_reads_the_last_n_lines`, `bottom_non_empty_lines_counts_only_non_blank_lines`, `top_non_empty_lines_stops_at_the_nth_non_blank_line`, `the_prompt_box_regions_follow_herdrs_rule_definition`, `the_box_is_bounded_by_the_last_two_rules_and_a_titled_rule_counts`, `a_region_that_cannot_be_found_matches_nothing`, `osc_title_reads_the_title_channel_only`, `the_spinner_class_is_braille_and_the_four_half_circles_followed_by_a_space`, `line_matchers_trim_each_line_and_are_case_sensitive`)

  Scenario: criterion 13: Copied rules classify the measured states
    Given the compiled-in manifest, modified from herdr claude.toml (Apache-2.0, a124eed7), its
      regex matchers rewritten to the shipped literal subset, because agentlemancer ships no `regex` (ADR-0030)
    Then each rewritten rule keeps herdr's id, priority, region and flags, and loses only this:
      | rule                        | herdr matcher                         | shipped rewrite                                   | fidelity lost                         |
      | osc_title_working           | regex ^[⠀-⣿◐-◓]␠ on osc_title         | title_class_prefix spinner                        | none                                  |
      | osc_title_idle              | regex ^✳␠ on osc_title                | starts_with "✳ "                                  | none                                  |
      | live_turn_working           | line regexes (⏸⏵ … esc to interrupt; spinner … …) | any of line_starts_with ⏸/⏵ + contains esc to interrupt, or line_starts_with a spinner glyph + contains … | the optional (12s · suffix shape, and the … on the spinner's own line: it is read over the region, which the nine arms widen together |
      | background_agents_working   | line regex Waiting for N background agent(s) to finish | line_contains "background agent" + line_ends_with "to finish" | the leading spinner glyph and the exact Waiting for N background agent(s) count shape |
      | background_mcp_task_working | multi-line regex · N MCP task(s) still running | line_contains "MCP task" + line_contains "still running" | the glyph prefix, and the multi-line shape: the two phrases may sit on different lines |
      | mcp_elicitation_prompt      | anchored (?i) line regex              | line_contains both phrases                        | widening recorded: anchors and case; the two phrases may sit on different lines |
      | btw_overlay_working         | line regexes /btw, esc to close       | line_starts_with "/btw" + line_ends_with "esc to close" | case-insensitivity of the close hint, and its end-of-line anchor |
      | bash_permission_prompt      | anchored (?i) option line ^\s*❯?\s*… | contains any of yes / 1. yes / 2. yes / 2. no / 3. no, over the whole screen | the option line's anchor: an unnumbered yes may sit anywhere on the screen, not only on its own line |
      | live_prompt_box             | line regex ^\s*❯                     | line_starts_with "❯"                              | none (lines are trimmed)              |
      | every contains-only rule    | contains                              | contains (herdr's own semantics, verbatim)        | none                                  |
      | osc_progress_idle           | regex ^4;0 on osc_progress            | dropped: the region is not feedable from wezterm cli | the rule                            |
    And the manifest parses whole, names its source and version, and holds herdr's 16 rules minus `osc_progress_idle`
    And the shipped engine classifies the committed captures as measured:
      | capture                                                                                   | title                 | pick                                      |
      | docs/captures/2026-08-11-claude-permission-dialog.txt                                     | none, or its `✳` title | bash_permission_prompt (blocked)          |
      | crates/agentlemancer-e2e/fixtures/screens/claude-code-2.1.226-busy-background-agents.screen.txt | none              | background_agents_working (working)       |
      | the same busy screen                                                                      | `⠂ Claude Code`       | osc_title_working (working)               |
      | crates/agentlemancer-e2e/fixtures/screens/claude-code-2.1.226-idle-after-turn.screen.txt  | none, or `✳ Claude Code` | live_prompt_box (idle)                 |
      | no screen                                                                                 | Claude Code 2.1.288's `✳ …` titles | osc_title_idle (idle)        |
      | no screen                                                                                 | Claude Code 2.1.288's `◐ …` and `◑ …` titles | osc_title_working (working) |
      | no screen                                                                                 | empty, `claude`, `script` | no pick                               |
      | the three `none-*.screen.txt` fixtures (zsh prompt, yazi, agentlemancer's sidebar)        | none                  | no pick                                   |
    And ADR-0013's prose quotation is pinned as the shipped order makes it: alone -> bash_permission_prompt,
      with an idle prompt box -> live_prompt_box, with a live spinner line -> live_turn_working
    And the oracle lives in the agentlemancer crate, because agentlemancer-core parses no TOML (ADR-0030) and
      cannot load the shipped manifest
    And the oracle is green — Oracle: `crates/agentlemancer/src/rules.rs` (`rules_acceptance_tests`: `the_compiled_in_manifest_parses_whole_and_names_its_source`, `the_permission_dialog_is_blocked_with_and_without_its_idle_title`, `the_background_agents_screen_is_working_and_the_spinner_title_outranks_it`, `the_after_turn_screen_is_idle_by_its_prompt_box_title_or_not`, `the_2_1_288_titles_classify_as_claude_live_measured`, `screens_that_are_not_claude_match_no_rule`, `a_prose_quotation_of_the_captured_dialog_is_pinned_not_assumed`)

  Scenario: criterion 14: Nothing the rule engine reads off a pane is rendered
    Given a stand-in `wezterm` whose pane title and screen carry a canary string
    When `gentle doctor` runs
    Then the canary appears nowhere in the report, and the Engine section is present without it
    And a live Busy Claude Card's pane is probed, and the Engine section names the rule that fired by its manifest id while no canary byte appears
    And the oracle is green — Oracle: `crates/agentlemancer/tests/doctor_attention.rs` (`no_byte_read_off_a_pane_appears_anywhere_in_doctor`, `a_rule_that_fired_is_named_by_its_manifest_id_and_nothing_read_off_the_pane_is`)

  Scenario: criterion 15: `list-clients` is parsed honestly
    Given a stand-in `wezterm` that answers `list-clients --format json` with a recorded listing, never the running WezTerm
    Then one GUI client naming a focused pane reads `Known` with that pane
    And a headless mux that lists no client reads `NoClients`
    And clients with no non-null `focused_pane_id` read `NoFocusField`
    And several clients naming distinct panes read `Ambiguous`, and none is picked; several naming the same pane read that pane
    And `idle_time` never decides anything
    And output that cannot be parsed is a typed mux error, which the shell maps to `Unreachable`
    And the pane listing says which pane its tab is zoomed on
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/wezterm_focus.rs` (`one_gui_client_naming_a_focused_pane_is_known`, `a_headless_mux_listing_no_client_is_no_clients`, `clients_with_no_non_null_focused_pane_are_no_focus_field`, `several_clients_naming_distinct_panes_are_ambiguous_and_none_is_picked`, `several_clients_naming_the_same_pane_are_that_pane`, `idle_time_never_decides_anything`, `unparsable_output_is_a_typed_mux_error`, `the_pane_listing_reads_which_pane_its_tab_is_zoomed_on`)

  Scenario: criterion 16: Headless focus, and attendance is a Jump or a read (amended by ADR-0041)
    Given a Claude Code Card that reads Done
    When a Call, a Portal arrival, a Banish or an arming click reaches its pane, alone or all together
    Then Call, Portal arrival, Banish and an arming click reach the Card as typed `Reached` facts and clear nothing; only `Reach::Jump` and `Reach::Read` attend
    And the Card still reads Done and no seen mark is written
    And a completed Jump clears it to Idle and writes the mark, and a Jump to one Card attends that Card only
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/attendance_clears_done.rs` (`call_portal_arrival_banish_and_arming_clear_nothing_and_only_jump_and_read_attend`, `a_completed_jump_clears_done`, `a_jump_to_one_card_attends_that_card_only`)

  Scenario: criterion 17: The focus-loss limit is recorded, not hidden
    When `gentle doctor` runs with a `list-clients` reading that names a focused pane
    Then the `== Focus (list-clients) ==` section states the limit: `focused_pane_id` persists when WezTerm loses OS focus
    And it offers no `idle_time` heuristic
    And a `list-clients` call that fails reads `Unreachable`, and the mux's own words appear, inert, in the Focus section and in the Notices
    And the oracle is green — Oracle: `crates/agentlemancer/tests/doctor_attention.rs` (`the_focus_section_names_the_os_focus_limit`, `a_failed_list_clients_is_recorded_in_the_muxs_own_words`)

  Scenario: criterion 18: First start shows no flood — and a later turn still shows Done
    Given a state file with no seen marks, and an event log holding turns that ended before agentlemancer started
    When agentlemancer starts, backfills the event log and captures its delivery watermark
    Then no Card reads Done for an edge at or below the watermark
    And a turn that ends after the watermark reads Done
    And with no watermark captured, no unmarked edge raises Done
    And a Card with a seen mark is judged by its mark across a restart
    And a pending Done of a Card with no mark reads seen after a restart: ADR-0029's accepted limit shows one Done too few, never one the user already looked at
    And the oracle is green — Oracle: `crates/agentlemancer-store/tests/state_file.rs` (`an_upgrade_backfill_with_no_marks_raises_no_done_and_a_later_turn_does`, `with_no_watermark_captured_no_unmarked_edge_raises_done`, `a_marked_card_keeps_the_stamp_test_across_a_restart`, `an_unmarked_pending_done_reads_seen_after_a_restart_the_accepted_limit`)

  Scenario: criterion 19: The seen field is add-only
    Then a seen mark round-trips through state.json as the add-only `seen` array of `{program, session, at}`
    And a file with no `seen` key loads with no mark, which reads seen
    And a file carrying `seen` still parses under the strict version-1 rules, and unknown keys are ignored
    And a wrong-typed `seen` entry is refused like every other wrong type
    And a later mark persists and reloads at that later value, never an earlier one
    And the oracle is green — Oracle: `crates/agentlemancer-store/tests/state_file.rs` (`a_seen_mark_round_trips_through_the_state_file`, `the_seen_key_is_written_as_an_add_only_array_of_program_session_at`, `a_file_with_no_seen_key_loads_with_no_mark_which_reads_seen`, `a_file_carrying_seen_still_parses_under_the_strict_v1_rules_and_ignores_unknown_keys`, `a_wrong_typed_seen_entry_is_refused_like_every_other_wrong_type`, `a_later_mark_persists_and_reloads_at_that_later_value_and_never_earlier`)

  Scenario: criterion 20: The measured opencode sequence
    Given one opencode Session that the TUI plugin reports, one event per tick
    Then these measured sequences read as follows, one state per event after `session.created`:
      | sequence              | events                                                              | states                  |
      | a permission, a tool  | session.status, permission.asked, permission.replied, session.idle  | Busy, Waiting, Busy, Done |
      | a busy tool run       | session.status, session.idle                                        | Busy, Done              |
      | a question            | session.status, question.asked, question.replied, session.idle      | Busy, Waiting, Busy, Done |
      | a dismissed question  | session.status, question.asked, question.rejected, session.idle     | Busy, Waiting, Busy, Done |
      | a rejected permission | session.status, permission.asked, permission.replied, session.idle  | Busy, Waiting, Busy, Done |
      | an Esc-Esc abort      | session.status, session.error with `aborted`                        | Busy, Idle              |
      | another error         | session.status, session.error                                       | Busy, Idle              |
      | a subagent's turn     | session.status, session.idle (the plugin folds the child's events)  | Busy, Done              |
    And the subagent gets no Card of its own: the plugin reports the root Session only
    And a second `session.idle` for the same turn is the same edge: once read, the Card stays Idle
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/opencode_edges.rs` (`p1_permission_then_a_tool_reads_busy_waiting_busy_done`, `p2_a_busy_tool_run_reads_busy_then_done`, `p3_a_question_reads_waiting_until_it_is_answered`, `p10_a_dismissed_question_is_busy_again_then_done`, `p5_a_rejected_permission_ends_the_turn`, `p4_an_esc_esc_abort_reads_idle_never_done`, `a_non_abort_session_error_reads_idle_never_done`, `p9_the_parent_family_reads_busy_then_done_and_no_child_card_exists`, `a_doubled_session_idle_folds_to_one_edge`)

  Scenario: criterion 21: A resume is not `Unknown` for a whole turn
    Given an opencode Session that was resumed, and the TUI plugin attaches to it
    When the plugin's `agentlemancer.session.attached` event carries the level it read at attach
    Then `busy`, `waiting` and `idle` place the Card Busy, Waiting and Idle on that tick
    And an `idle` level reads Idle, never Done
    And an absent or unrecognized level (`streaming`, `BUSY`, empty) invents nothing: the Card reads Unknown
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/opencode_edges.rs` (`the_level_read_on_attach_places_a_resumed_session`, `an_idle_level_on_attach_is_idle_never_done`, `an_absent_or_unrecognized_level_invents_nothing`)

  Scenario: criterion 22: The generated plugin is the reviewed bytes
    Given the opencode Integration's generated TUI plugin
    Then its `tui.js` and `package.json` equal, byte for byte, the reviewed files in `crates/agentlemancer-agents/tests/fixtures/opencode-tui-v4/`
    And the install plan writes exactly those bytes
    And asks pending at attach are hydrated by identity, and a turn faster than the reporter still reports every edge
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs` (`the_generated_tui_js_is_the_reviewed_bytes`, `the_generated_package_json_is_the_reviewed_bytes`, `the_install_plan_writes_exactly_the_reviewed_bytes`, `asks_pending_at_attach_are_hydrated_by_identity_not_by_count`, `a_turn_faster_than_the_reporter_still_reports_every_edge`)

  Scenario: criterion 23: The reporter honours the door
    Given the built `agentlemancer hook opencode` reporter, writing into a temp events root
    When it receives the opencode plugins' payloads on stdin
    Then `session.status`, `permission.replied`, `question.asked`, `question.replied`, `question.rejected` and `session.error` are persisted verbatim and fold to their meanings
    And `permission.asked`, `session.idle` and `agentlemancer.session.attached` keep the meanings they had
    And `aborted` is recorded as event detail only when it is the literal `true`
    And an attach `level` of exactly `busy`, `waiting` or `idle` adds the hydrated claim; any other value keeps the plain attach meaning
    And an unknown field is ignored and not persisted, and an unknown kind is persisted and bears no transition
    And a payload with no session, garbage, or an oversized id is dropped, and the reporter still exits 0
    And nothing is written outside the events root
    And the oracle is green — Oracle: `crates/agentlemancer/tests/opencode_reporter_v2.rs` (`every_new_spelling_persists_verbatim_and_folds_to_its_meaning`, `the_v1_spellings_keep_their_meanings`, `an_abort_is_recorded_as_event_detail_only_for_a_literal_true`, `an_exact_attach_level_adds_the_hydrated_claim_and_any_other_keeps_the_v1_meaning`, `an_unknown_field_is_processed_normally_ignored_and_not_persisted`, `an_unknown_kind_spelling_is_persisted_and_bears_no_transition`, `a_missing_session_garbage_or_an_oversized_id_is_dropped_and_still_exits_zero`, `nothing_is_ever_written_outside_the_events_root`)

  Scenario: criterion 24: Install, upgrade, uninstall
    Given a temp opencode config, never a real one
    Then planning the install writes nothing
    And an installed generation 1, 2 or 3 TUI package is rewritten in place to the current generation, and a second install plans no rewrite of it
    And a foreign file at any generated path (`package.json`, `tui.js`, the server plugin `agentlemancer.js`) is refused, naming the file, with nothing written
    And `tui.json` is the user's file to merge into: their `theme`, `keybinds` and own `plugin` entries are kept, and agentlemancer's entry is added once
    And an invalid `tui.json`, or a `plugin` value that is not an array, is refused with nothing written
    And uninstall removes every generation and only agentlemancer's own `tui.json` entry, and a second uninstall changes nothing
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_install_upgrade.rs` (`planning_has_no_side_effects`, `an_installed_v1_v2_or_v3_package_is_rewritten_in_place_to_v4`, `a_foreign_occupant_at_any_generated_path_is_refused_with_nothing_written`, `tui_json_is_a_user_owned_merge_target`, `an_invalid_tui_json_or_a_non_array_plugin_value_is_refused_with_no_writes`, `uninstall_removes_every_generation_and_only_agentlemancers_entry`)

  Scenario: criterion 25: `gentle doctor` says what is installed
    When `gentle doctor` runs
    Then the Engine section names the compiled-in manifest's source and version
    And the Focus section names this tick's reading: `Known`, `NoClients`, `NoFocusField` or `Unreachable`
    And the opencode TUI package reads `current` when it is this build's bytes and `tui.json` registers it, `outdated` with the exact `gentle integration install opencode` command for an older generation, and `differs` for edited bytes
    And a package that no `tui.json` registers, or whose `plugin` value is not a list, never reads `current`
    And the omp extension row reads `absent`, `matches`, `differs`, or `outdated` with the `gentle integration install omp` command
    And the oracle is green — Oracle: `crates/agentlemancer/tests/doctor_attention.rs` (`the_engine_section_names_the_manifest_source_and_version`, `the_focus_section_names_the_reading_or_its_honest_absence`, `a_current_opencode_tui_package_reads_current`, `a_v1_or_v3_opencode_tui_package_reads_outdated_with_the_exact_command`, `a_v3_opencode_tui_package_with_different_bytes_reads_differs_never_current`, `a_package_no_tui_config_registers_never_reads_current`, `the_omp_extension_row_reads_matches_outdated_differs_or_absent`)

  Scenario: criterion 26: The tick still costs what it promises
    Then a tick calls `list-clients` exactly once, and the tick trace names it in its rows
    And a Busy Claude Card declined by the cap, and one declined by the budget, are recorded with their reason and keep their first-pass Busy
    And the oracle is green — Oracle: `crates/agentlemancer/tests/doctor_tick_cost.rs` (`a_tick_calls_list_clients_exactly_once_and_names_it`, `a_busy_claude_card_declined_by_the_cap_is_recorded_and_keeps_its_first_pass_state`, `a_busy_claude_card_declined_by_the_budget_is_recorded_and_keeps_its_first_pass_state`)

  Scenario: criterion 27: Done looks right in the sidebar
    Given a Done Card and an Idle Card in one Crypt
    Then the Done Card's row in Needs you draws `✓` (`+` in the ASCII tier), and when selected its second line reads `cc · Done` (`cc - Done` in ASCII), at the design width and at the minimum width
    And the first line is the count `◆n ✓m` (`!n +m` in ASCII) exactly when some Card is Waiting or Done
    And the count includes Cards in a collapsed Crypt and Cards parked in the Shadowrealm
    And the count line is chrome: a click on it selects nothing, and the Cards stay clickable
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/render.rs` (`a_done_card_draws_its_check_its_ascii_plus_and_the_word_done_at_both_widths`, `the_header_count_is_the_first_line_exactly_when_something_waits_or_is_done`, `the_count_includes_cards_hidden_in_a_collapsed_crypt`, `the_count_includes_cards_parked_in_the_shadowrealm`, `the_count_line_is_chrome_a_click_on_it_selects_nothing_and_cards_stay_clickable`)

  Scenario: criterion 28: All three themes carry Done
    Then every shipped theme (cold_crypt, seance, votive) loads with a Done colour of its own, different from its base and from every other state colour
    And the Done colour is a role of the role table, held by the contrast gate like every state colour
    And a theme missing its Done colour, or whose Done colour fails the contrast gate, is refused at load, never given a fallback
    And the oracle is green — Oracle: `crates/agentlemancer-ui/src/theme/load.rs` (`theme_done_acceptance_tests`)

  Scenario: criterion 29: The lexicon table holds
    Then the lexicon has a Done row whose necromancer and plain words are both "Done"
    And every word set labels the Done state "Done"
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/lexicon.rs` (`done_has_a_row_with_both_columns_and_the_same_plain_word`)

  Scenario: criterion 30: The Finder names Done
    Given the Finder over a Catalog in which one Card is Done
    When the user types `st:done`, or the prefix `st:don`
    Then only the Done Card is listed
    And `st:idle` no longer lists it, and every other `st:` query, and a miss, lists what it did before
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/finder.rs` (`st_done_completes_and_filters_done_and_nothing_else_moves`)

  Scenario: criterion 31: J20 — the Claude-shaped pane, end to end
    Given a headless WezTerm the journey starts, and a fixture program named `claude` that writes Claude Code 2.1.288's titles and screens and reports hooks through the real `agentlemancer hook claude`
    When its title turns `✳` with no hook since the turn's last report
    Then the real `gentle` sidebar ends the stale Busy
    And a permission dialog on an unreported pane's screen reads Waiting
    And no byte read off either pane is ever drawn
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/claude_title_journey.rs` (`j20_an_idle_title_ends_a_stale_busy_and_a_dialog_reads_waiting`), an ignored journey: `cargo build --workspace && cargo test -p agentlemancer-e2e --test claude_title_journey -- --ignored --test-threads=1`

  Scenario: criterion 32: J21 — opencode, end to end
    Given the opencode TUI plugin and server plugin, installed by `gentle integration install opencode` into the journey's own temp config
    Then a real `gentle` reads an opencode Session Busy during a turn, Waiting during a question, and Done after it
    And a task subagent never gets a Card of its own
    And the REAL OPENCODE path runs first (temp HOME/XDG, LOCAL model, installed plugins, a proved subagent), the PLUGIN REPLAY path only when the endpoint or binary is missing, each labelled
    And the real-opencode path needs an `opencode` binary and `$AGENTLEMANCER_E2E_LOCAL_MODEL` naming a reachable local model endpoint; the replay path needs `node`
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/opencode_states_journey.rs` (`j21_an_opencode_turn_reads_busy_waiting_and_done_and_a_subagent_gets_no_card`), an ignored journey: `cargo build --workspace && cargo test -p agentlemancer-e2e --test opencode_states_journey -- --ignored --test-threads=1`

  Scenario: criterion 33: J22 — Done appears and is cleared by Jump
    Given a turn that ends in an unfocused pane of a headless WezTerm, where `list-clients` lists no client
    Then the real sidebar shows the Card Done
    When the user presses enter on it to Jump
    Then it reads Idle and the seen mark is written into state.json
    And a second agentlemancer instance reloads the mark and does not show the Done again
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/done_seen_journey.rs` (`j22_done_appears_jump_clears_it_and_a_second_instance_reloads_the_mark`), an ignored journey: `cargo build --workspace && cargo test -p agentlemancer-e2e --test done_seen_journey -- --ignored --test-threads=1`

  Scenario: criterion 34: NOTICE and the copied rule file carry herdr's attribution
    Then NOTICE and the header of `crates/agentlemancer/src/rules/claude.toml` each name herdr, Apache-2.0 and commit `a124eed7`
    And the oracle is green — Oracle: `crates/agentlemancer/tests/notice_attribution.rs` (`notice_and_the_copied_rule_file_carry_herdrs_attribution`)

  Scenario: criterion 35: The battery is green
    When `scripts/battery-test.sh` runs
    Then each of its stages passes: `cargo test --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `cargo doc --workspace --no-deps` with warnings denied
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  Scenario: criterion 36: The e2e suite is green
    When every ignored e2e journey runs, one at a time
    Then every journey passes
    And the oracle is green — Oracle: `cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1`

  Scenario: criterion 37: Today's order is untouched (regression-only)
    Given six Cards in one project, the last of them Done
    Then the count line costs the list one row
    And the project tree lists all six in their own order: the Done Card is not moved for its state
    And Needs you holds a copy of the Done Card alone
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/render.rs` (`the_count_line_displaces_one_card_row_and_the_order_never_changes`)

  Scenario: criterion 38: omp's derivation does not move (regression-only)
    Given an omp pid on pane 7 whose stale argv names Session A, earlier hook events for A on pane 7, and whose one open session file is Session B's
    Then A holds neither pane 7 nor the pid, so a Slay on A can never signal B's process
    And when B is catalogued, B holds the pane and the pid (ADR-0028)
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/omp_fd_hook_arbitration.rs` (`a_stale_hook_claim_does_not_keep_the_old_session_on_an_uncatalogued_owners_process`, `the_proven_fd_owner_gets_the_pane_a_stale_hook_claim_contests`)

  Scenario: criterion 39: The photographed dialog still reads Waiting (regression-only)
    Given a live Claude Code Session with no Integration, whose own pane shows the permission dialog captured in `docs/captures/2026-08-11-claude-permission-dialog.txt`
    Then the real sidebar reads its Card Waiting
    And when the dialog leaves the screen, the Card falls back to Unknown
    And the same dialog under an idle title reads Waiting in J20
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/screen_corroboration.rs` (`j9_a_permission_dialog_on_screen_is_waiting_and_taking_it_away_is_not`), `crates/agentlemancer-e2e/tests/claude_title_journey.rs` (`j20_an_idle_title_ends_a_stale_busy_and_a_dialog_reads_waiting`), ignored journeys: `cargo build --workspace && cargo test -p agentlemancer-e2e --test screen_corroboration --test claude_title_journey -- --ignored --test-threads=1`

  Scenario: criterion 40: The plugin survives a hostile host
    Given the generated, installed opencode TUI plugin bytes loaded under node in a stub TUI host
    When a payload is hostile, the host's API throws, the reporter is missing, closes its stdin or never reads, or an emission fails
    Then no error escapes into the host, and later events still report
    And a handler that blocks the render thread, a disposer that blocks, a timer kept past dispose, a plugin that keeps node alive after dispose, and an import that blocks are each caught; after dispose nothing is subscribed
    And only the selected root Session reaches the wire, a reply reports the turn working again only when the family's pending asks reach zero, and an abort is `session.error` with `aborted`, the idle pair after it dropped
    And a failed terminal emission never commits its baseline and is retried once
    And the server plugin returns no hooks inside the TUI worker and keeps the shipped reporting for `opencode run` and `--mini`
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs` (the criterion 40 section, among them `a_handler_thrown_out_of_by_a_hostile_payload_never_escapes_and_later_events_still_report`, `a_hostile_api_never_escapes_into_the_host`, `a_reporter_that_closes_stdin_or_never_reads_harms_nothing`, `a_handler_that_blocks_the_render_thread_is_caught`, `a_disposer_that_blocks_is_caught`, `a_timer_retained_past_the_dispose_bound_is_caught`, `a_plugin_that_keeps_node_alive_after_dispose_is_caught`, `a_plugin_whose_import_blocks_is_caught`, `after_dispose_nothing_is_subscribed`, `only_the_selected_root_reaches_the_wire_and_switching_back_reuses_nothing`, `replies_write_turn_working_only_when_the_familys_pending_asks_reach_zero`, `an_abort_is_session_error_with_aborted_and_the_idle_pair_after_it_is_dropped`, `a_failed_terminal_emission_never_commits_its_baseline_and_is_retried_once`, `the_server_plugin_stays_silent_under_the_tui_worker_and_keeps_reporting_for_opencode_run`)

  Scenario: criterion 41: An interrupted omp turn is never Done
    Given an omp Session whose turn started with `agent_start`
    When its `agent_end` carries `"aborted":true`
    Then the Card reads Idle, never Done: on that tick, with a seen mark older than the stamp, and after a restart
    And an `agent_end` without the stamp reads Done
    And a successful turn after an aborted one reads Done again
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/done_seen.rs` (`an_aborted_omp_turn_claims_idle_and_never_shows_done`, `an_unstamped_omp_agent_end_mints_done_exactly_as_arc_13_mints_finished`, `a_successful_omp_turn_after_an_abort_is_done_able_again`)

  Scenario: criterion 42: The omp extension stamps a proved abort, and only one
    Given the installed omp extension, whose first line is `// agentlemancer-integration omp-v3`, run under node in a stub omp host
    When an `agent_end` arrives whose last message is an assistant message with `stopReason` `"aborted"`
    Then the reported payload carries exactly one added field, `"aborted":true`
    And every other shape of the messages (absent, not an array, empty, a user message, another or a mistyped stop reason, a later assistant message that did not abort) leaves the payload byte-identical to the unstamped one
    And a messages getter that throws is contained and stamps nothing
    And an `agent_end` with `willContinue` is never reported, so never stamped
    And the stamp adds no subscription and no timer
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/omp_extension.rs` (`the_installed_extension_carries_the_omp_v3_marker_under_the_shared_prefix`, `a_proved_abort_adds_exactly_one_aborted_true_to_the_agent_end_payload`, `every_other_shape_leaves_the_agent_end_payload_byte_identical`, `a_hostile_messages_getter_is_contained_and_stamps_nothing`, `a_will_continue_agent_end_is_never_stamped_because_it_is_never_reported`, `the_stamp_adds_no_subscription_and_no_timer`)

  Scenario: criterion 43: The abort field honours the door
    Given the built `agentlemancer hook omp` reporter
    When an omp `agent_end` payload carries `"aborted":true`
    Then the line is persisted with `aborted: true` added, and it reloads to `TurnErrored`
    And an absent, false or wrong-typed `aborted` is not persisted, and the line reloads to `Finished`
    And `aborted` is read only on an omp `agent_end`
    And the oracle is green — Oracle: `crates/agentlemancer/tests/omp_hook_reporter.rs` (`a_literal_true_aborted_is_persisted_add_only_and_reloads_to_turn_errored`, `absent_false_or_garbage_aborted_reads_as_not_aborted`, `aborted_is_read_only_on_an_omp_agent_end`)
