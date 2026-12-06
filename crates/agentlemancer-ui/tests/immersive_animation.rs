//! Arc 20 slice 6, acceptance P6.1 and P6.2 (ADR-0054).
//!
//! Time is data: every instant is a `Timestamp` the test sets with `UiState::set_clock`, the shell's
//! one clock; nothing here waits on a wall clock. A "step" is what the shell does around one draw:
//! set the clock, `advance_cosmetics`, lay the frame out, `settle_frame` with **the layout about to be
//! drawn**, and only then paint (cancellation is decided before the paint, R2).
//!
//! This file imports the slice's new API (`EffectKind`, `effect_level`,
//! `effect_rising`, `Pose`, `pose_at`, `next_bout_change`, `Saying`, `UiState::start_effect`,
//! `effect_of`, `note_input`, `focus_changed`, `advance_cosmetics`, `settle_frame`, `next_deadline`,
//! `bout_pose`, `saying`): it compiles once they exist.

#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "a test's failed `unwrap` is its failure; each scene is one test read top to bottom"
)]

#[path = "support/scene.rs"]
mod scene;

use std::collections::BTreeSet;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardState, Cause, ChamberId, HarnessKind, Timestamp, TrackingState,
    TrackingStateParts,
};
use agentlemancer_core::ledger::{Fact, LaneEpoch, LedgerBook, LedgerFacts, Usd};
use agentlemancer_core::plan::{Intent, Refusal, RefusalReason};
use agentlemancer_ui::render::{footer_lines, frame_at};
use agentlemancer_ui::{
    ActionOutcome, Animation, ArmedSubject, BOUT_GAP_MILLIS, BOUT_MILLIS, CockpitFacts, EffectKind,
    FooterMessage, GlyphTier, IDLE_MILLIS, KeyCode, KeyEvent, KeyModifiers, LookClass, Notice,
    NoticeScope, NoticeSeverity, Overlay, PaneFocus, Pose, RoleName, Saying, Selection, ThemeMode,
    UiState, effect_level, effect_rising, handle_key, next_bout_change, next_visible_bout_change,
    pose_at,
};
use ratatui::buffer::Buffer;
use ratatui::style::Modifier;
use scene::{FEAT, PROJ, Scene, at, book_of, card, cost_facts, frame, id, line, text, ts, ui_of};

const KINDS: [EffectKind; 6] = [
    EffectKind::Summon,
    EffectKind::Resurrect,
    EffectKind::Slay,
    EffectKind::Bury,
    EffectKind::NeedsYou,
    EffectKind::Done,
];

/// Wide enough for M rows, below 92 so no tip line (and no tip deadline) mixes in; tall enough for
/// the mascot's room under a small list.
const W: u16 = 80;
const H: u16 = 40;

fn waiting() -> CardId {
    id(HarnessKind::ClaudeCode, "waiting")
}
fn done() -> CardId {
    id(HarnessKind::Opencode, "done")
}
fn busy() -> CardId {
    id(HarnessKind::Omp, "busy")
}
fn idle() -> CardId {
    id(HarnessKind::ClaudeCode, "idle")
}
fn dead() -> CardId {
    id(HarnessKind::Opencode, "dead")
}

/// Waiting (permission) and Busy in `feat`; Done and Idle in the main checkout; Dead last in `feat`.
fn world() -> Scene {
    Scene::new(vec![
        (
            Card {
                cause: Some(Cause::Permission),
                ..card(waiting(), CardState::Waiting, "answer me")
            },
            false,
        ),
        (card(done(), CardState::Done, "ship it"), true),
        (card(busy(), CardState::Busy, "working hard"), false),
        (card(idle(), CardState::Idle, "tidy up"), true),
        (card(dead(), CardState::Dead, "old spike"), false),
    ])
}

/// An Idle and a Dead agent: nothing needs you, nothing works.
fn quiet() -> Scene {
    Scene::new(vec![
        (card(idle(), CardState::Idle, "tidy up"), true),
        (card(dead(), CardState::Dead, "old spike"), false),
    ])
}

fn immersive(tier: GlyphTier) -> UiState {
    ui_of(ThemeMode::Immersive, tier)
}

/// The part of a draw that precedes the paint: the clock, the cosmetics, the layout about to be drawn
/// and its settle. Returns the layout.
fn prepaint(
    ui: &mut UiState,
    scene: &Scene,
    ms: i64,
    width: u16,
    height: u16,
) -> agentlemancer_ui::FrameLayout {
    ui.set_clock(ts(ms));
    let view = scene.view();
    ui.advance_cosmetics(&view);
    let layout = frame_at(&view, ui, width, height);
    ui.settle_frame(&layout);
    layout
}

/// One draw as the shell makes it at `ms`: everything before the paint, then the paint.
fn step(ui: &mut UiState, scene: &Scene, ms: i64, width: u16, height: u16) -> Buffer {
    prepaint(ui, scene, ms, width, height);
    frame(width, height, &scene.view(), ui)
}

fn placed_lines(scene: &Scene, ui: &UiState, card: &CardId, width: u16) -> BTreeSet<u16> {
    frame_at(&scene.view(), ui, width, H)
        .list
        .placed
        .iter()
        .filter(|placed| placed.row.card() == Some(card))
        .flat_map(|placed| placed.y..placed.y + placed.lines)
        .collect()
}

/// The lines on which two frames differ, by symbol or style.
fn differing_lines(a: &Buffer, b: &Buffer) -> BTreeSet<u16> {
    let area = a.area;
    (0..area.height)
        .filter(|&y| {
            (0..area.width).any(|x| match (a.cell((x, y)), b.cell((x, y))) {
                (Some(one), Some(other)) => one != other,
                _ => true,
            })
        })
        .collect()
}

fn with_tracking(scene: &mut Scene, folded: &[&str]) {
    scene.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: vec![agentlemancer_core::domain::CryptId::new(PathBuf::from(
            PROJ,
        ))],
        collapsed: BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: folded
            .iter()
            .map(|path| ChamberId::new(PathBuf::from(path)))
            .collect(),
    });
}

fn bout_ui() -> UiState {
    let mut ui = immersive(GlyphTier::Ascii);
    ui.set_frame_size(W, H);
    ui
}

fn said(ui: &UiState) -> Option<String> {
    ui.saying().map(Saying::words)
}

// ================================================================================================
// P6.1 — the six effects
// ================================================================================================

#[test]
fn p6_1_each_effect_lasts_its_own_time_in_100_ms_steps() {
    let tables: [(EffectKind, i64, &[u8]); 6] = [
        (EffectKind::Summon, 800, &[25, 50, 75, 100, 100, 75, 50, 25]),
        (
            EffectKind::Resurrect,
            800,
            &[25, 50, 75, 100, 100, 75, 50, 25],
        ),
        (EffectKind::Slay, 700, &[28, 57, 85, 100, 85, 57, 28]),
        (EffectKind::Bury, 700, &[28, 57, 85, 100, 85, 57, 28]),
        (EffectKind::NeedsYou, 600, &[33, 66, 100, 100, 66, 33]),
        (EffectKind::Done, 600, &[33, 66, 100, 100, 66, 33]),
    ];
    for (kind, millis, levels) in tables {
        assert_eq!(kind.millis(), millis, "{kind:?}");
        assert!(millis < 1_000, "every effect is under a second");
        for (k, level) in levels.iter().enumerate() {
            let k = i64::try_from(k).unwrap();
            for elapsed in [k * 100, k * 100 + 1, k * 100 + 99] {
                assert_eq!(
                    effect_level(kind, elapsed),
                    Some(*level),
                    "{kind:?} at {elapsed}"
                );
            }
        }
        assert_eq!(
            effect_level(kind, millis),
            None,
            "{kind:?} ends at {millis}"
        );
        assert_eq!(effect_level(kind, -1), None, "{kind:?} has not begun");
        // Through the UI's own clock, on a drawn row.
        let scene = world();
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        ui.start_effect(idle(), kind, ts(1_000));
        for elapsed in [0, 99, 100, millis - 1] {
            ui.set_clock(ts(1_000 + elapsed));
            assert_eq!(
                ui.effect_of(&idle()),
                Some((kind, effect_level(kind, elapsed).unwrap())),
                "{kind:?} at +{elapsed}"
            );
            let rows = ui.list_rows(&scene.view());
            assert!(
                ui.animating(&rows, &scene.derived),
                "{kind:?}: the frame clock runs"
            );
        }
        ui.set_clock(ts(1_000 + millis));
        assert_eq!(ui.effect_of(&idle()), None, "{kind:?}: over at its end");
        step(&mut ui, &scene, 1_000 + millis, W, H);
        let rows = ui.list_rows(&scene.view());
        assert!(
            !ui.animating(&rows, &scene.derived)
                || rows
                    .iter()
                    .any(|row| matches!(row, agentlemancer_ui::Row::SectionHeader { .. })),
            "{kind:?}: no frame demand of its own once over"
        );
    }
}

#[test]
fn p6_1_the_first_half_brightens_and_the_second_fades() {
    for kind in KINDS {
        let millis = kind.millis();
        for elapsed in (0..millis).step_by(100) {
            let rising = effect_rising(kind, elapsed);
            assert_eq!(
                rising,
                100 * (elapsed / 100) < millis / 2,
                "{kind:?} {elapsed}"
            );
        }
        // Levels climb to the middle and fall after it.
        let levels: Vec<u8> = (0..millis)
            .step_by(100)
            .map(|e| effect_level(kind, e).unwrap())
            .collect();
        let peak = levels.iter().position(|level| *level == 100).unwrap();
        assert!(
            levels[..=peak].windows(2).all(|w| w[0] <= w[1]),
            "{kind:?}: {levels:?}"
        );
        assert!(
            levels[peak..].windows(2).all(|w| w[0] >= w[1]),
            "{kind:?}: {levels:?}"
        );
    }
    // Drawn: bold while rising, not while fading; the frame differs from the still one only while
    // the effect runs; at its end the frame is the still one again.
    let scene = quiet();
    let view = scene.view();
    let mut still = immersive(GlyphTier::Unicode);
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut still, &scene, 0, W, H);
    step(&mut ui, &scene, 0, W, H);
    let lines = placed_lines(&scene, &ui, &idle(), W);
    ui.start_effect(idle(), EffectKind::Summon, ts(10));
    for elapsed in [0, 300, 400, 700, 800] {
        ui.set_clock(ts(10 + elapsed));
        still.set_clock(ts(10 + elapsed));
        let drawn = frame(W, H, &view, &ui);
        let base = frame(W, H, &view, &still);
        let differs = differing_lines(&drawn, &base);
        if elapsed < 800 {
            assert!(!differs.is_empty(), "+{elapsed}: the effect is drawn");
            assert!(
                differs.is_subset(&lines),
                "+{elapsed}: only its own row: {differs:?}"
            );
            let y = *lines.iter().next().unwrap();
            let bold = (0..W).any(|x| {
                drawn
                    .cell((x, y))
                    .is_some_and(|cell| cell.modifier.contains(Modifier::BOLD))
                    && !base
                        .cell((x, y))
                        .is_some_and(|cell| cell.modifier.contains(Modifier::BOLD))
            });
            assert_eq!(
                bold,
                elapsed < 400,
                "+{elapsed}: bold exactly while it brightens"
            );
        } else {
            assert!(
                differs.is_empty(),
                "+{elapsed}: over, the still frame: {differs:?}"
            );
        }
    }
}

/// The first step of `kind` whose level is 100: the peak, where the blend *is* the accent.
fn peak_of(kind: EffectKind) -> i64 {
    (0..kind.millis())
        .step_by(100)
        .find(|elapsed| effect_level(kind, *elapsed) == Some(100))
        .unwrap()
}

#[test]
fn p6_1_each_kind_peaks_at_its_own_accent_role_on_an_unselected_row() {
    // The accent is the kind's existing role — Summon and Resurrect `TextSelected`,
    // Slay `RoleDanger`, Bury `StateDead`, NeedsYou `StateWaiting`, Done `StateDone`. The oracle
    // here is that table read through the theme, never the implementation's accent helper.
    let table = [
        (EffectKind::Summon, RoleName::TextSelected),
        (EffectKind::Resurrect, RoleName::TextSelected),
        (EffectKind::Slay, RoleName::RoleDanger),
        (EffectKind::Bury, RoleName::StateDead),
        (EffectKind::NeedsYou, RoleName::StateWaiting),
        (EffectKind::Done, RoleName::StateDone),
    ];
    let scene = quiet();
    let view = scene.view();
    let probe = immersive(GlyphTier::Unicode);
    let colours: Vec<_> = table
        .iter()
        .map(|(_, role)| probe.design().theme().color(*role))
        .collect();
    for (one, (_, role_one)) in table.iter().enumerate() {
        for (other, (_, role_other)) in table.iter().enumerate().skip(one + 1) {
            if role_one != role_other {
                assert_ne!(
                    colours[one], colours[other],
                    "{role_one:?} and {role_other:?} must read apart, or a swap would pass"
                );
            }
        }
    }
    for ((kind, role), colour) in table.iter().zip(&colours) {
        if *kind == EffectKind::Bury {
            continue; // a Bury has no live row: its departing glyph is checked below
        }
        let mut still = immersive(GlyphTier::Unicode);
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut still, &scene, 0, W, H);
        step(&mut ui, &scene, 0, W, H);
        assert_ne!(
            ui.selection(),
            Some(&Selection::Card(dead())),
            "the Dead row is not the selected one"
        );
        let lines = placed_lines(&scene, &ui, &dead(), W);
        assert!(!lines.is_empty());
        let area = frame_at(&view, &ui, W, H).list.area;
        ui.start_effect(dead(), *kind, ts(1_000));
        let peak = ts(1_000 + peak_of(*kind));
        ui.set_clock(peak);
        still.set_clock(peak);
        let drawn = frame(W, H, &view, &ui);
        let base = frame(W, H, &view, &still);
        for &y in &lines {
            for x in area.x..area.right() {
                let (cell, rest) = (drawn.cell((x, y)).unwrap(), base.cell((x, y)).unwrap());
                assert_eq!(
                    cell.fg, *colour,
                    "{kind:?} at its peak: ({x}, {y}) is {role:?}"
                );
                assert_eq!(cell.symbol(), rest.symbol(), "{kind:?}: style only");
            }
        }
    }
    // A Bury's departure glyph peaks at `StateDead` over the rectangle its row left.
    let mut scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    let y = *placed_lines(&scene, &ui, &dead(), W).iter().next().unwrap();
    ui.start_effect(dead(), EffectKind::Bury, ts(1_000));
    scene.derived.cards.retain(|found| found.id != dead());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != dead());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != dead());
        }
    }
    let dead_colour = ui.design().theme().color(RoleName::StateDead);
    let buffer = step(&mut ui, &scene, 1_000 + peak_of(EffectKind::Bury), W, H);
    let glyphs: Vec<_> = (0..W)
        .filter_map(|x| buffer.cell((x, y)))
        .filter(|cell| cell.symbol() == "▁")
        .collect();
    assert!(!glyphs.is_empty(), "the departure is painted");
    assert!(glyphs.iter().all(|cell| cell.fg == dead_colour));
}

