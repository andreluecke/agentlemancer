//! Arc 22 slice 4 — the immersive footer's Spell bar through today's public UI API (ADR-0058's 2026-11-13 amendment,
//! ADR-0054's note of that date).
//!
//! S4-A1 (fit), S4-A2 (clicks and arming) and S4-A3 (the finite fade, time as data) at the UI's seam: real frames
//! drawn into a `TestBackend`, `handle_mouse` and `handle_key` as the shell calls them, `set_spell_footer` as the
//! coordinator calls it. Black-box: no S4 API is named — a slot is found by the cells the bar's geometry puts
//! it in, an arming by the footer's words, a cast by the digit's own outcome (`SpellbookAction::CastKey`), a
//! fade by the slot's background. The journeys J72–J75 prove the built cockpit.
//!
//! The tests that pin an absence (below 80 columns, plain, no key, an overlay, a short frame) pass before the slice
//! by design; every presence, click and motion test fails until the bar exists.

#[path = "support/scene.rs"]
mod scene;
#[path = "support/spell_bar.rs"]
mod spell_bar;

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{CardState, ChamberId, HarnessKind};
use agentlemancer_core::spell::catalog::{FileDetail, SpellRevision};
use agentlemancer_core::spell::definition::StepKind;
use agentlemancer_core::spell::{SpellId, SpellName, SpellRefusal, Transcript};
use agentlemancer_ui::render::{footer_lines, frame_at};
use agentlemancer_ui::spell_bar::armed_lines;
use agentlemancer_ui::{
    Animation, ArmedSubject, CastSettlement, GlyphTier, Glyphs, KeyCode, KeyEvent, KeyModifiers,
    KeyOutcome, MouseButton, MouseEvent, MouseEventKind, Overlay, PaneFocus, PerState, RoleName,
    Selection, SpellFooter, SpellbookAction, ThemeChoice, ThemeMode, UiState, bar_slots, draw,
    handle_key, handle_mouse, handle_mouse_as_drawn, load_design,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use scene::{PROJ, Scene, card, frame, id, ts, ui_of};
use spell_bar::{
    DISABLED, FIVE, NINE, Spec, assert_drawn_at, bar_start, blank, catalog, drawn_at, key, mark,
    slot_x, spell_id,
};

const HEIGHT: u16 = 20;

/// One repository project with one Idle agent: nothing in the list moves by itself.
fn world() -> Scene {
    Scene::new(vec![(
        card(
            id(HarnessKind::ClaudeCode, "s1"),
            CardState::Idle,
            "agent one",
        ),
        true,
    )])
    .into_repository("proj")
}

fn agent() -> Selection {
    Selection::Card(id(HarnessKind::ClaudeCode, "s1"))
}

/// A UI in `mode` and `tier`, sized `width` × `height`, with `specs` as its visible catalog (none when empty).
fn ui_with(mode: ThemeMode, tier: GlyphTier, width: u16, height: u16, specs: &[Spec]) -> UiState {
    let mut ui = ui_of(mode, tier);
    ui.set_frame_size(width, height);
    ui.select(agent());
    if !specs.is_empty() {
        ui.set_spell_catalog(catalog(1, specs));
    }
    ui
}

fn immersive(width: u16, specs: &[Spec]) -> UiState {
    ui_with(
        ThemeMode::Immersive,
        GlyphTier::Unicode,
        width,
        HEIGHT,
        specs,
    )
}

/// What the shell does before a paint at `ms`: the clock, the cosmetics, the layout and its settle.
fn settle(ui: &mut UiState, scene: &Scene, ms: i64, width: u16, height: u16) {
    ui.set_clock(ts(ms));
    let view = scene.view();
    ui.advance_cosmetics(&view);
    let layout = frame_at(&view, ui, width, height);
    ui.settle_frame(&layout);
}

/// One draw at `ms`, as the shell makes it.
fn draw_at(ui: &mut UiState, scene: &Scene, ms: i64, width: u16, height: u16) -> Buffer {
    settle(ui, scene, ms, width, height);
    frame(width, height, &scene.view(), ui)
}

fn keyed(specs: &[Spec]) -> Vec<Spec> {
    specs
        .iter()
        .copied()
        .filter(|spec| spec.key.is_some())
        .collect()
}

/// The compact slot's text: the digit and the two-cell Glyph slot (G17).
fn compact(spec: &Spec) -> String {
    format!("{}{}", spec.key.unwrap_or(0), glyph_cells(spec))
}

/// The Glyph slot's two cells as text: a two-cell glyph, or a one-cell one and its written space.
fn glyph_cells(spec: &Spec) -> String {
    match spec.glyph {
        Some("🔥" | "🌿" | "🔍") => spec.glyph.unwrap_or_default().to_owned(),
        Some(raw) => format!("{} ", raw.trim_end_matches('\u{FE0F}')),
        None => "✧ ".to_owned(),
    }
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    mouse(MouseEventKind::Down(MouseButton::Left), column, row)
}

fn right_click(column: u16, row: u16) -> MouseEvent {
    mouse(MouseEventKind::Down(MouseButton::Right), column, row)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The footer's text, its rows joined by a space (wrap aside).
fn footer_text(ui: &UiState, scene: &Scene, width: u16) -> String {
    footer_lines(&scene.view(), ui, width).join(" ")
}

/// Whether the footer says `digit`'s slot is armed.
fn says_armed(ui: &UiState, scene: &Scene, width: u16, digit: i64) -> bool {
    let text = footer_text(ui, scene, width);
    text.contains("armed") && text.contains(&format!("click again or press {digit}"))
}

fn cast_of(digit: i64) -> KeyOutcome {
    KeyOutcome::Spellbook(SpellbookAction::CastKey { key: key(digit) })
}

// ---- S4-A1: fit ------------------------------------------------------------------------------------

#[test]
fn s4_a1_no_bar_below_80_in_plain_with_no_key_or_under_an_overlay() {
    // With no bar the footer is today's byte for byte, and no click there casts or arms anything.
    let scene = world();
    let view = scene.view();
    let cases: [(ThemeMode, u16, &[Spec], bool); 6] = [
        (ThemeMode::Immersive, 40, &FIVE, false),
        (ThemeMode::Immersive, 79, &FIVE, false),
        (ThemeMode::Plain, 92, &FIVE, false),
        (ThemeMode::Plain, 187, &FIVE, false),
        (ThemeMode::Immersive, 92, &FIVE[5..], false),
        (ThemeMode::Immersive, 187, &FIVE, true),
    ];
    for (mode, width, specs, overlay) in cases {
        let mut with = ui_with(mode, GlyphTier::Unicode, width, HEIGHT, specs);
        let mut without = ui_with(mode, GlyphTier::Unicode, width, HEIGHT, &[]);
        if overlay {
            let _ = handle_key(press(KeyCode::Char('?')), &mut with, &view);
            let _ = handle_key(press(KeyCode::Char('?')), &mut without, &view);
            assert_eq!(with.overlay(), &Overlay::Help, "the key map is open");
        }
        let drawn = draw_at(&mut with, &scene, 0, width, HEIGHT);
        let today = draw_at(&mut without, &scene, 0, width, HEIGHT);
        assert_eq!(
            footer_lines(&view, &with, width),
            footer_lines(&view, &without, width),
            "{mode:?} at {width} (overlay {overlay}): today's footer words"
        );
        if overlay {
            // The key map itself lists the catalog's digits (S3's dynamic `?`): only the footer is today's.
            let footer = frame_at(&view, &with, width, HEIGHT).footer;
            for y in footer.y..HEIGHT {
                assert_eq!(
                    row_text(&drawn, y),
                    row_text(&today, y),
                    "{mode:?} at {width}: footer row {y} under `?`"
                );
            }
        } else {
            assert_eq!(
                drawn, today,
                "{mode:?} at {width}: today's frame, cell for cell"
            );
        }
        for x in [
            width.saturating_sub(4),
            width.saturating_sub(10),
            width / 2 + 2,
        ] {
            for y in [HEIGHT - 2, HEIGHT - 1] {
                for _ in 0..2 {
                    let outcome = handle_mouse(left_click(x, y), &mut with, &view, width, HEIGHT);
                    assert!(
                        !matches!(
                            outcome,
                            KeyOutcome::Spellbook(SpellbookAction::CastKey { .. })
                        ),
                        "{mode:?} at {width}: a click at ({x}, {y}) is never a cast without a bar"
                    );
                }
                assert!(
                    !footer_text(&with, &scene, width).contains("click again or press"),
                    "{mode:?} at {width}: nothing is armed without a bar"
                );
            }
        }
    }
}

#[test]
fn s4_a1_the_compact_bar_from_80_to_124() {
    // One row — the footer's last, the keycap row — right-aligned with a one-cell margin, each slot
    // the digit and its Glyph slot, one cell apart; the keycaps keep the left.
    let scene = world();
    let slots = keyed(&FIVE);
    for width in [80_u16, 92, 104, 124] {
        let mut ui = immersive(width, &FIVE);
        let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
        let last = HEIGHT - 1;
        assert_drawn_at(
            &buffer,
            0,
            last,
            "j/k move  ? keys  q quit",
            "the keycap line is the footer's last row",
        );
        assert_eq!(
            bar_start(width, slots.len()),
            width - 20,
            "{width}: five compact slots take 19 cells"
        );
        for (index, spec) in slots.iter().enumerate() {
            assert_drawn_at(
                &buffer,
                slot_x(width, slots.len(), index),
                last,
                &compact(spec),
                &format!("{width}: slot {index}"),
            );
        }
        assert!(
            blank(&buffer, last, width - 1, width),
            "{width}: the right margin is blank"
        );
        assert!(
            blank(&buffer, last, 24, bar_start(width, slots.len())),
            "{width}: nothing between the keycaps and the bar"
        );
        assert!(
            !drawn_at(&buffer, slot_x(width, slots.len(), 0), last - 1, "1"),
            "{width}: the compact bar is one row"
        );
    }
}

#[test]
fn s4_a1_the_hotbar_from_125_eight_cells_and_ten_from_187() {
    // Two rows, ` k glyph` above, the name cut to the slot (grapheme-safe, the tier's mark) below.
    let scene = world();
    let slots = keyed(&FIVE);
    for (width, cells, long) in [
        (125_u16, 8_u16, " Rebuil…"),
        (186, 8, " Rebuil…"),
        (187, 10, " Rebuild …"),
    ] {
        let mut ui = immersive(width, &FIVE);
        let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
        let (top, bottom) = (HEIGHT - 2, HEIGHT - 1);
        assert_drawn_at(
            &buffer,
            0,
            bottom,
            "j/k move  ? keys  q quit",
            "the keycap line is the last row",
        );
        for (index, spec) in slots.iter().enumerate() {
            let x = slot_x(width, slots.len(), index);
            assert_drawn_at(
                &buffer,
                x,
                top,
                &format!(" {} {}", spec.key.unwrap_or(0), glyph_cells(spec)),
                &format!("{width}: slot {index} top"),
            );
            let name = if spec.name.len() > usize::from(cells - 1) {
                long.to_owned()
            } else {
                format!(" {}", spec.name)
            };
            assert_drawn_at(
                &buffer,
                x,
                bottom,
                &name,
                &format!("{width}: slot {index} bottom"),
            );
            if index + 1 < slots.len() {
                assert!(
                    blank(&buffer, top, x + cells, x + cells + 1),
                    "{width}: a one-cell gap after slot {index}"
                );
            }
        }
        assert_eq!(
            slot_x(width, slots.len(), slots.len() - 1) + cells,
            width - 1,
            "{width}: the last slot ends one cell before the edge"
        );
        assert!(
            blank(&buffer, top, width - 1, width) && blank(&buffer, bottom, width - 1, width),
            "{width}: margin"
        );
    }
}

#[test]
fn s4_a1_overflow_counts_what_does_not_fit_and_opens_the_spellbook() {
    // The first k slots in digit order, the rest counted in `+N`; a click on `+N` is `S`. The compact bar holds
    // all nine.
    let scene = world();
    let view = scene.view();
    let mut ui = immersive(124, &NINE);
    let buffer = draw_at(&mut ui, &scene, 0, 124, HEIGHT);
    for (index, spec) in NINE.iter().enumerate() {
        assert_drawn_at(
            &buffer,
            slot_x(124, 9, index),
            HEIGHT - 1,
            &compact(spec),
            "124: every slot",
        );
    }
    for (width, shown, plus) in [(125_u16, 6_usize, "+3"), (150, 7, "+2"), (187, 8, "+1")] {
        let mut ui = immersive(width, &NINE);
        let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
        let top = HEIGHT - 2;
        for (index, spec) in NINE.iter().enumerate().take(shown) {
            assert_drawn_at(
                &buffer,
                slot_x(width, 9, index),
                top,
                &format!(" {} ", spec.key.unwrap_or(0)),
                &format!("{width}: slot {index}"),
            );
        }
        let plus_x = width - 3;
        assert_drawn_at(
            &buffer,
            plus_x,
            top,
            plus,
            &format!("{width}: the overflow"),
        );
        assert!(
            !row_text(&buffer, top).contains(&format!(" {} ", shown + 1)),
            "{width}: slot {} is not drawn",
            shown + 1
        );
        let outcome = handle_mouse(left_click(plus_x, top), &mut ui, &view, width, HEIGHT);
        assert_eq!(
            outcome,
            KeyOutcome::Spellbook(SpellbookAction::Open),
            "{width}: a click on {plus} is `S`"
        );
        // The whole rectangle is `+N`'s: both rows of the hotbar's, and each of its cells, open the Spellbook, and
        // none of it arms a slot (S-8).
        for (column, row) in [(plus_x, top + 1), (plus_x + 1, top + 1), (plus_x + 1, top)] {
            let outcome = handle_mouse(left_click(column, row), &mut ui, &view, width, HEIGHT);
            assert_eq!(
                outcome,
                KeyOutcome::Spellbook(SpellbookAction::Open),
                "{width}: a click at ({column}, {row}) in {plus}'s rectangle is `S`"
            );
            assert!(
                ui.spell_arming().is_none(),
                "{width}: ({column}, {row}) armed nothing"
            );
        }
    }
}

fn row_text(buffer: &Buffer, y: u16) -> String {
    spell_bar::row(buffer, y)
}

#[test]
fn s4_a1_disabled_slots_say_why_and_are_never_rebound() {
    // A key claimed twice and a broken file each keep their digit's slot, drawn `k! `; the hotbar
    // names the reason; no other file takes the digit.
    let scene = world();
    let mut ui = immersive(92, &DISABLED);
    let buffer = draw_at(&mut ui, &scene, 0, 92, HEIGHT);
    let last = HEIGHT - 1;
    let texts = ["1🔥", "3! ", "4! ", "5🌿"];
    for (index, text) in texts.iter().enumerate() {
        assert_drawn_at(
            &buffer,
            slot_x(92, 4, index),
            last,
            text,
            "92: the disabled world",
        );
    }
    let mut ui = immersive(187, &DISABLED);
    let buffer = draw_at(&mut ui, &scene, 0, 187, HEIGHT);
    assert_drawn_at(
        &buffer,
        slot_x(187, 4, 1),
        HEIGHT - 2,
        " 3 ! ",
        "187: claimed, top",
    );
    assert_drawn_at(
        &buffer,
        slot_x(187, 4, 1),
        HEIGHT - 1,
        " twice",
        "187: claimed, reason",
    );
    assert_drawn_at(
        &buffer,
        slot_x(187, 4, 2),
        HEIGHT - 2,
        " 4 ! ",
        "187: broken, top",
    );
    assert_drawn_at(
        &buffer,
        slot_x(187, 4, 2),
        HEIGHT - 1,
        " broken",
        "187: broken, reason",
    );
    // Only the two claimants: a bar of one disabled slot.
    let mut ui = immersive(92, &DISABLED[1..3]);
    let buffer = draw_at(&mut ui, &scene, 0, 92, HEIGHT);
    assert_drawn_at(
        &buffer,
        92 - 4,
        last,
        "3! ",
        "92: a bar of one disabled slot",
    );
}

#[test]
fn s4_a1_the_left_column_keeps_its_clauses_and_nothing_overlaps() {
    // A clause wraps at the left column's width and never reaches the gap; the bar's rows are the footer's last;
    // the list keeps the frame minus the footer.
    let scene = world();
    let view = scene.view();
    let slots = keyed(&FIVE);
    for width in [92_u16, 125, 187] {
        let mut ui = immersive(width, &FIVE);
        settle(&mut ui, &scene, 0, width, HEIGHT);
        let last_x = slot_x(width, slots.len(), slots.len() - 1);
        // Arm the long-named slot: its clause is the widest the samples have.
        let y = HEIGHT - 1;
        let outcome = handle_mouse(left_click(last_x, y), &mut ui, &view, width, HEIGHT);
        assert_eq!(outcome, KeyOutcome::Handled, "{width}: a first click arms");
        let layout = frame_at(&view, &ui, width, HEIGHT);
        let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
        assert_eq!(
            layout.content.height + layout.footer.height,
            HEIGHT,
            "{width}: content and footer tile the frame"
        );
        let left_end = bar_start(width, slots.len()) - 2;
        for y in layout.footer.y..HEIGHT {
            assert!(
                blank(&buffer, y, left_end, bar_start(width, slots.len())),
                "{width}: the two-cell gap on row {y}"
            );
        }
        for y in 0..layout.footer.y {
            assert!(
                !row_text(&buffer, y).contains("click again or press"),
                "{width}: no footer text above the footer"
            );
        }
        assert!(
            says_armed(&ui, &scene, width, 5),
            "{width}: the clause is kept"
        );
    }
}

#[test]
fn s4_a1_a_frame_too_short_draws_no_bar() {
    // The bar is drawn only while the content keeps five rows; then today's footer.
    let scene = world();
    let slots = keyed(&FIVE);
    let mut ui = ui_with(ThemeMode::Immersive, GlyphTier::Unicode, 187, 7, &FIVE);
    let buffer = draw_at(&mut ui, &scene, 0, 187, 7);
    assert_drawn_at(
        &buffer,
        slot_x(187, slots.len(), 0),
        5,
        " 1 🔥",
        "187 × 7: drawn",
    );
    let mut with = ui_with(ThemeMode::Immersive, GlyphTier::Unicode, 187, 6, &FIVE);
    let mut without = ui_with(ThemeMode::Immersive, GlyphTier::Unicode, 187, 6, &[]);
    assert_eq!(
        draw_at(&mut with, &scene, 0, 187, 6),
        draw_at(&mut without, &scene, 0, 187, 6),
        "187 × 6: today's frame"
    );
}

#[test]
fn s4_a1_the_ascii_tier_draws_seven_bit_slots() {
    // `[k]` in the three cells, `k! ` for a disabled slot, every footer byte 7-bit.
    let scene = world();
    let mut ui = ui_with(
        ThemeMode::Immersive,
        GlyphTier::Ascii,
        92,
        HEIGHT,
        &DISABLED,
    );
    let buffer = draw_at(&mut ui, &scene, 0, 92, HEIGHT);
    let last = HEIGHT - 1;
    for (index, text) in ["[1]", "3! ", "4! ", "[5]"].iter().enumerate() {
        assert_drawn_at(&buffer, slot_x(92, 4, index), last, text, "ascii");
    }
    let layout = frame_at(&scene.view(), &ui, 92, HEIGHT);
    for y in layout.footer.y..HEIGHT {
        assert!(
            row_text(&buffer, y).is_ascii(),
            "ascii footer row {y}: {:?}",
            row_text(&buffer, y)
        );
    }
}

// ---- S4-A2: clicks -------------------------------------------------------------------------------

#[test]
fn s4_a2_a_first_click_arms_a_second_casts_once() {
    // On the key cell, a glyph cell or the slot's edge a first click arms; the gap does nothing; a second
    // click on the armed slot is the digit's own outcome, once; a third arms again. No timer: hours later it still casts.
    let scene = world();
    let view = scene.view();
    let x = slot_x(92, 5, 0);
    let y = HEIGHT - 1;
    for cell in [x, x + 1, x + 2] {
        let mut ui = immersive(92, &FIVE);
        settle(&mut ui, &scene, 0, 92, HEIGHT);
        assert_eq!(
            handle_mouse(left_click(cell, y), &mut ui, &view, 92, HEIGHT),
            KeyOutcome::Handled,
            "cell {cell}"
        );
        assert!(
            says_armed(&ui, &scene, 92, 1),
            "cell {cell}: the footer says it is armed"
        );
        let text = footer_text(&ui, &scene, 92);
        assert!(
            text.contains("armed 🔥 Build · "),
            "the armed clause names the slot: {text:?}"
        );
        assert!(
            text.contains("click again or press 1 to cast"),
            "and how to cast: {text:?}"
        );
        settle(&mut ui, &scene, 3_600_000, 92, HEIGHT);
        assert_eq!(
            handle_mouse(left_click(cell, y), &mut ui, &view, 92, HEIGHT),
            cast_of(1),
            "the second click casts"
        );
        assert!(!says_armed(&ui, &scene, 92, 1), "the cast disarmed");
        assert_eq!(
            handle_mouse(left_click(cell, y), &mut ui, &view, 92, HEIGHT),
            KeyOutcome::Handled,
            "a third arms again"
        );
    }
    let mut ui = immersive(92, &FIVE);
    settle(&mut ui, &scene, 0, 92, HEIGHT);
    let gap = x + 3;
    assert_eq!(
        handle_mouse(left_click(gap, y), &mut ui, &view, 92, HEIGHT),
        KeyOutcome::Ignored,
        "the gap"
    );
    assert!(
        !footer_text(&ui, &scene, 92).contains("click again or press"),
        "the gap arms nothing"
    );
    // The hotbar: the name row is the slot too; another slot moves the arming.
    let mut ui = immersive(187, &FIVE);
    settle(&mut ui, &scene, 0, 187, HEIGHT);
    let first = slot_x(187, 5, 0);
    assert_eq!(
        handle_mouse(
            left_click(first + 9, HEIGHT - 1),
            &mut ui,
            &view,
            187,
            HEIGHT
        ),
        KeyOutcome::Handled
    );
    assert!(
        says_armed(&ui, &scene, 187, 1),
        "the name row's last cell arms"
    );
    let second = slot_x(187, 5, 1);
    assert_eq!(
        handle_mouse(left_click(second, HEIGHT - 2), &mut ui, &view, 187, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(
        says_armed(&ui, &scene, 187, 2) && !says_armed(&ui, &scene, 187, 1),
        "the arming moved to 2"
    );
    assert_eq!(
        handle_mouse(
            left_click(second + 4, HEIGHT - 1),
            &mut ui,
            &view,
            187,
            HEIGHT
        ),
        cast_of(2)
    );
}

/// A UI at 92 columns with slot 1 armed by a click.
fn armed_ui(scene: &Scene) -> UiState {
    let mut ui = immersive(92, &FIVE);
    settle(&mut ui, scene, 0, 92, HEIGHT);
    let outcome = handle_mouse(
        left_click(slot_x(92, 5, 0), HEIGHT - 1),
        &mut ui,
        &scene.view(),
        92,
        HEIGHT,
    );
    assert_eq!(outcome, KeyOutcome::Handled, "a first click arms");
    assert!(says_armed(&ui, scene, 92, 1));
    ui
}

#[test]
fn s4_a2_esc_a_right_click_a_click_elsewhere_and_any_key_disarm() {
    // Each disarms; the other action stays its own.
    let scene = world();
    let view = scene.view();
    let mut ui = armed_ui(&scene);
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled,
        "esc"
    );
    assert!(!says_armed(&ui, &scene, 92, 1), "esc disarms");

    let mut ui = armed_ui(&scene);
    let outcome = handle_mouse(
        right_click(slot_x(92, 5, 0), HEIGHT - 1),
        &mut ui,
        &view,
        92,
        HEIGHT,
    );
    assert_ne!(outcome, cast_of(1), "a right click never casts");
    assert!(!says_armed(&ui, &scene, 92, 1), "a right click disarms");
    let again = handle_mouse(
        left_click(slot_x(92, 5, 0), HEIGHT - 1),
        &mut ui,
        &view,
        92,
        HEIGHT,
    );
    assert_eq!(
        again,
        KeyOutcome::Handled,
        "after a right click the next click arms, never casts"
    );

    let mut ui = armed_ui(&scene);
    let layout = frame_at(&view, &ui, 92, HEIGHT);
    let row = layout
        .list
        .placed
        .iter()
        .find(|placed| placed.row.card().is_some())
        .map_or_else(|| panic!("the agent's row is placed"), |placed| placed.y);
    let _ = handle_mouse(left_click(10, row), &mut ui, &view, 92, HEIGHT);
    assert!(
        !says_armed(&ui, &scene, 92, 1),
        "a click on a list row disarms"
    );
    assert_eq!(ui.selection(), Some(&agent()), "and does its own thing");

    let mut ui = armed_ui(&scene);
    let _ = handle_key(press(KeyCode::Char('j')), &mut ui, &view);
    assert!(!says_armed(&ui, &scene, 92, 1), "any other key disarms");

    let mut ui = armed_ui(&scene);
    let outcome = handle_key(press(KeyCode::Char('2')), &mut ui, &view);
    assert_eq!(
        outcome,
        cast_of(2),
        "a digit disarms and casts its own Spell"
    );
    assert!(!says_armed(&ui, &scene, 92, 1));
}

#[test]
fn s4_a2_hidden_changed_overlay_focus_resize_and_a_run_clear_the_arming() {
    // Every event clears the memory; a catalog that only renumbers keeps it.
    let scene = world();
    let view = scene.view();

    let mut ui = armed_ui(&scene);
    ui.set_spell_catalog(catalog(2, &FIVE));
    assert!(
        says_armed(&ui, &scene, 92, 1),
        "an unchanged catalog keeps the arming"
    );
    let mut changed = FIVE;
    changed[0].glyph = Some("⎈");
    ui.set_spell_catalog(catalog(3, &changed));
    assert!(!says_armed(&ui, &scene, 92, 1), "a changed slot clears it");

    let mut ui = armed_ui(&scene);
    ui.set_spell_catalog(catalog(2, &FIVE[1..]));
    assert!(!says_armed(&ui, &scene, 92, 1), "a deleted file clears it");

    let mut ui = armed_ui(&scene);
    let _ = handle_key(press(KeyCode::Char('?')), &mut ui, &view);
    let _ = handle_key(press(KeyCode::Esc), &mut ui, &view);
    settle(&mut ui, &scene, 100, 92, HEIGHT);
    assert!(!says_armed(&ui, &scene, 92, 1), "an overlay clears it");

    let mut ui = armed_ui(&scene);
    ui.focus_changed(PaneFocus::Unfocused, ts(100));
    ui.focus_changed(PaneFocus::Focused, ts(200));
    assert!(!says_armed(&ui, &scene, 92, 1), "a focus loss clears it");

    let mut ui = armed_ui(&scene);
    settle(&mut ui, &scene, 100, 100, HEIGHT);
    settle(&mut ui, &scene, 200, 92, HEIGHT);
    assert!(!says_armed(&ui, &scene, 92, 1), "a resize clears it");

    let mut ui = armed_ui(&scene);
    settle(&mut ui, &scene, 100, 79, HEIGHT);
    assert!(!says_armed(&ui, &scene, 79, 1), "hidden below 80 clears it");
    settle(&mut ui, &scene, 200, 92, HEIGHT);
    assert!(!says_armed(&ui, &scene, 92, 1), "and it does not come back");

    let mut ui = armed_ui(&scene);
    ui.set_spell_footer(SpellFooter::Checking(SpellName::from_authored("Freeze")));
    assert!(!says_armed(&ui, &scene, 92, 1), "a run starting clears it");
}

#[test]
fn s4_a2_spell_arming_never_touches_a_card() {
    // A Card's arming survives every bar click, and a bar cast is the digit, never a Cast or a Jump.
    let scene = world();
    let view = scene.view();
    let mut ui = immersive(92, &FIVE);
    settle(&mut ui, &scene, 0, 92, HEIGHT);
    ui.arm(
        ArmedSubject::Card(id(HarnessKind::ClaudeCode, "s1")),
        "agent one",
        &[],
    );
    let card_arming = ui.armed().cloned();
    assert!(card_arming.is_some(), "the Card is armed");
    let (x, y) = (slot_x(92, 5, 0), HEIGHT - 1);
    assert_eq!(
        handle_mouse(left_click(x, y), &mut ui, &view, 92, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().cloned(),
        card_arming,
        "the first click left the Card's arming alone"
    );
    assert_eq!(
        handle_mouse(left_click(x, y), &mut ui, &view, 92, HEIGHT),
        cast_of(1),
        "the second is the digit"
    );
    assert_eq!(ui.armed().cloned(), card_arming, "and so did the cast");
}

#[test]
fn s4_a2_spell_arming_never_touches_an_armed_worktree() {
    // S4-A2: a worktree row's arming survives the bar's arming click, the casting click and
    // the refused casting click alike; a bar cast is the digit, never a go-there.
    let scene = world();
    let view = scene.view();
    let (x, y) = (slot_x(92, 5, 0), HEIGHT - 1);
    let main = ChamberId::new(PathBuf::from(PROJ));
    let mut ui = immersive(92, &FIVE);
    settle(&mut ui, &scene, 0, 92, HEIGHT);
    ui.arm(ArmedSubject::Chamber(main.clone()), "⌂ main", &[]);
    let chamber_arming = ui.armed().cloned();
    assert_eq!(
        chamber_arming.as_ref().and_then(|armed| armed.chamber()),
        Some(&main),
        "the worktree row is armed"
    );
    assert_eq!(
        handle_mouse(left_click(x, y), &mut ui, &view, 92, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(ui.spell_arming().is_some(), "the click armed the slot");
    assert_eq!(
        ui.armed().cloned(),
        chamber_arming,
        "the arming click left the worktree armed"
    );
    assert_eq!(
        handle_mouse(left_click(x, y), &mut ui, &view, 92, HEIGHT),
        cast_of(1),
        "the second click is the digit, not a go-there"
    );
    assert_eq!(
        ui.armed().cloned(),
        chamber_arming,
        "the casting click left the worktree armed"
    );
    // Arming a slot again and taking it off with a right click leaves it armed too.
    assert_eq!(
        handle_mouse(left_click(x, y), &mut ui, &view, 92, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        handle_mouse(right_click(x, y), &mut ui, &view, 92, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(
        ui.spell_arming().is_none(),
        "the right click disarmed the slot"
    );
    assert_eq!(
        ui.armed().cloned(),
        chamber_arming,
        "and the worktree is still armed"
    );
}

// ---- S4-A3: the finite fade ----------------------------------------------------------------------

/// The background of slot `index`'s key cell.
fn slot_bg(buffer: &Buffer, width: u16, index: usize) -> Color {
    buffer
        .cell((slot_x(width, 5, index), HEIGHT - 1))
        .map_or(Color::Reset, |cell| cell.bg)
}

fn slot_modifier(buffer: &Buffer, width: u16, index: usize) -> Modifier {
    buffer
        .cell((slot_x(width, 5, index), HEIGHT - 1))
        .map_or(Modifier::empty(), |cell| cell.modifier)
}

/// What the coordinator installs when a cast's first Step starts.
fn first_step(spec: &Spec, at: usize) -> SpellFooter {
    SpellFooter::Step {
        name: SpellName::from_authored(spec.name),
        mark: mark(spec),
        at,
        of: 2,
        kind: "run",
    }
}

/// What the coordinator's commit of history tells the UI when the first Step's effect is attempted:
/// the `Step` footer it installed before any worker ran, then `Spawned`.
fn accept(ui: &mut UiState, spec: &Spec) {
    ui.set_spell_footer(first_step(spec, 1));
    let name = SpellName::from_authored(spec.name);
    let transcript = Transcript::new(1);
    ui.settle_spellbook_cast(
        CastSettlement::Spawned {
            name: &name,
            transcript: &transcript,
        },
        10,
    );
}

#[test]
fn s4_a3_an_accepted_cast_fades_its_own_slot_for_1500_ms() {
    // `Step { at: 1 }` starts the fade on that Spell's slot only; it differs from idle at once, changes as
    // it fades, is idle again at 1500 ms and stays; the frame clock runs exactly while it lives.
    let scene = world();
    let view = scene.view();
    let mut ui = immersive(92, &FIVE);
    let mut twin = immersive(92, &FIVE);
    let idle = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    accept(&mut ui, &FIVE[0]);
    twin.set_spell_footer(first_step(&FIVE[0], 2));
    let start = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    let middle = draw_at(&mut ui, &scene, 1_700, 92, HEIGHT);
    assert_ne!(
        slot_bg(&start, 92, 0),
        slot_bg(&idle, 92, 0),
        "the cast slot flashes at once"
    );
    assert_ne!(slot_bg(&middle, 92, 0), slot_bg(&start, 92, 0), "and fades");
    assert_ne!(
        slot_bg(&middle, 92, 0),
        slot_bg(&idle, 92, 0),
        "still visible at 700 ms"
    );
    for index in 1..5 {
        assert_eq!(
            slot_bg(&start, 92, index),
            slot_bg(&idle, 92, index),
            "slot {index} is untouched"
        );
    }
    let rows = frame_at(&view, &ui, 92, HEIGHT).list_rows;
    assert!(
        ui.animating(&rows, view.derived),
        "the frame clock runs while the fade lives"
    );
    let end = draw_at(&mut ui, &scene, 2_500, 92, HEIGHT);
    let _ = draw_at(&mut twin, &scene, 2_500, 92, HEIGHT);
    assert_eq!(
        slot_bg(&end, 92, 0),
        slot_bg(&idle, 92, 0),
        "idle again at 1500 ms"
    );
    assert_eq!(
        ui.animating(&rows, view.derived),
        twin.animating(&rows, view.derived),
        "no settled demand"
    );
    assert_eq!(
        ui.next_deadline(),
        twin.next_deadline(),
        "no deadline left behind"
    );
    let later = draw_at(&mut ui, &scene, 9_000, 92, HEIGHT);
    let twin_later = draw_at(&mut twin, &scene, 9_000, 92, HEIGHT);
    for index in 0..5 {
        assert_eq!(
            slot_bg(&later, 92, index),
            slot_bg(&twin_later, 92, index),
            "nothing replays: slot {index}"
        );
        assert_eq!(
            slot_modifier(&later, 92, index),
            slot_modifier(&twin_later, 92, index)
        );
    }
}

/// The roles of the first choice (the operator's C5 pre-check pick "Set A", OP-2), the one place besides
/// `BAR_ROLES` a C5 pick that differs has to be repeated: the idle cap, the fade's start and the armed cap. The fade
/// starts at `role.confirm`, the theme files' alias of `state.idle` (`design/themes/*.toml`: "alias, not a copy"; it is
/// no `RoleName` of its own), hence `StateIdle`; the armed cap is `role.match`.
const IDLE_ROLE: RoleName = RoleName::TextDim;
const FLASH_ROLE: RoleName = RoleName::StateIdle;
const ARMED_ROLE: RoleName = RoleName::RoleMatch;

/// The Card's armed mark (`Structure::Armed`, Unicode tier) — what `NO_COLOR` draws in an armed slot's first cell.
const ARMED_MARK: &str = "\u{27a4}";

/// The first cell of slot `index` of the five-slot bar at `width` columns: its symbol and its attributes.
fn first_cell(buffer: &Buffer, width: u16, index: usize) -> (String, Modifier) {
    (
        spell_bar::symbol(buffer, slot_x(width, 5, index), HEIGHT - 1),
        slot_modifier(buffer, width, index),
    )
}

/// `NO_COLOR` (OP-2): a fade is bold only — no reverse video, and the digit stays in its cell.
fn assert_no_color_fade(buffer: &Buffer, index: usize, digit: usize, what: &str) {
    let (symbol, modifier) = first_cell(buffer, 92, index);
    assert!(modifier.contains(Modifier::BOLD), "{what}: bold");
    assert!(
        !modifier.contains(Modifier::REVERSED),
        "{what}: no reverse video"
    );
    assert_eq!(symbol, digit.to_string(), "{what}: the digit, no mark");
}

/// `NO_COLOR` (OP-2): an armed slot wears the armed mark in its first cell, in bold; no reverse video.
fn assert_no_color_armed(buffer: &Buffer, index: usize, what: &str) {
    let (symbol, modifier) = first_cell(buffer, 92, index);
    assert_eq!(
        symbol, ARMED_MARK,
        "{what}: the armed mark replaces the digit"
    );
    assert!(modifier.contains(Modifier::BOLD), "{what}: bold");
    assert!(
        !modifier.contains(Modifier::REVERSED),
        "{what}: no reverse video"
    );
}

/// The fade's levels written out: the oracle is this table, never `bar_fade_level`.
const FADE_LEVELS: [u32; 15] = [100, 93, 86, 80, 73, 66, 60, 53, 46, 40, 33, 26, 20, 13, 6];

/// The idle cap blended `level` per cent toward the flash role, as a fade frame is painted.
fn fade_colour(ui: &UiState, level: u32) -> Color {
    let theme = ui.design().theme();
    theme
        .rgb(IDLE_ROLE)
        .blend(theme.rgb(FLASH_ROLE), f64::from(level) / 100.0)
        .color()
}

#[test]
fn s4_a3_every_level_holds_until_its_last_millisecond() {
    // Q46: 1500 ms is a lower bound as much as an upper one. Each 100 ms step holds its level from its first
    // millisecond to its 99th; the last frame (6) lasts through 1499 ms and the slot is idle at 1500 — a fade that
    // expired at 800 ms fails here at +800.
    let scene = world();
    let mut ui = immersive(92, &FIVE);
    let mut twin = immersive(92, &FIVE);
    let rest = slot_bg(&draw_at(&mut twin, &scene, 1_000, 92, HEIGHT), 92, 0);
    assert_eq!(
        rest,
        ui.design().theme().color(IDLE_ROLE),
        "the resting cap is the design's idle role"
    );
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    accept(&mut ui, &FIVE[0]);
    let mut levels = Vec::new();
    for (step, level) in (0_i64..).zip(FADE_LEVELS) {
        let want = fade_colour(&ui, level);
        levels.push(want);
        for offset in [0, 50, 99] {
            let drawn = draw_at(&mut ui, &scene, 1_000 + step * 100 + offset, 92, HEIGHT);
            assert_eq!(
                slot_bg(&drawn, 92, 0),
                want,
                "+{} ms: level {level}",
                step * 100 + offset
            );
        }
    }
    let mut distinct = levels.clone();
    distinct.dedup();
    assert_eq!(distinct.len(), 15, "the oracle tells every level apart");
    assert!(!levels.contains(&rest), "and none of them is the idle cap");
    assert_eq!(
        levels[0],
        ui.design().theme().color(FLASH_ROLE),
        "level 100 is the flash role itself"
    );
    let at_end = draw_at(&mut ui, &scene, 2_500, 92, HEIGHT);
    assert_eq!(slot_bg(&at_end, 92, 0), rest, "idle at 1500 ms");
}

/// Asserts two frames draw every one of the five slots alike: background and modifiers.
fn same_slots(one: &Buffer, other: &Buffer, what: &str) {
    for index in 0..5 {
        assert_eq!(
            slot_bg(one, 92, index),
            slot_bg(other, 92, index),
            "{what}: slot {index} background"
        );
        assert_eq!(
            slot_modifier(one, 92, index),
            slot_modifier(other, 92, index),
            "{what}: slot {index} attributes"
        );
    }
}

#[test]
fn s4_a3_arming_a_slot_ends_a_live_fade_and_a_disarm_replays_nothing() {
    // A slot has one drawn state. A click that arms — the same slot, another, or while the fade is still
    // pending — clears the fade whole; the armed slot is the armed cap, constant, with no ramp beneath it; a disarm
    // leaves the idle bar at once, with no frame clock and no deadline, and nothing replays. The twin saw the same
    // cast and the same arming but never a fade.
    let scene = world();
    let view = scene.view();
    for (label, slot, pending) in [
        ("the fading slot", 0_usize, false),
        ("another slot", 1, false),
        ("a fade not yet stamped", 0, true),
    ] {
        for mono in [false, true] {
            let what = format!("{label}, monochrome {mono}");
            let mut ui = immersive(92, &FIVE);
            let mut twin = immersive(92, &FIVE);
            ui.set_monochrome(mono);
            twin.set_monochrome(mono);
            let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
            let _ = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
            accept(&mut ui, &FIVE[0]);
            twin.set_spell_footer(first_step(&FIVE[0], 2));
            if !pending {
                let lit = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
                if mono {
                    assert_no_color_fade(&lit, 0, 1, &format!("{what}: the fade was running"));
                } else {
                    assert_eq!(slot_bg(&lit, 92, 0), fade_colour(&ui, 100), "{what}");
                }
            }
            for target in [&mut ui, &mut twin] {
                let outcome = handle_mouse(
                    left_click(slot_x(92, 5, slot), HEIGHT - 1),
                    target,
                    &view,
                    92,
                    HEIGHT,
                );
                assert_eq!(outcome, KeyOutcome::Handled, "{what}: the first click arms");
            }
            assert!(
                says_armed(&ui, &scene, 92, i64::try_from(slot).unwrap_or(0) + 1),
                "{what}: armed"
            );
            let armed = draw_at(&mut ui, &scene, 1_300, 92, HEIGHT);
            let armed_twin = draw_at(&mut twin, &scene, 1_300, 92, HEIGHT);
            same_slots(&armed, &armed_twin, &format!("{what}, armed at +300"));
            if mono {
                assert_no_color_armed(&armed, slot, &format!("{what}: armed at +300"));
            } else {
                assert_eq!(
                    slot_bg(&armed, 92, slot),
                    ui.design().theme().color(ARMED_ROLE),
                    "{what}: the armed cap, no fade colour under it"
                );
            }
            let later = draw_at(&mut ui, &scene, 1_800, 92, HEIGHT);
            let later_twin = draw_at(&mut twin, &scene, 1_800, 92, HEIGHT);
            same_slots(&later, &later_twin, &format!("{what}, armed at +800"));
            same_slots(&later, &armed, &format!("{what}, armed is constant"));
            assert_eq!(
                ui.next_deadline(),
                twin.next_deadline(),
                "{what}: arming left no fade deadline behind"
            );
            for target in [&mut ui, &mut twin] {
                assert_eq!(
                    handle_key(press(KeyCode::Esc), target, &view),
                    KeyOutcome::Handled
                );
            }
            for ms in [1_900, 2_000, 2_600, 9_000] {
                let drawn = draw_at(&mut ui, &scene, ms, 92, HEIGHT);
                let still = draw_at(&mut twin, &scene, ms, 92, HEIGHT);
                same_slots(&drawn, &still, &format!("{what}, disarmed at {ms}"));
            }
            let rows = frame_at(&view, &ui, 92, HEIGHT).list_rows;
            assert_eq!(
                ui.animating(&rows, view.derived),
                twin.animating(&rows, view.derived),
                "{what}: no frame clock after the disarm"
            );
            assert_eq!(
                ui.next_deadline(),
                twin.next_deadline(),
                "{what}: no deadline after the disarm"
            );
        }
    }
}

#[test]
fn s4_a3_an_acceptance_clears_an_arming_and_fades_its_own_slot() {
    // A click may arm slot 2 after the cast's `Step` footer is installed and before the commit of history
    // settles; the acceptance is a run starting, so the arming goes and the fade starts — the two never coexist.
    let scene = world();
    let view = scene.view();
    for mono in [false, true] {
        let mut ui = immersive(92, &FIVE);
        let mut twin = immersive(92, &FIVE);
        ui.set_monochrome(mono);
        twin.set_monochrome(mono);
        ui.set_spell_footer(first_step(&FIVE[0], 1));
        twin.set_spell_footer(first_step(&FIVE[0], 2));
        let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
        let idle = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
        let outcome = handle_mouse(
            left_click(slot_x(92, 5, 1), HEIGHT - 1),
            &mut ui,
            &view,
            92,
            HEIGHT,
        );
        assert_eq!(
            outcome,
            KeyOutcome::Handled,
            "a click while a run starts arms"
        );
        assert!(says_armed(&ui, &scene, 92, 2), "monochrome {mono}: armed");
        let name = SpellName::from_authored(FIVE[0].name);
        let transcript = Transcript::new(1);
        ui.settle_spellbook_cast(
            CastSettlement::Spawned {
                name: &name,
                transcript: &transcript,
            },
            10,
        );
        assert!(
            !says_armed(&ui, &scene, 92, 2),
            "monochrome {mono}: the acceptance cleared the arming"
        );
        let lit = draw_at(&mut ui, &scene, 1_100, 92, HEIGHT);
        let resting = draw_at(&mut twin, &scene, 1_100, 92, HEIGHT);
        if mono {
            assert_no_color_fade(&lit, 0, 1, "the cast slot fades");
            assert!(
                !slot_modifier(&lit, 92, 1).contains(Modifier::BOLD),
                "slot 2 is idle again: no attribute under NO_COLOR"
            );
        } else {
            assert_eq!(
                slot_bg(&lit, 92, 0),
                fade_colour(&ui, 100),
                "the cast slot fades"
            );
            assert_eq!(
                slot_bg(&lit, 92, 1),
                slot_bg(&idle, 92, 1),
                "slot 2 is idle again"
            );
        }
        for index in 1..5 {
            assert_eq!(slot_bg(&lit, 92, index), slot_bg(&resting, 92, index));
            assert_eq!(
                slot_modifier(&lit, 92, index),
                slot_modifier(&resting, 92, index)
            );
        }
    }
}

#[test]
fn s4_a3_a_gesture_that_disarms_nothing_leaves_a_live_fade() {
    // Only an armed Spell is cleared by a disarming gesture; with none armed a right click on the bar and a
    // wheel step change nothing of a fade in progress.
    let scene = world();
    let view = scene.view();
    for mono in [false, true] {
        let mut ui = immersive(92, &FIVE);
        let mut twin = immersive(92, &FIVE);
        ui.set_monochrome(mono);
        twin.set_monochrome(mono);
        for target in [&mut ui, &mut twin] {
            let _ = draw_at(target, &scene, 1_000, 92, HEIGHT);
            accept(target, &FIVE[0]);
            let _ = draw_at(target, &scene, 1_000, 92, HEIGHT);
        }
        let _ = handle_mouse(
            right_click(slot_x(92, 5, 2), HEIGHT - 1),
            &mut ui,
            &view,
            92,
            HEIGHT,
        );
        let _ = handle_mouse(
            mouse(MouseEventKind::ScrollDown, slot_x(92, 5, 3), HEIGHT - 1),
            &mut ui,
            &view,
            92,
            HEIGHT,
        );
        for ms in [1_300, 1_800, 2_400, 2_600] {
            let drawn = draw_at(&mut ui, &scene, ms, 92, HEIGHT);
            let kept = draw_at(&mut twin, &scene, ms, 92, HEIGHT);
            same_slots(&drawn, &kept, &format!("monochrome {mono}, at {ms}"));
            if ms == 1_300 {
                // The fade is live in both: the comparison above is of a running fade, not of two idle bars.
                if mono {
                    assert_no_color_fade(&drawn, 0, 1, "a live fade, untouched");
                } else {
                    assert_eq!(
                        slot_bg(&drawn, 92, 0),
                        fade_colour(&ui, 80),
                        "level 80 at +300"
                    );
                }
            }
        }
        assert_eq!(ui.next_deadline(), twin.next_deadline());
    }
}

#[test]
fn s4_a2_no_color_armed_wears_the_armed_mark_in_the_first_cell() {
    // OP-2: under `NO_COLOR` an armed slot is the Card's armed mark (`➤`, ASCII `&`) in the slot's first cell,
    // in bold: the digit's cell in the compact bar, the leading blank of the top row in the hotbar. The mark replaces
    // a cell, so nothing shifts; it is drawn with animation off too (it is not a motion); in colour no mark is drawn.
    let scene = world();
    let view = scene.view();
    for (tier, mark, width, top) in [
        (GlyphTier::Unicode, ARMED_MARK, 92_u16, HEIGHT - 1),
        (GlyphTier::Ascii, "&", 92, HEIGHT - 1),
        (GlyphTier::Unicode, ARMED_MARK, 125, HEIGHT - 2),
        (GlyphTier::Ascii, "&", 125, HEIGHT - 2),
    ] {
        for (mono, animation) in [
            (true, Animation::On),
            (true, Animation::Off),
            (false, Animation::On),
        ] {
            let what = format!("{tier:?} at {width}, monochrome {mono}, {animation:?}");
            let mut ui = ui_with(ThemeMode::Immersive, tier, width, HEIGHT, &FIVE);
            ui.set_monochrome(mono);
            ui.set_animation(animation);
            let idle = draw_at(&mut ui, &scene, 1_000, width, HEIGHT);
            let x = slot_x(width, 5, 1);
            let unarmed = spell_bar::symbol(&idle, x, top);
            assert_ne!(
                unarmed, mark,
                "{what}: the mark is not drawn before the click"
            );
            let outcome = handle_mouse(left_click(x, HEIGHT - 1), &mut ui, &view, width, HEIGHT);
            assert_eq!(outcome, KeyOutcome::Handled, "{what}: the first click arms");
            let armed = draw_at(&mut ui, &scene, 1_100, width, HEIGHT);
            let drawn = spell_bar::symbol(&armed, x, top);
            let modifier = armed
                .cell((x, top))
                .map_or(Modifier::empty(), |cell| cell.modifier);
            if mono {
                assert_eq!(drawn, mark, "{what}: the mark is the slot's first cell");
                assert!(modifier.contains(Modifier::BOLD), "{what}: bold");
                assert!(
                    !modifier.contains(Modifier::REVERSED),
                    "{what}: no reverse video"
                );
                for offset in 1..3 {
                    assert_eq!(
                        spell_bar::symbol(&armed, x + offset, top),
                        spell_bar::symbol(&idle, x + offset, top),
                        "{what}: the cell {offset} after the mark is the unarmed slot's"
                    );
                }
            } else {
                assert_eq!(drawn, unarmed, "{what}: in colour no mark is drawn");
            }
        }
    }
}

#[test]
fn s4_a3_an_unchanged_catalog_install_demands_nothing() {
    // OP-4: the catalog refreshes every 2 000 ms while the bar can be drawn, and an install whose bar slots
    // equal the drawn ones draws the same frame and asks for no frame clock and no deadline — only a changed bar
    // moves. (The cockpit's own half — such an answer is not even a wake — is the efficiency window
    // `after-spell-fade`.)
    let scene = world();
    let view = scene.view();
    let mut ui = immersive(92, &FIVE);
    let before = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert!(
        drawn_at(&before, slot_x(92, 5, 0), HEIGHT - 1, "1🔥"),
        "the bar is drawn"
    );
    let rows = frame_at(&view, &ui, 92, HEIGHT).list_rows;
    let (deadline, animating) = (ui.next_deadline(), ui.animating(&rows, view.derived));
    for generation in 2..6 {
        let _ = ui.set_spell_catalog(catalog(generation, &FIVE));
        let after = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
        assert_eq!(after, before, "generation {generation}: the same frame");
        assert_eq!(ui.next_deadline(), deadline, "no deadline");
        assert_eq!(
            ui.animating(&rows, view.derived),
            animating,
            "no frame clock"
        );
    }
    let _ = ui.set_spell_catalog(catalog(9, &FIVE[1..]));
    let changed = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert_ne!(changed, before, "control: a changed bar does redraw");
}

#[test]
fn s4_a3_a_refusal_or_a_later_step_fades_nothing() {
    // Only an accepted execution — the first Step — starts it; a check that refuses, a flash, a later Step or a
    // Spell with no slot draw the slots exactly as the twin that saw nothing.
    let scene = world();
    let mut ui = immersive(92, &FIVE);
    let mut twin = immersive(92, &FIVE);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    let _ = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
    ui.set_spell_footer(SpellFooter::Checking(SpellName::from_authored("Build")));
    ui.flash_cast_tiered(
        "key 3 is claimed by a.toml, b.toml — neither is cast; keep key = 3 in one Spell file",
        "key 3 is claimed twice — neither is cast",
    );
    twin.flash_cast_tiered(
        "key 3 is claimed by a.toml, b.toml — neither is cast; keep key = 3 in one Spell file",
        "key 3 is claimed twice — neither is cast",
    );
    ui.set_spell_footer(SpellFooter::None);
    let refused = draw_at(&mut ui, &scene, 1_100, 92, HEIGHT);
    let still = draw_at(&mut twin, &scene, 1_100, 92, HEIGHT);
    for index in 0..5 {
        assert_eq!(
            slot_bg(&refused, 92, index),
            slot_bg(&still, 92, index),
            "a refusal: slot {index}"
        );
    }
    accept(&mut ui, &NINE[5]);
    let unbarred = draw_at(&mut ui, &scene, 1_200, 92, HEIGHT);
    for index in 0..5 {
        assert_eq!(
            slot_bg(&unbarred, 92, index),
            slot_bg(&still, 92, index),
            "a Spell with no slot: slot {index}"
        );
    }
    // D2: the `Step { at: 1 }` projection is installed before any worker runs and is followed by every pre-effect
    // refusal — alone it is not an acceptance; neither is a refused settlement, nor a commit with no Step footer.
    ui.set_spell_footer(first_step(&FIVE[0], 1));
    let projected = draw_at(&mut ui, &scene, 1_300, 92, HEIGHT);
    ui.settle_spellbook_cast(
        CastSettlement::Refused(SpellRefusal::EntropyUnavailable {
            spell: SpellId::new("/spells/build.toml".into()),
            name: SpellName::from_authored("Build"),
        }),
        10,
    );
    let refused_after = draw_at(&mut ui, &scene, 1_400, 92, HEIGHT);
    ui.set_spell_footer(SpellFooter::None);
    let name = SpellName::from_authored("Build");
    let transcript = Transcript::new(1);
    ui.settle_spellbook_cast(
        CastSettlement::Spawned {
            name: &name,
            transcript: &transcript,
        },
        10,
    );
    let no_footer = draw_at(&mut ui, &scene, 1_500, 92, HEIGHT);
    let _ = draw_at(&mut twin, &scene, 1_500, 92, HEIGHT);
    for index in 0..5 {
        for (what, buffer) in [
            ("a Step footer alone", &projected),
            ("a refused settlement", &refused_after),
            ("a commit with no Step footer", &no_footer),
        ] {
            assert_eq!(
                slot_bg(buffer, 92, index),
                slot_bg(&still, 92, index),
                "{what}: slot {index} stays idle"
            );
        }
    }
}

#[test]
fn s4_a3_rule_c_ends_the_fade_and_nothing_replays() {
    // A focus loss, an overlay and a resize clear the fade's state; refocused, closed or resized back, the slot
    // is idle at once.
    let scene = world();
    let view = scene.view();
    for cancel in ["focus", "overlay", "resize"] {
        let mut ui = immersive(92, &FIVE);
        let mut twin = immersive(92, &FIVE);
        let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
        accept(&mut ui, &FIVE[0]);
        let fading = draw_at(&mut ui, &scene, 1_100, 92, HEIGHT);
        let resting = draw_at(&mut twin, &scene, 1_100, 92, HEIGHT);
        assert_ne!(
            slot_bg(&fading, 92, 0),
            slot_bg(&resting, 92, 0),
            "{cancel}: the fade was running"
        );
        match cancel {
            "focus" => {
                ui.focus_changed(PaneFocus::Unfocused, ts(1_200));
                ui.focus_changed(PaneFocus::Focused, ts(1_300));
            }
            "overlay" => {
                let _ = handle_key(press(KeyCode::Char('?')), &mut ui, &view);
                settle(&mut ui, &scene, 1_200, 92, HEIGHT);
                let _ = handle_key(press(KeyCode::Esc), &mut ui, &view);
            }
            _ => {
                settle(&mut ui, &scene, 1_200, 100, HEIGHT);
            }
        }
        let after = draw_at(&mut ui, &scene, 1_300, 92, HEIGHT);
        let idle = draw_at(&mut twin, &scene, 1_300, 92, HEIGHT);
        assert_eq!(
            slot_bg(&after, 92, 0),
            slot_bg(&idle, 92, 0),
            "{cancel}: the slot is idle at once"
        );
        let rows = frame_at(&view, &ui, 92, HEIGHT).list_rows;
        assert_eq!(
            ui.animating(&rows, view.derived),
            twin.animating(&rows, view.derived),
            "{cancel}: no clock"
        );
    }
}

#[test]
fn s4_a3_no_color_has_one_deadline_and_animation_off_none() {
    // OP-2: `NO_COLOR` draws the slot bold only — no reverse video, no mark — for 1500 ms with its one
    // deadline at the end; the idle slot carries no attribute, so the bold is a visible change; animation off starts
    // nothing.
    let scene = world();
    let mut ui = immersive(92, &FIVE);
    ui.set_monochrome(true);
    let rest = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    let (symbol, modifier) = first_cell(&rest, 92, 0);
    assert_eq!(symbol, "1", "NO_COLOR idle: the digit");
    assert!(
        !modifier.contains(Modifier::BOLD) && !modifier.contains(Modifier::REVERSED),
        "NO_COLOR idle: no attribute"
    );
    accept(&mut ui, &FIVE[0]);
    let lit = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert_no_color_fade(&lit, 0, 1, "NO_COLOR fade");
    assert_eq!(
        ui.next_deadline(),
        Some(ts(2_500)),
        "NO_COLOR: one deadline, at the end"
    );
    let done = draw_at(&mut ui, &scene, 2_500, 92, HEIGHT);
    assert!(
        !slot_modifier(&done, 92, 0).contains(Modifier::BOLD),
        "idle at 1500 ms: the attribute is gone"
    );

    let mut ui = immersive(92, &FIVE);
    let mut twin = immersive(92, &FIVE);
    ui.set_animation(Animation::Off);
    twin.set_animation(Animation::Off);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    accept(&mut ui, &FIVE[0]);
    let off = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    let still = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
    assert_eq!(
        slot_bg(&off, 92, 0),
        slot_bg(&still, 92, 0),
        "animation off: the static idle slot"
    );
    assert_eq!(slot_modifier(&off, 92, 0), slot_modifier(&still, 92, 0));
}

// ---- the carried R12 observation: no defect, pinned --------------------------------------------------

#[test]
fn s4_r12_at_40_columns_the_footer_draws_a_whole_form() {
    // With no Spell status line R12's full form fits the three-line budget and is drawn whole; with one, the compact
    // form. Never the full form's first line alone.
    let scene = world();
    let view = scene.view();
    let full =
        "key 3 is claimed by a.toml, b.toml — neither is cast; keep key = 3 in one Spell file";
    let compact = "key 3 is claimed twice — neither is cast";
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        let mut ui = ui_with(mode, GlyphTier::Unicode, 40, HEIGHT, &FIVE);
        ui.flash_cast_tiered(full, compact);
        let lines = footer_lines(&view, &ui, 40);
        assert_eq!(
            lines[..3],
            [
                "key 3 is claimed by a.toml, b.toml —",
                "neither is cast; keep key = 3 in one",
                "Spell file"
            ],
            "{mode:?}: the full form, whole"
        );
        let mut ui = ui_with(mode, GlyphTier::Unicode, 40, HEIGHT, &FIVE);
        ui.set_spell_footer(first_step(&FIVE[0], 1));
        ui.flash_cast_tiered(full, compact);
        let lines = footer_lines(&view, &ui, 40);
        assert!(
            lines.iter().any(|line| line == compact),
            "{mode:?}: with a status line, the compact form: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.starts_with("key 3 is claimed by")),
            "{mode:?}: never the full form's first line alone: {lines:?}"
        );
    }
}

// ---- D6: the name cut never goes through a grapheme --------------------------------------------------------

/// The width of one grapheme as the buffer will draw it.
fn cells_of(symbol: &str) -> usize {
    Span::raw(symbol.to_owned()).width()
}

/// `name` cut to `max` cells by whole graphemes with `mark`, measured by ratatui.
fn expected_cut(name: &str, max: usize, mark: &str) -> String {
    let graphemes: Vec<String> = Line::from(name.to_owned())
        .styled_graphemes(Style::default())
        .map(|grapheme| grapheme.symbol.to_owned())
        .collect();
    if graphemes.iter().map(|g| cells_of(g)).sum::<usize>() <= max {
        return name.to_owned();
    }
    let budget = max.saturating_sub(cells_of(mark));
    let mut kept = String::new();
    let mut used = 0;
    for grapheme in &graphemes {
        if used + cells_of(grapheme) > budget {
            break;
        }
        used += cells_of(grapheme);
        kept.push_str(grapheme);
    }
    kept + mark
}

/// The cells `x .. x + n` of row `y` as text: a wide grapheme once, its hidden cells skipped.
fn cells_text(buffer: &Buffer, x: u16, y: u16, n: u16) -> String {
    let mut text = String::new();
    let mut at = x;
    while at < x + n {
        let symbol = buffer.cell((at, y)).map_or(" ", |cell| cell.symbol());
        text.push_str(symbol);
        at += u16::try_from(cells_of(symbol).max(1)).unwrap_or(1);
    }
    text.trim_end().to_owned()
}

const fn named(name: &'static str) -> Spec {
    Spec {
        file: "grapheme.toml",
        name,
        key: Some(1),
        glyph: Some("🔥"),
        inputs: 0,
        broken: false,
    }
}

/// Names whose `char` boundaries are not their grapheme boundaries: a base and its combining mark, a ZWJ sequence, a
/// run of flags, keycaps and a skin-toned emoji.
const GRAPHEME_NAMES: [&str; 5] = [
    "Cafe\u{301} au lait noir",
    "👨\u{200D}👩\u{200D}👧 family night",
    "🇩🇪🇫🇷🇮🇹🇪🇸 flags",
    "1\u{FE0F}\u{20E3}2\u{FE0F}\u{20E3}3\u{FE0F}\u{20E3} keys",
    "👍🏽👍🏽👍🏽 thumbs up",
];

#[test]
fn s4_a1_a_name_is_cut_by_whole_graphemes_and_redrawn_clean() {
    // The bottom row of a hotbar slot is ` ` and the name cut to `S − 1` cells by whole graphemes, the tier's
    // mark after it; never a base without its mark, a half of a ZWJ sequence or of a flag. Then a terminal that drew a
    // wide name and is redrawn with a short one shows exactly what a fresh draw shows.
    let scene = world();
    for width in [125_u16, 187] {
        let cells = if width >= 187 { 10_u16 } else { 8 };
        for name in GRAPHEME_NAMES {
            let spec = named(name);
            let mut ui = immersive(width, &[spec]);
            let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
            let x = slot_x(width, 1, 0);
            let drawn = cells_text(&buffer, x, HEIGHT - 1, cells);
            let expected = format!(" {}", expected_cut(name, usize::from(cells - 1), "…"));
            assert_eq!(drawn, expected, "{width}: {name:?} cut whole");
            assert!(
                drawn.chars().count() > 1,
                "{width}: {name:?} shows something"
            );
        }
        let view = scene.view();
        let mut terminal = match Terminal::new(TestBackend::new(width, HEIGHT)) {
            Ok(terminal) => terminal,
            Err(error) => panic!("test terminal: {error}"),
        };
        let mut wide = immersive(width, &[named(GRAPHEME_NAMES[1])]);
        settle(&mut wide, &scene, 0, width, HEIGHT);
        let _ = terminal.draw(|f| draw(f, &view, &wide));
        let mut short = immersive(width, &[named("Ab")]);
        settle(&mut short, &scene, 0, width, HEIGHT);
        let _ = terminal.draw(|f| draw(f, &view, &short));
        let fresh = frame(width, HEIGHT, &view, &short);
        assert_eq!(
            terminal.backend().buffer(),
            &fresh,
            "{width}: redrawn from a wide name equals a fresh draw"
        );
    }
}

// ---- D3: arming never hides the bar, and the footer still says how to cast ---------------------------------------

#[test]
fn s4_a2_arming_never_hides_the_bar_at_the_smallest_frames() {
    // D-15: at 187 × 7 (the hotbar over a 2-row footer) and 80 × 6 (the compact bar over a 1-row
    // footer, content 5) the first click on the long-named slot keeps the bar, keeps five content rows, and the footer
    // says it is armed and how to cast.
    let scene = world();
    let view = scene.view();
    for (width, height) in [(187_u16, 7_u16), (80, 6)] {
        let mut ui = ui_with(
            ThemeMode::Immersive,
            GlyphTier::Unicode,
            width,
            height,
            &FIVE,
        );
        let idle = draw_at(&mut ui, &scene, 0, width, height);
        let x = slot_x(width, 5, 4);
        let (probe_row, probe) = if width >= 125 {
            (height - 2, " 5 🌿")
        } else {
            (height - 1, "5🌿")
        };
        assert_drawn_at(
            &idle,
            x,
            probe_row,
            probe,
            &format!("{width} × {height}: idle bar"),
        );
        assert_eq!(
            handle_mouse(left_click(x, height - 1), &mut ui, &view, width, height),
            KeyOutcome::Handled,
            "{width} × {height}: the first click arms"
        );
        let layout = frame_at(&view, &ui, width, height);
        assert!(
            layout.content.height >= 5,
            "{width} × {height}: arming keeps five content rows"
        );
        let armed = draw_at(&mut ui, &scene, 0, width, height);
        assert_drawn_at(
            &armed,
            x,
            probe_row,
            probe,
            &format!("{width} × {height}: the bar stays"),
        );
        let footer: String = (layout.footer.y..height)
            .map(|y| row_text(&armed, y))
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            footer.contains("armed") && footer.contains("click again or press 5"),
            "{width} × {height}: the footer says it is armed and how to cast: {footer:?}"
        );
    }
}

// ---- the survivors of the saboteur's pass (S-1, S-2, S-10, S-13, S-16) --------------------------------

/// A UI in the shipped theme `choice`, immersive, Unicode, `width` × `HEIGHT`, with `specs` as its catalog.
fn themed(choice: ThemeChoice, width: u16, specs: &[Spec]) -> UiState {
    let loaded = load_design(choice, Glyphs::new(GlyphTier::Unicode, PerState::Distinct));
    assert!(loaded.refusal.is_none(), "{choice:?} loads");
    let mut ui = UiState::with_design(loaded.design);
    ui.set_mode(ThemeMode::Immersive);
    ui.set_frame_size(width, HEIGHT);
    ui.select(agent());
    ui.set_spell_catalog(catalog(1, specs));
    ui
}

#[test]
fn s4_a1_the_overflow_is_dim_text_with_no_fill_in_every_theme() {
    // S-1: `+N` is `text.dim` on no background, whatever the theme; a legible role that is not the dim one
    // (the inverse text of a cap) fails here.
    let scene = world();
    for choice in ThemeChoice::ALL {
        for width in [125_u16, 150, 187] {
            let mut ui = themed(choice, width, &NINE);
            let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
            let theme = ui.design().theme();
            let dim = theme.color(RoleName::TextDim);
            assert_ne!(
                dim,
                theme.color(RoleName::TextInverse),
                "{choice:?}: the two roles differ, so the pin means something"
            );
            let plus_x = width - 3;
            for column in [plus_x, plus_x + 1] {
                let cell = buffer
                    .cell((column, HEIGHT - 2))
                    .unwrap_or_else(|| panic!("{choice:?} {width}: a cell at {column}"));
                assert_eq!(
                    cell.fg,
                    dim,
                    "{choice:?} {width}: `{}` is dim text",
                    cell.symbol()
                );
                assert_eq!(
                    cell.bg,
                    Color::Reset,
                    "{choice:?} {width}: `{}` has no fill",
                    cell.symbol()
                );
            }
        }
    }
}

#[test]
fn s4_a1_the_disabled_mark_is_the_alert_role_for_claimed_and_broken() {
    // S-2: the `!` of a disabled slot wears `role.danger` — both kinds, the compact bar and the hotbar, every
    // theme — while the rest of the slot is dim text.
    let scene = world();
    for choice in ThemeChoice::ALL {
        for (width, mark_dx, row) in [
            (92_u16, 1_u16, HEIGHT - 1),
            (125, 3, HEIGHT - 2),
            (187, 3, HEIGHT - 2),
        ] {
            let mut ui = themed(choice, width, &DISABLED);
            let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
            let theme = ui.design().theme();
            let danger = theme.color(RoleName::RoleDanger);
            assert_ne!(
                danger,
                theme.color(RoleName::TextDim),
                "{choice:?}: the two roles differ, so the pin means something"
            );
            // DISABLED's slots in digit order: 1, 3 (claimed twice), 4 (broken), 5.
            for (index, what) in [(1_usize, "claimed"), (2, "broken")] {
                let x = slot_x(width, 4, index) + mark_dx;
                let cell = buffer
                    .cell((x, row))
                    .unwrap_or_else(|| panic!("{choice:?} {width}: a cell at {x}"));
                assert_eq!(cell.symbol(), "!", "{choice:?} {width}: the {what} mark");
                assert_eq!(
                    cell.fg, danger,
                    "{choice:?} {width}: the {what} `!` is the alert role"
                );
            }
        }
    }
}

/// `FIVE` with slot 1's file edited so a cast would notice, in the two ways a catalog can say so: its
/// Glyph (the slot's own text), or — the slot reading exactly alike — only its content revision.
fn edited_catalog(generation: u64, how: usize) -> agentlemancer_core::spell::catalog::SpellCatalog {
    let mut specs = FIVE;
    if how == 0 {
        specs[0].glyph = Some("⎈");
        return catalog(generation, &specs);
    }
    let mut details = BTreeMap::new();
    details.insert(
        spell_id("build.toml"),
        FileDetail {
            steps: Vec::new(),
            revision: SpellRevision::of(b"edited", true, None),
        },
    );
    catalog(generation, &specs).with_details(details)
}

#[test]
fn s4_a2_an_edit_that_keeps_the_digit_ends_the_arming_for_good() {
    // S-10: the arming's memory is the slot as drawn, not its digit. A same-key edit clears it at once — not
    // merely at the next frame — and the file's original contents coming back later arm nothing again.
    let scene = world();
    for how in [0_usize, 1] {
        let mut ui = armed_ui(&scene);
        assert!(ui.set_spell_catalog(edited_catalog(2, how)));
        assert!(
            ui.spell_arming().is_none(),
            "edit {how}: a same-key edit cleared the arming at the install"
        );
        assert!(ui.set_spell_catalog(catalog(3, &FIVE)));
        assert!(
            ui.spell_arming().is_none(),
            "edit {how}: the original contents do not bring it back"
        );
        assert!(
            !says_armed(&ui, &scene, 92, 1),
            "edit {how}: and the footer does not say armed"
        );
    }
}

#[test]
fn s4_a3_an_edit_that_keeps_the_digit_ends_the_fade_for_good() {
    // Rule C (S-13): a fade belongs to the slot as drawn. A same-key edit ends it at the install, and the
    // original contents arriving before the next paint do not revive it: the slot reads idle, and no deadline stands.
    let scene = world();
    for how in [0_usize, 1] {
        let mut ui = immersive(92, &FIVE);
        let mut twin = immersive(92, &FIVE);
        let idle = draw_at(&mut twin, &scene, 1_000, 92, HEIGHT);
        let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
        accept(&mut ui, &FIVE[0]);
        twin.set_spell_footer(first_step(&FIVE[0], 2));
        let start = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
        assert_ne!(
            slot_bg(&start, 92, 0),
            slot_bg(&idle, 92, 0),
            "edit {how}: the fade lives before the edit"
        );
        assert!(ui.set_spell_catalog(edited_catalog(2, how)));
        assert!(ui.set_spell_catalog(catalog(3, &FIVE)));
        let after = draw_at(&mut ui, &scene, 1_100, 92, HEIGHT);
        let resting = draw_at(&mut twin, &scene, 1_100, 92, HEIGHT);
        assert_eq!(
            slot_bg(&after, 92, 0),
            slot_bg(&resting, 92, 0),
            "edit {how}: the edit ended the fade; the slot is idle"
        );
        assert_eq!(
            ui.next_deadline(),
            twin.next_deadline(),
            "edit {how}: no frame deadline of a fade that ended"
        );
    }
}

#[test]
fn s4_a2_the_armed_guidance_names_the_steps_in_execution_order() {
    // G20 (S-16): "the footer names its steps" — in the order they run, with the cast instruction kept, whole or wrapped.
    let cat = catalog(1, &FIVE).with_details(BTreeMap::from([(
        spell_id("build.toml"),
        FileDetail {
            steps: vec![StepKind::Run, StepKind::Summon, StepKind::Pane],
            revision: SpellRevision::of(b"build", true, None),
        },
    )]));
    let slots = bar_slots(&cat);
    let Some(slot) = slots.iter().find(|slot| slot.key == key(1)) else {
        panic!("slot 1 is drawn");
    };
    let ui = immersive(92, &[]);
    for (width, rows) in [(120_u16, 1_u16), (50, 2)] {
        let text = armed_lines(slot, ui.design().glyphs(), width, rows).join(" ");
        let at = |kind: StepKind| {
            text.find(kind.spelling())
                .unwrap_or_else(|| panic!("{width}: `{}` is named in {text:?}", kind.spelling()))
        };
        let (run, summon, pane) = (at(StepKind::Run), at(StepKind::Summon), at(StepKind::Pane));
        assert!(
            run < summon && summon < pane,
            "{width}: the kinds are named in execution order: {text:?}"
        );
        assert!(
            text.contains("click again or press 1"),
            "{width}: the cast instruction stays: {text:?}"
        );
    }
}

// ---- the survivors of the saboteur's second pass (S-4, S-5, S-6, S-13, S-14, S-15) ----------------------

#[test]
fn s4_a2_a_queued_click_on_a_slot_that_changed_under_its_digit_is_ignored() {
    // S-4: a click queued behind input no frame has shown is hit-tested against the frame drawn and acts only
    // while the bar draws a slot *equal* to the one clicked — its digit alone is not the slot. A same-key edit of
    // the Glyph, or of the content revision only, makes it Ignored and arms nothing.
    let scene = world();
    let view = scene.view();
    let at = left_click(slot_x(92, 5, 0), HEIGHT - 1);

    // Control: the catalog unchanged, the same queued click arms.
    let mut ui = immersive(92, &FIVE);
    settle(&mut ui, &scene, 0, 92, HEIGHT);
    let drawn = frame_at(&view, &ui, 92, HEIGHT);
    let drawn_ui = ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(at, &mut ui, &view, &drawn, &drawn_ui),
        KeyOutcome::Handled,
        "an unchanged slot: the queued click arms"
    );
    assert!(ui.spell_arming().is_some(), "and arms it");

    for how in [0_usize, 1] {
        let mut ui = immersive(92, &FIVE);
        settle(&mut ui, &scene, 0, 92, HEIGHT);
        let drawn = frame_at(&view, &ui, 92, HEIGHT);
        let drawn_ui = ui.clone();
        assert!(ui.set_spell_catalog(edited_catalog(2, how)));
        assert_eq!(
            handle_mouse_as_drawn(at, &mut ui, &view, &drawn, &drawn_ui),
            KeyOutcome::Ignored,
            "edit {how}: the slot drawn is not the slot now"
        );
        assert!(
            ui.spell_arming().is_none(),
            "edit {how}: the stale click armed nothing"
        );
    }
}

#[test]
fn s4_a2_a_modified_key_disarms_and_keeps_its_own_action() {
    // S-5: "any other key" includes a modified one. Ctrl-t takes the Spell off the bar and still arms the
    // selected Card, as it does with no Spell armed; Alt-j disarms too.
    let scene = world();
    let view = scene.view();
    let mut ui = armed_ui(&scene);
    assert!(ui.armed().is_none(), "no Card is armed before");
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL),
        &mut ui,
        &view,
    );
    assert!(ui.spell_arming().is_none(), "ctrl-t disarms the Spell");
    assert!(
        ui.armed().is_some(),
        "and does its own thing: the Card arms"
    );

    let mut ui = armed_ui(&scene);
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('j'), KeyModifiers::ALT),
        &mut ui,
        &view,
    );
    assert!(ui.spell_arming().is_none(), "alt-j disarms the Spell");
}

#[test]
fn s4_a2_a_right_click_on_the_overflow_only_disarms() {
    // S-6: the overflow opens `S` for a left click only; a right click on it is a disarm and nothing else —
    // armed or not, no Spellbook, no arming.
    let scene = world();
    let view = scene.view();
    let width = 125_u16;
    let (plus_x, top) = (width - 3, HEIGHT - 2);
    let mut ui = immersive(width, &NINE);
    settle(&mut ui, &scene, 0, width, HEIGHT);
    assert_eq!(
        handle_mouse(right_click(plus_x, top), &mut ui, &view, width, HEIGHT),
        KeyOutcome::Handled,
        "a right click on +N is handled and opens nothing"
    );
    assert_eq!(ui.overlay(), &Overlay::None);
    assert!(ui.spell_arming().is_none());

    let first = slot_x(width, 9, 0);
    assert_eq!(
        handle_mouse(left_click(first, top), &mut ui, &view, width, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(ui.spell_arming().is_some(), "slot 1 armed");
    assert_eq!(
        handle_mouse(right_click(plus_x, top), &mut ui, &view, width, HEIGHT),
        KeyOutcome::Handled,
        "armed: a right click on +N still opens nothing"
    );
    assert_eq!(ui.overlay(), &Overlay::None);
    assert!(ui.spell_arming().is_none(), "and it disarmed");
}

#[test]
fn s4_a3_no_color_fade_holds_no_frame_clock() {
    // S-13, Rule V: the monochrome fade's bold is constant until its end, so the frame clock is not held — only
    // the one deadline stands; the coloured fade steps through levels and does hold it.
    let scene = world();
    let view = scene.view();

    let mut ui = immersive(92, &FIVE);
    ui.set_monochrome(true);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert!(!ui.animating(&[], view.derived), "idle: no clock");
    accept(&mut ui, &FIVE[0]);
    let lit = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert_no_color_fade(&lit, 0, 1, "NO_COLOR fade");
    assert_eq!(ui.next_deadline(), Some(ts(2_500)));
    assert!(
        !ui.animating(&[], view.derived),
        "NO_COLOR: the fade is bold until its end and demands no frames"
    );

    let mut ui = immersive(92, &FIVE);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    accept(&mut ui, &FIVE[0]);
    let _ = draw_at(&mut ui, &scene, 1_000, 92, HEIGHT);
    assert!(
        ui.animating(&[], view.derived),
        "coloured: the fade's levels ride the frame clock (the control)"
    );
}

#[test]
fn s4_a1_a_disabled_slot_is_dim_text_with_no_fill_in_every_theme() {
    // S-14: every cell of a claimed or broken slot but its `!` — the digit, and the hotbar's reason — is
    // `text.dim` on no background, in each theme, in the compact bar and both hotbar widths.
    let scene = world();
    for choice in ThemeChoice::ALL {
        for (width, digit_dx, row, reason) in [
            (92_u16, 0_u16, HEIGHT - 1, None),
            (125, 1, HEIGHT - 2, Some((2_u16, HEIGHT - 1))),
            (187, 1, HEIGHT - 2, Some((2, HEIGHT - 1))),
        ] {
            let mut ui = themed(choice, width, &DISABLED);
            let buffer = draw_at(&mut ui, &scene, 0, width, HEIGHT);
            let theme = ui.design().theme();
            let dim = theme.color(RoleName::TextDim);
            for other in [RoleName::TextSecondary, RoleName::TextPrimary] {
                assert_ne!(dim, theme.color(other), "{choice:?}: the roles differ");
            }
            for index in [1_usize, 2] {
                let x = slot_x(width, 4, index);
                let mut cells = vec![(x + digit_dx, row)];
                if let Some((dx, reason_row)) = reason {
                    cells.push((x + dx, reason_row));
                }
                for (cx, cy) in cells {
                    let cell = buffer
                        .cell((cx, cy))
                        .unwrap_or_else(|| panic!("{choice:?} {width}: a cell at ({cx}, {cy})"));
                    assert_eq!(
                        cell.fg,
                        dim,
                        "{choice:?} {width}: `{}` of disabled slot {index} is dim text",
                        cell.symbol()
                    );
                    assert_eq!(
                        cell.bg,
                        Color::Reset,
                        "{choice:?} {width}: `{}` of disabled slot {index} has no fill",
                        cell.symbol()
                    );
                }
            }
        }
    }
}

#[test]
fn s4_a2_the_armed_guidance_counts_the_declared_inputs() {
    // S-15: the guidance says how many Inputs the Spell will ask — none, `1 input`, and `{n} inputs` for the
    // real n, never a neighbour.
    let ui = immersive(92, &[]);
    for (inputs, words) in [
        (0_usize, "run"),
        (1, "1 input, then run"),
        (2, "2 inputs, then run"),
        (3, "3 inputs, then run"),
    ] {
        let mut specs = FIVE;
        specs[0].inputs = inputs;
        let cat = catalog(1, &specs).with_details(BTreeMap::from([(
            spell_id("build.toml"),
            FileDetail {
                steps: vec![StepKind::Run],
                revision: SpellRevision::of(b"build", true, None),
            },
        )]));
        let slots = bar_slots(&cat);
        let Some(slot) = slots.iter().find(|slot| slot.key == key(1)) else {
            panic!("slot 1 is drawn");
        };
        let text = armed_lines(slot, ui.design().glyphs(), 120, 2).join(" ");
        assert!(
            text.contains(&format!("· {words} · click again")),
            "{inputs} inputs: `{words}` in {text:?}"
        );
    }
}
