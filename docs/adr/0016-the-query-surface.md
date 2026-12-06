# ADR-0016: The query surface

**Status**: Accepted

The **Finder** stops being a substring filter over a fixed list and becomes a query surface: a
facet registry (`state`, `harness`, `age`, `crypt`, `badge`), `-` negation, AND across keys and OR
within one, prefix values, case folding, and an unknown key that is free text rather than an error.
Results **rerank as you type**, which retires the Finder's row-order invariant and replaces it with
its named successor — **selection follows identity; ranking follows the query**. `enter` becomes
**state-dependent**: Jump on a Raised row, Raise-and-stay-open on any other. The title row gains
`n of m` and a two-state sort toggle. And a Catalog-only row's missing facts — does its folder
exist, which repository is it in — are filled by a **budgeted, visible-rows-only probe** whose
answers cannot reorder anything until the next keystroke. Decided 2026-08-15; the design of record
is `crates/agentlemancer-ui/design/finder.toml` and the Finder v2 plan.

Scope is **v2a** only. v2b (spell-targeting, the destination flow) and v2c (ghost completion) are
separate waves and nothing here anticipates them beyond leaving their seams alone.

## Context

**What the Finder was.** One `CatalogView::matches` call: a case-folded substring over three
haystacks plus one placeholder, returning entries in Catalog read order, then sorted newest-first.
It found things. It could not *narrow* them — there was no way to ask for "the Waiting ones", "the
opencode ones", "the ones in this repository", "the ones I have not touched in a fortnight" — and
on a machine with four thousand Sessions, "found" and "narrowed" are different words.

**What stood in the way, and why it was right at the time.** Wave 23 wrote an order invariant into
`finder_cards`' own documentation:

> This order is a function of the *snapshot* — one `refreshed_at`, one `last_active` per entry —
> and of nothing the user is typing. It cannot change between keystrokes, so the row `↑`/`↓` steps
> to, the row a click lands on, and the row `enter` acts on are still one row, computed one way.

That rule was earned. It closed a real QA finding: `step_finder_selection` reads "no selection" as
"anchor to index 0", so a stale `None` made the first `↓` land on the card *already* at the top,
every step after it sat one card behind the user's finger, and `enter` committed to the wrong
Session. The invariant made that class of bug unrepresentable.

It also made a fuzzy finder impossible, because a fuzzy finder's whole value is that the order
changes as you type.

**The `finder.toml` handover.** Claude Design's 2026-08-12 handover included a complete Finder
design — facet registry, filter semantics, rank weights, query-syntax colours — imported per
ADR-0014 as design-of-record and audited against the code in the same file's own header. That audit
found six places where the design did not fit: four were data a `FinderCard` did not carry, one was
a stale count (`FinderBadge` was said to have two variants; ADR-0012 had already given it three),
and two were genuine decisions to re-take. Those six notes are this wave's own todo list, and the
file now records what happened to each.

**The three deferrals this closes, and the two it does not.** Grilled and decided 2026-08-13,
deepened 2026-08-15, user-confirmed both rounds. `in:` is dropped rather than implemented. The
`crypt` facet's `source = "live"` is re-taken as Catalog-wide. Ghost completion (`[finder.complete]`)
is untouched and is v2c. Spell-targeting is untouched and is v2b.

## Decisions

### The order invariant is retired, and named

> **Selection follows identity; ranking follows the query.**

The retired invariant bought exactly one thing: the guarantee that `↑`/`↓`, a click, and `enter`
all name the same row. That guarantee is kept, by a different mechanism, and one that survives
reranking:

- every caller derives the list from **one function** (`CatalogView::finder_cards`) on the same
  inputs within a frame — that half never changed, and it is what the wave-23 finding was actually
  about;
- the selection is carried as a **`CardId`**, never an index — which was already true — so a rerank
  moves rows underneath it and it lands on the same Session.

What is new is only that the *inputs* now include the query's own ranking. `reanchor_selected` is
unchanged in shape: keep the selected Session where it survives the filter, else take the top row,
else nothing. A row that stops matching does not leak its row number to whatever now occupies it.

