Feature: Card actions
  Summon, Resurrect, Jump, Bury, Raise, Rename — CONTEXT.md vocabulary, executed against
  this-tick-verified panes only. Call and Slay, and where every arriving pane lands, are in
  `arrivals.feature`; the scenarios below say only *that* a pane is spawned, never where —
  placement is that file's subject (ADR-0004).

  Scenario: Summon starts a fresh Session
    When the user Summons a Claude Code agent in "~/proj"
    Then a new pane is spawned in "~/proj" running Claude Code
    And a new Card appears for the fresh Session

  Scenario: Resurrect resumes a Dead Session
    Given a Dead Card for a Claude Code Session in "~/proj"
    When the user Resurrects it
    Then a new pane is spawned in "~/proj" invoking that program's resume mechanism
    And the existing Card re-animates — no second Card appears

  Scenario: Resurrect falls back to the repository root when the folder is gone
    Given a Dead Card whose worktree folder no longer exists
    And its repository root still exists
    When the user Resurrects it
    Then the Session is resumed in the repository root

  Scenario: A spawned agent is found the way the user's own shell finds it
    Given "opencode" is on the user's login shell's PATH but not on the mux server's
    When the user Resurrects an opencode Session
    Then the pane runs the agent through the user's login shell, which the agent replaces
    And the process on that pane reports the agent's own command line, not the shell's

  Scenario: A configured program path replaces the resolution, not the shell
    Given `[programs] opencode` names an absolute path in config.toml
    When the user Resurrects an opencode Session
    Then that exact path is executed, still through the login shell

  Scenario: A word holding a single quote is spawned literally
    Given a Session whose id holds a single quote
    When the user Resurrects it
    Then the login-shell command line carries that id as one literal word, each quote escaped
    And the agent receives the id byte for byte

  Scenario: A command line that cannot be quoted safely is refused
    Given a word of the command line that holds a NUL byte
    When the user spawns it
    Then the action fails naming the word that could not be composed
    And nothing is spawned

  Scenario: Resurrect refuses a live card
    Given a Busy Card
    When the user attempts to Resurrect it
    Then the action is refused with the reason shown
    And nothing is spawned

  Scenario: Jump focuses the card's pane
    Given a live Card whose pane was verified this tick
    When the user Jumps to it
    Then that pane is focused

  Scenario: Jump refuses a Dead card
    Given a Dead Card
    When the user attempts to Jump to it
    Then the action is refused with the reason shown

  Scenario: Jump on a just-vanished pane fails cleanly
    Given a live Card whose pane closed after the last tick
    When the user Jumps to it
    Then the failure is surfaced honestly
    And no other pane is focused instead

  Scenario: Bury a Dead card
    Given a Dead Card
    When the user Buries it
    Then the Card disappears from the sidebar
    And the Session remains in the Catalog

  Scenario: Burying a live card is direct and undoable
    Given a Busy Card
    When the user Buries it
    Then the Card disappears from the sidebar
    And the agent session keeps running unaffected
    And no confirmation is asked
    And the Bury can be undone with "u"

  Scenario: Raise a buried Session again
    Given a buried Session in the Catalog
    When the user Raises it from the Catalog
    Then its Card reappears in the sidebar

  Scenario: Undo restores only the most recent successful Bury
    Given the user has successfully Buried a Card in this agentlemancer process
    When the user presses "u"
    Then the Card's previous standing is restored
    And pressing "u" again is refused because the one-step undo is spent
    And no undo survives an agentlemancer restart

  Scenario: A newer standing choice makes Bury undo stale
    Given the user Buried a Card and then changed that Session's standing another way
    When the user presses "u"
    Then the undo is refused
    And the newer standing is not overwritten

  Scenario: Burying the last Raised Card in a Chamber can offer archive
    Given a Dead Raised Card is the last Raised member of a linked-worktree Chamber, and no other Session in it is alive (ADR-0043)
    When the user Buries it
    Then the Card disappears without confirmation
    And a separate confirmation offers to remove that worktree, defaulting to No
    And declining leaves the worktree untouched while the Bury remains complete

  Scenario: Archive revalidates and lets git be the authority
    Given archive was offered after a Bury emptied a linked-worktree Chamber
    When the user accepts the archive confirmation
    Then the Chamber and detached-HEAD safety facts are derived again
    And an eligible worktree is removed with "git worktree remove" without force
    And the repository and branch remain
    But a detached HEAD with commits held by no ref is refused and the worktree survives
    And after the removal, or after git's refusal of it, u undoes nothing and the Card stays Buried (ADR-0043 supersedes ADR-0020 D12)
    And a removal that returns an error is reported as the listing and the folder show it, read back

  Scenario: Rename sets a local alias immediately
    Given a Card titled "native title"
    When the user renames it to "my alias"
    Then the Card shows "my alias"
    And the alias survives an agentlemancer restart

  Scenario: Rename asks the Harness to follow, and no Harness can today
    Given a Claude Code, opencode or omp Card
    When the user renames it to "my alias"
    Then the alias is saved before the Harness is asked to rename the Session
    And every adapter declines: Claude Code and omp have no native rename, and opencode's write-through is not implemented yet
    And no title is written into the Harness's own store
    And the Card still shows "my alias", and the outcome says that the local alias still applies

  Scenario: Failed write-through keeps the alias and surfaces the failure
    Given a Card whose program's native rename fails
    When the user renames it to "my alias"
    Then the Card still shows "my alias"
    And the write-through failure is surfaced, not hidden

  Scenario: Every displayed title is scrubbed at ingress
    Given a native title or local alias contains terminal controls or bidi-format characters
    When it enters a Card or Finder row
    Then those characters cannot reach the terminal
    And an alias that scrubs to nothing is absent, so the scrubbed native title is shown
    And persisted alias bytes and native Harness data remain verbatim
