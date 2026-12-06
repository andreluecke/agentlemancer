Feature: Catalog and the Finder
  The Catalog is every Session persisted on the machine, across every Harness,
  including buried ones. The Finder is the overlay onto it: `f` for the whole Catalog,
  `shift+f` for one Crypt's folder.

  Scenario: The Catalog spans every Harness
    Given persisted Claude Code, opencode and omp Sessions exist
    When the user opens the Catalog
    Then Sessions from all three Harnesses are listed

  Scenario: Buried Sessions appear in the Catalog
    Given a buried Session
    When the user opens the Catalog
    Then the buried Session is listed

  Scenario: Search matches titles, aliases, and paths
    Given the user opens search with "f"
    When they type a fragment of a session title, a local alias, or a folder path
    Then matching Sessions are shown from the whole Catalog
    And a fragment of what a row is drawn as finds that row, whatever the title fell back to

  Scenario: A Finder card says what a Session is and where it stands
    Given the user opens the Finder with "f"
    Then each Session is one card of two lines
    And the first line shows its title and how long ago it was last active
    And the second line shows its state, its Raised or Buried badge, and its Harness
    And a Session whose harness records no activity stamp shows "?" rather than an age
    And a Session with no Card this tick reads Unknown, never Dead

  Scenario: The Finder is scoped to a Crypt
    Given the user highlights a Crypt
    When they press "shift+f", or click the "f" on that Crypt's header
    Then the Finder opens listing only Sessions in that Crypt's folder
    And the Crypt's own tag is shown in the Finder's title line
    And pressing backspace on an empty query widens it back to the whole Catalog
    And "esc" closes it

  Scenario: A buried Session is found and given a Card again
    Given a buried Session
    When the user finds it in the Finder and presses enter
    Then it is Raised, and its Card is back in the sidebar
    And nothing about the Session itself was touched
    And the Finder stays open with that row still selected, so several can be Raised in a row

  Scenario: Enter goes where the row can go
    Given the Finder is open
    When the user presses enter on a row that already has a Card
    Then agentlemancer Jumps to its pane and the Finder closes
    But on a row with no Card, enter Raises it and the Finder stays open

  Scenario: An unreadable Session is listed as skipped, not dropped
    Given one harness's session store contains an unreadable entry
    When the user opens the Catalog
    Then the readable Sessions are listed
    And the unreadable entry is reported as skipped with its location

  Scenario: A Raised Card whose folder is gone earns an honest Finder marker
    Given a Raised Card's folder no longer exists
    And the tick's repository probe answered that same folder
    When the user opens the Finder
    Then that row shows the gone-folder marker without another process probe
    But an unresolved repository probe records no present-or-missing fact
