# ADR-0022: Honest folders, honest titles

**Status**: Accepted

Arc 4 bundled three unrelated-looking fixes that share one shape:
a fact agentlemancer either fails to obtain (W1), fails to sanitise (W2), or pays too much to learn
(W3). This ADR records the design across run 1's four review rounds (the griller's rulings, quoted
where they bind a choice; design-review rounds 1–3's blocking findings, disposed of individually
below) plus run 2's own closing round (D7/D8/D9, J14, the "scrubs to nothing" rule (D10), and the
run-2 brief griller's G1–G6, disposed of in their own section below) and the state the tree is
actually in.

**Shipped. W1 implemented, wired, *and provably wired* (J14); W2 implemented at all three
title-ingress boundaries, its scrub-to-nothing edge specified and tested (D10); W3 dropped as an
honest negative.** (Corrected at close-out: this line and the paragraph below were written by the
architect *before* the builders ran, and described the design-time tree — W2 designed but not yet
implemented, its six acceptance tests deliberately red. Run 2's QA caught the staleness, F12-2. The
title lost "quicker ticks" for the same reason: W3 is not in this document's outcome, only in its
record.) The griller's own R1 ruling explicitly permitted this outcome for W3 — "or be dropped
as an honest negative while W1/W2 ship" — and three rounds of adversarial review found a chain of
correctness holes in every shape of same-tick gate this arc tried, each one closing only by
opening the next. Round 3 is where that chain is cut, rather than chased into a fourth. W1's own
review round found a real bug in the arc's first correct-looking design (a stale-cache regression)
and it is fixed here, with its own regression test. W2's boundary-routing half needed no interface
at all from the start and is unchanged; its scrub-to-nothing half (D10) is new this round, per the
run-2 griller's G5. Run 2 adds two things run 1's brief had no licence to ask for: **J14**
(`crates/agentlemancer-e2e/tests/finder_gone_folder.rs`), the e2e journey D7/D8 require — see "J14 — the
e2e proof of A1", below, including the actual before/after experiment run against this tree's own
`run.rs` — and **D10**'s three new tests, below.

**The shipped tree measures 1961 passed, 0 failed, 72 ignored**, with `fmt`, `clippy
--all-targets` and `doc --no-deps` all at zero — measured by the operator at close-out on the
merge candidate, not reported from a verdict. That is the brief's own **1946 baseline plus 9 new
W1 tests and 6 new W2 tests**, all passing; **zero W3 tests** (removed along with the feature,
below); and **one new ignored e2e journey, J14** (71 → 72, A6's own predicted number, landing
exactly as predicted because W1 was already wired). The e2e suite is reported separately below.

