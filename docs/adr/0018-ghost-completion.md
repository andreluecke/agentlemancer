# ADR-0018: Ghost completion

**Status**: Accepted

The Finder's query line gains a **ghost**: dim, advisory text drawn after what the user typed,
accepted with `tab` or `→` and never inserted until then. And while the caret sits on a bare
`key:`, the key line becomes a **hint** naming what that key accepts. Together they close
`ADR-0016`'s own honest negative — *"ghost completion is absent, so a user must know the registry
to use it"* — which is the last thing `crates/agentlemancer-ui/design/finder.toml`'s
`[finder.complete]` block asked for and the last thing the Finder v2 plan's cut named.
Decided 2026-08-22. Scope is **v2c** only.

## Context

`[finder.complete]` is seven lines of a handover written on **2026-08-12**, before v2a existed and
long before v2b did. v2a audited the rest of `finder.toml` against the code and recorded six
mismatches in the file itself; this block was deliberately left un-audited, because it was a later
wave's. This ADR is that audit, and then the decisions it forced.

The block, verbatim:

```toml
[finder.complete]
ghost        = "text.dim, after the caret, advisory"
accept       = ["tab", "right"]      # and nothing else
enter        = "acts on the selected Card, never accepts a ghost"
cycle        = "tab past the ghost; shift-tab back"
keys         = true                  # "st" ghosts "ate:"
expand_alias = false                 # you typed the short form on purpose
hint_line    = "while the caret sits after a key: with no value yet"
```

### The audit: twelve measured gaps

Each was checked against the code as it stands after v2a and v2b, not against the design.

| # | Gap | Ruling |
|---|---|---|
| A1 | **There is no caret.** `handle_finder` pushes a `Char` and pops on `Backspace`; there is no cursor position, no left/right movement, no insertion mid-line. "After the caret" is therefore trivially "at the end of the line". | **Adopted as written, because the two coincide today.** v2c does **not** introduce a line editor — that is `[finder.query]`, still unimplemented and still honestly labelled so. |
| A2 | **`right` is unbound today** (`_ => KeyOutcome::Ignored`), and so is `tab`. Both are free, but binding `right` to *accept* spends the key a line editor would want for *move-right*. | **Adopted**, and forward-compatible: the readline/fish convention is that `→` at end-of-line accepts and `→` mid-line moves. Should `[finder.query]` ever land, this binding narrows rather than moves. |
| A3 | **`cycle` contradicts `accept`.** `tab` cannot both take the ghost and step past it to the next candidate. | **Rejected**, with a reason of its own — see "There is no candidate ring" below. `shift+tab` arrives as `KeyCode::BackTab` and stays unbound. |
| A4 | **The block never says whether values complete**, only keys (`keys = true`). | **Ruled: both.** Keys, and the closed value sets of `state`/`harness`/`badge`. |
| A5 | **`crypt` and `age` have no closed value set.** `finder.toml`'s `crypt` facet says "completion values may still come from what is on screen", which would make the candidate set depend on scroll position and the current filter. | **Neither ghosts a value.** A screen-derived candidate set is exactly the on-screen-only answer `ADR-0016` refused to build a facet on, and it would make the completion function depend on a view. Recorded as re-enterable with its condition: a **Catalog**-derived set of Crypt titles would be honest; a screen-derived one is not. |
| A6 | **The empty-value rule was not considered.** v2a decided `st:` constrains nothing; the block does not say what it *suggests*. | **It suggests nothing**, and not as a special case: every value of the key is still standing, so their common prefix is empty. The hint line is what speaks there. |
| A7 | **The `-` negation prefix is not mentioned at all.** | Stripped before completing, exactly as `Query::parse` strips it. `-st` ghosts `ate:`; `--no-auto-start` ghosts nothing. |
| A8 | **v2b's armed banner did not exist** when the block was written. While armed, the Finder is fully usable and the key line carries news. | Ghost draws normally; the **hint** yields (precedence below). |
| A9 | **v2b's picker mode did not exist.** It replaces the body and makes the query uneditable. | Falls out structurally: `draw_target_picker` returns before `draw_query_line`, and `handle_target_picker` binds neither accept key. Pinned anyway. |
| A10 | **`expand_alias = false` is ambiguous** — it could forbid ghosting `ate:` after `st` (which *is* the canonical key) or forbid rewriting `st:` into `state:`. | Read as the second. `st` ghosting `ate:` is the block's own worked example one line above; nothing ever rewrites a colon'd alias. |
| A11 | **Aliases cannot always be ghosted**, because a ghost is a suffix: `rep` is not a prefix of `crypt`, so no suffix turns one into the other. | **Aliases are not ghost candidates at all** — see the asymmetry below. They *do* earn a hint line, because a hint names a key rather than extending a string. |
| A12 | **The hint line has nowhere to go.** The Finder's key line is one row and the **unscoped** one already reads `enter raise   ctrl-t cast   esc cancel` — 38 of 40 cells. (The *scoped* variants are 43 and 44 cells and have truncated at 40 since v2b; that is a **pre-existing** fact this wave neither caused nor fixes.) | The hint **replaces** it, under a stated precedence. `badge`'s eight values do not fit and are truncated. |
| A13 | **Does a ghost recolour the text it completes?** Raised during implementation: the contract's own first draft expected `st` to draw in `role.facet` once a ghost completed it to `state:`. | **No** — see "A ghost never recolours what was typed" below. The typed text keeps the colour its *parsed* meaning earns. |
| A14 | **What happens when the query matches nothing?** Neither the block nor the first contract said. | Both the ghost and the hint still speak: neither reads the row list. Pinned deliberately, because it is the case completion is worth the most in. |

