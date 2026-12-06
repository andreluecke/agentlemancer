Feature: Cockpit: zoom, the width cut, the detail pane, the live preview, PR and checks over gh, the full-screen Finder
  One keystroke turns the sidebar into a cockpit: the same list on the left, and on the right
  everything about what is selected — its facts, its actions, and for an agent a live view of its
  pane (ADR-0033, ADR-0034). One scenario per acceptance item and boundary test, each naming its
  oracle. A journey step such as "J30 step 4" is the step numbered 4 in that journey's test file.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, PI_CODING_AGENT_DIR and data dir
    And every e2e journey runs in a private headless WezTerm with a cleared environment
    And the harness puts a recording stand-in `gh` first on every child's PATH, so no test reaches a real gh, the network or the user's GitHub token

  Scenario: the battery is green
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  Scenario: the e2e suite is green
    Then every ignored e2e test passes, serially
    And the oracle is green — Oracle: `cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1`

  Scenario: gh is exercised through a stand-in named by the test
    Given a stand-in gh in the test's own temp dir, run with an exact child environment
    Then a PR with checks, no PR, no checks, a partial answer, not authenticated, not installed, a timeout and a fork's PR under the same branch name each read as agentlemancer's own answer
    And no parent GH_TOKEN, GITHUB_TOKEN or HOME reaches the child
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/github_cli.rs` (`a_pr_with_checks_is_read_with_its_grouped_counts_commit_and_the_rate`, `no_pr_is_a_complete_empty_connection`, `a_null_rollup_is_no_checks_never_zero_checks`, `a_partial_answer_marks_only_the_named_alias_and_answers_the_others`, `not_logged_in_is_exit_four_with_the_measured_text`, `a_program_that_does_not_exist_is_not_installed`, `a_stand_in_that_never_answers_is_killed_at_the_timeout`, `a_forks_pr_under_the_same_branch_name_is_filtered_out_and_the_parents_own_pr_is_found`, `a_parent_token_and_home_never_reach_an_exact_child`)

  Scenario: zoom (J27)
    Given agentlemancer as the plain 40-column sidebar split of a tab
    When `z` is pressed
    Then `cli list` reports agentlemancer's pane zoomed and 100 wide, and M is drawn: the list capped at 92 columns, no detail pane (ADR-0035, ADR-0037)
    When `z` is pressed again
    Then agentlemancer is 40 wide again and draws the sidebar
    And a Summon into the tab, a Call of a pane from another tab, a Jump within the tab and a split by hand each unzoom the tab and bring the sidebar back with no keystroke, and the next `z` zooms again
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test zoom_journey -- --ignored`

  Scenario: width (J28)
    Given agentlemancer as a 40-column plain sidebar, never zoomed
    When `adjust-pane-size` sets it to 79, 80, 104, 105, 124 and 125 columns, each read back from `cli list`
    Then 79 draws S, 80 and 104 draw M (the list alone, capped at 92), 105 and 124 add the detail pane's short form and 125 its curated detail (ADR-0035, revised by ADR-0037: no L)
    And every pane of the tab reports `is_zoomed: false` throughout
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test width_journey -- --ignored`

  Scenario: detail (J29)
    Given ADR-0032's fixture estate whose `origin` names `git@github.com:fixture-owner/estate.git`, never contacted, the stand-in gh answering from the journey's fixture, and agentlemancer 160 columns wide (the list capped at 92 and the curated detail beside it; ADR-0037 moved J29 from 140 to 160 columns so its facts lines are read whole)
    Then the pane's first draw selects the first worktree and asks gh for its PR, and selecting a project shows its facts and actions and asks gh nothing more
    And a worktree shows its local facts, `PR #7 open` and `checks: SUCCESS · 2 passed of 2`, asked for the push repository git names
    And an agent shows its facts and actions
    When the stand-in answers "not logged in" (exit 4) and the branch's remote-tracking ref is moved
    Then the worktree reads `PR: Unknown — gh is not logged in`, and the `i` overlay shows the same line, never gh's words
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test detail_journey -- --ignored`

  Scenario: preview (J30)
    Given two live fixture agents and agentlemancer at 140 columns (the curated detail beside the capped list), every `get-text --start-line` counted by the recording wezterm
    Then the selected agent's pane tail is drawn, follows the selection, and the old pane is read no more
    And U+2028, U+2029, ZWJ, a tag character, a combining run and C0/C1 bytes written into the agent's pane are drawn as placeholders, none of them reaching agentlemancer's screen raw, the list column byte-identical
    And narrowed to 124 columns the short form reads nothing, and widened to 125 the preview is read and drawn again (ADR-0037)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test preview_journey -- --ignored`

  Scenario: Finder (J31)
    Given two Sessions and agentlemancer at 140 columns (the full-screen Finder from 80)
    When `f` is pressed
    Then the Finder draws a table line per Session with its state and harness, and the selected Session's detail with its preview beside it
    And `↓` and `↑` move the selection and the detail follows, a typed `j` lands in the query, `ctrl-o` opens every fact of the selected row and `esc` returns to the same Finder, and `esc` again to the list and its detail as they were
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test finder_wide_journey -- --ignored`

  Scenario: the live check of the sidebar toggle
    Given the sidebar toggle of `docs/wezterm.md` in a real WezTerm, with real agents and a worktree whose branch has a pull request on GitHub
    Then the toggle opens agentlemancer as a 40-column sidebar, and `z` zooms it into the cockpit and back
    And a Summon into the tab and a Jump within the tab each unzoom it and bring the sidebar back
    And the detail pane shows the worktree's PR and checks as GitHub shows them
    And the preview follows the selected agent's live pane
    And `f` opens the full-screen Finder, and `esc` returns to the list
    And the oracle is a manual check — Oracle: manual check on a real machine, not automated

  Scenario: boundary — `z` when agentlemancer is the only pane in its tab
    Given agentlemancer alone in a tab of its own, 100 wide
    When `z` is pressed
    Then there is no refusal, `cli list` reports it zoomed, and the cockpit is drawn at the unchanged width
    And a default arrival then lands beside it through the anchor fallback, unzooming the tab (ADR-0033)
    And the oracle is green — Oracle: J27 step 6; `crates/agentlemancer-core/tests/zoom.rs` (`an_unzoomed_own_pane_is_zoomed_in_and_a_zoomed_one_out`); `crates/agentlemancer-system/src/wezterm.rs` (`the_split_right_anchor_falls_back_to_the_own_pane_when_it_is_alone_and_zoomed`, `the_split_right_anchor_still_fails_when_the_own_pane_is_not_listed`, `the_own_zoomed_pane_is_not_the_anchor_while_its_tab_holds_another`)

  Scenario: boundary — an implicit unzoom returns to the sidebar with nothing remembered
    Then Summon's split, a Call into the tab and a Jump within the tab each give the sidebar back, and the next `z` zooms in, decided by the latest tick alone
    And a direction read from a tick 2.5 s old or older is refused, never acted on
    And the oracle is green — Oracle: J27 steps 2–5; `crates/agentlemancer-core/tests/zoom.rs` (`a_direction_read_from_a_stale_tick_is_refused_never_acted_on`); `crates/agentlemancer/src/run.rs` (`zoom_reads_only_a_tick_younger_than_the_bound_and_the_newest_ticks_direction`)

  Scenario: boundary — exactly 79 and 80, 104 and 105, 124 and 125 columns
    Then 79 columns draw S, 80 draws M (the list across the width, no detail pane), the list stops at 92, 105 reveals the pane in its short form and 125 the curated detail (ADR-0037 replaces ADR-0035's L, which revised the 40-cell list of ADR-0033)
    And the oracle is green — Oracle: J28; `crates/agentlemancer-ui/tests/cockpit.rs` (`the_list_grows_to_92_and_the_pane_is_revealed_short_from_105_and_whole_from_125`, `the_pane_takes_every_column_right_of_the_capped_list_and_its_blank`, `every_width_lists_the_same_rows_and_the_list_spans_the_frame_up_to_its_cap`, `the_list_column_split_of_a_drawn_pane_keeps_emoji_titles_whole_and_the_state_apart`)

  Scenario: boundary — the previewed pane goes away
    When the selected agent's pane is killed
    Then the detail pane shows one of agentlemancer's fixed labels and none of WezTerm's text, and that pane is read no more
    And a failed read shows exactly `preview unavailable · pane N not readable` — ADR-0052's status line `preview unavailable · <fixed label>` — and none of the previous rows
    And the oracle is green — Oracle: J30 step 5; `crates/agentlemancer/src/run/preview_lane_tests.rs` (`a_failed_read_shows_exactly_the_fixed_label_and_none_of_the_previous_rows`); `crates/agentlemancer-ui/tests/cockpit.rs` (`each_failed_read_replaces_the_rows_with_its_fixed_label`)

  Scenario: boundary — an alternate-screen agent
    When the agent switches to the alternate screen and draws rows
    Then the preview shows its current screen, not the primary one
    And the oracle is green — Oracle: J30 step 4, `crates/agentlemancer-e2e/tests/preview_journey.rs` (`j30_the_preview_follows_the_selection_draws_inert_and_reads_only_while_drawn`)

  Scenario: boundary — residue and control bytes are drawn inert
    Then U+2028/U+2029, ZWJ, tag characters, combining runs beyond two marks and control bytes are shown as placeholders, each row clipped to its cells and never wrapped
    And the oracle is green — Oracle: J30 step 3; `crates/agentlemancer-ui/tests/cockpit.rs` (`every_residue_class_is_shown_as_its_placeholder_in_the_preview`, `a_combining_run_keeps_two_marks_and_shows_every_further_one`, `a_row_wider_than_the_pane_is_clipped_with_the_mark_in_its_last_cell_never_wrapped`)

  Scenario: boundary — reads only while the preview is drawn
    Then changing the selection stops reading the old pane
    And no read happens below 125 columns (S, M and the pane's short form draw no preview), with an overlay covering the detail pane, or with a Dead or pane-less agent selected
    And the oracle is green — Oracle: J30 steps 2, 6 and 7; `crates/agentlemancer-core/tests/preview_schedule.rs` (`five_selection_changes_inside_400_ms_start_one_read_per_window_and_it_names_the_latest`); `crates/agentlemancer/src/run/preview_lane_tests.rs` (`a_selection_change_never_reads_the_old_pane_again`, `below_125_columns_nothing_is_read_and_at_125_the_same_frame_reads`, `an_overlay_over_the_detail_pane_stops_the_reads`, `a_dead_or_paneless_agent_is_never_read_and_says_why`)

  Scenario: boundary — gh's failures read Unknown with their reason
    Then gh not installed, not authenticated (exit 4), a non-GitHub remote, a timeout, exit 1 with data (partial) and a branch with no push destination each read Unknown with its reason, never "no PR"
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/github_cli.rs` (`a_program_that_does_not_exist_is_not_installed`, `not_logged_in_is_exit_four_with_the_measured_text`, `a_stand_in_that_never_answers_is_killed_at_the_timeout`, `a_partial_answer_marks_only_the_named_alias_and_answers_the_others`); `crates/agentlemancer-core/tests/github_facts.rs` (`a_lan_ssh_remote_and_a_local_bare_remote_are_not_github`, `rule_one_an_empty_push_is_no_destination`); J29

  Scenario: boundary — no checks is not zero checks, and a merged PR keeps its rollup
    Then `statusCheckRollup: null` reads `no checks`, never zero, and a merged PR keeps its rollup
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/github_cli.rs` (`a_null_rollup_is_no_checks_never_zero_checks`, `a_merged_pr_keeps_its_failing_rollup_and_its_merge_time`); `crates/agentlemancer-ui/tests/cockpit.rs` (`no_checks_is_not_zero_checks_and_an_unknown_local_tip_says_so`)

  Scenario: boundary — a fork's PR with the same branch name is not the branch's PR
    Then a PR is matched on the push repository's owner/name and the pushed branch name, never on the name alone
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/github_facts.rs` (`a_forks_pr_under_the_same_name_is_rejected_and_the_parents_own_pr_is_accepted`); `crates/agentlemancer-system/tests/github_cli.rs` (`a_forks_pr_under_the_same_branch_name_is_filtered_out_and_the_parents_own_pr_is_found`)

  Scenario: boundary — the config key off starts no gh process
    Given `[github] pull_requests = false` in config.toml
    Then every drawn worktree and its `i` overlay read `PR: off`, and the stand-in's argv log stays empty
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/github_lane_tests.rs` (`off_starts_no_gh_process_and_every_asked_branch_reads_off`); `cargo test -p agentlemancer-e2e --test detail_journey j29_pull_requests_off_reads_off_and_starts_no_gh -- --ignored`

  # Retired: "boundary — a focus record for a pane no tick lists" pinned the heal toggle's dummy-pane record in the
  # bridge's focus feed. Bridge v5 retired the feed and the cockpit reads none (ADR-0025's amendment), so no record
  # exists to take or refuse an attendance number; the arming's touch and the go-to ranking read `list-clients`
  # (J17, `crates/agentlemancer-e2e/tests/bridge.rs`).
