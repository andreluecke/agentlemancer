# ADR-0043: Removing a worktree on request — `D`, `gent worktree remove`, and its branch when proven merged

**Status**: Accepted; amended 2026-11-08, 2026-11-10 and 2026-11-16
**Date**: 2026-10-22 (Arc 19, slice 2)
**Amends**:
- ADR-0020 D13 ("no standalone archive key, no `gent` subcommand"): `D` on a worktree row and `gent
  worktree remove` reach the removal (L3). The offer after a Bury stays as it is.
- ADR-0020 D11 ("no branch deletion, ever"): the **local** branch is deleted when it is proven
  merged and the operator chose it (L8, L9). Never `git worktree prune`; the main checkout stays
  unconstructable as a target.
- ADR-0042's "two git writes": `git branch -D` is the third, behind its own port.
- ADR-0020 D3/D12: **every** removal — `D`, `gent worktree remove` and the offer after a Bury — has
  no undo and clears the undo slot (L21; the arc's aim: "a removal leaves nothing for `u` to
  undo before it"). D12 ("undo after a successful archive still restores the Card") is superseded:
  after Bury → offer → Yes, `u` undoes nothing and the Card stays Buried in the Finder.
- ADR-0020's offer and the outcome rule: a `git worktree remove` that returns an error is read
  back (the listing and the folder) on the offer's path too, and its two preflight refusals say
  what they observed ("gone or could not be read", "could not be confirmed as a linked worktree")
  rather than more.
- ADR-0020 D5 (the offer after a Bury empties a worktree) and its Rule Ar: a worktree is not
  empty while a Session in it is not Dead — the Card just Buried still running, or a Buried or
  never-Raised Session Rule L sees alive or Rule D cannot call Dead — and the offer is a removal,
  so every scope gate below binds it. No offer is made while any of them would refuse, and an
  offer's Yes runs them again on fresh facts and refuses with their words. Its dialog and
  `Intent::ArchiveWorktree` stay.

**Authority**: the operator's rulings L3, L4, L5, L8, L9, L10, L19, L20, L21, L22 and L23 of
2026-10-21.

> 2026-12-03, moved from CONTEXT.md (issue #7): the word `merged` on a worktree row, in its detail's `lines` and on
> the Quest's `git` line is a lighter, display-only claim: ADR-0032's merge fact is `Merged` or `Landed`, or the
> matched pull request is merged with its head at the listed `HEAD` (`agentlemancer_ui::cells::proven_merged`). It
> has no own-work gate and is never this record's proof for deleting a branch; `i` keeps `lines: +x −y`. This
> record's body is left as written.

## Context

ADR-0020 made removal reachable only as an offer after a Bury empties a worktree, and never touched
a branch. After a merge — a local squash merge or a PR squash-merged on GitHub — the operator wants
the worktree and its now-merged local branch gone in one confirmed step, from agentlemancer, without
typing git. `git branch -d` refuses a squash-merged branch, so the deletion must
rest on agentlemancer's own proof.

## Decision

### Proven merged (L4, L5, L8)

A branch is proven merged only when it **has work of its own**, and then by exactly one of:
ADR-0032's merge fact reading **Landed** (every introduced path-and-blob is on the base; at least
one) or **Merged** (the tip is in the base and carries the branch's own recorded work); or `gh`
reporting its pull request **merged with its head at the branch's own tip**.

**Own work is its own fact (L5)**, read before either arm from the branch's reflog by ADR-0032's
existing rule (the creation record, then the newest entry recording a commit, cherry-pick, revert
or true merge, which must be in the tip): `Recorded`, `Nothing` (the tip is still the commit it was
created at) or Unknown (no reflog, no creation record, a ref moved while read, a tip moved with no
such record, or own work not in the tip). Only `Recorded` lets either arm prove anything; `Nothing`
says "it has no commits of its own", Unknown says that whether it has is unknown. The merge fact
cannot stand in for it: `Landed` compares blobs, so a branch created at an already-landed commit
reads `Landed` with nothing of its own (measured 2026-10-22). Unknown, partly landed and unmerged
are never proven. The evidence is named: `merged: landed on main`, `merged: in main`, `merged: PR
#12`. Nothing is fetched: a squash pushed to the remote but not in the local base is not proven by
git until the operator's own fetch.

**The proof is a function of its inputs**: the branch's tip for every proof, and the base's name
and sampled tip for a git proof. It "still holds" only while every input is unchanged. The
dialog carries the branch and its tip, nothing more; Yes proves that same branch at that same tip
again on fresh facts, and that Yes-time proof — its evidence, the base's name and sampled tip —
is the snapshot frozen into the deletion and re-checked before `-D`. A base that moved between
the dialog and Yes is not compared: what the operator confirmed is "this tip is merged", and Yes
either proves it again or keeps the branch.

### The gates (L3, L21)

`D` on a worktree row and `gent worktree remove <path>` decide from facts observed at that moment
(the folder by ADR-0032's own "folder exists" reader, `git rev-parse --show-toplevel`, `git
worktree list`, the refs, the merge fact, the own-work reflog, D10's probe, the panes, and the
Sessions of one tick), and refuse, writing nothing, in this order: the folder is gone — or **could
not be read**, said as such and never as gone; it is no linked worktree's own folder — or **git
could not say**, said as such; it is the main checkout; the worktree listing cannot be read; then
the **scope gates**, one function (`worktree_remove::scope_refusal`) for `D`, the CLI and the
offer's arming and Yes:
- **Where it is on disk.** Every folder the decision compares — the target, each listed worktree,
  the repository's root, each Card's and each un-Carded Session's folder, each pane's cwd — is
  resolved to its physical form at the I/O boundary (`worktree_probe::physical_folder`: the
  deepest existing ancestor canonicalized, the rest appended; any error but not-found is
  **unresolved**, never "elsewhere"). An unresolved target refuses.
- **What it would take with it.** `git worktree remove` deletes ignored files with the folder,
  and a linked worktree under an ignored folder is ignored content to the parent's git (measured,
  review round 1: a nested worktree's uncommitted file erased, exit 0). Another listed worktree,
  or the repository's root, lying beneath the target by its spelling or its physical form
  refuses, named; one whose physical form is unresolved refuses as unknown. Which worktree a
  Session belongs to (its folder's longest prefix among the listed worktrees, the places rule)
  is never read as the deletion's scope.
- **A Session in it that is not Dead** ("an agent is still working in it — Slay it first",
  naming it) — a Card that is not Dead (Unknown counts: alive with insufficient signals), **and a
  Session with no Card** (Buried, or never Raised) that Rule L sees alive or Rule D cannot call
  Dead — in it by its folder's spelling **or** its physical form (a symlink is the folder it
  points to). A living one whose physical form is unresolved, and whose spelling does not place
  it, refuses as unknown — and so does one whose recorded folder is empty or relative: a place
  nobody observed is unknown, never "elsewhere" (`Out` is only ever an absolute spelling and a
  resolved physical form, both placing it elsewhere). A Dead one with an unknown place neither
  refuses nor is Buried. ADR-0011's Bury decides what is drawn, never what may be deleted under
  a running agent; the gate names it, says to Raise it from the Finder, and changes no Bury.
  `Reconciled` gains `uncarded_agents` (`Derived` keeps its shape), from Rule L's all-candidate
  liveness that ADR-0031 V8 already computes; the removal reads it as
  `RemovalFacts::uncarded_agents`.
- **The Catalog was read.** Those Sessions are only the ones a Catalog listed, so for each
  Harness the tick observes, a store that is `Unreadable` — or no observation of it at all —
  refuses: whether an agent is working in it is unknown. A store that is `Absent` (not there: an
  empty listing is correct) or `Read` covers its Harness, per-entry skipped files included — the
  port's own contract, which `reconcile` already applies before concluding from an absence.

Last, D10's detached HEAD with commits nothing else holds.

### The dialog (L19, L22)

`Delete the worktree "<name>"? Yes / No`, default No, then: `[x] also delete branch <b> (merged:
<evidence>)` pre-checked, toggled by `space`, when proven; `branch <b> is kept (not proven merged)`
otherwise; nothing for a detached HEAD; `<n> open pane(s) stay(s): tab …` naming each tab with a
pane in it; `<n> Dead Card(s) in it … Buried with it`. The box drawn and the answer sent are one
value, flipped together.

### The sequence, and the outcome rule

One command carries the requested removal, because a batch is not a transaction and the later
steps depend on what the first did. At Yes the facts are observed again; a branch whose tip is no
longer the dialog's, or that is no longer proven, is kept and the output says why. Then:
1. `git worktree remove <path>`, exactly ADR-0020's write (never `-f`; git's refusal shown
   verbatim). Any result but success is read back — the listing (listed, unlisted, unreadable)
   and the folder (present, gone, unreadable), every combination worded as what it shows; only
   unlisted and gone together is gone. When it is not gone nothing else is written, and a branch
   that was to be kept or deleted is read back before it is named (still there at its tip, no
   longer there, or unknown) — never "kept" unread. Every short form keeps the same distinction:
   "was not removed" only when the listing and the folder both show it there, "unknown" when
   either could not be read.
2. Only when the worktree is observed gone: the Dead Raised Cards in it (and their folded Dead
   ancestors) are Buried. A save that returns an error is **read back**: `Store::save` can fail
   after its rename (the data dir's fsync), so its error says nothing about the file; the report
   says what `state.json` shows — all, none or some of them Buried, or unknown when it cannot be
   read — and that durability is unconfirmed. The cockpit keeps the Bury in memory (ADR-0020 D4's
   convention), marked unsaved when `state.json` is behind it. Nothing retries on its own: the
   Bury reaches the file with the shell's next whole-state save (the operator's next tracking
   action, or a reconcile that changes tracking), and is lost with the session otherwise — as the
   report said.
3. Only when the worktree is observed gone and a deletion was chosen: the proof's inputs are
   re-read from the repository's root (the tip; for a git proof the base's name and tip); only
   when every one is unchanged does `git -C <root> -c core.hooksPath=/dev/null branch -D --
   <b>` run (the branch operand behind `--`, because a valid ref may begin with `-`:
   `refs/heads/--show-current` is one git lists; no repository hook runs, because the arc
   lets only create run the user's hooks — the command-line `core.hooksPath` outranks any the
   repository sets, and without it `branch -D` runs `reference-transaction`, measured; exact
   environment: every `GIT_*` removed, `GIT_TERMINAL_PROMPT=0`, `GIT_NO_LAZY_FETCH=1`; 5 s
   bound; the classified runner). `git worktree remove` stays ADR-0020's argv: measured with
   every hook git knows installed, it runs none. A changed or unreadable input deletes nothing and says which — "kept"
   where the re-read returned the tip, "did not delete it, and whether it is still there is
   unknown" where the branch itself could not be read, "could not be re-read" (never "moved") for
   an unread base; no new proof
   is computed at that seam, because the operator confirmed this one. Any result of `-D` but exit 0
   is read back. `git branch -d` never runs: it judges against `HEAD`, refuses squash merges, and
   adds nothing to the proof.
Only the local branch is ever named; no remote ref, push, fetch or merge exists in any argv.

### No undo (L21)

No removal has a `u` — `D`, the CLI, and ADR-0020's offer alike. Every attempt that reached the
write clears the one-step slot, so `u` never undoes something older across it; a refusal leaves
the slot as it was. The Buried Cards stay in the Finder; Raise brings one back.

### The CLI (L23)

`gent worktree remove <path> [--delete-branch]`: no prompt; the same gates and words; the decision
from one headless tick (gent doctor's composition) that **creates nothing**: no data dir, no
`events/` folder — the store and the event log are read through constructors that do no I/O, a
missing data dir is no Card and no event, and an unreadable data dir or event log refuses rather
than deciding on defaults; every line on stderr, nothing on stdout; exit 0 only when the worktree
is gone and every asked step was done.
`--delete-branch` refuses before any write when the branch is not proven, saying why. When git
does not prove it, the branch has recorded work of its own and `[github] pull_requests` is on, the
CLI asks `gh` once (ADR-0034's bound and environment); without own work no `gh` process starts.
Without `--delete-branch` the branch is kept and the output says so. Outside WezTerm every Session
reads Unknown, so a worktree any Catalog Session's folder (or its physical form) is in is refused;
with every Catalog read, a worktree no Session was ever run in can be removed from any shell.

## Rejected alternatives

- **Three commands in one batch** (`RemoveWorktree`, a branch delete, `SaveTracking`): `execute_all`
  runs every command after a failure, so the branch would be deleted beside a worktree git refused
  to remove.
- **`git update-ref -d refs/heads/<b> <oid>`** (an atomic compare-and-delete): it would delete a
  branch checked out in another worktree and leave its `branch.<b>.*` configuration behind; `-D`
  refuses the first and removes the second. The re-read before `-D` is the compare.
- **Trusting the tick's cached merge fact for the dialog**: it is keyed by the refs lane's tip, not
  by what the row shows; the proof must name the tip it is about.
- **The branch line on ADR-0020's offer**: one dialog for one action; the offer is a question
  agentlemancer raised, and `D` on the same row offers the branch.
- **Refusing outside WezTerm**: an unreadable mux makes every Session Unknown, which already
  refuses; a worktree no Session was ever run in can be removed from any shell.
- **Re-proving at `-D` when an input moved**: deleting on a proof the operator never saw is not
  what was confirmed; keeping the branch is recoverable, deleting it is not.
- **The merge fact's `Empty` as L5's only test**: it is read only for a tip in the base (measured:
  a branch created at a squash-landed commit reads `Landed`).
- **Trusting `Store::save`'s error as "unchanged"**: false after the rename.
- **An automatic retry of a failed Bury save**: a new background write path no ruling asked for;
  the report says what `state.json` shows, and the shell's next whole-state save carries it.
- **Keeping D12's undo for the offer's removal**: L21 binds every removal; an offer is one.
- **Widening `Intent::ArchiveWorktree`/`PlanFacts` to tell the offer's "gone" from
  "unreadable"**: it would change ADR-0020's acceptance tests' constructions for a case `D` names
  precisely; the offer's words now claim only what its facts hold.
- **Longest-prefix membership as the deletion's scope**: it answers which worktree a Session
  belongs to, not what `git worktree remove` deletes; a nested worktree's files go with its parent.
- **Comparing spellings only**: a Session started through a symlink would be "elsewhere" while
  working in the folder being deleted (measured, review round 1).
- **Resolving paths in core**: core does no I/O; the binary resolves every spelling once per
  decision and core compares the results.
- **Refusing on any per-entry skipped Catalog file**: real Claude Code stores carry transcripts
  with no `cwd` (empty files included), so nearly every removal would refuse, and a skipped file
  names no folder to place it by; a `Read` listing is the port's positive claim.
- **Refusing whenever the mux is unreadable**: it already makes every listed Session Undecided,
  which refuses where one is in the worktree; the Catalog's own reach is what bounds the rest.

## Residuals

- A branch whose own commits were made in another clone and only fetched or pulled here has no
  own-work record in this reflog and is never proven merged (fail-closed L5); `git branch -D` by
  hand remains.
- Another repository's checkout inside an ignored folder of the worktree is ignored content to
  git and goes with the removal, as ADR-0020 accepted for ignored files; only this project's
  listed worktrees are known to be worktrees.
- A Session file or folder a Harness's store holds but its adapter skips (unreadable, or no
  `cwd` in its head) is no Session to the Catalog, so it neither refuses a removal nor is Buried
  by one; only a whole store that cannot be read refuses.
- A living Session whose recorded folder is empty or relative cannot be placed, so while it is
  not Dead every removal refuses, naming it ("could not tell whether an agent is working in
  it"); Slaying it, or its ending, lifts the refusal. Guessing a place for it would let a
  removal run under it.

## Consequences

- New: `agentlemancer_core::worktree_remove` (`RemovalFacts` — with `catalogs` and `physical` —,
  `PhysicalFolder`, `Membership`, `membership`, `scope_refusal`, `OwnWork`, `branch_verdict`,
  `MergeEvidence`, `BranchVerdict`, `occupants`, `uncarded_occupants`, `open_panes`,
  `BranchDeletion`, `BranchStep`, `KeepReason`, `WorktreeRemoval`, `RemovalRefusal`),
  `Reconciled::uncarded_agents`/`UncardedAgent`/`UncardedReading`,
  `plan::bury_offer_blocked`, `Intent::RemoveWorktree`/
  `RemoveAnswer`/`BranchChoice`, `Command::RemoveRequestedWorktree`,
  `ConfirmationReason::RemoveWorktree`/`BranchLine`, `Confirmation::toggle_branch`,
  `RefusalReason::RemovalRefused`, `Phrase::RemoveNeedsWorktree`; the port
  `BranchDeleter`/`BranchDeleteError`; `agentlemancer_system::branch_delete`,
  `worktree_probe::{observe_removal, physical_folder, physical_folders}` and
  `WorktreeProbe::own_work` (which `empty_or_merged` now calls); the binary's `removal` module
  (with `complete_facts`) and `gent worktree remove`; `D`, and `space` in the dialog.
- Removed (review round 1): `plan::archive_agent_gate` and `ArchiveRefusal::AgentStillThere` —
  the offer's Yes runs `scope_refusal`.
- Corrected: `Store::save`'s rustdoc (an error after the rename leaves the new contents in place).
- New, read-only: `Store::existing` and `EventLog::existing` (constructors that create nothing).
- Amended: ADR-0020's journeys J12 and J13 seed a Dead Session (the offer is made only over a Dead
  Card), and J12 checks that `u` undoes nothing after the offer's removal.
- Tests: `crates/agentlemancer/tests/worktree_remove_cli.rs` and J42,
  `crates/agentlemancer-e2e/tests/remove_journey.rs` (nine journeys).

## Addendum 2026-11-08 — Arc 21 slice 1

- "The sequence", step 1 ("never `-f`"): amended by ADR-0055 — the first attempt of every removal is
  plain; only `D`'s separately typed second request runs one `--force`, followed by this ADR's
  outcome rule, Bury and branch steps unchanged. `gent worktree remove` stays plain.
- "Never `git worktree prune`" (Amends, ADR-0020 D11): amended by ADR-0056 — `P` on a repository's
  header prunes its stale registrations behind a preview; removal itself never prunes.

## Amendment 2026-11-10 — the removal key is `d`

Ruled by the operator on 2026-11-10. The cockpit's key for this removal moves from `D` (shift+d) to
`d`; everything the key reaches is unchanged — the gates, the dialog, ADR-0055's forced deletion,
and the sweep, which removes each row as the key does.

- **Why.** On the operator's terminal at work, shift+d did nothing in agentlemancer. The list's
  binding matched `D` with or without the shift modifier, so the key most likely never arrived as
  `D`; the cause outside agentlemancer is unconfirmed. And `d` is delete in Neovim and Helix. `d`
  used to hide the Dead agents (ADR-0035's 2026-10-18 note); that toggle moves to `.` (ADR-0035's
  note of 2026-11-10), so `d` does one job.
- **`D` is unbound**, with no alias.
- Every `D` in this ADR's text above and in other ADRs (ADR-0020's 2026-10-22 addendum, ADR-0044,
  ADR-0045, ADR-0055, ADR-0056) means this key, now `d`; the records are not rewritten. git's own
  `branch -D` is unaffected.
- The words: the refusal off a worktree row reads `d removes a worktree — select its row first`
  (plain `d deletes a worktree — select its row first`), and the `?` key map lists `d`.

## Amendment 2026-11-16 — a living Session's working folder in the removal scope (bugfix-3 slice 2, ruling H3)

**Authority**: ruling H3 (B4), issue #12 (b), desk capture D1 (a Claude Code
process's working folder read its launch folder at all 15 readings, and a 0.1 s sampler saw 0 changes in 1 319 samples,
even while its tool shell sat elsewhere); ADR-0059 for the read.

**The evidence, not the gates.** "The gates" above stand in their order, words and meaning. What changes is the
evidence gates 6 and 6b weigh for a living Session whose recorded folder is **empty or relative**. Such a Session reads
`Unresolved` today. Its place now comes from the **working folders** of the pids Rule L1 links to it this tick:
- It is weighed only when the pid's process this tick is attributed to the Session's own Harness, and that Harness's
  working folder was measured to stay its launch folder. Today that is Claude Code alone (D1). opencode and omp
  Sessions stay as before.
- `Reconciled::working_folder_pids` lists those pids.
- `removal::complete_facts`, the one funnel of every decision, reads each pid's working folder **at the decision**:
  - `d`'s Ask and its Yes;
  - the typed confirmation;
  - ADR-0020's offer at its arming and its Yes;
  - the sweep's survey and each row's turn;
  - `gent worktree remove`.
  Nothing is cached across a dialog. The read resolves each folder's physical form with the rest.
- `worktree_remove::session_membership` places the Session:
  - **any** working folder inside the target → `In`, refused as "an agent is still working in it", naming it;
  - every one read, absolute and physically resolved outside → `Out`, no refusal on its account;
  - otherwise (no linked pid, a liveness by Rule L2 alone, a read that failed, a relative, non-UTF-8 or deleted
    folder, an unresolved physical form) → `Unresolved`, refused with today's words.

**A recorded folder keeps its meaning.** A Session whose recorded folder is absolute is placed by that folder alone. The
working folder never turns a recorded `In` into `Out`. In this design it does not turn a recorded `Out` into `In`
either; the operator's answer to the design's open question O2 decides this.

**Never a folder.** The working folder is evidence only inside this scope:
- It is not the Session's folder, the Finder's, doctor's or Summon's.
- It is never drawn or stored.
- It is never a guess from a project-directory name, and never the status record's `cwd`.

**Residual, as for any recorded folder.** A Claude Code session launched with `--add-dir B` in folder A has its tools
working in B while its process works in A (D1). It reads `Out` of B, as a Card whose recorded folder is A reads today.
