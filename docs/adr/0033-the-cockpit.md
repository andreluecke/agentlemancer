# ADR-0033: The cockpit — zoom, the width cut, the detail pane and the full-screen Finder

**Status**: Accepted; amended 2026-10-17 and 2026-10-30
**Date**: 2026-10-16 (Arc 16)
**Amends**: the width contract of `crates/agentlemancer-ui/src/render.rs:1-7` and
`crates/agentlemancer-ui/design/density.toml` (audited under ADR-0014): "designed for 40, honest down to
30" gains a second layout at ≥ 80; ADR-0016's Finder (a table at ≥ 80, the same query surface);
ADR-0031's "Ranking" (a bridge focus record for a pane no tick lists takes no number); the
`MoveTargetUnresolved` rule of the default arrival's anchor (below).
**Authority**: the operator's intent for Arc 16 (doors "Zoom", "Width decides the layout", "The
detail pane", "The full-screen Finder", "The sidebar toggle"); the operator's rulings R3, R5, R6,
R9, T1, T2, T3 (amendment), T9, U5, W1, W3, W4 and W5 (Arc 14); measurements of WezTerm's zoom
mechanics (wezterm `20260917`) and of the toggle on niri (2026-10-16). This record keeps the
decisions that outlive the arc's build contract.

Code facts below were read at `4a8219d`.

## Context

agentlemancer has one layout, designed for 40 cells and honest down to 30 (`crates/agentlemancer-ui/src/render.rs:1-7`,
`DESIGN_WIDTH` `:223`, `MIN_WIDTH` `:227`). A wider pane draws the same list stretched; a
worktree's facts fit only in the `i` overlay (`render.rs:4387-4477`); nothing shows what an agent is
doing without going to its pane. The renderer is already a pure function of the frame it is given
(`crates/agentlemancer-ui/src/terminal.rs:223-235` clamps only to a measured `DrawLimit`).

WezTerm's zoom of one pane gives that pane the whole tab and keeps the others' slots; unzoom
restores the layout exactly when the window size is unchanged. Several
ordinary operations unzoom implicitly: activating another pane of the tab, a plain split, a Call
into the tab, killing the zoomed pane. agentlemancer already parses `is_zoomed` from every
tick's `cli list` (`crates/agentlemancer-core/src/ports.rs:216`; parsed at
`crates/agentlemancer-system/src/wezterm.rs:2026-2040`) and uses it for focus facts
(`crates/agentlemancer-core/src/reconcile.rs:3616-3638`) and two geometry guards (`wezterm.rs:1393-1422`,
`:1629-1651`). No zoom verb exists in the `Mux` port (`ports.rs:1444-1672`) and no `z` key exists
(`crates/agentlemancer-ui/src/input.rs:61-84`).

## Decision

### Zoom is WezTerm's, asked through the `Mux` port, and remembered nowhere

- `z` on the bare list (no overlay) asks WezTerm to zoom **agentlemancer's own pane**, or to unzoom it.
  The direction comes from **this tick's own observation** of that pane: `is_zoomed: false` sends
  `wezterm cli --no-auto-start zoom-pane --pane-id <own> --zoom`, `true` sends `--unzoom`. Never
  `--toggle`: the CLI's toggle takes a second list of its own, and an
  explicit direction makes a stale reading harmless — a `--zoom` of an already zoomed pane changes
  nothing, and the next press reads the new state.
- The verb is a new `Mux` method, `set_zoom(&self, pane: &OwnPane, zoom: Zoom)`. `OwnPane` is a
  core typestate minted only by `plan` from `PlanFacts`' observation of agentlemancer's own pane in this
  tick's list (`$WEZTERM_PANE`, read once at startup, `crates/agentlemancer-ui/src/view.rs:65-74`). So
  "zoom some other pane" is not a `Command` anyone can write down — the same argument
  `Command::SignalAgent` makes for its payload (`crates/agentlemancer-core/src/plan.rs:729-738`).
- `plan` refuses, with the reason as data, when agentlemancer is not inside WezTerm (no own pane), its
  pane is not in the latest tick's list, or that tick was accepted 2.5 s or more ago (the list has
  stalled, and a direction read from it is not acted on — step0-r2 audit). It never refuses
  because the tab holds one pane: zooming the only
  pane of a tab is accepted by WezTerm [INFERENCE: measured only for a pane left alone after it was
  zoomed; J27 measures the direct case], changes no width, and the layout
  simply follows the unchanged width.