#[test]
fn p6_1_an_effect_paints_every_drawn_copy_of_its_card_and_nothing_else() {
    for width in [40_u16, 92, 187] {
        let scene = world();
        let view = scene.view();
        let mut still = immersive(GlyphTier::Unicode);
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut still, &scene, 0, width, H);
        step(&mut ui, &scene, 0, width, H);
        let copies = frame_at(&view, &ui, width, H)
            .list
            .placed
            .iter()
            .filter(|placed| placed.row.card() == Some(&waiting()))
            .count();
        assert_eq!(
            copies, 2,
            "{width}: the attention copy and the agent row are drawn"
        );
        let lines = placed_lines(&scene, &ui, &waiting(), width);
        ui.start_effect(waiting(), EffectKind::NeedsYou, ts(100));
        ui.set_clock(ts(150));
        still.set_clock(ts(150));
        let differs = differing_lines(
            &frame(width, H, &view, &ui),
            &frame(width, H, &view, &still),
        );
        let rows = frame_at(&view, &ui, width, H).list.placed;
        for placed in rows.iter().filter(|p| p.row.card() == Some(&waiting())) {
            assert!(
                (placed.y..placed.y + placed.lines).any(|y| differs.contains(&y)),
                "{width}: the copy {:?} is animated",
                placed.row
            );
        }
        assert!(
            differs.is_subset(&lines),
            "{width}: nothing else: {differs:?} vs {lines:?}"
        );
        // The effect is never in the row, hit or selection plans.
        assert_eq!(
            frame_at(&view, &ui, width, H).list.placed.len(),
            frame_at(&view, &still, width, H).list.placed.len()
        );
        assert_eq!(ui.selection(), still.selection());
    }
}

#[test]
fn p6_1_every_line_of_every_copy_carries_the_effect_the_grown_second_line_included() {
    // Every placed row of the Card, every line of each. A selected Waiting
    // agent's row grows a second line (vitals / reason); it is tinted like the first.
    for width in [40_u16, 92, 187] {
        let scene = world();
        let view = scene.view();
        let mut still = immersive(GlyphTier::Unicode);
        let mut ui = immersive(GlyphTier::Unicode);
        for each in [&mut still, &mut ui] {
            each.select(Selection::Card(waiting()));
            step(each, &scene, 0, width, H);
        }
        let layout = frame_at(&view, &ui, width, H);
        let copies: Vec<_> = layout
            .list
            .placed
            .iter()
            .filter(|placed| placed.row.card() == Some(&waiting()))
            .collect();
        assert_eq!(copies.len(), 2, "{width}: two copies");
        assert!(
            copies.iter().any(|placed| placed.lines >= 2),
            "{width}: the selected copy grows a second line"
        );
        let area = layout.list.area;
        ui.start_effect(waiting(), EffectKind::NeedsYou, ts(100));
        let peak = ts(100 + peak_of(EffectKind::NeedsYou));
        ui.set_clock(peak);
        still.set_clock(peak);
        let drawn = frame(width, H, &view, &ui);
        let base = frame(width, H, &view, &still);
        let target = ui.design().theme().color(RoleName::StateWaiting);
        for copy in copies {
            for y in copy.y..copy.y + copy.lines {
                let mut changed_text = false;
                for x in area.x..area.right() {
                    let (cell, rest) = (drawn.cell((x, y)).unwrap(), base.cell((x, y)).unwrap());
                    assert_eq!(
                        cell.fg, target,
                        "{width}: line {y} of copy {:?}, column {x}",
                        copy.row
                    );
                    changed_text |= !rest.symbol().trim().is_empty() && rest.fg != cell.fg;
                }
                assert!(
                    changed_text,
                    "{width}: line {y} of copy {:?} has non-blank text that changed colour",
                    copy.row
                );
            }
        }
    }
}

#[test]
fn p6_1_a_folded_or_scrolled_off_card_draws_no_effect_and_none_is_replayed() {
    let mut scene = world();
    with_tracking(&mut scene, &[PROJ]);
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    // Idle lives in the folded main checkout and has no attention copy: nowhere drawn.
    assert!(placed_lines(&scene, &ui, &idle(), W).is_empty());
    ui.start_effect(idle(), EffectKind::Summon, ts(100));
    step(&mut ui, &scene, 100, W, H);
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "an undrawn Card's effect is dropped"
    );
    // Unfolded while the effect would still run: not replayed.
    with_tracking(&mut scene, &[]);
    step(&mut ui, &scene, 200, W, H);
    assert_eq!(ui.effect_of(&idle()), None, "never replayed");
    // Scrolled off: a list taller than the frame, the selection at its top.
    let many: Vec<(Card, bool)> = (0..40)
        .map(|n| {
            (
                card(
                    id(HarnessKind::ClaudeCode, &format!("s{n:02}")),
                    CardState::Idle,
                    "row",
                ),
                true,
            )
        })
        .collect();
    let scene = Scene::new(many);
    let mut ui = immersive(GlyphTier::Unicode);
    ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "s00")));
    step(&mut ui, &scene, 0, W, 12);
    let last = id(HarnessKind::ClaudeCode, "s39");
    ui.start_effect(last.clone(), EffectKind::Resurrect, ts(10));
    step(&mut ui, &scene, 10, W, 12);
    assert_eq!(
        ui.effect_of(&last),
        None,
        "a scrolled-off Card's effect is dropped"
    );
}

#[test]
fn p6_1_the_newest_effect_replaces_the_older() {
    let scene = world();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(busy(), EffectKind::Summon, ts(100));
    ui.start_effect(busy(), EffectKind::Slay, ts(300));
    ui.set_clock(ts(350));
    assert_eq!(
        ui.effect_of(&busy()),
        Some((
            EffectKind::Slay,
            effect_level(EffectKind::Slay, 50).unwrap()
        ))
    );
    ui.set_clock(ts(1_000));
    assert_eq!(
        ui.effect_of(&busy()),
        None,
        "the Slay's 700 ms are over at +700"
    );
}

#[test]
fn p6_1_an_overlay_or_a_resize_cancels_every_effect() {
    let scene = world();
    let view = scene.view();
    // An overlay.
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Summon, ts(100));
    ui.start_effect(waiting(), EffectKind::NeedsYou, ts(100));
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    step(&mut ui, &scene, 150, W, H);
    assert_eq!(ui.effect_of(&idle()), None);
    assert_eq!(ui.effect_of(&waiting()), None);
    let rows = ui.list_rows(&view);
    assert!(
        !ui.animating(&rows, &scene.derived),
        "no frame under an overlay"
    );
    let _ = handle_key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    step(&mut ui, &scene, 200, W, H);
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "not replayed when the overlay closes"
    );
    // A resize, in either dimension.
    for (width, height) in [(W + 1, H), (W, H - 1)] {
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        ui.start_effect(idle(), EffectKind::Summon, ts(100));
        step(&mut ui, &scene, 120, W, H);
        assert!(ui.effect_of(&idle()).is_some(), "the same size keeps it");
        step(&mut ui, &scene, 140, width, height);
        assert_eq!(
            ui.effect_of(&idle()),
            None,
            "a resize to {width}x{height} cancels it"
        );
        let resized = frame(width, height, &view, &ui);
        let mut rest = immersive(GlyphTier::Unicode);
        step(&mut rest, &scene, 0, width, height);
        step(&mut rest, &scene, 140, width, height);
        assert_eq!(
            resized,
            frame(width, height, &view, &rest),
            "the first buffer after a {width}x{height} resize is the resting one"
        );
    }
    // Focus loss.
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Summon, ts(100));
    ui.focus_changed(PaneFocus::Unfocused, ts(120));
    ui.set_clock(ts(130));
    assert_eq!(ui.effect_of(&idle()), None, "focus loss cancels it");
}

#[test]
fn p6_1_a_buried_rows_rectangle_is_painted_until_real_content_takes_it() {
    // The Dead agent is the list's last row: once Buried, its rectangle is empty.
    let mut scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    let lines = placed_lines(&scene, &ui, &dead(), W);
    assert!(!lines.is_empty());
    ui.start_effect(dead(), EffectKind::Bury, ts(100));
    scene.derived.cards.retain(|found| found.id != dead());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != dead());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != dead());
        }
    }
    for (elapsed, painted) in [(0, true), (350, true), (699, true), (700, false)] {
        let buffer = step(&mut ui, &scene, 100 + elapsed, W, H);
        let y = *lines.iter().next().unwrap();
        assert_eq!(
            line(&buffer, y).contains('▁'),
            painted,
            "+{elapsed}: the departing rectangle {}",
            if painted { "is painted" } else { "is clear" }
        );
        let rows = frame_at(&scene.view(), &ui, W, H).list.placed;
        assert!(
            rows.iter().all(|placed| placed.row.card() != Some(&dead())),
            "never a row of the model"
        );
    }
    // A Card in the middle: the rows below move up into its rectangle, so nothing is painted and the
    // departure is dropped.
    let mut scene = world();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Bury, ts(100));
    scene.derived.cards.retain(|found| found.id != idle());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != idle());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != idle());
        }
    }
    let buffer = step(&mut ui, &scene, 150, W, H);
    assert!(
        !text(&buffer).contains('▁'),
        "real content took the rectangle:\n{}",
        text(&buffer)
    );
    assert_eq!(ui.effect_of(&idle()), None);
}

#[test]
fn p6_1_needs_you_and_done_fire_on_a_later_install_never_the_first() {
    let mut scene = world();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.note_needs_you(&scene.derived, ts(0));
    step(&mut ui, &scene, 0, W, H);
    assert_eq!(
        ui.effect_of(&waiting()),
        None,
        "no replay of the first install"
    );
    assert_eq!(
        ui.effect_of(&done()),
        None,
        "no replay of the first install"
    );
    // Idle → Waiting, Waiting → Done on a later install.
    scene.set_state(&idle(), CardState::Waiting);
    scene.set_state(&waiting(), CardState::Done);
    ui.note_needs_you(&scene.derived, ts(1_000));
    ui.set_clock(ts(1_000));
    assert_eq!(
        ui.effect_of(&idle()).map(|(kind, _)| kind),
        Some(EffectKind::NeedsYou)
    );
    assert_eq!(
        ui.effect_of(&waiting()).map(|(kind, _)| kind),
        Some(EffectKind::Done)
    );
    assert_eq!(
        ui.effect_of(&done()),
        None,
        "a Card already Done does not fire again"
    );
    ui.set_clock(ts(1_600));
    assert_eq!(ui.effect_of(&idle()), None, "600 ms");
}

/// A Waiting and a Busy agent first, then fourteen Idle ones: the list overflows a short pane.
fn long_world() -> Scene {
    let mut cards = vec![
        (
            Card {
                cause: Some(Cause::Permission),
                ..card(waiting(), CardState::Waiting, "answer me")
            },
            true,
        ),
        (card(busy(), CardState::Busy, "working hard"), true),
    ];
    cards.extend((0..14).map(|n| {
        (
            card(
                id(HarnessKind::ClaudeCode, &format!("s{n:02}")),
                CardState::Idle,
                "row",
            ),
            true,
        )
    }));
    Scene::new(cards)
}

#[test]
fn p6_1_an_effect_does_not_start_while_unfocused_or_covered_and_is_not_replayed() {
    // D4: motion exists only on a focused, uncovered surface (Q58). An outcome that
    // lands while the pane is unfocused or under an overlay starts nothing, and returning replays
    // nothing.
    let scene = world();
    let view = scene.view();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.focus_changed(PaneFocus::Unfocused, ts(1_000));
    ui.start_effect(idle(), EffectKind::Slay, ts(1_100));
    ui.set_clock(ts(1_200));
    assert_eq!(ui.effect_of(&idle()), None, "no effect is born unfocused");
    let rows = ui.list_rows(&view);
    assert!(
        !ui.animating(&rows, &scene.derived),
        "no frame while unfocused, though the list shows a NEEDS YOU header and a Busy agent"
    );
    ui.focus_changed(PaneFocus::Focused, ts(2_000));
    ui.set_clock(ts(2_050));
    assert_eq!(ui.effect_of(&idle()), None, "nothing is replayed on return");
    step(&mut ui, &scene, 2_100, W, H);
    let rows = ui.list_rows(&view);
    assert!(
        ui.animating(&rows, &scene.derived),
        "the control: focused again, today's shimmer runs"
    );
    // Covered by an overlay.
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    assert!(
        !matches!(ui.overlay(), Overlay::None),
        "the control: help is open"
    );
    ui.start_effect(idle(), EffectKind::Summon, ts(3_000));
    ui.set_clock(ts(3_050));
    assert_eq!(ui.effect_of(&idle()), None, "no effect under an overlay");
    let _ = handle_key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    ui.set_clock(ts(3_100));
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "nothing is replayed when the overlay closes"
    );
}

