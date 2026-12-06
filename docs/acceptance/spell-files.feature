Feature: Spells: the Spell file, its check, the step engine, the real input surface, panes, layout, prompts, shared escaping, digits, glyphs, the dynamic key map and the Spell bar
  A Spell can be a Spell file: a non-executable `<name>.toml` in the spells folder whose inputs are
  asked in a field and a picker under the Spellbook's list and whose ordered Steps (`run`, `worktree.add`,
  `summon`, `pane`) run one at a time, stop at the first that fails, and say what ran, failed, was skipped
  and was left behind. One checker serves a cast, `gentle spell check` and doctor. ADR-0057 and its
  amendments record the format; ADR-0058 records the Spell keys, the Glyphs and the Spell bar. The ids
  S1 to S4 group the scenarios by the stage of the work that added them: S1 the file, the check, the step
  engine and the text and choices inputs; S2 and S2b panes, layout, prompts and shared escaping; S3 digits
  and Glyphs; S4 the Spell bar. Each scenario names its oracle.

  Background:
    Given every hermetic test injects its own HOME, XDG dirs, PI_CODING_AGENT_DIR, data dir and config dir
    And every repository is a temp-dir git sandbox with no inherited git configuration
    And every e2e journey runs in a private headless WezTerm with a cleared environment and stand-in Harnesses
    And every witness a Step writes lives outside the spells folder

  Scenario: S1-A1 — a Spell file's fixed problems are found before any input, at their actual line
    Given Spell files with broken TOML, a duplicate key, an unknown field, kind or version, a bad or duplicate id, a forward, self, absent-input or absent-result reference, a pane used as text, a lone brace, an invalid fixed Harness or Harness choice, a `repo` that is not a repository, a `~` path and a wrong TOML type (a `pane` Step, a `summon` field and a single quote in a command are no longer findings: see S2-A1 and S2-A2)
    When `gentle spell check <file>` checks each
    Then each prints one line `<file>:<line>: <reason> — <remedy>` naming its actual source line (or `<file>: …` where no line exists) and exits 1, with nothing on stderr
    And every finding of a file is printed in line order
    And no command ran, git wrote nothing, and WezTerm and gh were never asked
    And a fixed `worktree.add` name that git does not take as a branch name (`git check-ref-format --branch`) or that leaves no folder name once slugged is found at its line, with a literal `repo` against that repository and without one against the Spell file's folder (the verdict does not depend on the repository); a name or Harness built from choices is judged for every combination (at most 64 per field) and the finding names the choice; a name made of a text Input is not asked about by `check` — Oracle: `crates/agentlemancer/tests/spell_cli.rs` (`s1_a1_a_literal_branch_name_is_checked_with_git_and_an_input_derived_one_is_not`, `s1_a1_intrinsic_value_rules_hold_for_every_filling_decidable_before_any_input` and the two `literal-branch-name-*` cases of `s1_a1_every_fixed_finding_names_its_file_and_actual_line_and_nothing_runs`)
    And a clean Spell file checks silently with exit 0
    And `gentle spell check` without a file checks the spells folder in path order, an absent folder silently with exit 0
    And `gentle spell` takes no flags: a flag, a missing or unknown verb is a usage error with exit 2
    And doctor shows a clean Spell file as `Spell: <file> (<name>) — castable, <N> steps, takes <M> inputs` (plain `script: … — ready to send, … asks for …`) and a broken one as `— not castable: <K> problem(s)` with the same finding lines below, executable rows unchanged, nothing executed
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_cli.rs` (`s1_a1_a_clean_spell_file_checks_silently_and_runs_nothing`, `s1_a1_every_fixed_finding_names_its_file_and_actual_line_and_nothing_runs`, `s1_a1_every_finding_of_a_file_is_listed_in_line_order`, `s1_check_without_a_file_scans_the_spells_folder_in_path_order`, `s1_spell_takes_no_flags_and_a_missing_verb_is_a_usage_error`, `s1_a1_doctor_shows_spell_files_from_the_shared_checker_and_executables_unchanged`, `s1_a1_doctor_speaks_the_plain_presentation`); J59 `crates/agentlemancer-e2e/tests/spell_inputs_journey.rs` (`j59_fixed_answered_and_produced_values_are_checked_where_they_are_known`, the cast's own refusal before any input)

  Scenario: S1 deliverable 5 — `gentle spell new` writes a passive reference and never overwrites
    Given no spells folder
    When `gentle spell new deploy` runs
    Then the folder is created, `deploy.toml` holds only comments and blank lines, is not executable, and its path is the whole stdout
    And a second `gentle spell new deploy` exits 1 with `already exists — nothing was written` and changes no byte
    And `gentle spell check` on the untouched reference says `version is missing`
    And the reference's example, uncommented, checks clean
    And a name that is not a safe literal basename is a usage error with nothing written
    And `gentle spell check` over a folder holding a directory, a directory link and a FIFO each named `x.toml` skips the directory, refuses the link and the FIFO as not regular files, and reads no FIFO
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_cli.rs` (`s1_new_writes_a_passive_reference_exclusively_and_never_overwrites`, `s1_new_reference_example_is_a_spell_file_that_checks_clean`, `s1_new_refuses_an_unsafe_name_and_writes_nothing`, `s1_check_scan_skips_a_directory_and_refuses_other_non_regular_toml_names`)

  Scenario: S1-A2 — values are data, never code; Results come only from the result file
    Given a Spell file whose text Answer and chosen value hold spaces, a single quote, `$`, `;`, a newline, ESC and an injected command
    When it is cast and its first `run` writes `branch=`, an empty value and a value holding `=` to `$AGENTLEMANCER_OUTPUT` while printing command-shaped lines on stdout
    Then the command receives each Answer byte for byte as `AGENTLEMANCER_INPUT_<ID>` and never `AGENTLEMANCER_INPUT`, and the injected markers stay absent
    And the next Step's typed `name` receives the result file's branch, never the stdout's, and the worktree is created for it
    And the last command receives the published Results as `AGENTLEMANCER_STEP_<ID>_<RESULT>`, the empty one set empty
    And the result file is removed after its Step, and no pane opens from a stdout line
    And a result file with an undeclared key, a duplicate key, a line that is not key=value, more than 65536 bytes, replaced by a symlink, deleted or made unreadable fails its Step, publishes nothing, and no later Step runs
    And the oracle is green — Oracle: J57 `crates/agentlemancer-e2e/tests/spell_steps_journey.rs` (`j57_values_reach_the_command_as_environment_and_results_as_typed_fields`, `j57_a_malformed_result_file_never_advances`); the shared helper's hermeticity: `fifo_helper_runs_in_a_sealed_environment`

  Scenario: S1-A3 — Steps run in order, one Spell at a time, and the account is kept
    Given a Spell file of three `run` Steps whose second is held on a FIFO
    When it is cast
    Then the first Step's witness exists, the footer reads `· step 2/3: run`, and the cockpit answers `?`, list keys and a new gather while it is held
    And a second cast, executable or Spell file, is refused naming the running Spell
    When `esc` is pressed on the bare sidebar
    Then the held command's group is gone, the third Step's witness is absent, and the footer says it stopped at step 2/3
    And the transcript ends with `ran: 1 run`, `stopped: 2 run`, `skipped: 3 run` and `left behind: nothing`
    And a Spell file whose second Step exits 3 reads `failed: 2 run — exited with status 3` and skips the third
    And a Spell file whose second `run` cannot start (its working folder is absent) fails Step 2 with the OS's words, `ran: 1 run`, `skipped: 3 run`, and the slot is free at settlement
    And after settlement the next cast runs
    And a `run` Step's own start — the entropy, the private result directory and file and `Command::spawn` — is done by a run-start worker, never on the UI or tick thread; `esc` or `ctrl+c` during that start still stops the Step with nothing running afterwards and no child left unowned — Oracle: `crates/agentlemancer/src/spell_steps.rs` (`esc_during_a_held_start_sets_its_cancel_and_a_child_handed_over_late_is_cancelled`, `ctrl_c_during_a_held_start_joins_the_worker_and_ends_the_child_it_handed_over_late`, `a_stale_run_started_has_its_child_cancelled_and_changes_nothing`, `a_start_worker_that_ends_without_an_answer_frees_the_reservation`); no journey can hold a start that takes microseconds
    And the oracle is green — Oracle: J57 `crates/agentlemancer-e2e/tests/spell_steps_journey.rs` (`j57_a_held_run_keeps_the_cockpit_answering_and_esc_stops_it_with_the_account`, `j57_a_run_that_cannot_start_fails_its_step_and_frees_the_slot`)

  Scenario: S1-A3 — a held check keeps the keys, and a cancelled check keeps the slot until it answers
    Given a Spell file whose check holds a git call on a FIFO
    When it is cast and `esc` is pressed while it is held
    Then the key was answered at once, the cast reads `was not cast`, and any cast — Spell file or executable — says it is still being checked and runs nothing
    When the file is edited and the check released
    Then the late answer of the old definition opens nothing and a recast reads the new file
    And while its Input is on screen the field takes `S`, `q` and `?` as text and `esc` frees the slot
    And the release of the held call is a bounded, witnessed hand-over: it fails, naming the FIFO, when no reader arrives or the reader has departed, and never blocks — Oracle: `crates/agentlemancer-e2e/tests/spell_steps_journey.rs` (`release_hands_one_line_to_a_waiting_reader`, `release_without_a_reader_fails_at_its_deadline_naming_the_missing_reader`, `release_to_a_departed_reader_fails_naming_the_departure`)
    And the oracle is green — Oracle: J59 `crates/agentlemancer-e2e/tests/spell_inputs_journey.rs` (`j59_a_held_check_answers_keys_cancels_and_holds_the_slot_until_it_settles`)

  Scenario: S1-A3 — initiation runs no git: a selected Card's repository is never read on the input path
    Given a Card selected under a worktree, the Spellbook open on a Spell file with an Input, and every git call that names that worktree held
    When `enter` is pressed on the Spell file
    Then the field appears and `esc` is answered inside 1.5 s, and nothing ran
    And the oracle is green — Oracle: J59 `crates/agentlemancer-e2e/tests/spell_inputs_journey.rs` (`j59_initiation_runs_no_git_on_the_input_path_with_a_selected_card`)

  Scenario: S1-A4 — `worktree.add` reads names as `n` does, from the frozen project or an explicit repo
    Given the repository `repo` with a local branch, a branch only on `origin` as last fetched, a branch on two remotes, an occupied target folder and a plain-folder project beside it
    When a Spell file's `worktree.add` is cast from the project's header, a worktree row and an agent row
    Then a local branch is checked out unmoved, the one remote's branch is created tracking it, and an unknown name becomes a new branch at the base, each with its worktree, and its `path`, `branch` and `short` published
    And the field names the frozen project and worktree
    And a name on two remotes and an occupied target, as Step 1, are refused before any effect — `did not start: step 1/2 (worktree.add) was refused` — with nothing created, the later Step never run, and the previous cast's footer outcome and retained transcript unchanged; the same refusal as a later Step, after an earlier Step's effect, is a failed Step 2 (`failed before it started`) with the history replaced
    And from the plain folder's row a Spell without `repo` is refused before any input, and one with an explicit `repo` creates its worktree
    And no git command agentlemancer ran fetched, pulled, cloned or pushed, and gh was never asked
    And a creation whose hook fails is a failed Step whose worktree is named left behind, its setup possibly incomplete, and the later `summon` opens no pane
    And a write git refuses leaves nothing behind, a write that leaves a folder git does not list names that folder, and a worktree a later Step removed is said gone — each read at settlement, never remembered
    And the oracle is green — Oracle: J58 `crates/agentlemancer-e2e/tests/spell_worktree_journey.rs` (`j58_l15_cases_from_every_row_kind_and_an_explicit_repo`, `j58_a_failing_hook_leaves_the_worktree_said_and_no_summon`, `j58_what_the_world_holds_is_observed_at_settlement`)

  Scenario: S1-A5 — fixed, answered and produced values are checked where they are known
    Given a Spell file whose Harness choices include a value that is no Harness
    When it is cast
    Then it is refused with that choice's line before any input is asked
    Given a Spell file whose text Answer becomes the `summon` Harness, after a marker `run`
    When it is answered `bogus`
    Then it is refused with these answers and the marker Step never ran
    Given a Spell file whose first `run` publishes `agent=bogus` for a later `summon`
    When it is cast
    Then Step 1 ran, Step 2 failed before it started with the complete located finding `<file>:<line>: <reason> — <remedy>` at the Harness field's line and the words that the value came from an earlier step and was checked only now, Step 3 was skipped, and no pane opened
    Given a Spell file whose Input is on screen
    When the file is rewritten and the last Answer given
    Then the cast is refused as changed while being answered, nothing of either definition ran, and a recast reads the new file
    Given a Spell file with a fixed invalid `worktree.add` branch name and an Input
    When it is cast
    Then it is refused with the name's line before any input is asked, and nothing is created
    Given a Spell file whose `worktree.add` name is made of a text Answer
    When it is answered `bad..name`
    Then it is refused with these answers by the same rule and the same words, at the name's line, and nothing is created
    Given a Spell file whose `worktree.add` name is a choice `+` of an Input (git takes `+` as a branch name, but it leaves no folder name once slugged), or a `summon` Harness is `{input.h}p` over the choices `om` and `vi`, or a `run` `cwd` is a choice beginning `~`
    When it is cast
    Then it is refused before any question is drawn, at the field's line, naming the choice (`(choice 2 of input h)`), and nothing is created or run
    Given a Spell file whose `run` marker Step is followed by a `worktree.add` whose name is a text Answer
    When it is answered `+`
    Then it is refused with these answers (`leaves no folder name once slugged`, at the name's line) before the marker Step, and nothing is created
    And the oracle is green — Oracle: J59 `crates/agentlemancer-e2e/tests/spell_inputs_journey.rs` (`j59_fixed_answered_and_produced_values_are_checked_where_they_are_known`, `j59_the_gates_refuse_what_no_step_can_consume_before_any_effect`, `j59_a_definition_edited_while_answering_refuses_before_any_effect`); `crates/agentlemancer/tests/spell_cli.rs` (`s1_a1_every_fixed_finding_names_its_file_and_actual_line_and_nothing_runs`, `s1_a1_intrinsic_value_rules_hold_for_every_filling_decidable_before_any_input`, the fixed Harness cases)

  Scenario: S1-A6 — a Spell's creation is stoppable and holds the creation exclusions until it settles
    Given a Spell file whose `worktree.add` runs a `post-checkout` hook held on a FIFO
    When it is cast and the hook is held
    Then `n`'s `enter` says a worktree is being created, `R` refuses naming the creation in its footer, `P` refuses in its footer with the notices (`!`) detail naming the creation, `d` refuses naming the worktree being created and opens no dialog, and `q` is refused naming the Spell — no bare `esc` is sent before every gate was observed, because with a Spell running it would stop the creation
    When `esc` is pressed on the bare sidebar
    Then the hook's process group is gone, the footer says it stopped at step 1/2, the transcript says `git was stopped by esc` with what the read-back found, and the later Step never ran
    And after the settlement `d` opens its dialog again
    And ADR-0020's offer is not armed while the Spell creates, and a selection moved to another project meanwhile changes nothing: the worktree lands in the project the cast began in
    And `ctrl+c` while the hook is held stops git's group and no later Step runs
    And the ordinary `n` creation still outlives its caller
    And the oracle is green — Oracle: J58 `crates/agentlemancer-e2e/tests/spell_worktree_journey.rs` (`j58_a_held_creation_holds_the_exclusions_and_esc_stops_it`, `j58_the_offer_is_refused_and_the_context_is_frozen_while_a_spell_creates`, `j58_quit_while_the_creation_is_held_stops_git_and_runs_nothing_later`); `crates/agentlemancer-system/tests/creation_outlives_its_caller.rs`; the cache settlement and `d`'s Yes gate: `crates/agentlemancer/src/spell_steps.rs` (`a_creation_that_wrote_asks_the_shell_to_invalidate_before_the_next_step_starts`, `the_creation_exclusion_is_held_until_the_thread_has_settled_and_is_then_lifted`) and `crates/agentlemancer/src/run/archive_undo_tests.rs` (`d_ask_and_yes_refuse_while_a_spell_creation_runs_and_not_after_it_settled`, `esc_on_a_running_spell_creation_keeps_the_destructive_gates_closed_until_it_settles`)

  Scenario: S1-A7 — executable Spells are unchanged
    Given today's executable Spells, their input header, their environment and their transcript
    Then executable-first discovery, symlink and raw-path identity, the eight-name cleanup and operational overrides, the header bounds, null stdin, nonce diagnostics, cancel, shutdown, reap and drain, the transcript caps and no-child retention behave as before
    And the oracle is green — Oracle: `crates/agentlemancer-core/tests/spell_contract.rs`, `crates/agentlemancer-system/tests/spell_contract.rs`, `crates/agentlemancer-ui/tests/spellbook_contract.rs`, `crates/agentlemancer/tests/spell_input_doctor.rs`, `scripts/e2e-local.sh spells` and `scripts/e2e-local.sh spell_input_journey`, all unchanged

  Scenario: S1-A8 — several inputs in the real field and picker
    Given a Spell file asking a text, a choices and a text Input
    When it is cast from the Spellbook
    Then the first field is under the retained list, labelled `Name (1 of 3)`, and names the frozen project
    And `esc` at the first field, at the picker and at the last field casts nothing and returns to the list with `was not cast` (plain `was not sent`)
    And an empty Answer is refused in place, and a long multibyte Answer scrolls the one-line field to its end
    And the picker starts on its first value with its exact value shown, does not accept on a clamped `k` or a digit, and `j` moves it
    And `backspace` in the last field never returns to an earlier Input
    And the full cast's command receives the raw Answers and the chosen Harness's stand-in lands
    And a hostile label and choice are drawn without a raw ESC while the command receives the raw bytes, and no pane is retitled
    And two choices that differ only beyond the visible prefix are told apart in the value block, a value longer than four rows is a window moved by `pgdn` and `pgup` with its row range named, and the whole raw value reaches the command, at 92 and at 40 columns
    And the oracle is green — Oracle: J59 `crates/agentlemancer-e2e/tests/spell_inputs_journey.rs` (`j59_several_inputs_text_and_choices_esc_at_every_stage`, `j59_long_choice_values_are_inspected_whole_at_40_and_92_columns`)

  Scenario: S1 smoke — `S`, answers, a real worktree, a held run and a live agent
    Given the repository `repo` selected on its header and a Spell file asking a branch name and an agent
    When it is cast from `S` and answered
    Then the worktree exists while the build Step is held and the selection still moves
    And once released the chosen stand-in lands in a new tab titled `ψ smoke` in the worktree
    And the footer says the Spell finished and the transcript reads `ran: 1 worktree.add wt`, `ran: 2 run`, `ran: 3 summon` with the build's output
    And the oracle is green — Oracle: J60 `crates/agentlemancer-e2e/tests/spell_smoke_journey.rs` (`j60_s_answers_a_worktree_a_held_run_and_a_live_agent`)

  # ── S2: panes, layout, prompts, shared escaping and the complete reference (ADR-0057's and ADR-0010's 2026-11-12
  # amendments). Checked by hand on a real machine with a real Claude Code, opencode and omp, not automated: worked
  # examples (a) and (b) and each Harness's prompt form (S2-A3, S2-A4, S2-A5: the prompt arrives as the agent's literal
  # first message, and a Claude Code prompt's leading `/` runs a user skill), and that the cockpit reads each agent
  # started with a prompt correctly (S2-A8). The two S2-A8 scenarios below fix what that check found.

  Scenario: S2-A1 — an apostrophe no longer refuses any spawn; NUL and relative paths still do
    Given `[programs] claude` naming an absolute path inside a folder `o'brien`
    When agentlemancer starts, a Dead Card is Resurrected and Summon lands from a worktree row
    Then the configuration is accepted and the stand-in records its own path with the apostrophe as argv[0], for the Resurrect and for the Summon
    And a relative `[programs]` path and one holding NUL are refused at startup with "an absolute path to the harness, with no NUL character in it"
    And `gentle spell check` passes a `run` or `pane` command holding `'` and still finds a NUL in one
    And an executable Spell whose file name holds `'` casts and runs, and a `run` command holding `'`, spaces, `$`, `;`, backticks, a backslash and a newline reaches zsh literally while an injected marker never appears
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spawn_quoting.rs` (`s2_a1_a_programs_path_holding_an_apostrophe_is_accepted`, `s2_a1_a_relative_or_nul_programs_path_is_still_refused`, `s2_a1_a_command_holding_an_apostrophe_checks_clean_and_a_nul_does_not`); `crates/agentlemancer-system/tests/spell_contract.rs` (`s2_a1_an_executable_spell_whose_path_holds_an_apostrophe_runs`); J61 `crates/agentlemancer-e2e/tests/spawn_quoting_journey.rs` (`j61_resurrect_execs_a_configured_path_holding_an_apostrophe`, `j61_summon_from_a_worktree_row_execs_a_configured_path_holding_an_apostrophe`, `j61_run_commands_and_an_executable_path_holding_apostrophes_reach_zsh_literally`)

  Scenario: S2-A2 — layout: tabs, windows and splits beside an earlier Step's pane
    Given Spell files whose `pane` and `summon` Steps open tabs, windows and splits with every direction and a percent
    When they are cast from `S` in a private mux
    Then each split's newcomer sits right of, below, left of or above its anchor, in the anchor's tab, with the percent's share of the anchor's cells (±1) and half without one
    And each pane runs in its `cwd`; a new tab is titled `ψ <short>` in a worktree, else with the Spell's name, and `title` replaces either; a split keeps its tab's title
    And a split whose anchor pane vanished before it is refused before any effect, starts no pane and moves none
    And a title WezTerm refuses fails the Step naming the pane that did arrive, left behind
    And the field's context line from a plain folder reads `Crypt: proj` (plain `project: proj`)
    And `gentle spell check` finds every invalid layout (`at`, `direction`, `percent` outside 10–90, a split field without a split, a `title` on a split, an anchor that is missing, later or not a pane, `then`, `focus = false`) at its line and passes a complete one
    And every layout spawn is preceded by a fresh listing of WezTerm's panes: a tab or window spawn whose answer was lost after the pane arrived is told from the panes already there (the arrival is named and left behind), a lost answer with an unreadable read-back is said unknown, and an unreadable listing refuses the Step before anything is asked of WezTerm
    And the oracle is green — Oracle: J62 `crates/agentlemancer-e2e/tests/spell_layout_journey.rs` (`j62_each_direction_and_percent_places_the_newcomer_beside_its_anchor`, `j62_tabs_and_windows_take_their_cwd_and_title`, `j62_a_vanished_anchor_refuses_and_displaces_no_pane`, `j62_a_refused_title_reports_the_actual_arrival`, `j62_a_spawn_answer_lost_after_the_arrival_is_attributed_from_the_baseline`, `j62_a_lost_answer_with_an_unreadable_readback_is_said_unknown`, `j62_an_unreadable_baseline_refuses_every_layout_spawn_before_the_effect`); `crates/agentlemancer/tests/spell_layout_check.rs` (`s2_every_layout_finding_names_its_line_and_nothing_runs`, `s2_a_complete_layout_spell_checks_clean`)

  Scenario: S2-A3 — worked (a): a branch, its agent left, its build right, the agent focused
    Given worked example (a) extracted from `gentle spell new` and a `make` that is held
    When it is cast from the project's row with the branch name typed in the field
    Then the worktree exists on that branch, the stand-in agent runs in a new tab titled `ψ <short>` on the left and the build runs in the worktree on the right
    And the Spell finishes while the build is still held, the agent's pane is its tab's active pane and the build's is not
    And once the build ends its pane is still there and answers a typed command as an interactive shell
    And the oracle is green — Oracle: J63 `crates/agentlemancer-e2e/tests/spell_worked_a_journey.rs` (`j63_worked_a_from_the_reference_branch_agent_left_build_right_agent_focused`)

  Scenario: S2-A4 — worked (b): a user script looks up and fetches, the agent starts with its prompt, Helix on the right
    Given worked example (b) extracted from `gentle spell new`, the user's own `~/bin/pr-branch` that fetches a fixture remote and writes `branch=`, and stand-ins for the agent and `hx`
    When it is cast with a PR number typed in the field
    Then the worktree checks out the fetched remote-tracking branch, agentlemancer's own git calls hold no fetch, the agent's stand-in receives the prompt as one argument, Helix's stand-in runs on the right in the worktree and the agent is focused
    And a prompt holding `'`, `$`, `;` and spaces reaches the stand-in as one argument byte for byte
    And a lookup that fails, writes nothing or writes an invalid branch stops before any worktree, each said in the transcript
    And the oracle is green — Oracle: J64 `crates/agentlemancer-e2e/tests/spell_worked_b_journey.rs` (`j64_worked_b_from_the_reference_lookup_remote_branch_prompt_and_helix`, `j64_the_recorder_receives_one_prompt_byte_for_byte`, `j64_a_failed_absent_or_invalid_lookup_stops_before_the_worktree`)

  Scenario: S2-A5 — each Harness's adapter builds its own prompt form; no prompt changes nothing
    Given each Harness chosen through `choices`
    When a `summon` with a prompt and one without are cast
    Then claude's stand-in receives `[--, <prompt>]`, opencode's `[--prompt=<prompt>]` (one argument), omp's `[--, <prompt>]`, and a `summon` without a prompt receives no argument, as Summon does today
    And a prompt with a leading `-`, flag-shaped prose, an `@path`, a newline, or `'`, `$`, `;` and backticks reaches each stand-in as one literal argument
    And the oracle is green — Oracle: J64 (`j64_each_harness_takes_its_prompt_form_and_no_prompt_is_unchanged`, `j64_a_leading_dash_flag_shaped_or_at_prompt_reaches_each_harness_literally`)

  Scenario: S2-A5 — a prompt a Harness cannot start with literally is refused before any effect
    Given a Claude Code `summon` whose whole prompt is one of Claude Code's command names, and an opencode `summon` whose prompt starts with `/`
    When the Spell is checked, or cast with the prompt typed, or cast with the prompt produced by an earlier Step
    Then it is a located Finding at the prompt's line — at the fixed gate for a literal or choice-fed prompt, at the answered gate for an Input-fed one, at the consumer for a produced one — and an earlier Step's marker has not run, except at the consumer, which says what ran
    And `update please`, `mcp list`, a leading `-`, an `@path`, claude's and omp's leading `/` and every omp prompt are not refused
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_layout_check.rs` (`s2_a5_a_prompt_a_harness_cannot_start_with_is_a_finding_at_the_fixed_gate`) and J64 (`j64_a_prompt_a_harness_cannot_start_with_is_refused_at_every_gate_before_any_effect`)

  Scenario: S2-A6 — the pane's aftermath: a kept shell, `then = "close"`, the Handoff and the Final focus
    Given `pane` Steps whose commands exit 0, exit 3, call `exit`, `exec` another program and name a missing program
    When the Spell is cast
    Then every pane stays open and answers a typed command as an interactive shell, and the Spell's outcome does not depend on those exits
    And a `then = "close"` pane is gone once its command ended, and a pane whose command is held lets the Spell finish
    And the pane's command reads the Spell's answers in its environment
    And the Final focus goes to the last `focus = true`, else the last agent, else the last pane, and is said in the transcript
    And when the listing cannot be read the focus is said unknown, and a target in another window is said "asked" or "cannot raise", never "raised"; once the request is written, two consecutive fresh `list-clients` readings naming the pane are said as the client reporting the pane focused (ADR-0025's and ADR-0038's 2026-11-13 amendments; see the S4 scenarios on `list-clients` below)
    And a refused `activate-pane` is said "not focused" with WezTerm's refusal and the observed state, even when the new pane is locally active, and the arrivals stay; the Final focus is one `activate-pane` and no `activate-tab`, and it is focused only when the listing shows the pane its tab's active pane in every readable read-back and no client rules it out; a client that names another pane of the target's window only in a leading run of read-backs and then agrees is caught up (ADR-0057's 2026-11-13 and 2026-11-15 amendments; see the S4 scenario on one `activate-pane` below and keystroke-focus-motion.feature)
    And no Step activates or raises anything before the last Step has ended (a `summon` without `at` included), the Final focus being the one activation
    And a Spell that failed or was stopped applies no focus but reports, for each pane it opened, whether it is its tab's active pane, or that this is unknown
    And agentlemancer runs no WezTerm command but listing, spawning, splitting, titling and activating
    And the oracle is green — Oracle: J65 `crates/agentlemancer-e2e/tests/spell_pane_aftermath_journey.rs` (`j65_the_pane_stays_a_shell_after_every_kind_of_command_end`, `j65_then_close_ends_the_pane_and_a_held_command_holds_nothing`, `j65_final_focus_follows_the_claim_then_the_agent_then_the_pane` — three panes in one tab per Spell —, `j65_an_unreadable_listing_and_another_window_are_said_never_claimed`, `j65_no_step_activates_or_raises_before_the_last_step_ends`, `j65_a_failed_spell_reports_the_observed_focus_and_arrivals_and_applies_none`, `j65_a_refused_activation_is_never_focused_even_when_the_pane_is_locally_active`)

  Scenario: S2-A7 — `gentle spell new` writes the complete passive reference
    Given a fresh spells folder
    When `gentle spell new ref` runs, again, and twice at once for another name
    Then every line is a comment, every field, kind, placeholder, layout and focus rule is named, a glyph and emoji palette is given and marked not drawn by this version, a pane's output is said to stay in its pane, and the untouched file is not yet a Spell
    And worked examples (a) and (b) extract to Spell files that check clean
    And the `prompt` comment says what reaches the agent as typed — a leading `/` runs a Claude Code slash command or skill, an `@path` attaches that file, omp takes both as plain text — and which prompts `check` refuses
    And of two racing `new` one writes and one refuses, and the file's bytes never change afterwards
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_reference.rs` (`s2_a7_the_reference_names_every_field_kind_and_placeholder_and_is_passive`, `s2_a7_both_examples_extract_and_check_clean`, `s2_a7_racing_new_writes_one_file_and_never_changes_it`); J63 and J64 cast the extracted examples

  Scenario: S2-A8 — a Summon prompt's words are never a flag, a marker or a Session id
    Given an omp whose argv is `omp -- <p>` with `<p>` holding `--print`, `-p`, `--mode`, `--mode=rpc` or `--no-session`, leading or mid-sentence, behind a bare name, an absolute, a spaced and a runtime-fronted launcher
    And an opencode whose argv is `opencode --prompt=explain --session <a Dead Session's id> please` and an omp whose argv is `omp -- explain --resume <a Dead Session's id> please`
    When the observer reads them
    Then the omp is an interactive omp in its pane (it has a Card; `gentle raise` says it "has not named its Session", never "no agent process") and a prompt that is an omp subcommand's name is no subcommand
    And the Dead Session's Card stays Dead, `gentle doctor` reads it Dead and `gentle raise` refuses writing nothing
    And the same markers before the `--`, a broker, a helper, `omp --mode rpc` and `omp git` are still not Sessions, and `opencode --session <id>` or `omp --resume <id>` before the boundary still names its Session even when a prompt follows it
    And a `--` or `--prompt=` word before the Harness's executable (a runtime's option, a spaced install path) ends no options: `/tmp/install --prompt=directory /opencode --session <id>` still names its Session
    And a hand-launched two-word `opencode --prompt <p>` has no boundary word, and a real opencode option after the prompt word is not read (the known limit of ADR-0057's 2026-11-12 amendment)
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/recognition_end_of_options.rs`, `crates/agentlemancer-agents/tests/end_of_options.rs`, J66 `crates/agentlemancer-e2e/tests/end_of_options_journey.rs` (`j66_an_omp_prompt_holding_a_marker_word_is_still_an_omp_in_its_pane`, `j66_an_opencode_prompt_naming_a_session_revives_no_card_and_a_real_resume_still_names_it`, `j66_an_omp_prompt_naming_a_session_revives_no_card_and_a_real_resume_still_names_it`)

  Scenario: S2-A8 — a Claude Code permission dialog dismissed with the bare interrupt record leaves Waiting like the other refusal
    Given Claude Code 2.1.312's transcript ending a denied dialog with the user text `[Request interrupted by user]` and `turn_duration`, its status file `idle`, and no Stop hook
    When the cockpit reads the Waiting Card
    Then it reads Idle with the reason `refused` (never Done), by the same gates and freshness as the `for tool use` ending
    And a queued subagent dialog (status file still `waiting`), an older stamp, a Dead Session and every non-Claude Card are unchanged, and a prompt quoting either marker text is no refusal
    And the oracle is green — Oracle: `crates/agentlemancer-agents/tests/claude_code.rs` (`the_measured_bare_interrupt_ending_yields_one_refusal_signal_stamped_by_its_record`, `a_bare_interrupt_after_the_rejected_tool_result_is_a_refusal_like_the_for_tool_use_one`, `a_bare_interrupt_in_any_other_shape_is_no_refusal`, `a_prompt_quoting_the_bare_interrupt_marker_is_no_refusal`), J20 `crates/agentlemancer-e2e/tests/claude_title_journey.rs` (`j20_a_dialog_ended_by_the_bare_interrupt_record_reads_idle_refused_like_the_for_tool_use_one`)

  # ── S2b: the kept pane survives a Ctrl-C (ADR-0057's 2026-11-12 amendment "the Kept shell survives a Ctrl-C",
  # ADR-0010's amendment), and a cross-window Final focus writes its focus request (ADR-0038's and ADR-0057's 2026-11-13
  # amendments). That a kept pane survives a Ctrl-C is also checked by hand in a real GUI WezTerm; that check is not automated.

  Scenario: S2b — a Ctrl-C while a kept pane's command runs leaves the interactive login shell holding the pane
    Given a Spell whose kept `pane` Step and whose `then = "close"` `pane` Step each run a command that is still running, after a login startup that has ended
    When one Ctrl-C reaches each pane
    Then the kept pane is still listed, the one process on its terminal is `/bin/zsh -l -i` with the pane's own pid, and a typed command runs there as a login and interactive shell
    And the `then = "close"` pane is gone
    And `wezterm cli` was asked to run the kept pane as exactly `/bin/zsh`, `-l`, `-i`, `-c`, `{ '/bin/zsh' '-c' '<command>' } always { exec '/bin/zsh' '-l' '-i' }` and the closing pane as exactly `/bin/zsh`, `-l`, `-i`, `-c`, `exec '/bin/zsh' '-c' '<command>'`, `<command>` single-quoted with each `'` written `'\''`
    And the reference's `then` comment says "A Ctrl-C while your login shell is still starting ends the pane before its command runs."
    And the oracle is green — Oracle: J65 `crates/agentlemancer-e2e/tests/spell_pane_aftermath_journey.rs` (`j65_a_ctrl_c_in_a_kept_panes_command_leaves_its_login_shell_and_then_close_still_ends`; red against the earlier form `…; exec '/bin/zsh' '-l' '-i'`, which lost the kept pane), `crates/agentlemancer/tests/spell_reference.rs` (`s2b_op13_the_then_comment_states_that_a_ctrl_c_in_the_login_startup_ends_the_pane`)

  Scenario: S2b — a cross-window Final focus writes one focus request naming its arrival even while the client still shows the cockpit's window; the transcript says only what the client reports
    Given the WezTerm bridge installed and the cockpit's terminal recorded byte for byte, and a recording `wezterm` standing in for `list-clients` with a scripted answer that names the cockpit's own pane during the Final focus's read-back
    And a Spell whose Final focus is its one agent in a new window, and a Spell whose Final focus is its claimed agent between an earlier agent and a newer pane, each in a window of its own
    When each Spell finishes
    Then the cockpit has written exactly one focus request per Spell to its own terminal, the bridge's escape naming that Spell's Final focus — never the cockpit's pane, an earlier arrival or the newest one — and the transcript says "asked"
    And one reading naming the target, two readings naming another pane, and a focus record in the retired feed never make it say that the client reports the pane focused, and two consecutive fresh readings naming the target make it say `focus: WezTerm's client reports pane <n> focused — whether its window was raised is not observed`, writing no further request
    And no transcript, footer or flash says a window was raised
    And with no report inside 4 000 ms the transcript says `focus: WezTerm's client did not report pane <n> focused — agentlemancer cannot raise a window itself`
    And the oracle is green — Oracle: J78 `crates/agentlemancer-e2e/tests/raise_confirmation_journey.rs` (`j78_a_spells_cross_window_final_focus_asks_for_the_raise_and_reports_only_what_the_client_shows`, `j78_with_no_client_at_all_the_deadline_says_no_client_report`)

  # ── S3: digits, Glyphs, collisions, freshness and the dynamic help (ADR-0058; ADR-0057's 2026-11-12 amendment on
  # metadata and the glyph).

  Scenario: S3-A1 — an unmodified digit casts its Spell from the main screen and the Spellbook, and nowhere else
    Given Spell files claiming the keys 1 and 2, each `run` Step touching its own witness outside the spells folder
    When `1` is pressed on the main screen and `2` in the Spellbook's list
    Then each witness exists, the main screen's cast opened no Spellbook, and each footer line begins with the Spell's Glyph slot
    And `0` says "0 casts nothing — a Spell's key is 1-9", an unclaimed `4` says "no Spell has key 4", alt+1 says "alt+1 casts nothing — press 1 alone to cast the Spell with key 1", and no witness appears
    And a digit while a Spell runs is refused naming it: "Spell '<name>' is already running"
    And a digit typed into the Finder's query, the worktree name field, the forced-deletion name field, a Spell's answer field or an executable's header field is text and casts nothing; the title screen, Help, sweep and prune handle a digit as they did
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_keys.rs` (`s3_a1_*`, the forced-deletion field among them), J67 `crates/agentlemancer-e2e/tests/spell_keys_journey.rs` (`j67_a_digit_casts_from_the_main_screen_and_from_the_spellbook`, `j67_zero_unbound_and_modified_digits_cast_nothing_and_say_so`, `j67_a_digit_during_a_run_names_the_running_spell`, `j67_digits_typed_into_fields_are_text_never_a_cast`)

  Scenario: S3-A2 — a key claimed twice refuses both; every press reads the folder afresh
    Given `a.toml` and `b.toml` both claiming key 3
    When 3 is pressed, and `enter` is pressed on `a.toml`'s row
    Then neither witness exists and the refusal names both files; `gentle spell check` exits 1 with `key 3 is also claimed by …` at each file's `key` line and doctor lists both as not castable
    And once `b.toml` is removed, the next `3` casts `a.toml` without a restart
    And a symlink `b.toml` to `a.toml` claims key 3 twice with it: both are refused from the digit and the Spellbook, `check a.toml`, `check b.toml` and the folder check each exit 1 with that finding, and doctor lists both as not castable
    And doctor's not-castable row still names the key and the glyph ("not castable: 1 problem; key 3 (claimed twice), glyph ✧ (none set)")
    And an edit between two presses casts the edit; a file broken at line 5 is refused with its file and line 5 at every press, also when a refresh saw it broken before the press; an edit, a syntax break or a deletion during the answers is refused before any effect and no answer is applied to the new file; a second file claiming the key during the answers is refused with the claim's words before any effect
    And the open Spellbook shows a new Spell file within the refresh cadence
    And a spells folder that cannot be listed (a file where the folder was) is not a deleted one: a digit says the Spellbook is unreadable and never "no Spell has key", the open Spellbook draws the refusal and `?` its note, a broken file's remembered binding survives the unreadable observation and the next digit names the file and its line once the folder reads again, while a deletion that was observed frees the digit
    And `gentle spell check <file>` for a file that claims a key, over a folder that cannot be listed, prints the folder form's refusal line and exits 1 (never a clean result against an unobserved catalog); an absent folder, a readable folder without a competitor and a file with no key stay clean
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_keys_check.rs` (`s3_a2_*`, `s3_a2_a_keyed_file_is_never_certified_clean_against_a_folder_that_could_not_be_read`), J68 `crates/agentlemancer-e2e/tests/spell_freshness_journey.rs`

  Scenario: S3-A3 — a digit reaches the real field and picker and worked (a) and (b)
    Given the reference's examples (a) and (b) with keys 1 and 2
    When 1 is pressed on a repository's row and a branch is typed, and 2 is pressed in the Spellbook and a PR number is typed
    Then (a) makes its worktree, its agent in a new tab and its build beside it, and (b) looks up and checks out the PR's branch and starts its agent with its prompt
    And `esc` at an answer leaves every witness absent, and an invalid final answer is refused before the first Step's marker
    And a digit that reaches a choices Input moves with `j`/`k`, answers with `enter` — the Step receives exactly the selected value — and casts nothing on `esc`; a digit pressed in the picker is ignored
    And the oracle is green — Oracle: J67 (`j67_a_digit_reaches_the_picker_and_its_selected_value_is_the_answer`, `j67_esc_and_an_invalid_final_answer_leave_every_witness_absent`, `j67_worked_a_by_its_digit`, `j67_worked_b_by_its_digit`)

  Scenario: S3-A4 — a Glyph is one character in a fixed two-cell slot; a refused one falls back to ✧
    Given Glyphs 🔥, ❄️ (raw), ⎈, none, and refused ones (empty, a space, U+200B, a tab, a ZWJ family, a flag, a skin tone, two characters)
    Then `gentle spell check` accepts 🔥, ❄️, ⎈, é (e + U+0301) and 漢 silently and reports each refused one as a finding at its `glyph` line, exiting 1; doctor shows the normalized ❄, ✧ with its reason, and the Spell stays castable
    And at 40, 80, 92, 105, 125 and 187 columns, in both presentations and in the Unicode, NerdFont and ASCII tiers with and without `NO_COLOR`, the Spellbook, the `?` help and the running footer draw the name at the same column whatever the Glyph, ❄ followed by a written space, never U+FE0F
    And the ASCII tier draws `<digit> ` keyed and `* ` unkeyed, every Spellbook row 7-bit
    And in the ASCII tier the footer's Spell line and `?`'s Spell entries are 7-bit too: the separators are `-` ("1  Spell 'Build' - step 2/3: run")
    And a Spell whose Glyph is refused is still cast by its digit and draws ✧
    And a Glyph redrawn from 🔥 to ⎈ leaves the cell after ⎈ a space
    And the oracle is green — Oracle: `crates/agentlemancer/tests/spell_keys_check.rs` (`s3_a4_*`), J69 `crates/agentlemancer-e2e/tests/spell_glyphs_journey.rs`
    And in a real GUI WezTerm each Glyph fills its two-cell slot and the name starts at the same column whatever the Glyph — Oracle: manual check on a real machine, not automated (a ratatui buffer cannot show the cells a terminal actually draws, ADR-0058)

  Scenario: S3-A5 — the Spellbook's order and rows, the dynamic help and the footer with its glyph
    Given keyed, unkeyed, executable, conflicting and same-named Spells
    Then the Spellbook lists Summon, then the keyed ones in digit order, then the rest in raw filename byte order, with the file name added to names that collide
    And `?` lists every bound digit after the ordinary keys with its Glyph and name, notes a digit claimed twice, lists no unbound digit, and scrolls to its last entry
    And the running footer reads "<glyph> Spell '<name>' · step n/N: <kind>", and a failed Spell's outcome is the compact form at 40 columns and the full form at 187, its account under S
    And two Spell files with one authored name are told apart by their file names and the second is selected and cast by its own witness; a Spellbook opened before its catalog listed the file shows it and selects it by identity
    And the oracle is green — Oracle: J70 `crates/agentlemancer-e2e/tests/spell_book_help_journey.rs`

  Scenario: S3 — `S` and the keys answer while the selected Card's repository is read
    Given a Card selected in a repository whose `git` call is held, and an executable Spell
    When `S` is pressed, then `enter` on the executable, then the call is released and `enter` is pressed again
    Then the Spellbook opens and every key answers while the call is held; the first `enter` runs nothing and says it is still reading the repository of the selection; the second runs the executable with `AGENTLEMANCER_REPO_ROOT` set
    And the oracle is green — Oracle: J71 `crates/agentlemancer-e2e/tests/spell_repo_probe_journey.rs`

  Scenario: S3 — the repository ask is one owned probe at a time, and a digit-opened Spellbook asks like `S`
    Given a Card selected in a repository whose `git` calls are held, and an executable Spell
    When `S` is opened and closed four times in a row, and then `q` is pressed
    Then at most one probe is held at once, and when the cockpit has exited no probe it started is still running
    And a Spellbook opened by a digit only to ask an Input, its form cancelled with `esc`, casts the executable with `AGENTLEMANCER_REPO_ROOT` set to the repository's root, exactly as after `S`
    And the oracle is green — Oracle: J71 `crates/agentlemancer-e2e/tests/spell_repo_probe_journey.rs` (`j71_reopening_holds_one_repository_probe_at_a_time_and_quit_leaves_none`, `j71_a_spellbook_a_digit_opened_to_ask_still_gives_the_executable_its_repository`)

  # ── S4: the immersive footer's Spell bar (ADR-0058's, ADR-0054's and ADR-0023's 2026-11-13 amendments). S4-A4's
  # efficiency comparison and the bar's colours as a real GUI WezTerm draws them are manual checks on a real machine.

  Scenario: S4-A1 — the Spell bar fits the immersive footer from 80 columns and is absent elsewhere
    Given five Spell files claiming the keys 1 to 5 (🔥, raw ❄️, ⎈, none, 🌿 with a long name) and one unkeyed Spell file
    When the immersive cockpit is drawn at 187, 186, 125, 124, 105, 104, 92, 80, 79 and 40 columns, in that order
    Then from 125 columns the footer's last two rows end in one 8-cell slot per key (10 from 187), one blank column apart, ` k glyph` above and the name cut to the slot below; from 80 to 124 the keycap row ends in `1🔥 2❄  3⎈  4✧  5🌿`; the last column is blank; the keycaps keep the left
    And below 80 columns, in plain at every width, under an overlay, with no keyed Spell file and in a frame that would keep fewer than five content rows, the footer is the one drawn without a Spell bar, cell for cell, and a click there arms and casts nothing
    And nine keyed Spells draw six slots and `+3` at 125 columns, seven and `+2` at 150, eight and `+1` at 187, all nine compact at 124; a click on `+N` opens the Spellbook
    And a key claimed by two files and a broken file each keep their digit's slot, drawn `k! ` (hotbar `twice`, `broken`), never rebound; the ASCII tier draws `[k]` and only 7-bit bytes
    And a clause wraps in the left column and never reaches the two-cell gap; the list keeps the frame minus the footer; a name is cut by whole graphemes (a base keeps its combining mark, a flag is never halved), and a rename from a wide name to a short one leaves no stale cell
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_bar.rs` (`s4_a1_*`), J72 `crates/agentlemancer-e2e/tests/spell_bar_fit_journey.rs`

  Scenario: S4-A2 — a first click arms a Bar slot, a second casts it once, and nothing else is touched
    Given the immersive cockpit at 92 columns with keyed Spell files, one asking a text Input and one held on a gate
    When a slot's key, glyph or edge cell is clicked, then clicked again
    Then the first click arms it — the footer says `armed 🔥 Build · run · click again or press 1 to cast` — and the second casts it once through the digit's own path, and a third arms again; a gap arms nothing; there is no timer
    And the footer always names how to cast and the Step kinds, or their count: at 80 columns with nine slots, a long name and sixteen Steps it says `armed 🌿 Rebuild the world tonight` over `16 steps · click again or press 5 to cast`, and in the smallest frames that draw the bar arming keeps the bar and the cast instruction (the keycap line gives way)
    And `esc`, a right click, a click elsewhere and any other key disarm it; an edit of the file behind it — a command as much as a glyph, a broken file's comment as much as its key — a deletion, an overlay, a focus loss, a resize, a slot no longer drawn and a run starting clear it; rewriting a file with its own bytes and a catalog that only renumbers keep it
    And the input Spell's second click reaches the real text field and, once answered, the Spellbook is peeled before the bar returns; a cast click while a Spell runs gets "Spell 'Held' is already running"
    And a Card armed with `ctrl-t` stays armed through every bar click and cast; below 80 columns and in plain no click casts
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_bar.rs` (`s4_a2_*`), J73 `crates/agentlemancer-e2e/tests/spell_bar_click_journey.rs`

  Scenario: S4-A3 — an accepted cast flashes its own slot and fades in 1500 ms
    Given the immersive cockpit with keyed Spell files and a key claimed twice
    When a Spell's execution is accepted — the first attempted effect, the coordinator's commit of history, not the `step 1/…` footer
    Then its slot — and no other — leaves its resting background at once over its whole rectangle, shows at least one intermediate colour, fades toward rest over 1500 ms in 100 ms steps, is at rest at 1500 ms and stays; the frame clock runs only while it lives and no deadline is left behind
    And a refusal at any point before the effect — a claimed key, a summon into a folder that is not there — a Spell with no slot, a cast answered in the Spellbook's field and animation off start no fade; `NO_COLOR` draws every cell of the slot bold, with no reverse video and no mark, for 1500 ms with one deadline at its end (the idle slot carries no attribute under `NO_COLOR`)
    And the colours come from existing theme roles, kept in one table (`BAR_ROLES` in `crates/agentlemancer-ui/src/render/spell_bar.rs`; ADR-0058's 2026-11-13 amendment, "Roles"): the idle cap `text.dim`, the armed cap `role.match`, the flash `role.confirm` blending back to idle, each under `text.inverse`; under `NO_COLOR` an armed slot wears the armed mark (`➤`, ASCII `&`) in its first cell, bold, with animation on or off
    And each 100 ms step holds its level to its last millisecond — level 6 through 1499 ms, idle at 1500 — so a fade that expires early fails
    And a click that arms a slot while a fade is live or pending ends the fade (one drawn state per slot: the armed cap is constant), an accepted cast clears an arming before its fade starts, and `esc` after the arming leaves the idle slot at once with no remainder and no replay; a right click on the bar or a wheel step with nothing armed leaves the fade running
    And a focus loss, an overlay and a resize end it at once and nothing replays
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_bar.rs` (`s4_a3_*`), J74 `crates/agentlemancer-e2e/tests/spell_bar_fade_journey.rs`
    And in a real GUI WezTerm, in each theme, the idle, armed and flashing slots are told apart and the slot's text stays readable while it fades — Oracle: manual check on a real machine, not automated

  Scenario: S4 — the duplicate-key refusal at 40 columns is always a whole form
    Given `a.toml` and `b.toml` both claiming key 3, at 40 columns, in each presentation
    When 3 is pressed with no Spell status line in the footer, and again after a Spell has run
    Then the first draw after the press — read from the bytes the cockpit emits, not a later sample — and every frame after it show the refusal's full form whole over three lines, and with the status line its compact form, never the full form's first line alone
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_bar.rs` (`s4_r12_at_40_columns_the_footer_draws_a_whole_form`), J75 `crates/agentlemancer-e2e/tests/spell_key_clash_footer_journey.rs`

  Scenario: S4 — the finished line of a one-Step Spell reads "its one step ran"
    Given a Spell file with exactly one Step and another with two, in each presentation
    When each is cast to its end, the first with its pane focused and the second with its last pane not focused
    Then the one-Step Spell's full footer reads `<Spell> finished: its one step ran` and, when its pane was not focused, `<Spell> finished: its one step ran, but pane <p> was not focused — S shows the transcript`; the two-Step Spell reads `all 2 steps ran` as before; every compact form is unchanged
    And the oracle is green — Oracle: `crates/agentlemancer-core/src/spell/steps.rs` (`a_one_step_spell_says_its_one_step_ran_and_two_steps_keep_all_n`), J65 `crates/agentlemancer-e2e/tests/spell_pane_aftermath_journey.rs` (`j65_a_refused_activation_is_never_focused_even_when_the_pane_is_locally_active`: the one-Step unfocused words; `j65_an_unreadable_listing_and_another_window_are_said_never_claimed`: the two-Step control)

  Scenario: S4-A4 — nothing is lost, and the bar costs no more than the budgets allow
    Given distinct retained baseline (built from `main` before the Spell bar) and candidate binaries, three keyed Spell files in every measured estate
    When `scripts/battery-test.sh`, `scripts/e2e-local.sh` in both presentations, and the comparisons `desk_comparison` and `desk_comparison_motion` run
    Then the battery is green with zero warnings, no journey is removed, every ADR-0050 budget holds, the idle CPU delta is at most +0.20 points of one core, the input p95 and read budgets are unchanged, and the `after-spell-fade` window draws nothing by itself, and a settled immersive cockpit with Spells draws nothing between catalog refreshes: a 2 000 ms scan answer whose bar slots equal the drawn ones is not a wake and requests no frame, so only a changed bar redraws
    And the comparisons run by hand on a real machine with a real WezTerm: `AGENTLEMANCER_E2E_BASELINE_BIN=<baseline> AGENTLEMANCER_E2E_CANDIDATE_BIN=<candidate> cargo test -p agentlemancer-e2e --features desk-checks --test ledger_efficiency -- --ignored --exact desk_comparison`, and the same with `desk_comparison_motion` (which also needs util-linux `script`); neither CI, the battery nor `scripts/e2e-local.sh` runs them; `crates/agentlemancer-e2e/tests/ledger_efficiency.rs` (`lay_spell_bar`, the `spell-fade` and `after-spell-fade` windows) lays the Spell files and the fade they measure
    And the oracle is green — Oracle: manual check on a real machine, not automated (the comparisons); `scripts/battery-test.sh` and `scripts/e2e-local.sh` (the battery and the journeys)

  # ── S4: fixes found by a manual check of the built cockpit on a real machine (ADR-0054's 2026-11-13 note on
  # monochrome; ADR-0025's, ADR-0038's, ADR-0057's and ADR-0050's 2026-11-13 amendments).

  Scenario: S4 — under NO_COLOR a modifier reaches the terminal: no cell carries a colour
    Given the immersive cockpit started with NO_COLOR=1 over a Spell file keyed 1, and the same cockpit without NO_COLOR as the control
    When the slot is armed by a click
    Then the terminal's own cell model shows the slot's cells bold, and in the cockpit's emitted bytes no empty-parameter SGR separates a modifier from its text
    And in the control the slot is bold too, so the instrument can see bold
    And the oracle is green — Oracle: J76 `crates/agentlemancer-e2e/tests/monochrome_journey.rs` (`j76_under_no_color_the_armed_slots_bold_reaches_the_terminal`, control `j76_with_colour_the_armed_slots_bold_is_the_instruments_control`), `crates/agentlemancer-ui/src/render.rs` (`a_bold_cell_arrives_bold_at_its_text_after_the_pass_and_not_without_it`, `the_pass_clears_every_colour_and_keeps_every_modifier`)

  Scenario: S4 — `list-clients` is the only source of a focused pane id, and the bridge raises only a pane its own GUI hosts
    Given a recording `wezterm` answering `list-clients` from a scripted file, the bridge installed, a Card armed by `ctrl-t`
    When the reading names the cockpit's own pane at arming and then another pane of the world, and a record is appended to the retired feed
    Then the Card is cast at that pane on the reading alone, and the feed's record casts nothing and is never read
    And the bridge's module (v6, ADR-0025's 2026-12-03 amendment) writes no feed and acts on an `agentlemancer_focus` request only when it carries this install's token and **both the pane that sent it and the pane it names** answer `get_domain_name() == 'local'`, judged in that order: for a missing or wrong token, a client domain, or an error or a missing method on either pane — the (client source, local target) pairing included — it does nothing at all (no activate, no niri, no focus)
    And the arming's touch is a transition, not a level: a reading whose gather was requested before the arming never casts, and a refused target that later becomes eligible with no further focus change casts nothing
    And an installed v2–v5 module reads outdated in `gentle doctor`, which has no `feed:` row, and a Jump into another window says agentlemancer cannot raise it
    And the oracle is green — Oracle: J17 `crates/agentlemancer-e2e/tests/bridge.rs` (`j17_the_arming_touch_is_a_known_reading_at_arming_and_another_known_pane_now`), `crates/agentlemancer-e2e/tests/bridge_lua.rs` (`a_request_is_acted_on_only_when_its_source_and_its_target_are_both_hosted_by_the_gui`, `a_request_without_this_install_s_token_does_nothing`, `a_focused_window_s_status_update_writes_no_feed_and_only_heals`), `crates/agentlemancer-system/tests/bridge_module.rs`, `crates/agentlemancer/tests/bridge_integration.rs`, `crates/agentlemancer/src/doctor.rs` (`the_bridge_module_row_names_the_installed_version_and_calls_v4_and_v5_outdated`)

  Scenario: S4 — a raise is never said raised: two consecutive fresh readings say the client reports the pane focused, and the deadline says it does not
    Given a Jump, a landing beside a place in another window and a Spell's cross-window Final focus, each having written its one request
    When the scripted `list-clients` names the target twice in a row, once, never, and a feed record is appended
    Then the words say `its client reports that pane focused` only after the second reading and never "raised"; after 4 000 ms without it the Jump's flash reads `… is active in another window; its client does not report that pane focused` (compact `client does not report <pane> focused`), the landing's `; it is in another window — its client does not report that pane focused`, the transcript's `focus: WezTerm's client did not report pane <n> focused — …`
    And the oracle is green — Oracle: J78 `crates/agentlemancer-e2e/tests/raise_confirmation_journey.rs`, J43 `crates/agentlemancer-e2e/tests/create_journey.rs` (`j43_s_beside_a_place_in_another_window_asks_the_bridge_and_two_fresh_readings_report_the_pane_focused`)

  Scenario: S4 — the Final focus is one `activate-pane` and is focused only when the listing agrees in every read-back and no client rules it out
    Given a Spell whose Final focus is a new tab's pane and a recording `wezterm` on the cockpit's `PATH`
    When it finishes, with the pane holding, losing the focus to another pane after about 0.6 s, and flickering
    Then the recorded calls hold exactly one `activate-pane` naming the pane and no `activate-tab`, at least 15 `list` calls spread over at least 1.4 s after it, `Focused` only in the holding case, and the transcript's `was not focused` clauses name the loss (`in the first <k> of 15 read-backs, then pane <o> was`) and the flicker (`changed <c> times`)
    And a client naming a pane of another window never blocks the cross-window raise request, and one naming another pane of the target's own window reads as a loss when it persists to the last read-back, or when it named another pane after it had agreed and agrees again in the last (`ClientWavered`, the client never settled); a client that lagged only in a leading run and then agreed through the last read-back leaves the pane focused, and the words name the client apart from the listing (ADR-0057's 2026-11-15 amendment)
    And a `list` that never answers ends the Final focus within 4 000 + 2 × 2 000 ms of its activation with the unread read-backs counted and named, never a loss or a change they did not observe (ADR-0057's 2026-11-15 amendment), an `esc` during the read-back changes nothing, and quitting does not wait for a read in flight
    And the oracle is green — Oracle: J77 `crates/agentlemancer-e2e/tests/final_focus_journey.rs` (`j77_a_read_back_that_hangs_ends_within_the_adapters_own_deadlines`, `j77_esc_during_the_read_back_does_not_cut_it_short`, `j77_quitting_during_a_hung_read_back_does_not_wait_for_it`)
    And with a GUI client attached (a display) twenty consecutive casts leave the pane focused, in a harness-owned runtime directory with only the display connection inherited — Oracle: manual check on a real machine, not automated: `cargo test -p agentlemancer-e2e --test final_focus_journey -- --ignored --exact j77_with_a_gui_client_attached_the_final_focus_holds` needs a real WezTerm and a display; without a display it prints that it skipped and passes (set `AGENTLEMANCER_E2E_REQUIRE_GUI` to make that a failure), so neither CI, the battery nor `scripts/e2e-local.sh` checks it; the client's environment is checked by `crates/agentlemancer-e2e/src/lib.rs` (`a_gui_clients_environment_keeps_the_harness_roots_and_only_the_display_connection`)

  Scenario: S4 — the comparison observes both seats alike and its verdict depends on its calibration
    Given the retained baseline binary run in both seats of `compare`, the same estate and length
    When `desk_calibration_the_gauge_passes_a_binary_against_itself` runs with the baseline binary alone configured, and as the first step of `desk_comparison`
    And each seat demands and mutates the first tree Card whose Session the instrument can append to
    Then every limit `limit_violations` judges holds, and `desk_comparison` withholds its verdict, naming the misses, when the calibration fails
    And both seats are observed and settled alike, and the calibration needs the baseline binary alone — Oracle: `crates/agentlemancer-e2e/tests/ledger_efficiency.rs` (`desk_comparison_observes_both_seats_alike`, `desk_calibration_needs_the_baseline_binary_alone`)
    And the oracle is green — Oracle: manual check on a real machine, not automated: `AGENTLEMANCER_E2E_BASELINE_BIN=<baseline> cargo test -p agentlemancer-e2e --features desk-checks --test ledger_efficiency -- --ignored --exact desk_calibration_the_gauge_passes_a_binary_against_itself` needs a real WezTerm, and neither CI, the battery nor `scripts/e2e-local.sh` runs it