- **Nothing is remembered.** agentlemancer stores no zoom state, in memory or on disk. Every implicit
  unzoom (Summon's split, a Call into the tab, a Jump within the tab, a split by hand) is observed
  as a narrower width on the next frame, and the layout follows. The next `z` reads the tick again.
- **No `gent zoom` subcommand, no half width, no bridge executor** (R1, R6, R9; non-goal 4). The Lua
  bridge stays one-way (ADR-0025): Lua adds no zoom capability the CLI lacks, and a bridge executor
  would be GUI-only and absent from the e2e mux (R9).
- **The arrival anchor no longer traps a zoomed sidebar that is alone in its tab.** Today a default
  arrival's anchor skips every zoomed pane and fails when none is left
  (`wezterm.rs:1410-1421`, pinned by `the_split_right_anchor_fails_when_every_pane_in_the_tab_is_zoomed`,
  `:3857-3871`). After `z` in a single-pane tab, agentlemancer's own pane is that zoomed pane, so every
  Summon, Resurrect and Call would be refused until a second `z`. When the own tab holds **only**
  agentlemancer's own pane, and it is zoomed, the anchor is that pane: a plain `--right` split off a
  zoomed pane unzooms and splits (measured: "split-pane --pane-id ag --right (off
  the zoomed pane): unzoomed"). A zoomed *other* pane is still never an anchor (its reported rect
  does not describe where it sits, `wezterm.rs:551-555`).
  The state is reachable today without `z`: a single-pane tab can stay zoomed after its last
  neighbour leaves. The operator ruled this (2026-10-16): `z` always sends the zoom verb, and the
  anchor falls back as above.

### Width decides the layout: one model, two widths

- The renderer stays a pure function of the measured frame width (R5). One constant,
  `COCKPIT_WIDTH = 80` (W1), and one function `render::layout(area) -> Layout`:
  - **width < 80** — the sidebar exactly as today: the list over the whole content area. 79
    columns is the sidebar, stretched as today.
  - **width ≥ 80** — **layout 3**: the left column is the list, exactly 40 cells
    (`DESIGN_WIDTH`), drawn by today's list code at width 40 — the same rows, order, sections,
    selection and scrolling (Arc 15's model unchanged, T2) — and the **detail pane** takes the
    remaining `width − 40` cells (≥ 40). The footer spans the whole frame, as today.
- It does not matter how the width arrived: a zoom, a hand-dragged divider, half of a 200-column
  window, or a tab that agentlemancer has to itself. A hand-dragged wide pane gets layout 3 (R5, W1).
- **One geometry per frame** (step0 F-1, F-9). The footer is computed once at the frame width;
  the content area, the band, the list's rows and the detail pane's regions (heading, facts,
  actions and their click zones, preview) are computed from it once, and drawing, the list's
  viewport, the git fact lane's plan, the preview's gate, the PR ask and mouse hit-testing all read
  that one value. Nothing recomputes a height or a split on its own.
- `crates/agentlemancer-ui/design/density.toml`'s bands become `sidebar = "34 .. 79"` and
  `cockpit = ">= 80"` (replacing the never-implemented `large = ">= 120"`, `density.toml:18`), as a
  document only: the cut is pinned by render and journey tests at exactly 79 and 80, and no test
  compares the document with the code (step0-r3 F-4).

**Revised 2026-10-17 by `ADR-0035` (Arc 17).** The section above stands as the record of what
Arc 16 shipped. Since `ADR-0035` (Y1) there are three layouts and a second cut at 120: **S** below
80 is the sidebar; **M** from 80 to 119 is the same list across the whole width, with more
columns and no detail pane; **L** from 120 is that list at 45 % of the width (at least 80, at most
the width less 40), one blank column, and the detail pane. The 40-cell left column is gone.
`density.toml`'s bands are `sidebar`, `m` and `l`. One geometry per frame still holds, and now
includes each row's height.

### What layout 3 draws: the detail pane

The detail pane describes **the selected row**, from the same `UiView` the list is drawn from, and
nothing a tick did not observe. Its content per selection kind (`Selection`,
`crates/agentlemancer-ui/src/state.rs:56-67`), in short:

- **A project** (`Selection::Crypt`): every line of today's project info (`render.rs:4490-4527`:
  project, path, listing, base), its kind, its hidden mark, its drawn worktree count and its agents
  by state, and the actions on a project header.
