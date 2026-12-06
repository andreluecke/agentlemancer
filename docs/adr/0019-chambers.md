# ADR-0019: Chambers: worktree grouping, observe-only

**Status**: Accepted; amended 2026-10-18; decisions A1, A2, A3, A5 and A6 superseded by [ADR-0031](0031-projects-and-worktrees-observed-from-git.md)

> 2026-12-03: the test file `finder_v2a.rs` cited below is now `crates/agentlemancer-ui/tests/finder_query.rs`. This record's body is left as written.

A git worktree is shown as a **chamber** — a place within a Crypt. Chamber-mates are drawn
contiguously in the sidebar; every chamber draws a passive header row naming the worktree, and the
header owns the name, so a chambered Card's second line no longer draws the `worktree/branch`
badge. Nothing folds, nothing is persisted, and no git write of any kind exists in this arc — Arc 1
of initiative 3 ("Git worktrees, full lifecycle"), lifecycle operations (`git
worktree add/remove`) deferred to Arc 2. Decided 2026-08-23
(griller run c366e538, four rounds; architect run 63c15836, four rounds — see "Revision history"
below for how "where does true identity live" was actually settled).

> **Revised 2026-10-18 by `ADR-0037`** (Arc 18). Every agent of a worktree is a row under it, its
> **agent row**, whatever its state; Needs you and Working list a copy of each Waiting, Done and
> Busy one on top (`[list] sections = "hidden"` leaves them out). A worktree **folds** — `space` on
> its row or a click on its arrow hides its agent rows and draws every agent's glyph on its row —
> and that fold is persisted as `state.json`'s `folded_chambers`, keyed by the worktree's path.
> Honest negatives' "No fold, no collapse, no persisted chamber state" no longer holds for the
> fold; the worktree itself is still observed, never persisted (ADR-0031), and there is still no
> chamber-level move. This record's body is left as written.

## Context

