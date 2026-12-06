Feature: Honest card states
  A Card is in exactly one of Dead, Busy, Waiting, Idle, Unknown, Done. The prime directive's
  second clause: never lie about state — Idle-when-Waiting is the cardinal sin.

  Scenario: No running process means Dead
    Given a Session is in the Catalog
    And no running process belongs to that Session
    When states are derived
    Then its Card is Dead

  Scenario: A fresh prompt-submit event with a live process means Busy
    Given a Session has a live process
    And a fresh UserPromptSubmit hook event for it
    When states are derived
    Then its Card is Busy

  Scenario: Waiting requires a fresh attention signal AND live-process corroboration
    Given a Session has a live process
    And a fresh Notification hook event asking for permission
    When states are derived
    Then its Card is Waiting

  Scenario: Waiting is never derived from a single stale signal
    Given a Session has a live process
    And its only attention signal is stale
    When states are derived
    Then its Card is not Waiting

  Scenario: A questionnaire is Waiting even though AskUserQuestion fires no Notification
    # ADR-0006: a Session showing the user a questionnaire is mid-turn — its newest edge would
    # otherwise be the UserPromptSubmit from before the turn began, and the Card would read Busy
    # while the agent sits on screen waiting for a human. PreToolUse is installed with the
    # matcher "AskUserQuestion" for exactly this signal.
    Given a Session has a live process
    And a fresh PreToolUse hook event naming the tool "AskUserQuestion"
    When states are derived
    Then its Card is Waiting

  Scenario: A PreToolUse for any other tool is liveness only, never Waiting
    # Classification is positive-recognition-only on the tool name (ADR-0006): a hand-edited
    # config that drops the matcher must degrade to noise, never fabricate a Waiting.
    Given a Session has a live process
    And a fresh PreToolUse hook event naming the tool "Bash"
    When states are derived
    Then its Card is not Waiting

  Scenario: A permission or plan-approval prompt is Waiting
    # ADR-0006: plan approval fires no Notification either — it fires PermissionRequest.
    Given a Session has a live process
    And a fresh PermissionRequest hook event for it
    When states are derived
    Then its Card is Waiting

  Scenario: Answering the questionnaire returns the Card to Busy
    Given a Session has a live process
    And a fresh PreToolUse hook event naming the tool "AskUserQuestion"
    And a fresher PostToolUse hook event for it naming a tool
    When states are derived
    Then its Card is Busy

  Scenario: A PostToolUse heartbeat keeps a working Session's Busy claim young
    # ADR-0006: PostToolUse fires on every tool call, so a Session's freshest signal becomes "the
    # last tool call" rather than "when the turn started" — the same freshness window
    # UserPromptSubmit uses, deliberately, because the interval between tool calls is unbounded
    # by design and those are precisely the stretches where Busy is most certainly true.
    Given a Session has a live process
    And a UserPromptSubmit hook event for it older than the freshness window
    And a fresh PostToolUse hook event for it naming a tool
    When states are derived
    Then its Card is Busy

  Scenario: A corroborating status file can no longer contradict a fresh hook report
    # ADR-0006, "Rule S gains standing": the hook fold is a Reported claim — the harness
    # reporting a transition it just made. A corroborating source (a status file's own "busy"
    # field, read on a schedule agentlemancer does not control) may support that claim but never
    # contradict it, which closes a flap between Idle and Unknown.
    Given a Session has a live process
    And a fresh Stop hook event for it
    And a corroborating status file that still says the Session is busy
    When states are derived
    Then its Card is Idle

  Scenario: An Unknown Card whose pane shows a permission dialog is Waiting
    # ADR-0013: a Session started before the Integration was installed has no hook that could
    # report a permission prompt, so the one place the truth is written is the pane itself. Screen
    # text is Corroborating evidence (ADR-0006's standing) and its only licence is this one
    # transition, reason-bearing so the user can check the claim by walking to that pane.
    Given a Session has a live process
    And no hook event and no activity hint says what it is doing
    And its pane was verified this tick
    And that pane's visible text is the captured Claude Code permission dialog
    When states are derived
    Then its Card is Waiting
    And the reason beside the state reads "screen"

  Scenario: A screen that matches nothing changes nothing at all
    # Absence proves nothing: an unrecognized screen is not a claim that no human is being asked,
    # so it downgrades nothing and asserts nothing. It is also what a future Claude Code whose
    # dialog is reworded produces — the channel rots into silence, never into a wrong state.
    Given a Session has a live process
    And no hook event and no activity hint says what it is doing
    And its pane was verified this tick
    And that pane's visible text is an ordinary shell prompt
    When states are derived
    Then its Card is Unknown
    And no state was fabricated from what could not be seen

  Scenario: A screen never contradicts what the hooks reported
    Given a Session has a live process
    And a fresh Stop hook event for it
    And that Session's pane is showing the captured permission dialog
    When states are derived
    Then its Card is Idle

  Scenario: A screen never settles a disagreement between two sources
    # A screen fills silence; it neither outranks a report nor breaks a tie between two. This
    # Unknown is not "nothing was heard" — it is two fresh claims of equal standing that
    # contradict each other, and answering that with a third, weaker source would erase the
    # disagreement from the only surface a user can see it on.
    Given a Session has a live process
    And two fresh sources of equal standing claim different things about it
    And its pane is showing the captured permission dialog
    When states are derived
    Then its Card is Unknown
    And the reason beside the state still reads "sources disagree"

  Scenario: One dialog in a contested pane corroborates neither claimant
    # A pane two Cards both correlate to belongs to neither of them, so the one question asked
    # once in it must summon a human on neither Card.
    Given two Sessions whose panes resolve to the same pane
    And that pane is showing the captured permission dialog
    When states are derived
    Then neither Card is Waiting
    And neither Card names a screen as its reason

  Scenario: The dialog leaving the screen takes the Waiting with it
    # Nothing about a screen is remembered. The corroboration was the state's whole basis, so it
    # expires with the dialog rather than sticking.
    Given a Card that reads Waiting only because its pane showed a permission dialog
    When the dialog is answered and the pane shows something else
    And states are derived again
    Then its Card is Unknown

  Scenario: Only a Card that could be moved by a screen is ever worth a process spawn
    # One read is one `wezterm cli get-text`, so the gate is measured before the spawn, never
    # after it (ADR-0013): a Busy, Waiting, Idle or Dead Card, a Card with no verified pane, and
    # any opencode Card — whose waiting screen has never been captured — are not read at all.
    Given a tick whose Cards are all Busy, Idle, Dead, or paneless
    When states are derived
    Then no pane's screen was read

  Scenario: A pane whose screen could not be read costs the Card nothing
    Given a Session has a live process
    And no hook event and no activity hint says what it is doing
    And its pane closed between verification and the read
    When states are derived
    Then its Card is Unknown
    And no state was fabricated from what could not be seen

  Scenario: A fresh Stop event with a live process means Idle
    Given a Session has a live process
    And a fresh Stop hook event for it
    When states are derived
    Then its Card is Idle

  Scenario: A quit agent whose pane stays open stops claiming Idle
    Given a Session whose Harness sends no exit event
    And a fresh idle event for it naming a pane that is still open
    And the only process on that pane's tty is a login shell
    And the process table, the mux, and the harness's store were all readable
    When states are derived
    Then its Card is not Idle
    And its Card is Dead
    And its Card offers no pane to act on

  Scenario: An unreadable process table keeps an occupied pane alive
    Given a Session whose Harness sends no exit event
    And a fresh idle event for it naming a pane that is still open
    And the process table could not be read in full
    When states are derived
    Then its Card is Idle
    And no state was fabricated from what could not be seen

  Scenario: An idle session stays actionable after its pane claim expires
    # An idle agent emits nothing by definition, and a harness whose store never names a pid has
    # no second channel that could refresh the claim — so without this the Card would refuse Jump
    # and Call forever while honestly reporting Idle.
    Given a Session whose Harness sends no exit event
    And an idle event for it naming a pane, two hours old
    And that pane is still open in the folder the event named
    And a process of that Session's own Harness is on that pane's tty
    And the process table, the mux, and the harness's store were all readable
    And no other Session claims that pane more recently
    When states are derived
    Then its Card is Idle
    And its Card offers a pane to act on
    And the user can Jump to it and Call it

  Scenario: A re-earned pane lets the user Jump and Call, but never Slay
    # The re-earned claim above corroborates this Session's *harness* sitting on that pane's tty,
    # never the Session itself — attribution cannot tell two Sessions of one harness apart. A
    # mis-targeted Jump or Call is visible and undoable; a mis-targeted Slay is not, so the pane
    # this scenario re-earns is never allowed to name a process to signal.
    Given a Session whose Harness sends no exit event
    And an idle event for it naming a pane, two hours old
    And that pane is still open in the folder the event named
    And a process of that Session's own Harness is on that pane's tty
    And the process table, the mux, and the harness's store were all readable
    And no other Session claims that pane more recently
    When states are derived
    Then its Card is Idle
    And its Card offers a pane to act on
    And the user can Jump to it and Call it
    And Slay refuses with no attributable process

  Scenario: An expired pane claim is not re-earned by bare occupancy
    # Deliberately stricter than the liveness rule, which treats a nested multiplexer's client as
    # a reason not to call the Session dead: a tmux client on the tty is no evidence that this
    # Session's agent is in that pane, and acting on the wrong terminal is the failure that costs.
    Given a Session whose Harness sends no exit event
    And an idle event for it naming a pane, two hours old
    And the only process on that pane's tty is a terminal-session forwarder
    When states are derived
    Then its Card is Idle
    And its Card offers no pane to act on

  Scenario: Alive but without sufficient signals means Unknown, never a guess
    Given a Session has a live process
    And the hook Integration is not installed
    And no corroborating signal is fresh
    When states are derived
    Then its Card is Unknown

  Scenario: A parse failure of another harness's file never fabricates a state
    Given a Session has a live process
    And its corroborating status file is unreadable garbage
    When states are derived
    Then its Card is Unknown
    And the unreadable file is recorded as a degradation
    And agentlemancer has not crashed

  Scenario Outline: Derivation is deterministic and order-tolerant
    Given a fixed set of observations and hook events
    When states are derived from them in <ordering> order with <duplication>
    Then the derived states are identical to the reference derivation

    Examples:
      | ordering | duplication      |
      | original | no duplicates    |
      | shuffled | no duplicates    |
      | shuffled | some duplicated  |
