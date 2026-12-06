# ADR-0015: The lexicon

**Status**: Accepted; amended 2026-10-29: the theme mode chooses the words ([ADR-0051](0051-presentation-theme-mode.md)), and since ADR-0051's amendment of 2026-12-03 the `[lexicon]` key is no longer read

> 2026-12-03, moved from CONTEXT.md: **Hidden** is the same word in both vocabularies, and it overlaps plain mode's
> `hidden` for **Bury** on purpose; "cloak" is a candidate necromancer word for later. This record's body is left as
> written.

agentlemancer gains a **lexicon**: one two-column table from which every user-facing word is drawn, and
one config key (`[lexicon] words`) that picks the column. The left column is the necromancer
vocabulary agentlemancer has always spoken and renders **byte-for-byte** as it does today; the right
column is boring words for the same things — start, resume, go to, bring here, quit, hide, show,
folder, parked. Nothing else moves: identifiers, CONTEXT.md's canon, `state.json`, the hook wire
format and the `gent` subcommand names are untouched, and `[lexicon]` joins `[theme]` as the second
**cosmetic table**, which degrades rather than refuses. Decided 2026-08-13.

## Context

The roleplay is load-bearing. "Resurrect" says something "resume" does not — that the thing coming
back was gone, and that agentlemancer is the one bringing it back — and the vocabulary is why this
project's domain model is as sharp as it is. CONTEXT.md's Avoid lists exist because a word chosen
carelessly costs a design decision two waves later.

It is also, for some users on some screens, the wrong register. The author put it plainly:

> "In the long run I imagine that agentlemancer gets a config toggle for roleplay or using boring
> corporate and tech words like 'agent', 'call' and 'jump' etc… So we should keep maintaining our
> glossary. Might come in handy one day to have a simple 'translation table' that becomes just a
> config parameter."

Two things in that are worth separating. The first is the toggle. The second — and this record
argues it is the more valuable of the two — is that **maintaining the glossary already produces
the table**. CONTEXT.md has one entry per concept, each with a definition and an Avoid list. Adding
one line per entry turns a glossary into a translation table, and the code that reads it is small
because the hard work (deciding what each thing *is*) was done years of waves ago.

The reason this is a wave rather than a footnote is grammar. A vocabulary toggle implemented as
word substitution produces sentences like "cannot Go to X: it is Dead, with no live pane to go to
to" — and the type system cannot see it. What can be made structural is *where* a word may be
substituted at all.

## Decisions

### Two tiers, and a rule about the boundary between them

`agentlemancer_core::lexicon` holds two closed enums, each answering with a `Pair { necromancer, plain }`:

- **`Term`** — one variant per canonical CONTEXT.md entry (plus the lower-cased badge spellings,
  which are one concept drawn two ways). A `Term` is rendered where a **bare word** is drawn: a
  badge, an action label, an overlay title, a state word.
- **`Phrase`** — a fixed multi-word display string, stored whole in both vocabularies. "no Raised
  Sessions" does not become "no shown Sessions" by swapping a word; it becomes "no sessions
  shown".

**The rule: nothing is ever assembled by substituting a `Term` into a shared sentence template.**
A rendered sentence that names a domain word — every `RefusalReason`, every `ConfirmationReason`,
every success line — is written out once per vocabulary, whole, at the site that renders it, under
an **exhaustive `match` on `Words`**. A third vocabulary would not compile until every sentence had
answered for it.

That leaves the sentences beside their own `RefusalReason` variants rather than in the lexicon
module, and the reason is not inertia. Those sentences interpolate a Session reference, a folder, a
state; holding them centrally would mean holding format *templates*, which is a template language
with none of a template language's checking — and it would separate each refusal's two renderings
(`Form::Full` and `Form::Compact`, written side by side precisely so they cannot drift) from the
variant that explains why the refusal exists. The table holds words. The sentences stay where their
reasons are, and the module doc says so, once.

