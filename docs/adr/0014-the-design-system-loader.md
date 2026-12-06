# ADR-0014: The design system loader

**Status**: Accepted; amended 2026-10-30

agentlemancer adopts a **design system**: three themes as data, a closed set of **roles** render code
names instead of colours, three tiers of glyphs with one shape per Card state, a load-time WCAG
gate anchored to a *real* background rather than a background nobody paints, focus reporting so an
unfocused pane keeps its selection without pretending to hold it, and two vocabulary decisions —
**Crypt** for the repo section, **harness** for what a Session runs inside. The handover was
audited before any of it was adopted; where the audit and the handover disagreed, the measurement
won. Decided 2026-08-12.

## Context

A design handover arrived (`~/Downloads/design-system/`, Claude Design, 2026-08-12): three
role-table themes, `glyphs.toml`, `density.toml`, `finder.toml`, and a README stating the rules.
It is good work, and it is the first time this project has had a written answer to "what colour is
that, and why". None of it had been checked against the code it describes or the fonts it assumes.

So it was audited first: every contrast ratio recomputed, every codepoint looked up in the `cmap`
table of every monospace font installed on the machine, every claim about `render.rs` checked
against `render.rs`. Twenty-seven findings. The five that decided this record:

- **The loader contract as written refuses all three of its own themes.** `text.inverse` is the
  colour drawn *on* filled cells; measured against the backgrounds it is never drawn on it scores
  1.01–1.05:1, and the contract holds every `text.*` to 4.5.
- **The gate was anchored to a background that is never painted.** `surface.base` is documented as
  reference-only — agentlemancer draws onto the user's own terminal. Against the author's actual
  `WezTerm` background (`#1D252A`), `state.dead` measured 4.22 / 4.17 and `text.dim` 4.20; all
  three `surface.rule` values missed their own 3.0 floor.
- **`role.match` was byte-identical to `accent.tag[6]`** in all three themes — the same file's own
  no-two-roles-share-a-value rule, violated by the file.
- **The worktree badge `⋔` (U+22D4) is in no installed monospace font.** Not Menlo, not SFNSMono,
  not MesloLGS NF, not SymbolsNerdFontMono. It would have drawn a box on every machine tested.
- **`density.toml`'s shed order drops the state reason before the harness symbol**, which is the
  reverse of what `render.rs` does and of what ADR-0006 argued for.

The audit also found the strongest argument *for* the change this record is least sure about:
`state.waiting` against `state.unknown` is 1.00–1.05:1 in luminance in all three themes. On a
monochrome terminal, under `NO_COLOR`, or to a colour-blind reader, the one-dot rule left the
state *word* carrying the meaning entirely alone.

## Decisions

### Roles, and a theme that cannot invent one

Render code names a **role** ([`RoleName`], a closed enum); a theme is a table of values for
exactly that set. A theme may retune a role and may not add, drop, or duplicate one. The enum is
what makes "added to all three themes at once or not at all" a compiler-and-loader fact rather
than a review convention: a new variant breaks every theme's key check until all three set it.

The two aliases (`role.confirm = "state.idle"`, `role.alert = "role.danger"`) are stored as *role
names*, not as copied colours. That is not tidiness: a copy would fire the uniqueness check on
every theme by construction, and would let a retune of `state.idle` silently leave the confirm
colour behind.

### The gate is anchored twice, and the second anchor is the real one

Every contract row is measured against the theme's own `surface.base`, its two selection tints,
**and** the **envelope** `#1D252A` — the measured background of the author's own `WezTerm`, and
the lightest ground these themes are promised on. Contrast against a lighter ground is worse and
every real terminal background is lighter than any of these bases, so a base-only gate passes
values a user cannot read. That is not hypothetical: it is exactly what happened.

Stated as a limit rather than implied: **on a background lighter than the envelope the guarantee
is void**, and the honest remedy is a light theme, which does not exist.

