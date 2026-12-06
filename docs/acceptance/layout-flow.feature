Feature: Layout flow: one anchoring rule, a revealed pane, copies, one fold, and the niri raise
  Resizing the list moves nothing but the cell spacing, the detail pane appears from the right, every
  agent sits under its worktree, and anything in the tree folds the same way (ADR-0037); a Jump to
  another WezTerm window raises it on niri (ADR-0038). One scenario per acceptance item and boundary
  test, each naming its oracle.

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

  Scenario: S's columns never move; M adds to their left
    Given a worktree row, an attention row and an agent row
    When the list is 40, 79, 80, 92, 104, 105, 124, 125 and 187 columns wide, in every tier
    Then every fact column keeps its distance from the right edge within S and within M
    And between 79 and 80 only the cells' left edge moves (packed to spaced), and M's columns appear to the left of S's
    And the reason column is 24 cells and a worktree's name has no cap
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`every_agent_rows_fact_column_keeps_its_distance_from_the_right_edge`, `from_79_to_80_no_agent_row_moves_its_age_or_its_state_word_block`, `in_one_shape_the_state_word_block_sits_before_the_age_and_m_adds_its_columns_left_of_it`, `in_m_the_fixed_reason_column_holds_the_longest_reason_whole`, `a_resize_sweep_moves_no_agent_row_column_but_the_title_within_a_band`, `the_project_headers_counts_are_one_block_against_the_right_edge`, `a_folded_ancestors_facts_are_one_block_against_the_edge_shed_below_twelve_title_cells`), `crates/agentlemancer-ui/tests/cells.rs` (`a_worktree_rows_blocks_keep_their_distance_from_the_right_edge_in_every_tier`, `from_79_to_80_a_worktree_row_moves_only_its_cells_left_edge`, `a_resize_sweep_moves_no_worktree_row_block_but_the_cells_at_80`, `a_long_worktree_name_is_cut_only_where_the_blocks_begin_at_80_and_whole_at_92`)

  Scenario: the list stops at 92 and the pane is revealed (J28)
    Given agentlemancer in a pane whose width `cli list` reports
    When the pane is 79, 80, 104, 105, 124 and 125 columns wide
    Then it draws S; M; M with blank columns right of a 92-column list; M with a 12-column pane in the short form; M with a 31-column pane in the short form; M with the curated detail
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/width_journey.rs` (`j28_79_s_80_m_104_blank_105_and_124_short_and_125_the_curated_detail`), `crates/agentlemancer-ui/tests/cockpit.rs` (`the_list_grows_to_92_and_the_pane_is_revealed_short_from_105_and_whole_from_125`, `the_pane_takes_every_column_right_of_the_capped_list_and_its_blank`, `every_width_lists_the_same_rows_and_the_list_spans_the_frame_up_to_its_cap`)

  Scenario: the short form
    Given the pane is between 12 and 31 columns wide
    Then its border carries the subject's title and each fact is one wrapped line with no label, in its semantic colour
    And an agent shows its state with its age, its reason, its worktree and its harness; a worktree its cells and `✎`, the cells in words one part per line, its branch and every agent's glyph; a project its counts and its worktree count
    And facts the box cannot show end in a line naming the key that shows them all
    And it draws no preview: resizing from the facts form into the short form starts no preview read, and widening back to 125 renews the preview and its reads (J30)
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cockpit.rs` (`the_short_form_of_an_agent_is_its_state_and_age_reason_worktree_and_harness`, `the_short_form_of_a_worktree_is_its_cells_their_words_its_branch_and_every_agents_glyph`, `the_short_form_of_a_project_is_its_counts_and_its_worktree_count`, `the_short_form_of_a_project_counts_waiting_done_and_busy_in_their_colours`, `the_short_form_of_a_worktree_shows_all_seven_agents_glyphs_most_urgent_first`, `the_short_form_of_a_worktree_shows_every_agents_glyph_whatever_dot_hides_from_the_list`, `the_short_forms_facts_are_drawn_in_their_semantic_colours_wrapped_or_whole`, `the_short_forms_reason_is_the_rows_honesty_word_else_its_cause_wrapped_whole`, `the_short_forms_overflow_line_names_the_key_that_shows_every_hidden_fact`, `the_short_form_breaks_an_overlong_branch_between_grapheme_clusters_never_inside_one`, `the_short_form_with_nothing_selected_is_the_box_alone`), `crates/agentlemancer-e2e/tests/preview_journey.rs` (`j30_the_preview_follows_the_selection_draws_inert_and_reads_only_while_drawn`)

  Scenario: the same list at 40, 92 and 187 columns (J32)
    Given one project with a Waiting, a Busy and an Idle agent
    When agentlemancer is 40, 92 and 187 columns wide
    Then 40 and 92 select nothing until the first key
    And at 187 the pane's first draw selects the top Needs you agent; with none, or with the sections hidden, the first worktree row; with none drawn, nothing; a selection the user made is never replaced
    And the selection is made on the frame that first reveals the pane: at startup at 105 columns, and on the first resize from 104 to 105
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/layouts_journey.rs` (`j32_the_same_project_reads_at_40_92_and_187_and_the_panes_first_draw_selects_its_first_row`), `crates/agentlemancer-ui/tests/cockpit.rs` (`the_pane_starts_on_the_top_needs_you_agent`, `the_pane_starts_on_the_first_worktree_when_no_agent_needs_you`, `the_pane_starts_with_nothing_when_no_agent_needs_you_and_no_worktree_is_drawn`, `the_pane_never_replaces_a_selection_the_user_made`, `the_first_resize_from_104_to_105_selects_by_the_width_just_recorded`, `with_the_sections_hidden_the_pane_starts_on_the_first_worktree_though_an_agent_needs_you`)

  Scenario: a Waiting agent has two rows
    Given a Waiting agent
    Then it has an attention row in Needs you and an agent row under its worktree, both showing the same age
    And `j` and `k` visit both, a click on either selects that row, and both wear the armed tint when it is armed
    And a click on either armed row Jumps
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_waiting_agent_has_an_attention_row_and_an_agent_row_under_its_worktree`, `a_waiting_agents_attention_row_and_agent_row_draw_the_same_age_and_both_reset_on_a_transition`, `an_agent_row_of_an_agent_that_needs_you_or_works_reads_like_its_attention_row`, `j_and_k_walk_both_rows_of_a_waiting_agent_and_never_jump_back`, `a_click_on_either_row_selects_that_row_both_wear_the_arming_and_either_armed_row_jumps`)

  Scenario: a selection follows its agent between its rows
    Given an agent selected on its attention row
    When it turns Idle
    Then its attention row goes and its agent row is selected at the tick's install
    When an agent row is selected and its worktree is folded
    Then its worktree row is selected
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_selected_attention_row_moves_to_the_agents_other_row_when_its_state_changes`, `a_busy_agent_going_idle_loses_its_attention_row_and_keeps_its_agent_row`, `a_selection_whose_row_goes_moves_up_the_tree_to_its_actual_parent`, `a_selection_on_a_row_a_fold_hides_moves_up_the_tree_to_its_worktree_or_its_project`, `the_selection_keeps_every_row_the_rows_still_hold_and_a_stale_section_names_the_live_one`), `crates/agentlemancer/src/run.rs` (`a_tick_that_moves_the_selected_agent_to_another_row_keeps_it_selected`)

  Scenario: which selected rows grow (ADR-0037)
    Given a Waiting agent
    When its agent row under its worktree is selected, in S or M
    Then it grows a second line with its harness, its reason and its badges' words, but not its worktree and not its title (ADR-0035's addendum "one second line in every band")
    And its attention row grows as before, and a quiet row never grows
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_selected_agent_row_of_a_waiting_agent_grows_with_harness_reason_and_badges_not_its_worktree`, `in_m_a_selected_agent_row_never_repeats_its_cut_title_and_a_quiet_row_never_grows`)

  Scenario: the sections hidden (J36)
    Given `[list] sections = "hidden"`
    Then the list has no section header and no divider, every agent is under its worktree, and the top line still counts who needs you
    And an unrecognized value refuses startup naming the file, the key, the line and the accepted values
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/sections_journey.rs` (`j36_with_the_sections_hidden_the_waiting_agent_is_listed_under_its_worktree`), `crates/agentlemancer-ui/tests/rows.rs` (`with_the_sections_hidden_there_is_no_section_header_no_divider_and_every_agent_is_under_its_worktree`), `crates/agentlemancer/src/config.rs` (`the_list_sections_key_reads_shown_or_hidden_and_defaults_to_shown`, `a_list_sections_value_outside_its_set_refuses_naming_the_file_the_key_and_the_line`)

  Scenario: a worktree's glyphs
    Given a worktree with agents
    Then it shows no agent glyphs while open and every agent's glyph while folded, the Dead left out while `.` hides them
    And a worktree with no agent row to hide has no arrow and never looks folded
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/cells.rs` (`an_open_worktree_row_leaves_its_five_cell_glyph_block_blank`, `a_folded_worktree_row_draws_its_agents_glyphs_in_the_block_and_moves_no_other_block`), `crates/agentlemancer-ui/tests/rows.rs` (`an_open_worktree_row_draws_no_agent_glyphs_whether_or_not_dot_hides_the_dead`, `a_folded_worktree_hides_its_agent_rows_and_draws_every_agents_glyph_the_dead_only_while_shown`, `a_worktree_whose_only_agents_are_dead_has_no_arrow_and_no_glyphs_while_dot_hides_them`), `crates/agentlemancer-ui/tests/mouse.rs` (`a_worktree_with_nothing_under_it_has_no_arrow_to_click`)

  Scenario: one fold experience
    Given a project header, a worktree row and an agent row with a folded ancestor
    Then each has an arrow, and `space` on the row or a click on its arrow's two cells toggles that row's fold
    And a click elsewhere on a project header only selects it, `enter` on it still toggles it, and `l` does nothing
    And `space` on a row without a fold flashes that there is nothing to fold and emits nothing
    And a second arrow click queued against the same frame restates the fold that frame drew
    And an expanded Lineage is drawn under its head's agent row only
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/keys.rs` (`space_on_a_header_asks_to_collapse_that_group`, `space_on_a_worktree_row_folds_it_and_on_a_folded_one_opens_it`, `space_on_an_agent_row_with_ancestors_opens_its_lineage_and_closes_it_again`, `space_on_a_folded_ancestor_folds_its_heads_lineage_and_selects_the_heads_agent_row`, `space_on_a_row_without_a_fold_flashes_nothing_to_fold_and_emits_nothing`, `enter_on_a_header_toggles_it_too`, `l_is_bound_to_nothing_any_more`), `crates/agentlemancer-ui/tests/mouse.rs` (`a_click_on_a_headers_arrow_or_the_cell_after_it_selects_and_toggles_it_absolutely`, `a_click_on_a_worktree_rows_arrow_or_the_cell_after_it_folds_it_and_the_rest_selects`, `a_click_on_an_agent_rows_lineage_arrow_toggles_it_and_never_arms`, `a_click_elsewhere_on_a_header_only_selects_it`, `a_second_worktree_arrow_click_queued_against_the_same_frame_restates_its_fold`, `a_fold_click_queued_behind_a_frame_is_ignored_once_an_overlay_has_opened`), `crates/agentlemancer-ui/tests/rows.rs` (`every_fold_wears_one_dim_arrow_where_its_kind_puts_it_and_a_row_with_nothing_to_fold_none`, `an_open_lineage_fold_is_drawn_under_its_heads_agent_row_only`)

  Scenario: a fold hides nothing else
    Given a folded worktree
    Then a Waiting agent of it keeps its attention row and its glyph shows on the worktree row
    And a hidden-glob worktree holding an agent keeps its row
    And a collapsed project's header still counts who needs you
    And a Lineage head under it keeps its `lineage: N`
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`a_folded_worktrees_waiting_agent_keeps_its_attention_row_and_its_glyph_on_the_worktree_row`, `a_hidden_glob_worktree_holding_a_live_agent_keeps_its_row_when_folded`, `a_project_whose_worktrees_are_folded_or_collapsed_counts_every_agent_on_both_header_lines`, `a_lineage_heads_lineage_count_reads_the_same_whether_its_worktree_is_folded_or_open`, `a_fold_arrow_and_its_state_move_no_right_anchored_column_in_any_tier`)

  Scenario: the worktree fold survives a restart (J37)
    Given a worktree folded by a click on its arrow
    When agentlemancer restarts
    Then the worktree is still folded, and `space` opens it
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/fold_journey.rs` (`j37_a_click_on_a_worktrees_arrow_folds_it_a_restart_keeps_it_and_space_opens_it`)

  Scenario: the fold in state.json
    Then `folded_chambers` round-trips sorted, a file without it reads every worktree open, and a save that folds nothing leaves a file written before the key existed byte-identical
    And a folded path that names no worktree today is kept, through reconcile and a reload
    And folding a worktree whose path is not UTF-8 is refused before any save
    And the oracle is green — Oracle: `crates/agentlemancer-store/tests/state_file.rs` (`an_arc17_file_reads_every_worktree_open_and_a_save_that_folds_nothing_keeps_its_bytes`, `folding_one_worktree_adds_the_key_and_changes_nothing_else_byte_for_byte`, `the_worktree_folds_round_trip_sorted_under_an_add_only_key`, `no_folded_worktree_writes_no_key`, `a_folded_path_that_names_no_worktree_today_is_kept_never_pruned`, `a_folded_worktree_that_vanishes_survives_reconcile_and_a_reload_and_returns_folded`, `a_worktree_folded_twice_is_corrupt`), `crates/agentlemancer-core/tests/fold.rs` (`folding_a_drawn_worktree_saves_it_in_folded_chambers_and_nothing_else`, `opening_a_folded_worktree_removes_its_entry`, `a_worktree_already_in_the_asked_state_is_refused_never_silently_written`, `a_worktree_this_tick_does_not_draw_is_refused_as_a_stale_frame`, `the_three_polarities_are_read_in_one_place`, `folding_a_worktree_whose_path_is_not_utf8_is_refused_and_nothing_is_saved`)

  Scenario: a worktree row's clicks (J34)
    Given a worktree row at 92 columns
    When it is clicked three times
    Then the first click selects it, the second arms it with its own tint and `⇨` (`$` in ascii), and the third goes there and disarms
    And a right click on the armed row disarms it and keeps it selected; any other right click does nothing
    And `ctrl-t` on a worktree row arms nothing and says why
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/click_journey.rs` (`j34_a_click_selects_a_second_arms_and_a_third_jumps`), `crates/agentlemancer-ui/tests/sidebar_arming.rs` (`a8_a_worktree_rows_first_click_selects_the_second_arms_and_the_third_goes_there`, `a8_a_right_click_on_the_armed_worktree_disarms_it_and_keeps_it_selected`, `a8_ctrl_t_on_a_worktree_row_arms_nothing_and_says_why`, `a8_a_click_on_a_selected_worktrees_arrow_folds_it_and_never_arms`, `a8_the_footer_names_the_armed_worktree_by_its_inert_short_name_or_its_project`), `crates/agentlemancer-ui/tests/go_to_worktree.rs` (`a_click_selects_a_worktree_row_a_second_arms_it_and_a_third_goes_there`)

  Scenario: an armed worktree when another pane takes the focus (ADR-0037)
    Given an armed worktree row
    When another pane takes the focus, seen by the list poll or by a `list-clients` reading (the bridge's focus feed is retired: ADR-0025's amendment)
    Then the worktree stays armed, no action is emitted, and nothing is ever typed into or moved to that pane
    When a plain click lands on another row a click can select, or `esc`, an overlay or an emitted action comes
    Then the worktree is no longer armed; `j` and `k` leave it armed
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/bridge.rs` (`j17_the_arming_touch_is_a_known_reading_at_arming_and_another_known_pane_now`: the reading's resolver and `cast_at`, which `crates/agentlemancer/src/run.rs` calls), `crates/agentlemancer-ui/tests/sidebar_arming.rs` (`a8_a_click_on_another_row_ends_a_worktrees_arming_and_does_what_it_does_there`, `a8_esc_an_overlay_and_an_emitted_action_end_a_worktrees_arming_and_navigation_keeps_it`)

  Scenario: the worktree's armed tint in every theme
    Then `surface.armed_chamber` passes the contrast gate `surface.armed` passes and is distinct from it and from both selection tints (CIE76 ΔE at least 17.6), a theme that breaks either is refused at load naming the pair
    And the armed row is washed in it behind its mark at every width, in every tier and theme, focused or not, after navigation
    And the oracle is green — Oracle: `crates/agentlemancer-ui/src/theme/load.rs` (`every_shipped_theme_has_an_armed_worktree_tint_apart_from_both_armed_and_selection_tints`, `an_armed_worktree_tint_too_close_to_the_armed_agents_is_refused_naming_the_pair`, `an_armed_worktree_tint_too_close_to_the_selection_tint_is_refused_naming_the_pair`, `an_armed_worktree_tint_too_close_to_the_unfocused_selection_tint_is_refused_naming_it`, `an_armed_worktree_tint_a_text_role_cannot_be_read_on_is_refused_naming_it`), `crates/agentlemancer-ui/src/theme/roles.rs` (`the_gate_holds_every_row_the_readme_names_and_exempts_text_inverse`, `delta_e_is_the_cie76_distance_the_readme_measured_in`), `crates/agentlemancer-ui/tests/sidebar_arming.rs` (`a8_the_armed_worktree_row_is_washed_in_its_own_tint_behind_its_mark_in_every_tier_and_theme`)

  Scenario: the niri raise (bridge v3)
    Then the generated handler, executed under the real `wezterm`'s Lua with a recording stand-in `niri`, starts no `niri` without `NIRI_SOCKET` or a marked title, bounds a stalled lookup to about 0.7 s, starts the niri action only on exactly one window matching this WezTerm's pid and the target's marker, and calls `focus()` in every case
    And titles are marked only through `window_title` or `{ niri_titles = true }`
    And install upgrades a module an older agentlemancer wrote (v4 or v5) in place, doctor names the installed version and calls v4 and v5 outdated, and with `NIRI_SOCKET` set doctor counts the marked windows and never prints a title
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/bridge_lua.rs` (`without_niri_socket_nothing_runs_and_focus_is_v2s`, `without_a_marked_title_nothing_runs`, `a_stalled_lookup_is_bounded_starts_no_action_and_focus_still_runs`, `one_marked_window_of_this_gui_is_raised_through_niri_and_focus_still_runs`, `zero_or_two_matches_start_no_action`, `a_missing_failing_or_garbled_niri_starts_no_action_and_focus_still_runs`, `a_throwing_focus_is_contained_and_the_emit_returns`, `a_foreign_variable_or_a_malformed_value_does_nothing`, `niri_titles_registers_exactly_one_title_handler_marking_wezterms_default`, `window_title_marks_the_default_or_the_given_title`), `crates/agentlemancer-system/tests/bridge_module.rs` (`a16_an_installed_v4_or_v5_is_upgraded_in_place`, `a19_the_version_line_is_read_one_way_and_only_v6_carries_a_token`), `crates/agentlemancer-system/tests/niri_cli.rs` (`marked_and_unmarked_wezterm_windows_are_counted_from_one_read_only_call`, `a_hung_niri_is_killed_at_the_bound`), `crates/agentlemancer/src/doctor.rs` (`the_bridge_module_row_names_the_installed_version_and_calls_v4_and_v5_outdated`, `the_raise_row_appears_only_with_a_niri_socket_and_says_only_what_niri_listed`)

  Scenario: the Jump says what the client reports, never "raised" (ADR-0038's amendment)
    Given a Jump to a pane in another window with the bridge installed
    When two consecutive fresh `list-clients` readings name that pane within 4 s while the Jump's flash shows
    Then the flash says its client reports that pane focused — a reading outlives the window's OS focus, so no flash says the window was raised
    When no such pair arrives, or a key or a newer flash comes first
    Then the flash keeps saying what was asked, and at the deadline says its client does not report that pane focused
    And the oracle is green — Oracle: `crates/agentlemancer/src/run.rs` (`two_fresh_readings_naming_the_pane_say_what_the_client_reports`, `the_deadline_says_the_client_does_not_report_it`, `a_newer_flash_or_none_ends_the_wait_without_words`, `a_key_cancels_the_wait`, `readings_that_predate_the_request_are_history`), `crates/agentlemancer-core/src/raise.rs` (`two_consecutive_fresh_readings_naming_the_pane_are_a_report`, `a_reading_requested_at_or_before_the_barrier_is_history`, `any_other_fresh_reading_resets_the_run`, `the_deadline_is_a_start_to_end_bound_of_exactly_four_seconds`, `a_second_reading_past_the_deadline_is_never_a_report`), `crates/agentlemancer/src/execute.rs` (`a_client_report_says_what_the_client_shows_and_never_raised`); through the built cockpit, J78 `crates/agentlemancer-e2e/tests/raise_confirmation_journey.rs` and J43 `crates/agentlemancer-e2e/tests/create_journey.rs` (`j43_s_beside_a_place_in_another_window_asks_the_bridge_and_two_fresh_readings_report_the_pane_focused`)

  Scenario: every glyph tier
    Then the arrows, the armed marks, the cells and the glyph block draw in unicode, nerdfont and ascii at 40, 92 and 187 columns, ascii in 7-bit only
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/rows.rs` (`every_fold_wears_one_dim_arrow_where_its_kind_puts_it_and_a_row_with_nothing_to_fold_none`), `crates/agentlemancer-ui/tests/cells.rs` (`a_worktree_rows_blocks_keep_their_distance_from_the_right_edge_in_every_tier`, `a_folded_worktree_row_draws_its_agents_glyphs_in_the_block_and_moves_no_other_block`, `an_ascii_frame_draws_no_character_outside_seven_bit_in_the_list_the_detail_or_i`), `crates/agentlemancer-ui/tests/sidebar_arming.rs` (`a8_the_armed_worktree_row_is_washed_in_its_own_tint_behind_its_mark_in_every_tier_and_theme`)

  Scenario: the visual check
    Given agentlemancer in a real WezTerm at 40, 92, 105, 125 and 187 columns, then resized slowly across them
    Then a maintainer checks by eye that only the cells' spacing moves at 80, the list stops at 92, the detail pane appears in its short form at 105 and as the curated detail at 125, and fixes or records every difference from ADR-0037
    And the oracle is a manual check — Oracle: manual check on a real machine, not automated

  Scenario: the live check in a real WezTerm
    Given agentlemancer as the sidebar of a real WezTerm on niri, the bridge installed and its window titles marked (ADR-0038), and real agents in another WezTerm window
    When its pane is dragged slowly wider and narrower
    Then no column jumps: only the cells' spacing moves at 80, and the pane is revealed from 105
    When an agent in the other window is Jumped to
    Then niri brings that window forward, and the flash says only what the client reports
    And the oracle is a manual check — Oracle: manual check on a real machine, not automated
