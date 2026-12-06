Feature: Immersive mode: the session ledger and its three readers — Claude Code, opencode and omp — and the theme switch, plain facts and static rows
  A Session's turns, tool calls, tokens, context left, cost, model and timing, read only from the
  Harness's own records — Claude Code's transcripts and checkpoints, opencode's SQLite database and
  model metadata, omp's session files, custom models file and model cache — each fact with its
  quality, source and reason, shown in the info overlay `I` and in `gentle doctor` (ADR-0049,
  ADR-0050). The immersive mode adds `[theme] mode`, the class and avatar customization, the
  character sheet and the Journal, the vitals on the rows, motion, the title screen, the footer, the
  mascot and a first read's progress (ADR-0051 to ADR-0054).
  Scenario ids are names that tests and code comments cite: A1–A9 and S2 A1 … S6 A9 group the
  scenarios by the stage that added them, L1.1 … L3.5 and P4.1 … P6.6 are the acceptance items the
  closing table maps to scenarios, and J46–J52 are e2e journeys. Each scenario names its oracle: a
  test file and its test functions, or a cargo command. "Manual check on a real machine, not
  automated" marks a check that needs a real Harness, a real model or two release builds; its
  command is given, it compiles only with the e2e crate's `desk-checks` feature, and neither CI nor
  the battery (`scripts/battery-test.sh`) runs it.
  Fixture names are the constants of the tests that read them: C1–C8 are Claude Code transcripts in
  crates/agentlemancer-agents/tests/fixtures/claude-ledger (`claude_ledger.rs`), L1 and L2 a Session
  and its `--fork-session` fork in `claude-ledger-live`, O1–O7 omp sessions in `omp-ledger`
  (`omp_ledger.rs`); M2, M3 and M4 are measured anchors: a request in C1, the opencode excerpt
  `opencode-ledger/m3-excerpt.json` and the omp excerpt `omp-ledger/m4-excerpt.jsonl`. The
  efficiency instrument is crates/agentlemancer-e2e/tests/ledger_efficiency.rs.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, PI_CODING_AGENT_DIR, data dir and config dir
    And the native transcripts are the committed redacted cuts in crates/agentlemancer-agents/tests/fixtures/claude-ledger
    And every record a test writes itself is constructed and says so
    And every e2e journey runs in a private headless WezTerm with a cleared environment

  Scenario: A1 (L1.1) — Claude arithmetic and ownership
    Given C1's first 27 lines, and the whole native fixtures C1–C8 with C7's forked subagent
    When the Claude ledger reader reads them
    Then the first request's context is 52,437 tokens and its output 443, counted once though two records carry it
    And turns and tool calls equal the fixtures' own list (C1: 9 prompts, 429 tool calls)
    And a tool result adds no turn, a repeated usage fragment adds no spend
    And a checkpoint followed by a priced request is the checkpoint plus that request, estimated, and the next cumulative checkpoint replaces the sum
    And a subagent request written after the checkpoint is unknown until the main transcript has resumed past it (then the checkpoint plus that request, estimated), never silently left out
    And a subagent message is owned by every fragment of its id: one with a fragment on each side of the checkpoint (an unchanged fragment repeated after the main transcript resumed, also under several checkpoints) is unknown, never charged a second time — `a1_a_repeated_subagent_message_is_not_charged_again_across_the_checkpoint`, `a1_a_repeated_subagent_message_across_several_checkpoints_is_unknown_not_doubled`
    And an unpriced model reads "price unavailable", never zero, with the checkpoint kept inspectable
    And native money and time keep their raw precision from the checkpoint to the fact — C7's cost is exactly `0.37903409999999993`, C8's model busy time (the checkpoint's own number, beside a wall read from the request stamps; the four timing stats of ADR-0049's amendment of 2026-11-06) exactly `3435` ms, a constructed `1e-10` USD or `0.1` ms is positive and never zero, a recorded zero stays `0`, a number the decimal type cannot hold is `malformed record`, and an estimate is the exact decimal sum of the checkpoint and the priced tail — `a1_native_money_and_time_keep_their_raw_precision`, `a1_the_estimate_is_the_exact_decimal_sum`
    And deduplication keeps the last fragment's counters of a streamed message once, in a whole file and across an append (`a1_a_later_fragment_of_one_message_replaces_the_earlier_counters_once`); a human prompt recorded under another Session's id is not this Session's turn (`a1_a_human_prompt_of_another_session_is_not_this_sessions_turn`); checkpoints of different `startTime` prove no cumulative total while the latest stays inspectable (`a1_checkpoints_of_different_start_times_prove_no_cumulative_total`); and a compaction after the latest request leaves no current context or model until a fresh request, cumulative usage kept (`a1_a_compaction_after_the_latest_request_leaves_no_current_context_or_model`)
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_ledger.rs` (`a1_the_m2_anchor_reads_52437_context_and_443_output_once`, `a1_turns_and_tool_calls_match_an_independent_expectation`, `a1_a_tool_result_is_not_a_turn`, `a1_a_duplicated_usage_fragment_is_not_extra_spend`, `a1_a_checkpoint_followed_by_more_usage_is_neither_lost_nor_doubled`, `a1_a_subagent_message_after_the_checkpoint_is_unknown_until_the_main_transcript_resumes`, `a1_an_unpriced_model_is_unknown_never_zero`, `a1_every_native_fixture_matches_the_oracle`)

  Scenario: A2 (L1.2) — incremental correctness and the reader's errors
    Given a transcript read in chunks of every size from 1 byte, cut inside UTF-8 characters, partial, malformed, overlong, truncated, replaced, rewritten in place at equal size, rewritten in the middle while it also grows (its last 4 KiB intact), rewritten during a chunked backfill, unreadable and readable again, with counted numbers and identities absent, null, negative, fractional or beyond u64
    When the reader reads each to its end
    Then every reading equals the independent complete-file oracle over the same bytes
    And an absent counted number or identity reads "not recorded" and a refused number "malformed record" — never zero, never a dropped record — while a recorded zero stays 0 and a wrong JSON type is the line's own malformation
    And a missing or wrong-typed record structure — an assistant record with no message, no model, no content or a block with no type, a user record's origin, origin.kind, promptSource or content — is never a silent zero: the usage-derived facts, tool calls or turn it feeds read "not recorded" (a request with no model keeps its recorded tokens and has an unknown cost and model), a wrong JSON type is the line's own malformation, in the main transcript and in a subagent's — `a2_a_missing_or_malformed_record_structure_is_never_a_silent_zero`
    And the complete marker set — `isSidechain`, `isMeta`, `isCompactSummary`, `isApiErrorMessage` — with `type` and `sessionId` is read, without a short-circuit, on every record of the main transcript and of a subagent's before any ownership, classification or ignore decision: a wrong-typed one is the line's own malformation on an API-error, synthetic, sidechain, ownerless, foreign-owned, tool-result, `system`, `cost-state` or unknown-type record alike, and the implementation and the oracle state one contract — `a2_a_marker_of_the_wrong_type_is_malformed_on_every_record_whatever_its_class`
    And an unchanged source reads no content byte and verifies only the last 4 KiB of its consumed prefix, and an append reads exactly the appended bytes after that check (ADR-0050, Rule Jb); a rewrite outside that window is the accepted residual of scenario A4
    And a build that continues across chunks proves nothing about the bytes it already consumed: the lane never installs the cycle that missed a change (ADR-0050, Rule Lc), and the next refresh proves only the tail, so a rewrite of already-read bytes outside it is the same residual
    And the watch plan names the nearest existing ancestor of the transcript's folder, the Session's folder and its subagents folder, and projects/ while no transcript exists
    And absent, unreadable and malformed sources are told apart by variant, with retriable and terminal by variant, never by text
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_ledger.rs` (`a2_every_chunk_boundary_matches_the_oracle`, `a2_every_utf8_boundary_matches_the_oracle`, `a2_a_partial_line_is_not_read_until_its_newline_arrives`, `a2_a_malformed_line_is_malformed_until_a_new_generation_recovers`, `a2_an_overlong_line_is_malformed_never_a_guess`, `a2_truncation_rebuilds_from_the_start`, `a2_replacement_rebuilds_and_never_mixes_generations`, `a2_an_equal_size_rewrite_rebuilds`, `a4_a_rewrite_during_a_chunked_backfill_outside_the_tail_is_the_residual_too`, `a2_a_read_error_is_unreadable_and_a_readable_file_recovers`, `a2_errors_are_told_apart_by_variant_and_retry`, `a2_warm_and_appended_bytes_are_counted_with_their_verification`, `a2_a_counted_operand_that_is_absent_or_refused_is_never_zero_or_exact`, `a2_a_missing_identity_is_not_recorded_never_a_dropped_record`, `a2_a_checkpoint_that_names_no_usage_proves_nothing_and_a_refused_count_is_unknown`, `a2_the_watch_plan_names_the_nearest_existing_ancestor_of_every_place_a_source_can_appear`), `crates/agentlemancer-agents/src/ledger_jsonl/tests.rs` (`an_equal_size_rewrite_and_a_rewrite_plus_growth_rebuild`, `bounded_unchanged_verifies_exactly_the_window_then_reads_what_was_appended`, `bounded_a_tail_rewritten_while_the_window_is_being_proved_rebuilds`)

  Scenario: A3 (L1.3) — quality, and no state from the ledger
    Given negative, non-finite, unrepresentable and incomplete amounts (money and time are exact decimals: a native amount keeps its raw digits, a positive amount is never zero, one too large or too fine for the decimal type is refused), and one world reconciled before and after the ledger book installs readings, a failure and a recovery
    Then no such amount or total is exact, the cached share is not applicable over a recorded zero, and context over the window says by how much
    And the book has one validity epoch: a renewed demand is not an invalidation, a recreated entry rejects older requests, a source change heard makes the current facts stale at once and only an answer begun after it clears it, a failure is unknown at once with the last reading kept and recovers only by a newer answer, and a lost lane leaves no reading current
    And a cycle of reads (a cold build, a chunked verification) carries the validity stamped when it began, so a change heard between its chunks drops its settling answer and schedules the next cycle as a full continuity pass — mixed-generation totals never become current — and a rebuild under way marks the held reading stale without raising the floor: `lane_cycle_every_read_of_a_cycle_carries_the_validity_stamped_when_it_began`, `lane_cycle_a_change_heard_while_nothing_was_running_is_the_next_cycle_s_not_this_one_s`, `lane_cycle_a_cycle_left_undemanded_is_restarted_not_continued`, `a3_a_rebuild_notice_stales_the_held_reading_without_raising_the_floor`
    And the world's states, reasons, tracked set and seen marks are identical, and a Jump still clears Done
    And done_seen and attendance_clears_done stay green unchanged
    And every transition of a ledger entry has a settling answer that is always delivered, identical totals and epoch included: a rebuild over an unchanged multi-chunk transcript, the same after a deselect and reselect, and the same with no watcher (`Watching(false)`) each return the entry to `Read` — driven through the lane's driver with a held reader and the real book: `driver_a_rebuild_over_an_unchanged_multi_chunk_transcript_returns_to_read`, `driver_the_same_after_a_deselect_and_reselect`, `driver_the_same_under_watching_false_renewal`, `driver_every_transition_of_the_entry_has_a_delivered_settlement`
    And a native amount keeps its raw precision through a sum and a checkpoint: `a3_a_native_amount_keeps_its_raw_digits_through_a_sum`, `a3_the_decimal_bounds_are_refused_not_rounded_and_a_positive_amount_is_never_zero`
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/ledger.rs` (`a3_a_negative_non_finite_or_overflowing_amount_is_refused_where_it_enters`, `a3_the_decimal_bounds_are_refused_not_rounded_and_a_positive_amount_is_never_zero`, `a3_a_native_amount_keeps_its_raw_digits_through_a_sum`, `a3_a_refused_amount_is_an_unknown_fact_never_an_exact_one`, `a3_an_incomplete_or_overflowing_sum_is_never_exact`, `a3_the_cached_share_is_exact_only_from_exact_operands`, `a3_context_left_is_assumed_for_claude_and_over_the_window_says_by_how_much`, `a3_a_changing_ledger_leaves_an_identical_world_s_state_and_attendance_unchanged`, `a3_a_renewed_demand_is_not_an_invalidation_and_a_recreated_entry_rejects_older_answers`, `a3_a_source_change_makes_the_current_facts_stale_at_once_and_only_a_later_read_clears_it`, `a3_a_failure_is_unknown_at_once_keeps_the_last_read_and_recovers_only_by_a_newer_answer`, `a3_a_lost_lane_never_leaves_a_reading_current`) and `crates/agentlemancer-core/tests/ledger_driver.rs` (every `driver_` and `gate_` test)

  Scenario: A4 — the words and formats of I and doctor
    Given tracked Sessions whose ledgers are a recorded zero, Claude Code's own checkpoint, an unpriced tail, an estimate, less than a cent, a context over the window, hostile model text, and an opencode Session
    When `gentle doctor --full` runs and `I` is opened on each
    Then doctor's compact rows read "?" with the reason, "0", "~", "$0.00", "<$0.01", k and M tokens, "ms" and one-decimal seconds, "context left 88%*" and "over by 12.3k*"
    And `I` reads "unknown"/"not applicable", "estimated" with "raw <decimal> USD" (the exact digits, beside the formatted value, on every cost, checkpoint and time value: `$0.38 … raw 0.37903409999999993 USD`, `3.4 s … raw 3435 ms`), exact grouped tokens, "88%*" with the note "assumed 1,000,000-token window; Claude Code is ground truth", and "over by 12,345 tokens"; a positive amount below the display unit is never `0` (`<$0.01`, `<1 ms`)
    And opencode and omp read "not yet observed"
    And every foreign string is inert (`<U+001B>`, `<U+202E>`)
    And a stale block's age is time since the change was heard, never time since the read: a reading taken at 1 s whose source changed at 10 s reads `stale 2s` at 12 s and `last read: 11s ago` — `the_ledger_block_ages_a_stale_reading_from_the_change_and_its_last_read_from_the_read`
    And the oracle is green — Oracle: `crates/agentlemancer/tests/ledger_doctor.rs` (every `a4_` test) and `crates/agentlemancer-e2e/tests/claude_ledger_journey.rs` (`fixture_info_words`)

  Scenario: A5 (L1.4, J46) — the real consumer
    Given a real agentlemancer in a private headless WezTerm over the native fixtures
    When a prompt and a priced request are appended, a malformed line is appended, and the file is replaced
    Then the append reaches `I` and doctor, the error makes the facts unknown with the last reading kept while both Cards stay listed, the replacement recovers
    And, with a cold backfill held by a 1 TiB hole and seen in flight in /proc/<pid>/io, the totals read `pending` (or `stale <age>` over a held reading) while `esc` and `I` are answered and the hold is still being read; the replacement's totals arrive and the old generation's never do (that the abandoned hold is no longer read is pinned at the lane, not by a counter over an interval)
    And a `subagents/` folder and file created after a clean reading reach `I` through the real file events, and their deletion too
    And the Finder's info overlay on a Buried (Catalog-only) Session shows its ledger without Raising it
    And, with the cockpit held still while a real inotify queue overflows (more events than the kernel keeps) and a further append is lost to the overflow, the watcher's rescan flag alone brings the append to `I` — `fixture_journey` step 2b
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test claude_ledger_journey -- --ignored --exact fixture_journey --test-threads=1` and, by name, `a_held_cold_backfill_keeps_keys_answered_and_a_replacement_ends_it`, `a_subagent_created_after_a_clean_reading_is_heard`, `the_finder_shows_a_buried_sessions_ledger_without_raising_it`

  Scenario: A6 (L1.2, lane) — the dedicated lane
    Given the lane over a scripted ledger reader (gated inside `read`) and a test clock
    Then selected demand is read first, renewals coalesce, answers begun before the entry existed, before a source change or of an older generation are dropped, a renewal is not an invalidation, a change heard makes the facts stale at once and the next read begun after it clears it even with identical totals, a cold backfill is chunked and preempted, input is answered while a read holds, a replacement while a chunk is held can never be installed by the old result, a dirty burst is one refresh per interval, shutdown does not wait for a held read, a lane that ends leaves no reading current, the watch set follows folders created or deleted after a clean reading, a Catalog-only target is demanded and read, and a lane failure leaves the Catalog and state untouched
    And a change heard between the chunks of a build or of a chunked verification — with no further event — drops the cycle's settling answer (mixed totals never become current), keeps the held reading stale or the entry pending, and schedules a verified rebuild by itself, for a Card whose reading is held and for one never read; a cycle left undemanded restarts from nothing; a rebuild notice marks the held reading stale without dropping the rebuild's own answer
    And an unchanged multi-chunk transcript whose rebuild began (`Building`) is delivered its identical settling answer and returns to `Read` — also after a deselect and reselect and with the watcher unavailable, through the thread, the channel and the clock: `a6_an_unchanged_multi_chunk_verification_is_delivered_after_building`, `a6_the_same_after_a_deselect_and_reselect`, `a6_the_same_with_watching_false`
    And the oracle is green — Oracle: `cargo test -p agentlemancer --lib ledger_lane_tests`

  Scenario: A7 (L1.5, instrument) — the capture instrument and the live protocol's verifier
    Given the capture instrument run over a lifecycle cut from C1 (before exit, exit, resume, replaced, rewritten in place)
    Then each step records inode, size, the earlier bytes' hash and the appended identities, and the transcript is never changed
    And a capture whose destination reaches an observed file by any road — a link to the observed folder, a link to a transcript as a step file or as the staging name, a hard link, a capture root that is a link to or contains the observed folder, an existing step folder — exits 2 having written nothing, every observed file unchanged in bytes, inode, mtime and length
    And the verifier waits for the observer's current reading (never a pending, stale or `last read` block; a newer generation after a rewrite or replacement) and compares every fact at raw precision — the model, reasoning, the four timing stats (turn, model, tool and waiting time, each with its wall and busy where it has one), the cost's raw decimal, the checkpoint's line — with negative controls for a sub-cent cost error, a wrong model, wrong timing, an equal-size rewrite, a stale last-read match and a removed subagent
    And `live_protocol` fails explicitly without a capture or a WezTerm, and passes against the instrument's capture of the native fixture
    And the verifier settles on every source, not only the main transcript: a subagent-only append or rewrite, with the old reading held, is not the step's reading (its coverage and generation are as they were, and its block is the previous step's, so it has not left the old reading), the replay applies each source's own change (an append is an append, a rewrite is in place), and an estimate is compared at its raw digits even when it is a whole number of dollars
    And a name that appears after the destination was planned — a link to an observed transcript, a file of someone else's, a link to nothing — is never followed or written over: the creation fails and the bytes behind it are untouched — `a_name_that_appears_after_planning_is_never_followed_or_overwritten` (`ledger-capture`'s own unit test, `cargo test -p agentlemancer-e2e --bin ledger-capture`)
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/claude_ledger_journey.rs` (`capture_instrument_records_a_native_lifecycle`, `capture_instrument_refuses_every_alias_into_an_observed_transcript`, `live_protocol_fails_explicitly_without_a_capture`, `the_verifier_compares_every_fact_at_raw_precision`, `the_verifier_waits_for_the_current_reading_never_a_stale_or_last_read_one`, `protocol_over_a_capture_of_the_native_fixture`)

  Scenario: L1.5 (manual) — Claude Code 2.1.303+ driven by hand
    Given a maintainer drives Claude Code 2.1.303 or later by hand in a scratch folder through an accepted prompt with a tool, exit then resume, /compact, fork, rename, a model change and a timed turn
    And after each step runs `cargo run -p agentlemancer-e2e --bin ledger-capture -- step --transcript ~/.claude/projects/<dir>/<session>.jsonl --capture <dir> --label "<what was done>"`, which records the transcript's inode, size, whether its earlier bytes survived, and a snapshot
    When `AGENTLEMANCER_E2E_LEDGER_CAPTURE=<dir> cargo test -p agentlemancer-e2e --features desk-checks --test claude_ledger_journey -- --ignored --exact live_protocol --test-threads=1` replays the capture to a built agentlemancer in a real WezTerm
    Then at every step the cockpit's current `I` agrees with the independent oracle on every fact the verifier compares (A7), at raw precision
    And a mismatch disproves the claim it touches and blocks the change
    And Oracle: manual check on a real machine, not automated — it needs a hand-made capture and a real WezTerm, and was run on Linux only (not checked on macOS)

  Scenario: A8 (L1.6, instrument) — the efficiency comparison
    Given two given binaries and the hermetic fixture estate
    Then `desk_comparison` identifies the work it measures: it selects a Card, reads from `I` which Session the cockpit selected, verifies the candidate demanded that Session (its `I` shows a current ledger reading) and mutates that Session's transcript; it starts sampling when the pid is known, before the first gather and any demand; each window ends on an observation (the Session's current ledger reading, the appended bytes in it; a baseline: the first gather, two gathers after the append) — never a sleep
    And the measurement has four named sources and no proxy: (a) per-path read categories — transcript cold, appended and verification, catalog, other — from a fixture-owned counting source injected through the reader's seam, the real Claude reader and the real lane driver driven in-process, read-only, over the same estate (the reader's own `ReadCost` cross-checked against it; the catalog as the own process's rchar around the real adapter); (b) the two binaries compared black-box by CPU %, logical rchar, storage read_bytes and syscr from /proc/<pid> and the tick trace's gathers; (c) input latency measured black-box (P95 of the key-to-overlay time, unanswered keys counted); (d) frames and wakes are not recorded by `desk_comparison` and its output says so (`desk_comparison_motion` records them, P6.5) — with the appended bytes, the time to the ledger's current reading and to the observation of the append, and the final limits beside the numbers
    And no program is launched outside the harness's sealed environment (the clock rate is read from the kernel's auxiliary vector)
    And a missing binary or /proc counter fails by name
    And the instrument reads, in fixture programs, a whole-history reread (its rchar against the appended bytes) and a deaf cockpit, and none of them in the good one; its counting source classifies every byte by path and category and fails by name when a reader reports less than it read
    And the comparison runs the configured baseline and the configured candidate executable, three times each and alternately, each result labelled by the executable that ran — a candidate measured on the baseline's executable is a program compared with itself — `desk_comparison_runs_each_configured_executable_alternately_and_labels_it_truly`
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/ledger_efficiency.rs` (`desk_comparison`, `desk_comparison_refuses_a_missing_or_unusable_binary`, `desk_comparison_refuses_a_missing_proc_counter`, `the_clock_rate_comes_from_the_kernel_without_a_child_process`, `desk_comparison_reads_the_selected_session_and_the_current_reading_from_the_overlay`, `desk_reads_classify_every_byte_by_path_and_category`, `desk_reads_fail_when_a_reader_reports_less_than_it_read`, `desk_comparison_instrument_exposes_a_reread_and_a_deaf_cockpit`)

  Scenario: L1.6 (manual) — baseline and calibration
    Given a release build of `main` as the baseline, a release build of the change as the candidate, and optionally a frozen estate: a folder holding `claude/projects` and, when present, `omp` and `opencode/{data,config,cache}` (without one the hermetic fixture estate is measured)
    When `AGENTLEMANCER_E2E_BASELINE_BIN=… AGENTLEMANCER_E2E_CANDIDATE_BIN=… AGENTLEMANCER_E2E_DESK_ESTATE=… cargo test -p agentlemancer-e2e --features desk-checks --test ledger_efficiency -- --ignored --exact desk_comparison --test-threads=1` runs
    Then the baseline is first measured in both seats, and the verdict is withheld when the instrument fails that calibration
    And each binary runs three times, alternately, the numbers are printed beside the final limits, and a missed limit fails by its name (S3 A6)
    And Oracle: manual check on a real machine, not automated — it needs two release builds and a real WezTerm

  Scenario: A9 — the gates
    Then `scripts/battery-test.sh` is green, the e2e journeys are green, clippy has zero warnings, and the living documents are true of the code
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  # ---- The opencode ledger (S2) ----------------------------------------------------------------------

  Scenario: S2 A1 (L2.1) — opencode values and deduplication
    Given the native opencode cut copied byte for byte into crates/agentlemancer-agents/tests/fixtures/opencode-ledger (six Sessions, opencode 1.18.29) and rows constructed from the lossy M3 excerpt, which say so
    When the opencode ledger reader reads them
    Then the M3 Session reads cost exactly 0 and input/output/reasoning/cache read/cache write 2775/64/0/2560/0 from its session row, never with its message or step-finish copy added
    And every native Session's totals are its session row's when ownership is proved, its turns, tool calls, context, model and the four timing stats (turn, model, tool and waiting time) its own rows'
    And the 4 ms tool is the tool busy time (tool parts) and the 2565 ms assistant message is no stat: the turn wall and the model request are each read by their own rule over the same rows (ADR-0049, addendum of 2026-11-08), never as the one's difference from the other
    And a missing field is unknown, never zero; a missing column is `unsupported format` while the Catalog still lists the Session; a child session's work is never added and marks the totals partial
    And ownership is proved by opencode's own event history or it is unknown: an assistant message with two or more `message.updated.1` events whose first is in progress is proved own; a fork's copy (one event), an imported message, a message with no history and an own message before its second event are not proved — and then **every** Session-owned fact (five token totals, cost, tool calls and the four timing stats) reads unknown (`unsupported format` for the counted facts; `ownership unproved` for the timing stats) with `ownership not proved for <k> of <n> assistant messages`, never a number over the messages that look own; no timestamp, id stamp, tolerance or reconciliation decides anything; the conversation facts (turns, context, model, window) are unaffected
    And the concurrent-fork regressions hold: a fork whose copies are all dated after the fork was created, and one with copies before, at and after it beside own messages, read every owned fact unknown; an own message dated before its Session, at its stamp or with an unusual id reads exact when its history proves it; a database with no `event` table is an unknown schema (`a1_a_concurrent_fork_with_only_post_fork_copies_is_unknown`, `a1_a_concurrent_fork_with_mixed_pre_and_post_fork_copies_is_unknown`, `a1_a_copy_of_a_running_message_is_unknown`, `a1_ownership_is_proved_by_the_event_history_never_by_a_date_or_an_id`, `a1_an_own_message_before_its_second_event_is_unknown_until_it_arrives`, `a1_a_malformed_event_row_makes_ownership_unknown`, `a1_a_fork_that_copied_only_prompts_reads_exact`, `a1_a_database_without_an_event_table_is_an_unknown_schema`)
    And one accepted human prompt is one turn whatever its parts — a text prompt, a file-only prompt, an agent-only prompt, any mix — while synthetic-only, compaction and tool records are never turns and a part of an unknown type or a present non-boolean `synthetic` — `null`, a number, a string, on a text, file, agent or compaction part alike — makes turns unknown (a malformed record for the `synthetic`), never a narrowed count (`a1_one_accepted_human_prompt_is_one_turn_whatever_its_parts`, `a1_generated_prompts_are_never_turns_and_unprovable_ones_are_unknown`, `a1_a_present_non_boolean_synthetic_is_malformed_whatever_the_part_kind`)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test opencode_ledger` (`a1_the_m3_anchor_reads_the_session_row_once`, `a1_no_message_or_step_finish_copy_is_added`, `a1_tool_and_assistant_times_keep_their_own_scopes`, `a1_every_native_session_reads_its_own_facts`, `a1_a_missing_field_is_unknown_not_zero`, `a1_a_missing_column_is_unsupported_and_the_catalog_keeps_the_session`, `a1_a_child_sessions_work_is_never_added_and_the_totals_read_partial`, `a1_a_forks_copied_history_makes_every_owned_fact_unknown`)

  Scenario: S2 A2 (L2.2) — a mutable read-only store
    Given a copy of the native database and a real SQLite writer the test owns
    When rows are inserted, updated and deleted at equal timestamps, a revert is recorded, a transaction commits through WAL or rolls back, the writer holds the lock, the schema is one the reader does not know, and the file is replaced
    Then only committed state is observed, each change by the next read, the totals follow the session row and the active conversation follows the revert
    And a locked database is `unreadable source`, retriable, at once — never a busy wait
    And an unknown schema is `unsupported format`; a replacement is a new generation, also when the file is replaced between the steps of a build: the old connection and the half-built fold are dropped, and only the replacement's own complete reading is published (`a2_a_replacement_between_steps_publishes_only_the_replacements_reading`)
    And no read changes the database's or its WAL's bytes or its schema; SQLite's own `-shm` coordination file, created or updated by a read-only open of a WAL database, is permitted (ADR-0049, "SQLite's coordination file is not a write to harness data") and the open is never `immutable=1`
    And every statement's actual query plan is recorded and searches an index with no sort; the production path is measured on the real call's own I/O (the thread's `rchar`): over a large history of other Sessions the reader reads only the Session's own rows, and a deliberately whole-history implementation through the same instrument is seen to read many times more
    And a large selected Session is built in bounded steps (every step within its budget plus the larger of one row and 4 KiB, `InProgress` until the end, `Complete` once, equal to the one-step read and to an independent oracle); a commit between two SQL steps (while the build holds its connection) restarts the build and the final reading is the post-commit database's, never a mixture, while a commit during the later Side phase (config layers and catalog) is not the reader's to detect — the lane rejects that answer as `OlderEpoch` and reads again; a database that never stops changing ends retriable `unreadable source`
    And the same bound holds for side files: a legal 900 KiB config layer and a 100 KiB inline config are read in budget-sized slices carried across steps and counted, measured on the real call's own I/O against a whole-file read of the same file (`a2_a_large_valid_config_layer_is_read_in_budgeted_slices`, `a2_the_inline_config_is_sliced_and_counted_like_a_file`)
    And a FIFO at the database, a config layer or the catalog path is refused without blocking, a sparse 1 GiB catalog is refused unread, and a 3 MiB catalog is read in budget-sized chunks and parsed once
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test opencode_ledger` (every `a2_` test)

  Scenario: S2 A3 (L2.3) — windows and model identity
    Given opencode's config (JSONC) and its models.dev catalog cache
    Then a config `limit.context` overrides the catalog for the same full provider/model, `local/LOCAL` reads 262,144 from the config, and a provider/model collision or an unmatched model (an openai model against an anthropic-only catalog) never takes another provider's window
    And the config layers follow the order measured on opencode 1.18.29 (global files, OPENCODE_CONFIG, project files outer to inner, `.opencode` directories innermost first, ~/.opencode, OPENCODE_CONFIG_DIR, OPENCODE_CONFIG_CONTENT, the managed directory) and merge deeply: peeling the winner off one at a time reproduces the measured sequence, a layer that names the model without a limit keeps the lower window, and an effective 0 is no limit and never falls back to the catalog; project files stop at the git root
    And `OPENCODE_DISABLE_PROJECT_CONFIG` removes the project files and the project `.opencode` directories — and only those — from the lookup and the watch plan: with conflicting global, project and project `.opencode` windows the global one wins, while `~/.opencode` and `OPENCODE_CONFIG_DIR` still apply (`a3_a_disabled_project_config_is_ignored_by_both_project_walks_and_the_watch_plan`)
    And a JSONC config with comments and trailing commas is read; a missing or malformed catalog or config is `window unavailable` with its reason
    And only opencode's own dialect is read — comments and trailing commas — and every other `jsonc-parser` option is off for every file layer and `OPENCODE_CONFIG_CONTENT`: a bare-word key, a missing comma, a single-quoted string, hex, a unary plus, a bare decimal point, `NaN`/`Infinity` and a JSON5 string escape are each `window unavailable` with the layer named, never a value (`a3_a_config_outside_opencodes_own_dialect_is_window_unavailable_with_its_reason`)
    And a selected model change leaves the context unknown until a request under the new model completes, then the new model's window applies
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test opencode_ledger` (every `a3_` test)

  Scenario: S2 A4 (L2.4, J47) — the real consumer
    Given a real agentlemancer in a private headless WezTerm over a copy of the native database, config and catalog
    When a real SQLite writer updates the session row at an unchanged stamp and inserts a tool part, then holds the database's lock
    Then `I` and doctor show the native facts (an older Session without event history reads its owned facts unknown with the ownership line, then exact once its history is written), then the mutation; while the lock is held the facts read `unknown · unreadable source` with the last reading kept and keys are answered, and the commit's reading arrives; a constructed fork shows `ownership not proved` and unknown owned facts
    And opencode's existing attach, Busy and Done read as before (the stub's attached, status and idle events through the real reporter) while `I` shows the Session's ledger; the retry relay's control proves every request on a reused connection is seen (the response closes the connection; an armed request is answered 503 and its retry reaches the upstream)
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test opencode_ledger_journey -- --ignored --exact fixture_journey --test-threads=1`

  Scenario: S2 A5 (L2.5, instrument) — the live protocol
    Given the ignored `live_protocol` in crates/agentlemancer-e2e/tests/opencode_ledger_journey.rs
    Then without AGENTLEMANCER_E2E_LOCAL_MODEL, a capture directory, opencode 1.18.29, a usable bwrap or a WezTerm it fails explicitly, naming what is missing, and never skips
    And every child it starts and waits for — the version call, each native command and the model-backed fork — runs in its own process group under an explicit deadline, with the sealed sandbox environment kept, and at the deadline the group is killed and reaped and the failure names the command and what it had printed
    And the oracle — Oracle: `crates/agentlemancer-e2e/tests/opencode_ledger_journey.rs` (`run_bounded_kills_the_group_and_answers_within_its_deadline`) for the deadline; the explicit failure is a manual check, not automated: `cargo test -p agentlemancer-e2e --features desk-checks --test opencode_ledger_journey -- --ignored --exact live_protocol --test-threads=1` run without its prerequisites fails, naming the missing one

  Scenario: L2.5 (manual) — real opencode 1.18.29 on the LOCAL model under bwrap
    Given a real machine with opencode 1.18.29 on PATH, a usable bwrap, a real WezTerm, a local OpenAI-compatible endpoint serving a model named `LOCAL`, and AGENTLEMANCER_E2E_OPENCODE_CAPTURE naming an empty capture directory
    When `AGENTLEMANCER_E2E_LOCAL_MODEL=<host:port> cargo test -p agentlemancer-e2e --features desk-checks --test opencode_ledger_journey -- --ignored --exact live_protocol --test-threads=1` runs an accepted prompt with a timed tool, a retried prompt and a real `opencode run --fork`, under a two-layer window config
    Then the cockpit's current `I` and doctor agree with the test's own reading of opencode's rows on turns, on the turn, model and tool time and on the fork's unproved count (copies by content correspondence, the proof's premise checked on the native event rows)
    And the observer's window equals opencode's own effective one (`opencode models local --verbose`)
    And `opencode debug paths`, the effective config, the schema, the rows after each step and the version are captured
    And a mismatch blocks the claim it disproves
    And Oracle: manual check on a real machine, not automated — run on Linux only (not checked on macOS)

  Scenario: S2 A6 — the gates
    Then `scripts/battery-test.sh` is green, the e2e journeys are green (J46 included), clippy has zero warnings, and the living documents are true of the code
    And the oracle is green — Oracle: `scripts/battery-test.sh`

  # ---- omp, ledger efficiency for three harnesses, Claude forks and the bounded continuity check (S3) ----

  Scenario: S3 A1 (L3.1) — omp values, scope and windows
    Given copies of the native omp cut (O1–O7, models.db, models.yml) and the lossy M4 excerpt in crates/agentlemancer-agents/tests/fixtures/omp-ledger
    When the omp reader reads them
    Then M4 reads context 22,341, output 144, native cost exactly 0.075668 and tool busy time exactly 6.4613839983940125 ms, and the assistant `duration` is the request's interval from its own `timestamp` — the model's wall and busy time, exact to the recorded digits (ADR-0049, addendum of 2026-11-08) — never the turn's elapsed time
    And a turn is a human prompt (`attribution: user`), never a `toolResult` or an agent's task; an unattributed prompt makes turns `unsupported format`
    And a fork's records whose `id` its parent's file of the same relative name holds are the parent's — by record id across the main, subagent and advisor files, not by byte or `(id, parentId, timestamp)` equality (ADR-0049, addendum of 2026-11-08): O2 reads turns 1, tool calls 32 and cost 7.01252480000000018; a parent that is gone, outside the sessions root or unreadable leaves every owned fact unknown with the ownership line
    And a compaction or a model change to another provider/model leaves no current context until a request completes; a missing end reads complete lines only; a duplicate record counts once and a conflicting one is `malformed record`; a title-slot rewrite keeps every fact as a new generation; a recorded zero cost is `0` and a missing one `not recorded`
    And a consumed field of the wrong JSON type, or a container of the wrong type — `content` an object or a string, a block's `type` a number, a toolCall's `id`, `model`, `stopReason`, `usage`, a model change's `model` — is `malformed record` at its line, never an exact zero, and the oracle refuses the same shapes independently
    And the window is the custom models file's over the model cache's by full provider/model; unmatched is `window unavailable` (no entry), a malformed custom file blocks the cache, cache rows that disagree and an absent cache are `window unavailable` with their cause; nothing of omp's is written
    And every reading agrees with an independent full-source oracle — Oracle: `cargo test -p agentlemancer-agents --test omp_ledger`

  Scenario: S3 A2 (L3.2) — three readers on one lane
    Given the lane driving fakes for Claude Code, opencode and omp, and the real omp reader beside the real Claude reader
    Then the selected Card is read first across all three under a backlog, a superseding demand replaces the older, the queue stays bounded, an old source generation's answer is dropped, a shutdown during a cold omp scan returns within one chunk and terminal restore never waits
    And a retriable source failure then recovery raises one failure and one recovery notice decided by variant, a terminal worker failure leaves the facts unknown and the Catalog and restore untouched, and the lane's own `thiserror` enum keeps reader and source distinctions
    And a source a reader discovers while reading — a fork's ancestor — is armed before the reading that used it is published: the driver arms the grown plan at once, withholds the pass's `Complete`, publishes the next fresh pass, and ends a plan that never settles as a retriable failure after three reads (ADR-0050, Rule Ar) — Oracle: `cargo test -p agentlemancer-core --test ledger_arm_discovery` and `cargo test -p agentlemancer-agents --test ledger_arm_discovery` (the real readers on the native forks)
    And the oracle is green — Oracle: `cargo test -p agentlemancer --lib ledger_lane_tests`

  Scenario: S3 A3 (ADR-0049) — a Claude fork never adds its ancestor's work
    Given the live L1.5 capture: a Session and its `--fork-session` fork (crates/agentlemancer-agents/tests/fixtures/claude-ledger-live)
    When the Claude Code reader reads the fork with its parent beside it
    Then the fork reads turns 1 and tool calls 0 as its own, its `cost-state` is an inherited checkpoint shown as such and never its own spend, and its own spend is the price table's estimate of its own records (`unknown · price unavailable` for the unpriced live model, estimated for a priced one)
    And the parent reads as before; replaying every captured step — a parent-plus-fork capture through the real verifier included (J46 `protocol_over_a_capture_of_a_fork_and_its_parent`) — matches the corrected oracle; an unreadable, ambiguous or gone ancestry (a named Session with no file anywhere) leaves the fork's own facts unknown, while a named Session that is present and shares no record leaves them as before
    And the earlier rule (`sessionId` is ownership) disagrees — the negative control — Oracle: `cargo test -p agentlemancer-agents --test claude_ledger` (every `a3_` test)

  Scenario: S3 A4 (ADR-0050) — the bounded continuity check for a proved harness
    Given Claude Code's transcripts proved append-only natively by L1.5 (one inode, earlier bytes intact)
    When a demanded unchanged transcript is refreshed
    Then at most 4 KiB of each transcript is re-read; a replacement, a truncation, a same-inode truncate-and-regrow that changes the last 4 KiB it had consumed and an equal-size rewrite of the tail rebuild
    And a mid-file rewrite outside the tail, or a regrow that keeps the tail, is not seen — the accepted residual of a proved harness, recorded in ADR-0050; omp, proved by L3.5, is under the same bound (S4 A6)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test claude_ledger` (every `a4_` test), `--test omp_ledger` (every `a6_` test, which replaced `a4_omp_keeps_the_whole_prefix_proof`) and `ledger_jsonl`'s own tests

  Scenario: S3 A5 (L3.3, J48) — the real consumer
    Given a real agentlemancer in a private headless WezTerm over copies of O1, O2, O3, the models file and the model cache, and a constructed Session that records no cost
    Then `I` and doctor show O1's native facts and the fork's own work; native zero and missing stay distinct
    And an append, a model change to the custom `local/LOCAL` and a mid-file rewrite each reach `I` and doctor (the rewrite as a new generation), and keys are answered
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test omp_ledger_journey -- --ignored --exact fixture_journey --test-threads=1`

  Scenario: S3 A6 (L3.4, instrument) — the efficiency comparison for three harnesses
    Given a hermetic estate of Claude transcripts, omp sessions and an opencode database
    Then the in-process table counts every path by category (omp's session files through the counting source; opencode's database, `-wal`, `-shm`, config and catalog and omp's `models.yml` and `models.db` by exclusion: the same window run with one path excluded, the difference attributed to it) and the final limits are enforced: idle CPU +0.20 points (raised from +0.10 by ADR-0054), input P95 100 ms, ready 1 s warm and 5 s backfill, no re-read of unchanged bytes per path, verification at most 4 KiB per proved transcript per refresh — omp's included (S4 A6)
    And a miss fails by the limit's name, and the instrument control names the whole-history rereader and the deaf cockpit
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test ledger_efficiency` (hermetic) and `-- --ignored desk_comparison_instrument_exposes_a_reread_and_a_deaf_cockpit`

  Scenario: S3 A7 (L3.5, instrument) — the omp live protocol
    Given the ignored `live_protocol` in crates/agentlemancer-e2e/tests/omp_ledger_journey.rs
    Then without AGENTLEMANCER_E2E_LOCAL_MODEL, AGENTLEMANCER_E2E_OMP_CAPTURE, omp 18.13, a usable bwrap or a WezTerm it fails explicitly, naming what is missing
    And with them it runs a prompt with a tool, a resume, a rename, a compaction, a fork and a model change, records each session file's inode, size and line 1's length and whether every byte after line 1 is unchanged, and compares the observer with an independent full-source reading
    And every native command of the live protocols runs under one bounded runner whose deadline covers the child, its process group and the wait for its output, with output drained while the child runs — Oracle: `cargo test -p agentlemancer-e2e --test bounded_runner`
    And the explicit failure is a manual check, not automated: `cargo test -p agentlemancer-e2e --features desk-checks --test omp_ledger_journey -- --ignored --exact live_protocol --test-threads=1` run without its prerequisites fails, naming the missing one; the run with them is L3.5

  Scenario: L3.5 (manual) — real omp 18.13 on the LOCAL model under bwrap
    Given a real machine with omp 18.13 on PATH, a usable bwrap, a real WezTerm, a local OpenAI-compatible endpoint serving a model named `LOCAL`, and AGENTLEMANCER_E2E_OMP_CAPTURE naming an empty capture directory
    When `AGENTLEMANCER_E2E_LOCAL_MODEL=<host:port> AGENTLEMANCER_E2E_OMP_CAPTURE=<dir> cargo test -p agentlemancer-e2e --features desk-checks --test omp_ledger_journey -- --ignored --exact live_protocol --test-threads=1` runs a prompt with a tool, a resume, a rename, a compaction, a fork and a model change
    Then after every step each session file keeps its inode, does not shrink, keeps line 1's length and keeps every byte after line 1, or the run fails naming the step
    And after every step the observer agrees with an independent full-source reading
    And a run that passes lets a reviewed change apply the bounded continuity check to omp (S4 A6)
    And Oracle: manual check on a real machine, not automated

  Scenario: S3 A8 (ADR-0050) — agentlemancer's own reads never dirty demand
    Given a quiet opencode database in WAL mode held open by its writer
    When agentlemancer's read-only connections open its `-wal` for write and close it
    Then the lane counts no change: the reading is current, stays current and ages, and a real append still dirties it
    And `live_protocol`'s first draw is bounded by opencode's own activity, not a guess
    And the oracle is green — Oracle: `cargo test -p agentlemancer --lib ledger_lane_tests`; `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test opencode_ledger_journey -- --ignored --exact fixture_journey --test-threads=1` (step 6)

  Scenario: S3 A9 — the gates
    Then `scripts/battery-test.sh` is green, the e2e journeys are green (J46, J47 and J48 included), clippy has zero warnings, and the living documents are true of the code
    And the oracle is green — Oracle: `scripts/battery-test.sh`

# ---- The theme switch, plain facts and static rows, and two ledger carry-overs (S4, ADR-0051)

  Scenario: S4 A1 (P4.1) — one switch and the customization
    Given a private HOME, XDG dirs, PI_CODING_AGENT_DIR, data dir and config dir, and the built binary
    When `[theme] mode` is absent, "plain", "immersive", an unknown string or a wrong TOML type, alone or beside a `[lexicon]` table
    Then doctor's `theme mode:` is immersive unless the value is "plain", `theme refusal:` names a refused value, `theme words:` and doctor's own prose follow the mode — `(no Cards)` immersive, `(no rows)` plain — whatever a `[lexicon]` table says
    And a refused mode says `invalid theme mode; using immersive` on the cockpit's startup stderr and as doctor's `theme notice:` row in the same words
    And a `[lexicon]` table is no longer read (ADR-0051, amendment of 2026-12-03): doctor lists `lexicon` under `unknown keys:`, it adds no theme notice and no `lexicon.words` row, and it never chooses the words
    And the config is found where it always was (an absolute AGENTLEMANCER_CONFIG_DIR, else XDG_CONFIG_HOME; a relative override ignored), and `theme.name`, `theme.tier` and `theme.per_state` read the same in both modes
    And two runs of the binary whose configs differ only in the mode report each its own mode and words, with no vocabulary edit
    And for each of cc, oc, om a class and an avatar are reported as the shipped default when omitted, the value when valid (a class trimmed, 64 multibyte scalars accepted), and the default with `invalid theme customization <key path>; using default` when empty, 65 scalars, holding a control character or not a string, or an avatar not exactly a shipped id; an invalid field leaves its valid sibling; an unknown harness or field says `unknown theme customization <key path>; ignored`; plain reports them `(inactive in plain)`
    And every foreign key, value and class reaches stderr and doctor inert
    And the oracle is green — Oracle: `cargo test -p agentlemancer --test immersive_config`

  Scenario: S4 A2 (P4.2) — rows, gaps and hits in both themes
    Given the one-project estate of every state, drawn at 40, 79, 80, 92, 93, 104, 105, 124, 125 and 187 columns in the plain and the immersive mode
    Then both nonempty sections are separated by one blank line and followed by one blank line before the divider; either section alone has only the blank before the divider; no section, or the sections hidden, draws no header, gap or divider
    And no placed row covers a gap, a click on it changes nothing and `j`/`k` never stop on it
    And only the immersive mode draws a tinted bar under a section header, with its words and count from column 1; the plain header is today's, byte for byte and style for style
    And the immersive mode draws `!` beside a Waiting agent's glyph and `?` beside a Done agent's on its attention row and its agent row, and nowhere else, its title one cell right, every right-anchored column where it was
    And the selected row's immersive glow is static — the same frame at two clocks, no frame asked for — with the selection tint at its 35 % cell and its edge shape in column 0 of both lines of a grown row; plain keeps today's flat tint
    And a selected Waiting, Done or Busy row's second line ends with whole vitals — `Lv`, `HP`, the dollar amount immersive; `turns`, `context left`, `cost` plain — or `… I` for what did not fit — always present when a vital is left out, a long worktree name or a badge word being cut before it is; a quiet row never grows
    And below 80 columns a worktree row draws no changed-line counts; from 80 it does
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows`

  Scenario: S4 A3 (P4.3, J49) — the same world, only the mode changed
    Given one fixture world in a private WezTerm: a repository with a linked worktree, a Waiting, a Busy, an Idle and a Dead fixture agent, `[list] animation = "off"`
    When agentlemancer starts with no mode, then with `mode = "plain"`, then with `mode = "loud"`
    Then the three lists hold the same rows; the gaps are drawn in all three; the bar and the marker only without the mode and with "loud"; the selected Waiting row's second line ends `Lv …` immersive and `turns …` plain; "loud" shows `invalid theme mode; using immersive` in the notices
    And `.` hides and shows the Dead agent, a worktree folds and opens, a click selects, a second arms and a third Jumps to the agent's pane, alike in every run
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test immersive_switch_journey -- --ignored --test-threads=1`

  Scenario: S4 A4 (P4.4) — the same surfaces readable everywhere
    Given the rows of S4 A2 in the unicode, nerdfont and ascii tiers, with `per_state` true and false, read in colour and by their symbols alone (what NO_COLOR shows)
    Then the ascii frames hold no character outside 7-bit; the markers, the bar's words and count, the glow's edge and the state words under `per_state = false` carry their meaning without colour; a recorded zero, an unknown and an estimate read `$0.00`, `$?` and `~$…` (plain `cost $0.00`, `cost ?`, `cost ~$…`); Claude's assumed window adds `*` to a known HP / `context left` value only — an unknown context under that window reads `HP ?` / `context left ?`, never a starred `?`
    And the bar's words and every glowing row's text clear the AA floor (4.5) against their background, a worktree row's no-data cells and the glow's edge the rule floor (3), on every selected row kind in the three shipped themes
    And the plain detail pane adds tool calls, input, output, cached, model and its separately scoped times
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows`

  Scenario: S4 A5 (carry-over 1) — a fork's ownership proof is not its content
    Given the live fork pair L1 and L2 (a second fork constructed from L2 under another id), and omp's O1 and its fork O2
    When the reader reads a fork cold, then another fork of the same unchanged parent
    Then the fork's content is its own bytes and the parent's bytes are ownership bytes; the second fork proves at most 4 KiB of the parent; both read the same own facts
    And the efficiency instrument's hermetic estate holds the fork pair and its cross-check passes: every byte booked once, content never above the new bytes, verification never above the re-read ones
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test claude_ledger a5_`; `cargo test -p agentlemancer-agents --test omp_ledger a5_`; `cargo test -p agentlemancer-e2e --test ledger_efficiency`

  Scenario: S4 A6 (carry-over 2) — omp under the bounded continuity check
    Given an omp session file read to its end
    Then a refresh with nothing appended re-reads at most 4 KiB, an append reads exactly its bytes after that check, a rewrite inside the last 4 KiB, a truncation, a truncate-and-regrow that changes the last 4 KiB it had consumed and a replacement rebuild, and a same-length rewrite outside the tail (the title slot included) and a regrow that keeps the tail are the accepted residual
    And the oracle is green — Oracle: `cargo test -p agentlemancer-agents --test omp_ledger a6_`; `cargo test -p agentlemancer-agents --test omp_ledger a1_a_header_rewrite`; J48's step 6

  Scenario: S4 A7 — the gates
    Then `scripts/battery-test.sh` is green, the whole e2e battery is green under `AGENTLEMANCER_E2E_PRESENTATION=plain` and `=immersive` (the manual checks `live_protocol` and `desk_comparison` are compiled only with the `desk-checks` feature, so the battery leaves them out; J46–J49 included), clippy has zero warnings, and the living documents are true of the code
    And the production binary never reads AGENTLEMANCER_E2E_PRESENTATION; an invalid or empty value fails the harness's setup, and the mode is composed into every valid spelling of a test's config (the built binary's parser reads the result)
    And the oracle is green — Oracle: `scripts/battery-test.sh`; `cargo test -p agentlemancer-e2e --test presentation_injection`; the two e2e runs, plain and immersive

# ---- The character sheet A, the Journal, the marker in the glyph's place and the vitals on the rows (S5, ADR-0052)

  Scenario: S5 A1 (P5.1) — the sheet's information and layout
    Given the one-project estate of every state and harness with ledger facts of every quality, in the immersive mode
    When an agent is selected at 187 columns, at 105 to 124, at a short height, and `I` is pressed on it at 40 and 92 columns
    Then from 125 columns the detail pane is the full sheet: the portrait beside `<harness> · <class>`, the state line, the badges and `Lv`, then HP, GOLD, Stats, Quest, the actions and the Journal, in that order, the pane's border keeping the agent's title
    And at 105 to 124 the pane is the short side A — the compact sheet wrapped to the pane's 10, 20 and 29 cells (nothing cut with a mark), then its actions, each label's zone exactly its drawn cells, then the Journal that remains, or `Journal needs more room` and no read when none does — and `I` there is today's complete info
    And at 40 and 92 `I` is the compact sheet, its actions and the Journal on the first screen, and, scrolling to its end, every line of today's complete `I` comes up (the Journal read exactly while a line of it is on screen), with no `I all facts` hint
    And a sheet that cannot hold its facts says `+<n> facts · I all facts` (ascii `+<n> facts; I all facts`) with n the non-blank fact lines it hid, cut at the pane's width where the pane is narrower than the words
    And a recorded zero reads `$0.00`, an estimate `~`, an assumed window `*`, a partial or unknown value `?`, and the model by its name
    And each harness draws the avatar its `[theme.harnesses.*] avatar` names — every one of the five, the defaults scribe, bone-artificer and wisp — and a state change keeps the portrait's cells while the glyph, the marker and the word change
    And a hostile class is drawn inert beside the native harness name; plain draws no class, portrait or Journal; a project, a worktree, a plain folder and no selection read the same in both modes
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_sheet p5_1_`

  Scenario: S5 A2 (P5.2) — the Journal and the actions
    Given a selected living agent with a verified pane, in the immersive mode
    Then the Journal's header is `Journal · pane <id> · read <age> ago` over the pane's last rows, and only the selected verified pane is read
    And a blank screen reads `blank screen`, no pane or a Dead agent `no verified pane`, a stale tick `preview stale · the list last refreshed <age>`, no room `Journal needs more room` — and nothing is read in each of those closed-gate cases (identity, liveness, freshness, room) but the first
    And a failed read `preview unavailable · <label>` replaces the old rows and is not a closed gate: the pane stays eligible, and the schedule retries the read for recovery
    And plain speaks the same header and statuses under its own name — `Preview · pane <id> · read <age> ago`, `Preview needs more room` — and none of its older words
    And a reading of another pane or Card is never drawn; controls, OSC sequences and a hostile title reach the screen inert
    And a click on an action label does what its key does, in the pane and in the narrow `I`, where a key does what `esc` then that key does; opening the sheet on a Done agent attends nothing
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_sheet p5_2_`; `cargo test -p agentlemancer-ui --test cockpit`; `cargo test -p agentlemancer-ui --test cockpit_actions`

  Scenario: S5 A3 (P5.3, J50) — the sheet over real facts in a private WezTerm
    Given a native Claude Code fixture transcript tracked as a Dead Session and a living fixture agent whose screen changes, agentlemancer at 187 columns
    When it runs immersive, then plain
    Then immersive draws the full sheet whose `Lv` and tool calls equal `I`'s, and the Journal follows the living agent's screen and is not read while `I` covers it
    And plain draws today's pane with its `Preview · pane <id> · read <age> ago`; both runs list the same rows and offer the same actions
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test immersive_sheet_journey -- --ignored --test-threads=1`

  Scenario: S5 A4 (ADR-0052) — the marker in the glyph's place, Unknown's dotted circle
    Given the rows of S4 A2 in the three tiers, `per_state` true and false
    Then the immersive Waiting rows draw `!` in the glyph's cell on both copies, Done its check, nothing draws `?` as a marker, and every title starts at plain's column
    And Unknown is `◌` in the unicode and nerdfont tiers and `-` in ascii, in both modes
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows p5_a4_`

  Scenario: S5 A5 (ADR-0052) — the health bar and the gold on the rows, and the wider demand
    Given the same rows at 40, 79, 80, 92, 93, 104, 105, 124, 125 and 187 columns
    Then from 80 columns every immersive agent row draws the bar and the gold right-anchored before the reason, and no project or harness on its first line; below 80 and in plain nothing changes
    And the selected immersive row's grown line — on its attention copy and on its tree copy alike — names the project and the harness and ends with `Lv`, never HP or gold
    And an unknown context is `♥ ?`, never `0%`; an assumed window adds `*`; an over-window reads `over`; an estimate `~`; the fill is healthy, caution or low with the number beside it, in every tier
    And the ledger demand is the selected agent first, then the agent rows the frame draws; a folded, scrolled-off or `.`-hidden row, an S-wide list and the plain mode add none
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows p5_a5_`; `cargo test -p agentlemancer --lib ledger_lane_tests`

  Scenario: S5 A6 — the gates
    Then `scripts/battery-test.sh` is green, the whole e2e battery is green under `AGENTLEMANCER_E2E_PRESENTATION=plain` and `=immersive` (the manual checks `live_protocol` and `desk_comparison` are compiled only with the `desk-checks` feature, so the battery leaves them out; J46–J50 included), clippy has zero warnings, and the living documents are true of the code
    And the oracle is green — Oracle: `scripts/battery-test.sh`; the two e2e runs, plain and immersive

# ---- The sheet's polish, the reads `I` keeps, and an honest gauge (S5b, ADR-0053)

  Scenario: S5b A1 (ADR-0053) — the Quest says it once, and no sheet word is cut
    Given the immersive sheet of an agent in a plain folder, of one in a worktree not yet looked at, and of one with known git facts
    Then the Quest says `no git facts: plain folder` once, `not looked at yet` once, and the known lines and uncommitted counts as before
    And at 105, 110, 115, 120 and 124 columns, at every height, in every tier, every sheet line is whole (wrapped, never cut with the tier's mark) or counted, `+<n> facts · I all facts` (ascii `; `) and `Journal needs more room` are whole wherever drawn, and n is the number of the sheet's non-blank lines not drawn
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_sheet s5b_a1_`

  Scenario: S5b A2 (ADR-0053) — Stats as a table
    Given the narrow `I` of an agent with known and unknown Stats
    Then at 80, 92 and 104 columns Stats is two columns of label/value pairs, labels aligned and values aligned within each column, no pair split, every one of the nine facts present — a value wider than its column (a 100-cell `provider/model`) wraps inside it and the two columns stay, with no one-column exception
    And at 40 columns it is one pair per line, aligned
    And an unknown value reads `?` and its reason is said once in a `? <reason>` note under the table, one note per distinct reason, in the full sheet, the short side A and the narrow `I` alike, in every tier, by text alone (`NO_COLOR`)
    And plain's detail pane is unchanged
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_sheet s5b_a2_`

  Scenario: S5b A3 (ADR-0053) — the nearest cell, and the narrow portrait
    Given a context window 0, 9, 10, 49, 50, 79, 80, 89, 90, 95 and 100 % left
    Then the five-cell row bar and the sheet's 20-cell bar fill the nearest cell (half up: five cells only from 90 %, none below 10 %), the number beside them, an unknown never an empty bar and an over-window `over`, in every tier
    And the narrow `I` draws the full 12 × 6 portrait at 80, 92 and 104 columns and the 4 × 2 one at 40, for every avatar and tier
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows s5b_a3_`; `cargo test -p agentlemancer-ui --test immersive_sheet s5b_a3_`

  Scenario: S5b A4 (ADR-0053) — an overlay keeps the reads going
    Given an immersive list at 80, 92 and 187 columns that draws six agents
    When `I`, the Finder or the key map opens over it, and closes
    Then the drawn rows stay demanded, the `I` overlay's subject first, and a drawn row's first read under way when `I` opens completes without a restart or a second read
    And folded, scrolled-off, `.`-hidden and S-width rows and the plain mode stay undemanded under the overlay as without it
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_rows s5b_a4_`

  Scenario: S5b A5 (ADR-0053) — an honest gauge
    Then the efficiency instrument's cold window ends after the selected reading is in `I`, `I` has closed, and every agent row the cockpit's selection reaches — walked from the top edge to the bottom edge, an expanded Lineage ancestor and a row below the viewport included, each identified by the subject lines of its own `I` and never by its rendered line (55 Sessions of one title and one folder are 55 rows; a printed age is no move; no timer decides an edge) — shows a ledger in `I` that is no longer pending, checked again at the first look on the sweep back up, where the rows met must be the walk down reversed; a walk that misses a row (a climb that stops short, with or without a pending row) or a ledger that falls back to pending fails naming the row and its Session; a stand-in whose other first reads come after the overlay closes reads ~nothing in the still window, and without that settle they land in it
    And omp's and opencode's in-process windows run on one writable copy of their folders, a read-only WAL-mode estate included; the shares are judged against that copy's whole with the models file's size as the allowance; a model cache that cannot be read fails the measurement by name; each path's own limits and the instrument's controls still name each miss
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test ledger_efficiency`; `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test ledger_efficiency -- --ignored --test-threads=1 desk_comparison_instrument desk_comparison_settles`

  Scenario: S5b A6 — the gates
    Then `scripts/battery-test.sh` is green, the whole e2e battery is green under `AGENTLEMANCER_E2E_PRESENTATION=plain` and `=immersive` (the manual checks `live_protocol` and `desk_comparison` are compiled only with the `desk-checks` feature, so the battery leaves them out; J46–J50 included), clippy has zero warnings, and the living documents are true of the code after the last change
    And the oracle is green — Oracle: `scripts/battery-test.sh`; the two e2e runs, plain and immersive

  Scenario: L3.4 again (manual) — the honest gauge on a frozen estate
    Given a frozen three-harness estate (`claude/projects`, `omp` and `opencode/{data,config,cache}` in one folder), a release build of `main` as the baseline and the candidate's release build
    When L1.6's `desk_comparison` command runs with AGENTLEMANCER_E2E_DESK_ESTATE naming that folder, once under `AGENTLEMANCER_E2E_PRESENTATION=plain` and once under `=immersive`
    Then the still window starts after every drawn row's first read (S5b A5), the idle CPU is within +0.20 points of one core over the baseline (ADR-0054), and omp's reads are attributed per path on the frozen estate
    And Oracle: manual check on a real machine, not automated — it needs two release builds, a frozen estate and a real WezTerm

  # ---- Effects, the title screen, the footer, the mascot, quiet frames and a first read's progress (S6, ADR-0054)

  Scenario: S6 A1 (P6.1) — effects on real outcomes, independent of the world
    Given an immersive list with `[list] animation = "on"` and the UI's clock as data
    Then a Summon or Resurrect lasts 800 ms, a Slay or Bury 700 ms, a Needs you or Done 600 ms, in 100 ms steps, brightening for the first half and fading for the second, and nothing remains at its end
    And it paints every drawn copy of its Card — the attention copy and the agent row — and no other cell; a folded or scrolled-off Card draws none and none is replayed when it comes back
    And the newest effect of a Card replaces the older; an overlay, a resize, an unfocus or a Card no longer drawn cancels every effect **before the paint** (the settle runs on the layout about to be drawn, so the first resized or colliding buffer carries no effect), and a Bury's departure — which has no row — lives until its own deadline unless real content takes its rectangle or the surface is cancelled
    And cancelling clears a motion's **state**, never only its clock (ADR-0054, Rule C): the entry sweep's timestamp (the Card stays unread and bold), the refusal shake (its thread stopped, a queued beat requesting no draw), tips' wait, the bout and its speech, and the title's letters are each cleared by an overlay, a resize or a focus loss, and none starts or replays behind a closed gate — Oracle: `cargo test -p agentlemancer-ui --test immersive_animation r1_ r2_`
    And Needs you and Done fire only when a Card present at the previous install in a known state changes to Waiting or Done — never on the first install, for a late or backfilled arrival, a reappearance, an unchanged state or from Unknown
    And an effect is never started while the pane is unfocused or an overlay is open and is not replayed on return; today's shimmer, sweep and Busy glyph stop with them and while scrolled off; under `NO_COLOR` the shimmer and the entry sweep (a foreground colour only) hold no frame clock and an effect wakes at its start and its bold half's end only — its end draws what rest draws and is no wake (a Bury's departing glyph is the exception)
    And plain and `off` start no effect; a refused, failed, partial or unobserved action starts none, and a Summon (fresh, rotated, cast or a worktree landing), Resurrect or Slay starts one only when its typed outcome is a **clean** success (`SpawnArrival::clean` of `execute.rs`, beside its `Arrival` decision enum: a `Done` with no degradation notice; a delivered signal) later observed — an arrival carrying a fault or a degradation keeps its notices and animates nothing (the shell's inline tests)
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_animation p6_1_`; `cargo test -p agentlemancer --lib effect`

  Scenario: S6 A2 (P6.2) — quiet deadlines and truthful sayings
    Given an immersive list, focused, with room for the mascot
    Then a bout starts exactly 60 s after the last local input and at least 120 s after the last bout started, lasts 6 s, changes pose every 400 ms, blinks once in [3.2, 3.4) s and speaks only in [0.4, 5.4) s
    And `next_deadline` names each instant at which a drawn cell changes and nothing between or beyond them — the bout's first drawn change (400 ms in, never its start) to its last (never its end), the bubble's first edge before any bubble was drawn wherever one can be drawn (ascii skips poses that draw alike; `NO_COLOR` wakes only for the bubble's two edges); with animation off, in plain, under an overlay or unfocused there is none; one eligible tip schedules none
    And input ends a bout and passes through; focus loss suppresses and focus gain restarts the wait
    And the sayings rotate in their order without an adjacent repeat while another is true; one that stops being true is removed and not replaced
    And the party's spend is said only when every tracked Card's own cost is current and known — the tracked set, not only the Cards the list draws: a tracked Dead Card of a hidden project or a glob-hidden worktree is a member whose read is never asked for —, each Card once, `~` before an estimate, `<$0.01` for a positive amount below a cent, and never for an empty, incomplete, unknown, pending, stale, partial or overflowing party
    And the bubble is left out where it does not fit and the sprite never covers a row
    And the immersive title screen says `Waiting for the first observation` and an observation failure inertly; only `q`, `ctrl-c`, `?`, `esc` and the navigation keys pass while it is drawn, every other key says `Still reading Sessions` and changes nothing, the mouse is ignored and the shell queues no world effect; plain's startup is today's
    And the immersive footer stacks its clauses in this order — notice, progress (the sweep's clause and the flash of a creation, a removal or the offer's removal, which the shell raises with `UiState::report_progress`), armed guidance, flash — none hiding another, then today's keys as keycaps (the hint's and the sweep's, ascii `[key]`), then from 92 columns a tip line rotating every 15 s and reset by input; `off` freezes the first tip and stills the refusal shake; plain keeps one flash slot
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_animation p6_2_`; `cargo test -p agentlemancer-ui --test immersive_startup_footer`

  Scenario: S6 A3 (P6.3, J51) — real actions animate their own rows
    Given a private headless WezTerm with stub agents and a real agentlemancer at 92 columns, immersive
    When a real Summon (the list's and a worktree row's `s`), Resurrect, Slay and Bury are made and agents become Waiting and Done
    Then each outcome is observed in the world (a pane, a state, `state.json`) and the styled frames show the row brightening and returning to rest within one second; none animates at startup, and an outcome that lands while unfocused draws nothing and is not replayed
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test immersive_effects_journey -- --ignored --test-threads=1`

  Scenario: S6 A4 (P6.4, J52) — the held first gather and the idle mascot
    Given a private WezTerm whose `wezterm cli list` and `list-clients` calls are held at a gate for at most 1.6 s each — inside agentlemancer's own 2 s call deadline, never lengthened for the test
    Then the immersive title screen is drawn, quit, help and resize work, a world action says `Still reading Sessions` and nothing is queued; releasing the gate dismisses it at once, and the wrapper's log shows the call in progress at the release hearing it (`released`), none outliving the deadline
    And after a minute idle the mascot speaks the party's spend as `I` shows it, and tracking a Session whose cost is not yet known removes the sentence at once; input passes through; plain draws today's startup and no mascot
    And the oracle is green — Oracle: `AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --test immersive_idle_journey -- --ignored --test-threads=1`

  Scenario: S6 A7 (ADR-0054) — a first read's progress, never guessed
    Given a Card whose first read is under way with its reader's own `read` and `total`
    Then the row's HP block, the second line, the sheet and `I` read `reading 0%`, `reading 1%`, `reading 38%`, `reading 99%` and `reading 100%` at those shares of the file — never a heart, a bar cell or a health colour — and the vitals once the reading is held
    And plain says the same words wherever it shows the ledger's facts, in every tier, by text alone and with animation off
    And no total, a total that changed or another generation reads `reading` with no number
    And a refresh under a held reading shows today's vitals and never `reading`; a failed first read shows `?` / `$?` and its notice
    And folded, scrolled-off, `.`-hidden and plain non-selected Cards stay undemanded and show no progress
    And the lane sends at most one progress per chunk it reads, only for a first read, and reads nothing for it; the same numbers reach the real shell and the rendered `I` through the real lane (J46's `a7_` journeys), where a reader that moves between sources — a main file, then an ancestor of another total, or two sources of one size — says `reading` with no number from the switch
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test reading_progress`; `cargo test -p agentlemancer-core --test reading_progress`

  Scenario: S6 A8 — the Journal header's words are whole
    Given the immersive short side A at 105, 110, 115, 120 and 124 columns over a read pane
    Then `Journal`, `pane <id>` and `read <age> ago` are each drawn whole, wrapping by pieces, and no header line carries the truncation mark
    And the oracle is green — Oracle: `cargo test -p agentlemancer-ui --test immersive_sheet s6_a8_`

  Scenario: S6 A9 — the gauge and the gates
    Then the efficiency instrument's idle-CPU limit is +0.20 points (0.21 over is named, 0.20 within), the settle never takes `reading` for a settled ledger, and its draw accounting counts **each wake cause on its own with no capacity it did not observe**: ordinary draws per observed gather (a logging `wezterm` wrapper; the control's measured draws per gather, capacity one per ordinal or one pair, a short gather named), keys the test sent, one-shot deadlines (a bout's drawn changes, every tip turn) and a frame clock only where its task census saw it — and none in a cancellation window; it names a 10 Hz clock, a single leaked draw, a 1 Hz leak and **a recurring main-thread deadline beside one ordinary draw**, its census counts a sustained thread over the steady set as a frame clock (the refusal shake's included) and **requires** one where the list moves, the instrument is exercised against the built cockpit with a visible Waiting and Busy population (`s6_the_gauge_sees_the_built_cockpits_clock_and_ordinary_wakes`), and the run fails when its stimulus (the held first gather, the bout, the Bury, the tip's change) did not occur
    And `scripts/battery-test.sh` is green, the whole e2e battery is green under `AGENTLEMANCER_E2E_PRESENTATION=plain` and `=immersive` (the manual checks `live_protocol` and `desk_comparison` are compiled only with the `desk-checks` feature, so the battery leaves them out; J46–J52 included), clippy has zero warnings, and the living documents are true of the code after the last change
    And the oracle is green — Oracle: `cargo test -p agentlemancer-e2e --test ledger_efficiency`; `scripts/battery-test.sh`; the two e2e runs, plain and immersive

  Scenario: P6.5 (manual) — motion measured and reviewed by eye
    Given a frozen three-harness estate, both presentations, a release build of `main` as the baseline and the candidate's release build
    When L1.6's `desk_comparison` command runs, and `AGENTLEMANCER_E2E_BASELINE_BIN=… AGENTLEMANCER_E2E_CANDIDATE_BIN=… cargo test -p agentlemancer-e2e --features desk-checks --test ledger_efficiency -- --ignored --exact desk_comparison_motion --test-threads=1` runs
    Then they report every window ADR-0054 names with no still frames and the idle CPU within +0.20 points
    And a maintainer reviews the effects, the title screen, the keycap footer and the mascot by eye at 40, 92 and 187 columns and at a short height, in the ascii tier and under `NO_COLOR`
    And Oracle: manual check on a real machine, not automated — it needs two release builds, a real WezTerm and util-linux `script`

  Scenario: Closure — every L and P item and its proof
    Then each L and P item is proved where this file says:
      | item | proof |
      | L1.1 Claude arithmetic/ownership | A1 |
      | L1.2 Incremental correctness and reader errors | A2, A6 |
      | L1.3 Quality/state separation | A3 |
      | L1.4 Real consumer J46 | A5 |
      | L1.5 Native Claude Code: subagent attribution, append-only transcripts, turns, timing | A7, L1.5 (manual) |
      | L1.6 Baseline/calibration | A8, L1.6 (manual) |
      | L2.1 Values/dedup | S2 A1 |
      | L2.2 Mutable read-only store | S2 A2 |
      | L2.3 Windows/identity | S2 A3 |
      | L2.4 Real consumer J47 | S2 A4 |
      | L2.5 Native opencode: turns, window, timing | S2 A5, L2.5 (manual) |
      | L3.1 Native and missing facts | S3 A1 |
      | L3.2 Driver isolation and lane errors | S3 A2 |
      | L3.3 Real consumer J48 | S3 A5 |
      | L3.4 Efficiency: CPU, input latency and reads | S3 A6, S5b A5, L3.4 again (manual) |
      | L3.5 Native omp: append-only files, turns, window, timing | S3 A7, L3.5 (manual), S4 A6 |
      | P4.1 Single switch and customization | S4 A1 |
      | P4.2 Geometry/hits | S4 A2 |
      | P4.3 J49 and visual review | S4 A3 |
      | P4.4 Accessibility | S4 A4 |
      | P5.1 Information/layout | S5 A1, S5b A1, S5b A2, S5b A3 |
      | P5.2 Journal/actions | S5 A2, S6 A8 |
      | P5.3 J50 and visual review | S5 A3 |
      | P6.1 Effects/world independence | S6 A1 |
      | P6.2 Quiet deadlines and truthful selection | S6 A2 |
      | P6.3 Real actions J51 | S6 A3 |
      | P6.4 Idle/startup J52 | S6 A4 |
      | P6.5 Motion: efficiency and visual review | P6.5 (manual) |
      | P6.6 Complete landing | S6 A9 |