- **A worktree** (`Selection::Chamber`): every local fact the `i` overlay shows today
  (`render.rs:4387-4477`), its hidden mark, its places, its agents — **plus its pull request and
  that PR's checks** (W3; ADR-0034), and the actions on a worktree row.
- **An agent** (`Selection::Card` and `Selection::Attention`): the Card's title, state and reason,
  how long it has been in that state, its Harness, folder, worktree and branch, where its pane is,
  every badge it wears (`shadowrealm`, `detached`, `contested`, `superseded`, `lineage: N`), the
  actions on a Card in its state — **and the live preview of its pane** (ADR-0034).
- **Nothing selected**: one line saying so.

Each fact is spelled exactly as the info overlay spells it today (`Known` with its age, `Unknown`
with its reason, `not looked at yet`, `NotApplicable` with its reason), so the overlay and the
detail pane cannot disagree. Every foreign string is minted inert at its interpolation (ADR-0026).

**Every fact has a surface that shows it all** (step0 F-8, step0-r2 F-3). Facts and actions come
first; the preview gets only the rows left. When a fact line is not drawn, or is drawn clipped, the
pane's last fact line says so and names the route to the rest: one function per kind produces the
lines both the detail pane and the info overlay draw, and the info overlay wraps them, so it holds
every line and every character the pane did not show. `i` keeps Arc 15's meaning (a project, or a
worktree — on an agent row, its worktree) and its overlay now shows that subject's full detail
lines; a new key, **`I`**, opens the info overlay on the selected **agent** with the agent's full
lines. Both work at every width and scroll as the info overlay does today. In the Finder, where
printable keys type into the query, the info overlay opens on the selected Finder row — a Raised
Session, a Catalog-only Session or a hidden project — by a click on the detail pane's overflow
line or heading, and by **`ctrl-o`**, the Finder's one added key (the operator's ruling, beside
Arc 15's `ctrl-u`; it is unbound in every Finder mode today, and ignored while a
Session is armed or the pane picker is open); `esc` returns to the Finder exactly as it was.

**The detail pane is not a focus.** Keys act on the selection exactly as they do in the sidebar;
the detail pane lists the actions with their keys, and **a click on an action's label is that key**
(step0-r2 F-4): its zone records the key, and the click is dispatched through the same key
handler with the same state. So a click on `r rename` opens the rename field, on `s` the Summon
chooser, on `i` the info overlay, on `enter` for a worktree with several places the go-to picker,
on `x` the Slay confirmation — never a pre-built `Intent` that would skip the input, the chooser
or the confirmation the key goes through. The labels and the zones come from one function that
lists only keys the current surface binds. Clicks in the left column hit-test against the 40-cell
list. There is no second selection and no new key mode.

**Revised 2026-10-17 by `ADR-0035` (Arc 17; X4 (3), (6), Y11).** The section above stands as the
record of what Arc 16 shipped. Since `ADR-0035`, the detail pane is drawn in L only. It is
**curated and boxed**: a rounded box titled with its subject, holding aligned sections:
- a worktree's status (its cells in words), changes (including its last commit), agents and
  places;
- an agent's status;
- a project's path, worktrees and attention;
- then the actions, indented, still clickable as their keys.

An age shows only on a stale fact. It no longer spells every fact the info overlay does: the
internals (listing, `HEAD`, locked, prunable, folder present, hidden, the counting ages) moved out.
The **`i` and `I` overlays are now the surfaces that show every fact**, every line they had plus the
upstream, the last commit and the cells, at every width. The pane's last line still counts what it
could not show and names that key. When L draws with nothing selected it selects the top Needs you
agent, else the first worktree row. The preview drops a screen's blank tail.

### Overlays at ≥ 80 columns

Every overlay except the Finder keeps today's contract — it covers the whole content area, never a
floating box (`render.rs:135`, `state.rs:87-88`) — so while one is open the detail pane is not drawn
and no preview is read. The `i` overlay stays available at every width, because it is the only
place a 40-column sidebar shows PR and checks (W3).

### The full-screen Finder (T3 amendment, W5)

