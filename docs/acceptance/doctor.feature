Feature: The doctor subcommand
  The real TUI is driven and observed by the WezTerm end-to-end harness in `crates/agentlemancer-e2e` and its `gentle-qa` binary.
  For headless diagnosis of live-run questions ("why is this card Waiting?", "why can't I
  Jump?"), `agentlemancer doctor` exposes every input and verdict of one tick. It runs the same
  gather → fold → reconcile pass `run` uses,
  against the same real ports. Degraded observations are the point: they are findings, not
  failures. By default the Programs and Events sections print summary counts rather than one
  line per Catalog session or event file — `--full` restores the complete per-session and
  per-file dump this feature's scenarios describe; `--explain <prefix>` always expands to the
  matching sessions, with or without `--full`.

  Scenario: A healthy tick is reported section by section
    Given agentlemancer has never run before on this machine
    When "agentlemancer doctor" is run
    Then it prints the Environment, Panes, Processes, Programs, Events, Store, Derived, and
      Notices sections in that order
    And it exits 0

  Scenario: The Engine section justifies every process spawn it made
    # ADR-0013, ADR-0030: screen reading is the one evidence channel that costs something — one
    # `wezterm cli get-text` per probed pane — so the report must be able to justify the cost and
    # to answer "why was this pane not read?" without a debugger. `== Engine ==` replaced the
    # retired `== Screen ==`: one section carries the probe census and the engine's picks (ADR-0030).
    Given a Card that reads Unknown with a pane verified this tick
    And another Card that reads Idle
    When "agentlemancer doctor" is run
    Then the Engine section names the manifest rule the engine picked over the first Card's pane,
      as a candidate, beside the state that Card actually reads and whether Rule Tl applied it
    And it says the second Card was not probed because only an Unknown or Busy Card is read
    And a pane the mux refused to read is named with the mux's own words
    And that pane's line says nothing was concluded from it
    And no byte read off any pane appears in the report

  Scenario: Degraded ports are printed as findings, not failures
    Given "wezterm cli list" fails
    And a program's session store is unreadable
    When "agentlemancer doctor" is run
    Then the Panes section names the mux error verbatim
    And the Programs section names the store error verbatim
    And the Notices section lists both degradations
    And it still exits 0

  Scenario: Only an unresolvable data dir stops doctor from starting
    Given "$HOME" is unset
    When "agentlemancer doctor" is run
    Then it exits 1
    And the reason is printed on stderr

  Scenario: A session with no event file is an honest absence
    Given a Session is tracked with no hook event ever recorded for it
    When "agentlemancer doctor" is run
    Then the Events section states "no event file for this session" for that Session
    And no event line is fabricated for it

  Scenario: --explain filters and expands one session
    Given a Session "abc123" has five recorded events
    When "agentlemancer doctor --explain abc123" is run
    Then the Programs, Events, Store, and Derived sections are filtered to Sessions whose id
      starts with "abc123", case-insensitively
    And the Events section prints every one of that Session's events, not just the last five
    And each printed signal names its freshness verdict against the validity window it
      supports

  Scenario: An unknown --explain prefix says so and lists what is known
    Given no known Session's id starts with "not-a-real-prefix"
    When "agentlemancer doctor --explain not-a-real-prefix" is run
    Then it reports that no session id starts with "not-a-real-prefix"
    And it lists every session id this tick observed
    And it exits 0
