# ADR-0052: The character sheet A, the Journal, and the vitals on the rows

**Status**: Accepted; amended 2026-10-31
**Date**: 2026-10-30
**Amends**: ADR-0050 Rule 2 (the ledger demand adds the agent rows an immersive M list draws);
ADR-0051 decision 6 (the Waiting marker takes the glyph's cell, Done has none, no marker cell);
ADR-0033/0034 (the immersive detail pane of an agent is the sheet; its preview is the Journal; both
modes' preview speaks the header and statuses of Q44); ADR-0035 (the preview's rule and words); ADR-0037
(the immersive M agent rows' blocks); ADR-0014 (Unknown's glyph; the quest and vitals slots).

## Context

The operator chose the character sheet variant A (I20): portrait and title block, HP and GOLD, Stats,
Quest, actions, and the pane's live text below — the **Journal** (I12, I15, I16) — in the immersive
mode only, at every width (Q32, Q33), with today's facts for every other subject (Q34), the overflow
words of Q36 and five shared portraits chosen per harness (Q72). At slice 4's desk the operator moved
the Waiting marker into the glyph's place and dropped Done's (I23), gave Unknown the dotted circle
(I27), and put the health bar and gold on every immersive agent row from 80 columns (I24), which needs
the ledger of every drawn agent — wider than ADR-0050's "selected first; nothing else".

## Decision

1. **Glyphs.** Unknown is `◌` in the unicode and nerdfont tiers and `-` in ascii, in both modes. The
   quest slot holds only `waiting = "!"`. In the immersive mode a Waiting agent's attention row, agent
   row and sheet state line draw `!` **in the state glyph's cell**, in every tier and under
   `per_state = false`; Done draws its own check; nothing draws `?` as a marker; the marker cell is
   gone and immersive titles start where plain's do. A new glyph slot `[glyphs.vitals]` holds the
   bar's heart, full and empty cells (`♥ ▰ ▱`; ascii `[ # .`, the ascii bar closed by `]`).
2. **Rows from 80 columns, immersive.** Every agent row — attention copies and tree rows, quiet rows
   and shown Dead rows included — draws the health bar (15 cells: heart, five cells, the value) and
   the gold (11 cells) right-anchored where the project and harness columns are in plain; the reason,
   state-word and age columns keep their places. The bar fills what is **left** of the window,
   `⌈5p/100⌉` cells, in the existing healthy/caution/low roles, the number always beside it; an
   unknown is `♥ ?` (never an empty bar or `0%`), an over-window `over`, an assumed window `*`, an
   estimate `~`. Gold is `$` with two decimals, `~`, `<$0.01`, `$?`. The selected row's grown line
   then carries the project (on **both** copies — attention rows and tree rows), worktree (attention
   rows; a tree row's is the row above), harness, reason, badge words and `Lv` — never HP or gold
   again. Below 80 columns and in the plain mode nothing changes.
3. **Demand.** ADR-0050 Rule 2 becomes: the selected agent first, the `I`/detail subject, then — only
   while an immersive list at M or wider draws them with no overlay over it — the agent rows of that
   frame's layout, top to bottom, each Card once. Folded, scrolled-off and `d`-hidden rows are not in
   the layout and are not demanded. Each demanded Card keeps the 250 ms bound, its watch and the
   unchanged-bytes rule; a Card not yet read draws its pending form, never a zero. **Failure
   notices follow attention** (ratified by the operator, 2026-10-31): a ledger failure or recovery
   raises a notice only for the selected agent or the open info overlay's subject, as before. A Card
   demanded **only because its row is drawn** fails quietly on the row (`♥ ?`, `$?`) and `I` names
   the reason — a notice for every unreadable row would put a badge in every footer and bury the ones
   that matter. This is not a silent failure: the row says unknown, and `I` says why. A Card the
   shell never demanded keeps today's notice.
4. **The sheet A** (immersive, a list selection on an agent): from 125 columns the full sheet in the
   detail pane — the portrait (12×6 half blocks) beside `harness · class`, the state line, badges and
   `Lv`; HP with its tokens line, GOLD; `Stats` (tool calls, input, output, cached, model and the
   separately scoped times, slice 4's words); `Quest` (project, worktree, git, the Development · Review ·
   Merge cells, the PR in `No pull request` / `Pull request merged` / `GitHub disabled` / `unknown` /
   `stale` words); the actions; the Journal filling the rest. A short height draws the compact sheet
   (a 4×2 reduced portrait inline, one HP/GOLD line, labelled Stats and Quest pairs). 105–124 columns
   draw the short side A: the compact sheet at the pane's width (10, 20 and 29 cells), **its actions,
   and the remaining Journal** (the facts first, the Journal in what is left, `Journal needs more room`
   when nothing is); `I` there is the complete info. Every compact surface word-wraps its text to the
   width it has and never cuts it with a mark (a word wider than the line breaks between graphemes),
   so nothing is lost at 10 cells. Below 105, `I` on an agent is the compact sheet, its actions, the
   Journal filling the first screen, then every fact of today's `I` below in one scrolling column; an
   action key there acts as `esc` then the key. The pane's border keeps the agent's title. Overflow
   reads `+<n> facts · I all facts` (ascii `;`), `n` the hidden non-blank fact lines, cut at the pane's
   width like every pane line; no room reads `Journal needs more room`.
5. **Portraits.** The five shipped avatars are the toy's arts (`scribe`, `bone-artificer` — the toy's
   knight —, `wisp`, `tomb`, `necromancer`), chosen by `[theme.harnesses.*] avatar`, never by state;
   their pixels map to existing roles (only the eyes take the state's colour); ascii draws a per-avatar
   text portrait. The class is drawn inert beside the native harness name.
6. **The Journal is the preview.** One lane, one gate, one display policy: read only while drawn, for
   the selected verified pane, within the freshness bound, with room; no transcript or old-screen
   fallback, no history. Both modes speak one header and one set of statuses (Q44) — `<Name> · pane
   <id> · read <age> ago`, `blank screen`, `no verified pane`, `preview stale · the list last refreshed
   <age>`, `preview unavailable · <label>`, `<Name> needs more room` — where `<Name>` is `Journal` in
   the immersive mode and `Preview` in plain; plain's older words (`(blank screen)`, `no preview: …`,
   `preview paused — …`, `no room for the preview`) are replaced. Drawing attends nothing.
7. **Plain is unchanged** — except the Preview's header and statuses (decision 6) and Unknown's glyph
   (decision 1) — and so are the Finder's detail and every non-agent subject in both modes.

## Rejected alternatives

- **The toy's tomb for a Dead agent** — Q72 keeps the chosen avatar in every state.
- **A per-harness trim colour** — not a role (Q41); the facet role is shared.
- **The box titled `cc · the Scribe`** — every reader finds the agent by the title on the border, and
  the title block keeps harness and class inside.
- **Plain's preview keeping its older words** — Q44 gives both modes the header and the statuses; I24's
  "plain is unchanged" is about the rows.
- **A short side A without actions or Journal** — the arc's requirements ask narrow and short forms to
  preserve both.
- **A new overlay or key for the sheet's facts at 40** — the existing `I` scroll reaches every fact.
- **Demand every listed Card** — rows not drawn need no glance; I24 asks for the drawn ones.

## Consequences

- The immersive M row's title is narrower (26 cells of blocks where 20 or 4 were); S is unchanged.
- The ledger lane serves up to a screenful of Cards in immersive M; the desk reruns L3.4.
- Journeys that pinned today's look at M or in the pane run in plain explicitly; J50 covers the sheet.
- An ascii Unknown (`-`) and the Detached badge (`-`) share a spelling in different slots (I27).
- A test that reads a fact from the narrow immersive `I` reaches it the way a user does: it scrolls the
  overlay with its own `j`/`k` until the complete facts are drawn, through one shared helper
  (`agentlemancer-e2e`'s `Harness::read_info`/`wait_for_info`), in both presentations; a test whose
  subject is the plain M row (the harness word, the project column, a title that fits plain's title
  column) configures plain explicitly.

## Amendment 2026-10-31 — slice 5b (ADR-0053; rulings I28, I32, I33)

Decision 2's `⌈5p/100⌉` becomes the nearest cell, half up (full from 90 %, empty below 10 %, `<1%`
empty), on every bar. Decision 3's "with no overlay over it" is withdrawn (ADR-0050's amendment of
2026-10-31). Decision 4: every sheet form shows an unknown Stats value as `?` with one `? <reason>`
note per distinct reason under the facts; a compact sheet 80 cells wide or more draws Stats as a
two-column label/value table whatever the values' width — the value columns are bounded by the width
left after the labels and a longer value wraps inside its column — and narrower, one pair per line;
the narrow `I` from 80 columns draws the full 12 × 6 portrait; the sheet's overflow and no-room words wrap whole, never cut; the
Quest says a sentence once (a plain folder's `no git facts: plain folder`).