`surface.base` stays never-painted. The alternative — paint it — was rejected: agentlemancer would then
own a rectangle of the user's terminal it currently borrows, and would have to repaint it on every
resize and every redraw, for a guarantee the envelope already buys.

**`text.inverse` is exempt from the foreground rows**, with the reason in the file that exempts it:
it exists only to sit on filled cells, and its real tests are the two rows that name it — every
`accent.tag[i]` at ≥7:1 against it, and `role.danger` at ≥4.5:1 under it.

The failing values were **retuned**, not exempted: `state.dead` and `text.dim` lifted until they
clear the envelope with margin, `surface.rule` until it clears 3.0 on both anchors, `role.match`
moved off `accent.tag[6]`. The retune preserved each theme's own relationships — `text.dim` stayed
*brighter* than `state.dead`, as all three themes drew it, because lifting both to one target
would have collapsed two roles into near-identical greys: the letter of the uniqueness rule kept,
its spirit thrown away. Every inline ratio comment was recomputed; the tightest shipped pair is
`state.dead` against the envelope at 4.87.

### A refusal costs a preference, never the sidebar

A theme failing any check is refused **with the failing key, pair, or ratio named**, and agentlemancer
runs on the built-in default. The built-in default is **not a file**: it is the same table written
out in Rust, so the fallback cannot itself fail to parse and there is no input on which agentlemancer
has no colours at all. A test asserts it equals `themes/cold_crypt.toml` exactly.

The loader is **stricter than `agentlemancer::config`**, deliberately and in the opposite direction: an
unknown key in `config.toml` is recorded and ignored (forward compatibility on a file the user
edits by hand), an unknown key in a theme is refused (a role nobody renders, in a file that ships
inside the binary). Both policies are written down in `design/README.md` beside each other, because
one codebase having two answers to "unknown key" is exactly the sort of thing that looks like a bug
five years from now.

Parsing is hand-written over `toml::Table` rather than a `serde` derive, for one reason: a derive
says "missing field `dim`", and this says `text.dim`, `accent.tag[6]`, or the pair of roles that
share a value.

### Per-state glyphs, and the honest retraction

`per_state = true`. `theme.rs` argued for two waves that one `●` for five states was "redundancy on
top of the word". It was not redundancy at all — it was a cell carrying meaning through colour and
nothing else, which is what that same module's "no colour-only meaning" promise forbids of anything
but decoration. The module doc is rewritten to say so, and to cite the measurement rather than an
opinion.

The word remains the guarantee. The shape is now a **tested** second carrier: five silhouettes
differing by fill, outline and texture, each measured one cell wide in three tiers, none of it
permitted to replace the word. `PerState::OneShape` restores the old dot unchanged.

### Glyphs are code; themes are files

A theme is a table of values a user picks between, so it is data and it is parsed at startup. A
tier is not: it is a closed set of three that had to be checked against real fonts, and there is
nothing in it to retune — only a tier to pick when a font cannot draw the default. So the glyph
table lives in Rust and `design/glyphs.toml` is the reviewable document beside it, with a test that
parses the file and asserts every cell matches. The file is where a change is argued; the module is
where it is enforced.

Three corrections came out of the audit:

- **`⋔` → `ψ`** (U+03C8) for the worktree badge, verified present in Menlo, SFNSMono and
  MesloLGS NF by reading their `cmap` tables.
- **The structural glyphs are tiered**, and the powerline separator U+E0B0 belongs to the
  **nerdfont** tier alone. The handover left them untiered while claiming no tier but nerdfont used
  the Private Use Area; the ascii tier was not 7-bit either.
- **`contested` takes `X` in the ascii tier.** It shared `!` with the Waiting *state*, and the
  state column is the first thing a reader's eye lands on. `X` is 7-bit, so the badge that reports
  a fault is exactly as font-independent as it was meant to be. (The file's claim that contested
  was "the same `!` in all three tiers" was never true — the nerdfont tier always gave it U+F071.)

