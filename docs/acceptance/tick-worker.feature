Feature: The asynchronous tick worker
  One long-lived worker crosses the observational ports and returns complete snapshots. The UI
  thread remains responsive and publishes a snapshot only when no mutating action has made it stale.

  Scenario: Startup draws before the first gather completes
    Given agentlemancer has started and its first gather is still in flight
    When the sidebar draws
    Then it shows "observing the first tick..." instead of waiting or drawing a blank frame

  Scenario: A gather publishes one complete snapshot
    Given a gather is in flight on the worker
    When it completes without an intervening mutating action
    Then its pane, process, repository, screen, Finder, and diagnostic facts are installed together
    And no partial result was published earlier

  Scenario: A mutating action makes an in-flight gather stale
    Given a gather began at the current action generation
    When Spawn, MovePane, SignalAgent, SaveTracking, RenameNative, or RemoveWorktree is attempted
    And that older gather completes
    Then the whole gathered snapshot is dropped whether the action succeeded or failed
    And the previously accepted view remains on screen
    And a replacement gather is requested immediately

  Scenario: A stale gather cannot seed worker caches
    Given a stale gather produced discovery, repository, and screen-cursor updates
    When its generation mismatch is observed
    Then all of those provisional updates are discarded
    And the replacement gather runs without facts committed by the stale one

  Scenario: Tick wakes coalesce while one gather is in flight
    Given one gather is in flight
    When any number of tick or file-change wakes arrive
    Then no concurrent gather is started
    And exactly one follow-up gather is owed

  Scenario: Expensive successful observations have explicit cadence
    Given tty-less process discovery or repository resolution succeeded recently
    When another gather begins inside that observation's cadence
    Then the worker may reuse the successful sample with its provenance
    But a failed due probe is not cached as success
    And per-tty process inspection still runs for each unique tty on every gather

  # Retired by ADR-0025's 2026-11-13 amendment: the focus feed and its reader no longer exist. The scenario
  # "A focus feed excludes history before arming" is superseded by the arming's `FocusReading` stamp
  # (J17, `crates/agentlemancer-e2e/tests/bridge.rs`).