The tree *this ADR was drafted against*, before the builders ran, measured **1955 passed, 6
failed, 72 ignored** — the same 6 W2 tests, then still deliberately red (the brief's own 3, plus
3 more D10 adds, one per W2 boundary). Both numbers are kept because they are two different
facts: what the design predicted, and what shipped. No pre-existing
test's assertions or fixtures were left edited: `crates/agentlemancer/src/gather.rs`'s `tests::snapshot`
helper — touched in round 2 to keep it forcing an unconditional scan under the gate that no longer
exists — is now byte-identical to its form before this arc, confirmed by direct comparison. The
three pre-existing W2 test files this round adds a test to
(`crates/agentlemancer-core/tests/raised_card_alias_scrub.rs`, `crates/agentlemancer-ui/tests/finder_alias_scrub.rs`,
`crates/agentlemancer-agents/tests/opencode_title_scrub.rs`) are this arc's own, not pre-existing in
the protected sense (brief's own standing clauses), and one of them
(`crates/agentlemancer-ui/tests/finder_raised_gone_folder.rs`) had a doc comment corrected in the same
spirit — it said these tests "fail today via `raised_folder_facts`'s own `todo!()`", which stopped
being true the moment run 1 implemented that function for real; the correction also names the D7
gap this file cannot close on its own and points at J14, which does.

## W3 — dropped as an honest negative

### The chain of findings that led here

- **Griller R1** permitted three shapes: a same-tick truth-preserving gate, a rotating/capped
  latency gate with a numeric bound and no liveness degradation, or dropping W3 entirely. This
  arc tried the first, twice, and both attempts were shown incorrect by design review; the second
  needs a numeric latency bound this arc has no measurement to justify (`ADR-0013`'s screen
  probing had a captured dialog and a wall-clock budget to calibrate against; this has neither).
- **Round 1's R2**: the first gate design fabricated an `auto_start_enabled` config that does not
  exist, and exempted a paneless Raised Session with "a fresh hook claim" even though a hook claim
  does not verify a process or pane.
- **Round 2's R7/R8**: `auto_start_enabled` was removed and `Standing::Raised` correctly excluded
  from discovery eligibility (R7); the liveness signal (`paneless_raised`) was rebuilt to compare
  last tick's Cards against **this tick's own freshly observed panes**, closing the specific
  one-tick lag R8 identified (a pane closing between ticks read as `paneless_raised: false` from
  stale data).
- **Round 2's R6/R9**: neither fix mattered unless it was actually wired into `crates/agentlemancer`'s
  real tick loop, not merely documented — so `run.rs`/`gather.rs` were edited for real, and the
  predicates behind them (previously `todo!()`) had to become real code once that wiring reached
  `crates/agentlemancer`'s own pre-existing `#[cfg(test)]` suite, which exercises the tick loop
  directly.
- **Round 3's R11** found the fix from R8 was still not enough: **pane presence is not session
  ownership**. A pane can remain open — a plain shell sitting where an agent used to run — after
  the agent process inside it has exited or detached, and `paneless_raised`'s pane-id-presence
  check cannot tell the difference. Verifying actual ownership needs the same per-tty process
  attribution `reconcile`'s own Rule V performs, which is not available before `reconcile` runs —
  the same ordering problem R8 closed one layer up recurring one layer down. Closing *this* layer
  correctly, without reproducing Rule V's own hook-claim/contested-pane machinery a second time
  ahead of `reconcile`, would need either a second, duplicate attribution pass before the gate (a
  real behavioural risk: two independent implementations of "who owns this pane" that must never
  disagree) or a split in `TickSnapshot::processes_reach`'s granularity so a skipped tty-less scan
  cannot support *any* card's `Dead` conclusion that tick without also disabling `Dead` conclusions
  for cards with solid, always-scanned tty-based evidence — which would cost real correctness on
  every tick the gate saves money on, for the class of Cards W3 was never trying to slow down in
  the first place.
- **Round 3's R12** confirmed the round-2 wiring could not be reconciled with the standing clause
  at all: making the gate real required `gather()` to take new inputs (`Derived`/`TrackingState`),
  and Rust affords no way to add a parameter to a function without updating every call site —
  including `crates/agentlemancer/src/gather.rs`'s own pre-existing `tests::snapshot` helper, a
  pre-existing test this arc may not edit.

### The decision

R12 is decisive on its own: any gate real enough to satisfy R6/R9's demand for genuine production
wiring requires a `gather()` signature change, and any such change requires editing a pre-existing
test this arc has no licence to touch. That is not a design flaw to iterate past — it is a
structural conflict between two of this arc's own binding constraints (R6/R9's "wire it for real"
and the standing clause's "no pre-existing test may be edited"), and R11 shows that even setting
R12 aside, the gate's own correctness has a real, unclosed hole at the ownership-vs-presence
layer. Rather than spend a fourth round narrowing a gap that has widened, not narrowed, on each of
the first three, this design exercises the griller's own pre-authorized exit: **W3 is dropped.**

`ps -A` runs exactly as it did before this arc: unconditionally, every tick, in
`crates/agentlemancer/src/gather.rs`'s `inspect_processes`. `agentlemancer-core::gather_gate` and its two
test files (`crates/agentlemancer-core/tests/w3_ps_probe_gate.rs`,
`crates/agentlemancer-system/tests/w3_ps_probe_gate_wiring.rs`) have been deleted rather than left
around half-wired: a design that compiles and passes its own tests while doing nothing in
production is a worse trap than an honest absence, because it invites exactly the "a builder can
implement every stub and nothing changes" failure mode R6 named in round 2. `crates/agentlemancer/src/gather.rs`,
`run.rs`, `raise.rs`, `doctor.rs`, and `agentlemancer-system/src/ps.rs` are restored to their pre-arc
state for this feature — verified directly: `gather.rs`'s `tests::snapshot` helper reads
`gather(ports, TickId::new(7), NOW, extra, &[], None)`, the exact form it had before round 2's
edit.

**Griller G1's A5 obligation is dropped along with W3**, per G1's own text: "A5 must distinguish
[...] and is dropped only if W3 itself is dropped." A5 named no independent obligation beyond W3.

**What is left for a future arc, named rather than silently dropped**: the measured cost this arc
opened with — `ps -A` at ~100–177ms unconditionally, every tick (see the benchmark section below,
unchanged from what was actually measured) — is real, and a future attempt at this should start
from R11's own finding: pane presence is not ownership, and a truth-preserving same-tick gate for
detached liveness needs either a real (not duplicated) pre-reconcile ownership check or an
explicitly-scoped `PortReach` split that costs nothing for tty-attributed Cards. The
rotating/capped-latency shape R1 also permitted, with a measured numeric bound, is the other
unexplored option — this arc did not attempt it because it had no captured baseline to calibrate
a bound against, not because it was ruled out.

## W1 — a Raised Card can learn its folder is gone

### D1 — reuse, not a new probe

`RepoOutcome::FolderGone` is already computed **every tick**, for every Raised Card's own folder,
by Rule G's repo resolution (`reconcile`'s `canonical_repos`, built from the `Vec<RepoResolution>`
the shell hands `reconcile` as `TickSnapshot::repos`) — the fact Crypt grouping already consumes
and discards. Folding existence into that pass costs **zero new process spawns**: `run.rs`'s own
wiring (below) reuses `snapshot.repos`, the very list `reconcile` was just handed.

