# ADR-0020: Archive: the first git write

**Status**: Accepted; amended 2026-09-08, 2026-10-20, 2026-10-21, 2026-10-22, 2026-11-08 and 2026-11-16

> 2026-12-03: files cited below were renamed: `crates/agentlemancer/src/testkit.rs` (`crate::testkit`) is now `crates/agentlemancer/src/test_doubles.rs` (`crate::test_doubles`), and `crates/agentlemancer-ui/tests/targeting_v2b.rs` is now `spell_targeting.rs`. This record's body is left as written.

Burying a Card stops asking for confirmation and becomes undoable; a Bury that leaves a
**chamber** (Arc 1's word for a linked git worktree) with no rows offers, once, to remove that
worktree — agentlemancer's first destructive `git` write. Decided 2026-08-23 (grilled four rounds,
23 rulings ratified against initiative 3's Arc 2 plan). Code baseline `d31e850` (Arc 1 merged): 1852
tests passing, 69 `#[ignore]`d e2e, zero clippy/rustdoc warnings, `cargo fmt --check` clean.

## Context

Every `git` invocation in the tree before this arc is a **read**
(`agentlemancer_system::repo_probe`). The chamber model (`docs/adr/0019-chambers.md`) already carries
worktree identity per tick as a `ChamberId` (the worktree's own toplevel path), never persisted.
This arc adds the program's first **write**, and the four rounds of grilling spent themselves
almost entirely on making that write small and its blast radius provably bounded — see
"Decisions" below.

## Decisions

### D1/D2 — Bury asks nothing, and the field that only ever answered that question is gone

`ConfirmationReason::BuryLive` is removed, not bypassed; `Intent::Bury::confirmed` goes with it,
compiler-forced at every construction site (40 measured `Intent::Bury`, 17 `BuryLive`). Bury was
always reversible — a buried Session stays in the Catalog and `enter` on its Finder row Raises it
— so the confirmation only ever bought *surprise*, and D3's footer offer buys that better.
`SlayLive` and `ResurrectSuperseded` are untouched. `plan_bury`'s body (Rule B,
`crates/agentlemancer-core/src/plan.rs`) is simplified in place rather than left `todo!()`: it sits on
`plan()`'s hot path, reachable by every pre-existing Bury-refusal test not enumerated in R-tests
(e.g. an unknown or already-untracked Card), and a stub there would panic tests this arc did not
touch — the same argument `docs/adr/0019-chambers.md`'s own "Honest negatives" makes for
`chamber_blocks`/`plan_move_card`.

### D3 — Undo: one step, in memory, Bury only

`u` (unbound before this arc) restores the Card's *previous* `Standing`. Nothing is persisted:
burying only ever replaces one `standing` entry, so position returns by itself when
`card_order` is untouched, and undo dies with the process by construction. The slot's lifecycle —
holds only the latest successfully persisted Bury, replaced by the next one, left alone by
unrelated actions, consumed once by `u` — is a value (`crate::bury::UndoSlot`, the shell's own
private state, never `state.json`), not a rule scattered across call sites. `u` with nothing valid
to restore refuses honestly (`RefusalReason::NothingToUndo`), including when `tracking` no longer
agrees with what that Bury actually wrote (the Card was Raised again from the Finder, or the store
changed underneath) — restoring a stale standing over a newer choice would be exactly the harm
wave 29's burial provenance already ruled against.

**"Restarting loses it" is proven, not merely stated (`F16-I1`, the 2026-08 design review's third
round).** `a_fresh_shell_has_nothing_to_undo` only shows a brand-new `Shell`'s own `undo` field
defaults to `None` — true even if a future change made `Shell::open` persist and restore the slot
from disk, since that test never earns one first.
`u_after_a_restart_refuses_because_the_slot_never_left_the_old_process`
(`crates/agentlemancer/src/run.rs::archive_undo_tests`) earns a real slot on one `Shell` via a real
Bury, then constructs a **second, independent** `Shell` over the exact same on-disk directory
(`shell_over` opens a fresh `Store`/`EventLog` each call — what a real restart does, not a fixture
shortcut) and drives a real `u` there, asserting it refuses honestly. Verified red (on
`bury_completed`'s `todo!()`) then green (a throwaway chain: `bury_completed`,
`chamber_emptied_by_bury`, `archive_safety`, `bury_success_outcome`, `plan_undo`), then reverted.

### D4 — The offer follows a *completed* action, and emptiness is decided in the pure core

`Planned` gained no fourth variant: the archive question is not a `plan()`-time
`NeedsConfirm` at all, because nothing about it can be known until `Command::SaveTracking`
*returns*. Instead, `crate::bury::bury_completed` (`crates/agentlemancer/src/bury.rs`) is a new,
pure-enough (no I/O; it takes the tick's own `Derived` and `chamber_of`) function the shell calls
only after it knows the save succeeded — never optimistically after merely building the command.
It returns `BuryCompletion { undo: Option<UndoSlot>, empties_chamber: Option<ChamberId> }`;
`empties_chamber` comes from `agentlemancer_core::plan::chamber_emptied_by_bury`, the actual A4
decision, over `Derived::cards` as it stood *before* the bury (so a folded ancestor the buried
Card was itself hiding is still visible to the check). A failed save calls neither: the caller
(`Shell::act`, `crates/agentlemancer/src/run.rs`) only reaches `bury_completed` inside the branch that
already knows `batch.outcomes.first()` was not `ActionOutcome::Failed`. This is ADR-0017's
spawn-receipt rule — a completion is what actually happened, never what was merely planned — in a
new place, and it is why D4 needed its own test at the *execution* seam
(`crates/agentlemancer/src/bury.rs`'s inline `#[cfg(test)] mod`, crate-private): every plan-level A4
case tests planning and would still pass under an optimistic implementation that set the slot
before the write returned.

### D5 — Membership, never rendering

`chamber_emptied_by_bury` reads `Derived::cards` and the tick's own `chamber_of` map — never
anything a collapsed Crypt or a folded lineage fold removed from the screen. A **Dead** Card in
the chamber counts as present; an already-buried Catalog entry for that folder does not block and
is not mentioned (buried Cards aren't in `Derived::cards` to begin with). The one case that needs
an explicit check is the opposite shape: the Card being buried was itself a lineage head with
Dead ancestors folded behind it — those ancestors have no `Derived::cards` entry of their own, so
a non-empty `card.lineage.folded` on the Card being buried reads as "still occupied."

### D6 — Target minting is type-enforced

`agentlemancer_core::domain::WorktreeTarget` mirrors `VerifiedPane`/`AttributedProcess`: both fields
`pub(crate)`, constructible only via `WorktreeTarget::mint(root, toplevel) -> Option<Self>`
(`for_test` outside the crate delegates to the same function) — **not** a bare struct literal and
**not** a `compile_fail` doctest over an always-succeeding constructor, which is what this ADR's
first draft shipped and the design critic correctly rejected (F8-I5): a test that only checked two
unequal `PathBuf`s stayed unequal proved nothing about the main checkout. `mint` itself refuses,
returning `None`, exactly when `root == toplevel` — the main checkout's own shape, since its
repository root *is* its own toplevel. This is real enforcement, not a documentation promise: the
only constructor either side of the crate boundary has cannot be called successfully with a
main-checkout path, and `Option`'s own type forces every caller — `plan_archive_worktree` included
— to handle the refusal. Pinned directly:
`a_worktree_target_is_unmintable_for_the_main_checkout_by_construction`
(`crates/agentlemancer-core/tests/archive.rs`) calls `WorktreeTarget::for_test(root, root)` and asserts
`None`. The confirmed `Intent::ArchiveWorktree` is re-planned fresh from the tick current when the
user answers (`ConfirmationReason::SlayLive`'s own doc explains why, on a pid; D6 is the same
discipline applied to a path): `plan_archive_worktree` re-derives `folder_exists`, `repo_root`,
`chamber_of`, and D10's gate (carried on the `Intent` itself — see D10 below, not on `PlanFacts`),
and refuses without ever building `Command::RemoveWorktree` on any mismatch, `mint` returning
`None` included.

**Correction (`F14-I2`, the 2026-08 design review's second round): `repo_root`/`chamber_of` alone
were not enough facts.** `PlanFacts::repo_root` names *a* repository root reachable by walking up
from any directory inside it — true of an ordinary subdirectory of the main checkout exactly as
much as of a linked worktree's own toplevel, so `mint(root, folder)` could be reached with `folder`
naming a directory nobody ever asked to have removed, as long as *some* ancestor of it resolved a
repository. Fixed by adding a second, freshly-observed witness: `Intent::ArchiveWorktree` gained
`toplevel: Option<PathBuf>`, attached fresh by `Shell::enrich`'s new `worktree_toplevel_probe`
(one `git rev-parse --show-toplevel` for the *exact* offered folder, mirroring `detached_head`'s
own re-derivation discipline exactly) — `plan_archive_worktree` refuses
`ArchiveRefusal::NoLongerLinkedWorktree` unless this equals `folder` precisely, and only then
attempts `mint`. A second, independent gap closed in the same fix: the confirmed-seam repopulation
re-check (D5) used to trust `Derived::cards` membership alone, which is still *this tick's pre-Bury
snapshot* at the moment `enter`/`y` answers the dialog — it still lists the very Card whose Bury
raised the offer, because Bury only updates `TrackingState` synchronously, not `Derived` (only the
next poll recomputes that). `plan_archive_worktree` now also takes `tracking: &TrackingState` and
counts a Card as occupying the chamber only when `!tracking.is_buried(&card.id)` as well as a
`chamber_of` match — `chamber_emptied_by_bury` (D4, decides whether to *offer* at all) needed no
equivalent fix, since it already receives the exact `buried: &CardId` to exclude and never had this
ambiguity. Two new tests pin both: `an_ordinary_repository_subdirectory_is_refused_never_minted`
and `a_stale_pre_bury_card_row_is_not_treated_as_reoccupying_the_chamber`
(`crates/agentlemancer-core/tests/bury_undo_archive.rs`).

### D7 — The dialog: minimal, and byte-identical in both vocabularies

`Delete the worktree "fix-1234"? Yes / No` — the worktree's own basename, exactly as the chamber
header draws it. Deliberately identical in `Words::Necromancer` and `Words::Plain`, the second
precedent (after `RefusalReason::AtChamberEdge`) for CONTEXT.md's own rule that some entries are
"boring words that a synonym would only make worse" — here because this is the one moment a
directory on disk is destroyed and the costume must not stand between the user and that fact. No
path, no branch name, no file counts. (`fix-1234`, not the brief's first-draft `fix/1234`: a
filesystem basename cannot contain `/`.)

### D8 — A typed default answer

`Confirmation` gained `default: ConfirmationDefault` (`Yes`/`No`, no bare `bool`).
`handle_confirm`'s `enter` now answers the default rather than unconditionally confirming — Yes
for every confirmation shipped before this arc (unchanged rendering and behaviour, regression-
pinned for `SlayLive` and `ResurrectSuperseded`), No for the archive dialog. `y`/`Y` and
`n`/`N`/`esc` keep their meanings everywhere. This is a necessary in-place change to
`handle_confirm` (`crates/agentlemancer-ui/src/input.rs`), not a `todo!()`: hundreds of pre-existing
confirm-dialog tests exercise `enter`, and a stub there would break the baseline. The drawn dialog
must show which answer is the default — **already implemented**, not left to a task: see D15
below, whose own `confirm_keys_for` is exactly this rendering, landed as real, architect-owned
code on this tree.

### D9/D16 — git is the authority; a quote is only ever a real quote

`git worktree remove <path>` runs plainly — never `-f`, never a hand-rolled dirty check, never a
second attempt — and its own message is what the user reads. `WorktreeRemoveError` (new port
error, `agentlemancer_core::ports`) is a closed `thiserror` enum with five structural variants:
`Unavailable`, `Timeout`, `FolderGone`, `CommandFailed { argv, stderr: String }` (git ran and
refused with a **usable** message), and `CommandFailedUnusable { argv }` (git ran and refused, but
its stderr was empty, whitespace-only, or not valid UTF-8) — retriable-vs-terminal is structural
(`WorktreeRemoveError::retriable`). Usable-vs-not (D16: non-empty, not whitespace-only, valid
UTF-8) is decided once, at construction, by the smart constructor `WorktreeRemoveError::
command_failed(argv, &raw_bytes)` (`F8-I7`/`F20-I4` below), never re-derived at a render site; only
`CommandFailed`'s own (guaranteed-usable) `stderr` may be quoted, and even then through the same
control-character discipline wave 30 established for native titles (the notices list is
`Paragraph`-rendered, which does not filter control characters the way `Buffer::set_string`
does) — never `scrub_title_text` verbatim, which collapses newlines a multi-line git message
needs. Every other case renders through its own typed structural reason, never an empty or
fabricated quote.

**Corrected (`F18-I1`, Round 7): scrubbing lives inside `full_in`/`compact_in` themselves, not at
the shell's own call site.** An earlier round's design had `execute::remove_worktree` scrub the
full text itself (a local `scrub_multiline` helper) before building the notice, and left the
footer reading `error.compact_in(words)`'s raw, unscrubbed first line directly — the notice was
safe, the footer was not, and the review caught it live. Fixed by moving the discipline to the
one place both tiers actually read from: `WorktreeRemoveError`'s own `CommandFailed` arms in
`full_in` (the whole message, scrubbed per line and rejoined with its own newlines — new private
helpers `scrub_stderr`/`scrub_stderr_line`, `agentlemancer_core::ports`, built on the same
`domain::is_title_text` wave 30 uses) and `compact_in` (the first line, scrubbed). This is also
more robust than the shell-side design it replaces: `WorktreeRemoveError` is a `pub enum`, so
Rust gives every variant's fields the same visibility as the enum itself — the doc's own claim
that `CommandFailed` is "constructible only via `command_failed`" was never structurally
enforced (any caller in any crate can write the struct literal directly, and this ADR's own test
suite already does, deliberately, to build fixtures), so scrubbing at construction time would
have protected only callers that happened to go through the smart constructor. Scrubbing at the
two render sites protects every caller unconditionally, regardless of how the value was built.
`execute.rs`'s local `scrub_multiline` is deleted — nothing calls it any more.

**Corrected (`F18-I2`, Round 7): the removal-success footer is now a named, typed carrier, not a
bare `done(action, ...)` format string.** `agentlemancer_core::ports::worktree_removed_summary(name,
words) -> (String, String)` is D17's own carrier for A8's success case, written out per
vocabulary exhaustively (necromancer "`{name}` removed", plain "`{name}` deleted" — the same
worktree/folder, removed/deleted pairing this ADR's other archive prose already uses), mirroring
`bury_done_summary`'s own shape and placement discipline. `execute::remove_worktree`'s own
contract now builds `ActionOutcome::Done` from this carrier's pair directly, never through
`done()`'s generic `"{action}: {summary}"` shape.

**Corrected (`F20-I3`, Round 8): `GitWorktreeRemover::remove`'s own contract only checked folder
existence before spawning `git`, which cannot catch the folder vanishing *during* the call.**
`repo_probe.rs`'s own `RepoProbe::run` re-checks `folder.exists()` at every point it could
possibly observe the difference between "git failed" and "the folder is gone" — before spawning,
after a spawn error, and after a timeout — and `worktree_remove.rs`'s contract had only mirrored
the first of those three, then added a fourth case `RepoProbe::run` never needed (a non-zero
*exit*, which `repo_probe`'s own read-only probes rarely produce as a real refusal) without
re-checking existence there either. Fixed: the contract now states all four checks explicitly,
including the new one — after git exits non-zero, re-check `target.toplevel().exists()` one more
time before building `command_failed`; `false` means the folder disappeared *during* the call,
reported as `FolderGone`, never as a git quote for a folder that is no longer there to have
refused anything. A new acceptance test,
`a_folder_that_vanishes_during_the_call_is_reported_as_folder_gone_not_a_command_failure`
(`crates/agentlemancer-system/tests/worktree_remove_adapter.rs`), drives this with a `git` stand-in
script that deletes the worktree itself before exiting non-zero — the existing
`a_gone_folder_is_reported_structurally_not_as_a_command_failure` test deletes the folder
*before* calling `remove` at all, which only exercises the first check and cannot reach the race
the review named. Verified red-then-green via a throwaway `remove_argv`/`remove` implementing
the corrected four-point contract (all `GitWorktreeRemover`-related tests in the file green,
including the new one; the four `detached_head_facts` tests remained correctly red on their own,
separate, still-`todo!()`'d stub), then reverted.

**A8's own consequence — the Card's `Standing` — is now proven at the shell level, not just the
footer/notice split (`F16-I2`, Round 6).** `execute.rs::worktree_removal_tests` exercises
`remove_worktree`'s two-tier rendering in isolation and has no `TrackingState` to read at all.
`a_git_refusal_at_the_confirmed_seam_leaves_the_card_buried`
(`crates/agentlemancer/src/run.rs::archive_undo_tests`) drives a real Bury through a real `Shell`
against a real, still-safe git repository, with a new test double,
`crate::testkit::RefusingWorktreeRemover` (always returns a usable `CommandFailed`, standing in
for git's own dirty-worktree refusal), and asserts `shell.tracking.standing(&id)` reads
`Standing::Buried` both immediately after the Bury and again after the failed removal — a failed
`git worktree remove` must never change what Bury already decided. Verified red (on
`bury_completed`'s `todo!()`) then green, then reverted.

### D10 — Exactly one gate of agentlemancer's own

A detached `HEAD` carrying commits no ref holds is the single case git *permits* and work is
genuinely lost (the branch is never deleted, D11, so a branch's commits survive removal; a
detached `HEAD` holds nothing back). `agentlemancer_core::domain::DetachedHeadFacts { unreferenced_commits:
u64 }` is the probe's own fact type — **one field**, from **one** `git` call, a deliberate
redesign (F8-I4) of this ADR's first draft, which paired a separate `detached: bool` read with the
count from two sequential calls and so admitted a real race: `HEAD` moving between the two reads
could pair `detached=false` with a stale positive count and misread `Safe`. The single count
already answers D10's whole question on its own — a `HEAD` sitting on a branch has every one of
its own commits reachable via that branch, so the count is structurally `0` there regardless of
whether `HEAD` happens to be detached; "detached-ness" was never the fact D10 needed, only "would
removing this worktree lose commits nothing else holds" was. `agentlemancer_core::plan::archive_safety`
answers `ArchiveSafety::Safe` or `Unsafe(ArchiveSafetyRefusal)` — `UnreferencedCommits { count }`
or `ProbeInconclusive`, kept as two distinct cases (D17b) because "danger was found" and "we
could not look" must not render alike. The probe: `git -C <folder> rev-list --count HEAD --not
--branches --tags --remotes` (the `-C` is load-bearing: `RepoProbe::run` never calls
`Command::current_dir`, so an argv missing it silently reads the wrong directory — F8-I3 found this
by proving the adapter test could fail for the right reason before it could pass). `None` (probe
errored, unavailable, or timed out) reads as `ArchiveSafetyRefusal::ProbeInconclusive` — fails
closed, the same as a positive count. **The gate runs twice, and neither reading travels on
`PlanFacts`** (a second redesign, F8-I8): `Intent::ArchiveWorktree` itself carries
`detached_head: Option<DetachedHeadFacts>`, attached fresh by `Shell::act`'s own `enrich` step
immediately before `plan` is called — once when `Shell::offer_archive` first raises the question
(no dialog opens on `Unsafe`; a notice names the count or the inconclusive probe), and again, from
a brand-new probe, when the confirmed `Intent` comes back through `enrich` and into
`plan_archive_worktree` — because offer-time evidence is stale the moment a human is looking at a
dialog: a commit can become unreferenced while it stands open. A plan-level test proves the second
read alone refuses without ever building `Command::RemoveWorktree`
(`the_gate_runs_again_at_the_confirmed_seam_and_refuses_without_a_command`,
`crates/agentlemancer-core/tests/bury_undo_archive.rs`). That test alone is not the two-gate proof A7
asks for — it calls `plan` once, with an already-unsafe fact, and never observes `Shell::
offer_archive` deciding to open a dialog at all (F10-I2). The actual two-gate sequence — safe at
offer time, unsafe by the time the user answers, and the removal port **never called** — is proven
at the shell seam against a real, mutated git repository:
`offer_archive_arms_a_dialog_when_safe_then_the_confirmed_seam_refuses_without_calling_the_remover`
(`crates/agentlemancer/src/run.rs`, `archive_undo_tests`), using a `RecordingWorktreeRemover`
(`crates/agentlemancer/src/testkit.rs`) whose own call count the test asserts stayed zero.

**Corrected (`F16-I4`, Round 6): `RepoProbe::detached_head_facts`'s own public rustdoc still
described the withdrawn two-read design.** `crates/agentlemancer-system/src/repo_probe.rs`'s outer doc
comment (what `cargo doc` renders, and what a builder reads first) said "two plain reads:
`git rev-parse --abbrev-ref HEAD` … and `git rev-list --count …`" — the shape F8-I4 replaced two
rounds ago — while the inline "Builder's contract" comment immediately below it already correctly
described the single-read design this section states. Rewritten to match: one read, and the
now-unnecessary second read is named and explained as deliberately removed, not merely omitted.

**The withdrawn unpushed-commit gate.** An earlier draft of this brief proposed refusing on
unpushed-but-branched commits too. Measured and withdrawn: on a branch, the branch's own commits
survive worktree removal regardless of whether they are pushed anywhere (D11 — the branch is
never deleted), so that gate would have refused a case that is actually safe, protecting nothing
while lying about the risk. **Corrected (`F14-I2`):** an earlier round of this ADR named a pin,
`an_ordinary_branch_is_safe_even_with_a_positive_probe`, that was never written and never could
be — after F8-I4's one-count redesign (D10, above), "ordinary branch" and "positive probe" are
not two independent conditions to combine in one fixture: a `HEAD` sitting on a branch has every
one of its own commits reachable *through* that branch, so `unreferenced_commits` reads
structurally `0` there, and a positive count is exactly `archive_safety`'s definition of
`Unsafe` (`a_positive_unreferenced_count_is_unsafe`, `bury_undo_archive.rs`). What actually pins
"the withdrawn gate cannot creep back in" is the conjunction of two real tests:
`an_ordinary_branch_checkout_has_zero_unreferenced_commits`
(`agentlemancer-system/tests/worktree_remove_adapter.rs`, against real `git`) proving the structural
zero on an ordinary branch, whatever its push state, and `a_zero_count_is_safe`
(`bury_undo_archive.rs`) proving `archive_safety(Some(DetachedHeadFacts { unreferenced_commits:
0, .. })) == ArchiveSafety::Safe` — together, never separately, since either alone leaves open
whether an ordinary branch and a zero count actually coincide.

### D11 — Never the branch, never the main checkout, never anyone else's leftovers

No branch deletion, ever. No `git worktree prune`, not as an action and not as tidy-up. A
main-checkout Crypt emptying by Bury offers nothing — not refused at runtime, unconstructable
(D6). Gitignored files inside the worktree are lost silently by any `git worktree remove`; the
brief's own ruling is not to account for them (D9: git's own behaviour, not agentlemancer's to narrate
around).

### D12 — Undo after a successful archive still restores the Card

**Superseded, 2026-10-22, by ADR-0043** (Arc 19 slice 2, ruling L21: "No `u` undo for the
removal"): every removal — this offer's included — clears the undo slot on every attempt that
reached `git worktree remove`, so after Bury → offer → Yes, `u` says `nothing to undo` and the
Card stays Buried in the Finder, where Raise brings it back. The text below is kept as the record
of what D12 decided.

Undo does one thing, always: it restores `Standing`.

**Correction, 2026-08-24 — this decision's second sentence was FALSE and is withdrawn.** It read:
*"After a successful archive the restored Card reads gone-folder — a real, already-supported,
honestly-rendered state, not a new one this arc invents."* An adversarial QA pass against a live
agentlemancer measured the opposite, and the source confirms it: a **Raised** Card whose folder has
vanished reads as an ordinary `Idle` Card with no marker anywhere — not in the sidebar, and not in
the Finder, whose purpose-built `Phrase::FinderGoneFolder` marker is populated only from the
budgeted enrichment cache, and `run.rs`'s enrichment planner **excludes rows that have a Card**
(`.filter(|card| !self.catalog.is_raised_now(…))`) on the reasoning that "a row with a Card already
carries everything a probe could tell us." That reasoning holds for every fact except this one:
`Derived`'s `Card` carries the folder's **path** and nothing about its **existence**, so there is
no channel by which a Raised Card can learn its folder is gone. The Crypt header additionally falls
back to the basename of the now-nonexistent directory, visually indistinguishable from a folder
that is still there.

The marker mechanism itself is sound and was verified working for a **buried** row on the same
gone folder (`Unknown · no crypt · buried`). The gap is specific to Raised rows.

Undo's own behaviour is unchanged and correct — it restores `Standing`, nothing more. What was
wrong was this ADR's claim about how the result then *renders*. The underlying gap is filed as its
own backlog item; it is **not** the separately-recorded ADR-0016 negative about the Crypt header
(that one is about the header's own wording, this one about the Card and the Finder row), and it
predates Arc 3, which changed no agentlemancer behaviour at all.

### D13 — Reachability is deliberately narrow

No standalone archive key, no chamber-header action-strip letter, no `gent` subcommand. A worktree
whose Sessions were buried earlier is unreachable from agentlemancer on purpose — lazygit and plain
git exist, and the brief records this as an accepted hole, not an oversight.

### D14 — Summon becomes chamber-aware

`open_summon`'s folder choice moves to the selected row's own chamber folder when it has one, else
the Crypt's — the folder line's existence and its full-path-then-visible-truncation rendering
(`draw_summon`) are unchanged; only *which* folder is chosen changes. **Corrected (`F8-I5`):** the
helper this call site reads was renamed from `selected_crypt_folder` to `selected_summon_folder`
this round, and its doc now states this target contract directly — the old name and doc described
only the Crypt-only answer D14 already said would change, which is exactly the kind of doc-vs-code
lie this arc exists to close. Its *body* is still Crypt-only on this tree (`UiState::
chamber_identity` is never consulted) — left to its own task, which must distinguish a chamber
path from its Crypt root and cover two same-basename chambers (Arc 1: identical header text,
never merged, so a test comparing basenames alone proves nothing about which folder was actually
chosen).

### D15 — Confirm dialogs bind the mouse

`Overlay::Confirm` used to return `Ignored` for every mouse event — this arc's one destructive
flow would otherwise be keyboard-only at exactly the moment that matters. Implemented on this
tree, by the architect, for the same reason (d)–(e) above are: it is shared-layout scaffolding
(the `card_action_at`/`overlay_layout`/`click_finder` discipline this codebase already uses for
every other overlay's hit-testing), not coder-owned business logic, and three rejected rounds
(F8-I1, F10-I1, F12-I1) made it the single most expensive thing to leave unresolved for a build
region to invent independently.

**Corrected (`F14-I1`, the 2026-08 design review's second round): a width-midpoint split was
rejected.** The first version of this section (and its round-4 tests) split `overlay_layout`'s own
`keys_row` at its raw width-midpoint, making *every* cell in the row actionable — including blank
padding past the drawn text and the gap between the two phrases — and the round-4 tests clicked
column 0 and the rightmost column rather than the phrases themselves, so a click that landed
somewhere the screen drew nothing could still fire an answer, and the tests could not have
caught it (both hardcoded expectations were themselves derived from the same midpoint math, making
them tautological). Both defects are structural in the fix, not patched: `confirm_keys_for` (D8)
is now real, architect-owned code rather than a coder stub — `Yes` returns `CONFIRM_KEYS`
unchanged, `No` returns `"y confirm   n/esc/enter cancel"` (naming `enter` explicitly, alongside
`n`/`esc`, as what declines) — and `render::confirm_key_zones(area: Rect, default:
ConfirmationDefault, words: Words) -> Option<(Rect, Rect)>` calls it, `truncate`s the result
exactly as `overlay_chrome` would draw it at this `area`'s own width, and splits the **truncated,
actually-drawn** text on its own three-space separator (`CONFIRM_KEY_SEPARATOR`, a promise
`confirm_keys_for`'s own doc states rather than an incidental fact about today's wording). A click
lands in a zone only if it falls within the exact columns the Yes-phrase or No-phrase occupy;
everything else — the gap, blank padding past the text, a truncation deep enough to cut the
separator itself — answers `None`/`Ignored`. `input::click_confirm` reads the same zones and, on a
Yes-zone hit, re-emits `Confirmation::on_confirm` exactly as the `y` key does; on a No-zone hit,
closes exactly as `n`/`esc` do. It touches no other mouse gesture — the `click()` dispatch gained
one new match arm (`Overlay::Confirm`) and changed nothing about `Overlay::None`'s existing
`click_list` path, so left-click Jump, right/ctrl+left Call, and wheel-select are unchanged by
construction, not merely by omission (pinned by `agentlemancer-ui/tests/mouse.rs`'s pre-existing,
unedited suite continuing to pass in full).

**Corrected (`F20-I1`, Round 8): `confirm_keys_for` now takes `words: Words`, exhaustively
matched alongside `default` (four arms, `#[allow(clippy::match_same_arms)]` — the Necromancer and
Plain columns coincide for this line, since there is no domain noun in "y"/"n"/"esc"/"enter"/
"confirm"/"cancel" to translate, but D17's routing rule applies regardless of whether the two
columns end up equal).** An earlier round left `confirm_keys_for` taking only `default`,
unrouted through the lexicon at all — a real violation the review caught. The acceptance tests
were also over-specified in the same round: they hardcoded a full duplicate of the No-default
wording (`NO_DEFAULT_KEYS`) as their own fixture and pinned it against production output with a
dedicated drift test, over-constraining D8's actual request (only that the default be
identifiable, never a specific string). Both are fixed together, in the same edit: the click
tests now read the real text straight from `confirm_keys_for` and derive their click columns from
**structural facts** stated in that function's own doc — the Yes-phrase always leads (column 0 is
always inside it), the No-phrase always trails (the text's own last character is always inside
it), and the two are joined by the documented three-space separator — rather than from any
particular wording, so neither a wording change nor a `confirm_key_zones` bug that happens to
agree with a hardcoded copy can hide from these tests. The render test
(`the_drawn_dialog_names_which_answer_is_the_default`) now asserts only the two properties D8
actually requires: the two lines differ, and only the No-default one names `enter`.

Acceptance: `crates/agentlemancer-ui/tests/archive_confirm.rs`'s
`a_click_on_the_drawn_yes_phrase_confirms_the_archive_dialog_at_widths_40_and_30`,
`a_click_on_the_drawn_no_phrase_declines_the_archive_dialog_at_widths_40_and_30`, and
`a_click_on_a_blank_cell_in_the_confirm_dialog_is_a_no_op` (A10) — the first two derive their
expected click columns from structural facts about the real `confirm_keys_for` output (never a
copy of its wording, and never read back from `confirm_key_zones` itself, so neither an
over-specified fixture nor a tautology); the third clicks the separator gap, blank padding past
the drawn text at width 40, and the title row, asserting all three are `Ignored`. All are green
on this tree and were proven able to fail together: reverting `confirm_key_zones` to the rejected
width-midpoint design made the Yes-phrase- and No-phrase-click tests fail with the exact
"got Handled"/"got Act, expected Handled" assertions their own bodies show, and separately,
breaking `confirm_keys_for`'s own `No` arm to return `CONFIRM_KEYS` (the Yes-default text) made
`the_drawn_dialog_names_which_answer_is_the_default` fail its own `assert_ne!`; both breaks were
reverted afterward. `the_drawn_dialog_names_which_answer_is_the_default` (D8) asserts only the
two properties D8 actually requires (the lines differ; only the No-default one names `enter`),
narrowed from an earlier round's exact-text pin per `F20-I1`.

### D17 — Every new sentence is a typed, exhaustively-matched carrier — written by the architect

ADR-0015's standing rule (never substitute a word into a shared template) applies to five new
carriers, named in the brief, plus a sixth this run's own review found missing (`F18-I2`); per
the brief's own instruction ("the architect writes both columns for each and pins them"), all six
are implemented on this tree, not left as `todo!()`:

- **(a)** `RefusalReason::NothingToUndo` (D3) — `nothing_to_undo`, `plan.rs`.
- **(b)** `ArchiveSafetyRefusal::{full_in,compact_in}` (D10) — two distinct cases, `plan.rs`.
- **(c)** `ConfirmationReason::ArchiveWorktree`'s question (D7) — byte-identical, `plan.rs`,
  exempted in `confirmation_reason_full_in_plain_differs_from_necromancer_for_every_variant`
  exactly as `AtChamberEdge` already is (R-tests item 4).
- **(d)** `WorktreeRemoveError`'s five structural variants (D16) — `thiserror` `#[error(...)]`
  text, `agentlemancer_core::ports`; git's own stderr is never routed through this — quoted verbatim
  (`CommandFailed`) or not at all (every other variant, `CommandFailedUnusable` included) (D9,
  D16).
- **(e)** the Bury success line (A3) — `agentlemancer_core::plan::bury_done_summary(title, session,
  words) -> (String, String)`: necromancer `buried "…" · u to undo`, plain `hid "…" · u to undo`
  (Bury's `_Plain_` is *Hide, hidden*, CONTEXT.md). `title` is the Card's own **stored** title —
  never re-read from native state at this seam — passed through the central
  `crate::domain::scrub_title_text` (its one home) and then through the existing no-title
  fallback every other Session reference already uses (`crate::domain::session_reference`), so a
  hostile alias or an unscrubbed opencode title reaching this exact sentence still comes out
  safe. Pinned in `crates/agentlemancer-core/tests/bury_undo_archive.rs` with a blank title and, per
  `R17`, two independent hostile-source fixtures (a local alias, an opencode title) each carrying
  **both** a raw `ESC` and `U+202E` (bidi override — category `Cf`, not `Cc`, so
  `Buffer::set_string`'s `char::is_control` filter would not have caught it either) at once, with a
  negative-control assertion that the raw fixture itself carries both hazards before scrubbing.
- **(f)** `agentlemancer_core::ports::worktree_removed_summary(name, words) -> (String, String)`
  (A8, added Round 7, `F18-I2`) — the removal-success footer, D9's/D16's own worktree/folder,
  removed/deleted word pairing.

**Corrected (`F16-I3`, Round 6): "never a merged `|` pattern" means never, even where the two
columns happen to coincide.** Four `compact_in`/`Display` sites — `nothing_to_undo`'s `Compact`
arm, `archive_refused`'s `FolderGone` and `NoLongerLinkedWorktree` `Compact` arms (all `plan.rs`),
and `ArchiveSafetyRefusal::compact_in` (both cases) — had written `(variant, Words::Necromancer |
Words::Plain) => …` for a sentence that happens to read identically in both vocabularies, on the
reasoning that D7's own byte-identical-dialog exemption already established a precedent for
"identical is fine." It does not: D7's exemption is a **named, single, `assert_eq!`-pinned**
carve-out for one dialog question, stated as an exemption in this ADR; a merged match arm is the
un-stated, silent version of the same shortcut applied ad hoc, and the standing rule (D17's own
first line) makes no exception for it. All four sites, plus the two equivalent sites in
`WorktreeRemoveError::compact_in` (`agentlemancer_core::ports`) — `Unavailable`, `Timeout`,
`FolderGone`, `CommandFailedUnusable` — are now two separate, identically-bodied arms apiece, each
function carrying `#[allow(clippy::match_same_arms)]` with a comment stating why the duplication
is deliberate. `WorktreeRemoveError`'s `CommandFailed` arm (both `full_in` and `compact_in`) stays
merged: git's own stderr is the one *documented* exemption from this rule (D9, D16 — never
translated, quoted verbatim or not at all), unlike the four sites above, which were structural
prose this codebase owns and simply had not been split.

**Wiring `bury_done_summary` into the footer** (replacing the generic `done(action, "saved")` a
plain `Command::SaveTracking` produces today, specifically for a completed Bury) is shell-wiring
work, not text-writing work, and is left to its own task.

git's own error text (D9, D16) is the one exception to this whole rule: it is never translated,
re-worded, or routed through `Words` — quoted verbatim where usable, and (d) speaks instead where
it is not.

## Type argument for D6

`WorktreeTarget` follows the same shape as `VerifiedPane` (a pane observed and matched this tick)
and `AttributedProcess` (a pid this tick proved belongs to a harness): a value whose *fields* are
`pub(crate)`, so construction is a capability only the owning module holds, and every accessor is
a narrow, `pub` read. The alternative — a public struct with public fields, and a runtime check
in `plan_archive_worktree` refusing a main-checkout path — was rejected because it makes "does
not target the main checkout" a fact about *this run's discipline*, checked in one place, rather
than a fact about *the type*, checked everywhere including code nobody has written yet. The same
argument closed `docs/adr/0019-chambers.md`'s `ChamberId` and, before that, wave R2's
`ValidatedPortal` — this is the third application of the same rule to a new kind of value
(a path, after a pane and a pid), not a new idea.

## Honest negatives

- **D11's three nevers**: no branch deletion, no `git worktree prune`, no main-checkout
  candidate — the last one unconstructable by type, not merely unchecked.
- **D13's accepted hole**: a worktree whose Sessions were all buried earlier is permanently
  unreachable from agentlemancer once this arc ships. Deliberate; lazygit and plain git exist.
- **The withdrawn unpushed-commit gate**: proposed, measured, and removed — see D10. Pinned so it
  cannot creep back in as a well-intentioned "extra safety" addition later.
- **Gitignored files inside a removed worktree are lost silently.** `git worktree remove` does
  this regardless of agentlemancer; the brief's ruling is not to account for it, and this ADR is where
  that ruling is recorded rather than rediscovered.
- **The unscrubbed-title sources found while writing D17(e) are NOT fixed by this arc.**
  `reconcile.rs` (~2758) lets a local alias override the native title verbatim
  (`TrackingState::aliases()` returns stored `String`s untouched), and the opencode adapter
  copies its SQLite `title` column into `SessionListing` without ever calling
  `scrub_title_text`. Wave 30's claim that "every title now passes one central `scrub_title_text`"
  is overstated by these two call sites — a pre-existing defect this arc neither caused nor is
  chartered to fix. `bury_done_summary` scrubs at its own new seam only; `reconcile.rs`'s alias
  read and `opencode.rs` are untouched, exactly as the brief requires. Reported here, with file
  and line evidence, for the operator to raise with the user as its own change.
- **No `Term::Undo`, and no new CONTEXT.md entry beyond A12's Bury patch.** *Undo* reads
  identically in both vocabularies — it has nothing to say in a second column — and minting a
  `Term` for it would force a CONTEXT.md entry purely to satisfy the drift invariant's
  bidirectionality, for a word that carries no domain meaning of its own. The only domain noun in
  any of this arc's new sentences is *worktree*, already the Chamber entry's `_Plain_` word;
  D7's byte-identical dialog is the deliberate reuse of it, not an omission.
- **This arc adds no `config.toml` table and no `state.json` key.** Undo lives in memory only;
  the archive offer is a decision made once, at the moment a Bury completes, never persisted.
- **No `gent doctor` section** — a chamber is already on screen; nothing here needs its own census
  row.
- **The `chamber:` Finder facet, chamber folding, chamber persistence, and chamber-level moves**
  are all out of scope, unmoved by this arc.
- **A14 (J12, the real-git end-to-end journey) is a parked dispute, per the brief's own escape
  hatch** ("if the harness genuinely cannot mint a Session in a worktree without new stub
  machinery, that is a parked dispute naming what is missing"). Checked live, not assumed:
  `crates/agentlemancer-e2e/src/playground.rs` has no git/worktree fixture of any kind (`grep -rn
  worktree crates/agentlemancer-e2e/` finds only a Finder facet string, `"b:worktree"`, in
  `tests/journeys.rs`'s J10), and `Playground::spawn_agent` hardcodes every seeded Session's
  folder to `self.work_dir()` (a plain directory, `Layout::new(root).work()` — never a repository)
  rather than accepting one, even though the lower-level `spawn_pane(placement, cwd, argv)` it
  calls already takes an arbitrary `cwd`. J12 needs two pieces of new stub machinery neither of
  which exists today: (1) a fixture that shells out to real `git` to create a repository, an
  initial commit, and a linked worktree inside the journey's own temp `$HOME` (test scaffolding,
  not a production capability — "worktree creation" being out of scope per D-out-of-scope is
  about agentlemancer's own runtime behaviour, not test setup that uses `git` directly the way
  `agentlemancer-system`'s own `Sandbox` test helper already does); and (2) a `Playground` method
  seeding a stub-harness Session whose folder is an arbitrary path rather than `work_dir()` (most
  likely `spawn_agent_in(harness, folder, dead)`, alongside the existing `spawn_agent`, verifying
  the stub binary's transcript actually derives `cwd` from the process's own working directory
  rather than from some other computed value — unconfirmed on this tree). Building and proving
  both live, against a real private mux, is a substantial enough undertaking that attempting it
  without room left to verify it end-to-end would risk exactly the "fake proof" failure mode this
  arc's own F10-I2/F10-I3 findings already had to correct twice; naming the gap precisely is the
  honest choice this round. `wezterm`/`wezterm-mux-server` are present on this machine (checked:
  `which wezterm wezterm-mux-server` succeeds), so nothing here is an environment excuse — the gap
  is the missing harness machinery itself, named above, for a follow-up round to build.

## CONTEXT.md patch (applied by the operator at merge)

CONTEXT.md's **Bury** entry currently reads (in relevant part): *"Burying a live card requires
confirmation."* D1 makes this false. Replace that sentence, verbatim, with:

> Burying a card — live or dead — asks nothing and is undoable with `u` (one step, in memory).

Nothing else in that entry changes. No new `Term` and no new CONTEXT.md entry is added anywhere
else by this arc (see "Honest negatives").

## R-tests — pre-existing tests edited by the architect

**Form 1 (compiler-forced threading, assertions unchanged)**, closed file list per the brief:
`crates/agentlemancer-core/src/plan.rs` (inline `#[cfg(test)]`), `crates/agentlemancer-ui/src/{input.rs,
render.rs}`, `crates/agentlemancer/src/run.rs`, `crates/agentlemancer-ui/tests/{keys.rs, mouse.rs,
render.rs, targeting_v2b.rs}`. Applied: every `Intent::Bury` construction site dropped
`confirmed`; every pre-existing exhaustive `match` over `Intent` in those files (`plan`'s own
dispatcher, `Shell::plan_facts`, `Shell::just_spawned`, `Shell::cast_placement`, and their
`agentlemancer-ui` counterparts) gained arms for the two brand-new variants, `Intent::Undo` and
`Intent::ArchiveWorktree` — every arm's own effect on a pre-existing `Intent` unchanged.

**Corrected (`F14-I4`, the 2026-08 design review's second round): this paragraph used to claim
`Effects`/`Ports` gained a `worktree_remover` field and `PlanFacts` gained
`undo_candidate`/`detached_head` fields.** Neither is true of the tree as it stands, and was not
made true by this correction — it was **already** false the moment "Round 2" below (F8-I8's own
redesign) landed, which deliberately removed exactly that widening: `worktree_remover` lives
directly on `Shell` (not `Ports`, not `Effects`), and `undo_candidate`/`detached_head` travel on
`Intent::Undo`/`Intent::ArchiveWorktree`'s own payloads, never on the shared `PlanFacts` struct —
Round 2's own paragraph states this design and states that `execute.rs`, `gather.rs`, and
`reconcile.rs` are byte-identical to the `d31e850` baseline as a result. This "Applied" paragraph
was simply never updated after that redesign superseded it; it now matches Round 2's own account,
and `PlanFacts`'s current field list (`crates/agentlemancer-core/src/plan.rs`) can be read to confirm
neither field exists on it.

**Fourth cause, granted by the operator (`F20-I2`, Round 8) — the "Applied" paragraph above names
edits Form 1's fourth cause licenses.** The brief's own R-tests licence originally named exactly
three Form 1
causes: the removal of `Intent::Bury::confirmed` (D2), the removal of `ConfirmationReason::
BuryLive` (D1), and `Confirmation`'s new default-answer field (D8). Two categories of pre-existing
edit above are compiler-forced by a **different** cause — this arc's own new `Shell` fields
(`undo`, `worktree_remover`, both required by D3/A8's already-ratified design, `F8-I8`'s own fix)
and this arc's own two new `Intent`/`HintKind` variants. Neither is one of the original three
enumerated causes, even though the touched file (`crates/agentlemancer/src/run.rs`) is on Form 1's
closed list; the operator resolved this on the round-8 parked dispute by granting Form 1 a fourth
cause covering exactly this shape: **compiler-forced, additive-only updates to pre-existing test
fixtures and exhaustive-coverage tests caused by a new required struct field, or a new enum
variant, that a ratified ruling of this arc requires**. Named precisely,
checked live against the tree rather than estimated:

- Five pre-existing `Shell`-constructing test helpers gained the two new fields:
  `mod tests::shell_over` (four separate helpers, one per fixture shape, at the lines that read
  `fn shell_over(...) -> Shell` before each of the four `Shell { .. }` literals in that module)
  and `mod chamber_hint_tests::shell_over` (one helper). No individual test body constructs
  `Shell` inline — every one of the (far more numerous) individual tests in both modules calls
  one of these five shared helpers, so the edit's true footprint is five function bodies, not
  "every test," though the *cause* is still outside Form 1's original three.
- Two pre-existing exhaustive-coverage tests gained new-variant entries:
  `mod tests::every_intent_is_named_in_the_users_own_vocabulary` gained
  `(Intent::Undo { candidate: None }, "Undo")` and an `Intent::ArchiveWorktree { .. }` entry;
  `mod tests::every_hint_kind_variant_is_in_all` gained `HintKind::NothingToUndo` and
  `HintKind::ArchiveRefused` to its own driving array and match.

No assertion was deleted, weakened, or retargeted in any of the seven sites — every edit is
compiler-forced (the struct would not build, or the exhaustive list would not compile / would
silently under-count, without it) and additive only, which is exactly what the granted fourth
cause requires and exactly what keeps it from being a blank cheque, per its own three limits: the
file list does not change (all seven sites are inside `crates/agentlemancer/src/run.rs`, already on
Form 1's closed list — a compiler error in a file outside the list stays a parked dispute exactly
as before); the edits are additive only (no assertion deleted, weakened, retargeted, or renamed);
and each site is named here, in the ADR, as the granted cause requires. The alternative
(redesigning `Shell` to need no new required fields, or withholding the new `Intent`/`HintKind`
variants from every pre-existing exhaustive match) would mean either abandoning `Option`-free
field access this codebase's own smart-constructor discipline prefers, or reintroducing the `_`
arm this project's own exhaustive-match rule (AGENTS.md) forbids — both worse than the narrow,
named fourth cause the operator granted.

**Form 2 (deliberate expectation retargeting)**, enumerated as the brief requires:

1. `plan.rs::burying_a_live_card_requires_confirmation_first` → retargeted to assert a live Bury
   untracks immediately with no confirmation; renamed to
   `burying_a_live_card_untracks_immediately_with_no_confirmation`.
2. `plan.rs::a_confirmed_bury_of_a_live_card_untracks_it_and_leaves_the_session_running` →
   the `confirmed` distinction no longer exists; retargeted, keeping the *leaves the session
   running* assertion, renamed to
   `a_bury_of_a_live_card_untracks_it_and_leaves_the_session_running`.
3. `plan.rs::burying_a_dead_card_needs_no_confirmation_and_only_saves_tracking` → name kept
   (still accurately describes the behaviour, which is now every Bury's behaviour, not a special
   case).
4. `ConfirmationReason`'s exhaustive-coverage tests and lexicon routing pin, including
   `confirmation_reason_full_in_plain_differs_from_necromancer_for_every_variant`: one variant
   (`BuryLive`) left, one (`ArchiveWorktree`) arrived with a **named** `assert_eq!` exemption
   (D7), `assert_ne!` preserved for every other variant, shaped exactly like `AtChamberEdge`'s
   existing exemption.
5. `crates/agentlemancer-ui/tests/keys.rs::bury_confirmation` (helper + seven call sites) —
   retargeted to a `SlayLive` confirmation fixture; the coverage was always about the *dialog*,
   not about Bury specifically.
6. `crates/agentlemancer-ui/tests/render.rs`'s four `BuryLive` sites and
   `crates/agentlemancer-ui/tests/targeting_v2b.rs`'s one — same treatment as item 5.

No assertion was deleted, skipped, or weakened; every retarget kept the part of the original
assertion that still means something under the new contract.

## What this tree leaves `todo!()`, and why

Unlike `docs/adr/0019-chambers.md` (whose whole feature sat on the pre-existing hot path and so
was implemented in full), this arc's new Rules are freestanding — reachable only through the two
new `Intent` variants this arc adds — so stubbing them costs nothing in the pre-existing 1852-test
baseline:

- `agentlemancer_core::plan::{plan_undo, plan_archive_worktree, chamber_emptied_by_bury,
  archive_safety}` — Rule U, Rule Ar, A4's own decision, and D10's gate.
- `crates/agentlemancer/src/bury.rs::bury_completed` — the execution-seam completion logic (D4).
- `agentlemancer_system::worktree_remove::{remove_argv, GitWorktreeRemover::remove}` and
  `agentlemancer_system::repo_probe::RepoProbe::detached_head_facts`'s own rev-list read — the port's
  one real adapter and its D10 safety-gate probe (A6, D9, D10).
- `crates/agentlemancer/src/run.rs::Shell::offer_archive` and `Shell::bury_success_outcome`, and
  `crates/agentlemancer/src/execute.rs::remove_worktree` — shell wiring (D4, D16/D17d, D17e).
- D14 (Summon chamber-aware) — untouched at its call site; no stub was needed because no code
  path currently reaches it.

**D8 and D15 are both fully implemented, not stubbed** — `agentlemancer_ui::render::confirm_keys_for`
(D8's default-*aware* key-help wording — it names which answer `enter` picks, per default, never
blind to it) and `render::confirm_key_zones`/`input::click_confirm` (D15's
mouse geometry) all landed as real, architect-owned code this round, for the reason D15's own
section above states: they are shared-layout scaffolding the same category as `overlay_layout`/
`card_action_at`/`click_finder`, and `confirm_key_zones`'s correctness *depends on*
`confirm_keys_for`'s actual returned text (`F14-I1`'s own fix), so the two could not be split
across an architect/coder boundary without one side guessing at the other's contract. There is no
longer a Task 5 for D8's wording — see "Consequences" below.

Each stubbed function's doc comment states its own contract in full (mirroring
`Shell::offer_archive`'s existing "Builder's contract" style already on this tree), and each was
verified, this run, to both fail (its acceptance test panics on the `todo!()`, captured verbatim)
and pass (a throwaway restoration of its real body, run green, then reverted) — see the run's own
verdict for the transcript of each.

## Consequences

Initiative 3's Arc 2 proceeds to the build region on this skeleton. Acceptance
coverage after this round (test counts as of the F17 verdict):

- `crates/agentlemancer-core/tests/archive.rs` — 9 tests: D6's type argument, A4's five membership
  cases.
- `crates/agentlemancer-core/tests/bury_undo_archive.rs` — 18 tests: A1, A2, A5/D7, A7, A3/D17e, plus
  `F14-I2`'s two new cases (an ordinary repository subdirectory refused rather than minted; a
  stale pre-Bury `Derived::cards` row not read as reoccupying the chamber).
- `crates/agentlemancer-core/tests/worktree_remove_error.rs` — 10 tests, all green (D17d, architect-
  owned; not a stub-covering acceptance suite), including Round 7's two scrubbing pins
  (`F18-I1`: a raw ESC and a bidi override, both scrubbed by `full_in`/`compact_in` directly,
  independent of how the error was constructed) and a later round's direct `Unavailable` pin
  (`F8-I3`: both tiers, both vocabularies, previously covered only by the exhaustive
  non-empty loop).
- `crates/agentlemancer-system/tests/worktree_remove_adapter.rs` — 12 tests: A6, including the
  timeout, missing-binary, and hostile-environment cases F12-I3 added, and Round 8's
  vanishing-folder-during-the-call case (`F20-I3`).
- `crates/agentlemancer/src/bury.rs`'s inline suite — 2 tests: D4's execution seam.
- `crates/agentlemancer/src/run.rs::archive_undo_tests` — 16 tests: A1–A3, A5, A7, A12, D3/D4/D10/D12,
  including the F12-I2 footer-wiring test, the F12-I3 offer-time-probe-error test, and Round 6's
  restart proof (F16-I1) and A8 shell-level proof (F16-I2).
- `crates/agentlemancer/src/execute.rs::worktree_removal_tests` — 7 tests: A8, `remove_worktree`'s own
  two-tier split, both strengthened this round (`F18-I1`/`F18-I2`) — the success test now asserts
  the exact `worktree_removed_summary` text in both vocabularies rather than only the `Done`
  variant, and the hostile-stderr test now asserts the footer is scrubbed as well as the notice.
- `crates/agentlemancer-ui/tests/archive_confirm.rs` — 8 tests, **all green**: A5's `ResurrectSuperseded`
  regression, D8's render pin (`confirm_keys_for`, now real and words-routed, `F20-I1`), and A10's
  actual-span mouse binding (`F14-I1`'s fix, narrowed again by `F20-I1` — see D15 above). No
  longer 9: Round 8 removed the over-specified drift-pin test against a hardcoded literal, since
  the click tests now derive their own expectations from structural facts about the real
  `confirm_keys_for` output instead.
- `crates/agentlemancer-ui/tests/undo_key.rs` — 2 tests, **all green**: A2's UI seam, `u` always emits
  `Intent::Undo { candidate: None }`, selection-independent — pre-existing, real since D3's own
  input-binding work, named explicitly in the task split below per `F16-I5`.
- `crates/agentlemancer-ui/tests/summon_chamber_aware.rs` — 6 tests: A9, including the same-basename
  hazard.

**Four** tasks below carry this coverage into a build region (pure core, the port, shell wiring,
Summon) — D8 and D15 no longer need one, both having landed as real code this round (`F14-I1`).
`archive_confirm.rs` and `undo_key.rs` are both fully green and depend on nothing in the split;
Task 4 (the `agentlemancer-ui` task, the crate both suites live in) names both explicitly as
pre-satisfied, `F16-I5`'s own ask — corrected here (`F12-I2`) from an earlier round's stale
"Task 3" wording, which predates the round that moved Summon's ownership to its own task.

**Not covered by any test on this tree**, named rather than silently dropped: **A14** (J12, the
real-git end-to-end journey) — a parked dispute per the brief's own escape hatch; see "Honest
negatives" above for exactly what harness machinery is missing and why building it this round was
judged too large to respect the revert-the-fix discipline the brief's own A13 demands. A8 is
covered (`execute.rs::worktree_removal_tests`, above).

## Round 2 (design critic, firing 8) — corrections

The design critic rejected the first round with ten blocking findings (F8-I1 through F8-I9,
F8-I10 the resulting split). This section records what changed; the run's own verdict carries the
full per-finding disposition and evidence.

**F8-I4 (the D10 race) and F8-I5 (`WorktreeTarget` unmintability) — both closed by redesign, not
by a stronger test alone.** `DetachedHeadFacts` drops its `detached: bool` field entirely,
becoming one field: `unreferenced_commits: u64`, from **one** `git rev-list --count HEAD --not
--branches --tags --remotes`. This is not a smaller version of the two-read design — it removes
the race structurally, because the single count already answers D10's whole question: a `HEAD`
sitting on a branch has every one of its own commits reachable via that branch, so the count is
`0` there regardless of whether `HEAD` happens to be detached. `WorktreeTarget::mint`/`for_test`
now return `Option<Self>`, `None` exactly when `root == toplevel` — the main checkout's own shape
— so the unmintability D6 claims is enforced by the type's only constructor, not by trusting a
caller to supply distinct paths; `crates/agentlemancer-core/tests/archive.rs`'s own test calls the
constructor with the exact bad input and asserts `None`.

**F8-I8 (unlicensed pre-existing test edits) — closed by redesigning the seam, not by re-arguing
the license.** `PlanFacts` gained no new fields; `undo_candidate`/`detached_head` moved onto
`Intent::Undo`/`Intent::ArchiveWorktree`'s own payloads instead (new variants — zero pre-existing
construction sites anywhere). `Shell::act`'s own `enrich` step attaches the shell-private value
fresh, immediately before `plan` runs, both at the keystroke and at the confirmed seam (D6's
discipline, generalized). Likewise `Effects`/`Ports` gained no `worktree_remover` field:
`Command::RemoveWorktree` is intercepted inside `Shell::act`'s own command loop and run directly
against `Shell`'s own new field, bypassing `execute::execute`'s shared dispatcher entirely
(`execute`'s own match still carries an arm for the variant, since `Command` is matched
exhaustively — documented as structurally unreachable given this routing, and it returns a named
internal-error outcome rather than panicking if that invariant is ever wrong). Consequence:
`crates/agentlemancer-core/{tests/chamber_move.rs, src/reconcile.rs}` and
`crates/agentlemancer/{src/execute.rs, src/gather.rs}` are now byte-identical to the `d31e850` baseline
— confirmed by diff, not assumed.

**F8-I7 (`WorktreeRemoveError` pinned to one vocabulary) — closed.** `CommandFailed`'s `stderr`
field is now a `String`, guaranteed non-empty and valid UTF-8 by construction: the *only*
constructor, `WorktreeRemoveError::command_failed(argv, &raw_bytes)`, decides usable-vs-not once,
returning `CommandFailedUnusable` for empty, whitespace-only, or invalid-UTF-8 stderr. Every
variant gained `full_in`/`compact_in` under an exhaustive `match (self, words)`
(`crates/agentlemancer-core/src/ports.rs`), pinned in a new file,
`crates/agentlemancer-core/tests/worktree_remove_error.rs` (7 tests, architect-owned per D17's own
mandate — these are D17(d)'s carrier).

**F8-I2 (the Undo lifecycle) — closed at the shell/input seam.** `u` is now bound in
`crates/agentlemancer-ui/src/input.rs` (unbound before this round); `KEY_HELP`/`KEY_HELP_PLAIN` gained
matching entries and `b`'s own line was corrected (it still said "asks if alive", which D1 makes
false). `Shell::act` gained the missing half of the lifecycle a plan-level test cannot reach: a
successful Undo's own `SaveTracking` landing now clears `self.undo` (D3's "one `u` consumes it") —
this was a genuine gap the new tests caught, not merely undocumented; the fix is `Shell::
settle_undo_slot`, split out of `act` to keep it under clippy's line budget. Ten new tests in a
**new** `#[cfg(test)] mod archive_undo_tests` at the end of `crates/agentlemancer/src/run.rs` (after
the pre-existing `mod chamber_hint_tests`, itself the precedent for this pattern) cover: a fresh
Shell has nothing to undo; Bury-then-`u` restores and leaves `card_order` untouched; a plan-refused
Bury (untracked Card) earns no slot; `u` with nothing to undo refuses (`FlashTone::Refused`
observed, not merely "nothing changed"); a second `u` refuses (slot consumed once); Bury A then
Bury B, `u` restores B only; an unrelated action between Bury and `u` leaves the slot; a Card
Raised again elsewhere makes `u` refuse without overwriting; a failed `SaveTracking` earns no slot
and preserves an earlier valid one (forces the failure by removing the store's own directory
after it opened); `NothingToUndo` names no Card to shake; and `HintKind::NothingToUndo` round-trips
its own wire key. Two new tests in `crates/agentlemancer-ui/tests/undo_key.rs` pin the UI-layer half:
`u` always emits `candidate: None`, selection-independent.

**F8-I9 (A4 coverage gaps) — closed.** `archive.rs` gained
`a_buried_catalog_entry_never_blocks_the_offer_because_it_is_not_in_derived_cards` and
`a_raised_card_in_a_collapsed_crypt_still_blocks_the_offer`, each documenting *why* the pure
function's own input shape already excludes the hazard rather than asserting a coincidence.
`archive_undo_tests` gained the plan-refused-Bury case D4 names (see F8-I2 above).
`bury_undo_archive.rs`'s D17(e) test was split into two named hostile-source cases (a local alias
carrying a raw `ESC`, an opencode title carrying `U+202E`) plus a separate blank-title case,
rather than one combined string.

**F8-I3 (adapter tests) — closed.** `crates/agentlemancer-system/tests/worktree_remove_adapter.rs` (8
tests) drives `GitWorktreeRemover::remove` and `RepoProbe::detached_head_facts` against real
temporary repositories (`Sandbox`, mirroring `repo_probe.rs`'s own tests file): a clean worktree
is actually removed from disk; a dirty one is refused by git and left untouched; the port never
appends `-f` even when git would have accepted one; a folder removed out from under agentlemancer is
reported as `FolderGone`, structurally; an ordinary branch checkout, a detached `HEAD` with an
extra commit, a detached `HEAD` with nothing of its own, and a linked worktree's own independent
`HEAD` are each probed and asserted. Proving these red-then-green surfaced a real doc gap in the
stub's own contract, now fixed: `RepoProbe::run` never calls `Command::current_dir`, so an argv
missing a leading `-C <folder>` silently runs against the *process's* cwd — `detached_head_facts`'s
doc now says so explicitly, because a first implementation attempt makes exactly that mistake (this
run's own throwaway one did).

**F8-I6 (A5/A9 rendering) — partially closed.** A new file,
`crates/agentlemancer-ui/tests/archive_confirm.rs`, pins `y`/`Y` confirming and `n`/`N`/`esc` declining
the archive dialog, and `enter` declining specifically because its own default is `No` (three
tests, green — this key routing was already real, from D8's original implementation); the
pre-existing regression (`enter` still confirms `SlayLive`) was already pinned in
`crates/agentlemancer-ui/tests/keys.rs::confirming_re_emits_the_exact_intent_plan_asked_about`, via
R-tests item 5's own retargeting, and needed no new test. A fourth test,
`the_drawn_dialog_names_which_answer_is_the_default`, is red: `draw_confirm` draws only
`confirmation.reason.full_in(...)` today, and `CONFIRM_KEYS` is one fixed string regardless of
`Confirmation::default` — D8's own requirement ("the drawn dialog must show which answer is the
default") is not yet met. A new stub, `agentlemancer_ui::confirm_keys_for(default) -> &'static str`
(`render.rs`, re-exported from the crate root), names the contract: `Yes` reads like `CONFIRM_KEYS`
unchanged (a regression `draw_confirm`'s implementer must preserve), `No` names which key `enter`
already picks. **A9's own render-at-width test (full-path/truncation preserved at 40 and 30) is
still missing** — `crates/agentlemancer-ui/tests/summon_chamber_aware.rs` only proves which folder is
chosen, not that `draw_summon` still shows it the same way — named here as an open item, not
silently dropped.

1852-test baseline preserved throughout (confirmed by the full suite, not assumed): every
pre-existing test in every crate still passes, unedited beyond the R-tests-licensed threading;
`cargo clippy --workspace --all-targets` is zero warnings; `cargo fmt --check` is clean.

## Round 4 (design critic, firing 12) — corrections

Firings 10 and 12 both rejected on the same core gap this section closes: **A10 and A14**, absent
by the architect's own admission through three consecutive rounds. This round closes A10 in full
(see D15 above) and closes A14 as a named parked dispute (see "Honest negatives" above) rather
than a third round of silence. The other three F12 findings:

**F12-I2 (A3's footer wiring untested) — closed.** `Shell::act` now captures the Card's own
stored title at `Intent::Bury` time (never re-read from native state at the footer seam,
D17(e)'s own doc), and `Shell::settle_undo_slot` replaces the generic `done(action, "saved")`
outcome with a new stub, `Shell::bury_success_outcome(title, session) -> ActionOutcome`
(`crates/agentlemancer/src/run.rs`, `todo!()` — legitimate coder-owned work, not text-writing:
`bury_done_summary` itself is already real, D17(e)), whenever the Bury actually landed. A new
shell-level test, `a_successful_bury_replaces_the_generic_saved_footer_with_the_a3_success_line`
(`archive_undo_tests`), asserts `shell.ui.flash()` reads exactly `buried "…" · u to undo` /
`hid "…" · u to undo` in both vocabularies after a real `shell.act(Intent::Bury { .. })` call —
not a call to the pure `bury_done_summary` constructor alone, which is what F10-I5/F12-I2 named
as the missing coverage.

**F12-I3 (A5/A6/A7 missing cases) — closed, all three sub-parts.** (a) A5:
`enter_still_confirms_resurrect_superseded_unchanged_by_d8`
(`archive_confirm.rs`) — the *other* Yes-default confirmation D8 promises is unchanged, alongside
`SlayLive`'s existing regression. (b) A6: three new tests in
`worktree_remove_adapter.rs` — a missing `git` binary is `Unavailable`, not a command failure
(`GitWorktreeRemover::at` pointed at a nonexistent path); a `git` that never returns times out
rather than hanging (a slow shell-script stand-in, bounded wall time asserted); removal is immune
to an inherited hostile `GIT_DIR`/`GIT_WORK_TREE` (the same re-exec-self pattern
`repo_probe.rs`'s own hostile-environment test already uses, since `std::env::set_var` is
`unsafe` and forbidden). (c) A7: `a_probe_that_cannot_answer_at_offer_time_opens_no_dialog_and_surfaces_why`
(`archive_undo_tests`) — a `Shell` whose `RepoProbe` points at a nonexistent `git` binary calls
`offer_archive` directly and asserts no dialog opens and a standing notice names D10's own
`ArchiveSafetyRefusal::ProbeInconclusive` sentence.

**F12-I4 (the task split) — closed.** Redrafted below now that A10 and A14 have their own
disposition; a new task carries D8's remaining stub (`confirm_keys_for`) since D15's mouse
geometry no longer needs one.

**F12-I5 (stale Consequences) — closed.** "Consequences" above now states the true test counts
and the true, single remaining gap (A14, parked) rather than a stale four-task/A8-uncovered
claim.

1852-test baseline preserved throughout this round too (confirmed by the full suite): every
pre-existing test still passes; `cargo clippy --workspace --all-targets` zero warnings; `cargo fmt
--check` clean.

## Round 5 (design critic, firing 14) — corrections

Two high-severity findings, both closed by redesign rather than by a stronger test alone; two
medium findings closed alongside them.

**F14-I1 (the click-zone contradiction) — closed.** See D15 above for the full account: the
round-4 width-midpoint split made every cell in the keys row actionable, including blank padding,
and the round-4 tests could not have caught it (they derived their own expectations from the same
midpoint math). `confirm_keys_for` (D8) is now real code — the two implementations could not stay
split across an architect/coder boundary once `confirm_key_zones` needed to read
`confirm_keys_for`'s *actual* returned, actually-truncated text to find the real drawn spans.
Three tests replace the two rejected ones: a click on the drawn Yes-phrase, a click on the drawn
No-phrase, and a click on a blank cell (the phrase gap, padding past the text, and the title row)
— the last is the "click elsewhere is a no-op" case F14-I1 asked for by name. A fourth,
`confirm_keys_for_no_default_matches_the_literal_every_other_test_here_assumes`, pins the
independent literal the other three derive their column math from, so a future wording change to
`confirm_keys_for` cannot silently desync the tests' own assumptions.

**F14-I2 (the facts D6 requires) — closed.** See D6's own correction above: `Intent::ArchiveWorktree`
gained a freshly-probed `toplevel: Option<PathBuf>` witness (closing the ordinary-subdirectory
mint hazard), and `plan_archive_worktree` gained a `tracking: &TrackingState` parameter so its
confirmed-seam repopulation check can see past `Derived::cards`' pre-Bury staleness. Two new tests
in `bury_undo_archive.rs` pin both, verified red-then-green (a throwaway real
`plan_archive_worktree`/`archive_safety` body, all relevant tests green, then reverted).

**F14-I3 (the weak D8 render assertion) — closed.** `the_drawn_dialog_names_which_answer_is_the_default`
now asserts each key-help line's exact text (against `NO_DEFAULT_KEYS`/`CONFIRM_KEYS`) rather than
merely that the two differ.

**F14-I4 (the R-tests record) — closed.** The review was right: the "R-tests" section's own
"Applied" paragraph still claimed `Effects`/`Ports` gained a `worktree_remover` field and
`PlanFacts` gained `undo_candidate`/`detached_head` fields — a design "Round 2" (F8-I8's own fix,
several sections below in the same document) had already superseded, without this earlier
paragraph ever being updated to match. Rewritten in place, above: it now names what Form 1's
threading actually is (the two new `Intent` variants' exhaustive-match arms, plus `confirmed`'s
removal from every `Intent::Bury` site) and states plainly that neither `Effects`/`Ports` nor
`PlanFacts` gained the fields it used to claim, pointing at `PlanFacts`'s own current field list
as the checkable fact.

1852-test baseline preserved throughout this round (confirmed by the full suite): every
pre-existing test still passes; `cargo clippy --workspace --all-targets` zero warnings; `cargo fmt
--check` clean.

## Round 6 (design critic, firing 16) — corrections

Two acceptance gaps closed with new tests (F16-I1, F16-I2), one lexicon-rule violation closed by
splitting four match arms (F16-I3), one stale public doc comment corrected (F16-I4), the task
split redrafted to name two previously-unnamed, already-green suites (F16-I5), and negative-control
evidence supplied for a repeat-round green test the review found undocumented (F16-I6).

**F16-I1 — closed.** See D3 above: `u_after_a_restart_refuses_because_the_slot_never_left_the_old_process`
earns a real undo slot on one `Shell`, then proves a second, independent `Shell` over the same
on-disk directory has no slot and refuses `u` — the restart case `a_fresh_shell_has_nothing_to_undo`
could not prove, since it never earns a slot first. Inline, in `run::archive_undo_tests`: it needs
`Shell::undo`/`Shell::tracking`, both crate-private, exactly like every other test already in that
module.

**F16-I2 — closed.** See D9/D16 above: `a_git_refusal_at_the_confirmed_seam_leaves_the_card_buried`
drives a real Bury and a real (still-safe) archive confirmation through a real `Shell`, with a new
test double, `crate::testkit::RefusingWorktreeRemover`, standing in for git's own refusal, and
reads `TrackingState` directly — the one fact `execute.rs`'s own isolated suite cannot see.

**F16-I3 — closed.** See D17 above: four `plan.rs` sites and `WorktreeRemoveError::compact_in`'s
four non-git-quote arms were merging `Words::Necromancer | Words::Plain` for sentences that happen
to coincide, violating D17's rule that every new sentence is written out in a separate exhaustive
arm per vocabulary. All six are now two arms apiece, each function marked
`#[allow(clippy::match_same_arms)]` with a comment stating the duplication is deliberate; the one
site that stays merged (`CommandFailed`'s own git-stderr quote) is git's own documented exemption
(D9, D16), not an oversight.

**F16-I4 — closed.** See D10 above: `RepoProbe::detached_head_facts`'s public rustdoc still
described the two-read design F8-I4 replaced two rounds ago, contradicting its own inline
"Builder's contract" comment a few lines below, which was already correct. Rewritten to match.

**F16-I5 — closed.** See "Consequences" above: `archive_confirm.rs` (9 tests, all green) and
`undo_key.rs` (2 tests, all green) are now named explicitly in the task split, under Task 3 (the
only task touching the `agentlemancer`/`agentlemancer-ui` boundary), stated as pre-satisfied with no
dependency on any of the four tasks.

**F16-I6 — closed.** Negative control for `the_drawn_dialog_names_which_answer_is_the_default`
(the test F14-I3 changed last round, from an inequality check to an exact-text assertion):
`confirm_keys_for`'s `ConfirmationDefault::No` arm was changed, for one line, to return
`CONFIRM_KEYS` (the Yes-default text) instead of its own No-default text. The test failed exactly
as expected: `assertion `left == right` failed: a No-default dialog must draw exactly this
key-help line, naming enter as declining` — `left: "y confirm   n / esc cancel"`, `right: "y
confirm   n/esc/enter cancel"`. Reverted; the full `archive_confirm.rs` suite (9/9) re-confirmed
green immediately after.

All new/changed production code this round (`bury_completed`'s call to `chamber_emptied_by_bury`,
`plan_undo`, `plan_archive_worktree`, `chamber_emptied_by_bury`, `archive_safety`, `offer_archive`,
`bury_success_outcome`, `execute::remove_worktree`, `RepoProbe::detached_head_facts`) was proven
red-then-green via a throwaway implementation chain for the two new F16-I1/F16-I2 tests, then
reverted to `todo!()` in full — none of these functions is implemented on this tree; only the
lexicon-arm split (F16-I3) and the doc fix (F16-I4) are permanent, non-stub changes, both
text-only.

1852-test baseline preserved throughout this round (confirmed by the full suite): every
pre-existing test still passes; `cargo clippy --workspace --all-targets` zero warnings; `cargo fmt
--check` clean.

## Round 7 (design critic, firing 18) — corrections

One critical finding (a real, live control-character leak) and two high-severity findings, all
closed.

**F18-I1 — closed.** See D9/D16 above for the full account: scrubbing moved from a shell-side
`execute.rs` helper (which only reached the notice) into `WorktreeRemoveError::full_in`/
`compact_in` themselves, so both the footer and the notice are scrubbed unconditionally, at the
one place both actually read from — closing not just the reported leak but the structural gap
that let it happen (a `pub enum`'s variant fields are exactly as public as the enum, so
"constructible only via the smart constructor" was never enforced by the type). Two new tests in
`crates/agentlemancer-core/tests/worktree_remove_error.rs` (`full_in_and_compact_in_both_scrub_a_hostile_escape_from_command_failed_stderr`,
`full_in_scrubs_a_bidi_override_from_a_multi_line_command_failed_and_keeps_the_newline`) pin both
render sites directly, and `execute.rs::worktree_removal_tests`'s own hostile-stderr test now
additionally asserts the footer. Verified: broke `scrub_stderr_line` to the identity function,
both new `worktree_remove_error.rs` tests failed with the ESC/bidi character still present in the
output; reverted, reconfirmed all 9 green.

**F18-I2 — closed.** `agentlemancer_core::ports::worktree_removed_summary` (D17's sixth carrier) now
carries the removal-success sentence in both vocabularies; `execute::remove_worktree`'s own
contract builds `ActionOutcome::Done` from it directly rather than `done()`'s generic shape.
`a_success_names_the_worktree_and_earns_no_degradation` now asserts the exact summary text in
both vocabularies (`"fix-1234 removed"` / `"fix-1234 deleted"`) rather than only matching the
`Done` variant's shape. Verified red-then-green via a throwaway `remove_worktree` body built to
this exact contract (all 7 `worktree_removal_tests` green, including both strengthened tests),
then reverted.

**F18-I3 — closed.** Task 1's acceptance list wrongly claimed
`u_after_a_restart_refuses_because_the_slot_never_left_the_old_process` would pass once `plan_undo`
alone landed — the test's own first half is a real `Intent::Bury`, which needs `bury_completed`
(Task 3's stub) to succeed before `plan_undo` is ever reached. Removed from Task 1's list below;
it stays owned solely by Task 3, where it was already counted among the 16. Two more pre-satisfied
regressions are now named explicitly, one per task, as the brief requires for every acceptance
test: `crates/agentlemancer-ui/tests/mouse.rs::a_left_click_still_jumps_a_living_card_rather_than_calling_it`
(A10, unedited, proving D15's new mouse-binding work never touched the pre-existing click path) in
Task 4, and `crates/agentlemancer-ui/tests/keys.rs::confirming_re_emits_the_exact_intent_plan_asked_about`
(A5's `SlayLive` `enter`-still-confirms regression, R-tests item 5's own retarget), both under
Task 4 as of this arc's current split (`F12-I2`; an earlier round of this same history named them
under "Task 3", before the round that split Summon's chamber-awareness into its own task and
moved every `agentlemancer-ui`-only pre-satisfied suite there with it).

1852-test baseline preserved throughout this round (confirmed by the full suite): every
pre-existing test still passes; `cargo clippy --workspace --all-targets` zero warnings; `cargo fmt
--check` clean.

## Round 8 (design critic, firing 20) — corrections

Five findings: two high-severity design gaps, one high-severity licence dispute (parked, not
self-resolved), and two medium-severity documentation corrections.

**F20-I1 — closed.** See D15 above for the full account: `confirm_keys_for` now takes and
exhaustively matches `words: Words` (four arms, two vocabularies deliberately coinciding since
there is no domain noun in this particular key-help line, `#[allow(clippy::match_same_arms)]`
recording that as intentional); the acceptance tests were simultaneously narrowed to stop
over-specifying an exact literal `confirm_keys_for` was never asked to produce, deriving their
click positions from structural facts (Yes leads, No trails, the documented three-space
separator) read off the real function's output instead.

**F20-I2 — closed; granted as Form 1's fourth cause.** See "R-tests" above for the full,
precisely-enumerated account: two categories of pre-existing test edit in `crates/agentlemancer/src/
run.rs` (five `Shell`-constructing helpers gaining `undo`/`worktree_remover`; two exhaustive-
coverage tests gaining new `Intent`/`HintKind` entries) are compiler-forced by causes outside
Form 1's original three enumerated ones, even though the touched file is on Form 1's closed list.
The operator granted Form 1 a fourth cause covering exactly this shape on the round-8 parked
dispute, so the seven sites named above are authorized, additive-only
edits under that granted cause, not a self-authorized departure from the licence.

**F20-I3 — closed.** See D9/D16 above: `GitWorktreeRemover::remove`'s contract now states all
four of `RepoProbe::run`'s own existence checks, including the one it previously omitted (after a
non-zero exit, before deciding `command_failed`), and a new adapter test drives the actual race
with a `git` stand-in that deletes its own target mid-call.

**F20-I4 — closed.** `WorktreeRemoveError::CommandFailed`'s doc no longer claims construction is
type-enforced (a `pub enum`'s variant fields carry the same visibility as the enum itself, so it
structurally cannot be) — it now states the honest fact: `command_failed` is the *intended* path,
enforced by the production adapter's own code and by render-time scrubbing (`F18-I1`) rather than
by the type. `agentlemancer-ui/src/input.rs`'s `handle_key` doc no longer lists the impossible
`Intent::Bury { confirmed: true }` shape among the outcomes it promises never to emit — `Bury` has
had no `confirmed` field since D1/D2, and the mention was a stale survivor of the pre-arc doc.

**F20-I5 — closed, in this round's own verdict.** The per-test, per-crate-private-item accounting
`.topo/verdict-f19-a1.json` omitted is supplied in full in `.topo/verdict-f21-a1.json`'s own
issues — every inline test in `bury.rs`, `execute.rs`, and `run.rs` named, grouped by the one
crate-private item that forces each group's placement (`BuryCompletion`/`UndoSlot`;
`execute::remove_worktree`, `pub(crate)`; the private `struct Shell` and its fields/methods,
reachable only from within `run.rs` itself).

1852-test baseline preserved throughout this round (confirmed by the full suite): every
pre-existing test still passes; `cargo clippy --workspace --all-targets` zero warnings; `cargo fmt
--check` clean.

## Addendum 2026-09-08 — a failed save must survive a reload

D4 promised that when a Bury's `SaveTracking` fails, "the choice still stands in this session."
A gap was found while making J16 pass on Linux: `Shell::reload_tracking` (last-write-wins for the
case where **another** agentlemancer instance rewrote `state.json`) would read the on-disk copy back
over the in-memory choice — and after a failed save the on-disk copy is *stale* (it still holds
the pre-Bury standing), so a reload silently undid the user's Bury. On Linux a read-only data dir
made every save fail and inotify then flooded reload wakes that reverted the Bury on every tick;
macOS's FSEvents simply did not deliver them inside the test window, which is why it was invisible
there. `Shell` now carries `tracking_unsaved`, set when a tracking save fails and cleared when one
succeeds or a genuine reload lands; `reload_tracking` is a no-op while it is set, so the user's
standing choice is never reverted by a stale disk read. Regression:
`a_reload_after_a_failed_save_does_not_undo_the_users_standing_choice`.

## Addendum 2026-10-20 — `RemoveWorktree` runs through `execute` (bugfix-2, F-8)

F8-I8's `Effects` decision is superseded. Keeping `Effects` free of a `WorktreeRemover` bought
byte-identical test literals for one arc, at the price of a second interpreter path in
`Shell::act` and an `execute` arm that fabricated an "internal" failure the code could never reach.
`Effects` now carries `worktree_remover: &dyn WorktreeRemover`, `execute`'s arm calls the private
`remove_worktree`, and `Shell::act` builds one `Effects` for every batch. Every `Effects` can run
every `Command`, so no "cannot run this here" outcome remains to represent. The repository-cache
invalidation still runs directly after `execute_all` returns and before anything reports the
outcome (`ADR-0024`); Rule Ar never batches the command, so the batch is exactly that one command.
`raise`'s one-shot passes `GitWorktreeRemover::on_path()`, which only stores the `git` path and is
never called there. The test `Effects` literals pass `testkit::StubWorktreeRemover`.

## Addendum 2026-10-21 — no longer the only git write (Arc 19, ADR-0042)

`git worktree remove` stays this record's write, with every gate above. It is no longer the only
one: `gent worktree add` runs `git worktree add` through its own port, `WorktreeCreator`
(ADR-0042), with the user's hooks enabled. Every sentence in the code that called the removal "the
only git write" now calls it the removal write (ADR-0042). D11 (no branch is deleted) and
D13 (no key or subcommand reaches the removal) are untouched by this slice; later Arc 19 slices
revise them (L3, L8, L9).

## Addendum 2026-10-22 — `D`, `gent worktree remove` and the merged branch (Arc 19, ADR-0043)

D13 and D11 are revised by ADR-0043 (rulings L3, L8, L9, L21). `D` on a worktree row and `gent
worktree remove <path>` now reach the removal, through the same `git worktree remove` (never `-f`,
git's refusal the gate) and D10's gate, with gates of their own: the main checkout (still
unconstructable as a `WorktreeTarget`), another listed worktree physically inside it (git deletes
ignored content, a nested worktree's included), and an agent in the worktree that is not Dead —
matched by its folder's spelling or its physical folder, an unreadable Catalog refusing. The local
branch is deleted with `git branch -D` only when proven merged, chosen, and still at the proven
tip after the worktree is gone; no remote branch, no prune. The Dead Raised Cards in it are Buried
with it, and that removal has no undo. **The offer after a Bury keeps its shape** — its dialog
(no branch line), `Intent::ArchiveWorktree` and `Command::RemoveWorktree` — **but it is a removal
under L21 and ADR-0043**: it is not made, and its Yes refuses with ADR-0043's words, while an agent
in the worktree is not Dead or one of ADR-0043's scope gates refuses (another worktree inside it,
a folder that cannot be resolved, an unreadable Catalog); a `git worktree remove` error is read
back before it is reported; and it has **no undo** — D12 is superseded (see the note under D12):
every attempt that reached the write clears the one-step slot, so `u` says nothing to undo and the
Card stays Buried in the Finder.

## Addendum 2026-11-08 — the forced deletion and the prune (Arc 21 slice 1, ADR-0055, ADR-0056)

D9/D16's "never `-f`" holds for the first attempt of every removal and for this ADR's offer after a
Bury, which never forces (ADR-0055). D11's "no `git worktree prune`" is amended by ADR-0056 only: the
explicit, previewed `P` action prunes a repository's stale registrations; nothing prunes as tidy-up
and observation never prunes.

## Addendum 2026-11-16 — a living Session's working folder (bugfix-3 slice 2)

The offer's arming and its Yes run ADR-0043's scope gates. Their evidence for a living Session with no absolute
recorded folder is now its process's working folder, read at that moment (ADR-0043's 2026-11-16 amendment, ADR-0059).
The gates themselves and D5's "membership, never rendering" are unchanged.