### The one open v2b defect, checked

Scope item 2 was to sweep for QA surfacings recorded but unfixed. **There are none in the Finder**.
Every v2b QA finding (B1 the costless predicate, B2 the untouched-pane cast, B3 the disarm-on-refusal,
B4 the Portal words) is fixed and pinned; v2a's one QA finding (a Raised row wearing `no crypt`) is
fixed. Q4 (a cast's banish notice being overwritten by the next footer) was closed as a decision, not
a defect. The single genuinely-open item is **`MuxError` prose being untiered and unrouted**, which is
a named ADR-0017 deferral with its own future patch, is not a Finder defect at all (it reaches every
port failure), and is explicitly out of this wave's scope.

## Decisions

### The ghost is drawn, never inserted — and that is what makes it safe

`agentlemancer_core::finder::ghost(raw) -> Option<String>` is a pure function of the typed string and the
closed registry. It never sees a row, a Catalog, a frame or a clock. `render` draws its result after
the query's own last byte; `Overlay::Finder`'s `query` field is untouched until an accept key is
pressed.

That is not a stylistic preference. `finder_cards` is called on `query`, which the renderer does not
own and cannot change, so **"a suggestion can never reorder the rows"** is structural rather than a
promise. `ADR-0016`'s rule — *a fact answered a tick late must never reorder results under the user's
caret* — is here read as its stricter sibling: **a guess must never reorder them at all.**

### The rule: longest common prefix, or nothing

Take the last whitespace-delimited token, strip one leading `-`, then:

- **No colon yet** — candidates are the **canonical keys**, case-folded prefix. The ghost is their
  longest common prefix beyond what was typed, plus a `:` only when exactly one candidate survives.
- **A colon after a registered key** — candidates are that key's closed value set, same rule, no
  colon to add. `crypt` and `age` have no set and so ghost nothing.
- **Anything else** is free text and ghosts nothing.

Everything the audit worried about falls out of that one rule rather than being handled:

- `st:` ghosts nothing (five candidates, empty common prefix) — A6.
- `b:s` ghosts nothing (`shadowrealm` and `superseded` agree on nothing past the `s`).
- `st:zebra` ghosts nothing (no candidates) — and the token is already `role.danger`, so a
  suggestion on top of red would be two answers to one question.
- An empty query ghosts nothing (all five keys, empty common prefix).
- `c:` and `a:` ghost nothing (empty candidate set) — A5.

### A ghost never recolours what was typed

A ghost is drawn in `text.dim` and changes **nothing** about the cells before it. With `st` typed
and `ate:` ghosted, the `st` still draws as free text — not as a facet key — even though accepting
would make it one.

The reason is `tokenize`'s own contract, which predates this wave: the colours *"mirror
`Query::parse`'s own classification of the same token exactly, so the filter and the colours can
never disagree about what a token **is**"*. With `st` typed, `Query::parse` yields a **free-text
word**, and the rows on screen are the ones matching the word "st". Painting it as a facet key
would have the query line claim a filter that is not running — the palette asserting a state the
query does not have.

It is also this wave's own rule seen from the palette's side. The ghost is *drawn, never inserted*;
recolouring the typed text would be the ghost inserting itself into the **meaning** of what the
user typed, one keystroke before they agreed to it. Where the typed text genuinely is a facet the
colours say so immediately — `st:w` draws `st:` in `role.facet` and `w` in Waiting's own colour,
with `aiting` still dim behind it. The colours follow the parsed query; the ghost follows the
registry; neither borrows the other's authority.

Recorded because the first draft of this wave's own test suite asserted the opposite, and a
contract that quietly changed its mind is worth less than one that says which way it went and why
(A13).

### There is no candidate ring, and `cycle` is rejected

Cycling needs a selected index, a wrap-around, and — the part that decides it — an **on-screen count**,
because a user cycling through candidates they cannot see is guessing at a set. `n of 7` in a
forty-cell title row that already carries `find`, `12 of 340`, `match` and `✕` is not available, and
inventing invisible state is exactly what this project refuses (`ADR-0016` reset the sort on every
open for the same reason).

The common-prefix rule is the alternative that needs no ring: it suggests exactly as far as agentlemancer
is *certain*, and stops. Its accepted cost, stated rather than discovered: **`b:s` teaches nothing**,
where a ring would have offered `shadowrealm` first. The rows below are the answer there — they
already list both.

### Aliases hint, but never ghost

The asymmetry is the shape of each answer, not an oversight:

- A **ghost is a suffix** of what was typed. `rep` → `crypt` is a rewrite, not a suffix, and a
  completion that sometimes replaced characters the user typed would be a very different feature.
- A **hint names a key**. `repo:` names `crypt` perfectly well, so `hint_key` honours every alias.

So `st` ghosts `ate:` (the canonical key, which `st` *is* a prefix of), `rep` ghosts nothing, and
`repo:` gets `crypt`'s hint. `expand_alias = false` survives intact: nothing ever rewrites `st:` into
`state:` — A10, A11.

### The hint line, and the precedence it sits in

`hint_key(raw)` answers when the last token is a registered key, a colon, and nothing else. The key
line then draws that key's values instead of its usual clause. The precedence is stated once, in
`draw_finder`:

> **picker → armed → hint → key line**

The hint is offered only while nothing is armed and nothing is being picked, because in both of those
states the key line is carrying *news* — what `enter` and `esc` now do — and a list of the values `b:`
accepts is not news. That makes it impossible for a hint to hide the armed banner's instructions,
structurally rather than by care (A8, A9).

**And the hint can never hide a true instruction even in the states where it does draw** — a
stronger argument than the one above, found in review and worth keeping because it does not depend
on a judgement about what counts as news. A hint requires a **non-empty** query ending in `key:`.
The one clause the key line carries that the hint could displace is `backspace widens`, and that
clause is only *true* on an **empty** query — `backspace` on a non-empty one deletes a character
and widens nothing. So the moment a hint can appear is exactly a moment that clause would have been
lying. The two are structurally disjoint, and neither the necromancer nor the plain key line loses
a word that was true when it went.

### The query language is not translated; only prose about it is

`hint_values(key)` returns the registry's own words — `dead busy waiting idle unknown`, `cc oc`, the
eight badges — **identical in both vocabularies**. `st:waiting` is spelled `st:waiting` under
`[lexicon] words = "plain"` too, because those are input tokens `Query::parse` has to recognize, not
words a surface chose. Translating them would teach a query the parser refuses.

`ADR-0015`'s grammar rule still binds everything that *is* prose: `age` and `crypt` have no list, so
each gets `Phrase::FinderHintAge` / `Phrase::FinderHintCrypt` — a whole sentence per vocabulary,
written out at the table, never one sentence with a word swapped. The three age spans inside the
first are query tokens and are identical in both columns on purpose; what differs is the clause
explaining a bare span ("bare means within" / "bare means newer than").

### This surface cannot refuse, so no shake is wired to it

`tab` with no ghost is `KeyOutcome::Ignored` — the answer `z` gets — not a shake and a sentence.

A refusal is for a gesture whose intent was clear and could not be honoured. There is no offer to
decline here: the ghost was not on screen. A key that nudged the list every time it found nothing to
do would fire on the empty query, on every free-text word and on every ambiguous prefix, which is
most of the time a Finder is open — and there would be no refusal to *write*, because nothing was
refused. Recorded here explicitly, because the wave brief's standing rule is that a new surface which
**can** refuse must have shake wired at draw, decay, and every driver: this one cannot, and this
paragraph is why.

### A ghost is not an escape layer

`escape_layer` is untouched. A ghost is a pure function of the query text: there is nothing to arm,
nothing remembered, and therefore nothing for `esc` to peel. A "dismiss" would mean remembering a
dismissal — invisible state — and the very next keystroke would have to decide whether to un-dismiss
it. A user who does not want the suggestion keeps typing, and it shrinks to nothing the moment they
diverge from it.

`enter` is likewise untouched: it does what `ADR-0016` (and, while armed, `ADR-0017`) says it does to
the row under the cursor, and never accepts a ghost — `finder.toml`'s own line, adopted verbatim.

### The accept keys publish enrichment, unconditionally

`mutates_finder_query` gains `Tab` and `Right`, answering `true` even when there was no ghost and the
query is therefore unchanged. That is deliberate and has precedent: `Backspace` has always answered
`true` on an empty query with no scope to drop, and `ADR-0017` already recorded a printable key
answering `true` while the picker ignores it. The function is asked *before* the keystroke is handled
and answers what a key **means**, not what it turned out to do; splitting that would mean handing it
the query as well as the key, at seven call sites (one production — `run::Shell::on_key` — and six
in tests), to change nothing a user can see.

### The pure/impure split

**Pure (`agentlemancer_core::finder`)**: `ghost`, `hint_key`, `hint_values`. No view, no state, no clock —
which is what lets the whole rule be pinned by an integration test with no fixture at all.

**Impure (`agentlemancer_ui`)**: `draw_query_line` appends the ghost in `text.dim`, sharing the line's own
`remaining` budget so it is clamped to the query line's cells and is what gives way first as the
line fills (`ADR-0016`'s clamping rule — what the user typed outranks what agentlemancer guessed; it
gives way to a lone dim `…` rather than to nothing, which is the honest negative below);
`finder_value_hint` turns a key into a line; `draw_finder` owns the precedence; `handle_finder` binds
`tab`/`→` to `accept_ghost`, which appends and routes through `reopen_finder` like every other query
edit, so the selection re-anchors by identity exactly as if the characters had been typed.

## Lenses (`docs/PRINCIPLES.md`)

- **Never lie about state.** The ghost suggests only as far as the registry is certain; where two
  candidates disagree it says nothing rather than picking one. Its only permitted failure direction
  is to under-suggest.
- **Pure Core, Imperative Shell.** A completion is a total function of a string and a closed
  registry. Putting it anywhere else would have let it see the rows, and a completion that can see
  the rows is a completion that can reorder them.
- **Module Boundaries Are Task Boundaries.** "What does `st:` accept" is one question, and
  `hint_values` is now the one place the parser and the hint line both read it from — the drift test
  runs every registered value back through `Query::parse`.
- **Boring Tech First.** Longest-common-prefix completion is what readline has done since 1989. No
  ring, no state machine, no fuzzy matcher.

## Honest negatives

- **`b:s` teaches nothing.** Two candidates, no shared remainder, no ring to cycle. Accepted, above.
- **Aliases never ghost.** `rep` suggests nothing, though `repo` is registered. The ghost teaches the
  canonical registry; a user who already knows the short form does not need teaching.
- **`crypt` and `age` complete no values.** The first is re-enterable the day a Catalog-derived (not
  screen-derived) Crypt-title set exists; the second has no set to derive.
- **Free text never completes.** A title-derived ghost would promise a result rather than teach the
  registry, and the rows below already say what matches.
- **The `badge` hint is truncated at forty cells.** Eight names do not fit. It is cut by the same
  `truncate` every other line uses rather than solved by inventing a second, shorter badge vocabulary
  that would not match what a Card draws.
- **The key line says nothing about `tab`.** There are no cells: `enter raise   ctrl-t cast   esc
  cancel` is 38 of 40, and `ctrl-s` was already excluded from `KEY_HELP` on the same budget
  (`ADR-0016`). Discoverability rests on the ghost itself, which is the fish/zsh idiom a terminal
  user already reads. A Finder-local key list, if one is ever wanted, is where this belongs.
- **`tab` with no ghost still publishes enrichment**, and can therefore rerank rows on a keystroke
  that changed nothing visible. Identical in kind to `backspace` on an empty query, and the reason is
  the same: the gate answers what a key means. Named rather than papered over. **And `→` is the
  first arrow key that publishes**, which sits in real tension with `ADR-0016`'s own sentence that
  "`↓` is exactly when the caret is being aimed". The tension is in the *shape* of the key, not in
  the rule: `↓` aims the caret at a row and `→` edits the query, and this wave is what made an arrow
  mean the second thing. Anyone reading that sentence and reaching for "arrow keys do not publish"
  as the rule will be wrong; the rule is and remains *keys that edit the query publish*.
- **At exactly one spare cell the ghost is a lone dim `…`.** `truncate` spends its last cell on its
  own mark, so a ghost with one cell of room draws the same glyph the query line uses for "your own
  text was cut". The colour still separates them — the mark is `text.dim`, the typed text is not —
  but that is a weaker signal than a different glyph would be. Left as it is: suppressing it would
  mean the ghost knowing `truncate`'s internals, and the ambiguity costs one cell on a line that has
  already lost everything else.
- **A ghost gives no colour preview.** `st` looks like the free text it currently is, right up to
  the keystroke that makes it a facet — so the query line briefly looks plainer than a user who
  already knows what they are typing might like. That is the honest direction, and A13 is the
  reasoning; a preview would mean the colours describing a query that is not running.
- **The plain vocabulary is still unverified in a running sidebar** — `ADR-0015`'s own standing
  negative, unchanged by this wave, which adds two phrases to it.

## Known gaps

- **The scrolled-off-the-top marker is not built.** The Finder v2 plan's own condition for it was *"if
  missed in practice"*, and no miss has ever been reported: the title row's `n of m` already implies
  hidden rows, and the count is what a user reads to know there are more. Skipped deliberately, and
  **still re-enterable** — this paragraph is the record so re-entry is an edit rather than a
  rediscovery.
- **There is still no caret.** `[finder.query]`'s line editor — wrap, scroll, `continuation`,
  `scrolled_marker`, `long_token` — remains unwritten and remains honestly labelled so in
  `finder.toml`. Completion works at the end of the line because that is the only place there is.
- **No new e2e journey.** Ghost completion involves no mux, no process, no file: it is one pure
  function and one overlay, driven end to end by the render tests. `gent-qa` needs **no new
  vocabulary** either — `tab` and `right` are already in its keyspec table (`KEY_NAMES`), so the QA
  adversary can reach this surface today with the instruments it has.
- **`gent doctor` gains no completion census.** Nothing is persisted and nothing outlives the
  keystroke, so there is nothing to print — `ADR-0016`'s answer for the query surface, unchanged.

## Consequences

- `agentlemancer_core::finder` gains three public functions; nothing existing changes shape.
- `Phrase` gains two variants (`FinderHintAge`, `FinderHintCrypt`) and every exhaustive match on it
  breaks until they are answered — the todo list, as designed.
- `agentlemancer_ui::render` gains `finder_value_hint` (public, so the hint can be pinned by name) and one
  branch in `draw_finder`'s key-line match; `draw_query_line` gains one clamped draw.
- `agentlemancer_ui::input` gains one arm in `handle_finder`, one private `accept_ghost`, and two key
  codes in `mutates_finder_query`.
- Nothing is persisted and nothing is configurable. A Finder whose user never presses `tab` behaves
  byte-for-byte as it did before this wave **except for the dim suffix and the hint line** — and the
  hint needs no keystroke of its own: typing a colon after a registered key is enough to replace the
  key line. Both are the wave; neither is opt-in.