### A missing plain word is a compile error, not a fallback

`Pair` has two required fields. There is no `Option`, no "falls back to the necromancer column",
and no empty string: an entry added without a plain wording does not compile, at the line where it
was added. The rows are written as `(necromancer, plain)` tuples so `cargo fmt` keeps one row per
line — a table whose rows are four lines tall is not a table anybody reads across — and the arity
is the same guarantee the struct's two fields are.

**The default is the strongest kind of default available: choosing it changes nothing.** The
necromancer column is what every surface renders today, byte for byte, which is why every existing
test and every e2e pin holds untouched. That is not a convention this record asks a reviewer to
respect; it is what makes the routing wave provably behaviour-preserving.

### CONTEXT.md is the table, and a test says so

Every `**Heading**:` entry gains a `_Plain_:` line beside its `_Avoid_:` line. The canon does not
change — the heading is still the word this project thinks in and spells its identifiers with — and
the new line is labelled as what it is: a *display* term.

`lexicon::tests::context_md_names_every_plain_word` parses CONTEXT.md (compiled in with
`include_str!`, so a rename fails the build rather than silently skipping the check) and asserts the
two agree **in both directions**: every entry carries a `_Plain_` line, that line lists exactly this
module's plain words for that entry in `Term::ALL` order de-duplicated, and no `Term` names an entry
CONTEXT.md does not have. A doc-comment cross-reference was the alternative and was rejected: the
whole failure mode this wave is exposed to is two files that agree on the day they are written.

### `[lexicon]` is cosmetic, and "cosmetic" is now a boundary rather than a list

ADR-0014's QA round 2 carved `[theme]` out of Fail at Startup, for a measured reason: `docs/wezterm.md`'s
own setup exec's agentlemancer into the pane it occupies, so a `ConfigError` on a typo'd theme name did
not print a message — it closed the pane agentlemancer was meant to be watching from, taking the error
with it. **A default palette does not look broken, and a dead sidebar observes nothing.**

`[lexicon]` has exactly that shape — a default vocabulary does not *read* broken — so rather than
adding a second special case, the carve-out is restated as a **kind**:

> A table qualifies when the whole of its effect is which words and colours reach the screen, so
> that ignoring it costs a preference and nothing else.

`[arrivals]`, `[portal]`, `[programs]` and `hints` do not qualify, and the boundary says why rather
than merely where: each of them changes what agentlemancer *does* — where a pane lands, whether it draws
into somebody else's terminal, what it exec's, how much it says — and silently substituting a
default for any of those would be agentlemancer acting on a config the user did not write. Those keep
strict Fail at Startup, unchanged. `agentlemancer::config`'s module doc carries this wording; this record
is where the reason lives.

`ThemeSettingRefusal` is renamed `CosmeticRefusal` and serves both tables. One type, because both
refusals are the same fact with a different key in it, and a user reading a standing notice, a
stderr line and a `doctor` row must not be told it three ways per table. The notice *summary* still
differs per table (`theme refused` / `lexicon refused`), because the notices list is read at a
glance and "a colour did not take" and "a word did not take" are two different things to go and fix.

### What deliberately does not translate

- **Identifiers and CONTEXT.md's canon.** The point of the wave is that they do not have to.
- **`gent` subcommand names** (`gent raise`, `gent portal`, `gent shadowrealm release`, `gent doctor`). A CLI
  surface is a one-way door: a user's keybinding, a script, and a WezTerm config already spell them.
- **Config keys and their values.** `words = "plain"` is spelled the same in both vocabularies, for
  the same reason.
- **`state.json`, the hook event format, the `claude-code`/`opencode` wire names.** One-way doors
  (ADR-0003, Reversibility).
