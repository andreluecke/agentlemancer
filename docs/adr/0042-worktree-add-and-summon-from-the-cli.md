# ADR-0042: `gent worktree add` and `gent summon` — creating a worktree and landing an agent from the CLI

**Status**: Accepted
**Date**: 2026-10-21 (Arc 19, slice 1)
**Amends**:
- ADR-0020's "the only git write": `git worktree remove` is one of two git writes. The other is
  `git worktree add`, behind its own port `WorktreeCreator` (below); ADR-0020's addendum of this
  date says so.
- ADR-0032 "This record adds none [git writes]" stays true of ADR-0032; this record adds one, and
  keeps every observation call a guarded `GitCall`.
- The operator's ruling of 2026-08-23 ("a worktree is only ever created as a step of a
  procedure"): its reason ended with ADR-0031, and L1/L12 revise it.

**Authority**: the operator's rulings L7, L11, L13, L14, L15, L16 and L23 of 2026-10-21.

## Context

No code path creates a worktree, and nothing outside the cockpit can Summon. The operator's
workflow at work is one Spell over two verbs: create the worktree for a ticket, then start an agent
there, in a new tab (L12). The same verbs serve yazi, lazygit and a shell. The repository's own
`post-checkout` hook is the setup; agentlemancer carries no recipe (L11).

## Decision

### The verbs (L14, L23)

`gent worktree add <name> [--new] [--from <ref>]` and `gent summon <claude|opencode|omp> <folder>
[--tab]`. No alias, no prompt. Exit 0 when the write happened, 1 when it was refused or failed, 2
when the command line was not understood. Every refusal names its reason and says nothing was
created (or started). `gent worktree add` prints the new worktree's path **alone on stdout**, so
`cd "$(gent worktree add x)"` composes; what it did, and what git and the hook wrote, go to stderr.
Foreign text — names, paths, git's and a hook's output — is minted inert line by line (ADR-0026).

### Reading a typed name (L15)

