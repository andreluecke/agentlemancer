# ADR-0055: Deleting a worktree with uncommitted work — `D`, after git refuses, behind a typed confirmation

**Status**: Accepted; amended 2026-11-06
**Date**: 2026-11-05
**Amends**:
- ADR-0020 D9/D16 ("`git worktree remove <path>` runs plainly — never `-f`, never a hand-rolled
  dirty check, never a second attempt"): after git refused the plain removal, `D` may run **one**
  second attempt, `git worktree remove --force <path>`, behind its own dialog. git stays the
  authority on whether a worktree is clean: the plain removal always runs first and nothing is
  forced that git would have removed on its own.
- ADR-0043 "The sequence", step 1 ("never `-f`"): it holds for the first attempt of every removal;
  the forced attempt below is a second, separately confirmed request.
- ADR-0045's sweep and ADR-0020's offer after a Bury are **unchanged**: neither ever forces.

**Authority**: the operator's request of 2026-11-05: worktrees the operator wants gone (a
colleague's PR checked out for review, long merged) cannot be removed from agentlemancer when git
reports work in them, and a stronger confirmation for that case is wanted rather than a refusal.

## Context

`D` and `gent worktree remove` run `git worktree remove <path>` and report git's refusal verbatim.
git refuses when its own `git status --porcelain --ignore-submodules=none` in the worktree prints
anything — a modified, staged or untracked file — and, before that, whenever the worktree holds a
**populated submodule**, clean or not (measured 2026-11-05, git 2.56: `fatal: working trees
containing submodules cannot be moved or removed` on a worktree whose `git status` is empty).
Today the only way on is `git worktree remove --force` typed by hand, which defeats the point of
the removal living in the cockpit.

What `--force` destroys is not the same in every case, measured 2026-11-05 (git 2.56):
- modified, staged and untracked files in the worktree;
- a populated submodule's **repository**: it lives in the worktree's admin dir
  (`.git/worktrees/<name>/modules/<sub>`), so its commits that exist nowhere else go too;
- ignored files — but those go with a plain removal already (ADR-0020, ADR-0043 "What it would take
  with it").

One `--force` does not remove a **locked** worktree (git needs it twice); this ADR never passes it
twice.

## Decision

### When the forced attempt is offered

Only from `D` in the cockpit, and only after **this** `D`'s plain removal was refused and read back
(ADR-0043's outcome rule) as still listed and still present. Then agentlemancer reads the **loss
set** — what `--force` would destroy beyond a plain removal — from the worktree:
- `git status --porcelain=v2 -z --untracked-files=all --ignore-submodules=none --no-renames` and the
  populated submodules (`git submodule status`'s entries whose folder holds a checkout), run
  through the removal adapter's own environment — the one git's own check just ran in, filters
  included — so the set is what git's refusal was about, not the read-only probe's sealed reading
  (ADR-0032, whose counts may differ from git's);
- the listing's `locked` flag.

The forced attempt is offered when the loss set is **known**, **non-empty**, and the worktree is
**not locked**. A locked worktree, an empty loss set (git refused for another reason) and a loss set
that could not be read open no dialog: the report stays ADR-0043's, plus one line saying why no
forced deletion is offered (`it is locked`, `git refused for a reason other than uncommitted work`,
`what it holds could not be read`). git's stderr is never parsed to decide anything; it is quoted.

### The dialog

A second dialog, never merged into the first:

```
Delete the worktree "<name>" and its uncommitted work?
git refused: <git's message, verbatim through the inert boundary>
This deletes, with no undo:
  <n> modified · <n> staged · <n> untracked
  <path>
  …                                  (the first 8 paths, then "and <n> more")
  submodule <path> — its repository and every commit only it holds
Type the worktree's name to delete it: [          ]
```

- Words are identical in both vocabularies (ADR-0020 D7's rule: the one moment a directory is
  destroyed, the costume stays out of the way). Every path is foreign text, minted inert at the
  interpolation (ADR-0026).
- **The confirmation is typed**: the worktree's own basename, exactly as the row draws it, then
  `enter`. `y` does nothing here and `enter` on anything but the exact name does nothing but say
  `type "<name>" to delete it`; `esc` leaves with nothing written. The field is the existing
  one-line input of ADR-0044's name field and ADR-0045's Spell input, not a new widget.
- The branch line, the open-pane line and the Dead-Card line are ADR-0043's, carried over from the
  first dialog with the choice the operator made there.

### At the typed confirmation

Everything is decided again on fresh facts, and any difference writes nothing and says what moved:
1. Rule Rw's gates, ADR-0043's scope gates and gate 5′/5″ (a creation or a sweep in flight) —
   a living agent in it still refuses, named, as before. A forced deletion never runs under an
   agent.
2. The loss set is read again and must be **byte-identical** to the one the dialog showed (the
   porcelain output and the submodule list); a path that appeared, vanished or changed its status
   since reopens nothing: the refusal says `its uncommitted work changed since you confirmed` and the
   operator presses `D` again. The comparison is of git's status bytes, not of file contents: an
   edit that leaves a path's status line unchanged is not detected (amendment of 2026-11-06).
3. Not locked.

Then `git -C <root> worktree remove --force <toplevel>` — one `--force`, the toplevel from the
listing, the removal adapter's argv otherwise unchanged — followed by ADR-0043's outcome rule, Bury
and branch steps exactly as for a plain removal: the branch is deleted only when proven merged and
chosen; uncommitted work never counts as a proof of anything.

### No undo

As every removal (ADR-0043 L21): no `u`, and the attempt clears the one-step slot.

## Rejected alternatives

- **Forcing from the sweep (`R`)**: a batch whose rows each destroy different work cannot carry one
  confirmation of what is lost; ADR-0045's "no box for uncommitted changes" stays.
- **Forcing from ADR-0020's offer after a Bury**: the offer is a question agentlemancer raised; a
  forced deletion must be the operator's own request. `D` on the same row reaches it.
- **Forcing from `gent worktree remove`**: the CLI has no prompt by design (ADR-0043 L23); a flag
  would be a forced deletion confirmed by nothing. `git worktree remove --force` by hand remains.
- **A dialog before the plain attempt, from the probe's `✎`**: the probe's counts come from a sealed
  environment and can differ from git's (ADR-0032); git is the authority on what refuses, and a
  worktree git removes plainly needs no second question.
- **Parsing git's refusal text to decide**: it is localised and unversioned; agentlemancer decides
  from its own reading of the loss set and only quotes git.
- **`y` on a second Yes/No dialog**: two dialogs in a row train the same reflex; a typed name cannot
  be given by reflex.
- **`--force --force` for a locked worktree**: a lock is someone's explicit "keep this"; unlocking
  stays a deliberate `git worktree unlock`.
- **Listing every path**: the dialog must stay readable at 40 columns; the counts are complete and
  the first paths show what kind of work it is.

## Residuals

- Between the typed confirmation's re-read and git's own deletion, a process may still write into
  the worktree; what it writes in that window is deleted unseen. The gates exclude agents
  agentlemancer knows of; another program (an editor, a build) is not observed.
- A submodule's commits that were pushed somewhere are safe, but agentlemancer does not ask any
  remote; the dialog says every commit only it holds goes, without claiming which those are.
- Files git ignores are deleted without being listed, as by every plain removal since ADR-0020.
- An edit between the dialog and the typed confirmation that keeps every changed path's status
  line as it was (a dirty file edited again, an untracked file rewritten) is deleted unseen: the
  re-check compares git's status bytes, not contents (amendment of 2026-11-06). The typed name is
  the protection for what the operator was shown; a content snapshot would still leave the window
  between its recheck and git's deletion open.

## Consequences

- New: a forced-removal arm on `Intent::RemoveWorktree`'s refusal path, a `LossSet` read by the
  removal adapter (`agentlemancer-system::worktree_remove`), its dialog (`ConfirmationReason`
  gains the typed-name kind), and the re-check at the confirmation in the binary's `removal` module.
- Changed: `remove_argv`'s "never `--force`, structurally" becomes two argvs — the plain one every
  removal starts with, and the forced one only the confirmed second request can construct.
- Tests: a dirty, an untracked-only and a submodule worktree each offered and removed after the
  typed name; a locked one, a clean-but-refused one and an unreadable loss set never offered; the
  loss set changing between dialog and confirmation writing nothing; a living agent refusing at the
  confirmation; the sweep and the offer never forcing; a journey through the cockpit.

## Amendment 2026-11-06 — the re-check compares status bytes, not contents

**Status**: Accepted.
**Amends**: "At the typed confirmation", item 2, which promised that "a file that changed" since the
dialog refuses.

Measured in the Arc 21 forge (M11, git 2.47.3): two different contents of one dirty file
give byte-identical `git status --porcelain=v2 -z --untracked-files=all --ignore-submodules=none
--no-renames` records. The re-check stays the byte comparison of the porcelain output and the
submodule list, with no content reads; its promise is narrowed to what that comparison detects — a
path appearing, vanishing or changing its status — and a same-status content edit joins the
Residuals. Rejected: a content-identity snapshot of every destructible file (unbounded reads on the
removal path, and the race after its recheck remains); holding #8 for a complete instrument.

## Implementation notes (Arc 21 slice 1, 2026-11-08)

The decision above is unchanged; these notes say where it lives and fix what it left open.
- **Where the offer is made**: only in the cockpit's `Command::RemoveRequestedWorktree` path
  (`execute.rs::requested_removal`), which `D` alone reaches — `gent worktree remove` calls the
  removal sequence directly, the sweep runs its rows in its own jobs and the offer after a Bury is
  `Command::RemoveWorktree`. "Refused" means git ran and **exited with a status code other than
  zero** (a usable or unusable stderr); a run that did not start, timed out, was **ended by a
  signal** (`WorktreeRemoveError::Signaled`: whatever it had written, it did not complete a
  refusal), or whose read-back is not "listed and present" makes no offer.
- **No-offer line**: `no forced deletion is offered: <reason>`, appended to ADR-0043's notice, with
  the three reasons above plus `its name is not valid text`; a lock that cannot be read is `what it
  holds could not be read`.
- **The loss set** is read by the removal port (`WorktreeRemover::read_loss`) through the remover's
  own environment; unmerged records count as modified and staged; a record or submodule line of
  unknown shape, a timeout or a failed read is unread, never empty.
- **The dialog** is the cockpit's own typed-field overlay (`Overlay::ForceRemove`) rather than a
  `ConfirmationReason`: a `Confirmation` re-submits a fixed intent on Yes, the typed field supplies
  the name. Its body is the existing wrapped, scrollable confirmation body; the name sits directly
  above the existing one-line field; ` · ` and ` — ` are the glyph tier's (7-bit in ascii).
- **The first dialog's answer travels whole, as `Answered`**: the branch choice exactly as the operator
  left it (`Checked`/`Unchecked` with the tip the dialog showed proven, `NotProven`, `NoBranch`) and
  the lines it showed (the branch line as answered after any `space` flip, the open-pane line, the
  Dead-Card line). `Confirmation::confirmed()` builds it at every Yes (`y`, `enter` on Yes, the Yes
  click) into `RemoveAnswer::Confirmed`; `plan` stores it in `WorktreeRemoval::answered` (the
  answer's own choice, never the `BranchStep` it decided, which forgets the box and the tip); the
  cockpit hands it with the removal's minted `WorktreeTarget` to `offer_force`. Only a `D` Yes
  produces it: the sweep and the CLI have none, so they are never offered a forced deletion.
- **The branch consent is the first answer, narrowed and never widened.** The typed re-plan decides
  the branch on fresh facts *from the answered choice and tip*: a tip that moved after the first
  dialog (before its Yes or while the second dialog is open) keeps the branch (ADR-0043); a tip that
  moved back is honoured at the tip consented to; a kept answer is never turned into a delete, and a
  moved tip is never re-sampled as new consent. The second dialog shows the answered line verbatim.
- **The capability**: `ForceOffer` (memory-only, minted by `worktree_remove::offer_force`; it holds the
  minted `WorktreeTarget`, the answer, git's words and the loss set) and `ConfirmedForce` (minted only
  by `plan`'s `Intent::ForceRemoveWorktree` arm after the name, Rule Rw, the scope gates, gates
  5′/5″, the lock, the byte-identical loss set and the re-planned removal's target equalling the
  offer's) — the forced argv (`force_remove_argv`) takes a `ConfirmedForce`; `remove_argv` stays
  plain. The lock is read through `RemovalReader::lock` (a `LockReading`, no clock).
- **The typed identity is the raw basename**: `ForceOffer::name` is the listing toplevel's final
  component, compared with the typed text byte for byte; the lossy display name is never the
  identity. A basename that is not valid UTF-8, or holds a control character, can never be typed
  and is refused before any offer exists (`its name is not valid text`), so no lossy surrogate such
  as `work-\u{fffd}` can authorize the deletion of `work-\xff`. In the field `j` and `k` are
  letters: only `up`/`down`/`pageup`/`pagedown`/`home`/`end` scroll the body.
- **Residual added**: a basename that is not valid text is never forced (the plain refusal stands).
