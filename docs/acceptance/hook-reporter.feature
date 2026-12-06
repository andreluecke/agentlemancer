Feature: The hook reporter
  Prime directive, first clause: do no harm to the observed. The reporter installed into
  users' agent configs is fire-and-forget — it never blocks, never decides, never fails
  the hosting agent. Its event-file format is a one-way door (ADR-0002).

  Scenario: A hook event is appended
    Given the Integration is installed
    When Claude Code fires a Stop hook
    Then one event line is appended to that Session's event file
    And the reporter exits 0 quickly

  Scenario Outline: The reporter always exits 0
    When the reporter runs and <failure> occurs
    Then it exits 0
    And the hosting agent session is unaffected

    Examples:
      | failure                          |
      | the stdin payload is malformed   |
      | the data directory is missing    |
      | the data directory is unwritable |
      | agentlemancer has never been run      |

  Scenario: Concurrent hook invocations do not corrupt the file
    Given several hooks fire at effectively the same time
    When all reporters have exited
    Then every event line in the file is intact and parseable

  Scenario: Events written while agentlemancer is off are picked up later
    Given agentlemancer is not running
    When hook events are appended by the reporter
    And agentlemancer starts
    Then those events are reflected in the derived card states

  Scenario: An event line from a newer format version is skipped honestly
    Given an event file contains a line with a newer format version
    When agentlemancer reads the file
    Then the line is recorded as skipped with file and line number
    And every other line is still used

  Scenario Outline: The reporter carries the tool name for the hooks that name one
    # ADR-0006: HookEventV1 gains "tool" — the tool name only, never tool_input or
    # tool_response — for PreToolUse and PostToolUse alone.
    Given the Integration is installed
    When Claude Code fires a <hook> hook naming the tool "<tool>"
    Then one event line is appended naming that tool

    Examples:
      | hook         | tool             |
      | PreToolUse   | AskUserQuestion  |
      | PostToolUse  | Bash             |

  Scenario: PreToolUse is installed with the AskUserQuestion matcher, verbatim
    # ADR-0006: an unmatched PreToolUse would double the reporter's invocation rate inside the
    # user's own agent session for no signal agentlemancer would use — the cheapest hook is the one
    # that never runs, so the matcher is written into settings.json, not filtered in the fold.
    Given the user runs "agentlemancer integration install claude-code"
    Then the plan shown to the user includes a PreToolUse hook group
    And that group's matcher is exactly "AskUserQuestion"
