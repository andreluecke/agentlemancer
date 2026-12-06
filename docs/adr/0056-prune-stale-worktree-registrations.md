# ADR-0056: Pruning stale worktree registrations — `P` on a repository's header, behind a preview

**Status**: Accepted
**Date**: 2026-11-08 (Arc 21, slice 1)
**Amends**:
- ADR-0043 "Amends", ADR-0020 D11 ("Never `git worktree prune`", "No `git worktree prune`, not as
  an action and not as tidy-up"): `git worktree prune --expire now --verbose` runs **only** as this
  ADR's explicit, previewed, confirmed action. Nothing prunes as tidy-up; observation never prunes
  (ADR-0032's list of git subcommands the probe never runs is unchanged).
- ADR-0042/ADR-0043's count of git writes: the prune is a fourth kind of write, behind its own
  port (`WorktreePruner`); the forced removal of ADR-0055 is the removal port's second argv.

**Authority**: rulings W4 (2026-11-06: stale `gone` registrations, in this arc, an explicit
user-triggered prune), the operator's park answers Q4–Q8 and Q30, issue #6.

## Context

A worktree whose folder disappeared outside git (a temp-dir cleanup) stays registered; the
cockpit shows its row `gone`, and `D` refuses it because the folder is gone. git's own cleanup is
`git worktree prune`, which is repository-wide: it removes the administrative entry of every
registration git judges stale, and cannot be pointed at one. Measured in the Arc 21 forge (M10) and
again for this design (`crates/agentlemancer-system/tests/worktree_prune.rs`, git 2.47):
- git prunes exactly the entries `git worktree list --porcelain` marks `prunable` **plus** any
  admin entry it cannot list at all (a registration whose `gitdir` file is gone — its checkout may
  still be on disk, and loses its `.git` link);
- `prunable` is not "gone": an empty folder at the path, and a folder this user cannot search
  (`stat` fails with a permission error) are both `prunable`, and git prunes both;
- a `locked` entry is never `prunable` and never pruned; no folder and no branch is touched;
- a targeted `git worktree remove` is not a prune (M10: it refuses an invalid empty folder and
  deletes a restored checkout).

## Decision

**The action.** Uppercase `P` on a repository project's header — no CLI, no click zone beyond
selecting the header; `P` elsewhere says why in `R`'s pattern. Words, identical in both modes, no
glyph, no animation: action `Prune registrations`; key map `P prune registrations`; question
`Prune stale worktree registrations in "<project>"?`; progress `Reading stale registrations`;
compact result `Pruned <n> registrations`; refusal `Registrations could not be pruned`, followed by
inert detail.

**Scope.** Every eligible stale registration of the selected repository, not a selected row.

**The survey (read-only, off the UI thread).** The listing (`--porcelain`, the sealed read-only
probe) and the folder of every `prunable` entry. Eligible: linked, `prunable`, not `locked`, folder
**known gone**. A `prunable` entry whose folder is there or cannot be read refuses the whole prune —
git would prune it too and a repository-wide prune cannot leave it out. No eligible entry, a
listing that cannot be read, or a creation, a sweep or another prune in flight refuses.

**The preview.** A scrollable list of the candidates under the question, Yes/No defaulting to No:
the preview marks its answer (`[No]` on opening; `tab`, `left` and `right` move it and write nothing), `y`, or `enter` while Yes is marked, confirms; `enter` on `[No]`, `n` and `esc` cancel.

**At Yes.** The survey runs again and must find exactly the previewed set; then git's own
eligibility is proved: `git worktree prune --dry-run --expire now --verbose` must report as many
registrations as the preview holds (git writes one line per registration on **stderr**, stdout is
empty — measured, git 2.47.3; the stderr lines are counted, never parsed, and a non-empty stdout or
a dry run that failed or could not be read refuses and writes nothing). Any difference writes
nothing and refuses visibly, naming what moved. Only then `git -C <root> worktree prune --expire now
--verbose`, in the removal adapter's environment (inherited, the five relocating `GIT_*` variables
removed), bounded at 5 s; never an admin-dir deletion, a targeted `worktree remove`, a folder or
branch operation, or any fallback.

**The outcome rule.** After every attempt — clean, non-zero, timed out, lost — the listing is read
back and the result is what it shows: each previewed registration `pruned` or `still registered`,
counted from the read-back (never from the exit code or git's prose); an unreadable read-back says
the result is unknown. The caches are invalidated and a gather requested as after a removal. The
compact result is `Pruned <n> registrations` (n ≥ 1 observed) or the refusal.

**What it never touches.** No Bury, no tracking, seen, fold or alias change, no undo (an unrelated
undo slot stays), no folder, no local or remote branch. The selection stays on its row when the row
remains, otherwise moves to the repository's header. A Card-backed row of a pruned registration may
remain.

## Rejected alternatives

- **Prune from observation, or automatically**: W4 — observation stays read-only.
- **A contextual action on one `gone` row with a targeted `git worktree remove`** (Q30 B): it is not
  a prune (M10), and git's prune cannot be targeted.
- **Deleting the admin directory by hand**: agentlemancer would then own git's bookkeeping format.
- **Previewing from the listing alone**: it misses registrations git cannot list but prunes.
- **Parsing the dry run's words** to name what git would prune: they are localised; the count is
  enough to refuse a disagreement.
- **A CLI verb**: Q5 — no CLI (Reversibility, Hyrum's Law).

## Residuals

- Between the Yes's dry run and the prune another program can change the registrations; the
  read-back reports what happened. No atomicity is claimed.
- An entry `D` is removing concurrently is reported from the read-back like any external change.

## Consequences

- New: `agentlemancer-core::prune` (survey verdict, recheck, report — pure), the
  `WorktreePruner` port, `agentlemancer-system::worktree_prune` (`GitWorktreePruner`), the binary's
  memory-only `prune` module, `Overlay::Prune` and `P`'s phrases in the UI.
- Tests: `crates/agentlemancer-system/tests/worktree_prune.rs` (git's native eligibility), J55
  `crates/agentlemancer-e2e/tests/prune_journey.rs`, and the new modules' inline cases.
- `CONTEXT.md` gains **prune** as its own action — not a Remove, not a Sweep.
