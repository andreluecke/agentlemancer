Feature: Persistence
  Cards survive agent exits, agentlemancer restarts, and WezTerm restarts. agentlemancer's own
  files are one-way doors: versioned, add-only, and never silently reset.

  Scenario: A Card survives its agent exiting
    Given a tracked Card for a running Session
    When the agent process exits
    And the next poll tick completes
    Then the Card still exists
    And its state is Dead

  Scenario: Cards survive an agentlemancer restart
    Given tracked Cards with local aliases
    When agentlemancer is restarted
    Then the same Cards appear with the same aliases

  Scenario: Cards survive a WezTerm restart
    Given tracked Cards exist
    When WezTerm is restarted and agentlemancer starts in a fresh pane
    Then the same Cards appear
    And Cards whose Sessions have no running process are Dead

  Scenario: Startup backfill reconstructs state from disk
    Given hook events were appended while agentlemancer was not running
    When agentlemancer starts
    Then the current card states reflect those events

  Scenario: Another instance's change is reloaded
    Given two agentlemancer instances share one state file
    When instance A buries a Card
    Then instance B reflects the burial without restarting

  Scenario: A corrupt state file is an error, never a silent reset
    Given the state file contains unparseable content
    When agentlemancer starts
    Then it reports the file, what was expected, and what was found
    And it does not overwrite the file with empty tracking data

  Scenario: A state file from a newer agentlemancer is refused honestly
    Given the state file's schema version is newer than this agentlemancer supports
    When agentlemancer starts
    Then it reports the found and supported versions and suggests upgrading
