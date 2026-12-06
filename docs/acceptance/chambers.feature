Feature: Crypts
  One collapsible section per project (ADR-0031). Every git worktree is a Chamber within its
  repository's Crypt, observed from git and drawn as a row with its Cards under it. Order is a
  function of observations; there are no manual moves.

  Scenario: Cards group by repository root
    Given two Sessions started in "~/proj/src" and "~/proj/docs"
    And "~/proj" is a git repository
    When the sidebar renders
    Then both Cards are in the "proj" Crypt

  Scenario: Each worktree is a row, and its Cards sit under it
    Given "~/proj" is a git repository
    And "~/worktrees/proj-fix" is a worktree of "~/proj" on branch "fix"
    And Idle Sessions are running in "~/proj" and in "~/worktrees/proj-fix"
    When the sidebar renders
    Then the "proj" Crypt draws a "⌂ main" row with the main checkout's Card under it
    And a "ψ proj-fix" row with the worktree's Card under it (a Waiting, Done or Busy one is also copied into its section — ADR-0037)
    And each worktree row draws its development · review · merge cells, `✎` when it has uncommitted changes and, while it is folded, its agent glyphs, right of its name (ADR-0035, ADR-0037; the base branch's own row draws no cells)
    And the worktree's Card does not draw its "proj-fix/fix" worktree badge

  Scenario: A non-repository folder is its own Crypt
    Given a Session started in "~/scratch" which is not a git repository
    When the sidebar renders
    Then the Card is in a Crypt for "~/scratch"

  Scenario: Crypt order is a function of observations
    Given a git project "gamma" and plain-folder projects "beta" and "alpha"
    And an old state file recorded them in the order "beta", "gamma", "alpha"
    When the sidebar renders
    Then the Crypts appear in the order "gamma", "alpha", "beta"
    And the recorded order is saved back unchanged, with new Crypts appended

  Scenario: Collapsing a Crypt persists
    Given the "alpha" Crypt is expanded
    When the user collapses "alpha"
    And agentlemancer is restarted
    Then the "alpha" Crypt is collapsed

  Scenario: There are no manual moves
    Given a Card is selected
    When the user presses Shift+Up or Shift+Down
    Then nothing happens

  Scenario: Every worktree has its own row, even with one Card
    Given one Session is Raised in a linked worktree
    When the sidebar renders
    Then that worktree has its own row under the project header, its `ψ` at column 3, after its armed-mark slot and its fold arrow's column
    And its agent row's glyph is indented five cells, past the worktree row's glyph and the Lineage arrow's column, at every supported width
    And keyboard navigation stops on the row, a click selects it, a click on the already
      selected row arms it, and a click on the armed row goes to the worktree (ADR-0037)

  Scenario: Chamber identity is the worktree toplevel path
    Given two linked worktrees "/w/team-a/fix" and "/w/team-b/fix" of one repository
    When the sidebar renders
    Then they are two distinct rows, each with its own Cards
    And each row is labeled with the shortest tail of its path the other does not end with,
      "team-a/fix" and "team-b/fix"

  Scenario: A worktree's branch comes from git, never from its Cards
    Given two Cards in one linked worktree report different branches
    When the sidebar renders
    Then the worktree row names its folder and no branch
    And "i" on the row shows the branch git's worktree listing names for it, or "none named by a
      listing" when the listing names none

  Scenario: Chambers follow observations without adding persisted state
    Given several worktrees and the main checkout share a Crypt
    When the sidebar renders
    Then the main checkout comes first, then the worktrees newest first, then those with no
      creation time by path
    And each worktree's Cards are ordered by displayed title
    And the derived arrangement writes no new state

  # Lineage — ADR-0012. A fork with copy leaves the old Session behind as a real, resumable
  # Card; the sidebar shows one Card per lineage head and folds the dead ancestors behind it.

  Scenario: A dead ancestor folds behind its head
    Given Session "child" was proven to continue Session "parent"
    And "parent" is Dead
    When the sidebar renders
    Then only "child" has a row of its own
    And "child" is badged "lineage: 1"

  Scenario: The fold opens and closes, and the choice persists
    Given "child" has one ancestor folded behind it
    And "child"'s agent row is selected
    When the user presses space, or clicks the arrow on "child"'s agent row
    Then "parent" appears on one line under "child", badged "superseded"
    And agentlemancer is restarted
    Then the fold is still open

  Scenario: A living ancestor is never hidden
    Given Session "child" was proven to continue Session "parent"
    And "parent" is Waiting
    When the sidebar renders
    Then "parent" has its own full Card reading "Waiting", badged "superseded"
    And "child" carries no lineage badge, because it is hiding nothing

  Scenario: A buried ancestor is neither folded nor counted
    Given Session "child" was proven to continue Session "parent"
    And the user buried "parent"
    When the sidebar renders
    Then "parent" has no row anywhere in the sidebar
    And "child" carries no lineage badge
    And "parent" is still found in the Finder, badged "buried"

  Scenario: A Session that only shares an id is not a continuation
    Given Session "cleared" states Session "original"'s id on its opening records
    And the two files share no record uuid
    When the sidebar renders
    Then "original" and "cleared" each have their own Card
    And neither is badged "superseded"

  Scenario: An ancestor whose transcript was reaped
    Given Session "child" names a predecessor whose file no longer exists
    When the sidebar renders
    Then "child" has its own Card and nothing is folded behind it
    And no error is reported, because a reaped transcript is the normal case
