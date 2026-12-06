# agentlemancer

agentlemancer is a Rust TUI sidebar for WezTerm that shows, revives and organizes
[Claude Code](https://www.anthropic.com/claude-code), [opencode](https://opencode.ai) and
[omp](https://github.com/can1357/oh-my-pi) sessions, and the worktrees and pull requests they work
in. When several agents run in several tabs, you cannot see which one waits for you, which one has
finished and which one is still working; the sidebar shows you. It is an **external observer**: it
never hosts terminals or owns PTYs. This is a source-built project under active development, not a
stable-release or cross-platform support promise. Licensed under [Apache-2.0](LICENSE). The name is
*agent* + *gentle* + *necromancer*; say it like *"a gentleman, sir"*.

It watches sibling panes via `wezterm cli`, the agents' own on-disk state, and optional installed
hooks. Kill agentlemancer at any moment and every running agent keeps going, undisturbed; it affects
nothing by dying.

![agentlemancer at full width: the list of agents by project and worktree on the left, the selected agent's character sheet, git and pull-request facts and live pane preview on the right](docs/images/cockpit.png)

*At full width, in the immersive presentation. The project, its agents and their numbers are
invented; the frame is drawn by agentlemancer's own renderer and shown in WezTerm. At 40 columns
the same list is a sidebar.*

## Maturity

Note that agentlemancer is not a product. It's a hobby project to explore various aspects of agent management and having a bit of fun while doing it.
If you're looking for something more serious, check out Herdr, Workmux and the like.

## Quick start

**Prerequisites**

- A **nightly** WezTerm build, with `wezterm` on `PATH` ([how to install one](#wezterm-nightly)).
- Rust through [rustup](https://rustup.rs): `rust-toolchain.toml` pins the toolchain and rustup
  installs it on the first build.
- A C toolchain and the system **SQLite** library, which the build links against (for example
  `libsqlite3-dev` on Debian and Ubuntu, `sqlite` on Arch, `sqlite-devel` on Fedora).
- git.
- zsh at `/bin/zsh`. agentlemancer starts every agent through `/bin/zsh -l -i -c`, whatever your
  login shell is; `$SHELL` is ignored ([how agents are started](docs/cli.md#how-agents-are-started)).
  - If your shell is bash or fish, put the agents' `PATH` in a zsh startup file (`~/.zshenv` or
    `~/.zshrc`), or give their absolute paths under `[programs]` in the
    [configuration](#configuration).
  - If you have no zsh startup file at all (`~/.zshenv`, `~/.zprofile`, `~/.zshrc`, `~/.zlogin`),
    create an empty `~/.zshrc`. Without one, zsh opens its new-user menu in every agent's pane.
- Claude Code, opencode or omp, found by that zsh: `/bin/zsh -l -i -c 'command -v claude'` prints
  a path.

**Build and install** from the checkout root:

```sh
cargo install --locked --path crates/agentlemancer   # installs agentlemancer and gentle into ~/.cargo/bin
gentle doctor                                         # what agentlemancer can observe; read-only
```

**Open the sidebar** from a WezTerm tab that has one pane:

```sh
wezterm cli split-pane --top-level --left --cells 40 --pane-id "$WEZTERM_PANE" -- /bin/zsh -l -i -c 'exec "$1"' agentlemancer "$(command -v agentlemancer)"
```

In a tab that is already split, a sidebar opened this way can get more than 40 columns (it draws
within its room and says so), and closing it leaves the other panes 41 columns short until the
window is resized. For a key that opens
and closes the sidebar in any tab, use the
[sidebar toggle in docs/wezterm.md](docs/wezterm.md#open-and-toggle-the-sidebar).

On the first start, every Session running at that moment gets a Card. Every other Session on the
machine is Buried: it has no Card, and the Finder (`f`) lists it; `enter` on it there gives it a Card.
A first-start burial that starts running again gets its Card back by itself
([ADR-0008](docs/adr/0008-first-start-adopts-the-world.md)).

**Install the Integrations** you want. They are optional and explicit; each one shows what it will
write and asks first (`--yes` answers in advance; the plan is still printed). Without the Harness
Integrations most agents read Unknown. [docs/cli.md](docs/cli.md#what-each-integration-writes)
lists what each one writes.

```sh
gentle integration install claude
gentle integration install opencode
gentle integration install omp
gentle integration install wezterm   # prints two lines for you to add to .wezterm.lua
```

Claude Code, opencode and omp load an Integration when they start. **Restart the agents that were
already running**; until then they report nothing through it.

Integrations record the **absolute path of the binary that installed them**. If that binary moves
(a new `--root`, a deleted `target/` directory, a different checkout), run the installs again;
`gentle doctor` says when an installed hook names a binary that is missing. Details:
[docs/cli.md](docs/cli.md#integrations).

### Tested with

| Component | Captured with | End-to-end image runs |
|---|---|---|
| WezTerm | | nightly `20261108-035604-458a100c` (last full pass 2026-11-16) |
| Claude Code | 2.1.312 | not installed |
| opencode | 1.18.29 | not installed |
| omp | 18.18.0 | 18.8.6 |
| Rust | 1.99.0 ([`rust-toolchain.toml`](rust-toolchain.toml)) | 1.99.0 |

*Captured with* is the version whose on-disk files and events were recorded for the tests: the
ledger captures ([ADR-0049](docs/adr/0049-session-ledger.md)), Claude Code's hook behaviour
([ADR-0006](docs/adr/0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md)) and opencode's
plugin event order
([ADR-0039](docs/adr/0039-what-supersedes-a-claim-and-an-omp-spawn-runs-order.md)). *End-to-end
image runs* is what the end-to-end suite's Docker image
([`docker/e2e.Dockerfile`](docker/e2e.Dockerfile)) installs and drives live: the WezTerm nightly of
the day the image is built, and omp.

Other versions may work; agentlemancer reads these programs' on-disk formats, which can change
between releases. Please name your versions in a bug report.

### WezTerm nightly

agentlemancer is developed and tested only against WezTerm nightly. The last tagged release,
`20240203-110809-5046fc22`, is untested and unsupported.

- **Linux:** [WezTerm's Linux install page](https://wezterm.org/install/linux.html) offers a nightly
  for most routes: `sudo apt install wezterm-nightly` from WezTerm's APT repository, the
  `wezfurlong/wezterm-nightly` Copr on Fedora, a nightly AppImage or `.deb`, `wezterm-git` from the
  AUR. Flathub carries stable releases only.
- **macOS:** `brew install --cask wezterm@nightly`
  ([WezTerm's macOS install page](https://wezterm.org/install/macos.html)).

Check the build with `wezterm --version`. A nightly prints a date later than `20240203`, for
example `wezterm 20261108-035604-458a100c`. Nightly moves on, so a new build can change behaviour;
the measurements are dated in [docs/wezterm-notes.md](docs/wezterm-notes.md#field-reports).

## First five minutes

1. Start an agent or two in other WezTerm tabs, and open the sidebar. Each agent has a Card under its
   project and worktree.
2. Give one agent a task. With the Integrations installed, its Card moves to the **Working** section
   while it is Busy. When it finishes the turn, the Card moves to **Needs you** and reads Done; an
   agent that asks you something reads Waiting there.
3. Select the Done agent (`j`/`k`) and press `enter`: a **Jump**. WezTerm switches to that agent's tab
   and focuses its pane, and the Done clears to Idle.
4. Go back to the sidebar, select an agent in another tab and press `c`: a **Call**. Its pane comes to
   your window and lands at its right edge.
5. `?` shows every key. `q` quits the sidebar; the agents keep running.

**How is this different from a tmux or zellij session manager, or WezTerm's workspaces?** Those
own or group terminals; agentlemancer owns none. It reads each agent's state from the agent's own
files and hooks, and moves WezTerm's panes to you, so the sidebar can say which agent waits for you.

## The mental model

> I go to the agent; the agent comes to me; I send the agent somewhere.

- **One Card per Session.** A Session belongs to a Harness (Claude Code, opencode, omp). The sidebar
  shows a Card for every Session agentlemancer has seen running and every one you raised from the
  Finder, until you Bury it; the **Catalog** is every Session on the machine, and the **Finder**
  (`f`) searches it.
  A new agent invocation is a new Session; a resumed one comes back to its Card.
- **Six states, never guessed:** Dead, Busy, Waiting, Idle, Unknown (alive, but the signals do not
  decide) and Done (a finished turn nobody has looked at yet). Two sections sit above the projects:
  **Needs you** (Waiting and Done agents) and **Working** (Busy agents).
- **Go to it:** Jump (`enter`). **Bring it here:** Call a living agent, or Resurrect a Dead one
  (`backspace` or `c`). **Send it somewhere:** a new tab or window (`t`, `w`), or arm it (`ctrl+t`)
  and focus the pane it should take: a **cast**.
- **Arrivals** land at your window's right edge, or in the **Portal**, one pane you designate, under
  `[arrivals] mode = "portal"`.
- **The Shadowrealm** is a hidden WezTerm workspace. A pane displaced from the Portal by an arrival, or
  by a cast, goes there: this is **Banish**, and it has no key. The agent keeps running, out of sight;
  its Card is badged `shadowrealm` and Call brings it back. `gentle shadowrealm release` brings every
  hidden pane back, agent or not.
- **Projects and worktrees** come from git: one section per project, a row per worktree, its agents
  under it ([docs/worktrees.md](docs/worktrees.md)).
- **Lineage:** a resumed Session's Dead ancestors fold behind it, only where that is proven
  ([ADR-0012](docs/adr/0012-the-lineage.md)).

## Keys

| Key | Action |
|---|---|
| `j` `k`, `↓` `↑` | move |
| `enter` | Jump to the agent; on a worktree, go there; on a header, fold or open it |
| `backspace`, `c` | come here: Call a living agent, Resurrect a Dead one |
| `t` / `w` | send it to a new tab / window, and go along |
| `ctrl+t` | arm the agent: the next pane you focus is where it goes (a cast) |
| `esc` | disarm, then clear the message |
| `x` | Slay: end its process (asks first; `SIGTERM` only) |
| `b` | Bury: take its Card off the sidebar (it stays in the Finder) |
| `u` | undo the last Bury or project hide |
| `r` | rename: a name for its Card, kept by agentlemancer; the Harness's own title is unchanged |
| `s` | Summon a new agent; on a worktree, in it |
| `n` | create a worktree, then Summon there ([worktrees](docs/worktrees.md#creating-a-worktree)) |
| `d` | remove a worktree; asks first, no undo ([worktrees](docs/worktrees.md#removing-a-worktree)) |
| `R` | on a project header: sweep its worktrees ([worktrees](docs/worktrees.md#sweeping-a-project)) |
| `P` | on a project header: prune stale worktree registrations |
| `h` | on a project header: hide the project |
| `p` | pick the Portal |
| `f` | Finder: search every Session in the Catalog |
| `F` | Finder, scoped to the selected project |
| `i` | every fact of the selected project or worktree |
| `I` | every fact of the selected agent, its [ledger](docs/ledger.md) included |
| `space` | fold or open a project, worktree or lineage |
| `.` | hide or show the Dead agents |
| `z` | zoom the sidebar to its whole tab, and back |
| `S` | open the Spellbook ([Spells](docs/spells.md)) |
| `1`–`9` | cast the Spell that claims that key |
| `!` | notices: refusals and reports kept from this run |
| `?` | the key map |
| `q` | quit |
| click | select; again: arm; again: as `enter`. On an arrow: fold |
| right-click, ctrl+click | select, then come here; right-click on the armed row disarms it |

In the Finder, `ctrl+o` shows every fact of the selected row and `ctrl+u` unhides a project.

## Configuration

`config.toml` in the config directory (see [Files and uninstall](#files-and-uninstall)), created by
hand. Every key is optional; an unknown key is reported and ignored.

```toml
hints = "once"           # "once" | "always" | "never": how often a refusal explains itself

[arrivals]
mode = "append-right"    # or "portal"

[portal]
animation = false        # true: a short animation in the Portal pane. A boolean, not "on"/"off"

[theme]
mode = "immersive"       # or "plain": the look and the words; read at start
name = "cold_crypt"      # "cold_crypt" | "votive" | "seance"
tier = "unicode"         # "unicode" | "nerdfont" | "ascii"
per_state = true         # distinct state shapes; false uses one dot

[theme.harnesses.cc]     # cc = Claude Code; also oc = opencode, om = omp. The immersive character sheet
class = "the Scribe"     # at most 64 characters
avatar = "scribe"        # "scribe" | "bone-artificer" | "wisp" | "tomb" | "necromancer"

[github]
pull_requests = true     # false: agentlemancer never runs `gh`
hosts = []               # GitHub Enterprise hosts besides github.com

[list]
dead = "shown"           # "hidden": start with Dead agents hidden
sections = "shown"       # "hidden": no Needs you / Working sections
animation = "on"         # "off": no motion at all. A string, unlike [portal] animation

[worktrees]
# hide = ["~/git/worktrees/*/scratch-*"]   # drawn only while an agent is in them
# path = "{parent}/{repo}-{slug}"          # where `gentle worktree add` puts a worktree (the default)

[programs]               # absolute paths; unset resolves each name through `/bin/zsh -l -i`
# claude = "/home/you/.local/bin/claude"
# opencode = "/home/you/.opencode/bin/opencode"
# omp = "/home/you/.local/bin/omp"
```

The two `animation` keys take different types: `[portal] animation` is `true` or `false`,
`[list] animation` is `"on"` or `"off"`. A value of the wrong type stops agentlemancer at start.

More: [presentation and motion](docs/presentation.md), [refusal hints and how agents are
started](docs/cli.md), [worktree paths](docs/worktrees.md#from-the-command-line).

## Files and uninstall

| | Linux | macOS | Override |
|---|---|---|---|
| Data: `state.json`, the hook event log `events/`, small state files | `$XDG_DATA_HOME/agentlemancer`, else `~/.local/share/agentlemancer` | `$XDG_DATA_HOME/agentlemancer`, else `~/Library/Application Support/agentlemancer` | `AGENTLEMANCER_DATA_DIR` |
| Config: `config.toml`, `spells/`, the WezTerm bridge module | `$XDG_CONFIG_HOME/agentlemancer`, else `~/.config/agentlemancer` | the same | `AGENTLEMANCER_CONFIG_DIR` |

An override is used only when it is an absolute path. The installed hooks record the data directory,
so after changing `AGENTLEMANCER_DATA_DIR`, install the Integrations again.

To uninstall completely:

1. Bring back anything banished: `gentle shadowrealm release`.
2. Remove the Integrations; each asks first and removes only agentlemancer's own marked artifacts:

   ```sh
   gentle integration uninstall claude
   gentle integration uninstall opencode
   gentle integration uninstall omp
   gentle integration uninstall wezterm
   ```

3. Delete the two lines you added to `.wezterm.lua` (`local agentlemancer_bridge = dofile(…)` and
   `agentlemancer_bridge.apply_to_config(…)`), and reload WezTerm.
4. Delete the data and config directories from the table (the config directory holds your
   `config.toml` and Spells), and the binaries: `cargo uninstall agentlemancer` removes both.

## Troubleshooting

Start with `gentle doctor`: it prints every input and verdict, read-only.

- **Every agent reads Unknown:** the Harness Integrations are not installed, or name a binary that
  moved. Run `gentle integration install <claude|opencode|omp>`.
- **`doctor` says the bridge module is `outdated`:** run `gentle integration install wezterm`, then
  reload WezTerm's configuration.
- **`doctor` says the bridge module `differs`:** the file is neither this build's module nor an older
  agentlemancer's: hand-edited, from a newer build, or another program's. `gentle integration install
  wezterm` rewrites a file that carries agentlemancer's marker line and refuses one that does not;
  move such a file away first.
- **Panes vanished:** they are in the Shadowrealm. `gentle shadowrealm release` brings them all back.
- **Refusals no longer explain themselves:** with `hints = "once"` each kind explains itself once.
  `gentle hints reset` makes them explain again.
- **agentlemancer will not start:** it prints why (a `config.toml` it refuses, a corrupt `state.json`
  in the data directory) and waits for Enter before the pane closes.

## Platforms

agentlemancer is developed and tested on Linux. CI runs the unit and integration suite on Ubuntu; the
end-to-end journeys run locally in a Linux Docker image (`scripts/e2e-local.sh`) against a private
headless WezTerm. The macOS code paths (open files through `lsof`, a process's start through `ps`,
launchd's bare `PATH`) are tested only against replayed captures and are **unverified on a real Mac**.
Windows is not supported: agentlemancer needs `/bin/zsh` and a Unix process table.

## Documentation

- [docs/cli.md](docs/cli.md): every command, the Integrations and the WezTerm bridge, `doctor`, the
  Portal and the Shadowrealm, refusal hints, how agents are started.
- [docs/worktrees.md](docs/worktrees.md): projects, worktree rows, create, remove, forced deletion,
  sweep and prune.
- [docs/spells.md](docs/spells.md): executable Spells, Spell files, keys, the Spellbook and the Spell bar.
- [docs/ledger.md](docs/ledger.md): turns, tokens, cost and timing per Session, and their limits.
- [docs/presentation.md](docs/presentation.md): states and unread, layout by width, the two
  presentations, the character sheet, motion, themes.
- [docs/wezterm.md](docs/wezterm.md): setting WezTerm up: the sidebar toggle, the Portal and Raise
  keys, the Lua bridge.
- [docs/wezterm-notes.md](docs/wezterm-notes.md): dated measurements of WezTerm behaviour and the
  history of the sidebar designs; a record, not instructions.
- [CONTEXT.md](CONTEXT.md): the vocabulary. [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md): how it is
  built. [docs/adr/README.md](docs/adr/README.md): the index of every decision.
- [CHANGELOG.md](CHANGELOG.md): what each release does.

## Contributing

Issues are welcome: bug reports (with your versions) and suggestions. Pull requests are open to
collaborators only for now; [CONTRIBUTING.md](CONTRIBUTING.md) says how changes are made. Report
security issues privately as described in [SECURITY.md](SECURITY.md). Ideas under consideration,
none of them promised: an OS notification when an agent enters Needs you, drag-to-copy in the
detail pane, lines changed split into code, tests and docs, and a third presentation beside
immersive and plain.

## License

Licensed under [Apache-2.0](LICENSE).
