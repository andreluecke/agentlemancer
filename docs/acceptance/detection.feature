Feature: Detecting running agents
  agentlemancer is an external observer (ADR-0001): it discovers Harnesses running in
  WezTerm panes by polling, without hosting them. Observation itself never touches an
  observed process or pane; the explicit user commands that deliberately do — Call's pane
  move, Slay's SIGTERM — are specified in arrivals.feature, not here (ADR-0004).

  Background:
    Given agentlemancer is running in a WezTerm pane

  Scenario: A running Claude Code session gets a Card automatically
    Given a Claude Code session is running in another pane
    When the next poll tick completes
    Then a Card exists for that Session
    And the Card is tracked automatically
    And the Card shows the Claude Code harness symbol

  Scenario: A running opencode session gets a Card automatically
    Given an opencode session is running in another pane
    When the next poll tick completes
    Then a Card exists for that Session
    And the Card shows the opencode harness symbol

  Scenario: Cards are 1:1 with Sessions
    Given a Claude Code session is running in another pane
    And that Session already has a Card
    When the next poll tick completes
    Then there is still exactly one Card for that Session

  Scenario: A fresh invocation is a fresh Card
    Given a Card exists for a Dead Session in folder "~/proj"
    When a brand-new agent is started in "~/proj"
    Then a second Card appears for the new Session
    And the Dead Session's Card is unchanged

  Scenario: agentlemancer's observation never touches the observed
    # Passive polling only, per this feature's own narrative — Call and Slay are explicit
    # user commands specified in arrivals.feature, not exercised here.
    Given agent sessions are running in other panes
    When agentlemancer is killed
    Then every observed agent session continues unaffected

  Scenario: WezTerm CLI failure degrades honestly
    Given "wezterm cli list" fails on this tick
    When the tick completes
    Then the previous card list remains visible
    And a degradation notice is surfaced
    And no card state was fabricated
