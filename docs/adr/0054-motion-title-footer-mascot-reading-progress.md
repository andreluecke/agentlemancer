# ADR-0054: Motion in immersive — effects, the title screen, the keycap footer, the mascot — and a first read's progress

**Status**: Accepted; amended 2026-11-01 and 2026-11-13
**Date**: 2026-10-31
**Amends**: ADR-0041 (its frame clock and motion policy are scoped: immersive's motion is this ADR's);
ADR-0050 (the lane sends a first read's progress; `LedgerStep::InProgress`'s `total` may be absent);
ADR-0051 (the presentation's moving parts).

## Context

The arc's ruled immersive set (rulings I3, I14) ends with the
parts that move: the action effects on their own row, the keycap footer and its tips, the title screen
while the first gather runs, and the necromancer in the list's empty corner. I17 asks for animations
that cost what they must and no more; I26 accepted immersive's drawing cost and I34 encodes it in the
desk instrument (+0.20 points of one core). At slice 5's desk the operator also ruled I29: a Card whose
first read is under way shows real progress — bytes read of the file's size — never a guess and never
anything that reads as health.

Today the only motion is ADR-0041's: the Needs you shimmer, the entry sweep and the Busy glyph, on a
100 ms frame clock the shell holds only while something moves. Every other wait of the shell is a wake.

## Decision

1. **One cosmetic clock, two ways to wake, one gate (Rule V).** All motion is a function of `UiState` and
   the clock the shell sets before each draw (time as data). Continuous motion — the shimmer, the sweep,
   the Busy glyph, the six effects, the title's letters — keeps ADR-0041's 100 ms frame clock, held only
   while `animating`. Discrete future changes — a tip's turn (two or more tips), a bout's *drawn* changes
   (its first, 400 ms in, and each after it; never its start or its end, which draw what rest draws) —
   are **one-shot deadlines**: the run loop's wait becomes a timeout at
   `next_deadline`, answered by one draw. **Motion is live only where a drawn cell visibly changes**: the
   pane is focused, no overlay is open, the thing that moves has a placed row (today's shimmer, sweep and
   Busy glyph included, in both presentations — Q58), and the change shows in the look: poses that draw
   alike in ascii schedule nothing; under `NO_COLOR` (read once by the shell) the shimmer and the entry
   sweep, which change a foreground colour only, hold no clock, an effect is its start and its bold
   half's end (its end draws what rest draws, so no wake — only a Bury's departing glyph has an end
   wake), and the sprite does not change; what nothing draws expires at the next draw, never on a wake of
   its own. A suppressed surface starts nothing and replays nothing.
