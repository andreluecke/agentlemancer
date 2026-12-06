# agentlemancer

A standalone TUI that tracks, revives, and organizes coding-agent **Sessions** across WezTerm panes — an external observer of the **harnesses** they run in, never their host.

This file is the project's vocabulary: one short entry per word. The rules behind a word live in the ADR named
beside it ([index](docs/adr/README.md)); what the user sees is in [README.md](README.md) and `docs/`.

## The three sentences

Every gesture in agentlemancer is one of the user's three ways of being somewhere relative to an agent:

> **I go to the agent; the agent comes to me; I send the agent somewhere.**

Jump is the first. Call and Resurrect are the second. A send to a new tab or a new window is the third, and it takes
the user along (`ADR-0005`). Banish is the second sentence's shadow: the agent that was here goes out of sight to make
room.

## How to read an entry

```text
  **Term**:
  What it is, in one to three lines, with the ADR that decided it.
  _Plain_: the word plain mode shows
  _Avoid_: words not to use for it
```

(Indented here so the check below does not read the example; a real entry starts at column 0.)

- **The heading is the canonical word.** Identifiers, ADRs and docs use it.
- **`_Plain_`** is the word drawn instead when `config.toml` sets `[theme] mode = "plain"` (`ADR-0015`, `ADR-0051`).
  It changes what plain surfaces show and nothing else. Where one entry is drawn two ways (the action **Bury** and
  the badge `buried`), the line lists both.
- **`_Avoid_`** lists words not to use for the concept in identifiers, in docs, or on the default (necromancer)
  surfaces; some tests check user-facing strings against them. The `_Plain_` word is what plain surfaces show, even
  when it is also on its own entry's Avoid list (Harness: `CLI`): right on a plain surface, wrong in canonical text
  (`ADR-0015`).
- **The entries are checked.** `agentlemancer_core::lexicon` holds the same table in code, and its test
  `context_md_names_every_plain_word` fails `cargo test -p agentlemancer-core` unless:
  - every line that is exactly `**Term**:` (nothing else on the line) names a `lexicon::Term`, and every `Term` has
    such a line here;
  - before the next such line, the entry has a line starting `_Plain_:` that lists that Term's plain words,
    comma-separated, in `Term::ALL` order.
- **A word with no display form** (never drawn alone on screen, so no `lexicon::Term`) is written as a paragraph
  starting `**Term.**`. The test does not read it, and it has no `_Plain_` line.

## Spellings kept by one-way doors

Some files outside agentlemancer's control, or read by older versions, keep a word the vocabulary has since
replaced. They are never renamed (PRINCIPLES.md "Reversibility"):

- **Harness** (was "Agent Program", "program", retired 2026-08-12): the `[programs]` table in `config.toml`, the
  wire names `claude-code`, `opencode`, `omp` and the `program` key in hook event files and `state.json`, the hook
  command line.
- **Crypt** (was "Group", retired 2026-08-12): `state.json`'s `group_order` and the `group` key of each `card_order`
  entry.
- **Raised** / **Raise** (was "tracked" / "track", retired 2026-08-10): `TrackingState`, `TrackingState::tracked()`
  and `state.json`'s `tracked` key. A new identifier that names the action or the standing says `raise`/`raised`; one
  that names the persisted record keeps `track`.
- **Fold**: three stored polarities, `collapsed` (a folded project), `lineage_expanded` (an open Lineage) and
  `folded_chambers` (a folded worktree).

## Language

### Core concepts

**Harness**:
What a Session runs inside, and what agentlemancer detects, monitors and resumes: Claude Code, opencode and omp. It
owns the Session, mints its id and persists it; the **agent** works inside it.
_Plain_: CLI
_Avoid_: Agent Program, program, tool, CLI (the plain word only), assistant, adapter (the implementer's word: right in
the crate, wrong on screen)

**Agent**:
The AI doing the work inside a **harness**: what the user is talking to. Never the harness and never the Session: an
agent is not persisted and cannot be resumed; a Session is and can.
_Plain_: agent
_Avoid_: bot, model, assistant, LLM, harness (its container, not it)

**Session**:
A single conversation with a **Harness**, persisted and owned by that harness, identified by the harness's own session
id, and resumable. It exists independently of any running process.
_Plain_: session
_Avoid_: conversation, chat, instance

**Card**:
agentlemancer's handle on a Session, strictly 1:1: what the user sees, names and acts on. A fresh agent invocation is a
fresh Session and so a fresh Card; resuming a Session brings back its Card.
_Plain_: row
_Avoid_: entry, item, tile

