Feature: The Portal, the Shadowrealm, and refusals that teach once
  ADR-0005, and ADR-0009's 2026-08-10 addendum. One designated pane is where arrivals land;
  whatever was there is Banished to the Shadowrealm — the `WezTerm` **workspace** named
  `shadowrealm` — alive, still working, and genuinely out of sight: `WezTerm` draws exactly one
  workspace at a time, so a window in another one is not drawn at all. Being in the Shadowrealm is
  an **observation**, read off the `workspace` every pane listing already carries — nothing is
  remembered, nothing is adopted, and the tab title agentlemancer still writes there is a courtesy for a
  user who visits, never read back. And a refused action explains itself once per kind, then only
  shakes.

  Mechanics cited below (region inheritance, the orphaning hazard, what does and does not
  activate a tab, and the workspace mechanics) are the verified findings of
  `crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs` and `crates/agentlemancer-e2e/tests/workspace_hiding_mechanics.rs`,
  not assumptions.

  Background:
    Given `arrivals.mode` is "portal"

  # --- designating the Portal ---------------------------------------------------------------

  Scenario: the Portal is designated by running `gentle portal` in the pane
    When the user runs "gentle portal" inside the pane they want
    Then that pane is recorded as the Portal
    And the record survives an agentlemancer restart, for as long as WezTerm keeps the pane

  Scenario: the Portal is designated by naming the pane outright
    When the user runs "gentle portal 12"
    Then pane 12 is recorded as the Portal
    And the explicit argument wins over $WEZTERM_PANE, because a WezTerm keybinding's Lua
      callback runs outside any pane and has no $WEZTERM_PANE to read

  Scenario: neither form is available
    Given $WEZTERM_PANE is not set
    When the user runs "gentle portal" with no argument
    Then the command refuses, naming both ways to designate a Portal
    And nothing is recorded

  Scenario: the Portal is designated from the sidebar
    When the user presses "p"
    Then a picker lists every pane this tick observed, with its tab, its folder, and who lives
      there — a program attributed to a process on its tty, or a tracked Card's own title,
      whichever is the stronger identifier
    And a pane with none of those known says so rather than showing a plausible one
    And the footer names `gentle portal` as the primary way to designate a Portal
    When the user selects one and presses enter
    Then that pane is recorded as the Portal
    And no Session is touched, because a pane is not a Card

  Scenario: the picker never designates a pane the screen no longer shows
    Given the picker is open
    And the highlighted pane has closed since it opened
    When the user presses enter
    Then nothing is designated

  # --- the rotation -----------------------------------------------------------------------

  Scenario: an arrival takes the Portal and Banishes whoever was there
    Given a pane is designated as the Portal
    And a Session's pane occupies it
    When the user brings another Session here
    Then the arriving pane inherits the Portal's exact region
    And the previous occupant's pane is moved to the Shadowrealm workspace
    And that agent keeps running, unsignalled, unrestarted, and untold
    And the arriving pane becomes the new Portal
    And the arrival operation itself moves or resizes no pane anywhere else in the window
    But the opt-in WezTerm Integration may separately nudge and restore an overlapping focused tab

  Scenario: the Shadowrealm is made once and joined thereafter
    Given nothing has been Banished yet
    When the first arrival rotates through the Portal
    Then a hidden window in the shadowrealm workspace is made for the displaced pane, titled
      "shadowrealm" as a courtesy
    When a second arrival rotates through the Portal
    Then the second displaced pane joins that same hidden window, in a tab of its own
    And no second hidden window is made

  Scenario: the Shadowrealm is decided fresh every time, nothing remembered
    Given several hidden windows already hold banished panes
    When the next arrival rotates through the Portal
    Then the decision is made from one fresh listing of this tick's own panes
    And the displaced pane joins the oldest hidden window, the one with the lowest window id
    And no id from an earlier tick is trusted to still mean the same thing

  Scenario: a Session is brought back out of the Shadowrealm the same way it went in
    Given a Card badged "shadowrealm"
    When the user brings it here
    Then its pane takes the Portal, and its workspace reverts to the default one
    And the pane that was the Portal goes to the Shadowrealm workspace in its place

  Scenario: banishing never moves the user
    When an arrival rotates through the Portal
    Then the tab the user is looking at does not change
    And no tab-activating command is issued for the banish half of the rotation

  Scenario: a move that would orphan a pane is never issued
    Given the pane to be moved is already in the destination pane's tab
    When the rotation reaches that step
    Then nothing is attempted
    And the failure says nothing was attempted, because WezTerm tears the pane out of its tab
      as a side effect of refusing such a move

  Scenario: the Shadowrealm is truly out of sight
    Given a pane has been Banished
    Then no new tab-bar entry appears in the window the user is looking at
    And no window is raised and no focus is stolen
    And the hidden window holding it is not drawn at all, because WezTerm draws exactly one
      workspace at a time

  # --- honest fall-backs ------------------------------------------------------------------

  Scenario: no Portal has been designated yet
    Given no pane is designated as the Portal
    When the user brings a Session here
    Then the pane arrives at the right edge instead
    And a notice says the mode is not working and names both ways to designate a Portal

  Scenario: the designated Portal pane is gone
    Given a pane is designated as the Portal
    And that pane has since closed
    When the user brings a Session here
    Then the pane arrives at the right edge instead
    And a notice names the remedy
    And no other pane is chosen as the Portal

  Scenario: sending a Session somewhere is never rotated
    Given a pane is designated as the Portal
    When the user sends a Session to a new tab or a new window
    Then it goes there, and the Portal is untouched

  # --- the badge --------------------------------------------------------------------------

  Scenario: a Card whose pane is banished is badged
    Given a Session's pane is in the Shadowrealm
    Then its Card shows the badge "shadowrealm"

  Scenario: the badge is never a state
    Given a Waiting Session whose pane is in the Shadowrealm
    Then its Card still shows Waiting
    And the badge sits beside the state label, never in place of it

  Scenario: Jump refuses a banished Card and names the gesture that works
    Given a Card badged "shadowrealm"
    When the user presses "enter"
    Then the action is refused with the reason shown
    And the reason offers the come-here gesture as the remedy

  Scenario: the badge disappears when the pane's workspace reverts
    Given a Card badged "shadowrealm"
    When the user's own WezTerm binding moves that pane back to the default workspace by hand
    Then the next tick shows the Card unbadged
    And nothing about its state changed

  # --- releasing the Shadowrealm ------------------------------------------------------------

  Scenario: releasing the Shadowrealm with something banished
    Given at least one pane is in the Shadowrealm workspace
    When the user runs "gentle shadowrealm release"
    Then every hidden window is renamed back into the default workspace, panes untouched
    And the command reports which panes and windows were released, from the listing it took
      before the rename

  Scenario: releasing the Shadowrealm with nothing banished
    Given no pane is in the Shadowrealm workspace
    When the user runs "gentle shadowrealm release"
    Then the command reports that nothing was banished
    And no rename is attempted at all, because renaming a workspace that does not exist would
      exit zero and change nothing, which must never be read as a release that happened

  # --- refusal hints ----------------------------------------------------------------------

  Scenario: a refusal explains itself the first time
    Given `hints` is "once"
    And no refusal of this kind has been shown before
    When an action is refused
    Then the full reason, with its remedy, is shown
    And the refused Card shakes

  # Amended by ADR-0005's 2026-11-15 amendment: the hint gates the words only of a refusal
  # whose shake is ACKNOWLEDGED — a painted frame in which the shake's target is drawn displaced, on a surface that draws
  # shakes. A refusal that shakes nothing (names no Card and is not a refused `h`), whose shake could not start, or whose
  # shake no painted frame displaced shows its words every time in every mode; the scenarios below are the acknowledged case.
  # The not-acknowledged cases are keystroke-focus-motion.feature's.

  Scenario: the same kind of refusal is quiet afterwards when its shake is acknowledged
    Given `hints` is "once"
    And a refusal of this kind has already been shown
    And the animation is on, the pane is focused and the refused Card's row is drawn displaced in a painted frame
    When the same kind of action is refused, on any Card
    Then the refused Card shakes
    And no message is shown — the rule was taught, and the shake still says it did nothing

  Scenario: a different kind of refusal still teaches
    Given `hints` is "once"
    And the "cannot Jump to a Dead Card" refusal has already been shown
    When an action is refused for a different reason
    Then that reason is shown in full

  Scenario Outline: the mode decides the words of an acknowledged shake, never whether anything is shown
    Given `hints` is "<mode>"
    And the refused Card's shake is acknowledged by a painted, displaced frame
    When an action is refused
    Then the refused Card shakes
    And the reason is <shown>

    Examples:
      | mode   | shown                      |
      | once   | shown the first time only  |
      | always | shown every time           |
      | never  | never shown                |

  Scenario Outline: a refusal whose shake is not acknowledged shows its words in every mode
    Given `hints` is "<mode>"
    And the refusal's kind has already been shown
    When an action is refused that shakes nothing, whose shake could not start, or whose shake no painted frame displaced
    Then the reason is shown in full, every time

    Examples:
      | mode   |
      | once   |
      | always |
      | never  |

  Scenario: degradation notices are never affected by the hint mode
    Given `hints` is "never"
    And the mux cannot be read
    Then the degradation notice is shown in full, for as long as its cause lasts

  Scenario: the hints can be forgotten
    When the user runs "gentle hints reset"
    Then every kind of refusal explains itself in full once more
    And losing the file by any other means has exactly the same effect, because it is not a
      one-way door

  Scenario: the shake is bounded and terminal-honest
    When an action is refused
    Then the Card's two content lines move by one column, alternating, over a fixed few frames
    And then the animation is over
    And a frame that could not be drawn simply ends it early, rather than leaving it running