A local branch is checked out; else the one remote-tracking branch `<remote>/<name>` from the last
fetch becomes a local branch tracking it; else a new branch starts at the project's base
(ADR-0032's `select_base`), at the tip that read sampled. The output names the case. Nothing is
fetched. `--new` refuses an existing local or remote-tracking branch; `--from <ref>` starts the new
branch at `<ref>` and implies `--new`. An empty name, a name git's `check-ref-format --branch`
refuses, and a name found on several remotes and not locally are refused. The name reads —
`RepoProbe::check_branch_name`, `resolve_commit` and `remote_names` (the configured remotes, read
from config keys, nothing contacted) — are guarded by `name_read_argv` (the worktree probe's
`LEADING_OPTIONS`) and return `RepoProbeError`; the refs, version and worktree listing are the
existing `WorktreeProbe` `GitCall`s. No `GitCallKind` is added.

### Where (L13, L16)

`config.toml` `[worktrees] path`, default `{parent}/{repo}-{slug}`. `{parent}` is the folder
holding the main checkout, `{repo}` its folder name, `{slug}` the branch with every character
other than a letter, a digit, `-`, `_` or `.` turned into `-`, runs collapsed, `-`/`.` trimmed. A
template must contain `{slug}`, start with `/`, `~/` or `{parent}` (only as its whole first part),
and hold no `.`, `..` or empty part; any other placeholder or a stray brace is invalid. An invalid
template refuses startup, as an invalid `hide` glob does. An empty slug refuses. An existing target
path — even an empty folder git would take — refuses before any write. A bare hub, and a worktree
of one, refuse: there is no main checkout to name.

### Setup is git's (L11)

One port, `WorktreeCreator`, one adapter, `GitWorktreeCreator`: `git -C <root> worktree add …`
(`-- <target> <branch>`; `--track -b <b> -- <target> refs/remotes/<r>/<b>`; `--no-track -b <b> --
<target> <oid>`), never `-f`, `-B` or `--no-checkout`. Hooks run. Its environment is exact: the
parent's minus every `GIT_*` variable, plus `GIT_TERMINAL_PROMPT=0` and `GIT_NO_LAZY_FETCH=1`; the
rest is inherited because the hook is the user's program. `GIT_NO_LAZY_FETCH` is honoured from git
2.44 (ADR-0032), so before any write `gent worktree add` reads `git version` and, below 2.44, refuses
naming the version ("git 2.43 cannot refuse a lazy fetch … nothing was created"): where the probe
can answer Unknown, a write cannot, and an unguarded checkout of a partial clone would fetch. It is
bounded at 600 s, because a setup
hook installs dependencies. The port returns git's exit and output raw. When git exits non-zero
the shell lists the worktrees: a listed target is "git created the worktree, then exited with
status n — a post-checkout hook that fails ends this way", with everything git and the hook wrote,
and exit 1. An unlisted one is git's refusal, verbatim, with any branch it left named; when the
write was to create a branch and the branches then cannot be read, the line says whether that
branch exists is unknown, and claims neither way.

Every result that is not a clean exit 0 is read back, never mapped to a claim: the port's error
splits `NotStarted` (the spawn failed) from `Timeout` and `Lost` (git started, then ran past the
bound or its exit could not be read — a `try_wait` failure, measured after a child had already
written). The runner shared with the observation calls makes that split for writes only, and
maps it back for every read, so no observation call changes. After any non-clean result,
`NotStarted` included, the shell lists the worktrees, checks whether the target folder exists
and, when the target is unlisted and the plan created a branch, reads the branches; it says what
it found — an existing folder git does not list is named as such — or that it could not find
out. "Nothing was created" is said only after `NotStarted` and only when that read-back confirms
it; the exit is 1. `gent summon`'s spawn follows
the same rule: "nothing was started" only when WezTerm itself refused.

### Where a Summon lands (L7)

`gent summon` lands by go-to-worktree's rule, in a pure core function shared with the cockpit's `s`
(a later slice): a pane is a place when the folder's worktree is its cwd's longest prefix among the
repository's listed worktrees, or, for a folder that is no worktree, when its cwd lies inside it.
Parked places do not count: a split beside one would land in the Shadowrealm. No place, or
`--tab`: a new tab at the folder, titled `ψ <short name>` (ADR-0035) when the folder is in a
worktree — the main checkout included (ADR-0031), whose short name is `main`, so `ψ main` — through
a new `Mux::set_tab_title`; a folder that is no worktree keeps WezTerm's title. One place: a split
beside it in its tab. Two or more: beside the pane
`gent summon` ran in when it is one, else the first in (window, tab, pane) order; the output says
which. The new pane is activated. It runs the Harness's `summon_argv` with the `[programs]` path
through the login shell (ADR-0010). Nothing is typed into a pane, no agent is replaced, nothing is
written to the data dir: the events root an adapter is built with is only named
(`paths::events_root_in`), never opened, so neither `Store::open` nor `EventLog::open` creates a
folder as a side effect of a CLI verb; `adapter_for` takes that root as a path. Outside WezTerm
(no `$WEZTERM_PANE`, no reachable mux) it refuses.

## Rejected alternatives

- **Resolve the name with git's own DWIM** (`git worktree add <path>` with `worktree.guessRemote`):
  it depends on the user's config and cannot say which case happened.
- **Pre-check every git refusal** (a branch checked out elsewhere, a lock): git's refusal is the
  gate (ADR-0020); a second check could disagree with it.
- **The observation guards on the write**: an allowlisted environment and `--no-replace-objects`
  would run the hook in a world unlike the user's shell, which is what L11 rules out.
- **A new `Placement` for the split beside a place**: `WeztermCli::spawn`'s `AtPane` arm already is
  that split with no banish, and the CLI never goes through `execute`, where `AtPane` is a cast.
  The cockpit's `s` decides its own carriage when it adopts the rule.
- **A prompt among several places**: L23 forbids prompts; the invoking pane is the operator's
  last place.

## Consequences

- New: `agentlemancer_core::{worktree_path, worktree_create, landing, short_name}`, the port
  `WorktreeCreator`, `Mux::set_tab_title`, `agentlemancer_system::worktree_create`, the reads
  `RepoProbe::{check_branch_name, resolve_commit, remote_names}` and `WorktreeProbe::{ref_rows,
  list_worktrees}`, the binary's `worktree` and
  `summon` modules, `[worktrees] path` (`Loaded::worktree_path`), the creation refusal
  `CreateRefusal` (core) and the free function `name_facts_from_rows` (system, three arguments:
  name, rows, configured remotes). `run::adapter_for`
  and `run::adapters` take the events root as a `&Path` instead of an `EventLog`.
- The "only git write" doc comments become "the removal write".
- `docs/PRINCIPLES.md` gains a Reversibility row for the creation and its hooks.
- Tests: `crates/agentlemancer/tests/worktree_cli.rs` (A1–A11, A13, A14 and the one-write negative) and
  J41, `crates/agentlemancer-e2e/tests/summon_journey.rs` (A12).
- Amended by ADR-0044 (2026-10-23): the creator's error gains `Unread` — git exited, and what it
  and its hooks wrote could not be read back from the capture files; nothing was stopped, and the
  world is read back as after `NotStarted`, `Timeout` and `Lost`.
- Note 2026-11-12 (Arc 22 slice 2, ADR-0057's amendment): `gent summon` shares `land` with a Spell's `summon`
  Step, whose request gains an optional prompt and a default title; `gent summon` passes neither, so its argv,
  words and flags are unchanged — there is no `--prompt`. A configured `[programs]` path holding `'` now spawns
  (ADR-0010's amendment).
