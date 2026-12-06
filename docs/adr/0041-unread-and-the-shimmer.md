# ADR-0041: Unread, read by a click — and the Needs you shimmer

**Status**: Accepted; amended 2026-10-23, 2026-10-24 and 2026-10-31
**Date**: 2026-10-21
**Amends**:
- ADR-0029 "Attendance is exactly two signals": the **focused pane** is no longer one. Attendance
  is a completed **Jump** or a **read** — a plain left click on one of the Card's rows, or `enter`
  on it. Its criterion 4 (the zoom clause) is withdrawn; its sentence "a turn that ends while its
  own pane is focused never shows `Done`" no longer holds.
- ADR-0035's 2026-10-21 addendum: the `NEEDS YOU` header, coloured `state.waiting` there, now also
  shimmers.
- `crates/agentlemancer-ui/design/README.md` rule 7: bold is also an unread agent's title.

**Authority**: the operator's rulings of 2026-10-21. They chose variant 6, the continuous shimmer,
and bold-until-clicked unread rows with the row sweep of the prototype. On the three questions put
to them they ruled: (1) click or Enter reads, and pane focus is "too brittle"; (2) unread is kept in
memory only, "we can decide to persist it later"; (3) this replaces the backlog item "a Done that
lasts until it was really looked at".

## Context

A finished turn is the report the operator most wants to read, and Done (ADR-0029) is how the
list says one is waiting. ADR-0029 cleared it on two signals: a completed Jump, and the focused
pane's tab. The second fails in both directions. `list-clients` keeps naming a pane after the
WezTerm window loses OS focus (A-Q21). So a Done landing in a tab the operator had left on screen,
while they worked in another application, was cleared with nobody looking. A Done in a pane
sharing a tab with the sidebar never showed at all.

Separately, the operator asked that an agent entering Needs you be noticed at a glance, without
reading the list.

## Decision

### Attendance is a Jump or a read

`Reach::Read` joins `Reach::Jump` as the only attendance (`Reach::is_attendance`). The UI logs a
read for every plain left click on an attention row or an agent row of a Card, and for `enter` on a
Card in the list or in the Finder. A click that arms or Jumps is also a read. Moving the selection
with `j`/`k` is not. The shell drains the log into the next installed snapshot's `attended`, as it
drains armings (`UiState::take_reads`).

`derive_done` no longer reads `TickSnapshot::focus`, and `looked_at_panes` and `FocusFacts` are
gone. The focus reading stays on the snapshot and in `gent doctor`, and the shell still ranks the
go-to picker's places by it. The `seen` mark, its door and its arithmetic are unchanged; only who
may trigger a clear changed.

Consequence, accepted: a turn that ends in the pane the operator is typing in shows Done until
they click it or Jump there.

### Unread

A Card is **unread** from the install at which it entered Needs you — a Waiting or Done Card that
was not one at the previous install — until it is read. The first install has nothing to compare
with, so every Card already in Needs you then is unread. A Card that leaves Needs you is
forgotten, and is unread again the next time it enters. Unread lives in `UiState`, in memory
only: a restart reads every Needs-you Card unread again. That over-shows rather than hides, and
costs nothing on disk.

An unread Card's title is **bold** on both of its rows. A Done Card is unread by definition: the
read that clears its bold also clears the Done, and it leaves Needs you on the next pass.

### The shimmer and the entry sweep

While the list animates:

- the `NEEDS YOU n` header, drawn in `state.waiting`, carries a `text.selected` head with a halo
  across its cells, one cell per 100 ms frame, six frames between passes;
- for 3 s after a Card entered Needs you, the same head with a trail in its state's colour crosses
  its title on both rows.

Both are pure functions of `UiState`'s clock, which the shell sets before every draw
(`UiState::set_clock`). A frame without a clock moves nothing, so render tests stay deterministic.
`config.toml`'s `[list] animation = "on" | "off"` (default `on`) turns both off. A bad value refuses
startup, like every `[list]` key.

The motion carries no meaning of its own: the header's count and the row's state word say the
same. That keeps the no-colour-only-meaning rule.

### The frame clock

`poll::spawn_frames` sends `Wake::Frame` every 100 ms. The cockpit loop holds it only while
`UiState::animating` is true: animation on, no overlay, and either a `NEEDS YOU` header among the
rows or a row still sweeping. It drops the clock otherwise, so a still list wakes nothing. A frame
wake owes no pass and no gather, only the draw every wake ends in.

Measured on the development machine with the release build in an `gent-qa` playground: 0.45 % of one core with
`NEEDS YOU` shimmering, against 0.30 % for the same list still, over 20 s each.

## Rejected alternatives

- **Keep focus as attendance, add a dwell time.** No threshold is measured, and a wrong one
  silently clears a Card nobody read — ADR-0029's own refusal.