`finder_cards`' doc and `reanchor_finder`'s are rewritten to say so, and `Shell::settle_finder`
carries a dated note distinguishing the two rules that were living in one paragraph: the
**read-ordering** rule (a gesture that opens the Finder refreshes first and anchors from the
refreshed view) stands untouched; the **row-order** rule is what retires.

**With no free text there is nothing to be relevant to**, so every row scores zero and the order is
newest-first — byte-for-byte the order the Finder has always had. That needs no special case: it is
what `sort_key` does when every score is zero. An undated row still sorts after every dated one,
for the reason it always did.

### The facet registry, as corrected

Five keys, closed: `state` (`st`, `s`), `harness` (`h`), `age` (`a`), `crypt` (`c`, `repo`),
`badge` (`b`). Aliases are unique across the whole registry.

**`in:` is dropped, not deferred.** Free text already spans the title, the folder and the user's
alias, so `in:title` narrowed a match that was never widened; its only future value, `body`, needs
a full-text index that does not exist. It re-enters the day one does, and `finder.toml` keeps its
former definition in a comment so that re-entry is an edit rather than a rediscovery.

**`crypt` is Catalog-wide.** `reconcile::crypt_title` is a total function of a path (plus `$HOME`
for the `~` case), so every Session in the Catalog has a Crypt title whether or not it has a Card.
Completion values may come from what is on screen; a *typed* value matches the whole Catalog.
Consequence, known and accepted: Raising such a match may mint a Crypt that was not there. That is
the correct outcome — the Session was always in that folder.

**`badge` keeps all eight values, each matching only rows that honestly carry it.** Six of the
eight — `shadowrealm`, `detached`, `contested`, `raised`, `worktree`, `lineage` — are facts
`reconcile` derives about a Card, and are therefore `false` on every Catalog-only row. Not because
such a row has no pane, but because agentlemancer has established nothing about one. The registry states
this itself (`BadgeFacet::only_on_raised_rows`) rather than leaving a user to infer it from empty
results.

**A bare age span means `<`.** `a:2w` is `a:<2w`, "touched in the last two weeks". The handover
listed `2w` among the values without saying which half of the line it kept. "Everything touched
recently" is the question people ask; "everything untouched for a fortnight" is the one they ask
with an explicit `>`. A row with **no age at all matches no age term**, positive *or* negated: an
unknown age is not evidence for either side of a span.

That rule has one visible consequence, ratified rather than patched around (2026-08-15): a bare
`a:` is the **widest span there is** — every row that *has* an age — and therefore still drops the
undated ones. It is the single place where "a trailing `key:` selects everything" is not literally
true, and the alternative would have been to carve an exception into the age rule so that one
half-typed keystroke could claim knowledge of a stamp that does not exist. Dropping the `?` rows
for one keystroke is a small flash; a wide age term that silently answered *for* rows with no age
would be the kind of quiet lie the whole facet registry is built to refuse.

**A registered key with an impossible value matches nothing**, and is drawn in `role.danger`. The
alternative — ignoring the term — would silently widen the result set and answer a question nobody
asked. `st:zebra` returning nothing, in red, is the honest answer.

**One rule for every closed-value key, no exceptions** (settled during the implementation review,
2026-08-15). `state:`, `harness:` and `badge:` all answer an unmatched value with `Unrecognized`;
an earlier draft let `badge:` answer with an empty selection instead, which meant `b:shrt` got no
results and no explanation while `st:zbra` got red — an inconsistency a user would feel and could
not have predicted. `crypt:` is the one key that can never be `Unrecognized`, and for a reason
rather than by exception: its values are open, so there is no list to be wrong against. The
**empty** value is a separate case, and the review corrected its wording too: it means the term
**constrains nothing** (`FacetValue::Any`), not "every value of that key". For `state:` and
`harness:` those are the same claim — every row has exactly one state and one Harness — but for
`badge:` they are not, because a row may carry *no* badge at all, and "all eight badges" quietly
dropped every untracked, unburied row the moment a user typed `b:`. That was a second, undocumented
exception to a rule the ADR said had exactly one; it is gone, and `a:` is once again the only one.
The test that let it through read the `FacetValue` and never asked which rows survived — the new one
asserts kept rows.

