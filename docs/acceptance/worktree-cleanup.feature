Feature: Worktree cleanup: `merged` (#7), `d`'s typed forced deletion (#8), `P` prune (#6), and turn, model, tool and waiting time for every Harness (#10, #9)
  A proven-merged worktree reads `merged` where its `+x −y` count was. A worktree git refuses for
  uncommitted work can be deleted from `d` through a second dialog and its typed name (ADR-0055 and
  its amendment). `P` on a repository's header prunes its stale worktree registrations behind a
  preview (ADR-0056). Every Harness reports turn, model, tool and waiting time by one set of rules,
  and Claude Code's turn time leaves out the aggregate record a background agent writes (ADR-0049's
  amendment "one set of timing stats for every Harness" and its addenda). Each scenario names its
  oracle: a test, or a manual check on a real machine.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, PI_CODING_AGENT_DIR, data dir and config dir
    And every repository is a temp-dir git sandbox with no inherited git configuration
    And D1, D3, D4 and D5 name native captures committed under crates/agentlemancer-agents/tests/fixtures (claude-ledger-d1, opencode-d3, omp-d4, claude-ledger-d5), each README saying what the capture holds; C1, C5 and C8 name Claude Code transcripts under crates/agentlemancer-agents/tests/fixtures/claude-ledger (constants in crates/agentlemancer-agents/tests/claude_ledger.rs)
    And every other record or event-log line a test writes says in the test that it is constructed
    And every e2e journey runs in a private headless WezTerm with a cleared environment

  Scenario: W7.1 — squash-merged and truly merged worktrees read `merged`; `i` keeps the count
    Given a worktree whose branch was squash-merged into the base (Landed) and one merged with a merge commit (Merged)
    When the list is drawn at 80, 92 and 187 columns and the worktree is selected beside the list
    Then the row's lines slot and the worktree detail's `lines` read `merged`, in the `+` count's colour, with no count beside it
    And the full and the compact Quest's git line read `merged`, and the uncommitted counts are still said
    And `i` shows `lines: +x −y`, the raw count, in every case
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`merged_reads_merged::w7_1_w7_2_the_lines_column_reads_merged_only_for_a_proven_merge_in_every_tier_and_cut`, `merged_reads_merged::w7_1_the_worktree_detail_reads_merged_and_i_keeps_the_raw_count`), `crates/agentlemancer-ui/tests/immersive_sheet.rs` (`w7_1_the_full_and_compact_quest_read_merged_for_a_proven_merge_and_the_count_otherwise`), J53 `crates/agentlemancer-e2e/tests/merged_worktree_journey.rs` (`j53_squash_and_true_merges_read_merged_on_the_row_and_in_the_detail_and_i_keeps_the_count`, `j53_the_immersive_quest_of_an_agent_in_a_squash_merged_worktree_says_merged`)

  Scenario: W7.2 — every merge state × PR answer; a PR proof is about one tip
    Given worktrees whose merge fact is Merged, Landed, PartlyLanded, Unmerged, unknown or not asked, and whose PR is merged at the listed HEAD, merged at another head, open, draft, closed or absent
    Then only Merged, Landed and a PR merged with its head at the listed HEAD read `merged`; every other combination keeps its `+x −y`
    And a PR merged at the tip reads `merged` while local git reads Unmerged, and a commit that moves the tip brings the count back at once
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`merged_reads_merged::w7_1_w7_2_…`, `merged_reads_merged::w7_2_a_moved_tip_drops_a_pr_only_proof_at_once_and_a_git_proof_needs_no_pr`; `merged_boundaries::w7_2_every_merge_state_pr_answer_and_sampled_tip_reads_merged_only_when_proven` — every merge answer × every `gh` answer, including `[github] pull_requests` off, unknown and not applicable, a merged PR with its head unread, × the sampled tip's four answers —, `merged_boundaries::w7_2_w7_3_a_proven_row_says_merged_whatever_its_lines_and_an_unproven_keeps_every_lines_answer` — every lines answer — and `merged_boundaries::w7_2_a_proof_kept_for_hours_reads_merged_with_no_age_and_a_count_keeps_none`), `crates/agentlemancer-ui/tests/immersive_sheet.rs` (`w7_2_w7_3_the_quest_reads_merged_only_for_a_proof_in_every_tier_without_colour_and_at_short_heights`), J53 (`j53_a_pr_merged_at_the_tip_reads_merged_until_the_tip_moves`)

  Scenario: W7.3 — widths, tiers and anchoring
    Given the same worktrees at 40, 79, 80, 92, 104, 105, 124, 125 and 187 columns in the unicode, nerd-font and ascii tiers
    Then below 80 the row has no lines word, from 80 `merged` sits in the 16-cell lines column where the count sat, and the other blocks keep their right-anchored places
    And an ascii frame holding `merged` draws no character outside 7-bit
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`merged_reads_merged::w7_1_w7_2_…`, `merged_reads_merged::w7_3_merged_is_seven_bit_in_ascii_and_the_same_word_in_every_tier`; `merged_boundaries::w7_3_the_slot_reads_merged_in_both_presentations_every_tier_without_colour_and_at_short_heights`, `merged_boundaries::w7_1_w7_3_the_worktree_detail_reads_merged_in_both_presentations_tiers_and_without_colour`), `crates/agentlemancer-ui/tests/immersive_sheet.rs` (`w7_2_w7_3_the_quest_reads_merged_only_for_a_proof_in_every_tier_without_colour_and_at_short_heights`: both presentations are covered by the slot, the detail and the Quest cases together — the Quest exists in immersive only)

  Scenario: W8.1 — dirty, untracked-only and submodule worktrees: git refuses, then the typed name deletes
    Given a worktree with a modified and a staged file, one with only an untracked file, and a clean one holding a populated submodule with a commit only it holds
    When `d` and Yes run the plain removal and git refuses it
    Then a second dialog asks `Delete the worktree "<name>" and its uncommitted work?`, quotes `git refused:`, lists `<m> modified · <s> staged · <u> untracked`, the paths and `submodule <path> — its repository and every commit only it holds`, carries the branch line, and shows the name above `Type the worktree's name to delete it:`
    And the exact name and enter delete the folder and the registration — and the submodule's private repository — while an unmerged branch is kept and `u` undoes nothing
    And the oracle is green — Oracle: J54 `crates/agentlemancer-e2e/tests/forced_remove_journey.rs` (`j54_dirty_untracked_and_submodule_worktrees_are_refused_then_deleted_by_their_typed_name`); inline tests in `crates/agentlemancer/src/removal/tests.rs` (`a_forced_removal_reaches_only_the_forced_call_and_reports_the_removed_worktree`, `a_forced_removal_that_git_refuses_is_read_back_and_nothing_after_it_runs`) and `crates/agentlemancer-system/src/worktree_remove.rs` (`a_forced_removal_runs_git_with_the_one_force_and_a_refusal_is_the_same_error_as_plain`)

  Scenario: W8.2 — no offer without a completed refusal of a known, non-empty, unlocked loss
    Given a locked dirty worktree, a clean worktree, and `gentle worktree remove` on a dirty one
    Then the locked one is refused by git, offered nothing, and the notices say `no forced deletion is offered: it is locked`
    And the clean one is removed by the plain removal with no second dialog, and the CLI never forces
    And a `git` that is ended by a signal (with empty stderr or with a half-written refusal) is no completed refusal: the notices say `git worktree remove was ended by signal 15 before it finished`, no second dialog opens, `--force` is never run, and the folder, its registration and its branch are untouched
    And the oracle is green — Oracle: J54 (`j54_a_locked_worktree_is_offered_nothing_a_clean_one_needs_no_second_dialog_and_the_cli_never_forces`, `j54_a_git_ended_by_a_signal_is_not_a_refusal_and_offers_nothing`), `crates/agentlemancer-system/tests/worktree_remove_adapter.rs` (`w8_1_a_removal_git_ended_by_a_signal_is_no_command_failure_whatever_it_wrote`); inline tests in `crates/agentlemancer/src/execute.rs` (`a_completed_refusal_of_d_read_back_listed_and_present_over_known_work_arms_the_offer`, `every_other_result_arms_nothing_and_adds_no_line`, `a_refusal_that_arms_nothing_says_why_in_one_of_adr_0055s_lines`), `crates/agentlemancer/src/removal/tests.rs` (`a_forced_removal_that_removed_then_failed_is_told_from_the_world_not_the_error`, `a_signalled_remover_is_said_as_such_and_never_as_git_refusing`) and `crates/agentlemancer-core/src/worktree_remove/force/tests.rs` (`an_unknown_or_truncated_record_is_unread_never_empty`)

  Scenario: W8.3 — every gate and the byte-identical loss set at the typed confirmation; the same-status residual
    Given the second dialog is open
    When a path appears in the worktree, or the worktree is locked, before the name is submitted
    Then nothing is written and the refusal says `its uncommitted work changed since you confirmed` or `it is locked`
    And the plain removal's gates are asked again on fresh facts: a living agent arriving in the worktree, a worktree creation or a sweep this cockpit is running, or no fresh facts at all each refuse with their own words
    But when a dirty file is rewritten with its status line unchanged, the typed name deletes it: ADR-0055's amendment accepts this residual; it is not protected against
    And the oracle is green — Oracle: J54 (`j54_changed_status_bytes_or_a_lock_while_the_field_is_open_write_nothing`, `j54_a_same_status_content_edit_is_the_accepted_residual_and_is_deleted`, `j54_a_living_agent_arriving_while_the_field_is_open_refuses_the_deletion`); inline tests in `crates/agentlemancer-core/src/worktree_remove/tests.rs` (`the_plain_gates_are_asked_again_on_fresh_facts_and_refuse_with_their_own_words`, `the_lock_and_the_loss_are_re_read_and_only_changed_bytes_refuse`, `a_target_that_is_not_the_confirmed_one_is_refused`)

  Scenario: W8.4 — only the exact basename confirms; the warnings are reachable at 40 columns
    Given the second dialog is open
    Then `y`, an empty field, a wrong, short or differently cased name each say `type "<name>" to delete it` inline and delete nothing, and `esc` closes with nothing written
    And at 40 columns and a short height the warnings (counts, paths, `and <k> more`, submodule, branch, open-pane and Dead-Card lines) are reachable by scrolling while the field stays usable, a hostile path name is drawn inert, and the full name is directly above the field
    And the branch, open-pane and Dead-Card lines are the first dialog's own as it was answered: a box flipped with `space` reads `[ ]` in the second dialog and keeps the branch, an unflipped one reads `[x]` and the branch goes with the worktree
    And only the exact raw basename confirms: a folder whose name is not valid text is never deleted and opens no dialog (`d` refuses it before git runs; the offer's own check, `its name is not valid text`, is a second line of defence, tested inline)
    And the oracle is green — Oracle: J54 (`j54_dirty_untracked_and_submodule_worktrees_…`, `j54_at_40_columns_the_warnings_the_name_and_the_field_are_reachable`, `j54_the_long_hostile_dialog_is_reachable_by_scrolling_at_40_columns_and_a_short_height`, `j54_the_second_dialog_carries_the_first_dialogs_lines_as_answered`, `j54_a_basename_that_is_not_text_is_never_offered_the_forced_deletion`); inline tests in `crates/agentlemancer-core/src/worktree_remove/force/tests.rs` (`a_known_loss_on_an_unlocked_worktree_with_a_text_name_offers_the_raw_basename`) and `crates/agentlemancer-core/src/worktree_remove/tests.rs` (`a_wrong_empty_cased_or_lossy_name_is_refused_before_anything_else`)

  Scenario: W8.5 — the sweep, the offer after a Bury and the CLI stay plain
    Then `gentle worktree remove` refuses a dirty worktree without forcing, and the existing J42/J44 and `worktree_remove_cli.rs` cases stay green unchanged
    And the first dialog's branch answer is the only consent the forced deletion carries: a branch tip that moves after the first dialog — before its Yes, or while the second dialog is open — keeps the branch, which stays at the tip it moved to, while the worktree is deleted (ADR-0055: the branch consent is the first answer, narrowed and never widened)
    And the oracle is green — Oracle: J54 (`j54_a_locked_worktree_…_and_the_cli_never_forces`, `j54_a_branch_tip_that_moves_after_the_first_dialog_keeps_the_branch_through_the_forced_deletion`), `crates/agentlemancer/tests/worktree_remove_cli.rs`, J42, J44; inline test in `crates/agentlemancer-core/src/worktree_remove/tests.rs` (`the_branch_consent_is_the_first_answer_narrowed_by_fresh_facts_never_widened`)

  Scenario: W8.6 — the loss set is read in the removal's environment
    Given a repository with a configured clean filter that the sealed probe disables
    Then the loss set read through the remover's environment agrees with git's refusal, and NUL, non-UTF-8, unmerged, nested, submodule, malformed and timed-out reads never become an empty loss
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/worktree_remove_adapter.rs` (`w8_6_a_configured_clean_filter_is_run_by_the_loss_read_and_not_by_the_sealed_probe`, `w8_6_a_loss_read_with_non_text_paths_keeps_the_raw_bytes`, `w8_6_a_loss_read_that_git_fails_is_unread_never_empty`, `w8_6_a_loss_read_ended_by_a_signal_is_unread_never_empty`, `w8_6_a_loss_read_that_outlasts_its_bound_is_unread_and_stopped`, `w8_6_a_loss_read_whose_second_call_fails_is_unread_never_empty`, `w8_6_a_loss_read_of_a_status_record_it_does_not_know_is_unread_never_empty`); inline tests of `LossSet::parse` in `crates/agentlemancer-core/src/worktree_remove/force/tests.rs`, and of the adapter's argv in `crates/agentlemancer-system/src/worktree_remove.rs` (`the_loss_reads_are_git_s_own_status_and_submodule_status`)

  Scenario: W6.1 — `P` previews every eligible stale registration; No writes nothing; Yes prunes
    Given a repository whose two linked worktrees' folders were moved away outside git, one locked worktree also gone, and one present worktree
    Then repeated gathers prune nothing
    And `P` on its header asks `Prune stale worktree registrations in "<project>"?` over both gone registrations only, defaulting to No
    And `enter` (No) and `esc` write nothing; `y` prunes, the footer says `Pruned 2 registrations` and the listing refreshes
    And no folder, branch or `state.json` byte changes, and `u` still undoes an earlier Bury
    And the oracle is green — Oracle: J55 `crates/agentlemancer-e2e/tests/prune_journey.rs` (`j55_p_previews_every_stale_registration_no_writes_nothing_and_yes_prunes_and_refreshes`), `crates/agentlemancer-system/tests/worktree_prune.rs` (`w6_1_native_prune_removes_exactly_the_prunable_entries_and_no_folder_or_branch`, `w6_1_the_default_listing_matches_the_porcelain_flags_the_probe_reads`)

  Scenario: W6.2 — a moved set, a folder that is there, and git's own eligibility
    Given the preview is open
    When a previewed folder comes back, or another registration becomes stale, before Yes
    Then nothing is written and `Registrations could not be pruned` is shown
    And a `prunable` registration whose folder is there, or cannot be read, refuses the whole prune before any question
    And git's dry run must count exactly the previewed registrations — it also counts a registration the listing cannot show
    And the oracle is green — Oracle: J55 (`j55_a_set_that_changed_before_yes_writes_nothing_and_refuses_visibly`, `j55_a_prunable_registration_whose_folder_is_there_refuses_the_whole_prune`), `crates/agentlemancer-system/tests/worktree_prune.rs` (`w6_2_an_empty_folder_at_a_gone_worktrees_path_is_prunable_and_git_prunes_it`, `w6_2_git_prunes_a_registration_its_listing_does_not_show_so_the_dry_run_count_must_agree`, `w6_2_a_gone_folder_restored_before_the_prune_is_no_longer_prunable`, `w6_2_git_reads_a_folder_it_cannot_search_as_prunable_where_the_survey_reads_unknown`); inline tests in `crates/agentlemancer-core/src/prune/tests.rs` (`a_non_zero_lost_or_timed_out_run_is_told_from_the_listing_not_the_exit`, `nothing_observed_pruned_or_no_read_back_is_never_a_count`) and `crates/agentlemancer/src/prune.rs` (`a_failed_prune_is_still_read_back_never_assumed_unchanged`)

  Scenario: W6.3 — the key, its words and its refusals
    Then `P` on a worktree row says `P prunes a project's stale registrations — select its header first`, and `?` names `P prune registrations`
    And the preview's marked answer starts on `[No]`; `tab`, `left` and `right` move it and write nothing; `enter` answers the marked one (`[No]` closes, `[Yes]` prunes), `y` is Yes, `n` and `esc` cancel, and a re-opened preview starts on `[No]` again
    And a preview longer than the screen scrolls to its last candidate with `down`, `pagedown` and `end` and back with `home`, in both presentations at 40, 92 and 140 columns and a short height and at 92 columns and 24 rows, while the answer line and the key line stay on screen, `tab` while scrolled moves only the marked answer, `enter` on `[No]` writes nothing and `y` after scrolling prunes every candidate
    And the oracle is green — Oracle: J55 (`j55_p_elsewhere_says_why_and_the_key_map_names_it`, `j55_the_marked_answer_moves_with_tab_and_the_arrows_and_enter_answers_it`, `j55_a_long_preview_scrolls_to_its_last_candidate_with_the_answer_fixed_in_the_plain_presentation`, `j55_a_long_preview_scrolls_to_its_last_candidate_with_the_answer_fixed_in_the_immersive_presentation`)

  Scenario: T10.1 — a background agent's aggregate record is never added to turn time
    Given D1 (Claude Code 2.1.312: 18 `turn_duration` records, Σ 216 210 ms, two of them aggregates its background agents left behind, on lines 141 and 188) and C1 (61 records, Σ 7 339 292 ms, the aggregates on lines 680 and 2947)
    Then turn time is the wall of the turns (ADR-0049): D1 reads 199 395 ms, estimated, with neither aggregate counted, and C1 reads an estimated wall that agrees with the independent oracle
    And D1's model time reads 159 452 ms, estimated, beside an exact busy of 178 445 ms from its covering checkpoint
    And every step of D1 (each a byte prefix of the final transcript) agrees with the oracle, and a longer prefix never reads a shorter wall
    And C1's line 551, the first record after the pending run of lines 460 and 471, beginning 26 minutes after that run ended, is an ordinary turn: no pending-count drop
    And a closer with no timestamp, with no duration, or reaching back to no turn is left out and the wall reads partial, never a smaller exact value
    And a `pendingWorkflowCount` of any value on any record changes no figure, and a record whose `durationMs` is missing reads the wall partial whatever a marker says (constructed records, each saying so)
    And three records inserted before line 121 change nothing: the classifier reads records, not line numbers
    And a Session with no background agent (C5, a `claude-ledger-live` transcript, and C1 before its first pending record) agrees with the oracle
    And the independent oracle reads D5's nine turn walls to the millisecond
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_ledger.rs` (`t10_1_d1_turn_wall_leaves_out_the_two_aggregates`, `t10_1_every_d1_step_reads_the_oracles_wall`, `t10_1_the_c1_wall_is_the_oracles_and_never_the_two_aggregates_added`, `t10_1_a_closer_that_does_not_overlap_its_run_is_an_ordinary_turn_never_a_pending_count_drop`, `t10_1_a_closer_that_cannot_be_placed_is_partial_never_a_smaller_exact_wall`, `t10_1_a_pending_workflow_marker_decides_nothing`, `t10_1_an_absent_duration_reads_partial_whatever_a_marker_says`, `t10_1_the_classifier_reads_records_not_line_numbers`, `t10_1_a_session_with_no_background_agent_reads_the_oracles_wall`, `t10_1_the_oracle_reads_d5s_nine_walls_to_the_millisecond`) with the independent `crates/agentlemancer-agents/tests/support/claude_oracle.rs`

  Scenario: T10.2 — chunk boundaries, an append, forks, and the real doctor and `I`
    Then D1 reads the same wall at every chunk budget (1, 4 095, 4 096 and 65 536 bytes, and unbounded) and after the append that brings its aggregate on line 188
    And a workflow marker on line 36, or one arriving by append on the last line, changes no figure at any budget
    And a fork that copied D1's pending run owns none of the copies, the same fork with its parent gone reads turn time unknown, and a pending record written twice agrees with the oracle
    And `gentle doctor` reads `turn time ~199.4 s` for D1 and an estimated turn time for C1, never a sum of records (`216.2 s` or `145.7 s` for D1, `7339.3 s` or `5346.5 s` for C1)
    And `I` shows C1's turn time as an estimated wall from its turn records
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_ledger.rs` (`t10_2_d1_agrees_at_every_chunk_boundary_and_across_the_append_that_brings_its_aggregate`, `t10_2_a_workflow_marker_agrees_with_the_oracle_at_every_chunk_boundary_and_across_the_append`, `t10_2_a_fork_a_duplicated_uuid_and_an_unknown_ancestor_agree_with_the_oracle`), `crates/agentlemancer/tests/ledger_doctor.rs` (`t10_2_doctor_reads_turn_time_without_the_background_aggregates`), J46 `crates/agentlemancer-e2e/tests/claude_ledger_journey.rs` (`fixture_info_words`)

  Scenario: T10.3 — the D1 fixture holds the records its README lists
    Given the committed D1 transcript
    Then its `turn_duration` records are the 18 its README lists, Σ 216 210 ms, four of them carrying `pendingBackgroundAgentCount` (lines 130, 164, 171 and 179), and no record carries another `pending…Count` key
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_ledger.rs` (`t10_1_the_d1_fixture_holds_the_records_its_readme_lists`)

  Scenario: the Quest's counts give way to `merged` only for a proven merge
    Then for a proven-merged branch the Quest's lines read `merged`; for every other branch the full diff counts remain
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/immersive_sheet.rs` (`w7_1_the_full_and_compact_quest_read_merged_for_a_proven_merge_and_the_count_otherwise`), J53 (`j53_the_immersive_quest_of_an_agent_in_a_squash_merged_worktree_says_merged`)

  Scenario: the battery, the journeys in both presentations, and a real cockpit
    Then `scripts/battery-test.sh` passes with zero warnings — Oracle: `scripts/battery-test.sh`
    And J53, J54 and J55 pass in the plain and the immersive presentation — Oracle: `scripts/e2e-local.sh`, which runs the e2e journeys in Docker in both presentations; CI does not run it
    And in a real cockpit over real repositories, a proven-merged worktree reads `merged`, a dirty worktree is deleted through `d`, git's refusal and its typed name, and `P` prunes a repository's stale registrations — Oracle: manual check on a real machine, not automated

    | item | proof |
    | W7.1 | cells.rs, immersive_sheet.rs, J53 |
    | W7.2 | cells.rs, immersive_sheet.rs, J53 |
    | W7.3 | cells.rs, immersive_sheet.rs |
    | W8.1 | J54, inline removal and adapter tests |
    | W8.2 | J54, worktree_remove_adapter.rs (signal), inline execute.rs, removal and force tests |
    | W8.3 | J54, inline worktree_remove tests |
    | W8.4 | J54, inline force and worktree_remove tests |
    | W8.5 | J54, worktree_remove_cli.rs, J42, J44, inline worktree_remove test |
    | W8.6 | worktree_remove_adapter.rs (real filter and loss-read cases), inline parser and argv tests |
    | W6.1 | J55, worktree_prune.rs |
    | W6.2 | J55, worktree_prune.rs, inline prune tests |
    | W6.3 | J55 (marked answer, overflow scroll in both presentations) |
    | T10.1 | claude_ledger.rs with claude_oracle.rs (including the constructed marker cases) |
    | T10.2 | claude_ledger.rs, ledger_doctor.rs, J46 `fixture_info_words` |
    | T10.3 | claude_ledger.rs |

  # ---- One set of timing stats for every Harness (#9; ADR-0049), the hook's timing fields, and two opencode state fixes ----
  # Every native record these tests read is a committed fixture byte (see Background); every other
  # record or event-log line a test writes says it is constructed.

  Scenario: T9.1 — the interval algebra: union against sum, identity, bounds
    Given constructed omp Sessions, one per case
    Then two parallel tools with equal endpoints and distinct identities read `tool time 400 ms (busy 800 ms)` and one result written twice adds once
    And unsorted, touching and gapped intervals union to their covered time with no brackets for equal values
    And a result before its start, a negative duration and a sum past the exact decimal's bounds read `? (malformed record)` for the component they feed, never a clamped value
    And a recorded zero reads `0 ms`, a quarter millisecond `<1 ms`, a start without an end `? (native interval incomplete)`, a mid-request abort `~500 ms`
    And an unowned set reads `Unknown(ownership unproved)` and an unobserved one `Unknown(reason)` whatever they hold; lost evidence with nothing usable reads `Unknown(not recorded)`, never a `Partial(0)`; a declared bound over nothing reads `Partial(0)`; the precedence is standing, malformed, lost, stamps, exact — and an unowned stat stays `Unknown` through `compose` whatever the history's gaps and the pending tools say
    And the same cases pass at the algebra itself, and a pid-inverted wait edge, lost history and a launch's own hook are composed by hand — Oracle: `crates/agentlemancer-core/tests/ledger_timing.rs` (`t9_1_*` including the standing and precedence cases, `t9_3_*` including `t9_3_an_unowned_stat_*`, `t9_5_*`) and `crates/agentlemancer/tests/timing_doctor.rs` (`t9_1_*`), with the inline tests in `crates/agentlemancer-core/src/ledger/timing/tests.rs`

  Scenario: T9.2 — Claude Code: the reach-back classifier, held turns, waits and checkpoint busy
    Given D1 and D5's nine sessions (Claude Code 2.1.312; D5's README names them W, a workflow; S, a swarm; X, a detached WebFetch; and the gate sessions Ga, Gb, Gc, Gd, Gdm and Gf)
    Then a `turn_duration` record whose implied start reaches back to exactly one earlier turn is a deferral aggregate (ADR-0049), and the classifier leaves out exactly D1 l.141 and l.188, W l.78 and l.120, S l.91, X l.78 and l.107 (outside any turn), and the gate sessions' detached aggregates, and no other record
    And W reads `turn time 165.0 s`, S `~61.6 s`, X `~49.5 s`, Ga `~24.9 s`, Gb `~15.5 s`, Gc `~19.5 s`, Gd `~39.1 s`, Gdm `36.7 s`, Gf `~32.5 s`
    And D1 reads `model time ~159.5 s (busy 178.4 s)` — its 36 requests' union beside its own covering checkpoint — and its waiting partial because its aggregate-closed and interrupted turns' waits are unknown
    And C8 reads `model time ~3.4 s (busy 3.4 s)`: its per-request wall of 3 400 ms beside its checkpoint's 3 435 ms, bracketed although the rounded text is equal
    And a background launch is timed to its notification, never to its hook: D1's two native launches read 30 059 and 45 055 ms and its tool time 105 713 ms (wall = busy, estimated); a constructed call whose hook says 3 ms reads `tool time ~11.5 s (busy ~12.7 s)` beside a refined foreground call
    And the covering checkpoint is busy only when it covers the whole tree: a covered child request keeps `busy 3.4 s`, a child request with no main record after the checkpoint reads `~3.9 s`, a provable tail `~3.9 s (busy ~3.9 s)`, a straddling message `~3.4 s`
    And an undecidable ancestry (a fork whose parent has an unreadable line) reads `? (ownership unproved)` for all four stats
    And the ratio of the summed per-request intervals to the covering checkpoint's `totalAPIDuration` is recomputed over **every committed** checkpoint-bearing Claude Code transcript: each with complete coverage lies in 0.98–1.00 (C8: 3 400 / 3 435 = 0.9898, inside 0.985–0.996; D1: 178 188 / 178 445), two with incomplete coverage reproduce their recorded ratios to the digit (23 251 / 76 649 = 0.3033; 8 215 / 24 718 = 0.3323 with one dangling request reference), and the doctor reads the same checkpoint
    And the same ratio was measured over 13 transcripts (0.985–0.996, pooled 0.994), of which only C8 is in the repository; for the other 12 the band is a manual check on a real machine, not automated, and redacted copies committed under `crates/agentlemancer-agents/tests/fixtures/claude-ledger-d2/` would join the sweep above with no test edit
    And an independent classifier over the committed bytes names exactly those aggregate lines and no other record (`t9_2_the_independent_classifier_*`), and J56's `j56_claude_deferral_turn_walls_are_exact_to_the_millisecond` reads D5's nine sessions' turn walls in `I` to the millisecond (W 165 044 exact, S 61 587, X 49 482, Ga 24 898, Gb 15 504, Gc 19 529, Gd 39 051, Gdm 36 704 exact, Gf 32 518)
    And D1's waiting in `I` is the two dialogs plus 1 ms (37 893 ms), within 0.2 s of the two dialogs' durations taken by an independent clock during the capture (20 112 + 17 746 ms)
    And the oracle is green — Oracle: `crates/agentlemancer/tests/timing_doctor.rs` (`t9_2_*`, `t9_2_d2_replay_*`, `t9_2_claude_an_undecidable_ancestry_*`, `t9_2_claude_checkpoint_busy_*`, `t9_7_unequal_busy_*`), J56 (D1's tool line and dialog waits; the nine D5 turn walls)

  Scenario: T9.3 — opencode: turns by their native shape, the family's tools, waiting coverage, a fork's copies
    Given D3's database and event log (opencode 1.18.29)
    Then the root reads `turn time 351.4 s` (21 turns, exact), `model time ~260.1 s (busy ~265.7 s)` and `tool time 165.9 s (busy 176.5 s)` — wall below busy
    And its waiting reads partial (`missing hook history`): the event log begins after the first turn did; `I` shows 84 771 ms from the question parts and the clipped family edges
    And the whole-session fork reads `? (ownership unproved)` for turn, model, tool **and waiting** time
    And D3's database cut after each of its 21 turns reads the independent prefix total in the real doctor (6 354 … 351 362 ms), so every kind of turn D3 holds — the mid-turn pair, `!cmd`, `@general`, `/compact`, the aborted prompt, `noReply`, `/subcheck` with its continuation, the background wake — has its own length pinned (`j56_opencode_every_o3_turn_kind_*`)
    And a real SQLite writer's child of the root, inserted between two lane reads, moves the family's tool wall and busy by exactly its 10 000 ms (`j56_opencode_a_child_inserted_*`)
    And its waiting is complete only when the whole history was read: D3's log with a first line before the turn reads `~84.8 s`; an unparseable line, an absent middle generation or pruned oldest generations read `? (missing hook history)`; a pid-inverted ask and reply read in delivery order (`~85.4 s`)
    And the oracle is green — Oracle: `crates/agentlemancer/tests/timing_doctor.rs` (`t9_3_*`, `t9_3_opencode_waiting_*`), J56 (`j56_three_native_trees_read_comparable_timings_through_the_real_lane`, its `journey_inverted_append` step); the family read's discovery cases are the inline `family_tests` in `crates/agentlemancer-agents/src/opencode/ledger.rs`

  # D1 and D2 here label the two fixes, as the test names in opencode_state_fixes.rs do; they are not the captures.
  Scenario: D1, D2 — the two opencode state fixes, over D3's own events
    Given the installed TUI plugin, replayed over D3's own Bus events under node
    Then a reply to an ask an abort left pending, arriving after the family went idle, writes no edge, and the next turn's busy edge is written (D3's event log, lines 56–58)
    And while the background child is busy after the root went idle no idle edge is written; the idle edge comes with the child's idle (D3's event log, lines 48–50)
    And D3's ordinary turns still send exactly the edges the shipped generation wrote
    And the plugin is generation `tui-v4`, upgraded in place from v1, v2 and v3, and doctor reads an older package `outdated`
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/opencode_state_fixes.rs` (`d1_a_late_reply_to_an_abandoned_ask_writes_no_edge_and_the_next_turn_reads_busy`, `d2_a_background_child_keeps_the_family_busy_until_it_goes_idle`, `the_ordinary_turns_of_d3_send_the_edges_the_event_log_recorded`, `the_installed_tui_package_is_the_fourth_generation`), `crates/agentlemancer-agents/tests/opencode_install_upgrade.rs`, `crates/agentlemancer-agents/tests/opencode_plugin_v3.rs`, `crates/agentlemancer/tests/doctor_attention.rs`

  Scenario: T9.4 — omp: turn ends, jobs, wakes, aborts, the advisor, fork copies by id, and a file rewritten in place
    Given D4's Session P with its advisor and subagent, and P's fork F (omp 18.18.0)
    Then P reads `turn time ~616.5 s` (25 segments; no exit after idle extends a turn) and its model, tool and waiting partial with `native interval incomplete`, `advisor interval unavailable` and `permission waits unobserved`
    And `I` shows P's model wall 590 139.937469… and busy 794 272.866882… ms — P's 91 timed requests (Σ 788 176.866882…, union 584 043.937469…) plus the mid-request abort's estimated interval
    And F reads `model time 48.8 s (busy 68.7 s)`, `tool time 6.2 s` and `turn time ~40.6 s`: only its own records, its 87 copies by record id in all three files being P's
    And F with P gone from its Session folder reads `? (ownership unproved)` for all four stats (`t9_4_omp_a_fork_whose_parent_is_gone_*`)
    And a job is timed from its registration and replaces its stub; a wake after idle is a segment of its turn
    And P written first as it was before omp rewrote the whole file (the fixture's `steps/s04b-ask-timed/` copy), then rewritten in place to its final bytes, is rebuilt — a newer generation whose facts equal a fresh doctor's — never read as an append
    And the oracle is green — Oracle: `crates/agentlemancer/tests/timing_doctor.rs` (`t9_4_*`), J56 (`j56_three_native_trees_read_comparable_timings_through_the_real_lane`, its `journey_rewrite` step)

  Scenario: T9.5 — the hook's three timing fields on the wire, and what a matched hook changes
    Then the reporter carries `tool_use_id` and `agent_id` whole and `duration_ms` as the integer received, a valid zero kept, absent and null omitted, nothing else forwarded, for Claude Code only
    And a string, fraction, exponent, negative, boolean, object, array or overflow in `duration_ms`, or a non-string identity, refuses the payload with exit 0 and nothing appended
    And an event-log line with the three keys reads and appends back byte-identical; a line with a malformed one is skipped while the line beside it reads; an old line reads and writes as before
    And with no hook history a constructed turn's two calls read `tool time ~10.0 s (busy ~19.5 s)`; both matched `~2.5 s (busy 3.2 s)` (exact busy); one matched `~10.0 s (busy ~10.7 s)`; a conflicting or foreign hook falls back to stamps
    And the oracle is green — Oracle: `crates/agentlemancer/tests/hook_reporter.rs` (`t9_5_*`), `crates/agentlemancer-event-log/tests/event_log.rs` (`t9_5_*`), `crates/agentlemancer/tests/timing_doctor.rs` (`t9_5_*`)

  Scenario: T9.6 — the real lane: an event-only append, a restart
    Then hook lines appended for an unchanged transcript move its tool time and its busy quality in `I` and doctor
    And a second instance reads the same facts from a cold start, and keys stay answered
    And a pid-inverted pair appended in two reads moves the opencode root's waiting by exactly 600 ms
    And D3's event log over an archive (carrying a line that is not an event) and the live file reads D3's 84 771 ms, still partial, after the live file is replaced by a new inode and after it is truncated in place (back to the first reading's value) and after a rotation; the archive replaced by a clean copy reads complete (`~84.8 s`) — each value equal to a cold doctor's, because a restart replays the whole Session and an unchanged archive's waits and skipped lines are never dropped with the changed file's (`j56_event_history_replacement_*`)
    And deselecting and reselecting a Card leaves its four stats and its reading's generation unchanged (`journey_reselect`)
    And the oracle is green — Oracle: J56 (`j56_three_native_trees_read_comparable_timings_through_the_real_lane`, its steps `journey_event_only_append`, `journey_inverted_append`, `journey_reselect` and `journey_restart`; `j56_event_history_replacement_*`); inline tests in `crates/agentlemancer/src/run/ledger_lane_tests.rs` (watch discovery, failure and recovery, shutdown), `crates/agentlemancer/src/timing_input.rs` (`the_same_lines_in_every_split_compose_to_the_one_shot_facts`, `a_replacement_voids_the_history_and_the_replay_equals_a_cold_read`) and `crates/agentlemancer-event-log/src/lib.rs` (`a_read_split_at_every_budget_equals_the_one_shot_read_keys_included`, `a_replaced_or_truncated_live_file_restarts_the_whole_session_and_the_replay_equals_a_cold_read`)

  Scenario: T9.7 — the four stats' surfaces and words
    Then every doctor row names turn, model, tool and waiting time in that order and no `assistant time`; the immersive words are `in service`, `pondering`, `handiwork`, `awaiting`, `busy`
    And `I` shows each wall and busy with its own quality, source and raw milliseconds, then one note per distinct reason; doctor and `I` agree
    And the sheet and the plain detail carry each stat's compact mark only: no timing reason is a note line there at any width (the reason prose is `I`'s and doctor's), and no timing label is on any list row
    And the real cockpit resized to 40, 79, 80, 92, 104, 105, 124, 125 and 187 columns (and back) keeps timing off every list row and out of the detail's note lines, and shows the complete `I` with the four labels in order and the three timing notes at every cut including 40 (`j56_the_four_stats_hold_at_every_cut_*`; the harness reads every page of the overlay, `Harness::read_info_pages`, because `I` wraps to many rows at 40 columns)
    And the oracle is green — Oracle: `crates/agentlemancer/tests/timing_doctor.rs` (`t9_7_*`), J56 (`j56_the_four_stats_hold_at_every_cut_and_the_sheet_carries_no_timing_prose`) in the run's vocabulary and at every cut

  Scenario: J56 — three native trees through the real lane, cockpit, `I` and doctor
    Then `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test timing_journey -- --ignored --test-threads=1` passes in both presentations

  Scenario: the battery and the manual checks of the timing stats
    Then `scripts/battery-test.sh` passes with zero warnings, and the tests rewritten for these definitions keep their coverage at the computed results — Oracle: `scripts/battery-test.sh`
    And J46 and J56 pass in the plain and the immersive presentation — Oracle: `scripts/e2e-local.sh`, which runs the e2e journeys in Docker in both presentations; CI does not run it
    And a real cockpit shows the four stats in `I` and the detail, and `gentle doctor` reads them, for the machine's own Claude Code, opencode and omp Sessions — Oracle: manual check on a real machine, not automated
    And the ledger's I/O limits (ADR-0050) hold with the event histories the timing input reads: `cargo test -p agentlemancer-e2e --features desk-checks --test ledger_efficiency -- --ignored --exact desk_comparison`, with `$AGENTLEMANCER_E2E_BASELINE_BIN` and `$AGENTLEMANCER_E2E_CANDIDATE_BIN` set and, optionally, `$AGENTLEMANCER_E2E_DESK_ESTATE` naming a frozen copy of a real machine's agent data — Oracle: manual check on a real machine with a real WezTerm, not run by CI or the battery

    | item | proof |
    | T9.1 | ledger_timing.rs `t9_1_*`; timing_doctor.rs `t9_1_*`; inline ledger/timing/tests.rs |
    | T9.2 | timing_doctor.rs `t9_2_*`; ledger_doctor.rs; claude_ledger.rs; J56 |
    | T9.3 | timing_doctor.rs `t9_3_*`; ledger_timing.rs `t9_3_*`; J56; opencode_ledger.rs; inline `family_tests` in opencode/ledger.rs |
    | D1, D2 | opencode_state_fixes.rs; opencode_install_upgrade.rs; opencode_plugin_v3.rs; doctor_attention.rs |
    | T9.4 | timing_doctor.rs `t9_4_*`; J56; omp_ledger.rs |
    | T9.5 | hook_reporter.rs, event_log.rs, timing_doctor.rs `t9_5_*`, ledger_timing.rs `t9_5_*` |
    | T9.6 | J56; inline ledger_lane_tests.rs, timing_input.rs and event-log tests |
    | T9.7 | timing_doctor.rs `t9_7_*`; J56 |
