Feature: Cockpit polish: one row grammar at every width, and the worktree cells
  One row grammar, so the list reads the same in the sidebar, the half-width window and the full
  screen; each worktree says where its branch stands in three coloured cells (ADR-0035, revised by
  ADR-0037). One scenario per acceptance item and boundary test, each naming its oracle. ADR-0035's
  "As built" section records the refinements made during the build and every deviation from the
  design.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs and data dir
    And every e2e journey runs in a private headless WezTerm with a cleared environment
    And the harness puts a recording stand-in `gh` first on every child's PATH, so no test reaches a real gh, the network or the user's GitHub token

  Scenario: the battery is green
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  Scenario: the e2e suite is green
    Then every ignored e2e test passes, serially
    And the oracle is green — Oracle: `cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1`

  Scenario: S, M and L by width (J28; L replaced by the revealed pane, ADR-0037)
    Given agentlemancer in a pane whose width `cli list` reports
    When the pane is 79, 80, 104, 105, 124 and 125 columns wide
    Then it draws S, M, M, then M with the detail pane's short form, the short form, and the curated detail; only the layout changes at each cut
    And the list is the content area's width up to 92 columns, then one blank column and the detail pane once it is at least 12 columns wide
    And J27 zoomed at 100 columns draws M, the list alone; J30 and J31 run at 140 columns and J29 at 160, with the pane
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test width_journey -- --ignored`, `crates/agentlemancer-ui/tests/cockpit.rs` (`the_list_grows_to_92_and_the_pane_is_revealed_short_from_105_and_whole_from_125`, `the_pane_takes_every_column_right_of_the_capped_list_and_its_blank`, `every_width_lists_the_same_rows_and_the_list_spans_the_frame_up_to_its_cap`)

  Scenario: the same list at 40, 92 and 187 columns (J32)
    Given one project with a Waiting, a Busy and an Idle agent
    When agentlemancer is 40, 92 and 187 columns wide
    Then the agent rows are one line each in all three, M adds worktree, harness and reason columns, and 187 adds the detail pane
    And 40 and 92 select nothing until the first key
    And the pane's first draw selects the top Needs you agent before any key; with only Working agents, or none, it selects the first worktree row; with no worktree row drawn it selects nothing; a selection the user made is never replaced
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test layouts_journey -- --ignored`, `crates/agentlemancer-ui/tests/cockpit.rs` (`the_pane_starts_on_the_top_needs_you_agent`, `the_pane_starts_on_the_first_worktree_when_no_agent_needs_you`, `the_pane_starts_with_nothing_when_no_agent_needs_you_and_no_worktree_is_drawn`, `the_pane_never_replaces_a_selection_the_user_made`)

  Scenario: a selected row of a Waiting, Done or Busy agent grows, wherever it is listed (ADR-0037)
    Given a Waiting agent selected in Needs you
    Then in S its row is two lines, the second naming worktree, harness and reason, and every row below moves down by one
    And a click on either of its lines hits it, and a click on the row drawn below it hits that row
    When the selection moves to a worktree row
    Then the agent row is one line again
    And in M too a selected row grows, with the same second line as in S — never its title again — and its badges' words after the reason (ADR-0035's addendum "one second line in every band")
    And the agent's row under its worktree, selected, grows by the same rule less the worktree it sits under (harness and reason), and a quiet row never grows
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`the_selected_attention_row_grows_with_its_worktree_harness_and_reason_at_every_width`, `in_m_a_cut_title_is_never_repeated_on_the_second_line_and_a_badge_word_follows_the_reason`, `a_selected_agent_row_of_a_waiting_agent_grows_with_harness_reason_and_badges_not_its_worktree`, `in_m_a_selected_agent_row_never_repeats_its_cut_title_and_a_quiet_row_never_grows`)

  Scenario: every agent is under its worktree, and the sections list copies (ADR-0037)
    Given a Busy agent in Working
    Then it also has its agent row under its worktree
    When it becomes Idle
    Then within one tick its Working row is gone and its agent row under its worktree remains
    And with `[list] sections = "hidden"` there is no Needs you, no Working and no divider, and every agent is under its worktree
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_busy_agent_going_idle_loses_its_attention_row_and_keeps_its_agent_row`, `with_the_sections_hidden_there_is_no_section_header_no_divider_and_every_agent_is_under_its_worktree`), `cargo test -p agentlemancer-e2e --test sections_journey -- --ignored` (J36)

  Scenario: a selection follows its agent (ADR-0035, ADR-0037)
    Given an agent's attention row selected in Working
    When a tick moves it to Needs you, the selection moves to its new attention row; when a tick turns it Idle, to its agent row under its worktree
    Then that row is selected at the tick's install, before any frame, planner or key reads the selection
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_selected_attention_row_moves_to_the_agents_other_row_when_its_state_changes`, `the_selection_keeps_every_row_the_rows_still_hold_and_a_stale_section_names_the_live_one`), `crates/agentlemancer/src/run.rs` (`a_tick_that_moves_the_selected_agent_to_another_row_keeps_it_selected`)

  Scenario: a reason with no recorded source reads the plain state word
    Given a Waiting agent whose claim carries no cause and whose state reason has no word
    Then its reason reads `Waiting`, never a guessed cause
    And an honesty word wins over a cause, and a cause is one of `permission`, `approval`, `question`, `form`, `screen`, never a tool name
    And a screen-corroborated Waiting whose rule has no word reads `screen` (ADR-0035)
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`the_reason_is_the_honesty_word_then_the_cause_then_the_plain_state_word`), `crates/agentlemancer-core/tests/cause.rs`

  Scenario: without per-state glyphs a row still says its state (ADR-0035, revised by ADR-0037)
    Given `[theme] per_state = false`, so every state draws one dot
    Then every attention and quiet row draws its state word, dim and right-aligned, in one block just before its age, in S and M alike — also where its reason already spells the state (ADR-0037)
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`in_one_shape_every_agent_row_spells_its_state_in_one_block_before_its_age`, `from_79_to_80_no_agent_row_moves_its_age_or_its_state_word_block`)

  Scenario: short worktree names
    Then a project whose only linked worktree shares nothing with the main folder, a name equal to the prefix, UUID-named worktrees, hide-glob worktrees whose names break the prefix (unoccupied, and one gaining an agent) and two names diverging inside a multibyte character each read as ADR-0035 rules, without a panic, driven through reconcile
    And the drawn worktree rows and a selected attention row's second line (its first line names the project) show the short name minted inert, and two worktrees with the same short name draw their distinguishing path tails (ADR-0035)
    And the Finder, the curated detail's title (from 125 columns) and `i` keep the full name, while the detail pane's short form (105 to 124 columns) titles a worktree `ψ <short>` or `⌂ <project>` (ADR-0037)
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/short_names.rs`, `crates/agentlemancer-ui/tests/rows.rs` (`worktree_rows_and_a_selected_attention_rows_second_line_draw_the_short_name_minted_inert`, `two_worktrees_sharing_a_folder_name_draw_their_distinguishing_tails`), `crates/agentlemancer-ui/tests/cockpit.rs`

  Scenario: every cell state
    Given the git facts and `gh` answers of every cell state ADR-0035 lists
    Then each worktree row draws the cells, fills and colours ADR-0035 gives them, packed in S and spaced in M
    And a draft with red CI, the queue failing after approval and a PR closed after review read as ADR-0035 rules them
    And the base branch's row, a detached head, a bare hub and a plain folder draw blank cells, and a git location the lane could not establish is no data
    And an Unknown uncommitted fact draws a dim `?` in `✎`'s slot, a fact not yet asked a dim `…`, never a blank that reads clean
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs`, `crates/agentlemancer-ui/tests/sidebar_worktrees.rs` (`the_worktree_row_spells_each_git_answer_variant_apart`)

  Scenario: gh is exercised through a stand-in for every review and merge case
    Given a stand-in gh in the test's own temp dir, run with an exact child environment
    Then draft; CI pending, red and green; changes requested; open threads; approved without a review rule; merge queue; queue failed; auto-merge; merged; closed; and Unknown each read as agentlemancer's own answer
    And an absent or malformed review or merge field, including an auto-merge request without a date-time `enabledAt`, makes the PR's answer Unknown
    And the query stays read-only
    And the oracle is green — Oracle: `crates/agentlemancer-system/tests/github_cli.rs`, `crates/agentlemancer-core/tests/github_review.rs`

  Scenario: gh Unknown reads as no PR
    Given a branch with an open PR on GitHub and a `gh` answer that is Unknown
    Then its review and merge cells are empty and its development cell comes from git alone
    And `gh` off and not yet asked read the same
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`gh_off_unknown_or_not_asked_read_as_no_pr`), `crates/agentlemancer-core/tests/github_review.rs`

  Scenario: a review that was not fully read is never approved
    Given an approving reviewer among the first 100 read and more reviewers or threads than were read
    Then the review cell is empty and grey and its words say it was not fully read
    And a changes-requested review among those read still reads as changes requested
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/github_review.rs`

  Scenario: the lane asks for the visible worktree rows in every layout
    Given `[github] pull_requests` is on
    Then in S and M, with and without the detail pane, the 40-column sidebar included, the lane is asked for every drawn worktree row with a pushed branch, one ask per project, the worktree whose `PR:` line is drawn first
    And an overlay that covers the list asks only for what it draws, and with `pull_requests = false` no `gh` process starts
    And a refresh for a repository carries that repository's branches whose answers are at least 30 s old
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cockpit.rs` (`every_band_asks_the_visible_worktree_rows_and_only_those`, `an_overlay_over_the_list_asks_only_for_what_it_draws`), `crates/agentlemancer/src/run/github_lane_tests.rs`, `crates/agentlemancer-core/tests/github_facts.rs` (`a_refresh_carries_a_sibling_at_least_half_the_ttl_old_and_leaves_a_younger_one`, `two_branches_answered_exactly_thirty_seconds_apart_are_refreshed_together_from_the_second_minute_on`)

  Scenario: the cells in the 40-column sidebar (J33)
    Given the stand-in gh answers draft, changes requested, queued, merged and closed for five worktrees
    When agentlemancer is a 40-column sidebar with no overlay open
    Then the lane is asked for the visible worktree rows and each row draws its cells
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test cells_journey -- --ignored`

  Scenario: the fact lane keeps its answers (ADR-0032, ADR-0035)
    Given more visible worktree rows than the fact lane answers in one gather
    Then a row's last whole answer is served while what it was read from (HEAD, branch, tips, remotes, base, shallow) holds, with the time it was learned, so a row never flickers back to `…`
    And an answer is never served once what it was read from changed, and Unknown stays Unknown
    And a cut row reaches a whole answer while refreshes saturate the lane, and a row that never fits starves no other
    And the oracle is green — Oracle: `crates/agentlemancer/src/worktree_gather_tests.rs` (`an_answered_row_whose_key_holds_never_reads_not_asked_again`, `a_kept_answer_keeps_the_instant_it_was_learned`, `an_answer_is_never_served_once_what_it_was_read_from_changed`, `a_cut_row_reaches_a_whole_answer_while_refreshes_saturate_the_lane`, `a_row_that_never_fits_the_lane_does_not_starve_the_refreshes`)

  Scenario: a worktree row's counts never lose digits silently (ADR-0035)
    Given a worktree whose ahead/behind and lines counts are (60513, 1437), (1234, 5678) and (12345678, 98765432)
    Then from 80 columns its row draws a token exact whenever it fits its column (`+60513 −1437`, `+1234 −5678`), and compact per count (floor) only when not (`↑1k ↓5k`, `↑12M ↓98M`, `+12M −98M`), in every tier's glyphs
    And a compact token that still does not fit its column ends with the tier's truncation mark
    And the detail pane and `i` draw the exact counts
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`a_count_column_draws_exact_when_the_token_fits_compact_when_not_and_cuts_with_the_tiers_mark`)

  Scenario: the cells without colour
    Then in the ascii tier the cells are `- = #`, and fill alone tells every stage apart
    And `✎` is `%` in ascii, which no other list glyph uses
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`ascii_tells_every_stage_apart_by_fill_alone_and_dirty_is_no_other_list_glyph`)

  Scenario: a worktree with many agents
    Then the agent-glyph column keeps its five cells at 5, 6, 12, 13, 101, 102, 1 000 and 1 001 agents and its count of the agents it cannot show is exact or says it is a floor
    And the glyphs are the most urgent first, in their state colours
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs`

  Scenario: an expanded Lineage fold is drawn under its head's agent row (ADR-0037)
    Given a Busy head with its Dead ancestor's fold open
    Then the ancestor is drawn right after the head's agent row under its worktree, and not after its row in Working
    When the head becomes Idle
    Then the open fold is still drawn under the head's agent row
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`an_open_lineage_fold_is_drawn_under_its_heads_agent_row_only`)

  Scenario: every glyph tier
    Then the divider, the project header and its counts, quiet rows, badge glyphs, short names, truncation, the cells, `✎`, the arrows, the lines and the glyph column are drawn in unicode, nerdfont and ascii at 40, 79, 80, 92, 104, 105, 124, 125 and 187 columns, and the curated detail at 132 and 187 and never at 124, where the short form draws
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs`, `crates/agentlemancer-ui/tests/cells.rs`, `crates/agentlemancer-ui/tests/cockpit.rs` (`the_curated_detail_draws_in_every_tier_at_132_and_187_and_never_at_124`)

  Scenario: the ascii tier draws 7-bit (ADR-0035)
    Given `[theme] tier = "ascii"`
    Then a worktree row at 92 and 187 columns, the detail pane's curated detail at 187, `i` and an agent's preview draw no character outside 7-bit ASCII: arrows `^ v`, the minus `-`, separators ` - `, the box `+ - |`, the divider and the preview rule `_`
    And the one exemption is the list's truncation mark `…`, which `render::truncate` draws from the default tier only; the header's not-looked-at `…`, a place's curly quotes and the footer's `—` do not go through the tier either (ADR-0035)
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`an_ascii_frame_draws_no_character_outside_seven_bit_in_the_list_the_detail_or_i`)

  Scenario: the click (J34)
    When an agent row that is not selected is clicked
    Then it is selected and not armed
    When it is clicked again
    Then it is armed
    When it is clicked a third time
    Then agentlemancer Jumps to its pane and disarms
    And project headers, right click, ctrl+left and `ctrl-t` keep their meaning; a worktree row clicks the same way since ADR-0037 (select, arm, go — `layout-flow.feature`)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test click_journey -- --ignored`, `crates/agentlemancer-ui/tests/mouse.rs`, `crates/agentlemancer-ui/tests/sidebar_arming.rs`

  Scenario: the divider, the project header and no strips
    Then a divider separates the sections from the first project, only when a section has a row, and a click on it does nothing
    And the section headers read `NEEDS YOU n` and `WORKING n` (ADR-0035)
    And a project header shows its pill and its attention counts, each only when non-zero, with no `(N)` and no `f`
    And no agent row draws `b x`
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs`

  Scenario: the list keeps its last line for the count of what it hides (ADR-0035)
    Given more rows than the list's height, with the selection below the fold
    Then the list scrolls just far enough to show the selection whole and keeps its last line for `… n more`, which the list's last row may use
    And a click on the `… n more` line selects nothing
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/render.rs` (`the_viewport_scrolls_just_far_enough_to_show_a_selection_below_the_fold`, `a_row_that_cannot_fit_whole_is_replaced_by_a_more_indicator`), `crates/agentlemancer-ui/tests/mouse.rs` (`a_click_on_the_more_indicator_line_is_ignored`)

  Scenario: the curated detail pane
    Given 187 × 42 — the list capped at 92 and the curated detail beside it (ADR-0037) — and a worktree with three agents and four places selected
    Then every detail section is drawn in a rounded box titled with its full name, with no `… n more`, the internals are only in `i`, and `i` still shows every fact it showed before plus the upstream, the last commit and the cells in words
    And the changes section shows the last commit's subject and date (Unknown when git could not say, `no commit yet` on an unborn branch), and a failing CI reads as counts, never a check name
    And a gone upstream is said in the status section, and a fact shows its age only when it is older than twice its lane's refresh (ADR-0035)
    And the action labels are indented two cells and a click on one is its key
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cockpit.rs` (`l_at_187_by_42_shows_every_section_of_a_worktree_with_three_agents_and_four_places`, `i_keeps_every_line_it_had_and_adds_the_upstream_the_last_commit_and_the_cells`, `the_last_commit_reads_its_subject_inert_no_commit_yet_or_unknown`, `a_failing_ci_reads_as_counts_in_words_and_a_stale_answer_says_its_age`, `a_gone_upstream_is_said_and_a_stale_fact_says_its_age_while_fresh_ones_do_not`, `the_actions_are_indented_two_cells_in_every_kind_and_their_zones_follow`), `crates/agentlemancer-e2e/tests/worktree_facts.rs` (the last commit's guarded read), `crates/agentlemancer-core/tests/crypts_and_chambers.rs` (`the_upstream_and_whether_it_is_gone_are_read_apart_from_the_location`)

  Scenario: the preview's blank tail
    Given an agent whose screen has text in its top rows and blank rows below
    Then the preview shows that text, and a screen blank throughout reads `blank screen` (ADR-0052)
    And the preview follows one blank line under a dim rule carrying its pane and when it was read (`Preview · pane N · read <age> ago`)
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cockpit.rs` (`the_preview_drops_a_screens_blank_tail_and_a_blank_screen_says_so`, `the_preview_follows_one_blank_line_under_a_dim_rule_carrying_its_pane_and_age`)

  Scenario: the visual check
    Given agentlemancer in a real WezTerm at 40, 92 and 187 columns, in the unicode, nerdfont and ascii tiers and in each shipped theme
    Then a maintainer compares the agent rows, the worktree rows and their cells, the section headers, the divider and the curated detail against ADR-0035's design, and fixes or records every difference
    And the oracle is a manual check — Oracle: manual check on a real machine, not automated

  Scenario: the live check in a real WezTerm
    Given agentlemancer as the sidebar of a real WezTerm, with real agents, worktrees whose branches have pull requests on GitHub, and `[github] pull_requests` on
    Then the rows read as the scenarios above state at 40, 92 and 187 columns
    And each worktree's cells match what GitHub shows for its pull request
    And a click selects an agent row, a second click arms it and a third Jumps to its pane
    And the oracle is a manual check — Oracle: manual check on a real machine, not automated