`agentlemancer-system::repo_probe` already resolves a folder's git repository and, for a linked
worktree, its `worktree/branch` badge (`WorktreeBadge { worktree, branch }` — the worktree
directory's own basename and its checked-out branch). What it resolves but discards is the
worktree's own **toplevel path** — `git rev-parse --show-toplevel`, distinct from the repository
root for a linked worktree, equal to it for the main working tree. That path is the one thing a
basename cannot be: a stable, collision-free identity. Two worktrees may share a basename (two
directories named `fix` under two different parents); their toplevel paths cannot.

## Decisions

### The chamber model (rulings R7, R8)

**Chamber identity is the worktree's own toplevel path, carried through `RepoInfo`/`RepoOutcome`,
never through `WorktreeBadge`.** `agentlemancer-system::repo_probe::RepoInfo` gained `toplevel:
PathBuf`; `agentlemancer_core::reconcile::RepoOutcome::Repository` gained the same field. `WorktreeBadge`
itself stays exactly the two fields it had before this wave — `{ worktree, branch }` — display and
search data, never identity, per the brief's own explicit instruction (R7: "`WorktreeBadge` stays
display and search data... do NOT invent a disambiguation suffix").

**True identity reaches every seam that decides "is this the same chamber" — Rule G's block
ordering (A1), a manual move's block-edge check (A2), and the sidebar's own header/indent run
detection (A3) — without ever widening `WorktreeBadge`, `Card`, `Crypt`, `Derived`, or `UiView`.**
The channel is a single pure function, `agentlemancer_core::reconcile::chamber_identity(repos, folder)`,
exposed from the same `repo_outcome_index`/`crypt_root_badge_and_chamber` pair Rule G's own private
`CardFacts::chamber` already calls internally — so every caller of it, inside or outside
`reconcile`, computes the identical answer Rule G itself would. Two callers outside `reconcile` use
it, once per tick, over the same `TickSnapshot::repos` the shell already gathered:

**`agentlemancer_core::domain::ChamberId`** is the newtype the identity itself travels in — a
`PathBuf`-wrapping id, same shape as `CryptId` (`new`/`as_path`, `Ord`/`Eq` derived, no filesystem
work of its own). Every seam that decides "is this the same chamber" compares this typed value,
never a bare `PathBuf` threaded by convention: `CardFacts::chamber: Option<ChamberId>`,
`chamber_identity`'s own return type, and both per-tick maps below.

- **`PlanFacts::chamber_of: BTreeMap<CardId, ChamberId>`** — a new field, populated only for
  `Intent::MoveCard` (every other `Intent` passes an empty map, since only Rule M reads it).
  `plan_move_card` compares `facts.chamber_of.get(&card)` against `facts.chamber_of.get(neighbour)`
  — the true identity — instead of the badge's basename.
- **`UiState::chamber_of: BTreeMap<CardId, ChamberId>`**, refreshed every tick by
  `UiState::set_chamber_identity` (the shell's own call, mirroring `set_focus`'s per-tick pattern,
  not `set_words`'s one-time-at-startup one) — read by `rows()`'s own new second parameter,
  `ui: &UiState`, via `view::block_identity`.

Both are **maps the shell builds fresh every tick**, never persisted, never round-tripped through
`state.json` — exactly as ephemeral as `Derived` itself. Neither widens a publicly-constructed
struct's field list: `PlanFacts`'s and `Shell`'s own construction sites are all within this run's
authorized extent (their inline `#[cfg(test)]` blocks are on R-tests' closed list; every other
site is this run's own production code or its own new test files); `UiState`'s fields are already
private, constructed only through `UiState::new()`/`with_design()`, so no external file constructs
it by literal at all — adding a field there costs zero authorization.

**Why this is not the same design F8-1 rejected:** round 2 put the identity on `WorktreeBadge`
itself (a field on a struct every test file constructs by literal) and was rejected for violating
R7's own sentence. Round 3 reverted to basename comparisons at the UI/plan seams and read R7's
"identical header text is honest" as also licensing merged *blocks* — the design critic's D1
(firing 10) rejected that reading: the brief permits identical **text**, never identical
**blocks**, and true identity was always meant to reach both seams. Round 4's redesign closed
the gap neither of the first two rounds found: identity threaded through *function parameters and
private per-tick state* (`PlanFacts`, `UiState`) rather than through *public struct fields*. The
distinction that made this possible: R-tests' authorization is scoped to struct-literal
construction sites, and neither `PlanFacts` nor `UiState` has one outside this run's reach.
**Round 5 (this one) gives the value round 4 threaded a name of its own, `ChamberId`** — the
design critic's F4-1 correctly read AGENTS.md's "newtype every id" as still applying to a value
carried through function parameters, not only to one sitting on a `pub`-constructed struct's
field. `ChamberId` is not F8-1's rejected design revived: it is never a field on `WorktreeBadge`,
`Card`, `Crypt`, `Derived`, or `UiView` — it lives exactly where round 4 put the *value*, now
typed, so F8-1's objection (a struct every test file constructs by literal gaining an identity
field) still does not apply.

**Blocks.** Within a Crypt, every linked worktree's Cards form one contiguous block (one chamber,
by true toplevel identity); the main-checkout Cards (no worktree) form one further contiguous,
headerless block of their own. Each block is ordered by the position of its first Card in the
current persisted `card_order`; order within a block preserves `card_order`; a block seen for the
first time this tick appends last. For stored order `main-1, wt-1, main-2, wt-2` the rendered order
is `main-1, main-2, wt-1, wt-2` (pinned verbatim, `agentlemancer-core/tests/chamber.rs`). `card_order`
persistence is untouched — blocks are derived per tick, from the stored flat order, and never
written back; this arc adds no `state.json` key.

### P1/P2 (preview rulings, settled via the throwaway chamber-preview toy, 2026-08-23)

- **P1, header mode: ALWAYS.** Every chamber draws a header, including a chamber of exactly one
  Card — the user compared always/earned-by-repetition/no-headers live in the toy at both widths
  and ruled "always". One rule, no special cases.
- **P2, indent: ON, at every supported width**, including `MIN_WIDTH` (30) — there is exactly one
  renderer. Below `MIN_WIDTH` no layout guarantees exist at all, as before.

### A1 — Contiguity

`reconcile`'s Rule G (`place_in_crypts`) gained a private stable-partition step,
`chamber_blocks(order, facts)`: it groups a Crypt's already-filtered card order into runs keyed by
`Option<ChamberId>` (`None` for the main-checkout block, `Some(toplevel)` per chamber — read off
each Card's own `CardFacts::chamber`, the true identity carried from `RepoOutcome::Repository`'s
`toplevel` field, never approximated), then flattens the runs in first-appearance order. `Card`,
`Crypt`, and `Derived` gained no new field; `CardFacts` is module-private to `reconcile.rs` and
never escapes it. Pinned end to end through the public `reconcile` entry point, including a new
Card joining an already-established block, a genuinely new block appending last, and a
temporarily-absent chamber resuming its persisted position rather than being treated as new again:
`agentlemancer-core/tests/chamber.rs::a1_*`.

### A2 — Manual move is block-scoped, by true identity

`plan::plan_move_card` (Rule M) now takes `facts: &PlanFacts` and compares the moving Card's own
**true chamber identity** (`facts.chamber_of.get(&card)`) against its would-be neighbour's — never
the badge's basename — before proceeding: a neighbour with a different identity (or none) refuses
with `RefusalReason::AtChamberEdge { card, direction, worktree: Option<String> }`. `AtCryptEdge`
stays exactly what it always was: the Crypt's own top/bottom, where there is no neighbour at all.

**Two DIFFERENT chambers sharing one basename are now correctly told apart and a move between them
is correctly refused** (D1, closed this round) — the refusal's own `worktree` field is display
prose only, read straight off the moving Card's `WorktreeBadge` for the sentence ("worktree
`fix`"), never the comparison key. Pinned:
`agentlemancer-core/tests/chamber_move.rs::two_same_basename_chambers_are_still_two_blocks_and_a_move_between_them_is_refused`,
which builds two single-Card chambers with different toplevels (`/w/team-a/fix`, `/w/team-b/fix`)
both badged `fix`, and asserts the refusal fires, naming the moving Card's own basename in its
prose even though the neighbour shares it.

Rendering: four `(Words, Form)` arms, written out whole — never combined with a `|` across
`Words`, even though Necromancer and Plain produce byte-identical text — `"<Session> is at the edge
of worktree `<basename>` — Shift moves stay within it"` (full) / `"edge of worktree `<basename>`"`
(compact) for a chamber Card, `"...at the edge of the main checkout..."` / `"edge of the main
checkout"` for the main-checkout block. "Chamber" is never rendered. A new `HintKind::AtChamberEdge`
(wire key `"AtChamberEdge"`, never reused from `AtCryptEdge`) gives it its own once-mode hint
budget. Pinned: `agentlemancer-core/tests/chamber_move.rs` (refusal + rendering, both vocabularies
individually asserted identical), `crates/agentlemancer/src/run.rs`'s `chamber_hint_tests` module (wire
key, once-mode, a direct proof that `refusal_kind` routes `AtChamberEdge` to its own `HintKind`,
and a proof that a real `AtChamberEdge` `Refusal`, run through `Shell::refuse`, starts a shake on
the Card it names).