**And the rule is symmetric: an empty value constrains nothing, negated or not.** A first pass
applied `Any` only to the positive half, so `-b:` — a user who has typed a minus and a key and not
yet said what to exclude — read as "exclude everything" and emptied the list, which is the exact
mid-typing flash `Any` was invented to prevent, reappearing on the other side. The reason for the
rule is that an **unfinished term is not an instruction**, and that reason does not care about the
sign. `term_excludes` is where the carve-out lives, next to the negation it qualifies.

**`-` negates only a registered facet.** `-st:dead` is a negation; `--no-auto-start` and `-fix` are
words. The `-` is stripped only when what follows parses as `key:value` with a key in the registry.
Paths, branches and flags are full of leading hyphens, and a query surface that ate them could not
find its own CLI flags.

**An unknown key is free text and never an error.** `nonsense:value` is one word. So is a trailing
`key:` with no value yet — except that one selects *everything* for its key, because narrowing to
nothing while somebody is still typing makes the list flash empty on every facet.

### `enter` is state-dependent, and ADR-0005 is scoped rather than overruled

> **2026-08-15 (`ADR-0017`, Finder v2b)**: `enter` gained a third reading, and the rule below is
> scoped again by its own argument rather than around it. While a Session is **armed**, `enter`
> opens the pane picker; while the picker is open, it casts. Both are unambiguous for the reason
> this section gives: the ambiguity `ADR-0005` refused was a key that means two things *when the
> surface cannot tell which*, and an armed Finder can — the arming is the user having already said.
> Unarmed, everything below holds verbatim.


On a **Raised** row `enter` Jumps and closes: it has a Card, so it has a place to go. On any other
row it **Raises and stays open**, repeatable, with the selection left on the row that just earned
its badge — moving off it would hide the only feedback the keystroke produced. `esc` is the way out.

