//! Arc 20 slice 6, acceptance A7 (ruling I29; ADR-0054
//! decision 8): a Card whose **first** read is under way shows `reading <p>%` — or `reading` with
//! no number — wherever its vitals would be, in both modes, never a heart, a bar cell or gold; a
//! refresh, a failure and an undemanded Card show what they show today.
//!
//! The book is the real `LedgerBook`, fed the lane's progress through `note_progress` exactly as the
//! shell's `on_ledger` does. This file imports the slice's new API (`ReadProgress`,
//! `LedgerBook::note_progress`): it compiles once it exists.

#[path = "support/scene.rs"]
mod scene;

use agentlemancer_core::domain::{Card, CardId, CardState, Cause, HarnessKind};
use agentlemancer_core::ledger::{
    LaneEpoch, LedgerAnswer, LedgerBook, LedgerRequestId, ReadProgress, SourceGeneration, Validity,
};
use agentlemancer_core::ports::{LedgerReadError, Retry};
use agentlemancer_ui::render::frame_at;
use agentlemancer_ui::{
    Animation, CockpitFacts, GlyphTier, KeyCode, KeyEvent, KeyModifiers, Section, Selection,
    ThemeMode, UiState, handle_key,
};
use ratatui::buffer::Buffer;
use scene::{Scene, at, card, frame, id, line, reading_of, text, ui_of};

const TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

fn waiting() -> CardId {
    id(HarnessKind::ClaudeCode, "waiting")
}
fn busy() -> CardId {
    id(HarnessKind::Omp, "busy")
}

fn world() -> Scene {
    Scene::new(vec![
        (
            Card {
                cause: Some(Cause::Permission),
                ..card(waiting(), CardState::Waiting, "answer me")
            },
            false,
        ),
        (card(busy(), CardState::Busy, "working hard"), true),
    ])
}

/// `waiting`'s first read under way: `read` of `total`, generation 1.
fn reading_book(read: u64, total: Option<u64>) -> LedgerBook {
    let mut book = LedgerBook::new();
    book.demand(waiting(), LedgerRequestId::new(1));
    book.note_progress(
        &waiting(),
        ReadProgress {
            generation: SourceGeneration::new(1),
            read,
            total,
        },
    );
    book
}

fn with_book(book: LedgerBook) -> Scene {
    let mut scene = world();
    scene.cockpit = CockpitFacts {
        ledger: Some(book),
        ..CockpitFacts::EMPTY
    };
    scene
}

/// The lines `card`'s rows cover in a `width` × `height` frame.
fn rows_of(scene: &Scene, ui: &UiState, card: &CardId, width: u16, height: u16) -> Vec<u16> {
    frame_at(&scene.view(), ui, width, height)
        .list
        .placed
        .iter()
        .filter(|placed| placed.row.card() == Some(card))
        .flat_map(|placed| placed.y..placed.y + placed.lines)
        .collect()
}