`agentlemancer_core::reconcile::repo_outcome_exists(outcome: &RepoOutcome) -> Option<bool>` is the
tri-state predicate (D2, below), implemented for real. `agentlemancer_core::finder::raised_folder_facts(cards,
repos) -> BTreeMap<PathBuf, FolderFacts>` is the composition function built on it, also
implemented for real — both are wired into `crates/agentlemancer/src/run.rs`'s real tick loop, and that
crate's own pre-existing `#[cfg(test)]` suite exercises the loop, so a stub reached through real
wiring would have regressed it (the same reasoning W3's predicates needed before W3 was dropped;
W1's stayed real because W1's wiring stayed).

Neither `Card`, `PlanFacts`, `Derived`, `CatalogView`, `CatalogEntry`, `RowFacts`, nor `FinderCard`
gained a field (see "Why no struct changed" below): `CatalogView::finder_cards`'s existing
`folder_missing` expression — `markers.facts(&entry.folder).is_some_and(|facts| !facts.exists)` —
already reads `Enrichment` generically, with no distinction between a Catalog-only row's budgeted
probe answer and a Raised row's free one.

### D2 — Unknown-shaped, restated for this predicate

`repo_outcome_exists` returns `Some(true)` for `RepoOutcome::Repository`, `PlainFolder`, and
`WorktreeLinkBroken` (a broken worktree *link* means the folder itself was reachable enough for
the probe to read its `.git` pointer file); `Some(false)` only for `FolderGone`; `None` only for
`Unresolved` — the probe could not look, so nothing may be claimed either way.
`raised_folder_facts` inserts an entry **only** when `repo_outcome_exists` returns `Some`, so an
`Unresolved` folder gets no entry from this tick's own call.

### The stale-cache bug (design review round 3's R10) and its fix

`self.catalog` (and the `Enrichment` cache inside it) is **not** rebuilt every tick — only when
the search overlay opens (`CatalogView::from_catalog`, a fresh `Enrichment::new()`). The first
version of this wiring called `Enrichment::record` for every folder `raised_folder_facts`
answered, but never withdrew an entry for a folder it stopped being able to answer for. A folder
resolving `RepoOutcome::FolderGone` on tick N and regressing to `RepoOutcome::Unresolved` on tick
N+1 would keep showing tick N's "gone" marker forever — a real D2 violation (an unprobed folder
must never be treated as a known-missing one) surfacing across ticks rather than within one.

Arc 10 replaced the two copies of that wiring (the worker installation tail and synchronous
fallback tail) with one call to
`Enrichment::replace_raised(&mut self, cards: &[Card], repos: &[RepoResolution])`. The complete
Card slice names every currently covered folder, including one with no answer, so withdrawal and
reconstruction now happen atomically and cannot be reversed or separated by an installation
caller. A folder this tick cannot answer for therefore loses its entry the same tick, not the next
one. Facts outside current Raised coverage remain untouched.

The former forget-first spelling also erased ADR-0016's publication bit for a covered folder that
was still answered, allowing its 80-weight repository rank input to disappear between keystrokes.
The atomic operation retains publication for a previously published, still-answered key while
installing this tick's value; newly answered keys remain unpublished, and absent or unresolved
keys are still withdrawn under W1. Marker truth remains an `Enrichment::all()` read. Pinned by
`crates/agentlemancer-ui/tests/finder_raised_gone_folder.rs::a_gone_folder_that_regresses_to_unanswerable_the_next_tick_loses_the_marker`,
which drives the identical fixture through two sequential calls — a real `FolderGone` answer, then
a real `Unresolved` one for the same folder — and asserts the marker is gone after the second.
The UI test deliberately retains the old public `forget`/`record` compatibility composition; the
production shell is pinned separately to the atomic operation.

### A2 — the sidebar Card and the Crypt header: named negative, not silently kept

A2 permits "the gap is named" as a satisfying outcome for **both** the sidebar Card and the Crypt
header — the brief's own four-sentence summary only promises the Finder. This arc keeps both as
named negatives:

- The **Crypt header** already carried a standing `ADR-0016` negative. Restated here explicitly,
  not silently inherited: still true, still undecided.
- The **sidebar Card**'s second line has no existing per-tick channel for a per-folder fact
  (unlike the Finder, which already threads `Enrichment` through `CatalogView`) — reaching it
  would mean adding a parameter to `render.rs`'s card-drawing entry points, exercised directly by
  dozens of pixel-exact pre-existing tests. Named rather than attempted.

