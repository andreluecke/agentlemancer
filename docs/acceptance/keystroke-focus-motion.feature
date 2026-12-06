Feature: agentlemancer always answers a keystroke, reports a Final focus as its client showed it, and its motion gauge reads every glyph tier
  A refusal that shakes nothing says why in every `hints` mode, and a worktree-removal refusal is kept in Notices
  (issue #12, ADR-0005's 2026-11-15 amendment). A client reading rules the Final focus out only when it persists
  (issue #14, ADR-0057's 2026-11-15 amendment). The motion gauge reads its stimulus from the glyph table in every tier
  (issue #15). The scenarios marked S1-… cover these; those marked S2-… are below. A "before the fix" step says what
  the code did before the change.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs and data dir
    And every e2e journey runs in a private headless WezTerm with a cleared environment

  Scenario: the battery is green
    Then tests, clippy with zero warnings, rustfmt and rustdoc all pass
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  # S1-A1 (issue #12)
  Scenario: a refusal that shakes nothing shows its words in every hints mode
    Given a refusal whose reason names no Card and whose intent is not a refused `h`, for every reason of the silent class
    When it is refused twice under `hints = "once"` with its kind already seen, under `"always"` and under `"never"`
    Then the UI reports it both times
    And a Card refusal under `"once"` with its kind seen still shakes its Card and shows no words
    And `hints.json` records a kind exactly when it did before
    And before the fix, `report_refusal` reported only when the hint was due
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/refusal_words_tests.rs` (`every_silent_class_refusal_answers_every_time_in_every_mode`, `an_acknowledged_shake_keeps_the_hint_gate`, `the_sidecar_records_a_kind_exactly_as_before`), `cargo test -p agentlemancer`

  # S1-A1 (issue #12): a shake is acknowledged only by a painted frame that displaces its target (ADR-0005's 2026-11-15 amendment)
  Scenario: a refusal whose shake is not acknowledged by a displaced paint shows its words in every hints mode
    Given a Card refusal, a refused `h` on a header and a refused cast, each with its kind already seen under `once`, and under `never`
    When animation is off, the pane is unfocused, or an overlay other than the Finder covers the list
    Then no shake started and the UI reports the refusal's words every time
    When instead the shake starts and, before the first paint, its target is not placed, the focus is lost, the pane is resized or its beats run out
    Then the next `settle_before_paint` reports the refusal's words once, in every mode, before any cell is drawn
    When instead the shake survives and the first painted frame is an undisplaced one (coalesced beats), or the Finder's wide table draws no shake
    Then the words are reported after that paint and the same wake draws once more, so the user sees them in every mode; a shake whose first painted frame displaces its target reports none
    When the Finder is open
    Then on the narrow Finder a listed Session's row and the armed banner draw the shake and the hint gates the words as before
    And on the wide Finder the table draws no shake, so the words are reported after the first painted frame, in every mode
    And only the armed Session's banner is displaced there; the Finder never draws a header shake; the pane picker draws none
    And before the fix, the shell treated a call to start a shake, then surviving shake state, as a shake the user saw
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/refusal_words_tests.rs` (`a_closed_surface_shows_the_words_at_once_for_each_start_site`, `a_target_the_frame_does_not_place_owes_its_words`, `a_replaced_shake_yields_the_older_words`, `an_unacknowledged_shake_shows_its_words_after_the_first_paint`, `an_acknowledged_shake_keeps_the_hint_gate`, `the_finder_decides_by_what_it_draws`, `a_listed_row_of_the_narrow_finder_acknowledges_its_shake_and_keeps_the_hint_gate`), `cargo test -p agentlemancer`

  # S1-A1 (issue #12): a plan laid out at one size and drawn at another, or a paint that failed, never swallows a refusal (ADR-0005's 2026-11-15 amendment)
  Scenario: the words follow the frame that was painted, not the one that was planned
    Given a Card refusal, a refused `h` on a header and a refused cast, each with its kind already seen under `once`, and under `never`
    And the shake's target is placed in the frame laid out at the settled size and the shake is at a displaced frame
    When the frame is actually drawn at another size that does not place the target
    Then the shake is not acknowledged, the words are reported in the redraw of that same wake, once, and the redraw carries them in its own layout
    When instead the paint fails, and later the beats run out
    Then the failed paint decided nothing and the words are reported once at the settle that finds the shake ended
    When instead the paint fails and the next paint displaces the target
    Then the shake is acknowledged and no words are shown
    And one redraw serves the words and a lane-reconcile change together and a frame is never drawn three times in one wake
    And before the fix, the settle acknowledged the planned frame and discarded the words before the draw
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/refusal_words_tests.rs` (`a_frame_drawn_at_another_size_than_the_settled_one_owes_the_words`, `a_failed_paint_never_swallows_the_words`, `one_redraw_serves_the_words_and_a_lane_change`), `cargo test -p agentlemancer`

  # S1-A1 (issue #12)
  Scenario: a worktree-removal refusal is kept in Notices once
    Given `d` on a worktree an agent still works in, and the offer's Yes refused by its scope gate
    When each is refused twice
    Then each is one Notice, Failed, its summary the compact sentence and its detail the full one
    And before the fix, only the typed confirmation's refusals were kept
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/refusal_words_tests.rs` (`a_removal_refusal_is_kept_as_one_notice_with_its_full_sentence`), `crates/agentlemancer/src/run/archive_undo_tests.rs` (`d_scope_refusal_is_kept_as_one_notice_with_its_full_sentence`, `the_offers_refused_yes_shows_its_words_and_is_kept_as_one_notice`)

  # S1-A2 (issue #12), journey J79
  Scenario: d refused by scope answers every time in the real cockpit
    Given a private WezTerm 92 columns wide, `hints = "once"` and `ArchiveRefused` in `hints.json`
    And a worktree row whose linked worktree holds a living stand-in agent
    When `d` is pressed, `esc` clears the flash, and `d` is pressed again
    Then the refusal's words show both times, before any dialog
    And `!` lists its full sentence once, naming the agent
    And `hints.json` still holds `ArchiveRefused`
    And before the fix, the first `d` showed nothing
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/refusal_words_journey.rs` (`j79_d_refused_by_scope_says_why_every_time_and_keeps_its_sentence_in_the_notices`)

  # S1-A3 (issue #14)
  Scenario: a held Final focus whose client lags reads focused
    Given 15 read-backs whose listing shows the target its tab's active pane in every one
    And a client that names the cockpit's pane of the same window in read-back 1 and the target from read-back 2 on
    When the read-backs are aggregated after an accepted activation
    Then the Final focus is Focused
    And before the fix, it read `Late { from: 2 }` and "not its tab's active pane until read-back 2 of 15"
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/final_focus_readback.rs` (`s1_a3_the_issues_recorded_sequence_reads_focused`) and `crates/agentlemancer-core/src/spell/steps.rs` (`a_client_that_caught_up_and_stayed_is_focused`)

  # S1-A3 (issue #14)
  Scenario: a client that stays elsewhere reads not focused, naming what it showed
    Given a client naming another pane of the target's window in every read-back, or from some read-back to the last, or again after it agreed
    Then the Final focus is not focused and its words name the listing and the client's pane and read-backs separately
    And no reading says "not its tab's active pane" or "in the first" while the listing showed the target active in every read-back
    And a refused activation is not focused whatever the read-back
    And before the fix, the client's samples counted as the listing's
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/final_focus_readback.rs` (`s1_a3_a_client_elsewhere_to_the_last_read_back_is_not_focused_and_says_so`, `s1_a3_a_listing_loss_is_named_by_the_listing_whatever_the_client_said`, `s1_a3_a_refused_activation_is_not_focused_whatever_the_read_back`, and the properties over generated sequences `s1_a3_fifteen_read_backs_never_contradict_their_samples` and `s1_a3_fifteen_listed_read_backs_are_decided_by_the_client`), `crates/agentlemancer-core/src/spell/steps.rs` (`a_client_that_persists_rules_the_focus_out_and_is_named`), `cargo test -p agentlemancer-core`

  # S1-A3 (issue #14): an unreadable read-back observed nothing (ADR-0057's 2026-11-15 amendment)
  Scenario: an unreadable read-back is reported as unread, never as a change or a not-active pane
    Given read-backs some of whose listings could not be read, in a prefix, a gap and a suffix, beside readable ones that showed the target active, not active, gone or with a client elsewhere
    Then the Final focus is not focused and its words name the unread read-backs and the last reason
    And the readable ones are counted alone, and no word claims a change, a loss, a "not its tab's active pane" or a "no longer listed" that no readable read-back showed
    And before the fix, an unreadable sample was counted as not shown, so `[Unreadable, Shown]` read "not its tab's active pane until read-back 2 of 2" and `[Shown, Unreadable, Shown]` "changed 2 times"
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/final_focus_readback.rs` (`s1_a3_unreadable_read_backs_are_unread_never_a_change_or_a_not_active_pane`, `s1_a3_an_unreadable_reason_reaches_the_transcript_inert`, and the property `s1_a3_fifteen_read_backs_never_contradict_their_samples`, which asks every claim of the words for a witnessing read-back), `cargo test -p agentlemancer-core`

  # S1-A3 (issue #14), unchanged
  Scenario: the Final focus's hermetic journey stays green
    Then one `activate-pane`, no `activate-tab` and 15 read-backs; a pane moved away reads lost and one moved back flickers
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/final_focus_journey.rs` (`j77_the_final_focus_is_one_activate_pane_never_an_activate_tab_and_fifteen_read_backs`, `j77_a_pane_that_loses_the_focus_after_the_activation_is_reported_lost_never_focused`, `j77_a_pane_that_flickers_is_reported_flickering`)

  # S1-A4 (issue #15)
  Scenario: the motion stimulus is recognised in every glyph tier
    Given frames the real renderer draws in the unicode, nerdfont and ascii tiers, immersive and plain
    Then every agent state, the NEEDS YOU and WORKING headers, the Busy row on every animation frame and with the header scrolled away, and the mascot's bubble are read
    And a quiet world, with the footer's tip line, reads no Busy row, no section header and no bubble
    And before the fix, the ascii and nerdfont frames' rows read no state
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/motion_stimulus_tiers.rs` (`s1_a4_*`), `cargo test -p agentlemancer-e2e`

  # S1-A4 (issue #15)
  Scenario: a window whose stimulus did not happen still fails the run
    Then the motion gauge's missing stimulus is an error, never a skip
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/ledger_efficiency.rs` (`s6_a_window_whose_stimulus_did_not_happen_fails_the_run`)

  # ---------------------------------------------------------------------------------------------------------------
  # S2: a living Session's working folder counts in the worktree-removal scope (issue #12, ADR-0043's 2026-11-16
  # amendment), and a breadcrumb older than the omp now on its terminal names nothing (issue #13, ADR-0028's 2026-11-16
  # amendment). Both read process facts through the process-facts seam (ADR-0059). A "before the fix" step says what
  # the code did before the change.

  # S2-A1
  Scenario: a live process's working folder and start are read on Linux and parsed from replayed macOS output
    Given a real child process started in a temp folder
    When the Linux probe reads its working folder and its start
    Then the folder is the child's, and the start interval overlaps the moments around the spawn
    And a file written before the spawn never reads as written after the start, and one written once the clock passed the interval's latest bound does
    And a vanished pid, a denied read, a relative, a non-UTF-8 and a `(deleted)` folder are absences, never a guess
    And the macOS parsers read lsof's `fcwd` row and `ps -o lstart=` from replayed output, refusing a vanished pid, an annotated or escaped name and non-UTF-8 bytes
    And before the fix, `OpenFileProbe` answered open files only
    And the oracle is green — Oracle: `crates/agentlemancer-system/src/open_files.rs` inline `process_fact_tests`, `cargo test -p agentlemancer-system`

  # S2-A2
  Scenario: a living Session with no recorded folder is placed by its linked pid's working folder
    Given a living un-Carded Claude Code Session and a living Card, each with no recorded folder, and a pid Rule L1 links to it this tick
    When a removal is decided through `plan_remove_worktree`, `plan_removal_row` and the offer's `scope_refusal`
    Then a working folder outside the target refuses nothing on its account
    And one inside the target refuses as "an agent is still working in it", naming it
    And no linked pid, an unreadable, unusable or relative working folder refuses as today, "could not tell whether an agent is working in it"
    And a recorded folder inside the target is never turned Out, and a recorded folder keeps its meaning
    And before the fix, an empty folder read `OccupancyUnresolved` whatever the process did
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/worktree_remove/tests.rs` (`s2_a2_*`) and `crates/agentlemancer-core/src/reconcile.rs` (`working_folder_pids_*`), `cargo test -p agentlemancer-core`

  # S2-A2, the issue's world
  Scenario: a Buried and a never-Raised Claude Code process outside the Catalog working elsewhere let the removal ask
    Given two living Claude Code processes known only by their status records, one Buried and one never Raised, working outside the target
    When `d` is decided on the target
    Then the removal is asked, not refused
    And before the fix, the first of them refused `OccupancyUnresolved` "no folder was recorded"
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/reconcile.rs` (`s2_a2_the_issues_world_asks_for_the_removal`)

  # S2-A3
  Scenario: the working folder is read again at the dialog's Yes
    Given `d` asked while the linked pid worked outside the target
    When the pid's working folder moves into the target before the Yes
    Then the Yes refuses as working in it and nothing is written
    And before the fix, no working folder was read at all
    And the oracle is green — Oracle: `crates/agentlemancer/src/run/archive_undo_tests.rs` (`s2_a3_a_pid_that_moved_into_the_target_refuses_at_the_yes_with_no_write`), `cargo test -p agentlemancer`

  # S2-A4
  Scenario: a crumb older than the omp on its terminal names nothing, and the omp's own crumb names its Session
    Given the only omp on a tty, its argv naming nothing
    When the tty's crumb was written before the omp started
    Then the gather names no Session for it, and the predecessor's Dead Card stays Dead in a tick where the omp holds no session file
    When the crumb was written after the omp started
    Then it names its Session
    And an unknown mtime, an unreadable start, or an mtime at or before the applicable bound names nothing
    And a crumb inside a fine (Linux, ~20 ms) start interval names nothing, and names its Session past `latest` — `s2_a4_a_fine_start_names_only_past_latest`
    And on a whole-second (macOS) start `[S, S + 1 s)` a crumb at or after `S` names its Session and one before `S` names nothing: a crumb in the same second as the start names it (ADR-0028's 2026-11-16 amendment) — `s2_a4_a_whole_second_start_names_inside_the_second_and_nothing_before_it`
    And before the fix, `breadcrumb_wiring` named whatever the crumb said, whatever its age
    And the oracle is green — Oracle: `crates/agentlemancer/src/gather.rs` `mod omp_breadcrumb_wiring`, `cargo test -p agentlemancer`

  # S2-A5 — J80
  Scenario: an uncarded agent is placed by its working folder in the real cockpit
    Given a living stand-in Claude Code process with no Catalog entry, Buried, its status record naming its pid
    When it works inside the target worktree and `d` is pressed on that worktree's row
    Then the removal is refused as working in it, and `!` names the Session as Buried and still running
    When its working folder moves into another worktree while its status record keeps the target
    Then `d` on the target opens the removal's dialog, and No removes nothing
    And before the fix, the first `d` said "could not tell whether an agent is working in it … (no folder was recorded)"
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/uncarded_folder_journey.rs` (`j80_an_uncarded_agent_is_placed_by_its_working_folder_at_each_d`)

  # S2-A5 — J81
  Scenario: a predecessor's breadcrumb never draws its Dead Card living in the real cockpit
    Given a predecessor's crumb on a shell's tty, written before a fresh omp stub started there as the shell's child
    When the sidebar is read until a marker omp started later is drawn alive
    Then every frame read draws the predecessor Dead
    When the stub writes its own crumb, once the clock has cleared its start interval (a wait on the clock, never a sleep)
    Then its Session reads alive and the predecessor stays Dead in every frame read
    And a frame that does not draw the predecessor's Card at all fails as a living one does
    And before the fix, the predecessor was drawn `◌` while the stub ran
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/stale_breadcrumb_journey.rs` (`j81_a_predecessors_breadcrumb_never_draws_its_dead_card_living`)
