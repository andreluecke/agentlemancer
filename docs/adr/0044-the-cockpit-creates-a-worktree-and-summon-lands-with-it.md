# ADR-0044: The cockpit creates a worktree (`n`), and Summon lands with the worktree (`s`)

**Status**: Accepted; amended 2026-11-11 and 2026-11-12
**Date**: 2026-10-22 (Arc 19, slice 3)
**Amends**:
- ADR-0004 (where an arrival lands): a Summon opened on a **worktree row** no longer arrives at the
  default arrival (append-right or the Portal); it lands with the worktree (L7). Every other
  Summon — from a header, an agent row, the Spellbook — and every other arrival are unchanged.
- ADR-0024 (nothing blocks the tick or the input loop): beside the gather worker and the two
  lanes there is now a third kind of thread, one creation at a time, for the only write that can
  run for minutes.
- ADR-0042: its "a pure core function shared with the cockpit's `s` (a later slice)" is this
  record; the `n` key it foresaw reuses its core, port and words. Slice 1's design proposed an
  `Intent::CreateWorktree` and a `Command::CreateWorktree` for the key; neither is built (below).

**Authority**: the operator's rulings L2, L7, L12, L15, L17 and L20 of 2026-10-21.

## Context

Slices 1 and 2 gave the CLI `gent worktree add`, `gent summon` and removal. In the cockpit a worktree
could not be created, and `s` on a worktree row started its agent at agentlemancer's default arrival —
"wherever agentlemancer's own window happens to be" — not with the worktree. The operator's
habit from lazygit is a key that creates a worktree from a typed name, then an agent there (L12,
L17, L20); and "navigate to a worktree, press `s`, get a new agent there" (L2), landing with it
(L7).

## Decision

### `n` — the name field (L12, L15, L20)

`n` on a header, a worktree row or an agent row of a **repository** project opens a one-line
field titled `new worktree in <project>`. On a plain folder, `~`, `(no folder)` or a bare hub it
flashes why (`n creates a worktree in a git repository — this Crypt is a plain folder`, …) and
opens nothing. `enter` sends the name; `esc` closes the field. An empty name is refused in the
field at once, with `gent worktree add`'s own sentence.

### The creation runs off the UI thread, as `gent worktree add` runs it