#[test]
fn p6_1_todays_motion_stops_while_unfocused_and_while_scrolled_off() {
    // D4: the shimmer, the sweep and the Busy glyph obey the same gate, in both presentations.
    let scene = world();
    let view = scene.view();
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        let mut ui = ui_of(mode, GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        let rows = ui.list_rows(&view);
        assert!(
            ui.animating(&rows, &scene.derived),
            "{mode:?}: the control — a drawn NEEDS YOU header shimmers"
        );
        ui.focus_changed(PaneFocus::Unfocused, ts(500));
        assert!(!ui.animating(&rows, &scene.derived), "{mode:?}: unfocused");
        ui.focus_changed(PaneFocus::Focused, ts(900));
        assert!(
            ui.animating(&rows, &scene.derived),
            "{mode:?}: focused again"
        );
    }
    // Scrolled off: with the selection on the last of many rows in a short frame the attention
    // sections and the Busy agent are not drawn; a shimmer or a turning glyph nobody sees moves nothing.
    let long = long_world();
    let view = long.view();
    let last = id(HarnessKind::ClaudeCode, "s13");
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        let mut ui = ui_of(mode, GlyphTier::Unicode);
        ui.select(Selection::Card(last.clone()));
        step(&mut ui, &long, 0, W, 12);
        step(&mut ui, &long, 100, W, 12);
        let layout = frame_at(&view, &ui, W, 12);
        assert!(
            layout.list.placed.iter().all(|placed| !matches!(
                placed.row,
                agentlemancer_ui::Row::SectionHeader { .. }
            ) && placed.row.card() != Some(&busy())),
            "{mode:?}: the control — no header and no Busy row is drawn at 12 rows on the last row"
        );
        let rows = ui.list_rows(&view);
        assert!(
            !ui.animating(&rows, &long.derived),
            "{mode:?}: a header and a Busy glyph that are not drawn move nothing"
        );
        let mut top = ui_of(mode, GlyphTier::Unicode);
        step(&mut top, &long, 0, W, 40);
        step(&mut top, &long, 100, W, 40);
        let rows = top.list_rows(&view);
        assert!(
            top.animating(&rows, &long.derived),
            "{mode:?}: the control — the same world with its header drawn animates"
        );
    }
}

#[test]
fn p6_1_under_no_color_an_effect_wakes_only_at_its_bold_edges() {
    // D4: crossterm drops colour under NO_COLOR, so an effect's fade shows nothing; the bold half is
    // all that is seen, and it changes three times: start, half, end.
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.set_monochrome(true);
    let rest = step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Summon, ts(1_000));
    let rising = step(&mut ui, &scene, 1_000, W, H);
    let rows = ui.list_rows(&scene.view());
    assert!(
        !ui.animating(&rows, &scene.derived),
        "no frame clock: the blend is not drawn"
    );
    assert_eq!(
        ui.next_deadline(),
        Some(ts(1_400)),
        "the bold half ends at half the effect"
    );
    let own = placed_lines(&scene, &ui, &idle(), W);
    let changed = differing_lines(&rest, &rising);
    assert!(
        !changed.is_empty() && changed.is_subset(&own),
        "the bold half changes the Card's own rows: {changed:?} of {own:?}"
    );
    let fading = step(&mut ui, &scene, 1_400, W, H);
    assert_eq!(
        differing_lines(&rest, &fading),
        BTreeSet::new(),
        "the fading half draws as rest: only colour distinguishes it"
    );
    assert_ne!(
        ui.next_deadline(),
        Some(ts(1_800)),
        "the end waits for nothing: the colourless fade already draws what rest draws (D10)"
    );
    let ended = step(&mut ui, &scene, 1_800, W, H);
    assert_eq!(
        differing_lines(&rest, &ended),
        BTreeSet::new(),
        "the end draws what rest draws: no wake would have shown anything"
    );
    assert_eq!(ui.effect_of(&idle()), None, "the effect is dropped lazily");
    // The control: with colour the same effect runs on the frame clock.
    let mut colour = immersive(GlyphTier::Unicode);
    step(&mut colour, &scene, 0, W, H);
    colour.start_effect(idle(), EffectKind::Summon, ts(1_000));
    let rows = colour.list_rows(&scene.view());
    assert!(colour.animating(&rows, &scene.derived));
}

#[test]
fn p6_1_a_transition_needs_a_prior_state_of_the_same_card() {
    // D6: Needs you and Done start from a Card present at the previous install in a known state.
    let mut scene = world();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.note_needs_you(&scene.derived, ts(0));
    step(&mut ui, &scene, 0, W, H);
    // Busy → Waiting and Dead → Done: both Cards were present and known.
    scene.set_state(&busy(), CardState::Waiting);
    scene.set_state(&dead(), CardState::Done);
    ui.note_needs_you(&scene.derived, ts(1_000));
    ui.set_clock(ts(1_000));
    assert_eq!(
        ui.effect_of(&busy()).map(|(kind, _)| kind),
        Some(EffectKind::NeedsYou)
    );
    assert_eq!(
        ui.effect_of(&dead()).map(|(kind, _)| kind),
        Some(EffectKind::Done)
    );
    // The same states at the next install: nothing new once the first effects are over.
    ui.note_needs_you(&scene.derived, ts(2_000));
    ui.set_clock(ts(2_000));
    assert_eq!(
        ui.effect_of(&busy()),
        None,
        "an unchanged state is no transition"
    );
    assert_eq!(
        ui.effect_of(&dead()),
        None,
        "an unchanged state is no transition"
    );
    // Unknown is knowledge arriving, not an event: Unknown → Waiting starts nothing.
    scene.set_state(&idle(), CardState::Unknown);
    ui.note_needs_you(&scene.derived, ts(3_000));
    scene.set_state(&idle(), CardState::Waiting);
    ui.note_needs_you(&scene.derived, ts(4_000));
    ui.set_clock(ts(4_000));
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "from Unknown is not a transition"
    );
    // Done → Waiting and Waiting → Done on a present Card are.
    scene.set_state(&dead(), CardState::Waiting);
    ui.note_needs_you(&scene.derived, ts(5_000));
    ui.set_clock(ts(5_000));
    assert_eq!(
        ui.effect_of(&dead()).map(|(kind, _)| kind),
        Some(EffectKind::NeedsYou)
    );
}

#[test]
fn p6_1_backfill_and_reappearance_are_not_transitions() {
    // D6: absence from the previous install is not a prior state. A Card first seen already Waiting
    // or Done (a late Catalog arrival, a backfill) and one that returns after missing an install
    // start nothing; the effect is for a Card the cockpit already knew.
    let mut ui = immersive(GlyphTier::Unicode);
    let first = quiet();
    ui.note_needs_you(&first.derived, ts(0));
    step(&mut ui, &first, 0, W, H);
    let second = world();
    ui.note_needs_you(&second.derived, ts(1_000));
    ui.set_clock(ts(1_000));
    assert_eq!(
        ui.effect_of(&waiting()),
        None,
        "a late arrival already Waiting"
    );
    assert_eq!(ui.effect_of(&done()), None, "a late arrival already Done");
    assert_eq!(ui.effect_of(&idle()), None, "a present Card, unchanged");
    // Removal, then reappearance as Waiting: a first appearance again.
    ui.note_needs_you(&first.derived, ts(2_000));
    ui.note_needs_you(&second.derived, ts(3_000));
    ui.set_clock(ts(3_000));
    assert_eq!(
        ui.effect_of(&waiting()),
        None,
        "a reappearance is not a transition"
    );
    assert_eq!(
        ui.effect_of(&done()),
        None,
        "a reappearance is not a transition"
    );
}

#[test]
fn p6_1_plain_and_off_start_no_effect() {
    let mut scene = world();
    for (mode, animation) in [
        (ThemeMode::Plain, Animation::On),
        (ThemeMode::Plain, Animation::Off),
        (ThemeMode::Immersive, Animation::Off),
    ] {
        let mut ui = ui_of(mode, GlyphTier::Unicode);
        ui.set_animation(animation);
        ui.note_needs_you(&scene.derived, ts(0));
        step(&mut ui, &scene, 0, W, H);
        for kind in KINDS {
            ui.start_effect(idle(), kind, ts(10));
            ui.set_clock(ts(20));
            assert_eq!(
                ui.effect_of(&idle()),
                None,
                "{mode:?} {animation:?} {kind:?}"
            );
        }
        scene.set_state(&idle(), CardState::Waiting);
        ui.note_needs_you(&scene.derived, ts(100));
        ui.set_clock(ts(120));
        assert_eq!(
            ui.effect_of(&idle()),
            None,
            "{mode:?} {animation:?}: no NeedsYou"
        );
        scene.set_state(&idle(), CardState::Idle);
    }
}

// ================================================================================================
// P6.2 — bouts, poses, deadlines
// ================================================================================================

#[test]
fn p6_2_a_bout_starts_after_exactly_sixty_idle_seconds() {
    assert_eq!(IDLE_MILLIS, 60_000);
    let scene = quiet();
    let mut ui = bout_ui();
    let first = step(&mut ui, &scene, 0, W, H);
    assert!(
        text(&first).contains("(o o)"),
        "the sprite rests in its corner:\n{}",
        text(&first)
    );
    assert_eq!(
        ui.next_deadline(),
        Some(ts(60_400)),
        "one deadline, at the bout's first drawn change: its start draws what rest draws (D10)"
    );
    step(&mut ui, &scene, 59_999, W, H);
    assert_eq!(ui.bout_pose(), None, "59.999 s idle is not a minute");
    step(&mut ui, &scene, 60_000, W, H);
    assert_eq!(
        ui.bout_pose(),
        Some(Pose::Rest),
        "a minute idle starts a bout"
    );
    // The wake is at the first drawn change; the bout is the one that began at its due instant.
    step(&mut ui, &scene, 60_400, W, H);
    assert_eq!(ui.bout_pose(), Some(Pose::LookAside));
}

#[test]
fn p6_2_bouts_start_at_least_two_minutes_apart() {
    assert_eq!(BOUT_GAP_MILLIS, 120_000);
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    assert!(ui.bout_pose().is_some());
    step(&mut ui, &scene, 66_000, W, H);
    assert_eq!(ui.bout_pose(), None, "a bout is over after 6 s");
    assert_eq!(
        ui.next_deadline(),
        Some(ts(180_400)),
        "the next start 120 s after the last, woken at its first drawn change"
    );
    step(&mut ui, &scene, 179_999, W, H);
    assert_eq!(ui.bout_pose(), None);
    step(&mut ui, &scene, 180_000, W, H);
    assert!(ui.bout_pose().is_some());
}

#[test]
fn p6_2_a_bout_lasts_six_seconds_its_poses_change_every_400_ms_and_it_blinks_once() {
    assert_eq!(BOUT_MILLIS, 6_000);
    let expected = [
        (0, Some(Pose::Rest)),
        (399, Some(Pose::Rest)),
        (400, Some(Pose::LookAside)),
        (800, Some(Pose::LookAside)),
        (1_200, Some(Pose::Rest)),
        (1_600, Some(Pose::OrbLow)),
        (2_000, Some(Pose::OrbHigh)),
        (2_400, Some(Pose::OrbLow)),
        (2_800, Some(Pose::Rest)),
        (3_199, Some(Pose::Rest)),
        (3_200, Some(Pose::Blink)),
        (3_399, Some(Pose::Blink)),
        (3_400, Some(Pose::Rest)),
        (3_600, Some(Pose::LookAside)),
        (4_000, Some(Pose::Rest)),
        (4_400, Some(Pose::OrbLow)),
        (4_800, Some(Pose::OrbHigh)),
        (5_200, Some(Pose::OrbLow)),
        (5_600, Some(Pose::Rest)),
        (5_999, Some(Pose::Rest)),
        (6_000, None),
    ];
    for (elapsed, pose) in expected {
        assert_eq!(pose_at(elapsed), pose, "pose_at({elapsed})");
    }
    let blinks = (0..6_000)
        .filter(|e| pose_at(*e) == Some(Pose::Blink))
        .count();
    assert_eq!(blinks, 200, "one 200 ms blink");
    // Drawn: the ascii eyes per pose.
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    for (elapsed, eyes) in [
        (0, "(o o)"),
        (400, "( oo)"),
        (3_200, "(- -)"),
        (3_400, "(o o)"),
    ] {
        let buffer = step(&mut ui, &scene, 60_000 + elapsed, W, H);
        assert!(
            text(&buffer).contains(eyes),
            "+{elapsed}: {eyes}\n{}",
            text(&buffer)
        );
        assert_eq!(ui.bout_pose(), pose_at(elapsed));
    }
    // Identical poses draw identical frames: no change, no reason for a frame.
    let mut a = bout_ui();
    let mut b = bout_ui();
    step(&mut a, &scene, 0, W, H);
    step(&mut b, &scene, 0, W, H);
    step(&mut a, &scene, 60_000, W, H);
    step(&mut b, &scene, 60_000, W, H);
    let at_400 = step(&mut a, &scene, 60_400, W, H);
    let at_800 = step(&mut b, &scene, 60_800, W, H);
    assert_eq!(at_400, at_800, "LookAside at 0.4 s and 0.8 s are one frame");
}

#[test]
fn p6_2_speech_is_shown_only_from_0_4_to_5_4_seconds() {
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    for (elapsed, speaking) in [
        (0, false),
        (399, false),
        (400, true),
        (2_000, true),
        (5_399, true),
        (5_400, false),
        (5_999, false),
    ] {
        let buffer = step(&mut ui, &scene, 60_000 + elapsed, W, H);
        assert_eq!(ui.saying().is_some(), speaking, "+{elapsed}");
        assert_eq!(
            text(&buffer).contains("All quiet in the crypt."),
            speaking,
            "+{elapsed}: the bubble\n{}",
            text(&buffer)
        );
    }
}

#[test]
fn p6_2_next_deadline_is_each_change_instant_and_nothing_between() {
    let changes = [
        400, 1_200, 1_600, 2_000, 2_400, 2_800, 3_200, 3_400, 3_600, 4_000, 4_400, 4_800, 5_200,
        5_400, 5_600, 6_000,
    ];
    let mut elapsed = 0;
    for change in changes {
        assert_eq!(next_bout_change(elapsed), Some(change), "after {elapsed}");
        elapsed = change;
    }
    assert_eq!(next_bout_change(6_000), None);
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.set_frame_size(W, H);
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    let rows = ui.list_rows(&scene.view());
    assert!(
        !ui.animating(&rows, &scene.derived),
        "a bout holds no frame clock: its changes are deadlines"
    );
    // The end (6 000) is the table's last entry and not a wake (D10): the bout ends on Rest,
    // unspoken, which is what the sprite draws outside one.
    assert_eq!(
        next_visible_bout_change(5_600, LookClass::Colour, true),
        None,
        "after the last drawn change a bout draws nothing more"
    );
    for change in &changes[..changes.len() - 1] {
        assert_eq!(
            ui.next_deadline(),
            Some(ts(60_000 + change)),
            "the next change"
        );
        step(&mut ui, &scene, 60_000 + change, W, H);
    }
    assert_eq!(
        ui.next_deadline(),
        Some(ts(180_400)),
        "after the last drawn change, the next bout's first"
    );
    step(&mut ui, &scene, 66_000, W, H);
    assert_eq!(ui.bout_pose(), None, "the bout ended where it stood");
}

