Feature: The Spellbook and Spell runs
  A Spell is a flat executable in agentlemancer's spells directory. The Spellbook runs one at a
  time and captures a scrubbed transcript; it is not a sandbox or a command channel.

  Scenario: The Spellbook lists Summon before user Spells
    Given executable files exist directly in agentlemancer's spells directory
    When the user opens the Spellbook with "S"
    Then Summon is the first, visually distinct row
    And user Spells follow in raw filename-byte order
    And directories are not recursed

  Scenario: Casting a Spell enters transcript mode without blocking the sidebar
    Given a castable Spell is selected
    When the user Casts it
    Then one Spell starts on a background thread with no stdin
    And its stdout and stderr appear as a scrubbed, bounded transcript
    And the sidebar remains responsive while it runs
    And no second Spell can run at the same time

  Scenario: Spell output is text, never a command
    Given a running Spell prints "@gentle summon" or another command-shaped line
    When agentlemancer receives that output
    Then the line appears as ordinary transcript text
    And no pane, Session, question, or notice is created from it

  Scenario: Spell context is frozen when the Spellbook opens
    Given a Card is selected when the Spellbook opens
    When the selection or observed world changes before a Spell is Cast
    Then the Spell receives only the known Session, Harness, folder, Crypt, Chamber, and
      repository-root context frozen at open time
    And `AGENTLEMANCER_PANE` is absent

  Scenario: Transcript navigation and retention are layered
    Given a Spell has produced more than one screen of output
    When the user scrolls its transcript
    Then navigation moves one line and clamps at each end
    And transcript mode opens pinned to the newest output
    When the user presses "esc"
    Then the Spellbook returns to its list before another "esc" closes it
    And reopening the Spellbook retains the most recent spawned run's transcript and name

  Scenario: A running Spell changes bare-sidebar Escape and quit
    Given a Spell is still running and the bare sidebar is visible
    When the user presses "esc"
    Then cancellation is initiated without blocking the sidebar
    But pressing "q" instead refuses and names the running Spell and the Escape remedy

  Scenario: A failed spawn does not erase the previous transcript
    Given a completed Spell transcript is retained
    When another Cast creates no child
    Then the one-at-a-time reservation is released
    And the previous transcript and Spell name remain available

  Scenario: Spell execution is explicitly unsandboxed
    When the user Casts a Spell
    Then it runs with the user's ordinary operating-system authority
    And agentlemancer vouches only that captured bytes are scrubbed and never interpreted as commands

  # ADR-0057: a Spell may also be a Spell file. The
  # executable scenarios above are unchanged; docs/acceptance/spell-files.feature holds each oracle.

  Scenario: A non-executable `.toml` file is a Spell file; an executable keeps today's treatment
    Given the spells folder holds an executable file, a non-executable `deploy.toml` and an executable `tool.toml`
    When the user opens the Spellbook with "S"
    Then `deploy.toml` is listed as `deploy.toml  [checked at cast]` (plain `[checked when sent]`): it is read and checked when cast, never when listed
    And `tool.toml` is an executable Spell whatever its name, its header read as before
    And a real folder named `x.toml` is skipped, not listed, as before
    And a FIFO, a link to a folder or an uppercase `.TOML` file is refused as before

  Scenario: A Spell file asks its inputs under the list and runs its steps in order
    Given a castable Spell file with inputs
    When the user presses "enter" on its row
    Then its fixed parts are checked off the input path before any input is asked
    And each input is asked in order in a one-line field or a picker under the retained list, naming the context frozen at that "enter"
    And "esc" at any input casts nothing
    And after the last answer its steps run one at a time, stopping at the first that does not run, and the transcript says what ran, failed, was skipped and was left behind

  Scenario: One Spell at a time across both formats
    Given a Spell file is being checked, answered or run
    When the user casts any Spell
    Then the cast is refused naming the current Spell
    And the previous transcript stays until the Spell file's first step is attempted

  Scenario: The Spellbook takes no click; the immersive footer's Spell bar casts armed first (ADR-0023's 2026-11-13 amendment)
    Given the immersive cockpit at 80 columns or wider with a Spell file claiming key 1
    When its Bar slot is clicked once, then again
    Then the first click only arms it and the second casts it exactly as the digit 1 does
    And no click in the Spellbook, its input field or its picker casts anything
    And the oracle is green — Oracle: `crates/agentlemancer-ui/tests/spell_bar.rs` (`s4_a2_a_first_click_arms_a_second_casts_once`), J73 `crates/agentlemancer-e2e/tests/spell_bar_click_journey.rs`
