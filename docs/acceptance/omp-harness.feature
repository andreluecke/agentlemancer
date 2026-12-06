# The omp Harness and the pane-title input channel (ADR-0028).
# Each Scenario names its acceptance criterion and its one oracle in a comment. The criterion
# numbers and the QA finding ids (F02 to F09: defects an adversarial QA pass found, each fixed by
# the scenario that carries it) are cited by the tests.

Feature: omp Sessions are Cards like any other
  omp is the third Harness (wire name `omp`). Its Sessions enter the Catalog from omp's own
  store, its interactive processes are recognised without mis-splitting any other Harness's
  rows, its pane title is a state signal only where the Session's identity is proven by the
  process's open session file, and its one generated extension file reports events without
  ever harming the observed omp process.

  Background:
    Given an omp agent root built from the measured shapes of omp 18.6.0 in a temp directory
    And no test reads the real omp agent root of the machine it runs on, or the process environment

  # ---- Catalog --------------------------------------------------------------------------

  # Criterion 1. Oracle: cargo test -p agentlemancer-agents --test omp
  Scenario: Depth-2 session files are the Catalog
    Given a depth-2 file "sessions/<slug>/<ts>_<uuid>.jsonl" with a line-1 title slot and a line-2 header
    And a depth-3 subagent transcript under "<stem>/"
    And a malformed file and an unreadable directory
    When the omp adapter observes the store
    Then the depth-2 Session is listed with the slot's title and the header's cwd as its folder
    And the depth-3 transcript is never a Session
    And the malformed file is a skipped entry naming its path, expectation and finding
    And an unreadable sessions path reads as Unreadable

  # Criterion 19 (QA F05-CATALOG-MALFORMED). Oracle: cargo test -p agentlemancer-agents --test omp_catalog_records
  Scenario Outline: F05 — a file whose records do not have omp's shapes is skipped, never admitted
    Given a depth-2 session file whose first two lines are <records>
    When the omp adapter observes the store
    Then no Session is listed for it
    And exactly one skipped entry names its path with what was expected and what was found

    Examples:
      | records                                                              |
      | non-JSON text containing "title":"fabricated" and "cwd":"/tmp/fabricated" |
      | a valid title slot and a header whose cwd is the relative path "relative" |
      | a valid title slot and a header whose only cwd is nested below it        |
      | a header on line 1 and a message record carrying a cwd on line 2         |

  # Criterion 19 (QA F05). Oracle: cargo test -p agentlemancer-agents --test omp_catalog_records
  Scenario: F05 — only the title record's own title is the title
    Given a title slot whose nested value carries "title":"fabricated" and whose own title is "real"
    When the omp adapter observes the store
    Then the Session's title is "real"

  # Criterion 20 (QA F06-CATALOG-ESCAPES). Oracle: cargo test -p agentlemancer-agents --test omp_catalog_records
  Scenario: F06 — JSON escapes decode to the text omp wrote
    Given a title slot whose title is the JSON string "good\u03c0" and a header whose cwd is "/tmp/repo\u00e9"
    When the omp adapter observes the store
    Then the Session's title is "goodπ"
    And its folder is "/tmp/repoé"

  # Criteria 1 and 7. Oracle: cargo test -p agentlemancer-agents --test omp
  Scenario: Colliding slugs and stale header titles never mislead
    Given two Sessions in folders whose slugs collide
    And a Session whose header title differs from its title slot
    When the omp adapter observes the store
    Then each Session lands in its true folder from its header cwd
    And the title shown is the slot's

  # Criterion 14. Oracle: cargo test -p agentlemancer-agents --test omp
  Scenario: omp has no lineage and no native rename
    Given a header carrying parentSession as a path and as an id
    When the omp adapter observes the store
    Then its lineage facts are empty
    And renaming an omp Session answers Unsupported without touching the store

  # ---- Process recognition ----------------------------------------------------------------

  # Criteria 2 and 7. Oracle: cargo test -p agentlemancer-system --lib ps::tests
  Scenario Outline: Only an interactive omp is an omp Session process
    Given a process whose argv is "<argv>"
    When agentlemancer recognises it
    Then its Harness is <harness>

    Examples:
      | argv                                 | harness |
      | omp                                  | omp     |
      | omp --resume <id>                    | omp     |
      | omp git                              | none    |
      | omp -p hello                         | none    |
      | omp --no-session                     | none    |
      | omp __omp_worker_mnemopi_embed       | none    |
      | omp --mode rpc                       | none    |

  # Criterion 21 (QA F07-EXCLUSION-BYPASS). Oracle: cargo test -p agentlemancer-system --test omp_exclusion_runtime
  Scenario Outline: F07 — the exclusion holds behind a runtime too
    Given a process whose argv is "<argv>"
    When agentlemancer recognises it
    Then its Harness is <harness>

    Examples:
      | argv                                       | harness     |
      | node /tmp/omp --mode rpc                   | none        |
      | bun /tmp/omp __omp_worker_mnemopi_embed    | none        |
      | bun /tmp/omp git                           | none        |
      | node /tmp/omp                              | omp         |
      | node /opt/bin/claude -p hello              | Claude Code |

  # Criterion 3 (ADR-0028, the spaced-`ucomm` fix). Oracle: cargo test -p agentlemancer-system --lib ps::tests
  Scenario: A spaced ucomm no longer mis-splits a row, and nothing else moves
    Given ps rows that split correctly before the fix, for Claude Code, opencode and plain shells
    And rows that mis-split before, omp's broker "omp daemon brok" and a "Claude Helper (R" row
    When the rows are parsed
    Then every row that split correctly before splits identically
    And every row that mis-split splits at its true ucomm end

  # ---- argv, open files and hooks ---------------------------------------------------------

  # Criterion 4. Oracle: cargo test -p agentlemancer-agents --test omp
  Scenario: An omp argv names a Session only by an exact resume token
    Given the argvs "omp --resume <id>", "omp -r <id>", "omp --resume=<id>" and "omp --resume <ts>_<id>.jsonl"
    Then each names the Session <id>
    And "omp --resume <prefix>", "omp -r", "omp -c" and "omp --no-session" name nothing

  # Criterion 22 (QA F08-NO-SESSION-ARGV). Oracle: cargo test -p agentlemancer-agents --test omp_argv_no_session
  Scenario: F08 — a session-less invocation names no Session even beside a resume flag
    Given the argv "omp --resume <id> --no-session" or "omp --no-session -r <id>"
    When the omp adapter is asked which Session the argv names
    Then it names none

  # Criteria 5 and 16a. Oracle: cargo test -p agentlemancer-core --lib reconcile::tests
  Scenario: The open session file overrides a stale argv hint
    Given an omp process whose argv names Session A
    When its one open depth-2 session file is Session B's
    Then the process is B's and A is not kept alive by it
    And with no open session file the argv hint keeps A out of Dead but reads Unknown
    And two distinct open Sessions on one pid are ambiguous and claim nothing

  # Criterion 17 (QA F03-FD-HOOK-ARBITRATION). Oracle: cargo test -p agentlemancer-core --test omp_fd_hook_arbitration
  Scenario: F03 — the proven owner wins the hook channel too
    Given pid 123 on pane 7 with a stale argv naming Session A
    And earlier session_start and agent_end events for A on pane 7
    And pid 123's one open session file is Session B's
    When agentlemancer reconciles the tick
    Then A holds neither pane 7 nor pid 123, so Slay on A can never signal B's process
    And A reads Dead
    And when B is catalogued, B holds pane 7 and pid 123
    And when B is not catalogued, no Card is minted for B

  # Criterion 18 (QA F04-SUMMON-GAP). Oracle: cargo test -p agentlemancer-core --test omp_summon_gap
  Scenario: F04 — the Summon gap: no omp Card before its file exists
    Given an empty omp Catalog, no open session file and no argv Session hint
    And the installed Integration reported session_start for Session A on pane 7, where an interactive omp runs
    When agentlemancer reconciles the tick
    Then Session A has no Card and is not Raised
    And once A's depth-2 file exists, A is a Card on pane 7
    And a Claude Code SessionStart still makes a Card before its transcript exists

  # ---- Pane titles ------------------------------------------------------------------------

  # Criterion 6. Oracle: cargo test -p agentlemancer-core --lib reconcile::tests
  Scenario Outline: The pane title decides state only on an identity-proven omp pane
    Given an omp pane whose title is "<title>"
    When the Session's identity is proven by its open session file
    Then the Card reads <state>
    And on a pane whose identity rests on the argv hint alone it reads Unknown

    Examples:
      | title       | state   |
      | π > label   | Idle    |
      | π ⠋ label   | Busy    |
      | π ! label   | Waiting |
      | π: label    | Unknown |
      | no-pi       | Unknown |

  # Criteria 11 and 16c. Oracle: cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
  Scenario: J18 — an omp Session in a headless test WezTerm follows its pane title
    Given no Integration is installed
    When the omp process holds its depth-2 session file open and its title changes
    Then its Card follows the title
    And the same titles before the file is open read Unknown

  # ---- The generated extension -------------------------------------------------------------

  # Criterion 8. Oracle: cargo test -p agentlemancer-agents --test omp
  Scenario: Install writes exactly one file and uninstall removes it
    When the user plans "gentle integration install omp"
    Then the plan is one write to "<agentDir>/extensions/agentlemancer.js" starting with the marker line "agentlemancer-integration omp-v1"
    And applying it twice is a no-op, uninstall removes it, and a stranger's file at the path is refused

  # Criterion 12. Oracle: cargo test -p agentlemancer-agents --test omp_extension
  Scenario: The extension never harms the omp process it runs in
    Given the generated extension bytes loaded under node with a stub pi
    When the reporter is missing, closes its stdin, or never reads
    And the context or the event payload is malformed or hostile
    Then node survives, no handler throws or returns a promise, and no timer is armed
    And a subagent context never reaches the reporter

  # Criterion 23 (QA F09-MAIN-ONLY-GUARD). Oracle: cargo test -p agentlemancer-agents --test omp_extension_main_only
  Scenario: F09 — only a proven main agent is reported
    Given the generated extension bytes loaded under node with a stub pi
    When an event arrives whose context has no agent, a null agent, a kind-less agent, a non-string kind, or a throwing agent
    Then the reporter is never spawned and nothing throws
    And an event from a context whose agent kind is "main" is reported

  # Criterion 9. Oracle: cargo test -p agentlemancer-core --lib events_fold::tests
  Scenario: omp's event spellings fold to the right transitions
    Given the omp event kinds session_start, session_switch, agent_start, tool_execution_start, tool_execution_end, tool_approval_requested, agent_end and session_shutdown
    Then each round-trips through its wire name and folds to its measured transition

  # ---- Doctor, documents, gates --------------------------------------------------------------

  # Criterion 10. Oracle: cargo test -p agentlemancer --test omp_doctor
  Scenario: gentle doctor reports the omp Harness
    Given a hermetic omp store
    When "gentle doctor" runs against it
    Then the omp row reports its reach and skipped entries

  # Criteria 25 to 27 (QA F10 to F12: the documents agree with the tree) were withdrawn, with the
  # tests that pinned the documents' wording: they failed on a reworded sentence, never on changed
  # behaviour.

  # Criterion 13. Oracle: scripts/battery-test.sh
  # Criterion 24 (QA F02-E2E). Oracle: cargo build --workspace && cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
  Scenario: The battery and the e2e journeys are green
    When the battery and the e2e journeys run
    Then every stage and every journey passes

  # Criterion 15: a manual check on a real machine, not automated (ADR-0028, "Pre-landing native
  # check"). `crates/agentlemancer/tests/omp_macos_native_replay.rs` replays recorded `lsof` output
  # through the production macOS probe; it supports the check and does not replace it.
  Scenario: Pre-landing macOS native check
    Given an agentlemancer build on a real macOS machine, in WezTerm, with an interactive omp, an `omp -p` run, an omp helper process, a Claude Code session and an opencode session running
    Then the interactive omp is its pane's one omp Session process, and the `omp -p` run and the helper are not
    And Claude Code and opencode Cards are attributed exactly as a build without the omp Harness attributes them
    And an interactive omp Session with at least two exchanges follows its pane title as it does on Linux, and a freshly resumed one reads Unknown until its next reply
    And the oracle — Oracle: manual check on a real machine, not automated