2. **Six own-row effects on real outcomes only.** Summon and Resurrect 800 ms, Slay and Bury 700 ms,
   Needs you and Done 600 ms; brighten for the first half, fade for the second, in 100 ms steps; style
   only (the kind's existing role, bold while rising), never a glyph. Summon (a fresh spawn and a worktree
   landing alike), Resurrect and Slay fire when a later installed tick **observes** the outcome of a
   **clean** success (a Card in the newcomer's pane from a clean `Executed::arrived`; the slain Card Dead
   after a delivered signal) within 15 s — an arrival that carries a degradation or a failure (the mux's
   partial results, a landing's title fault) is recorded truthfully and animates nothing;
   Bury when its save succeeded; Needs you and Done when a Card **present at the previous install in a
   known state** changes to Waiting or Done — a Card with no prior state (backfill, a late arrival, a
   reappearance) is not a transition. Every drawn copy of the Card animates; a folded or scrolled-off Card
   animates nothing and nothing is replayed. A buried row's empty rectangle is painted until its end
   unless real content takes it; it is never in a row, hit or selection model.
3. **The title screen** replaces the list and the pane while the first gather is awaited, in immersive:
   the mascot's coloured sprite, two blank lines over the toy's block letters (ruling I36, amended below),
   where they fit, `Waiting for the first observation`, and an
   observation-scope notice as `Observation failed: <reason>` (inert). No lane line and no percentage:
   the first gather is one indivisible value. Dismissed by the first accepted gather. **The startup policy
   is an allowlist decided before any mutation**: `q`, `ctrl-c`, `?`, `esc` and the navigation keys pass;
   every other key says `Still reading Sessions` and changes nothing; the mouse is ignored; the shell
   refuses every world-effect entry while the first gather is awaited.
4. **The keycap footer is a stack in the arc's order.** In immersive every present clause keeps its own
   line(s), top to bottom: the notice's summary, progress (the sweep's, and the flash of a creation, a
   removal or the offer's removal, which the shell raises with `UiState::report_progress`), the armed guidance, the flash;
   then today's ordinary keys as keycaps (`j/k`, `?`, `q`; ascii `[key]`), the same words; then, from 92
   columns, one context-filtered tip — `Space folds this row`, `Enter jumps to this Session`, `I shows all
   facts`, each only when that key would do exactly that — turning every 15 s (two or more eligible), the
   wait reset by input. The one footer-composed key clause besides the hint, the sweep's `space · enter ·
   esc`, is capped too. No clause hides another (Arc 17's ruling that a notice never hides the armed
   clause holds), none is dropped; one clause alone is today's footer; plain is unchanged.
5. **The mascot.** The toy's 14 × 7-cell necromancer in the list's empty bottom-left corner, never over
   a row, no hit zone. After one minute without local input while focused, and at least two minutes
   after the last bout started, one 6 s bout: a pose every 400 ms, one 200 ms blink at 3.2 s, a speech
   bubble from 0.4 s to 5.4 s when it fits. It says only what is true now, in a fixed order, rotating,
   no adjacent repeat when another is true; a saying that stops being true is removed at once. The
   party is the **tracked set** — the Cards the list draws and the tracked Dead Cards a hidden project or a
   glob-hidden worktree leaves out of it — and its spend is said only when every member's own cost is
   current and known, a hidden member's read never asked for.
6. **`[list] animation = "off"` stills every motion** — the effects, the mascot's bouts, the tips, the
   title's letters and the refusal shake included — with static equivalents; no cosmetic deadline. Plain
   gains no motion.
7. **Cancellation clears a motion's state, decided before the paint (Rule C).** An overlay, a resize, focus
   loss, a Card no longer drawn and content taking the room each clear the *state* of every finite motion
   they apply to — the six effects and a Bury's departure, the entry sweep's timestamp (the Card stays unread
   and bold), the refusal shake (its thread stopped by the shell; an overlay cancels it except the Finder, the surface the shake is drawn on — ADR-0017 — which may start and keep it), tips' wait, the mascot's bout and speech,
   the title's letters — never only the clock that drew it; nothing cancelled is replayed, and a motion whose
   surface is unavailable when it would start does not start. A cancellation that depends on the frame
   (a resize, a Card with no placed row, real content in a departure's rectangle) is decided by
   `UiState::settle_frame` **before** the buffer is painted, from the layout about to be drawn, so no frame
   draws a relocated or colliding motion; a departure has no row by definition and lives until its own
   deadline unless content takes its rectangle or the surface is cancelled.
8. **A first read's progress (I29).** The reader's own `InProgress { read, total }` is sent by the lane
   as `LedgerWake::Progress` — only while no `Ok` reading was ever sent for the Card, once per chunk the
   lane already reads. `total` is `Option<u64>`: opencode, which reads rows, has none. The book shows
   `floor(read·100/total)` for a first read whose generation and total stayed the same, otherwise
   `reading` with no number. It is drawn as `reading 38%` wherever the Card's vitals would be — the
   row's HP block (its gold block blank), the second line, the sheet, `I`, plain's pane — in dim text,
   never a heart, a cell or a health colour. A held reading being refreshed, a failure and an unknown
   keep today's forms. The reader's numbers are those of the source it is reading at that step (a
   Claude Code or omp read moves from its main file to an ancestor or a subagent file); the book takes
   one series of one generation, one total and a `read` that never goes back, and says `reading` with no
   number from the first step that breaks it.
9. **The desk instrument counts each wake cause on its own and grants none a capacity it did not observe.**
   A test-only census of the cockpit's tasks (`/proc/<pid>/task`, sampled every 10 ms) sees the frame
   clock — and the refusal shake's thread — because they are threads the shell holds only while they run:
   a *sustained* run (at least 90 ms) over the steady set of the `off` look's still window is a clock. The
   cockpit's terminal output under util-linux `script` (each draw's hide-cursor sequence, stamped) gives
   the draws; each is explained only by an event whose cause was observed in that window: an **ordinary
   gather** (a logging `wezterm` wrapper on the cockpit's `PATH` stamps every `wezterm cli list` /
   `list-clients`; the ticker's wake and its answer are the control's measured draws per gather, capacity
   exactly one per ordinal or one pair per gather, and a gather that drew less than its control is
   named), a key the test sent, a predicted one-shot deadline (a bout's drawn changes, every tip turn), or
   a frame clock the census saw — and none in a cancellation window, which builds no such event. There is no
   per-second allowance: a recurring main-thread deadline that takes an ordinary draw's place is named. While
   the first gather is held the ticker still wakes and draws: those wakes are placed on the ticker's own
   1 s lattice (its phase read from the cockpit's ordinary gathers) and their count must equal the tick
   trace's `coalesced_ticks` for that very gather, or the run fails; the drain threads of every subprocess
   wait the wrapper observed are taken out of the census, so a slow gather is no frame clock and a clock
   beside it is still seen. The hold itself is bounded **inside the cockpit's own 2 s `wezterm` call
   deadline** — each gated call waits for the journey's release or 1.6 s, whichever is first, and logs which
   — because a call production had to kill is accepted as `wezterm cli unreadable` and ends the title by
   timing, not by the release; production's timeout is never lengthened for an instrument, and the release
   is acknowledged by the call in progress at it. The `offscreen` window is settled at the tall height the
   complete-facts reader supports and the pane shortened and scrolled only afterwards. What output cannot
   tell is stated, not hidden. Every window's stimulus (the held first gather, the bout,
   the Bury, the tip's change) is required, never skipped, and the instrument is exercised against the
   built cockpit — a visible Waiting and Busy population, a held first gather with an injected cosmetic
   deadline, the offscreen runner in both presentations — before it is trusted. The idle-CPU limit is
   +0.20 points (I34).

## Rejected alternatives

- **A deadline thread per wait.** The loop already blocks on its one receiver; a timeout on that wait
  is the deadline, with no thread to start, stop or race.
- **Holding the frame clock through a bout.** A bout changes its cells at sixteen known instants; a
  10 Hz clock would draw sixty frames for them.
- **Animating the toy's sparkles, motes and crumbling letters.** I3 drops the wisps and floating text;
  a glyph replaced on a live row would hide I23/I27's meanings for the effect's length.
- **Deciding an effect from the action's request or from an arrival alone.** A refused, failed or partial
  action would animate success; only an observed, clean success is a fact.
- **A percentage from opencode's spent bytes, or a zero total for "unknown".** The first is 100 % at
  once, the second a sentinel; `Option` says absence.
- **A one-slot footer in either order.** The arc's order (notice first) would let a standing notice hide
  every refusal's remedy; today's order (armed, then notice) hides a notice behind the armed clause against
  the arc's requirements. A stack shows each, in the arc's order, and a single clause is today's footer. Ranking
  the removal and creation reports by where today's producer puts them (as flashes) would leave them
  below armed guidance against the arc's requirements: the report is classified, not its producer.
- **Guarding only `Act` on the title screen.** `Spellbook`, `CreateWorktree`, `DesignatePortal`,
  `SurveySweep` and overlays also reach the world; an allowlist is the one rule that cannot miss one.
- **Exempting today's shimmer and Busy glyph from focus and visibility.** Q58 says an unfocused or covered
  pane cancels; a gate that only removes frames loses no state.
- **Gating the clock without clearing the state.** A cancelled entry sweep resumed at frame 3 after an
  overlay and a refusal shake's beat thread outlived a focus loss; a cancel that stops only what draws
  leaves the motion to replay.
- **Settling a frame after it is painted.** A resize or a collision would draw one relocated or colliding
  frame, and a departure (no row) would be dropped for want of one.
- **A measured per-second draw allowance for ordinary wakes.** One erroneous main-thread deadline a second
  took the place of an ordinary draw and read as explained; capacity is observed per gather.

## Consequences

- `crates/agentlemancer-ui/src/animation.rs` (pure tables and rules) and new `UiState` cosmetics; the
  shell gains `next_wake`, `PendingEffect`/`EffectWatch`, `Executed::arrived` (a `SpawnArrival` with its
  `clean` decision, beside — not replacing — `execute.rs`'s `Arrival` decision enum), `Batch::arrivals`, `UiState::report_progress`, `world_held` and reads `NO_COLOR`
  once (`UiState::set_monochrome`); the ledger port's `total` becomes
  `Option<u64>` and the lane a `Progress` wake. No state-file, event-file, data-dir, hook-contract or
  tick-trace change; no new dependency; no new config key.
- macOS is UNVERIFIED for every part of this ADR; the existing macOS paths are unchanged.

## Amendment (2026-11-01, Arc 20 slice 6's desk, rulings I36 and I37)

The operator, after the desk's screenshots:

- **I36, the title.** The title screen's art is the mascot's coloured sprite (the toy's hooded
  figure, 14 × 7 half-block cells), the same one the list's corner draws. It was the toy's `NECRO`
  avatar. It stands **two blank lines** above the block letters, so it no longer touches them. The
  lit letters run a gradient across the name, from `role.facet` to `state.done`, with the top row
  lifted toward `text.selected`. While the letters light, the newest one flares bold in
  `text.selected`. These are the same 100 ms frames that already lit the letters, so no new wake
  is added. With animation off, under `NO_COLOR` or after a cancellation, every letter is lit at
  once and none flares.
- **I37, `NO_COLOR`.** Without colour a sprite pixel is either drawn or not, so the half-block
  sprite left the dark face drawn: a solid silhouette with no eyes. Under `NO_COLOR` the face pixels
  are now left out, the eyes and the smile drawn inside the hole. The mascot and the title share one
  drawing (`render::mascot::draw_sprite`). The mascot still rests under `NO_COLOR` (its poses stay
  a colour-only change in the schedule), so no frame is added.


## Note (2026-11-13, Arc 22 slice 4) — the Bar fade and the footer's reserved rows

- **The Bar fade** is a seventh finite motion, on a Spell bar slot (ADR-0058's amendment of this date), not on a Card's
  rows: it starts when a keyed Spell's execution is accepted — `CastSettlement::Spawned`, the commit of history at the
  first attempted effect (ADR-0057/S1 D18), the UI's one notification of it; the `Step { at: 1 }` footer is installed
  before any worker runs and is followed by every pre-effect refusal, so it starts nothing — only with the gate open
  (animation on, focused, no overlay) and the slot drawn; it is pending until the next settled frame stamps its start. It
  lasts 1500 ms in 100 ms steps (levels 100 93 86 … 6), the slot's background blending from its flash role (`role.confirm`, the operator's C5 pick) back to its
  idle one, then it is gone. Time is data (`bar_fade_level`). The frame clock runs only while it is alive and its slot
  drawn; under `NO_COLOR` every cell of the slot is bold (only) for the 1500 ms — the idle slot carries no attribute under `NO_COLOR`, so it is a visible change — and `next_deadline` offers its one end; with
  animation off none starts. Rule C clears it with every other finite motion (an overlay, a resize, a focus loss), and a
  slot the settled frame no longer draws or that changed drops it; nothing replays, no settled frame demands a redraw.
  A click that arms a Spell slot clears a live or pending fade too (one drawn state per slot; the armed cap is constant),
  and an accepted cast clears an arming before it starts its fade; a disarm leaves the idle slot at once, never the
  fade's remainder. The fade's whole 1500 ms is its contract: every 100 ms step holds its level to its
  last millisecond and the slot is idle at 1500.
- **The keycap footer** keeps this ADR's stack. With a Spell bar drawn the keycap line is the footer's last left row (a tip
  above it), so the bar's rows never move under a clause; while a Spell is armed its block may take the keycap line's and
  the tip's rows (never a clause), and with no bar the stack is unchanged.

## Note (2026-11-13, Arc 22 slice 4's desk, OP-11) — monochrome means no cell carries a colour

`NO_COLOR` styling is modifiers alone (the **Look class** `Flat` and every bold-only or dim form of this ADR and of ADR-0058's amendment). crossterm 0.29 writes an empty-parameter `ESC [ m` for a colour command under
`NO_COLOR` and ratatui-crossterm queues a cell's colours after its modifiers, so a modifier on a cell whose colours differ from its left neighbour's was reset before its text — the forms were invisible in the
operator's terminal. **Rule: under monochrome no cell of any frame carries a colour other than `Color::Reset`** (fg, bg and underline); the one place that is enforced is `render::draw_frame`'s last statement
(`monochrome_pass`). No form, word, deadline or role changes; only what reaches the terminal.