### Why no struct changed

`Card`, `PlanFacts`, and `CatalogView` are each constructed by full-field literal in multiple
pre-existing test files. Adding a mandatory field to any of them would either fail to compile or
require editing a pre-existing test's own fixture — forbidden — and Rust has no way around the
former. `Enrichment` — already a `pub` field of `CatalogView`, already read generically by
`finder_cards` — is the seam wide enough to carry the new fact with **zero** signature or field
changes on any of those three types, and its new `forget` method is additive: no existing caller
of `Enrichment` is affected.

### J14 — the e2e proof of A1 (D7/D8, run 2)

Run 1's design was correct and its wiring was real, but nothing in this workspace could *prove*
the wiring was reached except by reading `run.rs` — a private module tree no integration test can
call into (D8). `crates/agentlemancer-e2e/tests/finder_gone_folder.rs` is the licensed answer: it drives
the **built binary** through [`agentlemancer_e2e::git_fixture::GitFixture`] (Arc 3's real repository +
linked worktree) and `Playground::spawn_agent_in` (Arc 3's folder-parameterised seed), exactly the
`ADR-0021` pattern J12/J13 already use, and never through agentlemancer's own archive/Bury path (a
different feature; this journey removes the worktree directly with `std::fs::remove_dir_all`, the
"folder vanished out from under a still-Raised Session" scenario A1's own brief text names).

The journey:

1. Seeds a live (not dead) Claude stub Session inside a real linked worktree.
2. Opens the Finder (`f`) and waits for the row to appear **without** the `no crypt` marker —
   A1's own "must NOT appear for a folder that exists" half.
3. Deletes the worktree directory from disk.
4. Waits for the same row to earn the marker once the running tick loop re-resolves the folder and
   finds it gone — A1's positive half, and the one D7 asks for.

**D7's own experiment, performed and reversed** (per the run-2 griller's G2, disposed of below):
with `crates/agentlemancer/src/run.rs:655-662` (the `forget`/`record` loop) replaced by a comment and
nothing else, `cargo build --workspace` still succeeded, and J14 failed exactly at step 4 — the
verbatim observed failure:

```
Error: timed out after 20s waiting for the same Raised row to earn the Finder's gone-folder
marker, once the running tick loop re-resolves its folder and finds it gone on pane 1. The last
screen seen there:
find                                                                                        1 of 1 ✕
...
qa session qa-1                                                                                   0s
● Idle · raised · cc
...
```

— the Card stays a plain `Idle`, exactly the defect A1 names, exactly the way run 1's own hand
verification described it ("the restored Card reads a plain `Idle` with no marker"). The lines were
then restored verbatim (`git diff` against this commit is empty for `run.rs`) and J14 re-run,
passing again in 6.16s. This is the concrete answer to D7 for A1: **yes**, deleting the production
call turns this test red.

#### D7, walked per acceptance test

| Test | Behaviour | Deleting `run.rs`'s wiring turns it red? |
| --- | --- | --- |
| `raised_folder_existence.rs` (all cases) | `repo_outcome_exists`/`raised_folder_facts` as pure functions | **No** — by design (D8.1): a pure-function test can never see whether `run.rs` calls it. Necessary, not sufficient; that is exactly why D8.2/J14 exists. |
| `finder_raised_gone_folder.rs` (all cases, incl. A1b's regression case) | The same composition `run.rs` performs, called directly | **No**, for the same reason the finding names four times: it calls `raised_folder_facts`/`forget`/`record` itself. Kept anyway (still the fastest, most precise regression net for the pure logic — D8.1's "necessary" half) but not counted as A1's proof. |
| `finder_gone_folder.rs::j14_…` | The full production tick loop, through the built binary | **Yes** — verified above, the only "yes" this table has, and the one D7 requires exist for A1. |
| `opencode_title_scrub.rs` | opencode adapter routes a title through `scrub_title_text` | Not yet applicable — currently red because the fix is unimplemented (W2 is deliberately left for the coder). Once wired at the one call site D3/D4 name, deleting that one line turns this test red again by the same one-call-site logic as W1's own single line; no further seam is needed because the adapter test already drives `observe()`, the adapter's real public entry point, not an internal helper. |
| `raised_card_alias_scrub.rs` | `reconcile::build_card_facts`'s alias path | Same shape as above — drives `reconcile`'s real public entry point, not an internal helper; deleting the one-line scrub call (once added) is what turns it red. |
| `finder_alias_scrub.rs` | `CatalogView::from_catalog`'s alias path | Same shape — drives the real public constructor. |

A1b's own regression test stays inside `finder_raised_gone_folder.rs` and is **not** re-proven by J14:
run 1's brief already found and fixed the cross-tick staleness bug at the unit level, D7 asks for
one production-reaching test per *behaviour*, and A1b is the same behaviour (D2 held across ticks)
as A1 itself — J14's own step 4 already crosses at least one real tick boundary against the real
`Enrichment` cache `run.rs` owns, so the unit regression test is not a hole D7 leaves open; it is
belt-and-suspenders for a case already exercised in production by construction.

