# ADR-0051: Presentation — one theme mode chooses the look and the words

**Status**: Accepted; amended 2026-10-30, 2026-10-31 and 2026-12-03
**Date**: 2026-10-29
**Amends**: ADR-0015 (`[lexicon] words` no longer chooses the words; the effective theme mode does);
ADR-0035 (S's worktree row states that it draws no changed-line counts); ADR-0037 ("no row leaves a
blank line after itself", for the attention sections only; the immersive row's marker cell).

## Context

The operator ruled one switch between the immersive look and "the dry corporate version of today"
(I2), applying everything, wording included (I8), configured and applied on restart (Q1, Q7), with the
legacy `[lexicon] words` still parsed and ignored (Q4), palette, glyph tier, `per_state` and
`NO_COLOR` orthogonal (Q6), every Words-routed surface following it (Q8), and per-harness class and
avatar customization as the only finer control (Q72). Slices 1–3 built the session ledger both themes
read. Today `[theme]` holds `name`, `tier`, `per_state`, and `[lexicon] words` chooses between the
necromancer and the plain vocabulary (ADR-0015). Both tables are the cosmetic carve-out: a bad value
degrades to its default with a notice, never refuses startup (ADR-0014, ADR-0015).

## Decision

1. **`[theme] mode = "plain" | "immersive"`**, beside `name`, `tier`, `per_state` in the resolved
   `config.toml` (today's location and precedence). Absent → `immersive`, for fresh and existing
   installs. Any other value of any type → `immersive`, the notice `invalid theme mode; using
   immersive` (stderr at startup and a standing notice) and the doctor rows `theme mode:` and
   `theme refusal:`. It is a cosmetic key: it never refuses startup.
2. **The mode chooses the words.** `plain` speaks the plain column of the lexicon, `immersive` the
   necromancer column, whether the key is present or not. `[lexicon] words` is still parsed (any value)
   and ignored, with the notice `theme controls words; lexicon.words is ignored`; doctor reports
   `theme words:`. Commands, wire names, ids, the six state labels and doctor's field keys never
   translate (ADR-0015, unchanged).
3. **One resolved presentation.** The config resolves the mode once; `Config::words()` is the only way
   any surface obtains words, and the cockpit's `UiState` is given the mode once, at startup. The UI
   library itself starts plain until told; `ThemeMode` has no default of its own.
4. **Orthogonal.** Palette, tier, `per_state` and `NO_COLOR` keep their meaning in both modes; the
   mode changes presentation and words only.
5. **Customization.** `[theme.harnesses.cc|oc|om]` `class` (trimmed, 1–64 Unicode scalars, no control
   character) and `avatar` (one of `scribe`, `bone-artificer`, `wisp`, `tomb`, `necromancer`, exact),
   each field defaulting alone (cc `the Scribe`/`scribe`, oc `the Bone Artificer`/`bone-artificer`, om
   `the Wisp`/`wisp`); an invalid field `invalid theme customization <key path>; using default`, an
   unknown harness or field `unknown theme customization <key path>; ignored`; doctor `class <h>:` and
   `avatar <h>:` in both modes (`(inactive in plain)` in plain), with a refusal row per fallen field.
   Every foreign value is minted inert at its interpolation (ADR-0026). Decoration only; slice 5 draws
   it.
6. **What each mode draws (this slice).** Both: the attention sections' spacing — one blank line between
   NEEDS YOU and WORKING when both are drawn, one before the divider when any is — never selectable, no
   hit zone, laid only between two drawn rows; the selected Waiting, Done or Busy row's second line
   followed by whole vitals (immersive `Lv <n>`, `HP <p>%`, the dollar amount; plain `turns`,
   `context left`, `cost`; `~` estimate, `*` Claude's assumed window, `?` unknown, `… I` when one is
   left out); the plain detail pane's ledger facts. Immersive only: the section headers as tinted bars,
   `!` (Waiting) and `?` (Done) in a marker cell of their own beside the glyph on the attention and tree
   copies, and the **static** glow on the selected row with a shape at its left edge. Plain keeps
   today's header style, selection and row geometry. The bar and the glow are blends of existing roles,
   each foreground held to the floor the role table already gives it (4.5 for text, state and role
   colours, 3 for `surface.rule` and for the glow's edge shape) on every selected row kind; the glow's
   hot end is therefore 8 % toward the facet — the largest whole percent that keeps those floors in all
   three shipped themes — not the toy's 38 %; the glow reads no clock and asks for no frame. The
   second line's `… I` is reserved before today's pieces are laid out, so a vital left out is always
   announced, and the quest markers are a glyph slot of their own (`[glyphs.quest]`), not structure
   members.
7. **Tests choose a presentation only in the e2e harness**: `AGENTLEMANCER_E2E_PRESENTATION` is read by
   the harness's config writer and the playground, never by the production binary; an absent variable
   leaves a test's config as written, any other value — an empty one included — fails setup, and the
   mode is composed into the config by reading its line structure (every valid spelling of the theme
   table, dotted keys, comments), never by substring.

## Rejected alternatives

- **Keep `[lexicon] words` as the word switch beside the mode** — two settings that can disagree, and
  the operator ruled one (I8, Q4).
- **A runtime key or a live reload** — ruled out (I2, Q7).
- **The marker in place of the glyph (the toy's form)** — the ascii tier's Unknown glyph is `?`, so a Done
  and an Unknown tree row would differ only by colour; the rulings keep marker and glyph independent.
- **A `Row::Gap` variant** — every consumer of `rows()` would have to skip it and the hit test would
  need a rule for it; a gap is layout.
- **Default `UiState` to immersive** — two defaults would then exist (config and library), and every
  library test of today's look would start drawing the new one.

## Consequences

- Every existing user starts immersive after the upgrade, words included; `mode = "plain"` returns
  today's look with the plain vocabulary (`[lexicon] words = "necromancer"` + plain look is no longer a
  combination).
- `LexiconConfig` keeps no value; doctor's `lexicon.setting:` rows are gone (nothing is refused).
- `UiState` starts plain (the library's neutral state draws today's rows: no bars, markers or glow), and
  the necromancer words belong to immersive, so a library test that pinned a necromancer word moved
  with the words, not the look (84 UI tests): one whose subject is a behaviour (a key, a
  picker, a click, a sweep) asserts the plain word through the lexicon with the `UiState`'s words;
  one whose subject is the necromancer vocabulary, or a core-owned sentence that has no lexicon pair,
  configures immersive. The gaps and the vitals move pinned lines.
- The row's title cut is the tier-aware mark only in immersive; plain keeps today's `…` in every tier.
  The list's tier-aware truncation is a standing backlog item (the design README's "What still escapes
  the tier"; design R20), not an oversight of this slice.
- A vital's `*` marks a known value whose window is assumed; an unknown value reads `?` alone, in HP
  and in plain `context left`.
- The ledger's facts reach the list for the first time; they are never a state (ADR-0049).

## Amendment 2026-10-30 — slice 5 (ADR-0052, rulings I23, I24, I27)

**Status**: Accepted.

Decision 6's quest markers are replaced: in the immersive mode the Waiting marker `!` takes the state
glyph's cell (every tier, `per_state = false` included); Done keeps its check and has no marker; the
marker cell is gone, so immersive titles start where plain's do; `[glyphs.quest]` holds `waiting`
alone. From 80 columns the immersive agent rows carry the health bar and the gold instead of the
project and harness columns, and the selected row's grown line carries the project and harness and
`Lv` alone. Unknown's glyph is `◌` (nerdfont) and `-` (ascii) in both modes. The sheet ("slice 5 draws
it", decision 5) is ADR-0052's.

## Amendment 2026-10-31 — slice 6 (ADR-0054, rulings I3, I14, I29, I34)

Immersive alone draws the moving parts of the ruled set: the own-row effects, the title screen while
the first gather is awaited, the keycap footer with its tips from 92 columns, and the mascot in the
list's empty corner (ADR-0054). Both modes show a first read's progress as `reading <p>%` (or
`reading`) wherever they show the ledger's facts. `[list] animation = "off"` stills all of it.

## Amendment 2026-12-03 — the legacy `[lexicon]` key is no longer read

Decision 2 kept `[lexicon] words` parsed and ignored, with the notice `theme controls words;
lexicon.words is ignored` and a `lexicon.words:` doctor row. That compatibility path went before the
first public release: `config.toml` is not a one-way door, and no public user ever wrote the key.
`LexiconConfig`, its notice and the doctor row are gone, and `config.toml` documents no `[lexicon]`
table. One written anyway is an unknown key like any other (`lexicon`, reported at startup and under
doctor's `unknown keys:`); it never refuses startup and never chooses the words. The theme mode
alone does.