#[test]
fn p6_2_input_ends_a_bout_and_passes_through() {
    let scene = quiet();
    let view = scene.view();
    let mut ui = bout_ui();
    ui.select(Selection::Card(idle()));
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    step(&mut ui, &scene, 62_000, W, H);
    assert!(ui.bout_pose().is_some() && ui.saying().is_some());
    ui.note_input(ts(62_000));
    let before = ui.selection().cloned();
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    assert_ne!(ui.selection().cloned(), before, "the key acted");
    let buffer = step(&mut ui, &scene, 62_000, W, H);
    assert_eq!(ui.bout_pose(), None, "the bout ended");
    assert!(!text(&buffer).contains("All quiet"), "the bubble is gone");
    assert_eq!(
        ui.next_deadline(),
        Some(ts(180_400)),
        "idle restarts at the input; the gap from the last start still holds"
    );
}

#[test]
fn p6_2_focus_loss_suppresses_and_focus_gain_restarts_the_wait() {
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    ui.focus_changed(PaneFocus::Unfocused, ts(1_000));
    step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(ui.bout_pose(), None, "no bout while unfocused");
    assert_eq!(ui.next_deadline(), None, "nothing waits while unfocused");
    ui.focus_changed(PaneFocus::Focused, ts(100_000));
    step(&mut ui, &scene, 100_000, W, H);
    assert_eq!(ui.next_deadline(), Some(ts(160_400)));
    step(&mut ui, &scene, 159_999, W, H);
    assert_eq!(ui.bout_pose(), None);
    step(&mut ui, &scene, 160_000, W, H);
    assert!(ui.bout_pose().is_some());
    // Focus lost during a bout cancels it.
    ui.focus_changed(PaneFocus::Unfocused, ts(161_000));
    step(&mut ui, &scene, 161_000, W, H);
    assert_eq!(ui.bout_pose(), None);
    assert_eq!(ui.saying(), None);
}

// ================================================================================================
// P6.2 — what it says
// ================================================================================================

/// The saying of each of `count` consecutive bouts, read at each bout's speech start.
fn sayings(scene: &Scene, count: i64) -> Vec<Option<String>> {
    let mut ui = bout_ui();
    step(&mut ui, scene, 0, W, H);
    (0..count)
        .map(|n| {
            let from = 60_000 + n * 120_000;
            step(&mut ui, scene, from, W, H);
            step(&mut ui, scene, from + 400, W, H);
            let words = said(&ui);
            step(&mut ui, scene, from + 6_000, W, H);
            words
        })
        .collect()
}

#[test]
fn p6_2_the_sayings_rotate_in_order_without_an_adjacent_repeat() {
    let spoken = sayings(&world(), 6);
    assert_eq!(
        spoken,
        vec![
            Some("“answer me” awaits your permission.".to_owned()),
            Some("1 finished turn waits to be read.".to_owned()),
            Some("1 at work. I'll keep watch.".to_owned()),
            Some("Rest your eyes. I'll keep an eye on them.".to_owned()),
            Some("Lost a key? Press ? and I'll remind you.".to_owned()),
            Some("“answer me” awaits your permission.".to_owned()),
        ]
    );
    assert!(spoken.windows(2).all(|pair| pair[0] != pair[1]));
    // Several Waiting, several Done; a Waiting with no cause is no invented one.
    let mut scene = world();
    scene.set_state(&idle(), CardState::Waiting);
    scene.set_state(&busy(), CardState::Done);
    let spoken = sayings(&scene, 2);
    assert_eq!(spoken[0].as_deref(), Some("2 of yours await you."));
    assert_eq!(
        spoken[1].as_deref(),
        Some("2 finished turns wait to be read.")
    );
    let mut scene = quiet();
    scene.set_state(&idle(), CardState::Waiting);
    let spoken = sayings(&scene, 1);
    assert_eq!(
        spoken[0].as_deref(),
        Some("Rest your eyes. I'll keep an eye on them."),
        "one Waiting without a cause: no `awaits your …`, no count, and not all quiet"
    );
}

#[test]
fn p6_2_a_saying_that_stops_being_true_is_removed_not_replaced() {
    let mut scene = world();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    step(&mut ui, &scene, 60_400, W, H);
    assert_eq!(
        said(&ui).as_deref(),
        Some("“answer me” awaits your permission.")
    );
    scene.set_state(&waiting(), CardState::Idle);
    let buffer = step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(ui.saying(), None, "removed at once");
    assert!(!text(&buffer).contains("awaits"), "{}", text(&buffer));
    step(&mut ui, &scene, 63_000, W, H);
    assert_eq!(
        ui.saying(),
        None,
        "and not replaced for the rest of the bout"
    );
    assert!(
        ui.bout_pose().is_some(),
        "the sprite still finishes its bout"
    );
}

#[test]
fn p6_2_a_saying_whose_words_changed_is_removed_though_its_kind_is_still_eligible() {
    // A saying no longer eligible, or whose words changed, is silenced. The
    // same variant with other words must not keep telling the old ones as current.
    let party = |idle_nanos: u64| {
        let mut scene = quiet();
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(vec![
                (idle(), cost_facts(Fact::Exact(Usd::from_nanos(idle_nanos)))),
                (dead(), cost_facts(Fact::Exact(Usd::from_nanos(30_000_000)))),
            ])),
            ..CockpitFacts::EMPTY
        };
        scene
    };
    // The party's sum moves while its membership does not.
    let first = party(1_200_000_000);
    let moved = party(2_200_000_000);
    assert_eq!(
        sayings(&moved, 1)[0].as_deref(),
        Some("Your party has spent $2.23."),
        "the control: the moved world would say its own sum"
    );
    let mut ui = bout_ui();
    step(&mut ui, &first, 0, W, H);
    step(&mut ui, &first, 60_000, W, H);
    step(&mut ui, &first, 60_400, W, H);
    assert_eq!(said(&ui).as_deref(), Some("Your party has spent $1.23."));
    let buffer = step(&mut ui, &moved, 61_000, W, H);
    assert_eq!(ui.saying(), None, "the old sum is not told as current");
    let drawn = text(&buffer);
    assert!(
        !drawn.contains("$1.23") && !drawn.contains("$2.23"),
        "neither sum is painted:\n{drawn}"
    );
    step(&mut ui, &moved, 63_000, W, H);
    assert_eq!(ui.saying(), None, "and nothing replaces it in this bout");
    assert!(ui.bout_pose().is_some(), "the sprite finishes its bout");
    // A Waiting Card's cause changes while it stays the one Waiting Card.
    let mut scene = world();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    step(&mut ui, &scene, 60_400, W, H);
    let permission = "“answer me” awaits your permission.";
    assert_eq!(said(&ui).as_deref(), Some(permission));
    for each in &mut scene.derived.cards {
        if each.id == waiting() {
            each.cause = Some(Cause::Approval);
        }
    }
    let other = sayings(&scene, 1)[0].clone().unwrap();
    assert!(
        other.starts_with("“answer me” awaits your ") && other != permission,
        "the control: the changed cause is another sentence of the same kind: {other}"
    );
    let buffer = step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(ui.saying(), None, "the old cause is not told as current");
    assert!(!text(&buffer).contains("awaits"), "{}", text(&buffer));
    step(&mut ui, &scene, 63_000, W, H);
    assert_eq!(ui.saying(), None, "and nothing replaces it in this bout");
}

#[test]
fn p6_2_the_party_spend_is_said_only_when_every_member_is_known() {
    let usd = |nanos: u64| Usd::from_nanos(nanos);
    let party = |idle_cost: Fact<Usd>, dead_cost: Option<Fact<Usd>>| -> Scene {
        let mut scene = quiet();
        let mut readings = vec![(idle(), cost_facts(idle_cost))];
        if let Some(cost) = dead_cost {
            readings.push((dead(), cost_facts(cost)));
        }
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(readings)),
            ..CockpitFacts::EMPTY
        };
        scene
    };
    let first = |scene: &Scene| sayings(scene, 1).remove(0);
    let spend = |words: &str| Some(format!("Your party has spent {words}."));
    assert_eq!(
        first(&party(
            Fact::Exact(usd(1_200_000_000)),
            Some(Fact::Exact(usd(30_000_000)))
        )),
        spend("$1.23")
    );
    assert_eq!(
        first(&party(
            Fact::Exact(usd(1_200_000_000)),
            Some(Fact::Estimated(usd(30_000_000)))
        )),
        spend("~$1.23"),
        "an estimated member marks the sum"
    );
    assert_eq!(
        first(&party(
            Fact::Exact(usd(4_000_000)),
            Some(Fact::Exact(usd(0)))
        )),
        spend("<$0.01"),
        "a positive amount below a cent"
    );
    let quiet_line = Some("All quiet in the crypt.".to_owned());
    for (label, dead_cost) in [
        ("undemanded member", None),
        (
            "unknown member",
            Some(Fact::Unknown(
                agentlemancer_core::ledger::Reason::NotRecorded,
            )),
        ),
        ("pending member", Some(Fact::Pending)),
        ("stale member", Some(Fact::Stale)),
        ("partial member", Some(Fact::Partial(usd(5)))),
    ] {
        assert_eq!(
            first(&party(Fact::Exact(usd(1_000_000_000)), dead_cost)),
            quiet_line,
            "{label}: no sum of the known part"
        );
    }
    // A member whose entry is stale (a heard change) is not current.
    let mut scene = party(Fact::Exact(usd(1)), Some(Fact::Exact(usd(1))));
    let mut book: LedgerBook = scene.cockpit.ledger.clone().unwrap();
    book.dirty(&dead(), at(2_000), LaneEpoch::new(1));
    scene.cockpit.ledger = Some(book);
    assert_eq!(first(&scene), quiet_line, "a stale entry");
    // An empty party says nothing of money.
    let empty = Scene::new(Vec::new());
    assert!(
        sayings(&empty, 2)
            .iter()
            .all(|words| !words.as_deref().unwrap_or("").contains("spent")),
        "an empty party is never $0.00"
    );
}

#[test]
fn p6_2_the_party_counts_each_card_once_whatever_is_drawn() {
    // Busy (two rows: its WORKING copy and its agent row) at $1.00, Dead at $0.23.
    let make = |folded: &[&str]| {
        let mut scene = Scene::new(vec![
            (card(busy(), CardState::Busy, "working hard"), false),
            (card(dead(), CardState::Dead, "old spike"), true),
        ]);
        with_tracking(&mut scene, folded);
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(vec![
                (
                    busy(),
                    cost_facts(Fact::Exact(Usd::from_nanos(1_000_000_000))),
                ),
                (
                    dead(),
                    cost_facts(Fact::Exact(Usd::from_nanos(230_000_000))),
                ),
            ])),
            ..CockpitFacts::EMPTY
        };
        scene
    };
    for folded in [&[][..], &[FEAT][..], &[PROJ][..]] {
        let spoken = sayings(&make(folded), 2);
        assert_eq!(
            spoken[0].as_deref(),
            Some("1 at work. I'll keep watch."),
            "{folded:?}"
        );
        assert_eq!(
            spoken[1].as_deref(),
            Some("Your party has spent $1.23."),
            "{folded:?}: each Card once, drawn or not"
        );
    }
    // Invalidation removes the sentence while it is said.
    let mut scene = make(&[]);
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    for from in [60_000, 180_000] {
        step(&mut ui, &scene, from, W, H);
        step(&mut ui, &scene, from + 400, W, H);
        if from == 60_000 {
            step(&mut ui, &scene, from + 6_000, W, H);
        }
    }
    assert_eq!(said(&ui).as_deref(), Some("Your party has spent $1.23."));
    let mut book = scene.cockpit.ledger.clone().unwrap();
    book.dirty(&dead(), at(9_000), LaneEpoch::new(1));
    scene.cockpit.ledger = Some(book);
    step(&mut ui, &scene, 181_000, W, H);
    assert_eq!(
        ui.saying(),
        None,
        "a member's cost no longer current: the sentence goes"
    );
    // A new tracked Card whose cost is not read yet makes the party incomplete.
    let mut scene = make(&[]);
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    for from in [60_000, 180_000] {
        step(&mut ui, &scene, from, W, H);
        step(&mut ui, &scene, from + 400, W, H);
        if from == 60_000 {
            step(&mut ui, &scene, from + 6_000, W, H);
        }
    }
    assert_eq!(said(&ui).as_deref(), Some("Your party has spent $1.23."));
    scene
        .derived
        .cards
        .push(card(idle(), CardState::Idle, "newcomer"));
    step(&mut ui, &scene, 181_000, W, H);
    assert_eq!(
        ui.saying(),
        None,
        "a new member without a known cost: the sentence goes"
    );
}

#[test]
fn p6_2_the_bubble_is_left_out_where_it_does_not_fit_and_the_sprite_never_covers_a_row() {
    // 28 columns: the sprite fits (16), the bubble (12) does not.
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Ascii);
    step(&mut ui, &scene, 0, 28, H);
    step(&mut ui, &scene, 60_000, 28, H);
    let buffer = step(&mut ui, &scene, 60_400, 28, H);
    let drawn = text(&buffer);
    assert!(
        drawn.contains("( oo)"),
        "the sprite alone, in its pose 400 ms into the bout:\n{drawn}"
    );
    assert!(
        !drawn.contains("All quiet"),
        "no bubble that does not fit:\n{drawn}"
    );
    // A list that fills the column: no room, no sprite, no bout, no deadline.
    let many: Vec<(Card, bool)> = (0..30)
        .map(|n| {
            (
                card(
                    id(HarnessKind::ClaudeCode, &format!("s{n:02}")),
                    CardState::Idle,
                    "row",
                ),
                true,
            )
        })
        .collect();
    let scene = Scene::new(many);
    let mut ui = immersive(GlyphTier::Ascii);
    let buffer = step(&mut ui, &scene, 0, W, H);
    assert!(
        !text(&buffer).contains("(o o)"),
        "never over a row:\n{}",
        text(&buffer)
    );
    assert_eq!(ui.next_deadline(), None, "no room, nothing to wait for");
    step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(ui.bout_pose(), None);
    // The sprite has no hit zone: a click on its cells selects nothing new.
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Ascii);
    ui.select(Selection::Card(idle()));
    step(&mut ui, &scene, 0, W, H);
    let before = ui.selection().cloned();
    let click = agentlemancer_ui::MouseEvent {
        kind: agentlemancer_ui::MouseEventKind::Down(agentlemancer_ui::MouseButton::Left),
        column: 3,
        row: H - 4,
        modifiers: KeyModifiers::NONE,
    };
    let _ = agentlemancer_ui::handle_mouse(click, &mut ui, &scene.view(), W, H);
    assert_eq!(
        ui.selection().cloned(),
        before,
        "a click on the sprite is a click on nothing"
    );
}