`plan.rs`'s `full_in_plain_differs_from_full_in_necromancer_for_every_variant` carries a single,
named exemption for `AtChamberEdge` — this variant genuinely renders byte-identical text in both
vocabularies (the four-arm rendering above, `#[allow(clippy::match_same_arms)]`, doc-commented as
deliberate) — applied by the operator's ratified R-tests amendment (below), not by this run.

### A3 — The header row, always, in an expanded Crypt

`agentlemancer-ui::view::Row` gained `ChamberHeader { worktree: String, branch: Option<String> }`.
`rows()` gained a second parameter, `ui: &UiState`, and partitions each expanded Crypt's already
block-contiguous `Crypt::cards` into runs keyed by **true chamber identity**
(`view::block_identity`, reading `ui.chamber_identity(&card.id)` — `None` unconditionally for a
Card with no `WorktreeBadge`, and for one whose identity the shell has not (yet) placed in the map)
— never approximated by the basename. **Two different chambers sharing a basename therefore draw
two separate headers even when directly adjacent**, closed this round (D1): pinned by
`agentlemancer-ui/tests/chamber.rs::two_chambers_sharing_a_basename_draw_as_two_separate_headers`, which
asserts both the header *count* (two) and the exact row sequence (each Card under its own header).

The header's own *display text*, separately, still reads the basename (never the identity) — R7's
own honesty, now scoped correctly: `agentlemancer::gather::resolve_repos` dedupes by folder, not by
toplevel, so two subdirectories of one worktree are probed separately, and one probe can observe
`fix` while another observes `main` for the *same* chamber this same tick — the branch-agreement
rule below exists exactly for that case. **What R7 licenses is identical rendered TEXT for two
Cards the identity comparison has already correctly told apart as two blocks** — not, as round 3
mistakenly read it, a license to merge the blocks themselves.