**The tier is never auto-detected**, and the default is `unicode`. The consequence, stated because
it is a change the author will see on their own machine: today's Crypt tag closes with U+E0B0
unconditionally, and a default install now closes it with `❯` instead. The powerline separator is a
Private Use Area codepoint and always was; keeping it in the default tier would be the same lie the
worktree glyph was. `tier = "nerdfont"` in `config.toml` restores it.

### Focus is reported, not inferred

`EnableFocusChange`, a third `TerminalEvent` variant, a `Wake::Focus`, and a `PaneFocus` on
`UiState`. An unfocused pane **keeps** its selection: the tint steps from `surface.selection` to
`surface.selection_idle`, the marker stays, and every key still acts on that row. What changes is
the claim — "this is where you are" becomes "this is where you were".

`PaneFocus` is an enum rather than a `bool` because the default is a claim. A terminal that does
not implement the focus protocol never sends an event, and `Default::default()` on a `bool` named
`focused` would have meant *unfocused* — a permanently dimmed sidebar on a terminal whose only
fault is silence. **Unfocused is asserted only on an explicit report.**

**QA round 2, "make focus falsifiable": the first selected Card sometimes renders dim.** QA
observed the very first frame it could screenshot already drawing a selected Card in
`surface.selection_idle` — dim, as if unfocused — before it had sent agentlemancer a single explicit
focus verb, and asked whether that was (a) a bug quietly overriding `PaneFocus::Focused`'s default
before the first render, or (b) an honest report. `UiState` gained `focus_reported` (a bool that
latches permanently `true` the first time `set_focus` is ever called, alongside the existing
`focus` field) to make the two falsifiable instead of merely argued from reading the code, and
`gent doctor` gained a `focus:` row stating both — though doctor's own tick opens no terminal, so its
row can only ever show the default, which is itself the honest limit of what a one-shot headless
tick can ever corroborate about a live TUI's focus.

