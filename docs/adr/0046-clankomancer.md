# ADR-0046: The name is `clankomancer`, the short binary `clank`, and every door agmancer opened stays open

**Status**: Superseded by [ADR-0047](0047-agentlemancer.md)
**Date**: 2026-10-25
**Amends**:
- ADR-0002 (hooks into users' configs) and ADR-0003 (layout): the one-way doors keep their
  add-only rule across the rename — every value agmancer wrote into a user's files or read from a
  user's environment is recognised forever; new installs write the new name.
- ADR-0023, ADR-0045 (Spells): the header and the environment gain a second spelling.
- ADR-0025, ADR-0036, ADR-0038 (the WezTerm bridge): bridge v4, upgraded in place at whichever
  path the user's `.wezterm.lua` already loads.
- ADR-0010, ADR-0030 and every document naming `agmancer`/`ag`: read `clankomancer`/`clank`.

**Authority**: the operator's naming discussion of 2026-10-25 and the ruling "make it so". The
last commit under the old name is tagged `agmancer-final` (`eb7e0a0`).

## Context

`agmancer` was `agent` + `-mancer` clipped to `ag-`, and the clip broke the name: it has three
plausible pronunciations, and `ag` is the_silver_searcher's binary on most machines. The tool has
also outgrown "agent lifecycle" — it keeps worktrees and reads pull requests — while the field
(herdr, workmux, cmux, tuios) names itself after mechanics. The operator wants the necromancer
house kept and the name said one way.

`clanker` is what people call an AI agent in 2025–26 (Clone Wars' droid slur, turned
affectionate). `clankomancer` is the same construction as the old name with the agent-word whole:
CLANK-oh-mancer, one reading, nothing to clip. It is free on crates.io and GitHub; the bare word
`clanker` is not, and is not needed.

## Decision

### The names

| Was | Is |
|---|---|
| `agmancer` (project, long binary, crate prefix, module paths) | `clankomancer` |
| `ag` (short binary) | `clank` |
| `AGMANCER_*` (environment) | `CLANKOMANCER_*` |
| `~/.local/share/agmancer`, `~/.config/agmancer` | `~/.local/share/clankomancer`, `~/.config/clankomancer` — for a user with no agmancer directory; see below |
| `agmancer-bridge.lua`, `-- agmancer bridge v3` | `clankomancer-bridge.lua`, `-- clankomancer bridge v4` — for a user with no agmancer module; see below |
| `agmancer-integration v3` / `tui-v2` / `omp-v2` markers, `_agmancer` manifest key, `plugins/agmancer.js`, `extensions/agmancer.js` | `clankomancer-integration v4` / `tui-v3` / `omp-v3`, `_clankomancer`, `plugins/clankomancer.js`, `extensions/clankomancer.js` |

Nothing is published to crates.io; every workspace crate carries `publish = false` so nothing is
by accident.

### The vocabulary

CONTEXT.md's necromancer vocabulary is unchanged: Summon, Resurrect, Jump, Call, Slay, Banish,
Bury, Raise, Cast, Crypt, Chamber, Shadowrealm, Spell, Lineage, Catalog, and the six Card states.
The craft is still necromancy; what changes is what the minions are. **Clanker** is the README's
and the tagline's word for an agent — never an identifier, never a surface word (CONTEXT.md
"Agent", whose `_Plain_` stays `agent`). The precedent is exact: undead machines in tombs are an
established aesthetic, not a mixed metaphor.

### The doors (what is already on users' machines)

The rule of ADR-0002 is kept: a value agmancer wrote into a user's file or read from a user's
environment is **recognised forever**; the new name is what a fresh install writes.

1. **Hook command line** (`~/.claude/settings.json`, the opencode and omp ARGV arrays). The
   contract — `hook`, the harness tokens, `--events-root` — never carried the name and is
   untouched. Recognition keys on the token pair, not the binary path. An installed command names
   the binary that installed it; the old binary keeps working until the user deletes it, and
   `doctor` says, per Harness, when an installed command names a binary that is a former name or
   does not exist: re-run `clm integration install`.
