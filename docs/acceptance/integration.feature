Feature: Integration install and uninstall
  Integrations are explicit user commands (Fail at Install Time, Not Session Time):
  validate first, show exactly what is written, abort untouched on anything unexpected,
  uninstall cleanly.

  Scenario: Install shows the plan before writing
    When the user runs "agentlemancer integration install claude"
    Then the exact files and content to be written are shown
    And nothing has been written yet

  Scenario: Install is aborted untouched on unexpected config
    Given the user's settings file contains something the installer does not recognize
    When the user runs "agentlemancer integration install claude"
    Then the install aborts reporting the file, what was expected, and what was found
    And the user's config is byte-for-byte unchanged

  Scenario: Install preserves unknown fields
    Given the user's settings file contains custom fields agentlemancer does not know
    When the install completes
    Then those custom fields are preserved unchanged

  Scenario: Install is idempotent
    Given the Claude Code Integration is already installed
    When the user runs "agentlemancer integration install claude"
    Then the config is unchanged
    And the user is told it was already installed

  Scenario: Uninstall removes exactly what install wrote
    Given the Integration was installed into a config that had prior content
    When the user runs "agentlemancer integration uninstall claude"
    Then everything install wrote is removed
    And the prior content is intact

  Scenario: Config drift between plan and apply aborts
    Given an install plan was shown
    And the config file changed before the user confirmed
    When apply runs
    Then it aborts untouched and asks the user to re-run install

  Scenario: An agentlemancer PreToolUse entry under the wrong matcher is refused, never migrated
    # ADR-0006: an agentlemancer entry found under PreToolUse in a matcher group whose matcher is
    # absent or different is drift install will not migrate around — moving it would be a
    # multi-step edit of another program's file, decided from a shape agentlemancer did not write.
    Given the user's settings file has an agentlemancer PreToolUse entry under a matcher other than "AskUserQuestion"
    When the user runs "agentlemancer integration install claude-code"
    Then the install aborts naming the matcher expected, the matcher found, and the remedy
    And the remedy is to uninstall and then install
    And the user's config is byte-for-byte unchanged

  # ADR-0011: opencode carries two Integrations — the server plugin and the generated TUI plugin
  # package — installed and removed by one command, as one plan.

  Scenario: Installing opencode plans three targets as one plan, package before tui.json
    When the user runs "agentlemancer integration install opencode"
    Then the plan shows the server plugin write, the TUI package's two files, and the tui.json
      edit that names that exact package
    And the TUI package's writes are shown before the tui.json write
    And nothing has been written yet

  Scenario: Installing opencode writes the package tree before tui.json
    Given the user confirms the opencode install plan
    When apply runs
    Then the TUI package directory holds a complete package.json and tui.js before tui.json is
      ever made to name it
    And in every partial state a crash could leave, opencode either sees a config naming
      nothing agentlemancer wrote, or a config naming a complete package — never a config naming a
      missing or half-written one

  Scenario: Installing opencode preserves the user's own tui.json settings
    Given the user's tui.json already sets a "theme" and "keybinds"
    When the user runs "agentlemancer integration install opencode"
    Then agentlemancer's absolute package path is added to the "plugin" array
    And the user's "theme" and "keybinds" are preserved byte-faithfully

  Scenario: Installing opencode targets tui.jsonc when only that file exists
    Given the user has a "tui.jsonc" but no "tui.json"
    When the user runs "agentlemancer integration install opencode"
    Then the merge is written into "tui.jsonc"
    And no "tui.json" is created

  Scenario: An unparseable tui.json aborts the whole opencode install untouched
    Given the user's tui.json is not valid JSON
    When the user runs "agentlemancer integration install opencode"
    Then the install aborts reporting the file, what was expected, and what was found
    And neither the TUI package nor the server plugin is written

  Scenario: A foreign file at the TUI package's path aborts the opencode install untouched
    Given something agentlemancer did not generate already occupies the TUI package's manifest path
    When the user runs "agentlemancer integration install opencode"
    Then the install aborts reporting the file, what was expected, and what was found
    And the user's file is left exactly where it is

  Scenario: Uninstalling opencode removes the tui.json entry before the package
    Given both opencode Integrations are installed
    When the user runs "agentlemancer integration uninstall opencode"
    Then agentlemancer's entry is removed from tui.json before the TUI package's files are removed
    And the server plugin is removed too
    And a tui.json that names none of agentlemancer's Sessions is left in place, with the user's own
      settings intact

  Scenario: Uninstalling opencode never rewrites a tui.json that holds no agentlemancer entry
    Given the user's tui.json has never named agentlemancer's package
    When the user runs "agentlemancer integration uninstall opencode"
    Then tui.json is byte-for-byte unchanged, not even reformatted

  Scenario: A tui.json that cannot be edited stops the opencode uninstall before anything is removed
    # The ordering invariant read in reverse: if the config edit cannot be attempted safely,
    # the package must not be removed either, or a stray entry could end up naming a hole.
    Given the user's tui.json is not valid JSON
    When the user runs "agentlemancer integration uninstall opencode"
    Then the uninstall aborts reporting the file, what was expected, and what was found
    And the TUI package and the server plugin are both left exactly where they are

  Scenario: The opencode TUI Integration reports the currently loaded Session
    Given the opencode TUI Integration is installed
    When opencode loads or its in-TUI Session picker switches Sessions
    Then the plugin reports that Session's identity, pane, and liveness without sending a message
    And a Session that is not explicitly Buried has a Card within the plugin's polling interval
    But an explicitly Buried Session remains buried until the user Raises it

  Scenario: Installing the WezTerm Integration writes only agentlemancer's module
    When the user runs "gentle integration install wezterm"
    Then the plan shows exactly one generated module under agentlemancer's config directory
    And the user's ".wezterm.lua" is never read, parsed, or written
    When the user confirms
    Then the module is installed
    And the command prints the two lines that load it and apply it to "config"

  Scenario: Foreign content at the WezTerm module path is refused untouched
    Given a file, directory, or symlink not generated by agentlemancer occupies the module path
    When the user runs "gentle integration install wezterm"
    Then installation is refused before anything is written
    And the foreign content remains untouched

  # Retired by ADR-0025's 2026-11-13 amendment: "The WezTerm module emits only changed focus gestures" required one
  # versioned focus record per change of a focused window's active pane in agentlemancer's feed. The module writes no
  # feed and the cockpit reads none; the scenario below replaces it.
  Scenario: The WezTerm module writes no focus feed and acts on a focus request only for a pane its own GUI hosts
    Given the generated module (bridge v6) is loaded by ".wezterm.lua"
    When a focused window's active pane changes, with and without a changed pane
    Then no file is written, no record is appended anywhere, and steady state performs no write
    And the module grants no liveness, Card, state, or reason
    When an `agentlemancer_focus` request arrives
    Then it does nothing unless its value starts with this install's token and `:` (ADR-0025's 2026-12-03 amendment)
    And it is acted on only when both the pane that sent it and the pane it names answer `get_domain_name() == 'local'`, judged in that order and failing closed
    And the oracle is green — Oracle: `crates/agentlemancer-e2e/tests/bridge_lua.rs` (`a_focused_window_s_status_update_writes_no_feed_and_only_heals`, `a_request_without_this_install_s_token_does_nothing`, `a_request_is_acted_on_only_when_its_source_and_its_target_are_both_hosted_by_the_gui`)

  Scenario: The WezTerm module heals an overlapping focused tab narrowly
    Given two unzoomed panes in the focused tab report intersecting rectangles
    When the generated module handles an update-status event outside fullscreen
    Then it nudges that window wider and restores it
    And the heal runs at most once per five seconds
    But it never resizes an unfocused or fullscreen window

  Scenario: WezTerm Integration diagnostics never overclaim
    When "gentle doctor" inspects the WezTerm Integration
    Then it reports the module and polling availability separately, and has no `feed:` row
    And a matching module is not called loaded
    And an installed older module (bridge v5 or earlier) is called outdated, never loaded
    And the oracle is green — Oracle: `crates/agentlemancer/tests/bridge_integration.rs` (`a19_doctor_names_the_module_and_has_no_feed_row`)