- **Persist unread in `state.json`.** A one-way door for a view hint. The operator deferred it.
- **The one-shot shimmer** (the toy's variant 8) **or a shimmer only while unread** (variant 12).
  The operator chose the continuous shimmer; `[list] animation = "off"` is the way out.

## Consequences

- `crates/agentlemancer-core/tests/focus_clears_done.rs` is renamed
  `attendance_clears_done.rs`. Its focus and zoom tests became one test: no focus reading clears.
  Its look tests now read. `done_seen.rs`'s two focus clears are Jumps.
- Regressions:
  - `crates/agentlemancer-ui/tests/rows.rs`: bold on both rows until a click on either; `enter` reads
    and `j`/`k` do not; the sweep's three seconds and a return; the sweep's cell per frame; the
    header's shimmer; when the list animates.
  - `crates/agentlemancer/src/run.rs`: `a_read_is_one_read_reach_on_the_next_installed_snapshot`.
  - `crates/agentlemancer/src/config.rs`: the `[list] animation` key.
- `gent doctor`'s Focus section says the reading no longer clears a Done.

## Addendum 2026-10-23: a Done's read waits for the selection to leave it; selection is not bold

Operator feedback from daily use: (1) a click on a Done row in Needs you moved it out of the
section before the second and third clicks could arm it and Jump; (2) the bold never seemed to
reset.

- **The read of a Done Card is held while that Card stays selected** (`UiState::read`,
  `UiState::take_reads`). The click still reads it — its title loses its bold at once — but the
  `Reach::Read` that clears the Done reaches the core only once the selection is on something
  else. Until then the row stays where the operator is clicking; the third click's Jump clears the
  Done by itself. A held read whose Card stops being Done before it is released is dropped
  (`UiState::note_needs_you`), so it never clears a later turn's Done. A read of a Waiting Card is
  delivered at once, as before: it clears nothing.
- **A selected list row's title is no longer bold** (`design/README.md` rule 7): it was bold for
  being selected, which read as unread after the click that had read it. Selection keeps its tint
  and `text.selected`; bold in the list now says unread alone.
- Regressions: `crates/agentlemancer-ui/tests/rows.rs`
  (`a_click_on_a_done_agent_holds_its_read_until_the_selection_leaves_it`, and the selected row
  read non-bold at once) and J34, whose three clicks now land on the line the first one hit.

## Addendum 2026-10-24: a Busy agent's glyph turns

Asked by the operator on 2026-10-24 ("can we make the working glyph animated? If it eats too much
CPU, then rather not").

- **A Busy agent's state glyph turns** on its attention row and its agent row while `[list]
  animation` is on: one frame per 200 ms (`BUSY_STEP_FRAMES` = 2 frames of `FRAME_MILLIS`),
  through `GlyphTier::busy_frames` — `◐ ◓ ◑ ◒` in `unicode` (the still glyph first), the Fira
  Code spinner arcs U+EE06–EE0B in `nerdfont`, the still `*` alone in `ascii`. Under `per_state =
  false` nothing turns (Busy is Idle's `●`). The header counts, a folded worktree's glyph block,
  the Finder and the detail pane keep the still glyph. `design/glyphs.toml` records the frames and
  their font check; `gent doctor`'s glyph rows print them.
- **`UiState::animating` also holds the frame clock while a row of a Busy agent is drawn** and its
  glyph turns (`Glyphs::spins`). Nothing else changes: an overlay and `animation = "off"` still
  stop the clock, and a frame wake still owes no pass and no gather.
- **Cost, measured 2026-10-24** on the development machine (a 16-core desktop), a release build in an `gent-qa`
  playground at 120 columns with one Busy agent, 30 s each: 15 CPU ticks of 10 ms (0.50 % of one
  core) turning against 8 (0.27 %) with the `?` overlay holding the clock off — about 0.2 % of one
  core for the turning glyph. The debug build measured 1.6 % against 0.9 %.
- Regressions: `crates/agentlemancer-ui/src/theme/glyphs.rs`
  (`a_turning_busy_glyph_is_never_another_states_shape_and_starts_where_it_rests`,
  `only_a_busy_glyph_turns_and_only_with_distinct_shapes_and_a_step`, the file-and-table check)
  and `crates/agentlemancer-ui/tests/rows.rs`
  (`a_busy_agents_glyph_turns_on_both_its_rows_with_the_clock_and_rests_with_animation_off`,
  `the_list_animates_while_needs_you_is_drawn_a_row_sweeps_or_a_busy_glyph_turns`).

## Amendment 2026-10-31: the motion policy scoped (Arc 20 slice 6, ADR-0054)

This ADR's frame clock stays the one clock for continuous motion, held only while something moves.
Immersive's motion — the six own-row effects, the title screen's letters, the keycap footer's tips and
the mascot's bouts — is ADR-0054's: continuous parts on this clock, discrete future changes as one-shot
deadlines of the run loop's own wait, never a frame between them. `[list] animation = "off"` now
stills every motion of both modes, the refusal shake included (its flash stands); plain gains no motion.
An effect locally overrides the entry sweep on its rows while it runs; the Busy glyph keeps turning.