/// The rows between the list's last row and its bottom edge, measured from the layout's own
/// placed rows — never from the mascot's room rule it checks.
fn free_rows_under_the_list(scene: &Scene, ui: &UiState, width: u16, height: u16) -> u16 {
    let list = frame_at(&scene.view(), ui, width, height).list;
    assert!(list.more.is_none() && !list.empty);
    let rows_end = list
        .placed
        .iter()
        .map(|placed| placed.y + placed.lines)
        .fold(list.rows_area.y, u16::max);
    list.area.bottom().saturating_sub(rows_end)
}

#[test]
fn p6_2_the_sprite_needs_its_seven_rows_and_one_clear_row_above_them() {
    // The sprite is never over a row and keeps one clear line above it: 8 free rows draw it,
    // 7 free rows draw nothing and start no bout.
    let scene = quiet();
    let height_with = |free: u16| -> u16 {
        let ui = immersive(GlyphTier::Ascii);
        (10..=H)
            .find(|height| free_rows_under_the_list(&scene, &ui, W, *height) == free)
            .unwrap()
    };
    let sprite = |buffer: &Buffer| {
        let drawn = text(buffer);
        ["(o o)", "( oo)", "(- -)"]
            .iter()
            .any(|pose| drawn.contains(pose))
    };
    let seven = height_with(7);
    let mut ui = immersive(GlyphTier::Ascii);
    let rest = step(&mut ui, &scene, 0, W, seven);
    assert!(!sprite(&rest), "7 free rows:\n{}", text(&rest));
    step(&mut ui, &scene, 60_000, W, seven);
    let bout = step(&mut ui, &scene, 60_400, W, seven);
    assert!(!sprite(&bout), "no sprite in a bout either");
    assert_eq!(ui.bout_pose(), None, "no room, no bout");
    let eight = height_with(8);
    let mut ui = immersive(GlyphTier::Ascii);
    let rest = step(&mut ui, &scene, 0, W, eight);
    assert!(sprite(&rest), "8 free rows:\n{}", text(&rest));
    let list = frame_at(&scene.view(), &ui, W, eight).list;
    let clear = list.area.bottom() - 8;
    for x in list.area.x..list.area.right() {
        assert_eq!(
            rest.cell((x, clear)).unwrap().symbol(),
            " ",
            "the row above the sprite stays clear (column {x})"
        );
    }
    step(&mut ui, &scene, 60_000, W, eight);
    step(&mut ui, &scene, 60_400, W, eight);
    assert!(ui.bout_pose().is_some());
}

#[test]
fn p6_2_the_sprite_keeps_the_toys_one_column_inset() {
    // The box is the list's bottom-left corner, one column in.
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    let buffer = step(&mut ui, &scene, 0, W, H);
    let list = frame_at(&scene.view(), &ui, W, H).list;
    let rows = list.area.bottom() - 7..list.area.bottom();
    let painted: Vec<u16> = rows
        .clone()
        .flat_map(|y| (list.area.x..list.area.right()).map(move |x| (x, y)))
        .filter(|cell| matches!(buffer.cell(*cell).unwrap().symbol(), "▀" | "▄" | "█"))
        .map(|(x, _)| x)
        .collect();
    assert!(
        !painted.is_empty(),
        "the sprite is drawn:\n{}",
        text(&buffer)
    );
    assert_eq!(painted.iter().copied().min(), Some(list.area.x + 1));
    for y in rows {
        assert_eq!(
            buffer.cell((list.area.x, y)).unwrap().symbol(),
            " ",
            "the list's first column stays clear (line {y})"
        );
    }
    let mut ascii = immersive(GlyphTier::Ascii);
    let buffer = step(&mut ascii, &scene, 0, W, H);
    let eyes = (list.area.bottom() - 7..list.area.bottom())
        .find_map(|y| line(&buffer, y).find("(o o)"))
        .unwrap();
    assert_eq!(
        eyes,
        usize::from(list.area.x) + 3,
        "the ascii sprite's face is two columns into a box one column in"
    );
}

#[test]
fn i37_under_no_color_the_sprite_keeps_its_face_and_eyes() {
    // Ruling I37: NO_COLOR drops every colour, so a pixel is drawn or not. The face (`k`) is left
    // out — a hole in the hood — and the eyes and the smile are drawn inside it. The sprite's third
    // line holds pixel rows 4 (`...hkekkekh.b.`) and 5 (`...hkkwwkkh.b.`), one column in.
    let scene = quiet();
    let face = |monochrome: bool| {
        let mut ui = immersive(GlyphTier::Unicode);
        ui.set_monochrome(monochrome);
        let buffer = step(&mut ui, &scene, 0, W, H);
        let list = frame_at(&scene.view(), &ui, W, H).list;
        let (x, y) = (list.area.x + 1, list.area.bottom() - 7 + 2);
        (4..=9)
            .map(|column| buffer.cell((x + column, y)).unwrap().symbol().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        face(true),
        [" ", "▀", "▄", "▄", "▀", " "],
        "under NO_COLOR: the face's corners blank, the eyes above, the smile below"
    );
    let coloured = face(false);
    assert!(
        coloured.iter().all(|cell| cell != " "),
        "in colour the face is painted whole (its dark pixels are a colour): {coloured:?}"
    );
}

#[test]
fn p6_2_the_bubble_is_beside_the_head_and_inside_the_lists_corner() {
    // The bubble's top rule is on the sprite's top row, its bottom rule stays in
    // the list, and nothing of it reaches the footer.
    for width in [29_u16, 40, W] {
        let scene = quiet();
        let mut reference = immersive(GlyphTier::Unicode);
        let rest = step(&mut reference, &scene, 0, width, H);
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, width, H);
        step(&mut ui, &scene, 60_000, width, H);
        let buffer = step(&mut ui, &scene, 61_000, width, H);
        assert_eq!(said(&ui).as_deref(), Some("All quiet in the crypt."));
        let list = frame_at(&scene.view(), &ui, width, H).list;
        let (bottom, bubble_x) = (list.area.bottom(), list.area.x + 1 + 15);
        let rule = list.area.width.saturating_sub(17).min(30);
        let rules: Vec<u16> = (bottom - 8..bottom + 3)
            .filter(|y| {
                (bubble_x..bubble_x + rule).all(|x| {
                    buffer
                        .cell((x, *y))
                        .is_some_and(|cell| cell.symbol() == "─")
                })
            })
            .collect();
        assert_eq!(rules.len(), 2, "{width}: top and bottom rules: {rules:?}");
        assert_eq!(rules[0], bottom - 7, "{width}: beside the sprite's head");
        assert!(rules[1] < bottom, "{width}: inside the list's corner");
        assert!(
            line(&buffer, rules[0] + 1).contains("All"),
            "{width}: words between the rules"
        );
        for y in bottom..H {
            for x in 0..width {
                assert_eq!(
                    buffer.cell((x, y)),
                    rest.cell((x, y)),
                    "{width}: the footer is the bubble-free one at ({x}, {y})"
                );
            }
        }
    }
}

// ================================================================================================
// P6.2 — tips
// ================================================================================================

#[test]
fn p6_2_tips_rotate_every_15_seconds_and_input_resets_the_wait() {
    let scene = world();
    let feat = ChamberId::new(PathBuf::from(FEAT));
    let tip = |ui: &UiState| footer_lines(&scene.view(), ui, 92).get(1).cloned();
    let fold = Some("✦ tip: Space folds this row".to_owned());
    let info = Some("✦ tip: I shows all facts".to_owned());
    let mut ui = immersive(GlyphTier::Unicode);
    ui.select(Selection::Chamber(feat.clone()));
    step(&mut ui, &scene, 0, 92, H);
    assert_eq!(tip(&ui), fold, "the first eligible tip first");
    assert_eq!(ui.next_deadline(), Some(ts(15_000)));
    step(&mut ui, &scene, 14_999, 92, H);
    assert_eq!(tip(&ui), fold);
    step(&mut ui, &scene, 15_000, 92, H);
    assert_eq!(tip(&ui), info, "turned after 15 s");
    ui.note_input(ts(20_000));
    step(&mut ui, &scene, 20_000, 92, H);
    assert_eq!(
        ui.next_deadline(),
        Some(ts(35_000)),
        "input resets the wait"
    );
    step(&mut ui, &scene, 34_999, 92, H);
    assert_eq!(tip(&ui), info);
    step(&mut ui, &scene, 35_000, 92, H);
    assert_eq!(tip(&ui), fold);
    // Off: the first eligible tip, frozen, and no deadline for it.
    let mut ui = immersive(GlyphTier::Unicode);
    ui.set_animation(Animation::Off);
    ui.select(Selection::Chamber(feat));
    for ms in [0, 15_000, 30_000, 100_000] {
        step(&mut ui, &scene, ms, 92, H);
        assert_eq!(tip(&ui), fold, "{ms}");
        assert_eq!(ui.next_deadline(), None, "{ms}");
    }
}

#[test]
fn p6_2_off_draws_the_sprite_still_and_waits_on_no_deadline() {
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Ascii);
    ui.set_animation(Animation::Off);
    for ms in [0, 60_000, 60_400, 200_000] {
        let buffer = step(&mut ui, &scene, ms, W, H);
        assert!(text(&buffer).contains("(o o)"), "{ms}: the still sprite");
        assert_eq!(ui.bout_pose(), None, "{ms}");
        assert_eq!(ui.saying(), None, "{ms}");
        assert_eq!(ui.next_deadline(), None, "{ms}");
        let rows = ui.list_rows(&scene.view());
        assert!(!ui.animating(&rows, &scene.derived), "{ms}");
    }
    // Plain: no sprite at all, no deadline.
    let mut ui = ui_of(ThemeMode::Plain, GlyphTier::Ascii);
    for ms in [0, 60_000, 60_400] {
        let buffer = step(&mut ui, &scene, ms, W, H);
        assert!(
            !text(&buffer).contains("(o o)"),
            "{ms}: plain has no mascot"
        );
        assert_eq!(ui.next_deadline(), None, "{ms}");
    }
}