## W2 — every title passes through `scrub_title_text`

D3 ("one scrub, one home... route the two unscrubbed paths into it") and D4 ("scrub where the
title enters, not where it is drawn") already determine the shape of the fix as call sites routed
through the existing `agentlemancer_core::domain::scrub_title_text`. What is new this round (D10,
below) is that `scrub_title_text` returns `Option<String>`, not `String` — so "route it in" is not
quite the parameter-free wiring round 2 first described; each site must decide what happens when
the answer is `None`, and that decision is now specified and tested rather than left implicit:

1. **`crates/agentlemancer-agents/src/opencode.rs:1055`** (`read_row`'s `title_text =
   text_column(row, 2).unwrap_or_default()`) — the `session.title` column reaches
   `SessionListing::title` raw. `crates/agentlemancer-agents/tests/opencode_title_scrub.rs` proves
   the gap against the adapter's real, unmodified `observe` contract, both for a hostile title that
   scrubs to real text (exact-value assertion) and one that scrubs to nothing (D10).
2. **`crates/agentlemancer-core/src/reconcile.rs:2802`** (`build_card_facts`'s `let title =
   tracking.aliases().get(id).cloned().unwrap_or(native_title);`) — the alias reaches a Raised
   Card's `Card::title` with no scrub on either side. `crates/agentlemancer-core/tests/raised_card_alias_scrub.rs`
   proves the gap through `reconcile`'s own public entry point, exact-value assertion, plus D10's
   scrub-to-nothing case.
3. **`crates/agentlemancer-ui/src/catalog.rs:136`** (`CatalogEntry`'s `alias:
   tracking.aliases().get(&listing.id).cloned()`) — the **same** raw alias map, read a second,
   independent time to build a Finder/Catalog row. `crates/agentlemancer-ui/tests/finder_alias_scrub.rs`
   proves the gap for a **buried, Card-less** entry, driven through `CatalogView::from_catalog`
   itself, plus D10's scrub-to-nothing case.

`claude_code.rs`'s own two paths (native title-record, derived-prompt) already route through
`scrub_title_text` since Wave 30 and need no change.

### D10 — an alias or native title that scrubs to nothing (run-2 griller's G5)

`scrub_title_text` already models "nothing survived" as `None`, not `Some(String::new())` (its own
doc: "an all-whitespace, all-control title states no name, and the caller must treat it exactly as
it treats a record that was not there at all"). The naive wiring — `.map(scrub_title_text)` used
as if it always produced `Some` — would turn a hostile-but-nonempty alias (raw bytes, non-blank)
into a **drawn empty string** wherever it scrubs to nothing, which is a distinct bug from the one
this arc opened with: `plan.rs`'s `RefusalReason::BlankAlias` (`plan.rs:1271`) already refuses to
**write** an alias that is empty or all-whitespace at rename time, but it checks the *raw* bytes —
an escape sequence's raw bytes are neither empty nor whitespace, so `BlankAlias` cannot see that
this particular alias will scrub to nothing, and a coder who wires the naive version would
reintroduce exactly the "hides the native title behind nothing" harm `BlankAlias`'s own doc
comment names, through a door that check does not cover.

The rule (griller's G5, closed): each of the three call sites above must call `scrub_title_text`
and treat `None` as **absence**, not as an empty value to display —

- **The alias sites** (reconcile's `build_card_facts`, `catalog.rs`'s `CatalogEntry`
  construction): `tracking.aliases().get(id).and_then(|raw| scrub_title_text(raw))` in place of
  `.cloned()`. A `None` here is exactly the shape `CatalogEntry::display_title`'s existing
  fallback chain and `reconcile`'s own `unwrap_or(native_title)` already handle for "no alias set"
  — the fix is choosing the right combinator, not adding a new branch. The **persisted** alias
  (`TrackingState::aliases()`) is never touched by any of this — resolving a title is a read.
- **The opencode native-title site**: `text_column(row, 2).and_then(|raw| scrub_title_text(&raw))
  .unwrap_or_default()` in place of `.unwrap_or_default()` alone. A `None` here becomes
  `String::new()` — the exact value `SessionListing::title` already carries for a `NULL` column
  (`opencode.rs`'s own doc: "opencode storing no title is an honest absence, never a folder..."),
  not a new, distinct "blank but not absent" state.

Both directions are exercised: `a_local_alias_with_a_raw_escape_reaches_a_raised_cards_title_scrubbed`
and its two siblings (one per file, above) already prove a hostile-but-recoverable alias/title
scrubs to its real text; `an_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title`,
`a_buried_finder_rows_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title`, and
`an_opencode_title_that_scrubs_to_nothing_becomes_the_modelled_empty_title` are the three new
tests D10 adds, one per file, each built around a fixture made entirely of Unicode control
characters (`char::is_control` — `ESC`, `BEL`, backspace, form feed) with **no printable payload**
at all — unlike an OSC *sequence* (`ESC ] 0 ; text BEL`), whose digits, semicolon and text are
ordinary printable characters `scrub_title_text` leaves standing once the `ESC`/`BEL` bytes around
them are gone, which is why the pre-existing hostile-alias fixtures do *not* exercise this case
and a distinct one was needed. Each new test asserts its own fixture actually scrubs to `None`
before asserting anything about production behaviour, so a future change to `scrub_title_text`
that stops scrubbing this fixture to nothing fails loudly at the assumption, not silently at the
real assertion. All three fail today for the same reason the brief's original three do: the fix is
unwired (W2 is deliberately left for the coder).

`(no title)` (`agentlemancer_ui::theme::UNTITLED`) is unaffected by any of this: it is drawn only when
*no* alias, *no* native title, and *no* folder are available at all
(`CatalogEntry::is_untitled`'s own structural check), which a scrubbed-to-nothing alias never
forces on its own — it falls back to the native title (itself scrubbed) first, and only reaches
`UNTITLED` if that is *also* empty. No change was needed to make that true; D10 only had to avoid
breaking it by accident with a `.map` where an `.and_then` belongs.

## R3/G3's benchmark obligation

**Before** (measured against the exact production invocation `crates/agentlemancer-system/src/ps.rs`'s
own module doc names, `ps -A -o tty=,pid=,ucomm=,args=`, unchanged in this final round since it is
still exactly what production runs, unconditionally, now that W3 is dropped): 10 samples,
`example-host10,1` (synthetic host label; Apple Silicon, arm64), macOS 26.5.2, ~591–677 processes live across the sampling
runs (`ps -A | wc -l`, itself unstable between runs — recorded rather than smoothed over): `0.09,
0.09, 0.09, 0.10, 0.10, 0.10, 0.10, 0.10, 0.10, 0.12` seconds. **Median: 0.10s (100ms).**
Reproducible with:

```sh
for i in $(seq 1 10); do /usr/bin/time -p ps -A -o tty=,pid=,ucomm=,args= > /dev/null; done 2>&1 | grep real
```

**After**: unchanged. W3 is dropped, so `ps -A` still runs unconditionally, and this figure is the
whole cost story for this arc — reported honestly rather than replaced with a number for a gate
that does not ship. The griller's own R3 ruling ("an unrepeatable figure must be reported as
unmeasurable") is honoured by reporting *this*, not a synthetic "after" for a feature this design
does not deliver.

## What is not done (honest negatives)

- **W3 itself** — see above; the griller's own pre-authorized outcome, taken after three rounds of
  review found the same-tick gate's correctness gap widening rather than closing.
- **A2's sidebar/header negative** — unchanged from round 1.
- **`FolderFacts::repo_root`**'s exact mapping — implemented (`Repository { root, .. }` →
  `RepoRoot::Root(root)`, everything else that reaches an inserted entry → `NotARepository`), with
  no acceptance criterion in the brief exercising Finder repo-name ranking for a Raised row beyond
  what `finder_raised_gone_folder.rs` already exercises indirectly.
- **A live-tick, hand-verified proof of A1 through a real running agentlemancer** — CLOSED in run 2:
  the brief's own hand-verified scenario (archive a worktree, `u` to undo the Bury, watch the
  Finder gain the marker) is now automated as J14, above, though J14 removes the worktree directly
  from disk rather than through the archive/Bury/undo path — a deliberately narrower, more direct
  reproduction of "this Raised Card's folder is gone" that does not entangle Arc 2's own feature.

## Disposition of every prior-round finding (run 1)

- **G1/R1 (griller)**: W3 is dropped, the third of the three shapes G1's own ruling permitted; A5
  is dropped with it, per G1's own text.
- **G2/R2 (griller)**: closed — the Raised-Card and buried-Finder-row scrub paths are two
  independent, passing tests; `plan.rs` untouched throughout every round.
- **G3/R3 (griller)**: closed — the benchmark is the real "before" figure this session measured,
  with the command to reproduce it; no "after" is claimed for a feature that does not ship.
- **G4/R4 (griller)**: closed — this ADR names the two real behavioural paths, not a call count.
- **C1–C6 (griller's tree pass)**: reconfirmed this round by this session's own full-suite run.
- **Design review round 1 — R1, R3, R4, R5**: R1 (W1's composition seam) and R4 (the benchmark
  delegation) are superseded by round 2/3's deeper versions of the same concerns, closed above; R3
  (W2's scrub-boundary test bypass) and R5 (fmt/clippy hygiene) were fixed in round 1 and never
  reopened by a later round.
- **Design review round 1 — R2 / round 2 — R6, R7, R8, R9 / round 3 — R11, R12**: this whole
  chain is W3's — disposed of together, above, as the reasoning that led to dropping the feature
  rather than shipping a sixth attempt at the same gate.
- **Design review round 3 — R10**: W1's stale-cache bug, fixed above with `Enrichment::forget` and
  a sequential regression test.

## Disposition of the run-2 brief griller's review (G1–G6)

The brief this ADR was drafted against (run 2) was itself
reviewed once before reaching this design, and that review's own findings (relating to run 1's
rulings R1–R5, quoted in the brief's D7–D9) are disposed of here individually,
by this round's own work, so none is silently dropped:

- **G1** (relates to R1 — D7 must bind per behaviour, not per assertion; J14 must prove W1's
  production composition is reached, or ADR-0022 must explicitly narrow A1b to unit-level
  ordering and admit the gap): **closed**. J14 proves W1's production composition — see "J14 — the
  e2e proof of A1" and the D7 per-test table, above. A1b is explicitly scoped there too: it stays a
  unit-level regression (D2 held across ticks), and the table states plainly why that is not a hole
  D7 leaves open rather than silently reusing J14 to cover it.
- **G2** (relates to R2 — J14 is exempt from red-on-arrival because W1 is already wired; the
  architect must remove `run.rs:655-662`, run J14, quote the observed failure, restore the lines,
  and confirm the tree is clean): **closed, literally**. The experiment was run exactly as G2
  specifies: lines 655–662 replaced with a comment, `cargo build --workspace` still succeeded, J14
  failed at its second `wait_for_text` with the quoted timeout (above), the lines were restored
  verbatim, `git status`/`git diff` confirmed `run.rs` byte-identical to its pre-experiment form,
  and J14 was re-run afterward, passing again in 6.16s.
- **G3** (relates to R3 — only five named test files may be edited, and only to correct false
  comments/docs, strengthen assertions, or add tests; every other pre-existing test is protected):
  **closed**. Every edit this round made to a pre-existing file is inside that exact list
  (`finder_raised_gone_folder.rs`'s stale `todo!()` doc comment corrected; `raised_folder_existence.rs`
  untouched — nothing false was found in it; `raised_card_alias_scrub.rs`, `finder_alias_scrub.rs`, and
  `opencode_title_scrub.rs` each gained one new test, D10's). `finder_gone_folder.rs` (J14) is a
  new file, not an edit to a pre-existing one. No file outside this list was touched.
- **G4** (relates to R4 — the workspace has 46 `crates/*/tests/*.rs` files, not 41; `claude_code.rs`
  has seven textual `scrub_title_text` matches but two calls; `opencode.rs` has none; ADR-0022 must
  name the two behavioural paths closed, not a call count): **closed, already, and reconfirmed**.
  The W2 section above names the three call sites by file and line rather than by count, and this
  round added a fourth file to the tree (`finder_gone_folder.rs`), making the true count of
  `crates/*/tests/*.rs` 47 as of this ADR — recorded here so the figure does not go stale again
  the way 41 did.
- **G5** (an alias/native title that scrubs to nothing must be absent for display, leave its
  persisted value untouched, and yield to the scrubbed native title; tests required for the Raised
  Card alias, buried Finder alias, and opencode native paths; ADR-0022 must record the decision and
  cite `plan.rs:1271`): **closed this round**. See "D10 — an alias or native title that scrubs to
  nothing", above: the rule is specified, `plan.rs:1271`'s `RefusalReason::BlankAlias` is cited and
  distinguished from this case, and all three required tests exist
  (`an_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title`,
  `a_buried_finder_rows_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title`,
  `an_opencode_title_that_scrubs_to_nothing_becomes_the_modelled_empty_title`), each failing today
  for the same unwired-scrub reason the brief's original three do.
- **G6** (no further blocker; baseline 1955/3/71 confirmed; fmt/clippy/rustdoc clean; J14 and
  ADR-0022 are within the architect's extents, production source within the coder's; no protected
  path required; no new user-facing word introduced): **reconfirmed, with the baseline's own
  numbers updated by this round's own additions** — 1955/6/72 now (six W2 tests, D10's three
  alongside the brief's original three; 72 ignored with J14 added), fmt/clippy/rustdoc re-measured
  clean including every file this round touched. Nothing this round added a new user-facing word:
  D10 reuses `scrub_title_text`'s own existing `Option` return and the render-time fallback chain
  (`CatalogEntry::display_title`, `theme::UNTITLED`) that already existed for "no alias"/"no
  title"; no new `RefusalReason`, `Phrase`, or `Term` was needed.

## Disposition of run-2 QA's findings (operator, at close-out)

QA reviewed the assembled whole and returned `needs-work` on two findings. One is adopted, one is
rejected; both are recorded, because a blocking finding that is overruled without a written reason
is indistinguishable from one that was ignored.

- **F12-2 (minor) — ADOPTED.** "ADR-0022 still says W2 is deliberately unfixed and reports the
  pre-coder failing-suite state." Correct, and it is the ordinary consequence of the architect
  writing this document before the builders ran. Fixed above: the Status line and the measurement
  paragraph now report the shipped tree, and the drafted-against numbers are kept beside them as a
  separate, labelled fact. The document's **title** was corrected in the same pass, which QA did
  not name: it read "Honest folders, honest titles, quicker ticks" for an arc that dropped W3, and
  a title may not promise what its own body explains was not delivered. The file was renamed
  accordingly; nothing referenced its path, only `ADR-0022`.

- **F12-1 (blocking) — REJECTED, with the check re-run by hand.** "`crates/agentlemancer/src/testkit.rs:231`
  leaves `StubWorktreeRemover::remove` as an `unimplemented!()` panic body, so the no-stub
  acceptance criterion is not met." The `unimplemented!()` is real, and QA's own qualifier is also
  true ("the currently assembled tests do not invoke that branch") — but it is **not this arc's**,
  and the criterion it is measured against does not reach it. `git show main:crates/agentlemancer/src/testkit.rs`
  puts the identical body at the identical line 231: it predates this arc, arriving with `ADR-0020`,
  and no file this arc touched is `testkit.rs`. It is also deliberate rather than unfinished — its
  own message says "no test using this stub exercises `Command::RemoveWorktree`", and
  `CountingWorktreeRemover` exists immediately below it precisely because *this* stub's panic
  "could never distinguish [a refusal] from 'never reached this line for an unrelated reason'"
  (`ADR-0020`, F10-I2). Two of this run's own rules also make it unfixable here: the brief's D9
  forbids editing pre-existing code of this kind without a parked dispute, and QA's own extent is
  `write: []`. The lesson is QA's check, not the tree's state — "NO `todo!()` SURVIVES" is a search
  for stubs **this arc left behind**, and a search that does not check provenance will re-raise
  every deliberate panic in the workspace on every future arc.

## A8 — the e2e suite's own end-to-end numbers (operator's slot)

A7 asks for the whole e2e suite, J14 included, run against a nightly WezTerm and reported honestly
— including a plain "it could not run here" if the machine closing out this arc lacks one. This
design ran it: `cargo build --workspace && AGENTLEMANCER_E2E_REQUIRE=1 cargo test -p agentlemancer-e2e --
--ignored --test-threads=1`, on `example-host10,1` (synthetic host label; Apple Silicon, arm64), macOS 26.5.2, WezTerm
`20260810-043511-e723cf50` (nightly, matching `docs/wezterm.md`'s own minimum) and `/bin/zsh`, both
present. `finder_gone_folder.rs` alone: **1 passed, 0 failed** (6.16s). The harness is
`agentlemancer_e2e::playground::Playground`, the same one J12/J13 use; the fixture is
`agentlemancer_e2e::git_fixture::GitFixture`, unmodified by this arc.

**Operator's slot, filled at close-out (2026-08-26) — measured, not reported:**

```
Full suite: cargo build --workspace && AGENTLEMANCER_E2E_REQUIRE=1 \
            cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
  72 passed, 0 failed, 0 ignored   (exit 0; summed journey time 171.2s)
  WezTerm version: 20260810-043511-e723cf50 (nightly)
  Machine: example-host10,1 (synthetic host label), macOS 26.5.2
Workspace gate on the same tree:
  cargo test --workspace --no-fail-fast   1961 passed, 0 failed, 72 ignored (exit 0)
  cargo clippy --workspace --all-targets  0 warnings
  cargo fmt --check                       clean
  cargo doc --workspace --no-deps         0 warnings
```

**D7's experiment, repeated independently by the operator.** The architect's own record above is a
claim; this is the operator re-running it rather than believing it. With the `forget`/`record` loop
in `crates/agentlemancer/src/run.rs` replaced by a single comment, `cargo build --workspace` still
succeeded (**nothing else in the workspace catches the deletion**) and J14 failed in 25.48s:

```
test j14_a_raised_cards_gone_folder_earns_the_finder_marker_in_production ... FAILED
Error: timed out after 20s waiting for the same Raised row to earn the Finder's gone-folder
marker, once the running tick loop re-resolves its folder and finds it gone on pane 1.
```

— byte-for-byte the failure the architect quoted. The file was then restored from a pre-experiment
copy, `git status` reported it unmodified against the committed wiring, and J14 passed again in
6.26s. **This is the finding run 1 died on, closed and proven closed:** delete the production call,
and the contract goes red.

No figure is written into that block by this design — the brief's own A7 names QA as the one who
runs the full suite and reports what it measured, and this design's own J14-only run above is not
a substitute for it.
