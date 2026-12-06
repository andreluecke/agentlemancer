# agentlemancer design system

**Provenance.** Claude Design handover, 2026-08-12 (not published), audited and corrected in this
copy per `docs/adr/0014-the-design-system-loader.md`. Where this copy differs from the handover it
is because a measurement said so, and the difference is called out in place. The handover's
mockups and reasoning are not published either; this directory holds the part the code reads.

    themes/cold_crypt.toml    default
    themes/votive.toml
    themes/seance.toml
    glyphs.toml               state, badge, structural and mark glyphs, three tiers
    density.toml              bands, gutters, rhythm, worktree row, shed order, crypt + lineage
    finder.toml               Finder v2's design of record — implemented except [finder.query]

**What is loaded and what is a document.** The three theme files are compiled into the binary
(`include_str!`) and parsed at startup — a theme is a table of values a user picks between.
`glyphs.toml` is *not* parsed at runtime: a tier is a closed set of three that has to be matched
against real fonts, so the table lives in code and a test parses this file and asserts the two
agree byte for byte. `density.toml` and `finder.toml` are documents; tests pin the numbers in
`density.toml` that have a counterpart in code.

## The one rule everything else rests on

Render code names **roles**, never colours. A role is a name for a job ("the colour a state label
is drawn in"); a theme is a table of hex for exactly that set of role names. So:

- a theme may **retune** a role
- a theme may not **add** one, **drop** one, or give two roles the same value
- a new surface that needs a colour asks for a role, and the role is added to **all three themes
  at once** or not at all

Same-value pairs are how a "quiet" theme quietly deletes a distinction, which is why they are a
load error rather than a style choice.

## Loader contract

Every theme sets every key. A missing key **and an unrecognized one** are both load errors, not a
silent default. On top of that, tested per theme:

| check | threshold |
|---|---|
| every `text.*` (except `text.inverse`) and `state.*` and `role.*` vs `surface.base` | >= 4.5 |
| the same, vs `surface.selection` | >= 4.5 |
| the same, vs `surface.selection_idle` | >= 4.5 |
| the same, vs the **envelope** `#1D252A` | >= 4.5 |
| the same, vs `surface.armed` (the armed row's tint, `ADR-0035`) | >= 4.5 |
| the same, vs `surface.armed_chamber` (the armed worktree row's tint, `ADR-0037`) | >= 4.5 |
| every `accent.tag[i]` vs `text.inverse` | >= 7.0 |
| `role.danger` as a background under `text.inverse` | >= 4.5 |
| `surface.rule` vs `surface.base`, and vs the envelope | >= 3.0 |
| `surface.rule` vs `surface.selection` and vs `surface.selection_idle` (a worktree's no-data cell on a selected row, `ADR-0035`) | >= 3.0 |
| `surface.rule` vs `surface.armed` and vs `surface.armed_chamber` | >= 3.0 |
| `surface.armed_chamber` vs `surface.armed`, vs `surface.selection` and vs `surface.selection_idle` (CIE76 ΔE) | >= 17.6 |
| no two roles share a value | — |

**The no-data cell rows** (`ADR-0035`): a worktree's grey cell is `surface.rule`, drawn on
a selected row's tint too, so the rule is held to 3:1 on both tints as well. Measured 2026-10-17:
cold_crypt 3.55 / 3.81, seance 3.65 / 3.90, votive 3.59 / 3.83 (selection / selection_idle).

**The armed tint rows** (`ADR-0035`): an armed agent row is washed in `surface.armed`, so
every role a row draws in is held on it exactly as on the selection tints. It is warm and sits
apart from both selection tints. Measured 2026-10-18, lowest foreground / `surface.rule`:

| theme | `surface.armed` | lowest foreground on it | `surface.rule` on it | ΔE from selection / selection_idle |
|---|---|---|---|---|
| cold_crypt | `#2E1E0A` amber | 5.03 (`role.danger`) | 3.37 | 23.3 / 21.3 |
| seance | `#331B0E` copper | 5.08 (`state.dead`) | 3.38 | 29.7 / 23.6 |
| votive | `#3A1213` ember red | 5.17 (`state.dead`) | 3.45 | 17.6 / 20.1 |

Votive's selection tints are already candle-brown, so its armed tint goes past them to red rather
than to amber. The theme files carry every row's ratio as a fifth column.

**The armed worktree tint rows** (`ADR-0037`): an armed worktree's whole row is washed
in `surface.armed_chamber` and opens with `⇨` (`$` in ascii) in `state.idle`, so an armed
worktree is never mistaken for an armed agent. The role is held by the same gate as
`surface.armed` — every role a row draws in at 4.5:1 on it, `surface.rule` at 3:1 — and by a
distinctness rule: at least ΔE 17.6 (CIE76, the smallest distance a shipped `surface.armed` keeps
from a selection tint, votive's) from `surface.armed` and from both selection tints, refused at
load like any other row. Measured 2026-10-18:

| theme | `surface.armed_chamber` | lowest foreground on it | `surface.rule` on it | ΔE from armed / selection / selection_idle |
|---|---|---|---|---|
| cold_crypt | `#0C2A1C` deep green (the toy's) | 4.82 (`role.danger`) | 3.23 | 22.6 / 21.2 / 20.1 |
| seance | `#0A2A22` deep jade | 4.85 (`state.dead`) | 3.22 | 27.1 / 31.1 / 23.8 |
| votive | `#14280E` moss | 4.92 (`state.dead`) | 3.28 | 34.8 / 19.6 / 20.7 |

The theme files carry every row's ratio on it as a sixth column.

A theme that fails is **refused at load, with the failing pair named**, and agentlemancer runs on the
built-in default rather than drawing something a user cannot read. The built-in default is not a
file: it is the same table written out in Rust, so the fallback cannot itself fail to parse, and
a test asserts it equals `themes/cold_crypt.toml` exactly.

**`text.inverse` is exempt from the foreground rows, and the exemption is the point of the role.**
It is the colour that sits *on* a filled cell — a Crypt tag, the danger bar — so measuring it
against the backgrounds it is never drawn on returns 1.01–1.05 and would refuse all three themes
(it did, in the handover as written). Its real tests are the two rows that name it: every
`accent.tag[i]` at >= 7:1 against it, and `role.danger` at >= 4.5:1 under it.

**The tightest pair in the shipped set** is `state.dead` against the envelope, at 4.87 / 4.88 /
4.91 (cold_crypt / votive / seance). The handover named `state.dead` vs `surface.selection_idle`
at 4.6; the measured tightest was in fact `state.dead` vs `surface.selection` (4.592 / 4.596), and
both are now comfortably clear because the envelope is the binding anchor.

### The background nobody paints

`surface.base` is **never painted**. agentlemancer draws onto whatever the user's terminal already
shows; base exists so the contrast maths has a background to assume.

That is exactly why base alone is not enough. A real terminal background is lighter than any of
these three bases, and contrast against a lighter ground is *worse*. So every row above is
checked twice: against the theme's own `surface.base`, and against the **envelope** — `#1D252A`,
the measured background of the author's own WezTerm, and the lightest ground these themes are
promised on. Stated as a limit rather than implied: on a background lighter than the envelope,
the guarantee is void, and the honest remedy is a light theme, which does not exist yet.

### Background precedence

A ratatui cell holds exactly one background, so the five things allowed to set one (rule 8) need
an order. Within one row, highest wins. **In force** unless marked otherwise:

1. **the armed tints** — `surface.armed`, on the row of the Card that is armed (the sidebar's agent
   rows, every line of a grown one, and the Finder's card), focused or not; `surface.armed_chamber`
   on the armed worktree's row (`ADR-0037`). Either wins over the selection tint on a row that is both:
   "this one will be cast at the next pane you touch" is the
   news, and an armed row that read as merely selected is what let a user's double click
   cast an agent nobody could see was armed. The row also opens with the tier's armed mark
   (`structure.armed`, `➤`; a worktree's `structure.armed_chamber`, `⇨`), so the arming is never
   said in colour alone.
2. **the selection tint** — `surface.selection`, or `surface.selection_idle` when the pane is
   unfocused. It covers every line of the row (one, or two when a selected row of an agent that
   needs you or works grows — its attention row or, since `ADR-0037`, its agent row),
   full width, and it wins inside a selected row: the tint answers "this is the one you are
   pointing at", and a row that lost its tint to a tag would be a row whose selection is invisible.
3. **the danger bar** — its own line, never a Card's. It cannot collide with (1) or (2) because it
   is not drawn on a list row at all. Wired to the confirm dialog's title row (`overlay_chrome`'s
   `danger` parameter): `role.danger` under the row, `text.inverse` on the title text over it.
4. **the Crypt tag** — the tag's own cells on a Crypt header.
5. **FUTURE (Finder v2) — the Finder match.** The matched span's cells in a Finder row. Nothing
   in today's `FinderCard` carries *which* cells matched a query — the Finder filters by substring
   and shows the whole title — so there is no span for this to sit on yet; `finder.toml` records
   the gap.

(4) sits inside a row that can itself be selected, and that is where the order bites: on a
selected Crypt header, the tag keeps its **foreground** and gives up its background to the tint.
It remains legible because every foreground in the table is held to 4.5:1 against both tints; it
carries no meaning the row does not also carry in words. (5) will need the same treatment once a
Finder match has cells to draw one on.

## Usage rules the files cannot enforce

1. **Colour is never the only carrier.** A row's state is its glyph's shape (`per_state = true`),
   and its word wherever the row has room for one: the reason column in M, the selected
   row's second line, the detail pane and `i`. With `per_state = false` every state draws one dot,
   so every attention and agent row draws the theme's state word, dim, in one fixed-width block
   just before its age — in S and M alike, whatever its reason says, even when the reason spells
   the state too (`ADR-0037`, which replaced ADR-0035's rule of drawing the word in M only where
   the reason did not spell it). A
   worktree's cells carry their stage in their fill, which reads without colour; their health
   (green, yellow, red, grey) is colour alone on the row, accepted
   because the detail pane and `i` say it in words. An armed row's
   tint is carried by the armed mark in its first cell and by the footer's `armed <title>`, which
   gives way only to a flash raised since the arming, and only until the next key or click.
2. **One accent family per surface.** `state.*` owns the Cards. `accent.tag` owns Crypt headers
   and nothing else.
3. **Selection is a background, never a recolour** — except the title, which steps from the
   terminal's own foreground to `text.selected`. Everything else keeps its own colour on the
   tint, which is why every one of them is held to 4.5:1 against both tints.
4. **An unfocused pane keeps its selection.** `selection` becomes `selection_idle`, the title
   steps back down, the marker stays.
   *Deviation, deliberate:* the handover said the title steps down to `text.primary`. It steps
   down to **the terminal's own foreground** — which is what an unselected title already uses,
   and has used since `theme.rs` decided that "normal" is not a colour this crate invents. Making
   the unfocused-selected title a different colour from every unselected title beside it would
   invent a fourth title state to serve a rule about two. `text.primary` remains a role, for the
   surfaces that genuinely paint body text on their own ground: the overlays.
5. **`role.danger` marks only what the user is about to do, or what is already wrong.** Never a
   state colour. Waiting is never drawn in it. A worktree's cells (`ADR-0035`) draw a failing cell
   in it (red CI, changes
   requested, a failed queue or a conflict, a closed PR), which is already wrong. It also draws
   the `−` of a worktree's lines count, after the toy's diff colours: the one use that
   is neither.
6. **Badges are `text.dim`** — all of them except `contested`, which reports a fault rather than
   a placement and takes `role.alert` (`render.rs`'s `badge_style`). On a list row each badge is
   one glyph; its word is on the selected row's second line, in the detail pane and in `I`.
7. **Attributes are rationed.** Bold: the selected Finder row's title, the Waiting label, an
   **unread** agent's title and the section headers (`ADR-0041`) — all in force. A selected list
   row's title is bright, not bold (2026-10-23): in the list bold says unread, and a selected
   title drawn bold read as a click that had not read it. Italic: the recap line — **there is no recap line**;
   nothing in `Card` or `FinderCard` carries one, this rule has never had anything to apply to,
   and the italic half stays undrawn until a recap line is designed rather than being invented to
   satisfy the rule. The terminal's own dim attribute is never used anywhere in this crate — it
   composes unpredictably with truecolour, and `text.dim` already says it in a value that can be
   tested.
8. **Backgrounds are rationed harder.** Five things may set one: the armed tint, the selection
   tint, the Crypt tag, and the danger bar are in force; the Finder match is **future (Finder
   v2)** — see "Background precedence" for both the order and which of the five actually draws
   today.

## Why the theme loader is stricter than `config.toml`

`agentlemancer::config` **records** an unknown key and carries on (`Loaded::unknown_keys`), so a
newer agentlemancer's config file does not stop an older binary. This loader **refuses** one. The
difference is deliberate and is about what the unknown key means in each file:

- in `config.toml` an unknown key is a *setting this build does not have* — ignoring it changes
  nothing about what is drawn, and refusing to start would break forward compatibility on a file
  the user hand-edits.
- in a theme an unknown key is a *role nobody renders*. Accepting it would let a theme file look
  like it had customised something it had not, and the whole rule set above rests on the role
  list being exactly one list. There is no forward-compatibility cost to weigh against that,
  because the themes ship inside the binary that reads them.

## Vocabulary

| word | is | is not |
|---|---|---|
| Session | the unit of work agentlemancer watches | the pane, the process |
| Card | a Session as drawn in the sidebar | the Session itself |
| Crypt | the repo a Session's Cards belong to | a folder, a worktree |
| harness | what the Session runs inside — Claude Code, opencode | the agent, the model, the adapter shim |
| agent | the AI working inside the harness | the harness |
| pane | where the harness is running | the Session's identity |

CONTEXT.md is the authority for all six; this table is the design system's copy of it.

The code follow-on for the harness rename is a full identifier sweep, **except** the names that
are one-way doors — the `[programs]` config table, the wire names in hook event files and
`state.json`, and the hook command line. Those keep their spelling forever and carry a doc
comment naming the synonym. Two rendered strings *do* change: the `program not observed` state
reason, which now reads `harness not observed`, and `core::pane_identity`'s `NotInCatalog`
refusal prose, "a Card for a Session no program has", which now reads "no harness has".

*(The handover said "no rendered string changes — 'program' is never printed today". It was
printed, there. The audit named a second site — `render.rs`'s placeholder for a Card the tick has
no `Card` for — and that one is a **correction to the correction**: what it prints is the wire
name `claude-code` / `opencode`, which is a one-way door and stays exactly as it is. A later fix
pass then found a third site neither the handover nor the audit named — `pane_identity`'s own
refusal prose, above — so two rendered strings change in total, not one.)*

## Large mode

Deliberately not designed. It is a different mode, not a wider sidebar, and a repo-per-column
board, a workspace timeline and a management view are three different layouts. What any of them
inherits:

- the three themes, unchanged
- the state and badge glyphs, all three tiers, same meanings
- the words — a Session must be recognisable as the same Session in whichever view a user is
  looking at
- colour is never the only carrier

The one thing it may do that the sidebar may not: draw a frame, using `surface.rule` and box
drawing.

*(What shipped instead, `ADR-0033` and `ADR-0035`: no separate mode. The one list
reads the same at every width, and M only adds columns and, since `ADR-0037`, the detail
pane revealed beside the list capped at 92 columns. That pane is the
frame this section allows: a rounded box in `surface.rule`, drawn in the tier's box glyphs and in
ascii as `+ - |`.)*

## The worktree row's glyphs and colours (`ADR-0035`)

Every glyph below is in `glyphs.toml`, one cell wide unless stated, and held by the same per-tier
tests as the rest of the table.

| what | slot and key | unicode / nerdfont | ascii |
|---|---|---|---|
| a cell: empty, half, full (fill is the stage) | `[glyphs.structure]` `cell_empty`, `cell_half`, `cell_full` | `□ ⬓ ■` | `- = #` |
| uncommitted changes | `[glyphs.structure]` `dirty` | `✎` | `%` |
| the divider between the sections and the projects (and the preview's rule) | `[glyphs.structure]` `divider` | `─` | `_` |
| ahead, behind | `[glyphs.mark]` `ahead`, `behind` | `↑ ↓` | `^ v` |
| the minus of a lines count | `[glyphs.mark]` `minus` | `−` (U+2212) | `-` |
| the dash before a reason (`Unknown — why`) | `[glyphs.mark]` `dash` (3 cells) | ` — ` | ` - ` |
| a fold arrow, open and folded, on a project header, a worktree row and a Lineage head's agent row (`ADR-0037`; the slots were `crypt_expanded`/`crypt_collapsed`) | `[glyphs.structure]` `fold_open`, `fold_closed` | `▾ ▸` | `v >` |
| an armed worktree's mark (`ADR-0037`; an armed agent's is `armed`, `➤` / `&`) | `[glyphs.structure]` `armed_chamber` | `⇨` | `$` |

- **Why `_` for the ascii divider.** `-` is the ascii empty cell, and one slot holds no
  character twice.
- **Why a `[glyphs.mark]` slot.** The marks sit inside agentlemancer's own words, not in a glyph column,
  and their 7-bit spellings (`^`, `v`, `-`) are already taken in the structure slot. Added when a
  visual pass found the ascii tier drawing `↑ ↓ −`.
- **Why `%` for `✎`.** It is no state, badge or structure glyph of the ascii tier.
- **Packed or spaced.** The cells touch in S and have one space between them in M and the
  detail pane (`ADR-0035`).
- **What still escapes the tier** (older than `ADR-0035`, not yet fixed): the list's
  truncation mark, the header's not-looked-at `…`, the curly quotes around a place's tab title,
  and `—` in footer notices, help and the go-picker.

**Colours: existing roles only, no new role.**
- A cell's health: fine `state.idle`, pending `state.busy`, failing `role.danger`, no data
  `surface.rule`.
- `✎` is `state.busy`.
- `↑` is `role.facet` and `↓` is `state.waiting`.
- A lines count's `+` is `state.idle` and its `−` is `role.danger`.
- The divider is `surface.rule`.

A no-data cell stays `surface.rule` on a selected row's tint, which is why the loader contract
above holds `surface.rule` to 3:1 against both selection tints, as well as against the base and
the envelope.

## The immersive presentation's rows and sheet (`ADR-0051`, `ADR-0052`)

`[theme] mode` chooses plain or immersive (absent → immersive). Plain keeps the rows above; both
themes share the gaps. **Existing roles only, no new role**: every immersive colour below is a
blend of roles the loader already holds to their floors.

| what | where | immersive | plain |
|---|---|---|---|
| the gaps: one blank line between NEEDS YOU and WORKING when both are drawn, one before the divider | a row's *lead* in the list layout, never selectable, no hit zone; `density.toml` `blank_rows` stays 0 | yes | yes |
| a section header | a bar across the line: `surface.base` blended 22 % toward `state.waiting` (NEEDS YOU) or 14 % toward `state.busy` (WORKING), the words bold | bar | today's header text |
| the quest marker | `[glyphs.quest]` `waiting` `!`, **in the state glyph's cell** of a Waiting agent's attention and tree rows, every tier, also under `per_state = false` (`ADR-0052`); Done keeps its check and has no marker; titles and grown second lines stay in today's columns | yes | none |
| the health bar and gold (M and wider) | every agent row, quiet rows included: `[glyphs.vitals]` heart, `full` cells for the context window *left*, `empty` for the rest, then the percentage, in a 15-cell block; the gold (`$4.12`, `~$4.12`, `<$0.01`, `$?`) in an 11-cell block; both right-anchored left of the reason, and the project and harness columns leave the first line (`density.toml` `[immersive_blocks]`, `ADR-0052`). Cells round to the **nearest** cell (`ADR-0053`: a 5-cell bar is full from 90 % and empty below 10 %; `<1%` and `over` fill none), the same rule for the sheet's wide bar. Fill in the existing `state.idle` / `state.busy` / `role.danger` by what is left (≥ 50 %, ≥ 20 %, below); the number always beside it; unknown `?`, never an empty bar; the assumed window's `*` beside the number | yes | none (S: the text vitals on the grown second line in both) |
| the selected row's glow, static | from `surface.selection` blended 8 % toward `role.facet` at the left edge, to `surface.selection` at 35 % of the width, to `surface.base` at the right edge; `[glyphs.structure]` `glow_edge` (`▌`, ascii a vertical bar) in cell 0, in `role.facet`, so the selection reads without colour; no clock, no frame | yes (focused pane) | today's flat tint |

- **Why 8 % and not the toy's 38 %.** The largest blend toward `role.facet` that keeps every text,
  state and role foreground at 4.5:1 and `surface.rule` at 3:1 on the hot end is 8.4 % (Cold
  Crypt), 8.7 % (Votive), 10.7 % (Séance), measured 2026-10-29 from the theme files; 8 is the
  largest whole percent under all three. A stronger glow needs a new role.
- **Why a quest slot.** `!` is `notice_degraded` in every tier and ascii's Waiting state glyph; a
  slot of its own is the repeat the per-slot uniqueness rule allows. Done draws no marker
  (`ADR-0052`): the agents are the user's party on a quest, and a `?` belongs to a quest giver;
  with Unknown's `?` gone too (`◌` nerdfont, `-` ascii), no state reads as a question.
- **Why the bar is on every row from M only (`ADR-0052`).** The sidebar (S) stays minimal; from 80
  columns the health bar is worth more than the project and harness columns, which the selected
  row's second line, the detail pane and `I` still show.

### The character sheet A and its art

The sheet (immersive, a selected agent; full from 125 columns, short 105–124, compact in `I` at
40 and 92): portrait and title block, HP and GOLD, Stats, Quest, the actions, then the Journal
(today's preview, its gates unchanged) filling the rest; plain draws today's pane with no class,
portrait or decoration. Existing roles only.

- **The art's provenance**: the author's own toy (`SCRIBE`, `KNIGHT`, `WISP`, `TOMB`, `NECRO`;
  the originals are not published), 12×12 pixels drawn as
  12×6 half-block cells (`density.toml` `[sheet]`) on the
  full sheet and in the narrow `I` from 80 columns (`ADR-0053`); the 4×2 portrait sampled from the same
  art serves the pane's compact forms and the narrow `I` below 80; ascii draws a 7-bit text box
  with a 4×2 mini per avatar; `NO_COLOR` draws the art monochrome.
- **Stats** (`ADR-0053`): from 80 columns the compact sheet's Stats is a two-column label/value table, a
  character screen's; below, one pair per line; an unknown value reads `?`, its reason said once
  in a note under the table. No tabs: `I` scrolls to every fact.
- **The avatar catalogue** (`[theme.harnesses.<cc|oc|om>] avatar`): `scribe` (default for `cc`),
  `bone-artificer` (the toy's `KNIGHT`; default for `oc`), `wisp` (default for `om`), `tomb`,
  `necromancer`. Any harness may choose any of the five; the art never follows the state, and a
  custom `class` is drawn inert beside the harness's own name.

### Motion (immersive, ADR-0054)

Six own-row effects — summon and resurrect 800 ms, slay and bury 700 ms, needs-you and done 600 ms —
brighten for the first half and fade for the second, in 100 ms steps, in the kind's existing role
(`text.selected`, `role.danger`, `state.dead`, `state.waiting`, `state.done`), bold while rising; a
buried row's empty rectangle wears `motion.departing` until its end. The keycaps are the footer's keys
on `text.dim` in `text.inverse`; ascii brackets them. The mascot is the toy's `MASCOT_ART`, from
the author's own toy, in the list's empty bottom-left
corner. The title screen draws the same coloured sprite, two blank lines over the toy's block letters
(`density.toml` `[motion] title_gap`). The letters light one per frame: the newest flares bold in
`text.selected`, and the lit ones run a gradient across the name from `role.facet` to `state.done`,
the top row lifted 25 % toward `text.selected` (ADR-0054's 2026-11-01 amendment). Under `NO_COLOR`
a sprite pixel can only be drawn or not, so the face is left out: a hole in the hood, with the eyes
and the smile inside it (the same amendment). `[list] animation = "off"` stills every one of them.

## Still open

- **Scrolled-off-the-top in the card list.** `↑` is established for the Finder's query line; the
  list has `… n more` at the bottom and no counterpart above.
- **After a verb.** Whether the sidebar selects what was just raised, and what gets said about it
  — a `notice.rs` question.

## Decisions

- **Finder destination flow** (`ADR-0017`). `enter` raises and does not close, so raising is
  cheap and repeatable. Where a Session *opens* is a separate, explicit step: the Finder is
  subject-first, so a Session armed there is cast at the next pane the user picks (the reversed
  Portal), proven end to end by journey J11.
- **Mouse in the Finder.** A wheel moves the highlighted match; a left click on either line of a
  match's card selects it, and `enter` is still what raises it (`input.rs`'s mouse table).
- **Per-state glyphs.** `per_state = true`. `theme.rs`'s one-dot rule is retired: the *word*
  stays the guarantee, and the glyph is now tested redundancy rather than decoration. The
  measurement that settled it: `state.waiting` against `state.unknown` is 1.04 / 1.00 / 1.05 in
  luminance (cold_crypt / votive / seance) — indistinguishable on a monochrome terminal — and
  green `state.idle` against amber `state.busy` is the classic deuteranopic pair, which the
  audit's simulation collapsed to between 1.01 and 1.24:1. Under `NO_COLOR`, one dot for five
  states left the word carrying the meaning entirely alone.