**Catalog**:
Every Session persisted by every **Harness** on the machine, Buried ones included. The sidebar shows only **Raised**
Sessions; the **Finder** browses the Catalog.
_Plain_: session list
_Avoid_: graveyard (flavor only), history, archive

**Raised**:
A Session that has a Card in the sidebar; the counterpart of **Buried**. At first start, Sessions running that instant
are Raised and every other one is Buried; after that, only newly live Sessions Raise themselves, and only the user
Buries (`ADR-0008`). Raised is a standing, not a Card state.
_Plain_: shown
_Avoid_: tracked, active, live, visible, shown (the plain word only)

**Finder**:
The full-screen overlay (`f`, or `F` scoped to one **Crypt**) onto the **Catalog**: every Session, Raised and Buried.
It is where a Buried Session is found and Raised again (`ADR-0016`, `ADR-0033`).
_Plain_: search
_Avoid_: search (that is what the Finder *does*, not what it is), picker, palette, browser

**Crypt**:
A **project**: one collapsible section of the list. A git repository, a plain folder, `~`, or `(no folder)`; observed
from git and the Cards in it, not derived from Cards alone (`ADR-0031`).
_Plain_: project
_Avoid_: Group, folder (the plain word only), section, repo (the Crypt is the project, not the checkout on disk)

**Chamber**:
A **worktree** row of a **Crypt**: one entry of the repository's `git worktree list`, the main checkout included, or a
plain-folder project's single row. Observed, never persisted; its identity is its path (`ADR-0031`, `ADR-0035`,
`ADR-0037`). Created by `n` or `gentle worktree add` (`ADR-0042`, `ADR-0044`).
_Plain_: worktree
_Avoid_: subfolder, room, and — as a Crypt name — chamber

**Place**:
A pane observed this tick whose cwd lies inside a **Chamber**'s path (the longest match wins). Never persisted
(`ADR-0031`).
_Plain_: place
_Avoid_: home tab, location

**Working folder.** A live process's own current directory, read from the OS only inside a worktree removal's scope
gates, for a living Claude Code Session with no recorded folder (`ADR-0043`'s 2026-11-16 amendment, `ADR-0059`). Never
drawn or stored. Not a **Place** and not the Session's folder. _Avoid_: cwd (a pane's), the Session's folder.

**Landing**:
Where a **Summon**'s new pane goes: with its **Chamber**, as a new tab or a split beside one of its Places, never in
the Shadowrealm (`ADR-0042`, `ADR-0044`).
_Plain_: landing
_Avoid_: spot, destination

**Slug**:
A branch name made into one folder name for `[worktrees] path`'s `{slug}`: `fix/1234` → `fix-1234` (`ADR-0042`).
_Plain_: slug
_Avoid_: folder name (that is the whole expansion), sanitized name