- **`gent doctor`'s row labels and section headers** (`== Lineage ==`, `identity:`, `lexicon.words:`,
  and every other left-hand key). A doctor report is pasted into bug reports and read by agents, so
  its left column is an interface — an interface whose key names change with a display preference
  is one nobody can grep. Its *prose* translates: partly for free, where a row's value is one of
  the same lexicon-routed core sentences the sidebar draws (`RefusalReason`,
  `PaneIdentity::refusal_in`), and partly because `doctor.rs`'s own bespoke narrative sentences are
  now routed too — the `== Lineage ==` fold count, the `identity:` row's `Identified` line,
  `notice_scope_label` (a hand-written copy of the sidebar's own scope prose, which must speak the
  same vocabulary or the two disagree), the login-shell-missing note, the screen-corroboration
  "matched nothing" line, and the lineage `branched` verdict. This was not true when this record
  was first written — a round-2 QA pass found that `doctor.rs` had not been routed through `Words`
  at all, and that gap is what fixed it, along with the thirteenth Group-residue site (above) that
  the same pass found inside one of these sentences. What still does not translate, as a matter of
  the exemption just stated: the row labels and section headers themselves, always, by design. Log
  and stderr lines follow that same split.
- **The five Card state words.** `Dead`, `Busy`, `Waiting`, `Idle`, `Unknown` are plain English in
  both columns. A divergence was looked for and not invented — see the honest negatives.

### The plain column, proposed

The right column is **data**. Retuning one word is a one-line edit in `lexicon.rs` plus the matching
line in CONTEXT.md, and the drift test names the mismatch if only one of the two moves. It is
recorded here as shipped, not as settled.

Some rows are deliberately identical: `detached`, `contested` and `superseded` are already boring
words, and a synonym invented only to make a column look busy would be a worse word chosen for a
worse reason.

## Honest negatives

- **`Dead` is arguably flavour, and it was left alone.** Of the five state words it is the one a
  corporate vocabulary would spell differently ("stopped", "exited"); the other four are neutral.
  Two things pointed the other way and both were followed: the wave's own rule against inventing a
  divergence that was not found, and the 30-column floor (`MIN_WIDTH`), where "Dead" fits the state
  column and "stopped" costs three cells the badges are already competing for. It is one field in
  the table, and this paragraph is the note that says which field to change first.