#[test]
fn p6_2_an_overlay_cancels_the_bout_and_restarts_idle() {
    let scene = quiet();
    let view = scene.view();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    assert!(ui.bout_pose().is_some());
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    step(&mut ui, &scene, 60_500, W, H);
    assert_eq!(ui.bout_pose(), None, "an overlay cancels the bout");
    assert_eq!(ui.next_deadline(), None, "nothing waits under an overlay");
    let _ = handle_key(
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(ui.bout_pose(), None, "not replayed");
    // Idle restarted at the cancellation; the gap still counts from the last start.
    assert_eq!(ui.next_deadline(), Some(ts(180_400)));
    let _: Timestamp = ts(0);
    let _: LedgerFacts = LedgerFacts::pending();
}

#[test]
fn p6_2_ascii_deadlines_skip_poses_that_draw_alike() {
    // D4: in ascii the orb has no half step, so OrbLow draws as Rest: an instant at which nothing
    // drawn changes is not a deadline.
    let ascii = LookClass::of(true, false);
    assert_eq!(ascii.variant(Pose::Rest), ascii.variant(Pose::OrbLow));
    assert_ne!(ascii.variant(Pose::OrbLow), ascii.variant(Pose::OrbHigh));
    assert_ne!(ascii.variant(Pose::Rest), ascii.variant(Pose::LookAside));
    assert_ne!(ascii.variant(Pose::Rest), ascii.variant(Pose::Blink));
    assert_eq!(
        LookClass::of(true, true),
        LookClass::Ascii,
        "ascii draws shapes: colour is moot"
    );
    let poses = [
        Pose::Rest,
        Pose::LookAside,
        Pose::OrbLow,
        Pose::OrbHigh,
        Pose::Blink,
    ];
    let colour = LookClass::of(false, false);
    let distinct: BTreeSet<u8> = poses.iter().map(|pose| colour.variant(*pose)).collect();
    assert_eq!(
        distinct.len(),
        5,
        "half blocks draw all five poses differently"
    );
    let flat = LookClass::of(false, true);
    assert!(
        poses
            .iter()
            .all(|pose| flat.variant(*pose) == flat.variant(Pose::Rest)),
        "under NO_COLOR the half-block poses draw alike"
    );
    let walk = |class: LookClass| {
        let (mut at, mut out) = (0, Vec::new());
        while let Some(next) = next_visible_bout_change(at, class, true) {
            out.push(next);
            at = next;
        }
        out
    };
    assert_eq!(
        walk(LookClass::Ascii),
        vec![
            400, 1_200, 2_000, 2_400, 3_200, 3_400, 3_600, 4_000, 4_800, 5_200, 5_400
        ]
    );
    assert_eq!(walk(LookClass::Flat), vec![400, 5_400]);
    assert_eq!(
        next_visible_bout_change(0, LookClass::Flat, false),
        None,
        "no bubble and a sprite that never changes: nothing in the bout is drawn"
    );
    let mut table = Vec::new();
    let mut at = 0;
    while let Some(next) = next_bout_change(at) {
        table.push(next);
        at = next;
    }
    assert_eq!(
        table.pop(),
        Some(6_000),
        "the raw table ends at the bout's end"
    );
    assert_eq!(
        walk(LookClass::Colour),
        table,
        "the colour class is the whole table but its end"
    );
    // Through the UI: ascii's deadlines are the visible ones, and the skipped instants draw alike.
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    for change in walk(LookClass::Ascii) {
        assert_eq!(
            ui.next_deadline(),
            Some(ts(60_000 + change)),
            "the next visible change"
        );
        step(&mut ui, &scene, 60_000 + change, W, H);
    }
    assert_eq!(ui.next_deadline(), Some(ts(180_400)));
    let mut a = bout_ui();
    step(&mut a, &scene, 0, W, H);
    step(&mut a, &scene, 60_000, W, H);
    let rest = step(&mut a, &scene, 61_200, W, H);
    let orb_low = step(&mut a, &scene, 61_600, W, H);
    let orb_high = step(&mut a, &scene, 62_000, W, H);
    assert_eq!(rest, orb_low, "Rest and OrbLow are one frame in ascii");
    assert_ne!(orb_low, orb_high, "the bold orb is a change");
    // Where the bubble does not fit (28 columns) its edges are not deadlines either.
    let mut narrow = immersive(GlyphTier::Ascii);
    step(&mut narrow, &scene, 0, 28, H);
    step(&mut narrow, &scene, 60_000, 28, H);
    let mut seen = Vec::new();
    while let Some(at) = narrow.next_deadline().filter(|at| *at < ts(180_000)) {
        let at_ms = at.as_millis() - ts(0).as_millis();
        seen.push(at_ms - 60_000);
        step(&mut narrow, &scene, at_ms, 28, H);
    }
    assert_eq!(
        seen,
        vec![
            400, 1_200, 2_000, 2_400, 3_200, 3_400, 3_600, 4_000, 4_800, 5_200
        ],
        "no speech edge (5 400) where the bubble cannot be drawn, and no end"
    );
}

#[test]
fn p6_2_no_color_bout_wakes_only_for_the_bubble() {
    // D4, D10: half-block poses differ by colour only; under NO_COLOR the sprite never changes, so
    // only the bubble's two edges wake — the first of them *before* any bubble has been drawn (the
    // wake that draws it), and not the bout's end (the sprite is Rest and the bubble gone by then).
    let scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.set_monochrome(true);
    ui.set_frame_size(W, H);
    step(&mut ui, &scene, 0, W, H);
    assert_eq!(
        ui.next_deadline(),
        Some(ts(60_400)),
        "the bubble's first edge is scheduled before any bubble was drawn"
    );
    step(&mut ui, &scene, 60_000, W, H);
    for change in [400, 5_400] {
        assert_eq!(ui.next_deadline(), Some(ts(60_000 + change)), "+{change}");
        step(&mut ui, &scene, 60_000 + change, W, H);
    }
    assert_eq!(ui.next_deadline(), Some(ts(180_400)));
    // Where no bubble can be drawn either, nothing in a bout is drawn, so nothing wakes at all.
    let mut narrow = immersive(GlyphTier::Unicode);
    narrow.set_monochrome(true);
    narrow.set_frame_size(28, H);
    step(&mut narrow, &scene, 0, 28, H);
    assert_eq!(narrow.next_deadline(), None);
    step(&mut narrow, &scene, 60_000, 28, H);
    assert_eq!(narrow.next_deadline(), None);
}

#[test]
fn p6_2_a_single_tip_schedules_no_deadline() {
    // D4: one tip turning draws the same words, so nothing waits for it; two tips turn on a deadline.
    let scene = world();
    let mut one = immersive(GlyphTier::Unicode);
    one.select(Selection::Card(idle()));
    step(&mut one, &scene, 0, 92, H);
    assert_eq!(
        footer_lines(&scene.view(), &one, 92)
            .get(1)
            .map(String::as_str),
        Some("✦ tip: I shows all facts"),
        "the control: exactly one tip is eligible"
    );
    assert_ne!(one.next_deadline(), Some(ts(15_000)), "no turn to wait for");
    let mut two = immersive(GlyphTier::Unicode);
    two.select(Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))));
    step(&mut two, &scene, 0, 92, H);
    assert_eq!(
        two.next_deadline(),
        Some(ts(15_000)),
        "two tips turn on a deadline"
    );
}

#[test]
fn p6_2_a_bout_belongs_to_its_due_instant_and_a_pass_too_late_starts_none() {
    // D10: nothing drawn changes at a bout's start, so the wake is the first drawn change (400 ms in)
    // and the bout is the one that began at its due instant; a pass after the bout would already
    // have ended starts none and holds the gap from itself.
    let scene = quiet();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    assert_eq!(ui.next_deadline(), Some(ts(60_400)));
    let at_wake = step(&mut ui, &scene, 60_400, W, H);
    assert_eq!(
        ui.bout_pose(),
        Some(Pose::LookAside),
        "elapsed 400 from the due instant, not 0 from the wake"
    );
    assert!(text(&at_wake).contains("( oo)"));
    assert_eq!(said(&ui).as_deref(), Some("All quiet in the crypt."));
    let mut late = bout_ui();
    step(&mut late, &scene, 0, W, H);
    step(&mut late, &scene, 70_000, W, H);
    assert_eq!(late.bout_pose(), None, "a bout 10 s late is no bout");
    assert_eq!(
        late.next_deadline(),
        Some(ts(190_400)),
        "two minutes from the pass, woken at the next bout's first drawn change"
    );
}

#[test]
fn p6_1_under_no_color_the_shimmer_and_the_entry_sweep_hold_no_frame_clock() {
    // D10: both change a foreground colour and nothing else, and NO_COLOR draws none; a frame for
    // them shows nothing. A turning Busy glyph is a glyph, and NO_COLOR does not stop it.
    let waiting_only = Scene::new(vec![
        (
            Card {
                cause: Some(Cause::Permission),
                ..card(waiting(), CardState::Waiting, "answer me")
            },
            false,
        ),
        (card(idle(), CardState::Idle, "tidy up"), true),
    ]);
    for (monochrome, moves) in [(false, true), (true, false)] {
        let mut ui = immersive(GlyphTier::Unicode);
        ui.set_monochrome(monochrome);
        step(&mut ui, &waiting_only, 0, W, H);
        let rows = ui.list_rows(&waiting_only.view());
        assert_eq!(
            ui.animating(&rows, &waiting_only.derived),
            moves,
            "the NEEDS YOU shimmer, monochrome={monochrome}"
        );
    }
    // The entry sweep: a Card that enters Needs you is sweeping (the control) and still holds no clock.
    for (monochrome, moves) in [(false, true), (true, false)] {
        let mut scene = quiet();
        let mut ui = immersive(GlyphTier::Unicode);
        ui.set_monochrome(monochrome);
        ui.note_needs_you(&scene.derived, ts(0));
        step(&mut ui, &scene, 0, W, H);
        scene.set_state(&idle(), CardState::Waiting);
        ui.note_needs_you(&scene.derived, ts(1_000));
        step(&mut ui, &scene, 1_000, W, H);
        assert!(
            ui.sweep_frame(&idle()).is_some(),
            "the control: the entry sweep runs"
        );
        let rows = ui.list_rows(&scene.view());
        assert_eq!(
            ui.animating(&rows, &scene.derived),
            moves,
            "the entry sweep, monochrome={monochrome}"
        );
    }
    // A Busy glyph (a glyph, not a colour) turns the same with and without colour.
    let busy_only = Scene::new(vec![(card(busy(), CardState::Busy, "working hard"), false)]);
    let turns = |monochrome: bool| {
        let mut ui = immersive(GlyphTier::Unicode);
        ui.set_monochrome(monochrome);
        step(&mut ui, &busy_only, 0, W, H);
        let rows = ui.list_rows(&busy_only.view());
        ui.animating(&rows, &busy_only.derived)
    };
    assert_eq!(turns(true), turns(false), "NO_COLOR does not stop a glyph");
}

#[test]
fn p6_1_under_no_color_a_departure_still_ends_on_a_deadline() {
    // D10: the departing `▁` is a glyph, so its removal is drawn and the end is a wake (an effect with
    // no departure has none: the test above).
    let mut scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    ui.set_monochrome(true);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(dead(), EffectKind::Bury, ts(100));
    scene.derived.cards.retain(|found| found.id != dead());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != dead());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != dead());
        }
    }
    let drawn = step(&mut ui, &scene, 100, W, H);
    assert!(text(&drawn).contains('▁'), "the departure is painted");
    let rows = ui.list_rows(&scene.view());
    assert!(!ui.animating(&rows, &scene.derived), "no frame clock");
    assert_eq!(
        ui.next_deadline(),
        Some(ts(800)),
        "the glyph's removal at the effect's end"
    );
    let gone = step(&mut ui, &scene, 800, W, H);
    assert!(!text(&gone).contains('▁'));
}

fn tracking_of(tracked: &[CardId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: tracked.iter().cloned().collect(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: vec![agentlemancer_core::domain::CryptId::new(PathBuf::from(
            PROJ,
        ))],
        collapsed: BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    })
}

#[test]
fn p6_2_the_party_is_every_tracked_card_including_those_the_list_does_not_draw() {
    // D12: `Derived.cards` is what the list draws; a tracked Dead Card of a hidden project or a
    // glob-hidden worktree is in `tracking.tracked()` and in none of its Cards
    // (`agentlemancer-core/tests/crypts_and_chambers.rs`, `a_hidden_dead_card_leaves_derived_cards_but_stays_tracked`).
    // The two suppressions leave the same trace in what the UI is handed, so one world stands for
    // both: the hidden Card tracked, not drawn.
    let usd = |nanos: u64| Usd::from_nanos(nanos);
    let hidden = id(HarnessKind::ClaudeCode, "hidden-dead");
    let world_with = |hidden_cost: Option<Fact<Usd>>| -> Scene {
        let mut scene = Scene::new(vec![(card(idle(), CardState::Idle, "tidy up"), true)]);
        scene.tracking = tracking_of(&[idle(), hidden.clone()]);
        let mut readings = vec![(idle(), cost_facts(Fact::Exact(usd(1_000_000_000))))];
        if let Some(cost) = hidden_cost {
            readings.push((hidden.clone(), cost_facts(cost)));
        }
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(readings)),
            ..CockpitFacts::EMPTY
        };
        scene
    };
    let first = |scene: &Scene| sayings(scene, 1).remove(0);
    let spend = |words: &str| Some(format!("Your party has spent {words}."));
    assert_eq!(
        first(&world_with(Some(Fact::Exact(usd(230_000_000))))),
        spend("$1.23"),
        "a known hidden cost is counted"
    );
    assert_eq!(
        first(&world_with(Some(Fact::Estimated(usd(230_000_000))))),
        spend("~$1.23"),
        "an estimated hidden member marks the sum"
    );
    let quiet_line = Some("All quiet in the crypt.".to_owned());
    for (label, cost) in [
        (
            "undemanded hidden member (no reading was ever asked for)",
            None,
        ),
        ("pending hidden member", Some(Fact::Pending)),
        ("stale hidden member", Some(Fact::Stale)),
        (
            "unknown hidden member",
            Some(Fact::Unknown(
                agentlemancer_core::ledger::Reason::NotRecorded,
            )),
        ),
    ] {
        assert_eq!(
            first(&world_with(cost)),
            quiet_line,
            "{label}: the party is incomplete, so no total — and no hidden read is asked for"
        );
    }
    // Membership changes while the sentence is on screen: a Card becomes tracked that no list draws.
    let mut scene = world_with(Some(Fact::Exact(usd(230_000_000))));
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    step(&mut ui, &scene, 60_400, W, H);
    assert_eq!(said(&ui).as_deref(), Some("Your party has spent $1.23."));
    let newcomer = id(HarnessKind::Omp, "tracked-elsewhere");
    scene.tracking = tracking_of(&[idle(), hidden.clone(), newcomer]);
    step(&mut ui, &scene, 61_000, W, H);
    assert_eq!(
        ui.saying(),
        None,
        "a tracked member without a known cost ends the sentence, drawn or not"
    );
}

#[test]
fn p6_2_creation_removal_and_sweep_progress_rank_as_progress_above_armed_guidance_and_a_flash() {
    // D8 (`ADR-0054`'s order: notices/errors, removal/creation/sweep progress, armed guidance,
    // flash, ordinary keys, tips): `UiState::report_progress` is what the shell calls for the
    // outcome of a creation or a removal; it ranks as Progress whatever the producer, beside an
    // ordinary flash.
    let mut scene = world();
    scene.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Action,
        summary: "tick trace unavailable".to_owned(),
        detail: String::new(),
    });
    let view = scene.view();
    let progress = |words: &str| ActionOutcome::Done {
        summary: FooterMessage::same(words.to_owned()),
    };
    let refusal = || {
        ActionOutcome::Refused(Refusal {
            refused: Intent::Jump { card: dead() },
            reason: RefusalReason::CardIsDead {
                card: dead(),
                title: "docs".to_owned(),
            },
        })
    };
    for width in [40_u16, 92, 187] {
        let mut ui = immersive(GlyphTier::Unicode);
        ui.arm(ArmedSubject::Card(idle()), "refactor", &[]);
        ui.report_progress(progress("Created worktree fix-1"));
        ui.report(refusal());
        assert!(
            ui.progress_flash().is_some() && ui.flash().is_some(),
            "the control: a progress report and an ordinary flash are both up"
        );
        let flash = ui.flash().unwrap();
        let marks: Vec<String> = [&flash.text.full, &flash.text.compact]
            .into_iter()
            .map(|words| words.chars().take(8).collect())
            .collect();
        let lines = footer_lines(&view, &ui, width);
        let text = lines.join("\n");
        let flash_at = marks
            .iter()
            .filter_map(|mark| text.find(mark.as_str()))
            .min();
        let order = [
            ("the notice", text.find("tick trace")),
            ("the progress report", text.find("Created worktree")),
            ("the armed guidance", text.find("refactor")),
            ("the ordinary flash", flash_at),
        ];
        let mut last = None;
        for (what, position) in order {
            let position =
                position.unwrap_or_else(|| panic!("{what} is on screen at {width}:\n{text}"));
            assert!(
                last.is_none_or(|before| before < position),
                "{what} is below the clause the brief ranks under it at {width}:\n{text}"
            );
            last = Some(position);
        }
    }
    // Progress and armed guidance alone: progress first, as today's flash-over-armed order.
    let mut ui = immersive(GlyphTier::Unicode);
    ui.arm(ArmedSubject::Card(idle()), "refactor", &[]);
    ui.report_progress(progress("Removed worktree fix-2"));
    let text = footer_lines(&view, &ui, 92).join("\n");
    assert!(
        text.find("Removed worktree").unwrap() < text.find("refactor").unwrap(),
        "{text}"
    );
    // Both retire where a flash does: `esc` disarms first, then dismisses.
    let key = |ui: &mut UiState| {
        let _ = handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), ui, &view);
    };
    key(&mut ui);
    assert!(ui.armed().is_none() && ui.progress_flash().is_some());
    key(&mut ui);
    assert!(ui.progress_flash().is_none() && ui.flash().is_none());
    // Plain is today's: one flash slot, the newest wins, nothing ranks.
    let mut plain = ui_of(ThemeMode::Plain, GlyphTier::Unicode);
    plain.report_progress(progress("Created worktree fix-1"));
    plain.report(refusal());
    assert!(plain.progress_flash().is_none(), "plain has no second slot");
    let text = footer_lines(&view, &plain, 92).join("\n");
    assert!(
        !text.contains("Created worktree"),
        "the newest flash replaced it:\n{text}"
    );
}

