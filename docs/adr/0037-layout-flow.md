# ADR-0037: Layout flow — one anchoring rule, a revealed pane, copies, and one fold

**Status**: Accepted; amended 2026-10-24, 2026-10-29 and 2026-10-30
**Date**: 2026-10-18 (Arc 18)
**Amends**:
- ADR-0035 Y1 (S below 80, M to 119, L from 120 with its list at 45 %) and its rule "A row's shape
  never changes between layouts": S below 80, M from 80 with the list capped at 92, and the
  detail pane revealed beside it; S's columns never move, wider layouts add columns to their left.
- ADR-0035 Y2 ("Waiting and Done agents are listed in Needs you, Busy ones in Working — and only
  there"): every agent has a row under its worktree; the sections list copies.
- ADR-0035 Y3 ("Only the selected row in Needs you or Working grows a second line … Quiet rows
  never grow"): a selected row of a Waiting, Done or Busy agent grows wherever it is listed.
- ADR-0035 Y4's worktree clause and ADR-0031 T5 ("a click selects, a click on the selected row
  goes"): a worktree row is selected, armed, then gone to.
- ADR-0035 Y11 (L selects at start) and R13 (an expanded Lineage follows its head wherever it is
  listed).
- ADR-0031 V1 as ADR-0035 left it (only Idle, Unknown and Dead agents are rows under their
  worktree): every agent is.
- ADR-0019 § scope ("No fold, no collapse, no persisted chamber state"): a worktree folds, and its
  fold is persisted.
- ADR-0012's `l`: a Lineage folds by `space` and its arrow. Its folded row's state and
  `superseded` word become one right-anchored block, shed only when the title would get fewer
  than 12 cells (R16).
- ADR-0035 R22 (under `per_state = false`, the state word drawn in M only where the reason does
  not spell the state): one state-word block in S and M alike (R15).
- ADR-0025 "Sidebar arming" and Rule C's click: a click on a project header only selects it unless
  it lands on the arrow; a worktree can be armed.

**Authority**: the operator's intent for Arc 18; the operator's rulings Q1–Q7, C1–C3 and D1; the
toy's layout 6 as the reference for layout, design and UX. This record keeps the decisions that
outlive the arc's build contract.

Code facts below were read at `c4fb1d3`.

## Context

The operator lived with Arc 17 and resized it slowly.
Two anchoring rules each smoothed one cut and broke the other: S's worktree cells sat at the right
edge and snapped to fixed columns at 80; M's right-aligned agent columns snapped 39 cells left at
120 when the list shrank to make room for the detail pane. A worktree's agent glyphs repeated what
its open rows showed. An agent that needed you was listed only in the sections, away from its
worktree. A worktree could not be folded, though lived use now asked for it — the fold Arc 1 left
"Arc 2's to decide" and 2026-08-22 called "an earnable upgrade if lived UX demands it".

## Decision

### One anchoring rule (Q6, Q3)

Every row is a lead, then its name or title, then fixed-width fact columns laid from the right
edge leftwards. The name or title takes what is left. S's columns are the outermost and keep their
places at every width; M's extra columns — ↑↓ and lines on worktree rows; worktree, harness and
reason on agent rows — appear to their left. The cell spacing (packed in S, spaced in M) is the
only thing that moves at 80. The reason column is a fixed 24 cells and a worktree name has no cap
(R1, R2), so nothing moves within a layout either.

### No L: the list grows to a cap, the pane is revealed (Q1, Q2, C3)

The list is the whole content area, at most **92** columns; S below 80 of them, M from 80. Past
92, after one blank column, the **detail pane** takes the rest once it is at least **12** columns
wide (from 105). Below **30** inner columns (below 125) it shows a short form — the subject's
title in its border, one fact per line, wrapped, no labels — and from 30 the curated detail of
ADR-0035. The preview is part of the curated detail only. The renderer stays a pure function of
the measured width, zoom (ADR-0033) is unchanged, and one geometry per frame still holds.

When the pane is first drawn with nothing selected it selects the top Needs you agent, else the
first worktree row, else nothing; narrower, nothing is selected until the first key.

### Every agent under its worktree; the sections are copies (C1, Q5)

Every agent has its **agent row** under its worktree, whatever its state. Needs you and Working
list a **copy** of each Waiting, Done and Busy agent on top. The two rows are one agent: one
selection identity per row (`Selection::Attention` and `Selection::Card`, which already exist),
one arming that both rows wear, one detail. When a state change removes an agent's attention row,
its selection moves to the agent's other attention row, else to its agent row. When a fold or a
collapse hides a selected agent row, the selection moves up the tree to the nearest drawn row —
its worktree row first, even while its attention row is drawn.

`[list] sections = "shown" | "hidden"` (default `shown`, config only) hides the sections; an
unrecognized value refuses startup like `[list] dead`.

An open worktree shows its agents as rows and no agent glyphs; a folded one shows every agent's
glyph. A selected row of a Waiting, Done or Busy agent grows by what its columns do not show,
wherever it is listed — under its worktree less the worktree's name; quiet rows never grow
(Q8 (a), which revises ADR-0035 Y3).

### One fold (Q4)

Projects, worktrees and Lineages fold the same way: **`space` folds the selected row's own fold**,
and a **click on its arrow** (`▸`/`▾`; the arrow's cell and the cell after it) toggles it. A row
without a fold says so and does nothing. A click elsewhere on a project header only selects it;
`enter` on it still toggles. `l` is retired. An expanded Lineage is drawn under its head's agent
row only. A project header and a worktree row lose their `> ` prefix: the arrow sits where it was
and the selection is the tint, as on every agent row (the toy; R3).

Core has one fold concept, `Fold { Crypt, Chamber, Lineage }`, and one absolute intent,
`SetFold { fold, folded }`, replacing `SetCryptCollapsed` and `SetLineageExpanded`. `state.json`
keeps `collapsed` (projects, folded when present) and `lineage_expanded` (Lineages, folded when
absent) with their names and polarity, and gains one add-only key, **`folded_chambers`** (worktree
paths, folded when present), optional on read and omitted when empty. A worktree is open by
default. The fold is the user's view of a worktree, keyed by its path; the worktree itself is still
observed from git and never persisted (ADR-0031). A fold the store could not write — a path that
is not UTF-8 — is refused by `plan`, so the store never sees it.

A fold never decides whether a worktree row is drawn (ADR-0031, V8), never changes a count on a
project header or the header line, and never changes `lineage: N`.

### A worktree row's clicks (C2)

A click selects a worktree row; a click on the selected one **arms** it; a click on the armed one
goes there (T5's go-to-worktree) and disarms. A right click on the armed row disarms it; any other
right click on a worktree row does nothing. An armed worktree wears its own tint
(`surface.armed_chamber`) and mark (`⇨`, ascii `$`), so it is never mistaken for an armed agent
(`surface.armed`, `➤`). It is never Cast, and pane focus leaves it alone: its arming ends on `esc`,
a right click on it, the third click, a click on another row, or as an agent's arming ends
(Q9 (b)). `ctrl-t` on a worktree row arms nothing and says why.

## Consequences

- Every test that pinned L, the left-anchored M columns, "an agent is listed once", `l`, the
  header click's toggle, the `> ` prefix on headers and worktree rows, or T5's second-click go is
  rewritten to these rules; the claims they made about scrolling, hit-testing,
  ordering and following the selection are kept.
- `state.json` gains one add-only key. An Arc 17 file reads every worktree open; a save that folds
  nothing leaves it byte-identical. An older agentlemancer ignores the key, so a downgrade opens every
  worktree and loses nothing else.
- `config.toml` gains `[list] sections`. The hook contract, the event and focus-feed formats and
  the data-dir layout are unchanged.
- The list is longer by one row per agent that needs you or works while the sections are shown;
  folding a worktree is the remedy.
- The e2e journeys that need the facts form run at ≥ 125 columns; 140 (pane 47) is kept, except
  J29, which moves to 160: at 140 its worktree's facts lines are honestly cut, and J29 reads them
  whole (R12, amended in slice 2).

## Rejected alternatives

- **Keep S, M and L and re-anchor only one cut**: either anchoring rule breaks the
  other cut.
- **A detail pane that grows from a fixed list share** (Arc 17's 45 %): the list's right-anchored
  columns move with every resize.
- **Agents listed only in the sections** (ADR-0035 Y2): an agent that needs you is not where its
  worktree is, and its worktree's fold could not hold it.
- **Remove the worktree glyphs** (the operator's fallback): a folded worktree would
  say nothing about its agents.
- **A fold that does not persist**: the operator ruled it survives restarts.
- **A worktree Cast that opens a shell in the clicked pane** (D1): typing `cd` into a pane is the
  `send-text` ADR-0004 rejected for good, and a Banishing Cast would pile idle shells in the
  Shadowrealm.
- **The toy's `»` as the worktree's armed mark**: it is the `superseded` badge.

## As built (Arc 18 close-out, 2026-10-19)

The decisions above stand as accepted. This section records what shipped on `arc18/flow` (BASE
`c4fb1d3`), the rulings taken during the build, and where the build differs from the text above.
Commits are the branch's; the squash to `main` keeps their messages. The niri raise (slice 0) is
recorded in ADR-0038's own "As built".

### What shipped, per slice

- **One anchoring rule** (slice 1 `fb3c79f`; review `35c7a5e`, its F-3/F-4 delivered in
  `ffeaa1a`). `ChamberRowColumns::of` and `AgentRowColumns` (the attention and the agent row; it
  replaces the planned `SectionRowColumns`) lay every fact column from the
  right edge; the reason column is a fixed 24 cells (R1, `REASON_COLUMN_MAX` gone), a worktree name
  has no cap (R2, `CHAMBER_NAME_MAX` and `density.toml`'s `name_max` gone). Under
  `per_state = false` every attention and agent row reserves one state-word block before its age
  (R15); a project header's counts and a folded ancestor's `Dead · superseded` block are
  right-anchored, the block shed only below 12 title cells (R16). The density test's comparisons
  of row geometry are retired; `tests/rows.rs` and `tests/cells.rs` assert the drawn
  columns at 40, 79, 80, 92, 104, 105, 124, 125 and 187 in every tier.
- **No L** (slice 2 `ffeaa1a`). `Layout` is `S { list }` or `M { list, pane: Option<Pane> }`,
  `Pane { area, form: PaneForm::{Short, Facts} }`, `Band::{S, M}`; `LIST_CAP` = 92, `PANE_MIN` =
  12, `PANE_FACTS_INNER` = 30, and `pane_width(width)` is the one const fn both `Layout::of` and
  `UiState::select_initial` read, so the pane's first selection is made on the frame that first
  reveals it — at startup and on the first 104 → 105 resize. `detail_short` draws the short form;
  the preview lane reads only while the facts form draws the preview (ADR-0034's gate,
  unchanged).
- **Every agent under its worktree** (slice 3 `9cd2aaa`). `view::rows(view, ListChoices { dead,
  sections })`; `push_agent_rows` lists every Card of a worktree; `[list] sections` is
  `agentlemancer_ui::Sections::{Shown, Hidden}`, read once at startup. `UiState::follow_selection(rows,
  derived)` moves a selection its rows no longer hold as the decision above says — to the agent's
  other attention row, else its agent row, else up the tree through `chamber_of_card` and
  `derived.crypts` (the field was `groups` until its 2026-12-03 rename).
- **One fold** (slice 4 `25ea030`). `Fold { Crypt, Chamber, Lineage }`, `Intent::SetFold`, plan's
  Rule F (replacing Rules C and Ln, `SetCryptCollapsed`, `SetLineageExpanded` and
  `CollapseUnchanged`), `TrackingState::is_folded`, `RefusalReason::{UnknownChamber,
  FoldUnsavable}`; `folded_chambers` in the store (R7: sorted, omitted when empty, never pruned, a
  duplicate is corrupt). `view::row_fold` / `RowFold` say which rows draw an arrow; the arrows sit
  at column 0 on a header, 1 on a worktree row and 3 on an agent row (R3, R4), in the renamed glyph
  slots `fold_open`/`fold_closed`; headers and worktree rows lost their `> ` prefix and are
  selected by the tint; a folded ancestor keeps its `> `. `PlacedRow.fold` holds the click zone,
  computed once per frame.
- **A worktree row's clicks** (slice 5 `ad173f4`). `Armed { subject: ArmedSubject::{Card,
  Chamber}, … }` with `Armed::card()` and `Armed::chamber()`; `touched_pane`,
  `bridge_touched_pane` and `cast_at` refuse a `Chamber` subject (Q9 (b)). The theme role
  `surface.armed_chamber` (R10) and the glyph `structure.armed_chamber`, `⇨`/`$` (R9);
  `Phrase::WorktreeNotCastable` is R11's flash; the footer reads `armed ψ <short>` or
  `armed ⌂ <project>`.

### Rulings taken during the build

- **Amended in slice 3:** the title of a Waiting, Done or Busy agent's agent row is
  drawn in the terminal's own foreground, as the attention row's title is, not in `text.primary`
  (the overlays' role; `theme/roles.rs` gives an unselected Card title no role on purpose). On the
  operator's theme that is the toy's primary colour.
- **Amended in slice 5:** "a plain click on any other row" ends a worktree's arming
  only on a row a click can select — the passive section headers and the divider leave it armed;
  R10's distinctness rule is a fixed CIE76 floor of ΔE 17.6 (votive's `surface.armed`-to-selection
  distance, the smallest in the design README's table), checked at theme load as
  `ThemeFault::TooClose` against `surface.armed` and both selection tints. Shipped:
  cold_crypt `#0C2A1C`, seance `#0A2A22`, votive `#14280E`.
- **R12, amended in slice 2:** J29 runs at 160 columns, not 140 (the Consequences above): at 140
  its `PR #7 · CI passing: 2 of 2 checks` and `PR lookups off` lines are honestly cut by the
  45-cell inner width. J25 measures its row facts from the capped list (`MUX_COLS.min(LIST_CAP)`).
- **The review loops of slices 1, 2 and 4 were not run to zero.** Slice 1 had one round (6
  findings, all fixed); its second round's task was prepared (`0864d00`) and never run. Slice 2's
  rounds ran 5 → 2 → 2 → 1 → 1 → 1 and slice 4's 2 → 2 → 1 → 3, past the stop rule (a count not
  falling over three rounds); every finding was fixed, and slice 2's short form was audited branch
  by branch with a mutation each (`201a1f2`). All three remaining looks are folded into the
  whole-arc final review. Slices 0, 3 and 5 reviewed clean (5 → 2 → 1 → 0, 2 → 2 → 0, 3 → 0).

### Where the build differs from the text above

1. **The fold's outcome word is `Collapse` / `Expand`** for a project, a worktree and a Lineage
   alike (`crates/agentlemancer/src/run.rs`' action label for `Intent::SetFold`), the header's old
   words; CONTEXT.md's word for the concept is **Fold** (s4-fold visual pass).
2. **A queued arrow click restates the fold its frame drew.** `ClickTarget::Fold` carries the
   drawn `RowFold`, so a second click queued against the same frame sends the same absolute
   request and `plan` answers `FoldUnchanged` instead of reversing it (s4-fold-r3 F-1); a queued
   fold click behind an overlay that has since opened is ignored (s4-fold-r2 F-1). A shaking
   row's click zone follows its drawn arrow (s4-fold F-1).
3. **The short form of a worktree shows every agent's glyph whatever `d` hides** from the list
   (s2-reveal F-1), most urgent first and wrapped; a wrapped word breaks between grapheme
   clusters (F-2); the age is drawn dim as the toy's `detail_narrow` draws it (F-5); facts the box
   cannot show end in `… n more — I shows them all` (`i` for a worktree or project).
4. **A project header's counts sit against the right edge** (R16), where the toy draws them after
   the tag; argued at step0-r3 and kept by the visual passes.
5. **The toy's armed worktree mark `»` is not used** (Rejected alternatives): agentlemancer draws `⇨`,
   ascii `$`.
6. **Left as found:** R8's note that `group_order` and `collapsed` share the non-UTF-8 save hazard
   for a project path [INFERENCE]; not fixed in this arc.

Every edited, renamed or deleted pre-existing test is named with its reason in its slice's commit.

## Addendum 2026-10-24: a Bury moves the selection to the next row

Asked by the operator on 2026-10-24: a Bury lost the selection, and burying the next agent took
several `j`s. The rule above moves a selection up the tree, but a Buried Card is gone from the next
state altogether, so it found no parent and the selection was lost.

- **When a planned Bury has run** — saved or not, the choice stands in memory — the shell moves a
  selection on a Buried Card's row to the row `j` would select among the other Cards' rows: the
  next selectable row below, else the nearest above (`UiState::step_off_gone`, the rule `d` uses).
  It happens at once, against this tick's rows, so the next `b` is one key away; a Card buried
  earlier in the same tick is skipped. A Bury of a Card that is not selected moves nothing.
- Regression: `crates/agentlemancer/src/run.rs`
  (`a_bury_moves_the_selection_to_the_next_row_never_onto_another_buried_card`).

## Amendment 2026-10-29 (Arc 20 slice 4, ADR-0051, I4): the attention sections' gaps, the marker cell

**Status**: Accepted.

- **"No row leaves a blank line after itself" is narrowed** for the attention sections only, in both
  theme modes: one blank line is laid between the NEEDS YOU and WORKING sections when both are drawn,
  and one before the divider whenever a section is drawn. A gap is layout, not a row: it is never
  selected, `j`/`k` move over it, a click on it lands on nothing, and it is not laid at the viewport's
  first line. Sections hidden (`[list] sections = "hidden"`) or empty draw no header, no gap and no
  divider, as before.
- **The immersive row's marker cell.** In the immersive mode an attention row's lead is ` g m ` (title
  from column 4) and an agent row's title starts at column 8: the cell right of the state glyph holds
  `!` for a Waiting agent and `?` for a Done one, and is blank otherwise. The glyph, its colour, the
  armed mark, the Lineage arrow and every right-anchored column are unchanged; only the title column is
  one cell narrower. The plain mode keeps this ADR's leads exactly.

## Amendment 2026-10-30 (Arc 20 slice 5, ADR-0052, I23, I24)

**Status**: Accepted. The immersive marker cell above is
removed: a Waiting agent's `!` is drawn in the glyph's cell and titles start at this ADR's leads in both
modes. From 80 columns an immersive attention or agent row lays, right-anchored where plain lays the
project (16) and harness (4) columns, the health bar (15) and the gold (11); the reason (24), the
state-word block and the age keep their places. Plain is unchanged.

From 80 columns the selected Waiting, Done or Busy agent's grown second line names the project on both
its attention copy and its tree copy (`project · worktree · harness · reason · badges · Lv` and
`project · harness · reason · badges · Lv`), never the bar or the gold the first line carries.
