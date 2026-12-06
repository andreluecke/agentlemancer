Feature: Arrivals — Call, Slay, and where a pane lands
  Call and Slay (CONTEXT.md), and the placement every arrival carries (ADR-0004). The state
  decides the action; the key decides where it lands.

  The Portal arrival mode, the Shadowrealm, and refusal hints are in `portal.feature`
  (ADR-0005); "the default arrival" below means the right edge under `append-right` and the
  Portal under `portal`.

  Scenario: Call brings a living Session's pane here
    Given a live Card whose pane was verified this tick
    When the user Calls it
    Then that pane is moved to the default arrival for the configured mode
    And its agent keeps running, unsignalled and unrestarted
    And no second pane and no second Session appear

  Scenario: Call is a move, not a fresh Session
    Given a Busy Card whose agent is mid-answer
    When the user Calls it
    Then the same pane arrives, with its scrollback and its process intact
    And nothing is spawned

  Scenario: Call refuses a Dead Card and names the action that would work
    Given a Dead Card
    When the user attempts to Call it
    Then the action is refused with the reason shown
    And the reason offers Resurrect as the remedy

  Scenario: Call refuses a living Card whose pane was not verified this tick
    Given a live Card with no pane verified this tick
    When the user attempts to Call it
    Then the action is refused with the reason shown
    And no other Card's pane is moved instead

  Scenario Outline: the key decides the placement, for both verbs
    Given a <state> Card
    When the user presses "<key>"
    Then the pane arrives <where>

    Examples:
      | state | key       | where                                            |
      | live  | c         | at the default arrival                           |
      | live  | backspace | at the default arrival                           |
      | live  | t         | in a new tab of the necromancer's window          |
      | live  | w         | in a new OS window                                |
      | Dead  | c         | at the default arrival                           |
      | Dead  | backspace | at the default arrival                           |
      | Dead  | t         | in a new tab of the necromancer's window          |
      | Dead  | w         | in a new OS window                                |

  Scenario: an un-modified arrival lands at the right edge by default
    Given a Dead Card
    And the arrival mode is "append-right"
    When the user brings it here with backspace
    Then the resumed pane is appended at the right edge of the necromancer's window, full height

  Scenario: enter goes to the agent and never starts one
    Given a Dead Card
    When the user presses "enter"
    Then the action is refused with the reason shown
    And the reason offers Resurrect as the remedy
    And nothing is spawned — "I go to the agent" is one sentence, and this Card is not there

  Scenario: sending a Session somewhere takes the user along
    Given a live Card
    When the user sends it to a new tab
    Then the pane is moved to a new tab of the necromancer's window
    And that tab is brought to the front, so the user lands with it
    When the user sends another one to a new window instead
    Then that pane's new window is raised, best-effort, exactly as Jump raises one

  Scenario: right-click and ctrl+left-click both bring the Session here
    Given a live Card
    When the user right-clicks it
    Then the Card is selected and Called to the default arrival
    When the user ctrl+left-clicks it instead
    Then the same thing happens — both gestures are bound, because macOS synthesises one into
      the other only sometimes

  Scenario: a click selects, a second click arms, and a third goes to the agent
    Given a Dead Card that is not the selection
    When the user left-clicks it
    Then the Card is selected, not Armed, and no action is emitted
    When the user left-clicks the selected Card again
    Then the Card is Armed without emitting an action
    When the user left-clicks the same Armed Card again
    Then Jump is attempted and the Card is disarmed
    And the Dead Card's Jump is refused with the reason shown

  Scenario: sidebar arming can target a pane by focus, read from `list-clients` (ADR-0025's 2026-11-13 amendment)
    Given a Card is selected in the bare sidebar and a `list-clients` reading is `Known` when it is armed
    When the user presses "ctrl+t"
    Then that Card is Armed and named in the footer
    When the user next focuses an eligible pane that existed when arming began
    And a later `Known` `list-clients` reading, from a gather requested after the arming, names another pane
    Then the existing cast path brings the Armed Session to that pane
    And its previous occupant is Banished
    And a reading whose gather was requested before the arming, or an unreadable one, casts nothing
    And the oracle is green — Oracle: J17 `crates/agentlemancer-e2e/tests/bridge.rs` (`j17_the_arming_touch_is_a_known_reading_at_arming_and_another_known_pane_now`)

  Scenario: a refused focus target keeps the Session Armed
    Given a Card is Armed
    When the next focused pane is not eligible to be displaced
    Then the cast is refused naming the jobs in that pane
    And the Card remains Armed so the user can choose another target

  Scenario: sidebar arming is memory-only and layered
    Given a Card is Armed in the bare sidebar
    When the user presses "esc"
    Then the Card is disarmed before a flash is dismissed or a running Spell is cancelled
    And opening an overlay from the bare sidebar also disarms it

  Scenario Outline: the Summon overlay's commit key chooses where the fresh Session lands
    Given the Summon overlay is open on a chosen folder and harness
    When the user presses "<key>"
    Then the fresh Session is Summoned <where>

    Examples:
      | key   | where                                     |
      | enter | at the default arrival                    |
      | t     | in a new tab of the necromancer's window   |
      | w     | in a new OS window                        |

  Scenario: Slay asks before ending a living Session
    Given a Busy Card whose agent process this tick identified unambiguously
    When the user Slays it
    Then a confirmation is required
    And the question says the signal is SIGTERM and never SIGKILL
    And the question does not name a process id that will be revalidated when answered
    When the user confirms
    Then exactly that process is sent SIGTERM, once
    And the pane is not closed, and the Card is not untracked

  Scenario: declining the Slay confirmation changes nothing
    Given a Busy Card
    When the user Slays it and declines the confirmation
    Then nothing is signalled
    And the agent session keeps running unaffected

  Scenario: Slay reports that it asked, never that the agent has ended
    Given a Waiting Card whose agent process this tick identified unambiguously
    When the user Slays it and confirms
    Then the outcome says the agent was asked to end
    And the Card's state still comes from the next tick's observation, not from the request

  Scenario: an agent that ignores the signal is still shown as alive
    Given a Busy Card that was Slain
    And its agent has not exited
    When the next tick observes it
    Then the Card still shows a living state
    And nothing is escalated to SIGKILL

  Scenario: Slay refuses a Dead Card
    Given a Dead Card
    When the user attempts to Slay it
    Then the action is refused with the reason shown
    And the reason says its agent has already ended
    And no confirmation is asked

  Scenario Outline: Slay refuses whenever the process cannot be identified
    Given a live Card <situation>
    When the user attempts to Slay it
    Then the action is refused with the reason shown
    And the reason says the process cannot be identified
    And nothing is signalled

    Examples:
      | situation                                                       |
      | whose pane was not verified this tick                            |
      | whose verified pane reported no tty                              |
      | whose pane's tty holds no process of its own Harness       |
      | whose pane's tty holds two processes of its own Harness    |
      | observed in a tick whose process table could not be read whole   |
      | whose pane two Cards both correlated to                          |

  Scenario: a refused signal is surfaced, never guessed at
    Given a Slay the operating system refuses
    When the user confirms it
    Then the failure is surfaced with the operating system's own words
    And the user is told nothing was signalled

  Scenario: the key map is on screen and cannot drift from the bindings
    When the user presses "?"
    Then the key map is shown, listing Jump, Resurrect, Call, Slay, Bury, Rename and Summon
      by their own names
    And every key it lists is really bound
    And esc closes it

  Scenario: rename is on "r", and "R" does nothing at all
    Given a live Card
    When the user presses "r"
    Then the rename overlay opens on that Card
    When the user presses "R" instead
    Then nothing happens — a key that used to open a modal must not start doing something else

  Scenario: an inflated terminal size never lets the sidebar paint another pane
    Given the mux reports the sidebar's rectangle overlapping a same-tab neighbour
    When the sidebar draws or hit-tests a frame
    Then it uses only the columns before the neighbour as its draw limit
    And it reports the protection and its remedy once
    And deriving the limit uses the tick's existing pane listing, never a second mux call