**(b), confirmed live.** Reading `run.rs`'s own control flow first ruled out (a) structurally: the
very first frame (`shell.pass(); shell.redraw(...)`, before the wake loop's first `woken.recv()`)
draws strictly before any `Wake::Focus` can have been drained, so nothing can move `UiState.focus`
off its default before that frame — a bug matching QA's description is not merely absent, it is
impossible given the order these lines run in. That left (b), and it was then measured rather than
inferred: `gent-qa up --agents 1` (bringing up a sandboxed sidebar plus one stub Session pane in the
same private headless mux QA's own harness uses), then one selecting keystroke and
`gent-qa screen --escapes` — **with no `gent-qa focus` command ever sent** — read the selected Card's
row background as `48:2::18:22:28`, i.e. `#12161C`, `cold_crypt`'s `surface.selection_idle` exactly,
not `surface.selection`'s `#171D27`. The private mux genuinely sends the sidebar pane a real
`FocusLost` once another pane exists in the window (most plausibly when spawning it shifts which
pane the mux considers active), `terminal.rs` parses it exactly as `crossterm`'s contract says, and
`UiState.focus` reports it faithfully. **First frame dim is truth, not a lie** — a promise this ADR
made ("Unfocused is asserted only on an explicit report") holding under a real report is not a
defect in the promise.

**One deviation from the handover, recorded rather than quietly followed.** It says the unfocused
selected title "steps back down to `text.primary`". It steps down to **the terminal's own
foreground**, which is what every unselected title already uses and has used since `theme.rs`
decided that "normal" is not a colour this crate invents. Painting it `text.primary` would invent a
fourth title treatment to serve a rule about two, and would make the unfocused selected Card the
only title on screen wearing a colour agentlemancer chose. `text.primary` remains a role for the
surfaces that genuinely paint body text on their own ground: the overlays.

### Crypt, and harness

**Crypt** is the repo section; **harness** is what a Session runs inside. Both were the handover's
words and both are better than what they replace: "Group" says nothing, and "Agent Program" says
the wrong thing twice — it is not the agent, and "program" says nothing about the relationship. A
harness is what a body is strapped into so it can be driven, which is the whole product.

CONTEXT.md is edited deliberately, not appended to: the Harness entry is defined **without** the
word "CLI" (which its own Avoid list forbids), "program" joins that list, a new **Agent** entry
names the AI working inside a harness and reconciles it with the three sentences, Crypt replaces
Group, and "crypt" comes off the Shadowrealm's Avoid list — the word is now the repo section's own
name, and the two are never confusable: a Crypt is a place on screen, the Shadowrealm is a place
panes go.

The identifier sweep is full **except for the one-way doors**,
which keep their spelling forever and gain a doc comment naming the synonym: the `[programs]`
config table, the `claude-code`/`opencode` wire names in event files and `state.json`, the event
format's own `program` field, the hook command line, and `state.json`'s `group_order`. A noun
improving is not a reason to break a file an older agentlemancer wrote.

## Honest negatives

- **Threading is complete**, as of the fix wave that wired the attribute ration (bold/italic per
  `design/README.md` rule 7), the contested badge's `role.alert`, the Finder close button's tiered
  glyph, and the confirm dialog's danger bar. `render.rs` draws every colour it uses through a
  named role; choosing `votive` now changes every one of them, not only the tints. Two exceptions
  remain, and both are named in `render.rs` itself rather than repeated here:
  `truncate`/`more_indicator`'s [`Structure::Truncate`] mark is spelled at the tier's *default*
  rather than the live `Glyphs`, because `truncate` is called from dozens of pure sites with no
  `Glyphs` in hand and its own tests pin the two-argument signature (`truncate`'s own doc).
  Four roles are still unused, because nothing yet exists to draw them: `role.match` and
  `role.facet` land with Finder v2 (`finder.toml`'s deferred facets and match highlighting);
  `text.secondary` — meant for the harness symbol, a state reason, and counts — is unused because
  those are drawn in `text.dim` today, and splitting them is undesigned, not merely unbuilt;
  `surface.rule` is large mode's frame, and the sidebar draws none.
- **`[crypt_rollup]` — per-state counts on a collapsed Crypt header — is deferred.** It needs
  numbers `crypt_header_layout` is not given (a card count, and nothing about states), and it is on
  the backlog rather than half-built.
- **`finder.toml` is imported as a document and nothing in it is implemented.** Its facets ask for
  data a `FinderCard` does not carry, its `badge` facet lists eight values where `FinderBadge` has
  two, and `st:dead` can never match a buried entry because a buried Session's state is
  short-circuited to `Unknown` structurally. All six gaps are recorded in the file itself, for
  Finder v2 to start from facts.
- **The badge word → glyph shed step is not implemented.** `glyphs.toml` carries the glyphs;
  `render.rs` draws badge words at every width and drops them whole. `density.toml` says so in its
  own `[deferred]` table rather than describing behaviour that does not exist.
- **East-Asian Ambiguous width is documented, not fixed.** Every state glyph is EAW-Ambiguous;
  `unicode-width` answers 1, which is what ratatui assumes and what `WezTerm` draws — but a
  terminal set to `treat_east_asian_ambiguous_width_as_wide` renders them in two cells and every
  column right of the glyph shifts. There is no query-free way to detect that setting, so the ascii
  tier is the escape hatch and this is a known limitation rather than a solved problem.
- **A light terminal background is out of contract**, as above. The envelope is a floor on
  darkness, not a claim about every terminal.
- **`role.confirm` is an alias with no caller.** The confirm dialog's danger bar wires
  `role.danger` directly, so `role.confirm = "state.idle"` is stored, validated, and drawn
  nowhere; it waits for a confirm surface that wants a non-danger colour, which does not exist.
- **`gent doctor`'s `focus:` row can only ever show the default.** Doctor's tick opens no terminal
  and enables no focus reporting, so the row states the untouched-default claim and says so;
  reading a *running* sidebar's focus claim from outside is a deferral, not a diagnostic this row
  performs. The primitive (`UiState::focus_reported`) exists for whichever wave picks it up.
- **The residual in "no two roles share a value": it is byte equality.** Two colours one unit apart
  pass it. The retune kept the themes' own relationships for exactly that reason, but the check
  cannot see a distinction that has been narrowed rather than deleted, and no threshold was
  invented for one — a perceptual floor between arbitrary role pairs would refuse legitimate themes
  (`seance` deliberately gives `role.danger` and `state.waiting` one hue, answered by a background
  the state never sets).
- **`state.dead` and `role.danger` are 1.00:1 in luminance in cold_crypt** after the retune — they
  differ in hue and nothing else. That is the same residual, named where it actually lands, and it
  is tolerable because the two never appear in the same slot: `role.danger` marks a confirm bar or
  an alert badge, never a state.

## Consequences

- `agentlemancer-ui` gains a `toml` dependency — the same parser `agentlemancer::config` already uses, so the
  workspace still has exactly one (Boring Tech First). The workspace manifest's "used only here"
  comment is now wrong and should say "and `agentlemancer_ui::theme::load`".
- `config.toml` gains a `[theme]` table (`name`, `tier`, `per_state`). `gent doctor` prints all
  three rows.
- **Corrected by a round-2 QA finding, after this record first shipped**: the paragraph here used
  to say the three keys were "refused by name against a listed set of accepted values, like every
  other closed set in that file". That was true of the code for exactly as long as nobody noticed
  what it meant in practice — `docs/wezterm.md`'s own setup exec's agentlemancer into the pane it
  occupies, so a `ConfigError` on a typo'd `theme.name` did not print a readable message, it made
  the pane agentlemancer was supposed to be watching *from* close instead, silently, with the error
  gone with it. `[theme]` is now the one documented carve-out from Fail at Startup
  (`agentlemancer::config`'s module doc, "Failure honesty"): an unrecognized `name`, `tier`, or a
  `per_state` of the wrong TOML type folds to that key's own default and is carried as a
  `ThemeSettingRefusal` instead of a `ConfigError`, and agentlemancer starts. The carve-out covers the
  whole `theme` key, its shape included — a `[theme]` value that is not even a table folds to
  every default with one recorded refusal — while every *other* table in that file keeps refusing
  by name, unchanged.
- A refused theme — at either point it can be refused, a `[theme]` value `config::load` could not
  recognize or a recognized theme whose file then failed [`load::theme`]'s own checks — raises a
  standing notice and writes to stderr; the sidebar draws the default. It is not silent, because a
  default palette does not *look* broken, and per the correction above, a dead sidebar observes
  nothing. `gent doctor` prints whichever kind fired, in its own words, under two distinct labels
  so the two facts never blur: a value `config::load` could not recognize prints as
  `theme.setting: refused`, a recognized theme whose file failed its own checks as
  `theme.loaded: refused`. The first kind used to be structurally unreachable there, because
  nothing that triggered it could reach a running `agentlemancer doctor` at all.
- Nine `render.rs` snapshot tests changed: they pinned `●` for every state and now pin each state's
  own shape. That is this wave's contracted behaviour change, not a weakened test.
- `TerminalEvent` gains a third variant, and every match on it — one, in `poll::input_reader` — had
  to consider it.
- `UiState` gains `Design` and `PaneFocus`, and a `with_design` constructor. `UiState::new()` still
  works and still needs no setup: `Design::default()` is the built-in table.

## Amendment 2026-10-30 (Arc 20 slice 5, ADR-0052, I27)

**Status**: Accepted. Unknown's glyph is `◌` in the nerdfont tier too and `-` in ascii; the quest slot
holds `waiting` alone; a `[glyphs.vitals]` slot (heart, full, empty) joins the table under the same
per-slot uniqueness, width and 7-bit rules.