Header content: the basename, always; `· branch` appended only when every ordinary Card in the run
reports the same non-empty branch that differs from the basename — covering a detached HEAD (empty
branch) and mid-tick disagreement (no branch shown) identically, honestly. `FoldedCard` rows are
outside the run-detection entirely: they are not in `rows()`'s `visible` slice, never create or
consume a header, and their indent (see P2) follows their **head**'s own chamber, never their own —
`draw_folded_card` now takes `head: &CardId` and looks the head's `Card::worktree` up directly.

Passive ink throughout: `Row::card()`/`Row::group()` both answer `None` for it; `row_matches`/
`row_selection`/`row_selection_matches` all refuse to match it against either `Selection` variant;
`navigate()` (the `j`/`k` driver) returns `Option<Selection>` from `row_selection` and steps past an
unselectable row in the same direction until it lands on one or runs out — proven in both directions
(`a3_the_header_is_never_the_target_of_j_or_k` drives `j` then `k` back over the same header).
Mouse: the click-gesture match gained `(Row::ChamberHeader { .. }, _) => Ignored`; `crypt_action_at`
already falls through to `None` for anything but a `Row::CryptHeader`. `draw_chamber_header` draws
dim text (`RoleName::TextDim`), no background, no tint, unconditionally. Pinned:
`agentlemancer-ui/tests/chamber.rs::a3_*`, plus two tests driving real
`agentlemancer_core::reconcile::reconcile` (not a hand-built `Derived`) for the Bury and gone-folder
appearance/disappearance transitions, each building its own `UiState` the same way the shell would
(`agentlemancer_core::reconcile::chamber_identity`, over the same `repos` `reconcile` itself read).

### A4 — The badge leaves chambered Cards

`draw_card` and `card_action_at` both now pass `None` for `card_badges`'s `worktree` parameter —
the header owns the name, so the sidebar's own second line never draws it, and since P1 makes
every worktree Card chambered, the `worktree/branch` badge is gone from the sidebar wholesale.
`card_badges`'s own signature, and `Badge::Worktree`, are unchanged. `Card::worktree` itself is
untouched — the Finder's own branch column and facets read it, and A7 keeps the Finder itself out
of scope. `card_action_at`'s hit-testing and `draw_card`'s drawing both derive the same P2 indent
locally, from `found.worktree.is_some()`, and adjust the mouse-click `column`/layout `width` by
that indent before computing action-strip columns. Pinned: `agentlemancer-ui/tests/chamber.rs::a4_*`.

### A5 — Appearance and disappearance

A chamber materializes with its first Card and vanishes when its last Card leaves the chamber
**block**: Bury/untrack (the Card is simply absent from `Crypt::cards`) or gone-folder fall-out
(A6). Dead is never a trigger: `CardFacts::chamber` is computed from `RepoOutcome`/the Card's
folder alone, never from `state`. Pinned at the core level:
`agentlemancer-core/tests/chamber.rs::a5_untracking_...`,
`agentlemancer-core/tests/chamber.rs::r_death_a_dead_chamber_card_keeps_its_chamber`; pinned again at the
UI level, driven through real reconciliation: `agentlemancer-ui/tests/chamber.rs::f8_3_*`.

### A6 — Gone-folder fall-out, unchanged

`RepoOutcome::FolderGone`/`WorktreeLinkBroken`/`Unresolved` all fall back to `(folder, None, None)`
in `crypt_root_badge_and_chamber` exactly as before this wave — chamber is `None` by the same
fallback, for the same reason: the probe's `FolderGone` cannot know the dead folder's repository.
The Card lands in its own basename-titled Crypt, badge-less, header-less, raising no notice.
Regression, pinned: `agentlemancer-core/tests/chamber.rs::a6_*`; the no-notice half at
`agentlemancer-ui/src/notice.rs::tests::only_a_repository_we_could_not_resolve_is_a_notice`. The
Finder's own "no crypt"/"no folder" marker (`FinderCard::folder_missing`) is driven by a wholly
separate probe (`markers.facts`, a raw `stat`, not `RepoOutcome`) and is unmodified by this wave;
its coverage lives, untouched, in `agentlemancer-ui/tests/finder_v2a.rs`.

### A7 — Finder untouched

No `chamber:` facet; `agentlemancer_core::finder::FacetKey::ALL` is unchanged at five keys. Regression,
pinned: `agentlemancer-core/tests/chamber.rs::a7_the_facet_registry_gained_no_chamber_key`.