The field's `enter` is a `KeyOutcome`, not an `Intent`: no Card is decided about, and every fact
the decision needs is a git read (`check-ref-format`, the refs, the remotes, `git version`, the
target's folder) that the UI thread must not wait on. The shell starts one thread, one creation
at a time; it runs `gent worktree add <name>`'s exact sequence from the project's main checkout —
the same reads, the ≥ 2.44 no-fetch gate, `read_name` with `StartPoint::Reading` always (L15: the
key never takes `--new` or `--from`), `plan_creation` with `[worktrees] path` as loaded at
startup, the one `WorktreeCreator` write with the user's hooks enabled, and slice 1's read-back
after any result that is not a clean exit 0 — and sends its report back as a wake. While it runs
the field says `creating — esc hides this; git runs on`; `esc` hides the field and stops nothing
(agentlemancer never kills a process); a second creation while one runs is refused.

**The creation outlives the cockpit.** Quitting — `q`, an error exit, agentlemancer killed, its pane
closed — neither waits for the creation thread nor stops git, and must not break it either: git
already runs in a process group of its own (so a closing pane's hang-up never reaches it), and
its stdout and stderr are no longer pipes read by threads of agentlemancer's (which die with it, after
which a hook's next write meets a closed pipe and the hook dies mid-setup) but two capture files
git holds itself, unlinked before git starts, read back after git exits. With agentlemancer gone, git
and its hooks write into files nobody reads, finish the setup and exit; nothing is left on disk.
`gent worktree add` runs the same creator, so a Ctrl-C of the CLI no longer cuts a hook's setup
short either. The capture waits for git's own exit, not for every holder of its output: a process
a hook leaves running in the background is the user's, neither waited for nor killed.

**The field stays open exactly until git is asked.** Every refusal before the write — an empty
name, a name git refuses, an empty slug, an existing target, a bare hub — shows its sentence in the
field, so the operator can correct the name. Once git ran, the field closes and the outcome is the
footer's: `created the branch "fix-1" from the base main (…) in a new worktree at …` or `checked
out the existing branch "ready" …` (L15: the result says which), or the read-back's own line
(`git created the worktree at …, then exited with status 3 — a post-checkout hook that fails ends
this way; the worktree is there and its setup may be incomplete`), with a notice carrying every
line git and its hooks wrote, each inert (ADR-0026). The words are slice 1's, verbatim, on every
surface. After any creation git was asked for, the repo cache is invalidated and the action
generation advanced, so the next gather lists what git did and draws the row.

A tab title is never guessed: when the worktree listing the title is read from fails, the
footer's every form — the short one too, ahead of the case words, so no width cuts it — says the
tab title is unknown, and a notice carries why.

**No removal while this cockpit creates** (round-1 review F-1). git registers the
worktree before it runs `post-checkout`, so its row is drawn — and selectable once `esc` hid the
field — while the user's hook is still setting the folder up; a removal then deleted the folder
under the hook (measured). From the creation's start until its report is settled, every removal
the cockpit decides — `D`'s Ask and its Yes, ADR-0020's offer when a Bury would make it and at its
Yes, any worktree of any project — is refused with `agentlemancer is still creating the worktree
<name> — wait until it finishes; nothing was removed`, the name inert. It is one fact,
`RemovalFacts::creating`, read by gate 5′ at the head of ADR-0043's one scope function, so every
door that function guards is guarded and no slice-2 gate, dialog or word changes. Nothing is
stopped or queued. `gent worktree remove` runs in another process and cannot see the cockpit's
creation: like the operator's own git, it is an external writer, not coordinated.

### After a creation (L17)

Only a clean exit 0 with the field still waiting opens the Summon harness picker for the new
worktree. Its `enter` lands by L7 — the new worktree has no place, so a new tab at its folder
titled `ψ <short>` (the short name read on the creation thread by `gent summon`'s rule); `esc`
leaves just the worktree. A failed creation (a failing hook included) opens no picker.

### `s` on a worktree row lands with it (L2, L7)

The Summon picker opened on a worktree row (the main checkout's included) remembers the worktree.
Its `enter` decides from the worktree's places this frame with slice 1's `summon_landing`: parked
places (the Shadowrealm) never count; none → a new tab at its folder titled `ψ <short>` (a plain
folder's row keeps WezTerm's title); one → a split beside it, in its tab; two or more → the
**place picker** (the go-to picker's style: the places grouped by window and tab, places only,
the most recently focused one preselected, else the first in tab order), and the chosen place gets
the split. `t` and `w` keep their meaning: a new tab, a new window.

The landing is its own `Intent` (`SummonWithChamber`) and its own `Command` (`SpawnLanding`):
`plan` (Rule Sl) requires the folder present, and for a split a place still among the worktree's
places and not parked; the split is the mux port's plain split beside the place — never
`execute`'s cast with its Banish. The new pane is activated; in another window the bridge is
asked to raise it (ADR-0036), and the outcome says "asked", never "raised", until the focus feed
records the new pane in the anchor's window (ADR-0038 C3). The new pane is in no listing taken
before the spawn, so a raise request carries its own pane, the window that confirms it and the
words a confirmation shows — for a Jump as for a landing — and a confirmation changes only the
raise words, never a fault. A spawn, activation or title that does not end cleanly is read back from a fresh pane
listing (ADR-0042's outcome rule): "nothing was started" only for WezTerm's own refusal with no new
pane.

Nothing is typed into a pane, no pane is closed, no process is killed, no agent is replaced, and
nothing is written to `state.json`: the new Session is observed like any other.

## Rejected alternatives

- **`Intent::CreateWorktree` through `plan` and `execute`** (slice 1's sketch): `plan` and
  `execute` run on the UI thread, and the facts and the write would block it for as long as a
  hook runs.
- **The creation on the gather worker**: it owns the gather ports; a 600 s write would stall
  every tick.
- **`esc` cancels the creation**: that is killing git and the user's hook mid-setup.
- **Opening the Summon picker after a failed hook** (the worktree exists): its setup may be
  incomplete; the CLI exits 1 for it, and L17's picker follows a creation, not a failure.
- **A `Placement` for the split beside a place**: `Placement` is matched through every arrival,
  move and cast, and `execute`'s `AtPane` is a cast (ADR-0042's own rejection, carried here).
- **Choosing among several places silently, as `gent summon` does**: L7 says two or more open the
  place picker; the CLI has no prompt (L23), the cockpit has the operator.
- **Landing every Summon with its worktree** (headers, agent rows, the Spellbook): L7 names the
  worktree row; the other surfaces keep their arrival until the operator rules otherwise.
- **Guarding only the creation's target, or its project**: the target's path is decided on the
  creation's thread, and the template may put it anywhere — physically inside another project's
  worktree (ADR-0043's physical, recursive scope) — so a narrower guard needs a membership the
  shell cannot read; one creation's length is a short wait.
- **Queueing a removal until the creation ends**: agentlemancer acts on a key when it is pressed; a
  write performed later, on nobody's key, is a write the operator did not see decided.

## Consequences

- New: `agentlemancer_ui` `Overlay::NewWorktree` with `NewWorktreeStage`, `Overlay::LandingPicker`,
  `SummonLanding` and `Overlay::Summon`'s `landing` field, `KeyOutcome::CreateWorktree`; core
  `Intent::SummonWithChamber`, `LandingChoice`, `Command::SpawnLanding`, `LandingSpawn`,
  `LandingAt`, `RefusalReason::PlaceParked`, `ActionBatch::WorktreeWritten`, their lexicon
  phrases; the binary's `creation` module and `Wake::Created`; `worktree::create_for_cockpit`
  and the `create_from`/`Written` split under `gent worktree add`, whose bytes do not change;
  `summon::scope_of` taking the hide globs. The `?` table names `n`.
- New, for the removal gate: `RemovalFacts::creating`, `RemovalRefusal::CreationRunning`,
  `Creations::in_flight`; `scope_refusal` gains gate 5′.
- Changed: `GitWorktreeCreator::create` runs through `agentlemancer-system`'s new
  `run_outliving_with_timeout` (capture files, not pipes); its argv, environment, process group
  and 600 s bound are unchanged, and its outcome classes gain one — `Unread` (`RunFailure::Unread`
  → `WorktreeCreateError::Unread`): git's exit is known and what it and its hooks wrote could not
  be read back; nothing was stopped, and the world is read back as after every other non-clean
  result (`Lost` keeps its `try_wait` meaning only). `gent worktree add`'s bytes are unchanged for
  every other class.
- Tests: `crates/agentlemancer-ui/tests/create_key.rs`, `crates/agentlemancer-ui/tests/summon_landing.rs`,
  `crates/agentlemancer-system/tests/creation_outlives_its_caller.rs` (a caller that exits while the
  hook is held; the hook's later output and setup complete), and J43,
  `crates/agentlemancer-e2e/tests/create_journey.rs` (eight journeys at 92 columns).

## Note 2026-11-11 — Arc 22 slice 1 (proposed with ADR-0057)

The `n` key's creation and `gent worktree add` still outlive their caller. A Spell's `worktree.add`
step shares their plan, argv, environment, hooks and read-back, and is the one creation that can be
stopped: the creator's `create_stoppable` runs git in its own process group and kills and reaps it on
`esc` or quit; the read-back then says what is there (`git was stopped by esc` …). While — and only
while — that step is in flight, the creation exclusions of this ADR (gate 5′, `n`'s
`a worktree is being created already`, the sweep's and the prune's refusals) hold, naming the worktree;
they lift when its settlement is observed. A Spell's `summon` lands by L7 with no preferred pane and
never opens the place picker.

## Note 2026-11-12 — Arc 22 slice 2

The landing shared with a Spell's `summon` gains an optional Summon prompt (one argument of the Harness's own
command line) and a default title for a new tab outside a worktree — the Spell's name (G13); the `s` key and the
Summon picker pass neither and land exactly as before. A Spell's `summon` or `pane` with `at` does not land: it
opens a new tab, a new window or a split beside an earlier Step's pane through `Mux::spawn_layout`, and never opens
the place picker, casts, banishes or rotates the Portal.
