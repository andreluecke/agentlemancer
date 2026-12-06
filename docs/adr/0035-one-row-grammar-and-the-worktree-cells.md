# ADR-0035: One row grammar at every width, and the worktree cells

**Status**: Accepted; amended 2026-10-18, 2026-10-20, 2026-10-21, 2026-10-24, 2026-10-29 and 2026-10-30
**Date**: 2026-10-17 (Arc 17)
**Amends**:
- ADR-0025 D2: a left click on a Card selects **and arms** it → a click only selects; a second
  click arms; a click on the armed Card Jumps.
- ADR-0031 V1 ("Every agent of a worktree is a row under it") and its where-badge: only Idle,
  Unknown and Dead agents are rows under their worktree; the where-badge is replaced by three cells.
- ADR-0033 W1 ("width ≥ 80 — the left column is the list, exactly 40 cells"): three layouts, S,
  M and L.
- ADR-0034 W3 ("Where PR and checks show: the detail pane and the `i` overlay") and its asking
  gate ("a 40-column sidebar with no overlay asks nothing"): the PR's state shows as cells on every
  worktree row, and the lane asks for the visible rows in every layout.

**Authority**: the operator's intent for Arc 17; the operator's rulings Y1–Y14 (Round 8) and X4
(2)–(6) (Round 7); the toy's layout `5` and the arc's reference screens as the reference for
layout, design and UX (Y13). This record keeps the decisions that outlive the arc's build contract.

> 2026-12-03, moved from CONTEXT.md: a worktree's short name never changes with its visibility, a collapse or an
> arriving agent, and a plain folder's row uses its title. This record's body is left as written.

Code facts below were read at `731cced`.

## Context

Arc 16 drew the 40-cell sidebar list at every width and added a detail pane at ≥ 80 columns
(ADR-0033). The operator compared it against the toy at their real widths — 40 (the sidebar), 92
(half of their monitor) and 187 (full screen) — and found:
two-line agent rows; a grey, cryptic where-badge with `local` on every row; every working agent
listed twice, once in its section and once under its worktree; a 40-cell list beside half a screen
of nothing; a flat detail page of internals; PR facts only in the detail pane. The first redesign
(Round 7) gave the three widths different row shapes and was rejected; Round 8 ruled one grammar.

## Decision

### Three layouts, one grammar (Y1)

- **S** below 80 columns: the list over the whole content area. **M** from 80 to 119: the same
  list at the full width, with more columns, and no detail pane. **L** from 120: M's list (45 % of
  the width, at least 80, at most the width less 40) plus the detail pane.
- A wider layout only **adds**: M adds columns to S's rows; L adds the detail pane to M. A row's
  shape never changes between layouts.
- The renderer stays a pure function of the measured width; zoom is unchanged (ADR-0033). One
  geometry per frame still holds: the band, the list's rows and their heights, the detail pane
  and every hit zone are computed once and read by draw, keys, mouse and the lanes.

### Agent rows (Y2, Y3, Y5, X3)

- An agent is **one line** in every layout. Waiting and Done agents are listed in **Needs you**,
  Busy ones in **Working** — and only there. Idle, Unknown and Dead agents are **quiet rows** under
  their worktree. One Card, one row: the second view ADR-0031 gave every sectioned Card is gone.
  An expanded Lineage fold is drawn right after its head's row, wherever the head is listed; which
  ancestors fold behind a head is unchanged ("same worktree").