### A8 — CONTEXT.md entry and `Term::Chamber` (applied by the operator at merge, atomically)

Neither half is added by this run — the drift invariant
(`lexicon::tests::context_md_names_every_plain_word` and its reverse) is bidirectional, so either
half alone fails the gate. What follows is the complete, byte-for-byte patch for the operator to
apply in one commit, with no judgment call left open: six edits, all but the first inside
`crates/agentlemancer-core/src/lexicon.rs`. Production rendering never calls
`Term::Chamber.display(words)`.

**1. CONTEXT.md** — insert this entry immediately after the Crypt entry's closing paragraph ("...the
header, the scoped Finder and every new identifier are **Crypt**.") and its trailing blank line,
immediately before the `**Integration**:` heading — CONTEXT.md's own order groups a place-within-
a-Crypt concept beside Crypt, matching where `Term::ALL` places it below:

> **Chamber**:
> A git worktree seen as a place within its repository's **Crypt**. Chamber-mates are drawn
> contiguously, each chamber under its own passive header naming the worktree — the header owns
> the name, so a chambered Card's second line never draws the `worktree/branch` badge. Identity is
> the worktree's own toplevel path (carried through the git probe's own resolution, never through
> the badge shown to the user), never its basename, and it governs which block a Card is actually
> in — two chambers sharing a basename are always told apart and never merged, even though their
> rendered header text may coincide, the honest display of a genuinely ambiguous label. Nothing
> about a chamber folds and nothing about it is persisted — it is derived fresh, every tick, from
> the same git probe that has always resolved a worktree's Crypt.
> _Plain_: worktree
> _Avoid_: subfolder, room, and — as a Crypt name — chamber

**2. The `Term` enum** (inside `pub enum Term`) — insert this variant, with its own doc comment,
immediately after the `Crypt` variant and immediately before the `Integration` variant:

```rust
    /// A git worktree seen as a place within its repository's Crypt (CONTEXT.md "Chamber").
    Chamber,
```

**3. `Term::ALL`** — bump the array length from `[Self; 34]` to `[Self; 35]` and insert
`Self::Chamber,` immediately after `Self::Crypt,` (and immediately before `Self::Integration,`):

```rust
    pub const ALL: [Self; 35] = [
        Self::Harness,
        Self::Agent,
        Self::Session,
        Self::Card,
        Self::Catalog,
        Self::Raised,
        Self::RaisedBadge,
        Self::Finder,
        Self::Crypt,
        Self::Chamber,
        Self::Integration,
        // ... unchanged from here down
    ];
```

**4. `Term::canon`** — insert this arm immediately after `Self::Crypt => "Crypt",`:

```rust
            Self::Chamber => "Chamber",
```

**5. `Term::pair`** — insert this row immediately after `Self::Crypt => ("Crypt", "folder"),`, in
the "Core concepts" block:

```rust
            Self::Chamber => ("Chamber", "worktree"),
```