**"Raised" means the Card exists *and* the user has not buried it**, and both clauses are load
bearing. `derived` is this tick's argument, not this instant's: for one tick between a Bury landing
in `TrackingState` and the next `reconcile` dropping the Card, `derived` still names that Session.
A row drawn `Unknown · buried` whose key line offered `enter jump`, and whose `enter` then Jumped
into the pane the user had just put away, was exactly the window wave 31 closed for the *state*
(`finder_state`'s short-circuit) reappearing on the *verb*. One function answers it for both the
key and the label — `CatalogView::is_raised_now` — so a Finder cannot say one thing and do another.
Found by review after the wave shipped; the first implementation tested `derived` alone, and the
test that should have caught it had a fixture in which the buried Session had no Card at all.

ADR-0005's "`enter` is Jump and only Jump" gets a dated note scoping it to the **sidebar**, and the
note argues from that rule's own reason rather than around it. The argument that won in ADR-0005
was that a gesture meaning "go there" for a living Card and "start it here" for a Dead one is two
sentences wearing one key. In the sidebar every row *has* a Card, so both readings are available
and choosing between them would be a guess. In the Finder most rows have **no Card at all**: there
is no pane, no place a Jump could name, and exactly one thing `enter` can honestly mean.

The key line names the verb before it is pressed — a Finder that always said "raise" would be
offering to Raise a Session that already has a Card. Two whole strings per vocabulary
(`Phrase::FinderKeys` / `FinderKeysRaised`, and the scoped pair), never one string with a word
swapped (ADR-0015's grammar rule).

A Raise from inside an open Finder re-reads the Catalog, because the badge the keystroke earned
must appear on the row the user is still looking at, and nothing else re-reads it while the overlay
is open.

### The sort toggle

Two states, `match` and `age`. Default `match`. **Reset on every open** — a sticky sort is invisible
state, and a picker that silently remembers an order from ten minutes ago surprises. `ctrl-s` flips
it; so does a click on the indicator drawn in the title row, dim, right of the count.

**Offered only when there is free text.** With none, every row scores zero, both orders agree, and a
control that changes nothing is a control that lies. `ctrl-s` in that state is a spoken refusal
(`ActionOutcome::Unavailable`), not a silent no-op — wave 23's lesson.

Under `age`, the score is **dropped entirely** rather than demoted: "newest first" must mean newest
first, not "newest first among equally good matches".

The state lives on `UiState`, not inside `Overlay::Finder`. Recorded as a trade-off rather than
hidden: a variant field would have made "reset on open" structural — a new Finder value would be a
new sort, unarguable — and would have cost twenty-six existing test pins a mechanical edit to say
so. The reset has exactly **one** call site either way (`open_finder_with_scope`, which both `f`
and `F` funnel through), and `UiState` is where every other preference *of the surface* already
lives: the selection, the shake, the focus report. Between two openings the value is stale and
nothing reads it.

### The count: `n of m`

`find            12 of 340 · match ✕`. `m` is **the scope before filters**, so the count says how
much the query narrowed; measuring it after the query would make it read `n of n` forever. Dim.
Drawn only once the Catalog has actually been read — `0 of 0` over an unread Catalog would be a
number standing in for "we have not looked".

Layout is widths-only and shared by drawing and hit-testing, so a click can never toggle something
the screen did not draw. The sort indicator gives way first when the row is narrow, then the count;
`find` and `✕` are never crowded out.

The scrolled-off-the-top marker is **skipped**: the count already implies hidden rows. It joins v2c
if it is ever missed in practice.

### Ranking

Weights adopted verbatim: **400** title prefix, **300** title word-start, **200** title substring,
**120** branch substring, **80** repo substring. Highest weight wins per word — a prefix hit does
not also collect the substring weight for the same hit — and a row's score is the **sum over free
words of each word's best weight**, so a two-word query that both words answer outranks one that
only one does. Tiebreak: recent activity, then folded title, then the Catalog's own read order
(the sort is stable).

**Two undated rows do not alphabetize.** The third tiebreak declines a tie it has no standing to
break: two rows the Catalog gives no activity stamp for are already equal by every fact the sort
key holds, and "we do not know when either happened" is not an earned reason to reorder them. They
compare equal and fall through to the caller's **stable** sort, keeping the Catalog's own read
order — which is what `finder_cards` has promised since wave 23 and what
`the_finder_is_ordered_newest_first_and_files_every_undated_session_last` pins. The rule lives
inside `sort_key`, which blanks the title for an undated row, and **not** in a comparator written
out by a caller: `SortKey`'s whole contract is that field order *is* comparison order, and a caller
that disagrees with its derived `Ord` is a second authority on the answer. (Found by the
implementer, whose diagnosis was right and whose first fix was in the caller; moved here on
review.)

**Substring only.** A dropped-character fuzzy match cannot be highlighted honestly, and an
unexplainable hit costs more trust than the miss it saved. The hit spans are returned as byte
offsets into the **drawn** title and painted `role.match` over what was drawn — never instead of
it, so a span that fell inside truncated text is simply not painted. "What was drawn" is the
title's **own** cells, which is fewer than the card's: the age tag is right-aligned in the columns
beyond, and one shared `finder_title_width` is what stops a hit at the row's edge from painting
`role.match` over `5m` and claiming the query matched a number nobody typed. The offsets survive because
ASCII case folding is **length-preserving**; a full Unicode `to_lowercase` is not, and is not used.

Two honest gaps, stated rather than discovered later:

- **The rank table has no folder row.** A row kept only because the query matched its *folder*
  scores zero and sorts among the unranked. Free text filters on four haystacks; it ranks on three
  fields. The two sets differ, and the difference is visible in a test.
- **A hit on the drawn title that no haystack carries can score but cannot bring a row in**, and
  the same holds for the branch and the repo: the 120- and 80-weight rows can only ever apply to a
  row some haystack already kept. In practice a repository's name is nearly always inside the
  folder path that keeps it, and `crypt:` is the facet for asking the question directly — but a
  worktree checked out elsewhere is the case where the two genuinely part. Widening the filter to
  include the rank fields was considered on review and refused: the filter is exactly what
  `CatalogView::matches` has always promised, and widening it silently would change what an
  already-typed query means. Pinned by name
  (`a_word_carried_only_by_the_branch_or_the_repo_cannot_bring_a_row_in`) rather than left implied,
  because the first draft of its sibling test got this wrong.

### The query line's colours

`[finder.syntax]` adopted verbatim, through Wave A **role names** and never a literal colour: the
facet key is `role.facet`, a negation `text.dim`, a state value **that state's own colour** — so
the filter and its results agree by construction — a harness or Crypt value `text.secondary`, any
other value and free text `text.primary`, and an impossible value `role.danger`.

`tokenize` is a **second pass** over the same bytes `Query::parse` read, rather than something
`parse` returns. `parse` answers "what does this select" and runs once per keystroke over the whole
Catalog; `tokenize` answers "what colour is this" and runs once per frame over one line. Fusing
them would make the filter carry render data. Its contract — every non-whitespace byte in exactly
one ascending, non-overlapping, char-boundary-aligned run — is what lets the renderer walk the raw
string and the runs together and draw any uncovered byte unstyled rather than lose it.

### FinderCard enrichment: free data first, then a budgeted probe

Tracked rows get their branch, their Crypt and their live badges from what `reconcile` already
knows. **No new probes for them.** Catalog-only rows get two facts a probe can answer — does the
folder exist, and which repository is it in (`RepoRoot`, three-state) — under ADR-0013's pattern,
verbatim:

1. **Measure the gate before any process exists.** No Finder open ⇒ nothing planned, nothing spent.
2. **Only rows currently drawn.** The renderer answers which those are
   (`visible_finder_cards`, at the body height `finder_body_height` computes from the size the last
   frame *used* — the footer is one to three lines depending on its own wrapped text, so a height
   derived from the terminal alone is one or two whole cards out, measured as two rows planned
   against one drawn). A Catalog of four thousand entries yields about twenty.
2b. **And only rows with no Card.** Enrichment is for **Catalog-only** rows; a tracked row's
   branch, repository and Crypt already come free from `reconcile`, so probing its folder buys
   nothing and spends a budget the rows that need it are waiting for. QA falsified the first
   implementation live: a Raised row's folder was probed and the row wore `no crypt`. A tracked row
   now simply has no folder-existence fact and therefore no marker — the honest "nobody looked".
3. **Bounded twice** — `ENRICHMENT_PROBES_PER_TICK = 4` bounds how many probes a tick *starts*,
   and `ENRICHMENT_BUDGET_MILLIS = 200` bounds how long they may keep it. The second bound is not
   redundant: one probe is an `is_dir` plus, when that answers yes, a `git rev-parse` **per
   ancestor**, so a Session eight directories deep inside a non-repository costs eight process
   spawns for one folder. The count alone was never a time bound, and `ADR-0013` already said so
   for screen probing; this wave shipped the count without the clock and the review caught it. A
   tick that runs out stops where it is, and what it did not reach stays unrecorded — "nobody
   looked", exactly like a folder the cap deferred.
3b. **There is no rotation, and none is needed** (corrected 2026-08-15). A cursor was written here
   first, copied from `ADR-0013`, and then measured: it could never fire. Screen probing rotates
   because its eligible set does *not* shrink — an `Unknown` Card is still `Unknown` next tick, so
   without a cursor the same four panes would be read forever. This planner's eligible set shrinks
   **monotonically**, because every probe it hands out is cached for the life of the Finder and a
   folder is never asked twice. The deferred folders are simply the front of next tick's list, and
   every visible folder is answered within `ceil(n / cap)` ticks. The cursor was removed rather
   than documented: **the anti-starvation mechanism is the cache**, and a fairness knob that cannot
   move is a claim the code does not keep.
4. **Cached per folder for the Finder's lifetime.** The cache lives on `CatalogView`, whose
   lifetime *is* one opening of the Finder (the Catalog is refreshed on the gesture that opens it),
   so nothing has to remember to clear it.
5. A folder that is not there is **not** asked about with `git`: `git` cannot answer for a
   directory that does not exist, and recording `RepoRoot::Unknown` is "we did not ask" rather than
   a claim earned.

**Every unanswered probe is honestly no data.** No rank bonus, no facet match, no marker. `None`
never decays into `false`.

### The seam: a probe may not reorder anything under the caret

Probes land on a **tick**; the user types on a **keystroke**. A probe that changed the filter or the
ranking between two keystrokes would move the row under a caret that had not moved — the one thing
a picker may never do.

So facts land in **two stages**. `Enrichment::record` puts a fact in where only `all()` can see it;
`Enrichment::publish` makes it visible to `published()`. **Filtering and ranking read `published`;
a row's own second line reads `all`.** The shell publishes at the head of `on_key`, while the
Finder is open **and only when that keystroke changes what the query selects**
(`agentlemancer_ui::mutates_finder_query`) — before that keystroke's own re-anchor, so one keystroke
sees one set of facts. Never on a tick, and never on a key that merely moves the caret; the
paragraph below says why the second half of that is the load-bearing one.

The split is deliberate and is the honest reading of "never reorder under the caret": **order is
what the caret points into; what a row says about itself is news.** A gone-folder marker appearing
the moment agentlemancer learns it is the whole point of probing; a row silently changing places is not.
Both halves are pinned by tests.

**Which keystrokes publish** (corrected 2026-08-15, after review; the paragraph above is written as
corrected): only the ones that **change what the query selects** — a printable character, and
`backspace`. Not every key. The first implementation published on *any* keystroke while the Finder
was open, which satisfies "never on a tick" but is not what the rule says: `↓` is precisely the moment the caret is being aimed, so a
probe answered while the user was reading could still move the row they were stepping onto. The
Finder v2 plan's wording is the binding one — *a facet answered a tick late must never reorder results
under the user's caret* — and it is narrower than "never on a tick". A user retyping the query has
already given up the row they were on; a user pressing `↓` has not. `ctrl-s` is left out too, even
though it visibly reorders: it reorders by the user's own instruction, and folding a silent
fact-change into that keystroke would make the toggle look like it had done something it did not
do. The predicate lives in `agentlemancer_ui::mutates_finder_query`, in the crate that owns the key map,
so the shell asks rather than knows.

### The gone-folder marker

A visible row whose folder a probe reported missing wears a dim line-2 marker: necromancer
**`no crypt`**, plain **`no folder`** (`Phrase::FinderGoneFolder`). It outranks the standing badge
in the truncation order — `raised`/`buried`/`superseded` is a fact the sidebar and the Catalog
already state elsewhere, while "this folder is not there" is news about whether the row can be
acted on at all, and is stated nowhere else on screen.

**It is a marker, never a facet.** Filtering the whole Catalog by it would mean statting every row;
a facet that matched only what happened to be on screen would lie about its own reach. Recorded as
re-enterable the day a cheap Catalog-wide existence answer exists.

`folder_missing: false` covers two different facts on purpose, and both draw nothing: the folder is
there, or nobody has looked. A marker is a claim, and an unanswered probe is not evidence for one.

### Module placement: the query is core, the overlay is UI

`agentlemancer_core::finder` holds parsing, tokenizing, filtering, ranking, ordering, and the enrichment
cache and planner. `agentlemancer_ui` holds the join, the drawing and the keys.

Three lenses, named (`docs/PRINCIPLES.md`):

- **Pure Core, Imperative Shell.** A query is a total function of a string; a row's keep/score is a
  total function of that query and some facts. Neither needs a terminal, a frame, or a clock, and
  neither may ever acquire one. The probe *planner* is pure for the same reason `screen::plan_probes`
  is; only the `is_dir` and the `git` walk are the shell's, and both already existed there.
- **Module Boundaries Are Task Boundaries.** "Change what `st:` means" is one task. Before this
  wave it would have been three files in the UI crate.
- **Naming & vocabulary.** The words a query is written in — the five Card states, the two
  Harnesses, the eight badges, the Crypt — are the core's own domain enums. Parsing `st:waiting`
  into `CardState::Waiting` anywhere else would put a second authority on state names beside
  `crate::lexicon`.

The cost, stated: a second shape beside `FinderCard`. `RowFacts` is what is *matched* (four
haystacks, a Crypt title, a branch, a repo, a state, a harness, eight badges, an age);
`FinderCard` is what is *drawn*. They genuinely differ, and the UI builds one from the other plus
enrichment in the one join site that already existed.

## Honest negatives

- **`CatalogView::matches` changes meaning for multi-word queries.** It used to treat the whole
  query as one substring; it is now AND across words, and facet tokens are parsed out of it rather
  than matched as literal text. A single-word query is byte-for-byte what it always was. Recorded
  here because a saved query could read differently, and because "the free-text stage" is now what
  that method *is* rather than what it does.
- **The sort is not structurally reset.** It lives on `UiState`; a future second Finder-opening
  path that forgets `reset_finder_sort` would inherit a stale order. One call site and one test
  stand between that and a user. The variant field that would have made it unarguable was priced at
  twenty-six test-pin edits and judged not worth it — stated so that a later wave can overturn the
  price rather than rediscover the reasoning.
- **`repo` for a Raised row is the Crypt's title, not a probe's answer.** For a worktree that *is*
  its repository, which is the case the 80-weight row exists for; for anything else the two agree.
  A Raised row is never probed, so the two sources never disagree within one row.
- **A Raise from inside the Finder costs the enrichment cache**, because the refresh it triggers
  builds a new `CatalogView`. A Raise changed the world, so what was probed about it is re-earned.
  Cheap in practice (four folders a tick, twenty visible rows) and honest in principle.
- **The marker and the ordering read from two different generations within one frame.** That is the
  seam, deliberately, and it is the one place this wave shows a user two ages of the same cache. The
  alternative — one rule, everything frozen — would mean the gone-folder warning never appearing to
  a user who stops typing, which is exactly the user it is for.
- **`age` has no absolute form.** `a:<2026-08-01` is not a thing. The Catalog carries relative ages
  and the rows draw relative ages; a query surface that accepted a date would be the only place in
  agentlemancer that spoke in absolute time.
- **Ghost completion is absent**, so a user must know the registry to use it. `?` does not list the
  facets. That is v2c, roadmapped, and named here so it is not mistaken for an oversight.
  *(2026-08-22: closed by `ADR-0018` — the ghost draws after the query, `tab`/`→` accept, and a
  bare registered `key:` swaps the key line for a value hint.)*
- **`ctrl-s` is not in `KEY_HELP`.** It was added there and then taken out again, and the reason is
  worth the sentence: `KEY_HELP` is the *sidebar's* map, and no other Finder-only key is in it
  (`enter raise`, `backspace widens` live on the Finder's own key line). Adding one pushed the
  overlay past the pin that says every entry fits whole in 54 rows at 40 cells — a real readability
  budget, not an arbitrary number. Discoverability rests on the dim, clickable indicator drawn in
  the title row; v2c's key hints are where a Finder-local key list belongs if one is wanted.
  *(2026-08-22: v2c landed value hints on the key line (`ADR-0018`); a Finder-local key list did
  not land and remains unclaimed.)*
- **The plain vocabulary is still unverified in a running sidebar** — ADR-0015's own honest
  negative, unchanged by this wave, which adds five phrases to it.

- **`CatalogView::matches` has no production caller.** `finder_cards` builds full `RowFacts` and
  calls `evaluate`, which is the single authority. `matches` is that same evaluator projected onto
  a bare `CatalogEntry`, and it is kept for two reasons: `catalog-search.feature`'s "Search matches
  titles, aliases, and paths" scenario is stated in its terms, and its tests are where the haystack
  rule is pinned. It is a *specification surface*, and its doc now says so rather than letting a
  reader infer a call graph that does not exist.
- **`Enrichment::publish` returns nothing.** It used to answer "did anything become visible", which
  no caller ever had a use for: the shell re-derives the rows every frame regardless, so there was
  no re-rank to skip. A return value nobody reads is a claim nobody checks.
- **The query line's `> ` prompt is drawn unstyled.** `[finder.syntax]` has a row for every
  coloured run of that line and none for the prompt; the first implementation dimmed it, which was
  an invented role assignment. A design system's silence about a glyph is not a licence to pick a
  colour for it.
- **`finder_cards` runs three to four times per tick with the Finder open** — once for the draw,
  once for the shell's probe planning, and once per key or click that re-anchors. It is a linear
  scan over the Catalog with a per-row `evaluate`, so it is cheap in absolute terms, and it is
  deliberately *not* cached: a remembered row list is exactly the staleness hazard this wave's seam
  exists to prevent, and every caller deriving it fresh from one function is what makes "the row a
  click lands on and the row `enter` acts on are one row" true. Recorded as a named gap rather than
  optimized: if it ever matters, the fix is a per-frame memo keyed on the same inputs, not a field.

## Known gaps

- **No Catalog-wide existence facet.** See "the gone-folder marker". Re-enterable.
- **The sidebar's Crypt header does not know its folder is gone**, while a Finder row in the same
  folder can say so. That asymmetry is real, it is now visible to a user, and it is **undecided**:
  the sidebar has no probe and inventing a second marker for it would mean statting every Crypt
  every tick, which is exactly the cost this wave refused for the Catalog. Recorded rather than
  patched. Do not add a sidebar marker without deciding what pays for it.
- **`finder_frame_size` describes the previous frame.** The shell plans probes against the size the
  last frame was drawn into, so a resize costs one tick of probing the wrong rows. Bounded, self-
  correcting, and the only honest thing a remembered size can be.
- **A worktree checked out beside its repository** is still outside a folder-based `FinderScope`
  (`FinderScope::contains`' own recorded gap) and is now also outside its `crypt:` value, for the
  same reason: the Catalog carries no repository probe. The enrichment probe *could* answer it for
  visible rows, which is exactly the kind of on-screen-only answer this ADR refuses to build a facet
  on.
- **The rank table has no `body` row**, because there is no full-text index. `finder.toml` keeps the
  row commented out; `in:body` re-enters with it.
- **`gent doctor` gains no Finder census.** There is nothing to print: the Finder is not open while
  `doctor` runs, and the enrichment cache does not outlive it. If a later wave persists anything
  about the Finder, that decision brings a census with it.
- **The e2e journeys do not drive the query surface.** `gent-qa`'s vocabulary needs typing a query,
  reading the count line, and toggling the sort before the QA adversary can reach it; that is
  recorded as required work.

## Consequences

- `agentlemancer_core::finder` is a new module; `agentlemancer_core::reconcile::crypt_title` and
  `HarnessKind::short_name` become `pub` (the latter with `theme::harness_symbol` delegating to it,
  so a user who reads `cc` on a row can type `h:cc` and find it).
- `Phrase` gains five variants and every exhaustive match on it breaks until they are answered —
  that breakage is the todo list, as designed. The sort indicator's two entries read `match`/`age`
  in the necromancer column and `best`/`newest` in the plain one: the necromancer column names the
  sort *key*, the plain column names the *answer*, which is what a reader of that vocabulary is
  actually asking for and what an existing pin (`the_plain_column_actually_differs_where_the_wave
  _says_it_does`) requires of every `Phrase`.
- `FinderCard` gains seven fields, `CatalogView` gains two, `CatalogView::from_catalog` gains a
  `home` parameter, and `finder_cards`/`finder_card_at` take the sort. Every existing test pin that
  moved, moved mechanically and says the same thing it always did.
- `Shell` gains a probe cursor and the height of the last frame it drew, and one call each in
  `pass`, `on_key` and `redraw`. Nothing new is persisted; nothing new is written to disk.
- `UiState` gains `finder_sort`/`set_finder_sort`/`reset_finder_sort`.
- Nothing about this wave is configurable. There is no switch for the query surface, because the
  empty query is the old Finder exactly, and there is no switch for the probes, because a tick with
  no Finder open spends nothing at all.