/// The list column's text on `lines` (the detail pane beside it left out).
fn row_text(buffer: &Buffer, lines: &[u16]) -> String {
    let list = buffer.area.width.min(agentlemancer_ui::render::LIST_CAP);
    lines
        .iter()
        .map(|y| {
            line(buffer, *y)
                .chars()
                .take(usize::from(list))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn select_attention(ui: &mut UiState) {
    ui.select(Selection::Attention(waiting(), Section::NeedsYou));
}

/// Everything `I` shows: the immersive narrow `I` lays the Journal over every row the sheet leaves
/// and the facts after it, so the column is scrolled (`j`, one line a press) to its end and every
/// screen it showed is joined.
fn info_text(scene: &Scene, mut ui: UiState) -> String {
    ui.set_frame_size(92, 200);
    let view = scene.view();
    let _ = handle_key(
        KeyEvent::new(KeyCode::Char('I'), KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    let mut last = text(&frame(92, 200, &view, &ui));
    let mut all = last.clone();
    for _ in 0..1000 {
        let _ = handle_key(
            KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            &mut ui,
            &view,
        );
        let next = text(&frame(92, 200, &view, &ui));
        if next == last {
            break;
        }
        all.push('\n');
        all.push_str(&next);
        last = next;
    }
    all
}

#[test]
fn a7_a_first_read_shows_reading_and_its_percent_wherever_vitals_are() {
    for (read, words) in [
        (0, "reading 0%"),
        (10, "reading 1%"),
        (380, "reading 38%"),
        (999, "reading 99%"),
        (1_000, "reading 100%"),
    ] {
        let scene = with_book(reading_book(read, Some(1_000)));
        for tier in TIERS {
            // M rows from 80: the HP block reads the words; no heart, no cell, no gold on its rows.
            for width in [80_u16, 92, 187] {
                let mut ui = ui_of(ThemeMode::Immersive, tier);
                select_attention(&mut ui);
                let buffer = frame(width, 40, &scene.view(), &ui);
                let lines = rows_of(&scene, &ui, &waiting(), width, 40);
                let rows = row_text(&buffer, &lines);
                let first_lines: Vec<String> = frame_at(&scene.view(), &ui, width, 40)
                    .list
                    .placed
                    .iter()
                    .filter(|placed| placed.row.card() == Some(&waiting()))
                    .map(|placed| row_text(&buffer, &[placed.y]))
                    .collect();
                for first in &first_lines {
                    assert!(
                        first.contains(words),
                        "{tier:?} {width}: the row's HP block says {words}: {first:?}"
                    );
                }
                for forbidden in ["♥", "▰", "▱", "$", "[#", "[."] {
                    assert!(
                        !rows.contains(forbidden),
                        "{tier:?} {width}: never read as health or gold ({forbidden}):\n{rows}"
                    );
                }
                assert!(!rows.contains("Lv"), "{tier:?} {width}: {rows}");
            }
            // S: the selected row's second line holds the one piece.
            let mut ui = ui_of(ThemeMode::Immersive, tier);
            select_attention(&mut ui);
            let buffer = frame(40, 40, &scene.view(), &ui);
            let rows = row_text(&buffer, &rows_of(&scene, &ui, &waiting(), 40, 40));
            assert!(rows.contains(words), "{tier:?} 40: {rows}");
            for forbidden in ["Lv", "HP", "$"] {
                assert!(
                    !rows.contains(forbidden),
                    "{tier:?} 40: {forbidden} in\n{rows}"
                );
            }
            // The full sheet at 187.
            let mut ui = ui_of(ThemeMode::Immersive, tier);
            select_attention(&mut ui);
            let drawn = text(&frame(187, 60, &scene.view(), &ui));
            let pane: String = drawn
                .lines()
                .map(|row| row.chars().skip(93).collect::<String>())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(pane.contains(words), "{tier:?} 187 sheet:\n{pane}");
            assert!(
                !pane.contains("GOLD"),
                "{tier:?} 187: no gold unit:\n{pane}"
            );
            // `I`.
            let mut ui = ui_of(ThemeMode::Immersive, tier);
            select_attention(&mut ui);
            let info = info_text(&scene, ui);
            assert!(
                info.contains(&format!("· {words}")) || info.contains(&format!("- {words}")),
                "{tier:?}: `I`'s ledger head line:\n{info}"
            );
        }
    }
}

#[test]
fn a7_plain_says_the_same_words_in_every_tier() {
    let scene = with_book(reading_book(380, Some(1_000)));
    for tier in TIERS {
        for animation in [Animation::On, Animation::Off] {
            // The selected row's second line.
            let mut ui = ui_of(ThemeMode::Plain, tier);
            ui.set_animation(animation);
            select_attention(&mut ui);
            let buffer = frame(40, 40, &scene.view(), &ui);
            let rows = row_text(&buffer, &rows_of(&scene, &ui, &waiting(), 40, 40));
            assert!(
                rows.contains("reading 38%"),
                "{tier:?} {animation:?}: {rows}"
            );
            for forbidden in ["turns", "context left", "cost"] {
                assert!(
                    !rows.contains(forbidden),
                    "{tier:?}: {forbidden} in\n{rows}"
                );
            }
            // The plain detail pane's ledger pair.
            let drawn = text(&frame(187, 60, &scene.view(), &ui));
            assert!(
                drawn
                    .lines()
                    .any(|row| row.contains("ledger") && row.contains("reading 38%")),
                "{tier:?} {animation:?}: the pane's ledger pair:\n{drawn}"
            );
            // `I`.
            let mut ui = ui_of(ThemeMode::Plain, tier);
            ui.set_animation(animation);
            select_attention(&mut ui);
            let info = info_text(&scene, ui);
            assert!(info.contains("reading 38%"), "{tier:?}: {info}");
            assert!(
                !info.contains("· pending") && !info.contains("- pending"),
                "{info}"
            );
        }
    }
    // By text alone (`NO_COLOR`): the words carry the meaning; ascii stays 7-bit.
    let mut ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii);
    select_attention(&mut ui);
    let drawn = text(&frame(92, 40, &scene.view(), &ui));
    assert!(drawn.contains("reading 38%"));
    assert!(drawn.lines().all(str::is_ascii), "{drawn}");
}

#[test]
fn a7_no_total_or_a_changed_total_says_reading_without_a_number() {
    let changed = {
        let mut book = reading_book(100, Some(1_000));
        book.note_progress(
            &waiting(),
            ReadProgress {
                generation: SourceGeneration::new(1),
                read: 200,
                total: Some(1_400),
            },
        );
        book
    };
    for (label, book) in [("no total", reading_book(500, None)), ("changed", changed)] {
        let scene = with_book(book);
        for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
            let mut ui = ui_of(mode, GlyphTier::Unicode);
            select_attention(&mut ui);
            let buffer = frame(92, 40, &scene.view(), &ui);
            let rows = row_text(&buffer, &rows_of(&scene, &ui, &waiting(), 92, 40));
            assert!(rows.contains("reading"), "{label} {mode:?}: {rows}");
            assert!(
                !rows.contains('%'),
                "{label} {mode:?}: no number is made up: {rows}"
            );
        }
    }
}

#[test]
fn a7_a_refresh_shows_todays_vitals_never_reading() {
    // A held reading being refreshed: the lane sends no progress for it, and a progress that did
    // arrive is ignored by the book — the frame is today's.
    let mut held = LedgerBook::new();
    held.demand(waiting(), LedgerRequestId::new(1));
    held.install(LedgerAnswer {
        card: waiting(),
        validity: Validity {
            request: LedgerRequestId::new(1),
            epoch: LaneEpoch::ZERO,
        },
        at: at(1_000),
        outcome: Ok(reading_of(
            agentlemancer_core::ledger::LedgerFacts::pending(),
        )),
    });
    held.building(&waiting(), at(2_000));
    let today = with_book(held.clone());
    held.note_progress(
        &waiting(),
        ReadProgress {
            generation: SourceGeneration::new(2),
            read: 10,
            total: Some(100),
        },
    );
    let refreshed = with_book(held);
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        for width in [40_u16, 92, 187] {
            let mut ui = ui_of(mode, GlyphTier::Unicode);
            select_attention(&mut ui);
            let a = frame(width, 40, &today.view(), &ui);
            let b = frame(width, 40, &refreshed.view(), &ui);
            assert_eq!(
                a, b,
                "{mode:?} {width}: a refresh draws what it draws today"
            );
            assert!(!text(&b).contains("reading"), "{mode:?} {width}");
        }
    }
}

#[test]
fn a7_a_failed_first_read_shows_unknown_and_its_notice() {
    let mut book = reading_book(380, Some(1_000));
    book.install(LedgerAnswer {
        card: waiting(),
        validity: Validity {
            request: LedgerRequestId::new(1),
            epoch: LaneEpoch::ZERO,
        },
        at: at(2_000),
        outcome: Err(LedgerReadError::Unreadable {
            retry: Retry::Terminal,
        }),
    });
    let scene = with_book(book);
    let mut ui = ui_of(ThemeMode::Immersive, GlyphTier::Unicode);
    select_attention(&mut ui);
    let buffer = frame(92, 40, &scene.view(), &ui);
    let rows = row_text(&buffer, &rows_of(&scene, &ui, &waiting(), 92, 40));
    assert!(
        !rows.contains("reading"),
        "never a frozen percentage: {rows}"
    );
    assert!(rows.contains("$?"), "today's unknown gold: {rows}");
}

#[test]
fn a7_undemanded_rows_show_no_progress() {
    // Busy has no entry (undemanded): it reads as today; a progress for it is ignored by the book.
    let mut book = reading_book(380, Some(1_000));
    book.note_progress(
        &busy(),
        ReadProgress {
            generation: SourceGeneration::new(1),
            read: 1,
            total: Some(2),
        },
    );
    let scene = with_book(book);
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        let mut ui = ui_of(mode, GlyphTier::Unicode);
        select_attention(&mut ui);
        let buffer = frame(92, 40, &scene.view(), &ui);
        let rows = row_text(&buffer, &rows_of(&scene, &ui, &busy(), 92, 40));
        assert!(!rows.contains("reading"), "{mode:?}: {rows}");
    }
    // Plain draws no vitals on a row that is not selected.
    let mut ui = ui_of(ThemeMode::Plain, GlyphTier::Unicode);
    ui.select(Selection::Card(busy()));
    let buffer = frame(92, 40, &scene.view(), &ui);
    let rows = row_text(&buffer, &rows_of(&scene, &ui, &waiting(), 92, 40));
    assert!(!rows.contains("reading"), "plain, not selected: {rows}");
}