// ================================================================================================
// R1 / R2 (Rule C): cancelling a motion clears its STATE, decided BEFORE the paint
// ================================================================================================

/// What of the finite motions this scene can show is alive at the clock: the effects of Idle and the
/// Waiting Card, the Waiting Card's entry sweep, the refusal shake and the bout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "One flag per finite motion the scene can show."
)]
struct Alive {
    effect: bool,
    sweep: bool,
    shake: bool,
    bout: bool,
}

const ALL: Alive = Alive {
    effect: true,
    sweep: true,
    shake: true,
    bout: true,
};
const NONE: Alive = Alive {
    effect: false,
    sweep: false,
    shake: false,
    bout: false,
};

fn alive(ui: &UiState) -> Alive {
    Alive {
        effect: ui.effect_of(&idle()).is_some() || ui.effect_of(&waiting()).is_some(),
        sweep: ui.sweep_frame(&waiting()).is_some(),
        shake: ui.shake().is_some(),
        bout: ui.bout_pose().is_some(),
    }
}

/// A small list (room for the mascot) whose `waiting()` agent starts Idle, so it can enter Needs you.
fn motion_scene() -> Scene {
    Scene::new(vec![
        (card(waiting(), CardState::Idle, "answer me"), false),
        (card(idle(), CardState::Idle, "tidy up"), true),
        (card(dead(), CardState::Dead, "old spike"), false),
    ])
}

/// Every finite motion running at 60 500 ms in an 80 × 40 immersive frame: the bout (begun at its due
/// instant, 60 000), the Waiting Card's entry sweep and `NeedsYou` effect (it entered at 60 500), a
/// `Summon` effect and a refusal shake on `idle()`. Asserted alive: the control of every cancel below.
fn running() -> (Scene, UiState) {
    let mut scene = motion_scene();
    let mut ui = bout_ui();
    ui.note_needs_you(&scene.derived, ts(0));
    step(&mut ui, &scene, 0, W, H);
    step(&mut ui, &scene, 60_000, W, H);
    scene.set_state(&waiting(), CardState::Waiting);
    ui.note_needs_you(&scene.derived, ts(60_500));
    ui.start_effect(idle(), EffectKind::Summon, ts(60_500));
    ui.start_shake(idle());
    step(&mut ui, &scene, 60_500, W, H);
    assert_eq!(
        alive(&ui),
        ALL,
        "the control: every finite motion runs before the cancel"
    );
    (scene, ui)
}

fn press(ui: &mut UiState, scene: &Scene, code: KeyCode) {
    let _ = handle_key(KeyEvent::new(code, KeyModifiers::NONE), ui, &scene.view());
}

/// No wake is left over for a motion that was cancelled at `cancelled_at`: nothing that draws it is alive,
/// no deadline is sooner than a fresh idle wait, and what a refusal does draw is only the unread mark.
fn assert_no_replay_and_no_wake(ui: &UiState, cancelled_at: i64, why: &str) {
    assert_eq!(alive(ui), NONE, "{why}: nothing is replayed");
    assert!(
        ui.is_unread(&waiting()),
        "{why}: the Card stays unread and bold, only its motion goes"
    );
    assert!(
        ui.next_deadline()
            .is_none_or(|at| at.as_millis() >= cancelled_at + IDLE_MILLIS),
        "{why}: no deadline sooner than a fresh idle wait, found {:?}",
        ui.next_deadline()
    );
}

#[test]
fn d22_a_refusal_shake_alone_asks_for_no_frame_clock() {
    // D22 (class: one motion, one producer — Rule V): the refusal shake's only
    // producer is the shell's beat thread. `animating` — the 100 ms frame clock's gate — answers for the
    // shimmer, the entry sweep, the Busy glyph, effects, departures and the title's letters, never for the
    // shake: in a list that otherwise holds still a refusal must not start a second periodic producer beside
    // the beats (it would draw identical cells every 100 ms for the shake's 200 ms).
    let scene = motion_scene();
    let mut ui = bout_ui();
    step(&mut ui, &scene, 0, W, H);
    let rows = ui.list_rows(&scene.view());
    assert!(
        !ui.animating(&rows, &scene.derived),
        "the control: nothing in this list moves by the clock"
    );
    ui.start_shake(idle());
    step(&mut ui, &scene, 50, W, H);
    assert!(ui.shake().is_some(), "the control: the shake runs");
    let rows = ui.list_rows(&scene.view());
    assert!(
        !ui.animating(&rows, &scene.derived),
        "a Card's shake alone asks for no frame clock"
    );
    ui.advance_shake(4);
    assert!(ui.shake().is_none(), "the shake ended on its own beats");
}

#[test]
fn r1_a_closed_gate_starts_no_motion_of_any_kind() {
    // A motion whose surface is unavailable when it would start does not start: no effect, no entry sweep
    // (the Card is still unread and bold), no refusal shake — and none of it is replayed when the gate opens.
    for gate in ["unfocused", "overlay", "off"] {
        let mut scene = motion_scene();
        let mut ui = bout_ui();
        ui.note_needs_you(&scene.derived, ts(0));
        step(&mut ui, &scene, 0, W, H);
        match gate {
            "unfocused" => ui.focus_changed(PaneFocus::Unfocused, ts(500)),
            "overlay" => press(&mut ui, &scene, KeyCode::Char('?')),
            _ => ui.set_animation(Animation::Off),
        }
        scene.set_state(&waiting(), CardState::Waiting);
        ui.note_needs_you(&scene.derived, ts(1_000));
        ui.start_effect(idle(), EffectKind::Slay, ts(1_000));
        ui.start_shake(idle());
        step(&mut ui, &scene, 1_100, W, H);
        assert_eq!(
            alive(&ui),
            NONE,
            "{gate}: nothing starts behind a closed gate"
        );
        assert!(
            ui.is_unread(&waiting()),
            "{gate}: entering Needs you is still unread and bold"
        );
        match gate {
            "unfocused" => ui.focus_changed(PaneFocus::Focused, ts(1_200)),
            "overlay" => press(&mut ui, &scene, KeyCode::Esc),
            _ => {}
        }
        step(&mut ui, &scene, 1_300, W, H);
        assert_eq!(
            alive(&ui),
            NONE,
            "{gate}: nothing is replayed when the gate opens"
        );
        assert!(ui.is_unread(&waiting()), "{gate}: still unread");
    }
}

#[test]
fn r1_an_overlay_opened_and_closed_clears_every_motion_and_replays_nothing() {
    let (scene, mut ui) = running();
    press(&mut ui, &scene, KeyCode::Char('?'));
    assert!(
        !matches!(ui.overlay(), Overlay::None),
        "the control: help is open"
    );
    step(&mut ui, &scene, 60_600, W, H);
    assert_eq!(alive(&ui), NONE, "opened: every motion's state is gone");
    assert_eq!(ui.next_deadline(), None, "nothing waits under an overlay");
    let rows = ui.list_rows(&scene.view());
    assert!(
        !ui.animating(&rows, &scene.derived),
        "no frame under an overlay"
    );
    press(&mut ui, &scene, KeyCode::Esc);
    step(&mut ui, &scene, 60_700, W, H);
    assert_no_replay_and_no_wake(&ui, 60_600, "closed");
    // Within what was the sweep's 3 s: still none.
    step(&mut ui, &scene, 62_000, W, H);
    assert_eq!(
        alive(&ui),
        NONE,
        "the sweep does not resume inside its old 3 s"
    );
}

#[test]
fn r1_a_resize_clears_every_motion_and_the_stateless_clocks_stay_live() {
    let (scene, mut ui) = running();
    step(&mut ui, &scene, 60_600, W + 1, H);
    assert_no_replay_and_no_wake(&ui, 60_600, "resized");
    // The NEEDS YOU shimmer is a function of the clock, not state: still live on the new layout.
    let rows = ui.list_rows(&scene.view());
    assert!(
        ui.animating(&rows, &scene.derived),
        "a drawn NEEDS YOU header keeps shimmering after a resize"
    );
    step(&mut ui, &scene, 60_700, W + 1, H);
    assert_eq!(alive(&ui), NONE, "not replayed on the next frame either");
}

#[test]
fn r1_unfocus_then_refocus_clears_every_motion_and_replays_nothing() {
    let (scene, mut ui) = running();
    ui.focus_changed(PaneFocus::Unfocused, ts(60_600));
    ui.set_clock(ts(60_650));
    assert_eq!(
        alive(&ui),
        NONE,
        "decided at the focus report, before any frame: focus is not a layout fact"
    );
    assert_eq!(ui.next_deadline(), None, "nothing waits while unfocused");
    step(&mut ui, &scene, 60_700, W, H);
    ui.focus_changed(PaneFocus::Focused, ts(60_800));
    step(&mut ui, &scene, 60_900, W, H);
    assert_no_replay_and_no_wake(&ui, 60_800, "refocused");
    step(&mut ui, &scene, 62_000, W, H);
    assert_eq!(alive(&ui), NONE, "still none inside the old windows");
}

#[test]
fn r1_hiding_a_card_clears_its_motion_and_unhiding_replays_nothing() {
    // Per subject: folding the main checkout hides `idle()` (its effect and its shake go), and leaves the
    // Waiting Card's own rows and motion alone.
    let (mut scene, mut ui) = running();
    with_tracking(&mut scene, &[PROJ]);
    step(&mut ui, &scene, 60_600, W, H);
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "the hidden Card's effect is cleared"
    );
    assert!(ui.shake().is_none(), "the hidden Card's shake is cleared");
    assert!(
        ui.effect_of(&waiting()).is_some() && ui.sweep_frame(&waiting()).is_some(),
        "a drawn Card's motion is not cancelled by hiding another"
    );
    with_tracking(&mut scene, &[]);
    step(&mut ui, &scene, 60_700, W, H);
    assert_eq!(ui.effect_of(&idle()), None, "unhidden: not replayed");
    assert!(ui.shake().is_none(), "unhidden: the shake is not replayed");
    // The entering Card itself scrolled off and back: its sweep is cleared at the first settle that does
    // not place it, and does not come back. Same size throughout, so only the hiding is at work.
    let mut long = long_world();
    long.set_state(&waiting(), CardState::Idle);
    let last = id(HarnessKind::ClaudeCode, "s13");
    let mut ui = immersive(GlyphTier::Unicode);
    ui.select(Selection::Card(last));
    ui.note_needs_you(&long.derived, ts(0));
    step(&mut ui, &long, 0, W, 12);
    long.set_state(&waiting(), CardState::Waiting);
    ui.note_needs_you(&long.derived, ts(1_000));
    step(&mut ui, &long, 1_000, W, 12);
    assert_eq!(
        ui.sweep_frame(&waiting()),
        None,
        "its rows are scrolled off: the sweep is cleared before any frame draws it"
    );
    ui.select(Selection::Card(waiting()));
    step(&mut ui, &long, 1_100, W, 12);
    assert_eq!(
        ui.sweep_frame(&waiting()),
        None,
        "scrolled back: not replayed"
    );
    assert!(ui.is_unread(&waiting()), "unread and bold stay");
}