- A section row is glyph · title · age (the age in the state's colour); M and L add worktree
  (short name) · harness (`cc`/`oc`/`om`) · reason. A quiet row is glyph · title · age, plus the
  harness in M and L.
- **Only the selected row in Needs you or Working grows a second line**, carrying what its
  columns do not show: worktree · harness · reason in S; in M and L the cut title or reason, and
  nothing when nothing is cut. Quiet rows never grow; the tree is their context.
- Row height is therefore no longer fixed per row kind: it is a function of the row, the
  selection, the layout and the width, **computed once per frame**, and every reader (scroll,
  draw, hit-test) reads that one result.
- The reason is a short word from a closed set, from facts agentlemancer already records; a row with no
  recorded reason reads its plain state word (Q1).

### Worktree rows and the three cells (Y6–Y9, Y13, Y14, X4 (2), (5))

- Every layout: short name · **development · review · merge** cells · `✎` for uncommitted changes ·
  one coloured glyph per agent, most urgent first. M and L add ahead/behind and lines changed. No PR
  number and no failing check's name in the list.
- **Fill is the stage reached; colour is health** (green fine, yellow pending, red failing, grey no
  data). Development: empty local only, half pushed without a PR or a draft PR, full a ready PR;
  its colour is CI. Review: empty no review yet, half changes requested (red) or open threads
  (yellow), full approved with no open threads. Merge: empty not merged, half merge queue or
  auto-merge (yellow; red when the queue failed or it conflicts), full merged. A closed PR: merge
  full and red.
- No PR, `gh` off, or `gh` Unknown: development from git alone, review and merge empty — never a
  guessed cell. A review GitHub reported more reviewers or threads for than were read is never
  approved: known blocking evidence still shows, otherwise the cell reads "not fully read" (empty,
  grey). "Merged" without a PR is not detected (Y10).
- Shapes `□ ⬓ ■` (unicode and nerdfont), `- = #` (ascii); packed in S, spaced in M, L and the
  detail pane.
- A worktree's name drops the prefix every folder of its project shares up to a `-` — every
  folder no `[worktrees] hide` glob matches, so hidden run worktrees do not erase a project's
  prefix, and an agent arriving in a hidden worktree changes no name; the main checkout reads
  `main`. The Finder, the detail pane's title and `i` keep the full name.

### The list's other rows (Y12, X4 (4))

- A divider line between the sections and the first project.
- The project header: its pill and its attention counts; `(N)` and the `f` strip go.
- The `b x` strips go. Bury, Slay and "Finder here" stay on their keys and on L's clickable
  detail-pane actions.

### The click (Y4; amends ADR-0025 D2)

A left click only **selects**. A second click on the selected agent **arms** it; a click on an armed
agent **Jumps** and disarms. Looking costs nothing; casting by mouse costs one click more.
Worktree rows keep "a click selects, a click on the selected row goes" (T5). Right click and
ctrl+left (Call, Resurrect) and `ctrl-t` are unchanged.

**Revised 2026-10-18 (Arc 17 follow-up, operator feedback).** A double click on an unselected agent
ends **armed** (select, then arm), and the operator could not see it: the armed row looked merely
selected, and the footer's `armed` clause yielded to any flash or notice (they had `!5`), so the
agent cast itself into the next pane that took the focus. Three changes, none to the click itself:

- An armed row has its own background, the theme role `surface.armed` (warm; held by the contrast
  gate like both selection tints), on every line, focused or not, over the selection tint; and its
  first cell draws the tier's armed mark (`➤`, ascii `&`), so colour is not the only carrier. The
  Finder's armed card takes the same tint.
- **Right click on the armed row disarms** and leaves it selected — no Call. Right click on any other
  row, and ctrl+left everywhere (the armed row included), still Call or Resurrect.
- The footer says `armed <title>` whenever a Card is armed, behind the notice badge if there are
  notices. Arming clears a stale flash; a flash raised after arming shows until the next key or
  click, then the armed clause returns.

### When the `gh` lane asks (Y6; amends ADR-0034)

- The lane is asked for **every visible worktree row** in every layout, the 40-column sidebar
  included, plus the worktree whose `PR:` line the detail pane or `i` draws. An overlay that covers
  the list asks only for what it draws. The config key, the 60 s cache, the 1 s gap, the 10 s kill,
  the 100-point floor and the 32-branch chunks are unchanged.
- The query adds the review and merge fields the cells need, read-only. Measured on 2026-10-17 it
  costs about twice today's query (2 → 5 points at 11 branches). A review or merge change does not
  move a branch tip, so it shows at the next refresh (at most 60 s).
- The cache still expires per branch, so a newly visible branch is asked at once. A refresh for a
  repository also carries that repository's branches whose answers are at least half the TTL old,
  so one repository's branches converge onto one refresh a minute instead of one each.

### The detail pane (L only; X4 (3), (6), Y11)

Boxed and titled; aligned labels; sections status (the cells in words), changes, agents, places,
actions. Internals move to `i`, which loses nothing. An age shows only where a fact is stale. When
L draws with nothing selected it selects the top Needs you agent, else the first worktree row, else
nothing. The preview trims blank bottom rows before taking its tail.

The changes section shows the worktree's last commit (subject and date), which ADR-0032's fact lane
now reads with one more guarded `git log -1` of the **sampled** `HEAD` oid — never the name `HEAD` —
bound to that oid; an unborn branch has none ("no commit yet"), a failed read is Unknown. A failing
CI reads as counts in words ("2 of 5 checks"); the check's name is not read (Q8, Q9).

## Consequences

- Every list test that pinned two-line rows, the strips, the `(N)` count or the where-badge's
  strings is rewritten to the new grammar; the claims they made about scrolling,
  hit-testing and ordering are kept.
- The e2e journeys that need the detail pane run at ≥ 120 columns; the harness's 100-column tab is
  now M.
- The 40-column sidebar now reaches GitHub through the user's `gh` whenever it shows a worktree
  row with a pushed branch and the config key is on — before, only the cockpit's `PR:` line did.
  The Blast Radius row ADR-0034 added is amended to say so.
- `state.json`, the data-dir layout, the hook contract, the event and focus-feed formats and the
  config keys are unchanged.

## Rejected alternatives

- **Different row shapes per width** (the Round 7 draft): the operator rejected it — moving from the
  sidebar to the half-width window should not change how an agent reads.
- **Two lines per agent everywhere**: wastes L's width and S's height.
- **Every agent also under its worktree** (V1): listed twice, at twice the height.
- **A coloured where-badge with PR and check names** (X2's first form): too much text in 40 cells;
  three cells say the same in 3–5.
- **Shapes B (`◧`) and C (blocks)**: B sits beside Busy's `◐`; C reads as a bar chart (Y9).
- **"Merged" from the local base when there is no PR**: the local base is routinely stale; Y10
  leaves user-defined classifiers for later instead.

## As built (Arc 17 close-out, 2026-10-17)

The decisions above stand as accepted. This section records what shipped on `arc17/polish` (BASE
`731cced`), the implementer rulings R15–R25 that refined it during the build (R1–R14 were
ruled at Step 0 and are the build contract), and every deviation from the text above or the plan.
Commits are the branch's; the squash to `main` keeps their messages.

### What shipped, per decision

- **Three layouts (Y1)**, slice 1 `fe87141`. `Layout::of` draws S below 80, M from 80 to 119, L
  from 120; L's list is `l_list_width` (45 % of the width, at least 80, at most the width less 40),
  one blank column, then the detail pane: 84 and 102 cells at 187. Before each L draw with nothing
  selected, `UiState::select_initial` selects the top Needs you agent, else the first worktree row
  drawn, else nothing; S and M select nothing until the first key. Heights are computed once per
  frame (Q2, R1) by `row_lines` in `list_layout` into `ListLayout.heights` beside its
  `band`; `content_lines`, `separator_lines` and `row_footprint` are gone (slice 3 `bf955dd`).
- **Agent rows (Y2, Y3, Y5, X3)**, slice 3 `bf955dd`. As decided. The reason is the honesty word,
  else the **Cause** (`permission`, `approval`, `question`, `form`, `screen`), else the plain state
  word. The cause comes from the attention event's kind, note and tool, or from the screen rule's
  new `word` (`crates/agentlemancer/src/rules/claude.toml`, manifest `2026.10.17.1`); no tool name is
  ever shown (Q1 (a)). Badges are one glyph each on line 1 and words on the grown line
  (Q5 (a)), so in M and L the selected row also grows when it wears a badge.
- **Worktree rows and the cells (Y6–Y9, Y13, Y14, X4 (2), (5))**: the facts in slice 2 `1b36d29`,
  the drawing in slice 5 `d451487` (`crates/agentlemancer-ui/src/cells.rs`, one source for the row, the
  detail pane and `i`). As decided, plus:
  - R2: the base branch's row and a detached one draw blank cells;
  - R3: git Unknown is no data, and an Unknown uncommitted fact draws a dim `?` in `✎`'s slot;
  - R4: the five-cell agent-glyph column, whose hidden count is exact or says it is a floor;
  - R10: colours from existing roles. `surface.rule` measured at least 3.55:1 against both
    selection tints in all three themes, so the contrast gate gained that row and no-data cells
    draw in it.

  `✎` is `%` in ascii (Q4). Short names are computed in `reconcile` as `Chamber.short` (Q10).
- **The list's other rows (Y12, X4 (4))**, `bf955dd`. `Row::Divider` (R5) is `─` in `surface.rule`,
  ascii `_`. The project header is its pill plus `◆ ✓ ◐` counts, each drawn only when non-zero
  (R7). `(N)`, the `f` strip and the `b x` strips are gone with `card_action_at`,
  `crypt_action_at` and their `?` rows (R8).
- **The click (Y4)**, slice 4 `d451487`, as decided. ADR-0025 D2 carries the revision note; J34
  (`click_journey.rs`) drives it on a real WezTerm; J17 now arms by select, then click.
- **When the `gh` lane asks (Y6)**, `1b36d29`:
  - R9: every visible worktree row in every band, one `RepoAsk` per project, the drawn `PR:`
    line's worktree first.
  - R14: a refresh carries its repository's branches whose answers are at least 30 000 ms old.
  - The query adds the review and merge fields the cells need, still read-only.
  - `Merged` and `Closed` stay `PrState`'s only. `MergeProgress` is `Open`, `Queued`,
    `QueueFailed`, `AutoMerge` or `Conflicting` for an open PR, so the two cannot disagree.
  - An absent or malformed new field makes that PR's answer Unknown. This includes an
    `autoMergeRequest` whose `enabledAt` is missing or not a date-time string or null (s2-facts
    F-2, `5b7c714`).
- **The detail pane (X4 (3), (6), Y11)**, slice 6 `d451487`, then `67d9f9a`:
  - a rounded box titled on its border with the subject's full name, and the curated sections;
  - `i`/`I` keep every line they had, plus the upstream, the last commit and the cells in words;
  - the last commit is read by `git log -1 --no-show-signature --format=%s%x00%cI <sampled oid> --`.
    An unborn branch is `Inapplicable::Unborn` ("no commit yet"), with no call;
  - `Chamber.upstream` carries `[gone]`, independent of the location, and is shown in the detail
    pane only;
  - a failing CI reads `CI failing: n of m checks`;
  - the preview drops a screen's blank tail, and a blank screen reads `(blank screen)`;
  - the action labels are indented two cells, with their click zones;
  - the preview follows one blank line, under a dim `── preview · pane N · age ──` rule.

### Rulings R15–R25 that refined it

- **R15** (`bf955dd`): with one-line rows the viewport is nearly always full, so when rows follow
  the selection the list keeps its last line for `… n more`.
- **R16** (`bf955dd`): two linked worktrees with the same short name each draw their
  distinguishing path tail.
- **R17** (`bf955dd`): badge glyphs end the title column. In S that is the slot before the age; in
  M and L the worktree, harness and reason columns follow them.
- **R18** (`bf955dd`): a screen-corroborated Waiting with no rule word reads `screen`, never the
  plain state word.
- **R19** (`bf955dd`): section headers carry their counts (`NEEDS YOU n`, `WORKING n`).
- **R20** (`bf955dd`, widened by `a2a4942`): everything this arc draws goes through the glyph tier:
  - the cells, `✎`, the arrows, the minus and the dash are in a new `[glyphs.mark]` slot;
  - the separators go through `Glyphs::separator`;
  - the preview rule reuses the divider glyph.

  Older than the arc and left for later: the list's truncation mark (`render::truncate`
  reads the default tier only), the header's not-looked-at `…`, the curly quotes around a place's
  tab title, and `—` in footer notices, help and the go-picker.
- **R21** (`b506fdb`): a detail fact shows its age only when the fact is older than twice its
  lane's refresh (10 s git, 60 s `gh`). This replaces the plan's "older than its lane's refresh",
  under which rows waiting their turn flickered an age in and out.
- **R22** (`b506fdb`, s3-rows F-1): with `theme.per_state = false`, a row that carries no word for
  its state draws the theme's state word, dim, before its age.
- **R23** (`b506fdb`, s3-rows F-2): when a tick moves the selected agent to another row, the
  selection moves to its one new row (`UiState::follow_selection`, at the tick's install).
- **R24** (`67d9f9a`; ADR-0032's revision note): the fact lane keeps a row's last full answer
  while its `FactKey` holds, with its original learned time. Without this, rows flickered between
  a fact and `…`. A changed key is never served, and Unknown stays Unknown. The list's cells are
  not dimmed for a kept answer.
- **R25** (`e848a83`, s456 F-1; amended at the final visual pass): a worktree row's ↑↓ column
  (9 cells) and lines column (15) draw the exact token whenever it fits; a token that does not
  fit draws its counts of 1 000 or more as `Nk` and of 1 000 000 or more as `NM` (floor); a compact
  token that still does not fit is cut with the tier's truncation mark, never with digits silently
  dropped. The exact counts stay in the detail pane and `i`.

### Deviations

1. **The worktree row keeps its 3-cell lead** (the indent and the `> ` marker), where the plan
   drew 2 (`d451487`). `rows.rs`, J17 and J34 pin the marker.
2. **A not-yet-asked fact draws a dim `…`** in `✎`'s slot and in the M/L fact columns, so a blank
   never reads as clean (`d451487`; an extension of R3, which ruled only Unknown).
3. **The where-badge's `merged`, `n/m` and `empty` tokens left the row** with it: the merge cell is
   the PR's alone (above, "Merged without a PR is not detected"). `i` still shows those git facts
   (`d451487`).
4. **The rule's word travels on `RuleMatch.word`** instead of being looked up through
   `RuleSet::rule(index)`. The step that applies the pick holds no `RuleSet`; the
   result is the same (`bf955dd`).
5. **`Cause` has no lexicon `Phrase`.** `Cause::word()` gives one word in both vocabularies,
   because the lexicon test requires a phrase's two columns to differ (operator's option (B)).
   `Term::Cause` was added for CONTEXT.md's new heading (`bf955dd`).
6. **Three Waiting sources carry no cause** and read their honesty or plain state word (`bf955dd`):
   - opencode's waiting level read on attach;
   - a Waiting raised only by a corroborating activity hint;
   - Claude's prose notification messages.
7. **A screen-rule Waiting reads its rule's word** (`permission`) in M and L, not `screen`, which
   only `I` shows as the reason (`bf955dd`).
8. **The last commit shows its date, not an age**: this record says "subject and date", and the
   view has no wall clock for a commit's date (s456 visual pass).
9. **J32** (`layouts_journey.rs`), which the plan assigned to slice 1, was written only at the
   s456 close (`2e9f2c8`). Slice 6's new tests were written after its code, not test-first
   (`d451487`).

Every edited, renamed or deleted pre-existing test is named with its reason in its slice's commit.

## 2026-10-18: `d` hides the Dead agents

The operator asked for a list without its Dead agents. `d` toggles it, in memory and for the
session only; `config.toml`'s `[list] dead = "shown" | "hidden"` (default `shown`) chooses where
each session starts, and an unrecognized value refuses startup naming the file, the key, the line
and the accepted values, like every other non-cosmetic key. Nothing is written to `state.json`.

- **What hides**: every Dead quiet row and every Dead folded ancestor (`view::rows` takes the
  toggle). An open Lineage fold lists only its living ancestors; a living head stays, a Dead head
  goes with its fold. A worktree row's agent-glyph column leaves Dead agents out too. A Card the
  tick has no state for is not known to be Dead and keeps its placeholder row.
- **Never silent**: while hidden, the list's header line ends with `k dead hidden`, `k` being
  every Dead Card this tick (collapsed and folded ones included, like `◆n ✓m`); the line is taken
  for that alone when nothing waits and nothing is Done. The section headers keep their counts at
  column 0 (R19). `d` flashes which way the list now reads, and `?` lists it.
- **The selection**: a selected row `d` hides moves to the row `j` would have selected from it,
  else the nearest one above (`UiState::step_off_vanished`).
- **Not filtered**: the Finder, so Resurrect stays reachable, and `i`/`I`.

Tests: `crates/agentlemancer-ui/tests/rows.rs`' `d` section (40, 92 and 187 columns in every tier),
`crates/agentlemancer/src/config.rs`' `[list]` tests, and J35
(`crates/agentlemancer-e2e/tests/dead_toggle_journey.rs`) on a real WezTerm.

## 2026-10-18: revised by `ADR-0037` (Arc 18, layout flow)

The decisions above stand as the record of what Arc 17 shipped; `ADR-0037` revises these:

- **No L (Y1, Y11).** S below 80 columns, M from 80 with the list capped at 92 columns, and the
  detail pane revealed beside it from 105 — its short form below 125, the curated detail of
  "The detail pane" above from 125. `l_list_width` and its 45 % are gone. The pane's first draw
  with nothing selected selects the top Needs you agent, else the first worktree row, keyed to the
  pane instead of L.
- **One anchoring rule** replaces "a row's shape never changes between layouts": S's columns never
  move, M adds its columns to their left, and only the cells' spacing moves at 80. The reason
  column is a fixed 24 cells (R1), and under `per_state = false` the state word is one block in S
  and M alike (R22 becomes Arc 18's R15).
- **Copies (Y2, Y3, R13, R23).** Every agent has its agent row under its worktree whatever its
  state; Needs you and Working list a copy of each Waiting, Done and Busy agent, and
  `[list] sections = "hidden"` leaves them out. A selected row of a Waiting, Done or Busy agent
  grows wherever it is listed; quiet rows never grow. An open Lineage is drawn under its head's
  agent row only. An open worktree draws no agent glyphs, a folded one every agent's.
- **Arming a worktree (Y4).** A worktree row is selected, armed (`surface.armed_chamber`, `⇨`,
  ascii `$`) and then gone to; it is never Cast. A click elsewhere on a project header than its
  fold arrow only selects it.

Tests: `docs/acceptance/layout-flow.feature` names each oracle; `docs/acceptance/row-grammar.feature`'s
scenarios were amended to these rules in place.

## Addendum (2026-10-20, bugfix-2, Accepted): an answer kept by its OIDs draws no age — R21 narrowed

Ruled by the operator as G4 ("hide the age"); it lands with bugfix-2 slice 3 and ADR-0032's
bugfix-2 revision note.

**Why.** R21 ages a detail fact past twice its lane's refresh, because it means "a fact its lane
should have refreshed by now and did not" (`stale_age`, `crates/agentlemancer-ui/src/render/cockpit.rs:2066-2085`).
Since bugfix-2 the fact lane keeps an answer read from sampled OIDs for as long as the refs lane
samples those OIDs — possibly hours — and never asks it again meanwhile. Under R21 as built the pane
would say `· 40m ago` on an answer whose OIDs the refs lane re-verified seconds ago.

**The rule.** In the detail pane, a Known answer keyed by sampled OIDs draws **no age**:
- **lines** (`lines_spans`, the `answer_spans` call at `cockpit.rs:2259`);
- **ahead/behind** of each remote (`:2280`);
- **last commit** (`:2166`; its commit date stays).

Such an answer is served only while the refs lane still samples the OIDs it was read from; once
they change it is dropped, never served (ADR-0032), so an age would never mean what R21 means.
Everything else keeps R21 unchanged: **status** (the uncommitted counts, `:2364-2368`, asked again
every 10 s), the base (`base_spans`), and the cells line's git location, upstream and `gh` answer
(`cells_spans`, `:2222-2232`). Unknown and NotAsked never drew an age and still do not. The list's
cells are unchanged.

**Where it lands.** `answer_spans` (`:2090-2104`, whose Known arm applies `stale_age` at `:2101`)
gains the distinction for its three OID-keyed callers; the regressions are slice 3's renderer
tests.

**As built (slice 3, 2026-10-20).** `answer_spans` keeps R21; its three OID-keyed callers (lines,
each remote's ahead/behind, last commit) call `kept_answer_spans`, the same spans without the age;
both share `answer_spans_aged`. Regressions: `crates/agentlemancer-ui/tests/cockpit.rs`
`an_answer_kept_by_its_oids_draws_no_age_and_status_keeps_its_age`, and
`a_gone_upstream_is_said_and_a_stale_fact_says_its_age_while_fresh_ones_do_not`, whose aged fact is
now the status counts.

## Addendum (2026-10-21, Accepted): one second line in every band — Y3 narrowed

Ruled by the operator on 2026-10-21 ("keep the second line always to worktree, harness and
reason"), after reading the M list at 92 columns.

**Why.** Y3 grew a selected row in M and L only when a column cut its title or reason, and then
drew the cut text whole. With harness titles longer than M's title column (omp's are), the second
line was the title again — the same words twice, nothing new. A second line has to carry what the
first does not.

**The rule.** The selected row of a Waiting, Done or Busy agent grows a second line in **every**
band, S's line: an attention row's worktree · harness · reason, an agent row's harness · reason
(its worktree is the row above), then its badges' words. Never the title. A quiet row still never
grows. The whole title is in the detail pane and `I`. Row height is now a function of the row and
the selection alone (`render::row_lines`); one geometry per frame is unchanged.

**As built.** `AgentText::grows` is `listed`; `grown_second_line` has no band. Regressions in
`crates/agentlemancer-ui/tests/rows.rs`:
`the_selected_attention_row_grows_with_its_worktree_harness_and_reason_at_every_width`,
`in_m_a_cut_title_is_never_repeated_on_the_second_line_and_a_badge_word_follows_the_reason`,
`a_selected_agent_row_of_a_waiting_agent_grows_with_harness_reason_and_badges_not_its_worktree`,
`in_m_a_selected_agent_row_never_repeats_its_cut_title_and_a_quiet_row_never_grows`; and
`crates/agentlemancer-ui/tests/render.rs` `a_cut_reason_is_cut_visibly_and_never_lost`.

The same ruling coloured the **Needs you** section header `state.waiting` (was `text.dim`, like
Working's), so a section that exists only while someone is needed is seen at a glance; Working
stays `text.dim`. Pinned by `the_divider_and_the_counts_draw_in_their_roles_and_the_ages_in_theirs`.
It also shimmers since ADR-0041 (`[list] animation`).

## Addendum (2026-10-24, Accepted): an attention row names its project; the worktree moves down

Ruled by the operator on 2026-10-24 ("in the NEEDS YOU and WORKING section, we shouldn't name the
worktree in the first row but the project. And then the worktree in the second row when the agent
is selected").

**Why.** The sections mix every project, and a worktree's short name (`ψ fix-1`) does not say
which project it belongs to; the project does. The worktree is still one selection away.

**The rule.** In M an attention row's 16-cell column, 49 cells from the right edge, names the
**project** (`Crypt::title`, minted inert, cut with the truncation mark), where it named the
worktree: the project of the Card's worktree, else the project listing it unplaced
(`(no folder)`), else nothing. The selected row's second line is unchanged — `ψ short` · harness
· reason, then the badges' words — so the worktree is there in every band. S's first line still
has no such column; an agent row has none either (its worktree and project are the rows above).

**As built.** `render::draw_attention_card` and `project_of`. Regressions in
`crates/agentlemancer-ui/tests/rows.rs`, each marked EDITED:
`attention_rows_draw_glyph_title_and_age_and_m_adds_project_harness_and_reason`,
`every_agent_rows_fact_column_keeps_its_distance_from_the_right_edge`,
`a_resize_sweep_moves_no_agent_row_column_but_the_title_within_a_band` and
`worktree_rows_and_a_selected_attention_rows_second_line_draw_the_short_name_minted_inert`.

## Amendment 2026-10-29 (Arc 20 slice 4, ADR-0051, I11): S draws no changed-line counts

**Status**: Accepted.

"M and L add ahead/behind and lines changed" is read as stated, and S's half is now written down: a
worktree row below 80 columns draws **no** `+x −y` counts (the operator's I11: at 40 columns they
overload the row); from 80 the counts are drawn as before, and the info overlay, the detail pane and
the slice-5 Quest keep the full counts. The code already drew S so (`ChamberRowColumns::of` gives S no
lines column); the slice adds the regression at 40, 79, 80, 92 and 187 in both theme modes.

## Amendment 2026-10-30 (Arc 20 slice 5, ADR-0052, Q44)

**Status**: Accepted. The preview words above — `(blank
screen)` and the `── preview · pane N · age ──` rule — are replaced in **both** modes by `blank screen`
and `── <Name> · pane N · read <age> ago ──`, `<Name>` being `Journal` in the immersive mode and
`Preview` in plain.

## 2026-11-10: `.` hides the Dead agents; `d` removes a worktree

Ruled by the operator on 2026-11-10. The toggle of the 2026-10-18 note above moves from `d` to `.`
(period); everything else that note decided stands — what hides, the `k dead hidden` count, the
selection, `[list] dead`, and what is not filtered.

**Why.** `d` now removes a worktree (ADR-0043's amendment of 2026-11-10: the operator's terminal at
work never delivered `D`, and `d` doing two jobs was disliked). `.` is the usual "toggle hidden
entries" key of TUI file managers (yazi, nnn), and the ASCII tier already draws a Dead agent's glyph
as `.`. `d` no longer toggles the Dead agents; there is no alias.

**Words.** The flash names the new key: `<Dead> agents shown — press . to hide them` and
`<Dead> agents hidden — press . to show them`, compact `<Dead> shown (.)` and `<Dead> hidden (.)`,
`<Dead>` being the vocabulary's word; the `?` key map lists `.` in both vocabularies.

**Tests renamed** for the key: `crates/agentlemancer-ui/tests/rows.rs`
`dot_hides_every_dead_row_and_the_header_line_says_how_many_and_dot_shows_them_again`,
`an_open_worktree_row_draws_no_agent_glyphs_whether_or_not_dot_hides_the_dead`,
`a_selection_on_a_row_dot_hides_moves_as_j_would_and_one_dot_keeps_stays`,
`the_key_map_lists_dot_in_both_vocabularies` and
`a_worktree_whose_only_agents_are_dead_has_no_arrow_and_no_glyphs_while_dot_hides_them`;
`crates/agentlemancer-ui/tests/cockpit.rs`
`the_short_form_of_a_worktree_shows_every_agents_glyph_whatever_dot_hides_from_the_list`;
`crates/agentlemancer-ui/src/lineage_vitals_tests.rs`
`an_ancestor_a_fold_the_viewport_dot_s_or_plain_hides_is_not_demanded`; and
J35 `j35_dot_hides_and_shows_the_dead_agents_starting_from_the_config`.
