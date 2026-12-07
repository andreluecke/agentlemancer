# Changelog

agentlemancer follows [Semantic Versioning](https://semver.org/). Before 1.0, a minor version may
change the configuration, the key map or the on-disk formats; each such change names its ADR.

## Unreleased

**Fixed** (checked against omp 19.4.7)

- An omp Session relaunched by omp's own `/restart` or terminal restore (`omp --restore <file>`), or
  started with `--session <id>` or `--session-id <uuid>`, is named by its command line again, not
  only by the session file it holds open.
- omp's newer subcommands and aliases (`debug`, `mv`, `secrets`, `session`, `auth`, `anonymize`,
  `bash`, `sh`, `zsh`, `size-bench`, `wm-bench`, `wt`, …) are no longer taken for omp Sessions.
- A `model_change` to a model pinned to one upstream provider (`provider/id@upstream`) no longer
  hides the context figure until the next request finishes.
- omp's context window comes from the newest row of omp's model cache, which since omp 19 keeps one
  row per omp build; older builds' rows no longer make the window `unavailable` when they disagree.
  `gentle doctor` notes how many older rows differ ([ADR-0049](docs/adr/0049-session-ledger.md),
  amended 2026-12-06).

**Security** (from a static review)

- A program's output is read to at most 16 MiB per stream. More — a multi-gigabyte commit subject
  on a checked-out branch, say — makes that one call unavailable instead of filling the sidebar's
  memory.
- A worktree's `.git` file is read only when it is a regular file and at most 64 KiB long, so a
  FIFO in its place can no longer stall the sidebar.
- The data dir, its `events/` folder and any missing parent are created `0700`. `state.json`, event
  files and the two sidecars are created `0600`. A folder that already exists keeps its mode:
  `chmod 700` an older install's data dir to make it private too.
- Saving `state.json` creates its temporary file exclusively, and event and sidecar writes do not
  follow a symlink planted in a file's place.
- The Portal and Summon pickers show a control character in a folder name as `<U+…>`. Before, it
  vanished, so two different folders could read the same.
- `scripts/identity_census.py` scans a tracked symlink as its target text (what git publishes)
  instead of reading the file it points at.

## 0.1.0 — 2026-12-06 — first public release

A WezTerm sidebar that shows, revives and organizes Claude Code, opencode and omp sessions, and the
git worktrees and pull requests they work in. Built from source; Linux is the tested platform.
Captured with Claude Code 2.1.312, opencode 1.18.29 and omp 18.18.0; the end-to-end suite runs
WezTerm nightly `20261108-035604-458a100c` and omp 18.8.6 ([README](README.md#tested-with)).

**Sessions**

- One Card per Session across the whole WezTerm instance, read from the Harnesses' own on-disk state
  and from optional, explicitly installed hooks and plugins (`gentle integration install claude |
  opencode | omp | wezterm`).
- Six states — Dead, Busy, Waiting, Idle, Unknown, Done — and nothing guessed: Unknown is shown
  when the signals do not decide. Needs you and Working sections list what wants attention first.
- Jump to an agent, Call it to you, Summon a new one, Resurrect a Dead one, Slay, Bury and Undo.
  Rename gives a Card a name kept by agentlemancer; no Harness's own title is changed. A pane
  displaced from the Portal or by a cast waits in the Shadowrealm, and `gentle shadowrealm release`
  brings every hidden pane back.
- Lineage: Dead ancestors folded behind the Session that continued them, only where it is proven.
- The session ledger: turns, tool calls, tokens, context left, cost and timing per Session, each fact
  marked exact, estimated or unknown with its reason.

**Projects and worktrees**

- Projects and worktrees observed from git, every agent under its worktree, three cells per worktree
  for development, review and merge from git and `gh` (GitHub and listed Enterprise hosts).
- Create (`n`), remove (`d`, with a typed forced deletion), sweep (`R`) and prune (`P`) worktrees;
  `gentle worktree add`, `gentle worktree remove` and `gentle summon` on the command line.

**Spells**

- Executables and declarative Spell files: Inputs, then ordered Steps that run commands, create a
  worktree, summon an agent or open a pane by explicit layout, with one Final focus.
- Digit keys, the Spellbook, `gentle spell new` and `gentle spell check`.

**Presentation**

- One row grammar from a 40-column sidebar to a full-width cockpit with a detail pane and a live
  preview; the full-screen Finder.
- Two presentations: immersive (the default: a character sheet, motion, a Spell bar) and plain.
  Three themes, three glyph tiers (Unicode, Nerd Font, ASCII), and `NO_COLOR`.

**WezTerm bridge**

- An optional Lua module (`gentle integration install wezterm`) that lets a Jump raise a pane in
  another WezTerm window, including through niri.
- Bridge v6: a raise request must carry a random per-install token, kept in a module only you can
  read, so bytes printed into a pane cannot switch your active pane. `gentle doctor` reports an older
  module as `outdated`; installing again upgrades it.

**Diagnostics**

- `gentle doctor`: every input and verdict of one read-only pass, safe to run at any time.
- `gentle hints reset` makes every refusal explain itself again.