- **Wave A's rename was not finished by this wave, and this wave deliberately did not finish
  it — closed 2026-08-13, one change later.** Thirteen rendered strings, across three files, said
  "Group" where CONTEXT.md says **Crypt**: `agentlemancer-ui::input` carried six of them (`KEY_HELP`'s
  four `effect` entries, plus `open_summon`'s and `open_scoped_finder`'s
  `ActionOutcome::Unavailable` reasons), `core::plan` carried six more, across four
  refusal-rendering functions (`unknown_group`'s `Full` and `Compact` arms, `collapse_unchanged`,
  `at_group_edge`'s `Full` and `Compact` arms, `card_order_unavailable`), and
  `agentlemancer::doctor`'s `render_lineage` carried the thirteenth — the `{folded} Card row(s) … or in
  another Group keeps its own row` sentence's necromancer arm (`ADR-0015`'s round-2 QA pass routed
  that sentence's `Card`/`Session` words through `Words` but left "Group" exactly as it was, on
  the same rule as the other twelve; its plain arm's own "Group" wording was a separate, unnamed
  defect, out of scope for this rename, and was left exactly as it was). Wave A's rename inventory
  claimed "nothing else user-facing says … Group today", and that claim was wrong; a first
  correction (2026-08-13) recounted it as eleven, which was **also** wrong — its own itemized
  breakdown already added to twelve, an arithmetic slip that wave's own review pass caught rather
  than a fact about the code; a second correction, from this round's QA pass, found the
  thirteenth site in `doctor.rs` that the first two passes both missed, because `doctor.rs` had
  not yet been routed through `Words` at all when they were written.
  Fixing the wording at the time would have broken the byte-identical guarantee the routing rests
  on, so the fix was deferred as a separate, named change rather than made inside the routing wave.
  **The fix landed 2026-08-13**: all thirteen necromancer-column sites now say "Crypt", plus one
  updated test pin (`crates/agentlemancer-ui/tests/finder.rs`'s `shift+F` check, the one existing pin,
  flipped from asserting "Group" to asserting "Crypt") — and, as a consequence spotted only once
  the wording changed, the `AVOIDED`-word sweep tests in `core::plan` and
  `agentlemancer-ui/tests/keys.rs` dropped "crypt" from their own word lists: CONTEXT.md had already
  retired "crypt" from the Shadowrealm's Avoid list on 2026-08-12 (it is now the Crypt facility's
  own name), so a rendering that finally said "Crypt" tripped a check that was itself stale. That
  cost was **not** a lexicon-table edit: this module's whole point is that a *vocabulary* toggle is
  a table lookup, but a *wording correction inside one vocabulary* is not what the table holds —
  every one of the thirteen sites was a whole sentence written out at its own call site (the
  grammar rule, above), so retuning "Group" to "Crypt" meant editing the sentence, thirteen times,
  not moving one row.
- **`Display for RefusalReason` still renders the necromancer column, and always will.** The
  routed surfaces call the vocabulary-taking methods; `Display` and `compact()` keep the default so
  that every existing test, every ADR quotation and every `Debug`-adjacent path reads the canonical
  wording. The cost is a footgun: a *new* rendering site that reaches for `to_string()` silently
  escapes the lexicon. No test can see that (the call is well-typed and the output is a valid
  sentence), so it is a doc comment and a review habit, which is weaker than the rest of this
  record and is recorded as such.
- **`Words` is threaded, not ambient.** `UiState` carries it, `plan`'s renderings take it, and the
  shell sets it once at startup. A site that forgets to pass it renders the default rather than
  failing — the same shape as the footgun above, and the same reason: a global would have been
  worse (a pure core with a mutable global vocabulary is not a pure core).
- **The plain column has not been read by a user in a running sidebar.** It is a proposal
  assembled from the rendered-string inventory, not a tested register. Width in particular is
  unverified: "Bring here" is four cells longer than "Call", and the card truncation cascade's known
  gap (a badge can vanish at `MIN_WIDTH` while the action strip survives) is exactly the sort of
  thing a longer action word makes more likely. No plain-mode screenshot exists yet.
- **Eight `Term` variants have no rendered site today** (recounted 2026-08-13, this wave's own
  review pass — the original count of four undercounted by not checking every variant against
  every call site): `Term::Harness`, `Term::Agent`, `Term::Card`, `Term::Raised`, `Term::Crypt`,
  `Term::Integration`, `Term::Shadowrealm` and `Term::Banish`. They are in the table because
  CONTEXT.md defines them and the drift test requires every entry to be answerable, not because
  anything draws them. An unused row is honest; an entry CONTEXT.md defines and the table cannot
  answer for would not be. `Term::Catalog` was on the first version of this list and is not on
  this one: the review pass that recounted it also routed `agentlemancer_ui::notice::scope_label`'s
  `NoticeScope::Catalog` arm through it, which is the first time the recount itself changed the
  list rather than merely correcting it.
- **There is no `lexicon.loaded` doctor row**, and the absence is the point: the lexicon is
  compiled-in data with no file behind it, so the *second* point of failure `theme.loaded` reports
  does not exist for it.
- **The plain column may use an Avoid-listed word, on purpose, and `harness` → "CLI" is only the
  first of five instances of it, not a special case.** The rule this generalizes to: CONTEXT.md's
  Avoid lists bind **identifiers and canon** — the words this project thinks and writes code in —
  never the plain display column, which exists for exactly the user who wants the boring word over
  the precise one. Five entries in `Term::pair` are that boring word **and** appear verbatim in
  their own concept's own `_Avoid_` line: `Term::Harness` → "CLI" (Harness's `_Avoid_` line names
  "CLI" outright — a harness is not a command line, for the canon); `Term::Crypt` → "folder"
  (Crypt's own `_Avoid_` line names "folder" outright, right beside "section" and "worktree");
  `Term::Raised`/`Term::RaisedBadge` → "shown" (Raised's `_Avoid_` line names "shown" outright,
  right beside "tracked" and "active"); `Term::Finder` → "search" (Finder's `_Avoid_` line names
  "search" outright — "that is what the Finder *does*, not what it is", CONTEXT.md's own
  parenthetical); `Term::Shadowrealm`/`Term::ShadowrealmBadge` → "parking"/"parked" (Shadowrealm's
  `_Avoid_` line names "parking" outright, right beside "limbo"). Each of the five is Avoid-listed
  for the canon and is simultaneously CONTEXT.md's own stated `_Plain_` word for the same entry —
  CONTEXT.md holds both facts about the same word, on the same line pair, on purpose. Stated here,
  generalized, so a reader who greps the Avoid list against the plain column and finds five
  matches reads one rule rather than five separate justifications that happen to agree.
- **Caught late in this wave's own implementation: `Shell::open` was not calling
  `UiState::set_words` at all.** The type (`Words` on `UiState`), the accessor
  (`UiState::words`) and every routed rendering site existed and compiled; the one line that reads
  `config.lexicon.words` and hands it to the running sidebar did not. `lexicon.words = "plain"`
  would have been a silent no-op — no refusal, no notice, because nothing was wrong by this
  module's own tests, which construct a `UiState` and call `set_words` directly rather than going
  through `Shell::open`. Fixed as the one line `Shell::open` needed; recorded here because it is
  exactly the shape of gap `Words` threaded, not ambient (above) warns about, and it was found by
  review rather than by a test that could see it.

## Consequences

- `agentlemancer-core` gains a `lexicon` module — pure static data, no I/O, consistent with ADR-0003.
- `config.toml` gains a `[lexicon]` table with one key. `gent doctor` prints `lexicon.words:` (with
  the accepted set and the display-only promise) and one `lexicon.setting:` row per refusal.
- `ThemeSettingRefusal` → `CosmeticRefusal`, and `theme_setting_refusal_message` →
  `cosmetic_refusal_message`. Mechanical; the `theme.setting` doctor row label is unchanged.
- `crate::run::theme_refused` → `cosmetic_refused(summary, message)`, with two summary constants.
- `gent-qa up` gains `--lexicon <words>` and `--lexicon-line '<raw toml line>'`, mirroring
  `--theme`/`--theme-line` — including the verbatim rule, which is what makes the carve-out
  drivable (`gent-qa up --lexicon pirate`).
- CONTEXT.md gains a `_Plain_` line per entry and a section explaining what it is and is not.
- The routing of individual rendered strings through `Term`/`Phrase`/the per-vocabulary sentences is
  a large, mechanical, test-covered change across `plan.rs`, `render.rs`, `input.rs`, `catalog.rs`,
  `theme.rs`, `run.rs` and `execute.rs`. The default mode is asserted byte-identical; the plain mode
  gets its own assertions.

## Amendment 2026-10-29 (Arc 20 slice 4, ADR-0051): the theme mode chooses the words

**Status**: Accepted.

`[lexicon] words` no longer chooses a vocabulary. The effective `[theme] mode` does, also when the key
is absent: `immersive` speaks the necromancer column, `plain` the plain column (ADR-0051 decision 2).
The key is still parsed, any value of any type, and ignored with one notice, `theme controls words;
lexicon.words is ignored`; it is never refused, so the `lexicon.setting:` doctor row is gone and doctor
reports `theme words:` beside `theme mode:`. Everything this ADR says about *what* translates — the two
columns, the compile-time completeness of the plain column, what deliberately does not translate — is
unchanged; only the switch moved. The default mode's words are the necromancer column, as before.