**6. `every_term_variant_is_in_all`** (the exhaustive-variant test, same file's `mod tests`) — two
edits, both immediately following the existing `Term::Crypt` entry: add `Term::Chamber,` to the
input array after `Term::Crypt,`, and add `| Term::Chamber` to the exhaustive match's `|`-chain
immediately after `Term::Crypt`.

No other pre-existing test needs an edit. Every other consumer of `Term::ALL` in the tree —
`lexicon.rs`'s own `the_necromancer_column_is_the_default_vocabulary`,
`every_row_has_both_columns_filled`, `no_two_terms_or_phrases_in_all_share_a_necromancer_spelling`,
and `context_md_names_every_plain_word` (both directions) — iterates the array generically
(`for term in Term::ALL`, `.len()`, `.contains()`) and asserts nothing keyed to an individual
variant or a fixed count, so a 35th entry satisfies every one of them unchanged. Confirmed by grep
across `crates/` for `Term::ALL` (nine call sites total, all inside this one file) and for the
literal `34` (the one declaration this patch's step 3 replaces, and no other). Applying steps 1-6
in one commit and re-running the full gate — `cargo test --workspace`, `cargo clippy --workspace
--all-targets`, `cargo fmt --check`, `cargo doc --workspace --no-deps` — closes A8.

## Revision history — how "where does true identity live" was actually settled

Five rounds, three distinct designs (round 5 hardens round 4's without replacing it), converging
on this one:

- **Round 1**: identity via `RepoInfo`/`RepoOutcome`/private `CardFacts` only; `plan_move_card` and
  `rows()` compared basename. The design critic's **C1** rejected this: it read the brief as
  requiring true identity to reach both seams, and basename comparison cannot tell two
  same-basename chambers apart.
- **Round 2**: added `ChamberId` as a field on `WorktreeBadge` itself, threading true identity
  through the badge into both seams. The design critic's **F8-1** rejected this instead, for the
  opposite reason: R7 states plainly that `WorktreeBadge` stays exactly two fields, display and
  search data, never identity.
- **Round 3**: reverted to round 1's placement and argued that R7's "identical header text is
  honest" licensed basename comparison at both seams — i.e., that a merged *block*, not just
  identical *text*, was an accepted honest negative. The design critic's **D1** (firing 10)
  rejected this too: the brief permits identical text, never identical blocks or a permitted move
  between two genuinely different chambers, and reading R7 as covering both was this round's own
  overreach, not the brief's.
- **Round 4**: the actual fix was never "which struct carries identity" — it was
  **which kind of channel** carries it. Rounds 1-3 all assumed identity had to live on a
  `pub`-constructed struct's field (`WorktreeBadge`, or nothing at all, forcing basename fallback).
  It does not: `PlanFacts` and `UiState` are both per-tick, shell-assembled bundles whose
  construction sites are already fully within this run's authorized extent (`PlanFacts`'s inline
  test-module sites are R-tests-closed-listed; `UiState`'s fields are private, constructed only
  through its own crate's constructors). Threading true identity through *those* — a new
  `PlanFacts::chamber_of` field and a new `UiState::chamber_of` field, both populated from one
  shared pure function, `reconcile::chamber_identity` — reaches both seams without touching
  `WorktreeBadge`, `Card`, `Crypt`, `Derived`, or `UiView` at all. C1, F8-1, and D1 are all
  satisfied simultaneously, because they were never actually in tension — only the previous three
  rounds' shared assumption about where a per-tick fact must live was wrong.
- **Round 5 (this one)**: the design critic's own review of round 4 (firing 4) raised three
  findings, none of which reopen "where does identity live" — they harden how round 4's channel is
  spelled. **F4-1**: round 4 threaded the identity value as a bare `PathBuf` through
  `CardFacts::chamber`, `chamber_identity`, and both per-tick maps — AGENTS.md's "newtype every
  id" still applies to a value carried through function parameters and private per-tick state, not
  only to one sitting on a `pub`-constructed struct's field, so the finding was correct. Fixed with
  `agentlemancer_core::domain::ChamberId`, a `PathBuf`-wrapping newtype mirroring `CryptId`'s own shape,
  used everywhere round 4 used a raw `PathBuf` for this fact — **not** F8-1's rejected design
  revived: `ChamberId` is never a field on `WorktreeBadge` or any other `pub`-constructed struct a
  test file builds by literal, so F8-1's actual objection still does not apply. **F4-2**: CONTEXT.md
  retired "Group" for this concept before round 4 began, and round 4's own new private helper,
  `group_root_badge_and_chamber`, missed the rename — every new-or-renamed identifier for a
  Crypt-adjacent concept must say Crypt. Renamed to `crypt_root_badge_and_chamber`; no behavioural
  change, private function, two call sites. **F4-3**: round 3's own stale doc paragraph on
  `view::block_identity` — describing the *basename*-keyed design D1 had already rejected, and
  calling the basename's own boundary-collision case an accepted "honest negative" — survived
  round 4's redesign sitting directly above the *correct*, current doc comment for the same
  function, contradicting it in place. Deleted; one accurate contract remains. All three are
  mechanical: no test assertion changed, no seam moved, and `cargo test --workspace` stays at 1852
  passed, 0 failed throughout.

## One-way doors and the R-tests scope

The wire-visible, one-way-door shapes this wave touches are additive: `agentlemancer_system::
repo_probe::RepoInfo` gained `toplevel: PathBuf`; `agentlemancer_core::reconcile::RepoOutcome::
Repository` gained the same field. `agentlemancer_core::domain::WorktreeBadge` is **unchanged** at two
fields, for good this time — no round after round 2 has touched it. Neither `Card`, `Crypt`,
`Derived`, nor `UiView` gained a field at any point in this wave's four rounds.

**This round's own new construction/signature sites, all within the authorized extent:**

- `agentlemancer_core::domain::ChamberId` (round 5, F4-1) is a new newtype, mirroring `CryptId`'s own
  shape (`new`/`as_path`, private `PathBuf` field). No construction sites to enumerate beyond its
  own `new()` — every call site that builds a `chamber_of` map or a `CardFacts::chamber` value
  calls it, in production code and in this run's own test files alike.
- `reconcile::group_root_badge_and_chamber` was renamed to `crypt_root_badge_and_chamber` (round
  5, F4-2 — CONTEXT.md retired "Group"; every new-or-renamed identifier for this concept must say
  Crypt). Private, not `pub`; its two call sites (`chamber_identity`, `CardFacts` assembly) and
  its own doc comment are the whole rename.
- `agentlemancer_core::plan::PlanFacts` gained `chamber_of: BTreeMap<CardId, ChamberId>`. Construction
  sites: `plan.rs`'s own inline test module (closed-listed), `reconcile.rs`'s own inline test
  module (closed-listed), `agentlemancer-core/tests/chamber_move.rs` (this run's own file),
  `agentlemancer/src/{raise.rs, run.rs}` (production code, freely editable).
- `plan_move_card` (private, not `pub`) gained a `facts: &PlanFacts` parameter — its one caller,
  inside `plan()`'s own dispatch, is a one-line edit; `plan()`'s own outer signature is unchanged,
  so none of its ~90 pre-existing callers needed touching.
- `agentlemancer_core::reconcile::chamber_identity` is a new `pub fn`, not a struct — no construction
  sites to enumerate. Its return type is `Option<ChamberId>` (round 5; was `Option<PathBuf>`).
- `agentlemancer_ui::state::UiState` gained a private field, `chamber_of: BTreeMap<CardId, ChamberId>`,
  and two new public methods, `chamber_identity`/`set_chamber_identity`. Zero external
  construction sites exist for `UiState` (its fields are private; every caller goes through
  `new()`/`with_design()`), so this costs no authorization at all.
- `agentlemancer_ui::view::rows` gained a second parameter, `ui: &UiState`. Its only callers are
  `agentlemancer-ui/src/{input.rs, render.rs}` (production, freely editable) and four test files:
  `agentlemancer-ui/tests/{chamber.rs (this run's own), keys.rs, mouse.rs, render.rs}` — all four on
  R-tests' Form-1 closed list (mechanical, compiler-forced by the accepted interface change,
  assertions unchanged; the specific new wiring calls — `Fixture::chamber_ui()` in keys.rs/
  mouse.rs, `ui.set_chamber_identity(...)` in render.rs — thread the per-tick map into the exact
  tests whose row layout depends on a chamber header rendering, which is every test not already
  safe with an empty map's honest "no header" default; round 5 additionally wraps each fixture's
  raw `PathBuf` in `ChamberId::new(...)`, a mechanical constructor update forced by the same
  interface change, no assertion touched).
- `agentlemancer::run::Shell` gained a private field, `chamber_of: BTreeMap<CardId, ChamberId>`,
  computed once per tick (`Self::pass`, right after `self.derived`/`self.tracking` refresh) and
  handed to both `Self::plan_facts` (for `Intent::MoveCard`) and `self.ui.set_chamber_identity`.
  Construction sites: `Self::open` (production) and `run.rs`'s own five `shell_over` test helpers,
  all inside `mod tests`/`mod chamber_hint_tests` (this crate's own file, fully authorized).

**The R-tests amendment (ratified by the operator, 2026-08-23) is fully applied on this tree,
externally, before this round began** — confirmed by inspection, not assumed: `keys.rs::
rows_are_headers_and_cards_in_stable_creation_order` already asserts the `ChamberHeader` row;
`mouse.rs`'s two dead-card click tests already use row `5`; `plan.rs`'s lexicon-routing test
already carries the `AtChamberEdge` exemption. This round's own edits to those three files are
strictly Form-1 (wiring a `chamber_of` map so the already-ratified assertions' preconditions hold
under the new true-identity mechanism, not touching what the tests assert). No disputed
pre-existing test remains on this tree: `cargo test --workspace` is fully green (1852 tests, 0
failures), closing **D5**.

The eight Form-2 `render.rs` retargets from earlier rounds are unchanged in substance; this round
added `ui.set_chamber_identity(...)` calls to seven of the eight (the eighth,
`a_plain_vocabulary_card_with_badges_reads_parked_and_older`, has no chambered fixture and needed
no change) so their already-ratified row layouts render under the new mechanism exactly as they
did under round 3's basename-based one.

## Honest negatives

- **No fold, no collapse, no persisted chamber state, no chamber-level move** — out of scope by
  the brief's own line, Arc 2's to decide.
- **Two same-basename chambers may still render identical header *text***, honestly, per R7 — and
  that is now, correctly, the *entire* scope of that honesty: headers, indent runs, and A2's
  move-edge check all key on true toplevel identity, so two genuinely different chambers stay two
  headers, two blocks, and a move between them stays refused, even when their labels are
  indistinguishable on screen. Round 3's wider reading (blocks may also merge) is retracted.
- **Gone-folder fall-out is unchanged, not newly handled**, because the probe's `FolderGone`
  cannot know the dead folder's repository — the same limit `RepoProbeError::FolderGone`'s own doc
  already named before this wave.
- **Nothing about a chamber is remembered.** A restarted agentlemancer, a cleared `state.json`, or a
  `git worktree remove` run outside agentlemancer all resolve correctly on the very next tick.
- **This wave's core-layer and UI-layer changes are implemented in full, not left as `todo!()`
  stubs.** `chamber_blocks` (Rule G), `chamber_identity`, `plan_move_card`'s block-check, and
  `rows()`'s header-run detection all sit on the hot path `reconcile()`/`rows()`/`plan()` —
  reachable by roughly 1,800 pre-existing tests, most unrelated to worktrees; a `todo!()` anywhere
  in that path would panic tests in files this run cannot fix. Every new-or-changed acceptance
  test's ability to fail was demonstrated this round by an executed one-line break, run red with
  its own captured assertion, then restored: `plan_move_card`'s `identity_of` closure forced to
  always return `None` (breaks the true-identity comparison; `two_same_basename_chambers_are_
  still_two_blocks_and_a_move_between_them_is_refused` and two pre-existing block-edge tests all
  failed with the captured `Do(...)` instead of a refusal, restored, re-verified green) and
  `view::block_identity` forced to always return `None` (breaks the true-identity run-boundary
  check; sixteen of chamber.rs's nineteen tests failed, including the new
  `two_chambers_sharing_a_basename_draw_as_two_separate_headers`, restored, re-verified green).
  The tree this run leaves behind passes `cargo test --workspace` (1852 tests, 0 failures), `cargo
  clippy --workspace --all-targets` (zero warnings), and `cargo fmt --check` (clean).

## Consequences

Initiative 3's Arc 1 is closed pending the operator's A8 application and the
design critic's review; Arc 2 (worktree lifecycle: `git worktree add/remove`, branch operations)
is next in the initiative, unblocked by nothing this wave introduced. 1852 tests total, 0 failures
— up from the 1811 baseline (41 new: 9 `agentlemancer-core/tests/chamber.rs`, 7
`agentlemancer-core/tests/chamber_move.rs`, 19 `agentlemancer-ui/tests/chamber.rs`, 6
`agentlemancer::run::chamber_hint_tests`) — plus the same 69 `#[ignore]`d e2e journeys (untouched);
zero clippy warnings across the whole workspace, `cargo fmt --check` clean.

## Merge record (operator, 2026-08-23)

The run chain ended at QA's `needs-work` with one blocking finding, adjudicated here at merge:
QA flagged the `ChamberId`-threading edit to `crates/agentlemancer-ui/tests/chamber.rs` as an
out-of-closed-list pre-existing-test edit. In the review run's frame that file predated its
baseline; in the arc's frame it is **the arc's own acceptance suite**, authored by the architect
one run earlier and edited by the same architect under the design critic's own F4-1 order (the
`ChamberId` newtype). The R-tests closed list exists to protect the pre-arc 1811-test baseline,
not a wave's own suites — the finding is a frame artifact of seeding a review run from a build
run's tree, and the edit stands. Everything else QA measured was green: 1852 unit tests, all 69
e2e journeys executed (not skipped), clippy/doc/fmt clean, three sabotages caught, the gent-qa live
sandbox truthful.

A8 was applied at merge exactly as specified above — the six-edit patch in one commit — and the
full gate re-run on the merged tree by the operator: 1852 passed, 0 failed; clippy zero; fmt
clean; `cargo doc` zero; e2e re-run green on the merged tree. Arc 1 is closed.