**Remove**:
Delete a linked worktree's folder through git, on `d` or `gentle worktree remove`, after the removal's gates; its
branch too only when **proven merged** and chosen. No undo (`ADR-0043`; the forced deletion after git refuses:
`ADR-0055`).
_Plain_: delete
_Avoid_: archive (ADR-0020's offer keeps the identifier), retire, clean up

**Sweep**:
`R` on a repository **Crypt**'s header: tick the worktrees to go, then one confirmation **Remove**s each, one at a
time (`ADR-0045`).
_Plain_: sweep
_Avoid_: purge, prune, clean, clean up

**Prune**:
`P` on a repository **Crypt**'s header: `git worktree prune` for the registrations whose folders are already gone,
after a preview. Touches no folder, branch or Card (`ADR-0056`).
_Plain_: prune registrations
_Avoid_: remove, delete, sweep, clean up

**Proven merged**:
A branch with commits of its own whose changes have all landed on the project's base, or whose pull request GitHub
reports merged at the branch's tip; unknown is never merged. The only licence to delete a branch (`ADR-0043`).
_Plain_: merged
_Avoid_: done, finished, stale

**Hidden**:
The mark on a **Crypt** the user hid, or a **Chamber** a `[worktrees] hide` glob matches, drawn only because a living
agent is still in it. Hiding never hides a living agent (`ADR-0031`).
_Plain_: hidden
_Avoid_: archived, removed

**Needs you**:
The section at the top of the list holding a copy of every Waiting, then every Done, Card (`ADR-0037`).
_Plain_: Needs you
_Avoid_: inbox, attention

**Working**:
The section below **Needs you** holding a copy of every Busy Card (`ADR-0037`).
_Plain_: Working
_Avoid_: running, active

**Agent row**:
An agent's one-line row under its worktree, or under the project header when the project has no worktree rows. Every
agent has one, whatever its state (`ADR-0037`).
_Plain_: agent row
_Avoid_: tree card, home row

**Quiet row**:
The **agent row** of an Idle, Unknown or Dead agent: no reason, a quieter title. `.` hides the Dead ones (`ADR-0037`).
_Plain_: quiet row
_Avoid_: tree card, idle row

**Fold**:
What a project, a worktree or a **Lineage** head hides under it, opened and closed by `space` or its arrow. A fold is
persisted as the user's view and never changes a count (`ADR-0037`).
_Plain_: fold
_Avoid_: hide (that is **Hidden**)

**Divider**:
The one passive line between the sections and the first project, drawn only when a section has a row.
_Plain_: divider
_Avoid_: separator (the blank line two-line Cards once left), rule

**Cells**:
A worktree's three status cells, **development**, **review** and **merge**: their fill is how far the branch has got,
their colour its health (`ADR-0035`).
_Plain_: cells
_Avoid_: badge, status bar, where-badge (retired)

**Cockpit**:
The wider layouts of the one list: S below 80 columns (the sidebar), M from 80, and the **Detail** pane beside the
list from 105 (`ADR-0033`, `ADR-0035`, `ADR-0037`).
_Plain_: cockpit
_Avoid_: dashboard, wide mode

**Detail**:
The **Cockpit**'s right-hand pane: the selected project, worktree or agent, its facts and its actions. In the
immersive mode an agent's detail is its **character sheet** (`ADR-0035`, `ADR-0052`).
_Plain_: detail
_Avoid_: inspector, info pane

**Preview**:
The monochrome tail of the selected agent's own pane, drawn in the **Detail** pane; in the immersive mode it is called
the **Journal** (`ADR-0034`, `ADR-0052`).
_Plain_: preview
_Avoid_: mirror, live view, screenshot

**Zoom**:
WezTerm's own zoom of agentlemancer's pane to its whole tab, toggled by `z` and observed every tick, never remembered
(`ADR-0033`).
_Plain_: zoom
_Avoid_: maximise, fullscreen (WezTerm's own, different command)

**Pull request**:
The GitHub pull request whose head is a worktree branch's push repository and pushed name, as git names them, asked
through the user's own `gh` (`ADR-0034`, `ADR-0048`). Spelled `PR #n`.
_Plain_: pull request
_Avoid_: merge request, MR

**Checks**:
GitHub's check rollup on a **Pull request**'s last commit. "No checks" is not zero checks (`ADR-0034`).
_Plain_: checks
_Avoid_: CI status, build

**Integration**:
An optional bridge into a **Harness**'s own extension mechanism, or into WezTerm's Lua, that improves what
agentlemancer can observe. Installed and removed only by user command (`ADR-0002`, `ADR-0011`, `ADR-0025`).
_Plain_: integration
_Avoid_: plugin (that's opencode's word), hook config

**Spell**:
A user's own workflow that agentlemancer runs: an executable file, run as agentlemancer's own child (here it is the
parent, not the observer), or a **Spell file**. Its output is text to read, never an instruction (`ADR-0023`,
`ADR-0045`, `ADR-0057`).
_Plain_: script
_Avoid_: macro, plugin, hook, recipe, workflow, automation, ritual, job, task

**Spellbook**:
The overlay (`S`) listing **Summon** first and then every Spell agentlemancer can find, read from the **Spell
catalog** (`ADR-0023`, `ADR-0058`).
_Plain_: Scripts
_Avoid_: grimoire, menu, palette, launcher, library

**Portal**:
The one pane the user designates for arrivals to land in; its previous occupant goes to the **Shadowrealm**.
Optional, and a pane, not a Card (`ADR-0005`, `ADR-0007`).
_Plain_: landing pane
_Avoid_: focus slot, focus pane, slot, main pane, primary, active pane

**Shadowrealm**:
The WezTerm workspace named `shadowrealm`, where Banished panes live, alive and out of sight. Being there is
observed, never remembered. The `shadowrealm` badge says where the pane is, never a state: a Waiting Session in the
Shadowrealm still reads as Waiting (`ADR-0009`).
_Plain_: parking, parked
_Avoid_: limbo, parking (the plain word only), hidden (no longer **crypt**: that is now the project's name)

**Detached**:
A Session alive with no terminal of its own (found by its Harness's pid, on no tty). A badge, never a state; Jump and
Call refuse it (`ADR-0006`).
_Plain_: detached
_Avoid_: headless, background, orphaned, lost

**Contested**:
A Session that two running processes in two panes name as theirs. A badge, never a state; Jump, Call and Slay refuse
it until one is left (`ADR-0002`).
_Plain_: contested
_Avoid_: duplicate, conflict, clone, split

**Lineage**:
The line of Sessions one conversation left behind when Claude Code forked it with a copy. One Card per lineage head,
its Dead ancestors folded behind it; proven from the records, never inferred (`ADR-0012`).
_Plain_: older
_Avoid_: chain, history, thread, parent/child session, ancestry

**Superseded**:
A Session another Session was proven to continue: the ancestor half of a **Lineage**. A badge and a relation, never a
state; Resurrecting it forks a new line (`ADR-0012`).
_Plain_: superseded
_Avoid_: obsolete, stale, old, replaced, orphan, parent

### Card states

A Card is in exactly one state. The state words are plain English in both vocabularies.

**Dead**:
No running process for the Session.
_Plain_: Dead

**Busy**:
The agent is actively working.
_Plain_: Busy

**Waiting**:
The agent needs a human: a permission prompt or a question. The only attention-demanding state.
_Plain_: Waiting

**Idle**:
The agent finished and sits at its prompt.
_Plain_: Idle

**Unknown**:
The signals cannot establish what the agent is doing, or whether it is alive at all. Shown as such, never guessed into
another state.
_Plain_: Unknown
_Avoid_: stale, degraded

**Done**:
Idle, plus a finished turn the user has not looked at since. Reading the Card clears it (`ADR-0029`, `ADR-0041`).
_Plain_: Done
_Avoid_: finished, completed, unread, new, notification

**Unread**:
A Card that entered **Needs you** and has not been read since: bold, in memory only (`ADR-0041`).
_Plain_: unread
_Avoid_: new, unseen (that is the seen mark's word, `ADR-0029`), notification

**Cause**:
What raised a **Waiting** state, one word from a closed set: `permission`, `approval`, `question`, `form` or
`screen`. Not a state, never a tool name (`ADR-0035`).
_Plain_: cause
_Avoid_: reason (that is the rule that produced the state), tool

### Actions

**Summon**:
Start a brand-new agent: a fresh Session in a chosen folder with a chosen **Harness**.
_Plain_: Start
_Avoid_: spawn, launch, start (the plain word only)

**Resurrect**:
Bring a Dead Card back to life by running its Harness's own resume in a new pane (`ADR-0017`).
_Plain_: Resume
_Avoid_: revive, restart, resume (that's the harness's own mechanism, not the user action)

**Bury**:
Take a Card out of the sidebar without touching its Session, which stays in the Catalog. Asks nothing; `u` undoes the
last one (`ADR-0020`). Only the user Buries (`ADR-0008`).
_Plain_: Hide, hidden
_Avoid_: delete, dismiss, remove, and **Slay** (a different action entirely — Bury leaves the agent running)

**Jump**:
Focus a live Card's pane. Refused for a pane in the Shadowrealm (`ADR-0005`).
_Plain_: Go to
_Avoid_: goto, focus, activate

**Call**:
Bring a living Session's pane to the user: the same pane, moved, with its agent still running (`ADR-0004`).
_Plain_: Bring here
_Avoid_: fetch, grab, attach, summon (that is a fresh Session)

**Slay**:
Ask a living Session's agent to end: confirmed every time, never forced. The Card and the Session stay (`ADR-0004`).
_Plain_: Quit
_Avoid_: kill, terminate, stop, **Bury** (that only untracks), and **Banish** (that leaves the agent running)

**Banish**:
Send a living Session's pane to the **Shadowrealm**: nothing is signalled or restarted. It happens when an arrival
displaces a pane; there is no key for it (`ADR-0005`).
_Plain_: Park
_Avoid_: park (the plain word only), hide, stash, and **Slay** (that asks the agent to end)

**Cast**:
Send an armed Session to a pane the user points at: a living Session's pane moves there, a Dead one is Resurrected
there, and the pane's occupant is Banished. A Spell is Cast too (`ADR-0017`).
_Plain_: send, picked
_Avoid_: throw, apply, drop, target (that is the *pane*, not the action), aim

**Rename**:
Give a Card a local alias, shown in place of the Session's native title. agentlemancer keeps the alias itself; no
adapter writes the Harness's own title today.
_Plain_: Rename
_Avoid_: retitle, relabel

**Raise**:
Give a Session a Card, leaving it **Raised**: automatically for a running agent, once at first start, and by choice
from the **Finder**. The opposite of **Bury** (`ADR-0008`).
_Plain_: Show
_Avoid_: track (retired 2026-08-10), add, import, restore

### Spell files

**Spell file.** A non-executable `<name>.toml` in the spells folder that agentlemancer reads and never executes: its
**Input**s (each **Answer** is data, never shell source), then its **Step**s, one at a time, stopping at the first
failure. A Step that ran may publish **Result**s (`ADR-0057`). Plain: *script file*.

**Finding.** A located problem in a Spell file (file, line, reason, remedy), found by the one checker that serves the
cast, `gentle spell check` and `gentle doctor` (`ADR-0057`). Plain: *problem*.

**Spell key**, **Key claim**, **Glyph**, **Glyph slot**, **Spell catalog.** A Spell file may claim a digit `1`–`9`
that casts it and carry one glyph drawn in a fixed two-cell slot; two files claiming one digit both lose it. The
catalog is the observed list every reader and every cast reads (`ADR-0058`). Plain: *script key*, *glyph*.

**Layout**, **Anchor**, **Hosted command**, **Handoff**, **Kept shell.** A `summon` or `pane` Step opens a new tab, a
new window, or a split beside its anchor (an earlier Step's pane). A `pane` runs its hosted command in a fresh zsh;
the Step ends at the handoff, and the pane stays a shell unless `then = "close"` (`ADR-0057`). Plain: *layout*,
*beside pane*, *pane command*, *shell*.

**Focus claim**, **Final focus**, **Read-back.** After the last Step, a Spell's Final focus brings one pane to the
front: the last claim, else the last agent summoned, else the last pane opened. It is confirmed by read-backs of the
pane listing. A Final focus is never a Jump: a Jump targets a Card's pane, a Final focus a Spell's own new pane
(`ADR-0057`). Plain: *focus*.

**Raise report.** What the cockpit says after it asked WezTerm to raise another window: that the window's client
reports the pane focused, or does not; never "raised" (`ADR-0025`, `ADR-0038`).

**Summon prompt**, **End of options.** A `summon` Step's first message, passed as one argument of the Harness's own
command line; the end of options is where another program's argv stops being options (`ADR-0057`). Plain: *prompt*,
*end of options*.

**Spell bar**, **Bar slot**, **Overflow**, **Spell arming**, **Bar fade.** In the immersive footer, one slot per
claimed digit; a first click arms a slot (memory only, never a Card's arming), a second casts it; `+N` opens the
Spellbook (`ADR-0058`). _Avoid_: button, hotkey, entry, selection, touch, casting animation.

### Session ledger

**Ledger.** A Session's turns, tool calls, tokens, context left, cost, model and timing, read from the Harness's own
files and shown by `I`, the selected row and `gentle doctor`. Every fact carries its quality and source; a lens, never
a state (`ADR-0049`, `ADR-0050`). _Avoid_: usage (for the whole), stats.

**Checkpoint.** The cumulative `cost-state` record Claude Code writes at exit; a fork's is **inherited** from its
ancestor (`ADR-0049`). _Avoid_: snapshot, total.

**Generation.** A ledger reader's count, bumped when what it has read can no longer be extended or trusted; an older
generation's reading never replaces a newer one (`ADR-0050`).

**Epoch.** The ledger lane's count of source changes heard; a reading begun before a later change is not installed
(`ADR-0050`).

### Timing

Four stats for every Session of every Harness (`ADR-0049`'s 2026-11-06 amendment and 2026-11-08 addendum). Each has a
wall clock (the union of its executions' intervals) and, for model and tool time, a busy sum. They overlap; none is a
share of another, and none is shown on a list row.

**Turn time**:
The wall time of the Session's turns, from a person's prompt to the turn's end. Idle gaps between turns are not turn
time.
_Plain_: turn time
_Avoid_: duration, elapsed, assistant time (retired by ADR-0049's 2026-11-06 amendment)

**Model time**:
The time the model spent on requests. Parallel subagent requests make its busy sum exceed its wall time.
_Plain_: model time
_Avoid_: thinking time, generation time, assistant time

**Tool time**:
The time tools spent executing. A person's answer to a question or a permission is **Waiting time**, not tool time.
_Plain_: tool time
_Avoid_: tool duration, execution time

**Waiting time**:
The wall time a Session waited on a person inside its turns. Partial, never zero, where the source cannot see every
wait.
_Plain_: waiting time
_Avoid_: idle time, blocked time

**Busy time**:
The sum of a stat's execution lengths, one per distinct execution; shown in brackets only when it differs from the
wall time.
_Plain_: busy
_Avoid_: cpu time, total

### Immersive motion

**Motion.** Effects, the title screen and the mascot: a display preference of the immersive mode (`[list] animation`),
never a fact about a Card. A motion runs only on a real outcome and is cleared, never replayed (`ADR-0054`).