At ≥ 80 columns the Finder draws its results as a **table**, one line per Session — title, state,
harness, project/worktree, branch, age — in the left half of the frame, and the **selected
Session's facts in the cockpit's detail pane** in the right half, with the live preview when that
Session is Raised, alive and has a verified pane, and the frame leaves room for it. Its query line,
count line and key line, its facets, ranking, sort, keys and selection are unchanged (ADR-0016):
printable keys type into the query and `↑`/`↓` move the selection, which the detail pane follows;
only the result geometry changes. **Its detail pane offers the Finder's own keys** (step0-r2 F-5)
— `enter jump` or `enter raise`, `ctrl-t arm`, `ctrl-u unhide` where it applies, and in armed mode
that mode's keys — never a sidebar letter, which would type into the query; what the list offers
on the Session's own row is named in a dim, unclickable note. Columns shed in a fixed order when
the table is narrow (branch, then project/worktree, then harness, then age; never title or state),
and a value nobody knows is `?`, as the Finder's age already spells it — never blank. Below 80
columns the Finder is exactly today's.

### The sidebar toggle and the focus record it causes (T9, U5, W4)

The toggle is not agentlemancer code: it is `docs/wezterm.md`'s snippet and the operator's dotfiles.
Per tab it chooses a **plain `--left --cells 40` split** of the top-left pane when that
pane spans the tab's full height (then activates the sidebar), else **`--top-level` plus the
dummy-zoom heal**, exactly as measured. The heal creates and kills a one-row
dummy pane, so the Lua bridge can deliver a focus record for a pane that is gone a moment later.

**agentlemancer ignores a focus record for a pane no tick lists.** A bridge record whose pane is not in
the latest accepted tick's pane list takes no ranking number, and does not count as a delivered
bridge record for `FocusClock` (`crates/agentlemancer/src/run.rs:893-933`, `:2077-2083`), so it can
neither outrank a real place nor stop the next tick's `list-clients` reading from ranking. It
already cannot be a cast touch (`input.rs:1885-1907` requires the pane in this tick's view) and it
cannot clear Done: Done is cleared only by a `list-clients` reading of a pane this tick lists
(`reconcile.rs:3616-3623`) or by an attending reach in the tick's snapshot (`reconcile.rs:3502-3508`)
[INFERENCE: no bridge record becomes an attending reach; slice 3's test pins it]. A test pins all
three.

## Consequences

- The sidebar at 30–79 columns is unchanged, byte for byte, which the existing 30/40-column render
  tests keep proving.
- Every frame ≥ 80 columns is layout 3. The e2e harness gives agentlemancer a 100-column tab
  (`crates/agentlemancer-e2e/src/lib.rs:1797-1800`, `:795-802`), so every existing journey now runs in
  layout 3. An assertion about the list that the detail pane could also satisfy is checked on the
  list column **and** on the detail pane's own line for the same fact, so no claim is narrowed;
  an assertion on another pane's screen is untouched (step0 F-7).
- `z` in a tab where agentlemancer is alone zooms a pane whose width does not change: no error, no
  visible change. The anchor fallback above keeps arrivals working there.
- The detail pane shows nothing new about the world except PR, checks and the preview (ADR-0034):
  every other fact is one agentlemancer already had.
- `state.json`, the data-dir layout, the hook contract, the event and focus-feed formats are
  unchanged. Nothing about zoom, layout or selection is persisted.

## Rejected alternatives

- **`zoom-pane --toggle`.** It reads its own list and flips whatever it finds; with an explicit
  direction from the tick, a stale reading is a no-op, not an inversion.
- **Remembering "agentlemancer zoomed itself"** to restore after an implicit unzoom. R3: observe, never
  remember; WezTerm's unzoom already restores the layout exactly.
- **A layout toggle independent of width.** R5: the width decides; a layout that disagreed with
  the width would be a second source of truth.
- **The cut at 120** (`density.toml`'s old `large`). Half of a 200-column window is ~100 (R5, W1).
- **The detail pane as a focus with its own keys.** A second selection model doubles every key's
  meaning; the list's keys already act on the selection.
- **A floating overlay box at wide widths.** The overlays' full-area contract stays; it is what
  makes "an overlay hides the detail pane, and the preview stops" true by construction.
- **Pruning bridge records only at the next tick** (today's `retain_focus`, `state.rs:808-811`).
  The ranking prune happens after the damage: the record has already taken a number and suppressed
  the tick's own reading.

## Amendment 2026-10-30 (Arc 20 slice 5, ADR-0052)

**Status**: Accepted. In the immersive mode the detail pane of
a selected agent is the character sheet A — full from 125 columns, compact at a short height, the short
side A at 105–124 (the compact sheet, its actions and the remaining Journal; a form's text wraps, never
cut by a mark) — and `I` on an agent below 105 columns is the compact sheet, its actions, the
Journal and then every fact in one scrolling column. Plain, the Finder's pane and every non-agent
subject are unchanged.