2. **The data and config directories.** No migration, no move. When the new-name directory is
   absent and the old one is present, the old one *is* the directory — `state.json`, `events/`,
   `spells/`, `config.toml`, the opencode TUI package and the bridge feed all stay where every
   installed hook already points. `CLANKOMANCER_DATA_DIR` and `CLANKOMANCER_CONFIG_DIR` override;
   `AGMANCER_DATA_DIR` and `AGMANCER_CONFIG_DIR` are honoured when the new one is unset. `doctor`'s
   Environment rows name the directory in use and say when it is the former name's.
3. **The WezTerm bridge.** The user's `.wezterm.lua` holds a `dofile(<path>)` line the user typed;
   the Lua name it binds is the user's own. So the module is upgraded **in place at the path the
   user loads**: when a marked `agmancer-bridge.lua` exists in the resolved config dir, that is the
   module path for install, doctor, Jump and uninstall; otherwise `clankomancer-bridge.lua`. Both
   marker prefixes are ownership. v4's handler is v3's under the new name; its focus user var is
   `clankomancer_focus`, which is what Jump sends — an un-upgraded v3 module raises nothing and
   `RaiseWatch` says so, and `doctor`'s currency row says to re-run install.
4. **The opencode and omp Integrations.** Both marker prefixes are ownership (`is_generated`).
   Install writes the new file names and removes a *marked* file at the old name in the same
   plan — opencode loads every file in `plugins/` and omp every file in `extensions/`, so leaving
   the old one would report every event twice. Uninstall removes either. The TUI package's
   `tui.json` entry is matched by its current path, which door 2 keeps constant. The wire spelling
   `agmancer.session.attached` is frozen: it is what installed plugins emit and what event files
   already hold. The shipped v2 TUI bytes become the upgrade test's "installed old" beside v1; the
   new generator's bytes are the reviewed `tui-v3` fixture.
5. **Spells.** A Spell file may open with `# agmancer: input "<label>"` or
   `# clankomancer: input "<label>"`; both are the one header. The environment sets every context
   fact under both prefixes and removes both — sixteen names, D8's values, `*_INPUT` from the field
   only.
6. **Spelled by hand.** `ag …` in users' keybindings and shells, and the two bridge lines, are the
   user's; the README's upgrade note names them.

### What stays as it is

ADRs 0001–0045, the process records and `docs/captures/` are records and keep their text.
Fixtures that are shipped bytes (`opencode-tui-v1`, `opencode-tui-v2`, and `bridge_v2.lua` until its later deletion) keep
theirs. Everything that describes the tree today — `AGENTS.md`, `CONTEXT.md`, `README.md`,
`docs/ARCHITECTURE.md`, the acceptance features, scripts, docker, CI — reads the new name.

## Consequences

- One scripted rename of crates, binaries, identifiers, environment and documents; the compat
  of doors 1–5 is hand-written, each with its hermetic test, and the journeys that cross a door
  (J21, J38, J39, J41, J45) run once on the branch.
- The operator's own machine is the first install the policy is proven on: `clm doctor` after the
  build, before the repository is renamed.
- The repository is renamed on GitHub after the merge; the old URL redirects. The local checkout
  moves to `~/git/clankomancer`.
- Rollback is `git checkout agmancer-final`; no door is touched by the code until
  `integration install` is run.

## Addendum 2026-10-25 — the doors are closed again, and the short binary is `clm`

Operator ruling the same day: the repository is private and has one user, who would rather
reinstall than carry the former name. So "the doors" above are **not** kept: no former marker,
file name, directory, variable, header spelling or binary name is recognised; `clankomancer`
knows only itself, its data lives in `~/.local/share/clankomancer` and its config in
`~/.config/clankomancer`, the wire spelling is `clankomancer.session.attached`, and the records
(ADRs 0001–0045 and the process records) read the current name too. `docs/captures/` keeps its
bytes: those are measured screens. The version markers keep the numbers the rename gave them
(bridge v4, `clankomancer-integration v4`, `tui-v3`, `omp-v3`) — a
number is history, not a name — and the fixtures of earlier generations are re-spelled under the
current name, because what they test is the upgrade in place, not shipped bytes.

The short binary is **`clm`**, not `clank`: two letters shorter at the prompt, still no collision.

One thing the compat pass found stays: `is_clankomancer_command` requires, beside the token pair,
`--events-root` or one of this tool's binary names — another tool's `rtk hook claude` was being
claimed by install and uninstall (prime directive).

The operator's own machine was migrated by hand: the data and config directories moved to their
new names, the four Integrations reinstalled, the old bridge module and config directory removed.