#[test]
fn r1_the_title_letters_are_cancelled_and_lit_for_good() {
    let scene = Scene::empty();
    let awaiting = |tier| {
        let mut ui = immersive(tier);
        ui.await_first_snapshot();
        ui
    };
    // Every letter lit at once: animation off. The reference frame at each width.
    let lit_at = |width: u16, ms: i64| {
        let mut ui = awaiting(GlyphTier::Unicode);
        ui.set_animation(Animation::Off);
        step(&mut ui, &scene, ms, width, H)
    };
    // The control: a title with animation on is still lighting its letters at +300 ms.
    let mut ui = awaiting(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    let lighting = step(&mut ui, &scene, 300, W, H);
    assert_ne!(
        lighting,
        lit_at(W, 300),
        "the control: letters are still lighting"
    );
    for (name, width) in [("overlay", W), ("resize", W + 1), ("unfocus", W)] {
        let mut ui = awaiting(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        step(&mut ui, &scene, 100, W, H);
        match name {
            "overlay" => press(&mut ui, &scene, KeyCode::Char('?')),
            "unfocus" => ui.focus_changed(PaneFocus::Unfocused, ts(150)),
            _ => {}
        }
        step(&mut ui, &scene, 200, width, H);
        match name {
            "overlay" => press(&mut ui, &scene, KeyCode::Esc),
            "unfocus" => ui.focus_changed(PaneFocus::Focused, ts(250)),
            _ => {}
        }
        let shown = step(&mut ui, &scene, 300, width, H);
        assert_eq!(
            shown,
            lit_at(width, 300),
            "{name}: every letter is lit now and is not lit again step by step"
        );
        let rows = ui.list_rows(&scene.view());
        assert!(
            !ui.animating(&rows, &scene.derived),
            "{name}: no frame clock is held for letters that are lit"
        );
        assert_eq!(ui.next_deadline(), None, "{name}: no deadline");
    }
    // A closed gate at the start: the letters never start.
    let mut ui = awaiting(GlyphTier::Unicode);
    ui.focus_changed(PaneFocus::Unfocused, ts(0));
    step(&mut ui, &scene, 0, W, H);
    ui.focus_changed(PaneFocus::Focused, ts(50));
    assert_eq!(
        step(&mut ui, &scene, 100, W, H),
        lit_at(W, 100),
        "never started"
    );
}

/// The block letters' cell widths in `agentlemancer`, one blank between letters (the toy's font).
const TITLE_LETTER_CELLS: [u16; 13] = [3, 3, 3, 4, 3, 3, 3, 5, 3, 4, 3, 3, 3];

/// The title's frame: the letters' first row and each letter's first column, at a width of 60 or
/// more (one line of letters).
fn title_letters(buffer: &Buffer) -> (u16, Vec<u16>) {
    let row = (0..buffer.area.height)
        .find(|y| line(buffer, *y).contains("▄▀█ █▀▀"))
        .unwrap(); // the block letters are drawn
    let start = u16::try_from(line(buffer, row).chars().position(|c| c != ' ').unwrap()).unwrap();
    let mut columns = Vec::new();
    let mut x = start;
    for cells in TITLE_LETTER_CELLS {
        columns.push(x);
        x += cells + 1;
    }
    (row, columns)
}

#[test]
fn i36_the_title_stands_the_mascot_two_blank_lines_above_the_name() {
    // Ruling I36: the title's art is the mascot's coloured sprite (7 lines), two blank lines over the
    // block letters — at every width that draws both, in both half-block tiers.
    let scene = Scene::empty();
    for tier in [GlyphTier::Unicode, GlyphTier::NerdFont] {
        for width in [40_u16, W, 187] {
            let mut ui = immersive(tier);
            ui.await_first_snapshot();
            ui.set_animation(Animation::Off);
            let buffer = step(&mut ui, &scene, 0, width, H);
            let letters = (0..H).find(|y| line(&buffer, *y).contains("▄▀█")).unwrap(); // the block letters are drawn
            let blank = |y: u16| line(&buffer, y).trim().is_empty();
            assert!(
                blank(letters - 1) && blank(letters - 2),
                "{tier:?} at {width}: two blank lines over the name:\n{}",
                text(&buffer)
            );
            let art: Vec<u16> = (letters - 9..letters - 2).collect();
            assert!(
                art.iter().all(|y| !blank(*y)) && blank(letters - 10),
                "{tier:?} at {width}: the sprite's seven lines over the gap:\n{}",
                text(&buffer)
            );
            // The mascot's last pixel rows are its robe's hem, `rHHHHhHHhHHHHr` over
            // `rrrrrrrrrrrrrr`: fourteen painted cells in a row.
            let hem = line(&buffer, letters - 3);
            assert_eq!(
                hem.trim().chars().count(),
                14,
                "{tier:?} at {width}: the mascot's hem, 14 cells: {hem:?}"
            );
        }
    }
}

#[test]
fn i36_the_lit_letters_run_a_gradient_and_the_newest_flares() {
    let scene = Scene::empty();
    let mut still = immersive(GlyphTier::Unicode);
    still.await_first_snapshot();
    still.set_animation(Animation::Off);
    let buffer = step(&mut still, &scene, 0, W, H);
    let theme = still.design().theme();
    let (dim, selected) = (
        theme.color(RoleName::TextDim),
        theme.color(RoleName::TextSelected),
    );
    let (row, columns) = title_letters(&buffer);
    // Every letter lit and resting: none bold, none dim, the first and the last apart in colour.
    // A letter's first painted cell on the bottom row (`t`'s bottom row opens with a blank).
    let bottom = |buffer: &Buffer, letter: usize| {
        (columns[letter]..columns[letter] + TITLE_LETTER_CELLS[letter])
            .map(|x| buffer.cell((x, row + 1)).unwrap())
            .find(|cell| cell.symbol() != " ")
            .unwrap()
            .clone()
    };
    for letter in 0..13 {
        let cell = bottom(&buffer, letter);
        assert_ne!(cell.fg, dim, "letter {letter} is lit");
        assert!(
            !cell.modifier.contains(Modifier::BOLD),
            "letter {letter} rests"
        );
    }
    assert_ne!(
        bottom(&buffer, 0).fg,
        bottom(&buffer, 12).fg,
        "a gradient across the name, not one colour"
    );
    assert_eq!(
        bottom(&buffer, 0).fg,
        theme.color(RoleName::RoleFacet),
        "it starts at the facet colour"
    );
    assert_eq!(
        bottom(&buffer, 12).fg,
        theme.color(RoleName::StateDone),
        "it ends at the done colour"
    );
    // Lighting, at +300 ms four letters are lit: the fourth (`n`) flares bold in the selected
    // colour, the three before it rest, and the rest are unlit.
    let mut ui = immersive(GlyphTier::Unicode);
    ui.await_first_snapshot();
    step(&mut ui, &scene, 0, W, H);
    let lighting = step(&mut ui, &scene, 300, W, H);
    for letter in 0..13 {
        let cell = bottom(&lighting, letter);
        match letter {
            0..=2 => assert!(
                cell.fg != dim && !cell.modifier.contains(Modifier::BOLD),
                "letter {letter} is lit and rests"
            ),
            3 => assert!(
                cell.fg == selected && cell.modifier.contains(Modifier::BOLD),
                "the newest letter flares"
            ),
            _ => assert_eq!(cell.fg, dim, "letter {letter} is not lit yet"),
        }
    }
}

#[test]
fn r1_tips_wait_afresh_after_a_cancellation_and_replay_no_turn() {
    let scene = world();
    let feat = ChamberId::new(PathBuf::from(FEAT));
    let tip = |ui: &UiState| footer_lines(&scene.view(), ui, 92).get(1).cloned();
    let fold = Some("✦ tip: Space folds this row".to_owned());
    let info = Some("✦ tip: I shows all facts".to_owned());
    for trigger in ["overlay", "unfocus"] {
        let mut ui = immersive(GlyphTier::Unicode);
        ui.select(Selection::Chamber(feat.clone()));
        step(&mut ui, &scene, 0, 92, H);
        assert_eq!(ui.next_deadline(), Some(ts(15_000)), "the control");
        if trigger == "overlay" {
            press(&mut ui, &scene, KeyCode::Char('?'));
        } else {
            ui.focus_changed(PaneFocus::Unfocused, ts(5_000));
        }
        step(&mut ui, &scene, 5_100, 92, H);
        assert_eq!(ui.next_deadline(), None, "{trigger}: nothing waits");
        if trigger == "overlay" {
            press(&mut ui, &scene, KeyCode::Esc);
        } else {
            ui.focus_changed(PaneFocus::Focused, ts(5_300));
        }
        step(&mut ui, &scene, 5_400, 92, H);
        assert_eq!(tip(&ui), fold, "{trigger}: the tip stays as it was");
        let due = ui
            .next_deadline()
            .map(|at| at.as_millis() - ts(0).as_millis());
        assert!(
            due.is_some_and(|at| (20_200..=20_400).contains(&at)),
            "{trigger}: a fresh 15 s from the return, found {due:?}"
        );
        step(&mut ui, &scene, 15_000, 92, H);
        assert_eq!(
            tip(&ui),
            fold,
            "{trigger}: the turn that was due at 15 s is not replayed"
        );
        step(&mut ui, &scene, 20_500, 92, H);
        assert_eq!(tip(&ui), info, "{trigger}: the fresh wait ends in a turn");
    }
}

#[test]
fn r2_the_first_resized_buffer_draws_no_effect() {
    // Decided before the paint: the first frame after a resize is the resting frame, not an effect
    // relocated onto the new rows.
    let scene = quiet();
    let rest_at = |width: u16| {
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, width, H);
        step(&mut ui, &scene, 200, width, H)
    };
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Summon, ts(100));
    let drawn = step(&mut ui, &scene, 200, W, H);
    assert_ne!(
        drawn,
        rest_at(W),
        "the control: the effect is painted at the same size"
    );
    let resized = step(&mut ui, &scene, 300, W + 1, H);
    assert_eq!(
        resized,
        {
            let mut rest = immersive(GlyphTier::Unicode);
            step(&mut rest, &scene, 0, W + 1, H);
            step(&mut rest, &scene, 300, W + 1, H)
        },
        "the first resized buffer carries no effect"
    );
    assert_eq!(ui.effect_of(&idle()), None);
    assert_eq!(
        ui.next_deadline().filter(|at| at.as_millis() < 60_000),
        None
    );
}

#[test]
fn r2_overlay_hiding_and_resize_are_decided_before_the_paint() {
    // After the settle and BEFORE the buffer exists the effect is already gone: nothing can paint it.
    let scene = world();
    let live = || {
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        ui.start_effect(idle(), EffectKind::Summon, ts(100));
        ui.start_effect(waiting(), EffectKind::NeedsYou, ts(100));
        step(&mut ui, &scene, 150, W, H);
        assert!(ui.effect_of(&idle()).is_some() && ui.effect_of(&waiting()).is_some());
        ui
    };
    let mut ui = live();
    prepaint(&mut ui, &scene, 200, W + 1, H);
    assert_eq!(ui.effect_of(&idle()), None, "a resize, before the paint");
    assert_eq!(ui.effect_of(&waiting()), None, "a resize, before the paint");
    let mut ui = live();
    press(&mut ui, &scene, KeyCode::Char('?'));
    prepaint(&mut ui, &scene, 200, W, H);
    assert_eq!(ui.effect_of(&idle()), None, "an overlay, before the paint");
    let mut ui = live();
    ui.focus_changed(PaneFocus::Unfocused, ts(160));
    prepaint(&mut ui, &scene, 200, W, H);
    assert_eq!(ui.effect_of(&waiting()), None, "unfocus, before the paint");
    // Hidden: folded main checkout hides `idle()`; the Waiting Card's own effect stays.
    let mut hidden = scene;
    with_tracking(&mut hidden, &[PROJ]);
    let mut ui = immersive(GlyphTier::Unicode);
    let first = prepaint(&mut ui, &hidden, 0, W, H);
    assert!(
        first
            .list
            .placed
            .iter()
            .all(|placed| placed.row.card() != Some(&idle()))
    );
    ui.start_effect(idle(), EffectKind::Summon, ts(100));
    ui.start_effect(waiting(), EffectKind::NeedsYou, ts(100));
    prepaint(&mut ui, &hidden, 150, W, H);
    assert_eq!(
        ui.effect_of(&idle()),
        None,
        "hidden: dropped before the paint"
    );
    assert!(
        ui.effect_of(&waiting()).is_some(),
        "a drawn Card keeps its own"
    );
}

#[test]
fn r2_a_departure_outlives_its_row_until_its_own_deadline() {
    // A departure has no row by definition: the settle that runs before each paint must not drop it for
    // want of one. The first buffer after the Card is gone, the middle of its life and its last instant
    // all paint it; its own deadline clears it.
    let mut scene = quiet();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    let y = *placed_lines(&scene, &ui, &dead(), W).iter().next().unwrap();
    ui.start_effect(dead(), EffectKind::Bury, ts(100));
    scene.derived.cards.retain(|found| found.id != dead());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != dead());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != dead());
        }
    }
    for (at, painted) in [(100, true), (450, true), (799, true), (800, false)] {
        prepaint(&mut ui, &scene, at, W, H);
        let rows = ui.list_rows(&scene.view());
        assert_eq!(
            ui.animating(&rows, &scene.derived),
            painted,
            "+{}: the departure holds the frame clock exactly while it lives",
            at - 100
        );
        let buffer = frame(W, H, &scene.view(), &ui);
        assert_eq!(line(&buffer, y).contains('▁'), painted, "+{}", at - 100);
    }
}

#[test]
fn r2_the_first_colliding_buffer_paints_no_departure() {
    // A Card in the middle: the rows below move up into its rectangle in the very frame about to be
    // drawn, so that first buffer carries no `▁` — not even for one frame, and the state is gone with it.
    let mut scene = world();
    let mut ui = immersive(GlyphTier::Unicode);
    step(&mut ui, &scene, 0, W, H);
    ui.start_effect(idle(), EffectKind::Bury, ts(100));
    scene.derived.cards.retain(|found| found.id != idle());
    for crypt in &mut scene.derived.crypts {
        crypt.cards.retain(|found| *found != idle());
        for chamber in &mut crypt.chambers {
            chamber.cards.retain(|found| *found != idle());
        }
    }
    prepaint(&mut ui, &scene, 100, W, H);
    assert_eq!(ui.effect_of(&idle()), None, "decided before the paint");
    let first = frame(W, H, &scene.view(), &ui);
    assert!(!text(&first).contains('▁'), "{}", text(&first));
    assert!(
        ui.next_deadline().is_none_or(|at| at.as_millis() >= 60_000),
        "no deadline is left for a dropped departure"
    );
}

#[test]
fn r2_a_departure_is_cancelled_by_the_surface_before_the_paint() {
    // Rule C for a departure: an overlay, a resize or a focus loss clears it too, and the first buffer
    // after the trigger carries no `▁` — it has no row, but it has a surface.
    let buried = || {
        let mut scene = quiet();
        let mut ui = immersive(GlyphTier::Unicode);
        step(&mut ui, &scene, 0, W, H);
        ui.start_effect(dead(), EffectKind::Bury, ts(100));
        scene.derived.cards.retain(|found| found.id != dead());
        for crypt in &mut scene.derived.crypts {
            crypt.cards.retain(|found| *found != dead());
            for chamber in &mut crypt.chambers {
                chamber.cards.retain(|found| *found != dead());
            }
        }
        let drawn = step(&mut ui, &scene, 150, W, H);
        assert!(
            text(&drawn).contains('▁'),
            "the control: the departure is painted"
        );
        (scene, ui)
    };
    for trigger in ["overlay", "resize", "unfocus"] {
        let (scene, mut ui) = buried();
        let (width, ms) = match trigger {
            "overlay" => {
                press(&mut ui, &scene, KeyCode::Char('?'));
                (W, 200)
            }
            "unfocus" => {
                ui.focus_changed(PaneFocus::Unfocused, ts(180));
                (W, 200)
            }
            _ => (W + 1, 200),
        };
        prepaint(&mut ui, &scene, ms, width, H);
        assert_eq!(
            ui.effect_of(&dead()),
            None,
            "{trigger}: cleared before the paint"
        );
        let rows = ui.list_rows(&scene.view());
        assert!(
            !ui.animating(&rows, &scene.derived),
            "{trigger}: no frame clock for a cleared departure"
        );
        assert!(
            !text(&frame(width, H, &scene.view(), &ui)).contains('▁'),
            "{trigger}: the first buffer paints no departure"
        );
    }
}
