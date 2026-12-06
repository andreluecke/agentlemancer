# The command line

The package builds two binaries, `agentlemancer` and `gentle`. They are the same program: `gentle` is
the short name for typing at a prompt ([ADR-0060](adr/0060-the-short-binary-is-gentle.md)). Run with no
arguments (or `run`), either one starts the sidebar. `gentle --help` prints the whole grammar.

| Command | What it does |
|---|---|
| `gentle` or `gentle run` | the sidebar |
| `gentle integration install <claude\|opencode\|omp\|wezterm> [--yes]` | install an [Integration](#integrations) |
| `gentle integration uninstall <claude\|opencode\|omp\|wezterm> [--yes]` | remove one |
| `gentle doctor [--explain <session-id-prefix>] [--full]` | [diagnose](#doctor) a live setup, read-only |
| `gentle portal [<pane-id>]` | designate the [Portal](#the-portal-and-the-shadowrealm) |
| `gentle raise [<pane-id>]` | give a Card to the Session living in a pane ([Raise](#raise)) |
| `gentle project <add\|hide\|unhide> <path>` | keep, hide or unhide a [project](worktrees.md#projects) |
| `gentle worktree add <name> [--new] [--from <ref>]` | [create a worktree](worktrees.md#from-the-command-line) |
| `gentle worktree remove <path> [--delete-branch]` | [remove a worktree](worktrees.md#removing-a-worktree) |
| `gentle summon <claude\|opencode\|omp> <folder> [--tab]` | [start an agent](worktrees.md#summon-lands-with-the-worktree) in a folder |
| `gentle spell new <name>` | write a commented [Spell file](spells.md#writing-and-checking-spell-files) reference |
| `gentle spell check [<file>]` | check one Spell, or all of them, without running anything |
| `gentle hints reset` | make every [refusal](#refusal-hints) explain itself once more |
| `gentle shadowrealm release` | bring every banished pane back into view ([below](#the-portal-and-the-shadowrealm)) |
| `gentle --help`, `gentle --version` | |

`agentlemancer hook <claude|opencode|omp>` also exists: it is the reporter the installed Integrations
run. It reads one event from stdin, appends it to agentlemancer's event log and always exits 0. It is
never run by hand.

## Integrations

Integrations are optional and installed explicitly; nothing is installed silently
([ADR-0002](adr/0002-hooks-on-disk-state-detection.md)). The Harness Integrations (`claude`, `opencode`,
`omp`) install hooks, a plugin or an extension that report events to agentlemancer; without them most
states read Unknown. The `wezterm` Integration installs a Lua module (the *bridge*).

- `integration install` validates and plans first. When the plan has writes, it shows every file and its
  exact new content, asks for confirmation, and aborts untouched on anything it does not recognize. An
  Integration that is already installed is reported without a prompt.
- `integration uninstall` explains in prose what it will remove, asks for confirmation, then removes only
  agentlemancer's own marked artifacts. It has no byte-for-byte preview.
- `--yes` (or `-y`) answers the confirmation in advance; the plan is still printed.

**The installed hooks record absolute paths**: the path of the binary that ran the install, and
agentlemancer's data directory. If you move or delete that binary, or change
`AGENTLEMANCER_DATA_DIR`, run the installs again. `gentle doctor` shows each Integration's hook binary
and says when it is missing.

Claude Code, opencode and omp load an Integration when they start (Claude Code reads its hooks when a
session starts). An agent that was already running when you installed one reports nothing through it
until you restart it.

### What each Integration writes

| Integration | What it writes |
|---|---|
| `claude` | One hook entry for each of eight Claude Code hook events (`SessionStart`, `UserPromptSubmit`, `Stop`, `SessionEnd`, `Notification`, `PostToolUse`, `PreToolUse`, `PermissionRequest`), merged into Claude Code's `settings.json`: `$CLAUDE_CONFIG_DIR/settings.json` when that variable is an absolute path, else `~/.claude/settings.json`. Your other settings are kept. |
| `opencode` | The server plugin `agentlemancer.js` in opencode's plugin directory, `$XDG_CONFIG_HOME/opencode/plugins/`, else `~/.config/opencode/plugins/`. A TUI plugin package (`package.json`, `tui.js`) in `integrations/opencode-tui/` under agentlemancer's data directory. One entry pointing at that package in the `plugin` array of opencode's `tui.json` (or `tui.jsonc` when only that exists) in the same config directory; without either, it creates `tui.json`. |
| `omp` | The extension `extensions/agentlemancer.js` in omp's agent directory, `$PI_CODING_AGENT_DIR` when that variable is an absolute path, else `~/.omp/agent`. |
| `wezterm` | The module `wezterm/agentlemancer-bridge.lua` in agentlemancer's config directory, readable only by you. It never edits `.wezterm.lua` ([below](#the-wezterm-bridge)). |

### The WezTerm bridge

`gentle integration install wezterm` writes agentlemancer's generated module,
`agentlemancer-bridge.lua`, under `wezterm/` in agentlemancer's own config directory. It never edits
`.wezterm.lua`; it prints the two lines to add there yourself, the first with the module's resolved path:

```lua
local agentlemancer_bridge = dofile('<module path>')
agentlemancer_bridge.apply_to_config(config)
```

Reload WezTerm after adding them. The bridge supplies no Session state, liveness or focus events (focus
is read from `wezterm cli list-clients`, which also sees other tabs and windows). What it does
([ADR-0025](adr/0025-the-lua-bridge.md)):

- It repairs overlapping panes' geometry.
- It lets a Jump raise a pane's window when that pane is in another WezTerm window, which `wezterm cli`
  cannot do on Wayland ([ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)). Without it such
  a Jump says it cannot.
- On niri it can raise the window through niri itself once your window titles carry agentlemancer's
  marker ([ADR-0038](adr/0038-bridge-v3-raises-a-window-on-niri.md)). Write the second line as
  `agentlemancer_bridge.apply_to_config(config, { niri_titles = true })`, or, if your config has its own
  `format-window-title` handler, end it with
  `return agentlemancer_bridge.window_title(tab, pane, tabs, panes, config, title)` (see
  [the Lua bridge in wezterm.md](wezterm.md#the-lua-bridge-raising-another-window-on-a-jump)).
- It raises only a pane the GUI itself hosts (not one of a `wezterm connect` client's panes, whose ids
  are the server's). The Jump then says what the client reports, "its client reports that pane focused"
  or "its client does not report that pane focused", and never that the window was raised.
- Since bridge version 6 the module carries a random per-install token and is written readable only by
  you (mode `0600`). It acts only on a raise request that carries that token, so bytes printed into a
  pane (a remote host's output, a hostile file) cannot switch your active pane (the 2026-12-03
  amendments of [ADR-0025](adr/0025-the-lua-bridge.md) and
  [ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)).

`gentle doctor` reports an older module as `outdated`; `gentle integration install wezterm` upgrades it
in place. A module that is neither this build's nor an older agentlemancer's (hand-edited, from a newer
build, or another program's file) reads `differs`. Install rewrites such a file when it carries
agentlemancer's marker line, and refuses one that does not.

More WezTerm keybindings and snippets are in [wezterm.md](wezterm.md):
[a sidebar toggle](wezterm.md#open-and-toggle-the-sidebar), [a Portal key](wezterm.md#the-portal-key)
and [`gentle raise` on a key](wezterm.md#the-raise-key).

## Doctor

```sh
gentle doctor
gentle doctor --explain <session-prefix>
gentle doctor --full
```

`doctor` runs one observation pass without the sidebar and prints every input and verdict: panes,
processes, each Harness's catalog, event files, the tracking store, the Integrations, the ledger, the
Spells and the resulting Cards. It is read-only, safe to run at any time, and always exits 0; a degraded
reading (a mux that does not answer, an unreadable store) is printed as a finding, not a failure.

By default the Catalog and event-file sections print summary counts, because a machine with weeks of
history would otherwise print thousands of lines. `--full` prints every session and file; `--explain
<prefix>` filters and expands the report to the sessions whose id starts with `<prefix>`.

## The Portal and the Shadowrealm

**Arrivals.** Call and Resurrect bring an agent to you. By default (`[arrivals] mode = "append-right"`)
it lands at the right edge of your window. Under `mode = "portal"` it lands in the **Portal**, one pane
you designate ([ADR-0005](adr/0005-focus-slot-shadowrealm-and-refusal-hints.md)).

**Designating the Portal.** Run `gentle portal` in the pane you want (with no argument it reads
`$WEZTERM_PANE`), pass a pane id, or press `p` in the sidebar to pick one. The choice is always explicit,
never inferred from whichever pane happened to be active. Day to day, a WezTerm keybinding is the easiest
way: see [the Portal key](wezterm.md#the-portal-key) in wezterm.md, which runs `gentle portal` against
the pane that is focused when you press it.

**The Shadowrealm** is a hidden WezTerm workspace named `shadowrealm`. A living agent's pane goes there
when it is displaced from the Portal by an arrival, or by a cast (`ctrl+t`, then pointing at a pane):
this is **Banish**, and it has no key of its own. The agent keeps running, undisturbed and out of sight;
nothing is paused, signalled or copied. Its Card is badged `shadowrealm`, and Call brings it back.
A displaced pane that runs no agent goes there too, and has no Card to Call it back with.

`gentle shadowrealm release` renames the Shadowrealm workspace back to `default`, which brings every
hidden window, and every pane in it, back into view. It reports what it found, and renames nothing when
nothing was banished. It is the way back for any pane, agent or not.

## Raise

Raise gives a Session a Card. It happens by itself for agents agentlemancer can see running. By hand
there are two ways: from the Finder (`enter` on a Session you buried or one that was never adopted;
[ADR-0016](adr/0016-the-query-surface.md)), and `gentle raise [<pane-id>]`, which points at a pane
instead of a name and raises the Session living in it *right now*. It identifies the Session by
observation only, and refuses, saying what is missing, rather than guess: no agent in that pane, an
agent that has not named a Session yet (a fresh `opencode` before its first message), or two Sessions
in one pane. Like `gentle portal`, it reads `$WEZTERM_PANE` with no argument and is meant for a WezTerm
keybinding.

## Refusal hints

When an action cannot happen, agentlemancer says why. A refusal that shakes a Card or a header explains
itself as `hints` in `config.toml` says: `"once"` (the default) explains each kind of refusal the first
time and only shakes after that; `"always"` explains every time; `"never"` only shakes. A refusal with
nothing to shake (a worktree removal, `u` with nothing to undo, …) says why every time, whatever `hints`
is, and a removal refusal is also kept under `!`.

`gentle hints reset` forgets which refusals have already explained themselves, so each kind explains
itself once more.

## How agents are started

Summon and Resurrect run `/bin/zsh -l -i -c "exec <harness> <args…>"`: a zsh login shell, which is
then *replaced* by the agent, so `ps` shows the agent and nothing in front of it
([ADR-0010](adr/0010-login-shell-spawn-resolution.md)). It is always `/bin/zsh`, whatever your own
login shell is; `$SHELL` is ignored. A pane that `wezterm` spawns inherits the mux server's `PATH`, and
a WezTerm launched from the macOS Dock inherits launchd's bare one, which is not where `claude` or
`opencode` live. Going through zsh's login startup makes a Resurrect find what typing the command in a
zsh pane would.

- If your shell is bash or fish, zsh does not read your `.bashrc` or `config.fish`. Put the agents'
  `PATH` in a zsh startup file (`~/.zshenv` or `~/.zshrc`), or name the programs under `[programs]`.
- If `$HOME` has no zsh startup file at all (`.zshenv`, `.zprofile`, `.zshrc`, `.zlogin`), an
  interactive zsh runs `zsh-newuser-install`, which opens its menu in the agent's pane. An empty
  `~/.zshrc` prevents it.

To name a program outright, give its absolute path under `[programs]` in `config.toml`; the spawn still
goes through `/bin/zsh -l -i`, so the agent still gets zsh's login environment. `gentle doctor` prints
both, and whether `/bin/zsh` exists at all; without it no agent can be started.

Going to a worktree with no pane in it is different: that opens WezTerm's own default program (your
shell) with no arguments, so it needs neither `/bin/zsh` nor the wrapper.
