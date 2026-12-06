//! Arc 20 slice 6, acceptance P6.2 (ADR-0054): the parts of P6.2 drawn through **today's** API —
//! the immersive title screen while the
//! first gather is awaited, the keys that may and may not act on it, the keycap footer and its tip
//! line, and `off`'s still refusal shake. Plain stays today's throughout.
//!
//! Every test draws real frames into a `TestBackend` (or asks `footer_lines`, the computation the
//! draw and the click routing share) and reads the cells back. This file compiles against today's
//! API; its assertions fail until the slice is delivered.

#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

#[path = "support/scene.rs"]
mod scene;

use agentlemancer_core::domain::{CardState, HarnessKind};
use agentlemancer_ui::render::{FOOTER_HINT, footer_lines};
use agentlemancer_ui::{
    Animation, GlyphTier, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notice, NoticeScope,
    NoticeSeverity, Overlay, RoleName, Selection, ThemeMode, UiState, frame_layout, handle_key,
};
use scene::{FEAT, PROJ, Scene, card, frame, id, immersive, text, ui_of};

const WAIT: &str = "Waiting for the first observation";
const STILL_READING: &str = "Still reading Sessions";

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ch(c: char) -> KeyEvent {
    key(KeyCode::Char(c))
}

/// A Waiting agent and a Busy one in `feat`; an Idle, a Dead one in the main checkout.
fn world() -> Scene {
    Scene::new(vec![
        (
            card(
                id(HarnessKind::ClaudeCode, "waiting"),
                CardState::Waiting,
                "answer me",
            ),
            false,
        ),
        (
            card(
                id(HarnessKind::Omp, "busy"),
                CardState::Busy,
                "working hard",
            ),
            false,
        ),
        (
            card(
                id(HarnessKind::ClaudeCode, "idle"),
                CardState::Idle,
                "tidy up",
            ),
            true,
        ),
        (
            card(
                id(HarnessKind::Opencode, "dead"),
                CardState::Dead,
                "old spike",
            ),
            true,
        ),
    ])
}

fn awaiting(mut ui: UiState) -> UiState {
    ui.await_first_snapshot();
    ui
}

// ------------------------------------------------------------------------------------------------
// The title screen
// ------------------------------------------------------------------------------------------------

#[test]
fn p6_2_the_title_screen_waits_for_the_first_observation_in_immersive_only() {
    let scene = Scene::empty();
    let view = scene.view();
    for (width, height) in [(40, 24), (92, 30), (187, 40)] {
        for tier in [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii] {
            let ui = awaiting(ui_of(ThemeMode::Immersive, tier));
            let drawn = text(&frame(width, height, &view, &ui));
            assert!(
                drawn.contains(WAIT),
                "{width}x{height} {tier:?}: the title says it waits:\n{drawn}"
            );
            assert!(
                drawn.contains("the friendly necromancer"),
                "{width}x{height} {tier:?}: the tagline fits and is drawn:\n{drawn}"
            );
            assert!(
                !drawn.contains("observing the first tick"),
                "{width}x{height} {tier:?}: the title replaces today's line:\n{drawn}"
            );
            assert!(
                !drawn.contains('%'),
                "{width}x{height} {tier:?}: no percentage is invented:\n{drawn}"
            );
            if tier == GlyphTier::Ascii {
                assert!(drawn.contains("agentlemancer"), "ascii names it in words");
                assert!(drawn.is_ascii(), "the ascii title is 7-bit:\n{drawn}");
            } else {
                // The toy's block letters: `a` opens with `▄▀█` on its first row.
                assert!(
                    drawn.contains("▄▀█"),
                    "{width}x{height} {tier:?}: the block letters are drawn:\n{drawn}"
                );
            }
        }
        // Plain: today's line, no title.
        let ui = awaiting(ui_of(ThemeMode::Plain, GlyphTier::Unicode));
        let drawn = text(&frame(width, height, &view, &ui));
        assert!(drawn.contains("observing the first tick..."), "{drawn}");
        assert!(!drawn.contains(WAIT), "plain draws no title:\n{drawn}");
    }
    // A frame too short for the art still says it waits.
    let ui = awaiting(immersive());
    let drawn = text(&frame(40, 4, &view, &ui));
    assert!(drawn.contains(WAIT), "40x4:\n{drawn}");
    // Once the first gather is accepted, the list is back.
    let world = world();
    let mut ui = awaiting(immersive());
    ui.accept_first_snapshot();
    let drawn = text(&frame(40, 24, &world.view(), &ui));
    assert!(!drawn.contains(WAIT), "dismissed at once:\n{drawn}");
    assert!(drawn.contains("answer me"), "the list:\n{drawn}");
}

#[test]
fn p6_2_an_observation_failure_is_said_on_the_title_inertly() {
    let mut scene = Scene::empty();
    scene.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "wezterm cli \u{1b}[31munreadable".to_owned(),
        detail: "expected a pane list".to_owned(),
    });
    let view = scene.view();
    let ui = awaiting(immersive());
    let buffer = frame(92, 30, &view, &ui);
    let drawn = text(&buffer);
    assert!(
        drawn.contains("Observation failed: "),
        "an observation scope's notice is said on the title:\n{drawn}"
    );
    assert!(
        !drawn.contains('\u{1b}'),
        "the reason is inert: no escape byte reaches a cell:\n{drawn:?}"
    );
    // A notice outside the observation scopes is not an observation failure.
    let mut other = Scene::empty();
    other.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Action,
        summary: "tick trace unavailable".to_owned(),
        detail: String::new(),
    });
    let drawn = text(&frame(92, 30, &other.view(), &ui));
    assert!(drawn.contains(WAIT), "{drawn}");
    assert!(!drawn.contains("Observation failed"), "{drawn}");
}

#[test]
fn p6_2_world_actions_on_the_title_screen_say_still_reading_sessions() {
    let scene = world();
    let view = scene.view();
    let dead = id(HarnessKind::Opencode, "dead");
    let busy = id(HarnessKind::Omp, "busy");
    // The keys that act on the world on a Dead and on a living Card (Resurrect, Bury, Slay, Summon,
    // Call, the arrivals): at least one of them must act once the first gather is accepted.
    let keys = [
        key(KeyCode::Enter),
        ch('b'),
        ch('x'),
        ch('s'),
        ch('c'),
        ch('t'),
        ch('w'),
    ];
    let mut acted = 0;
    for selection in [Selection::Card(dead.clone()), Selection::Card(busy.clone())] {
        for pressed in keys {
            let mut control = immersive();
            control.select(selection.clone());
            let control_outcome = handle_key(pressed, &mut control, &view);
            let mut held = awaiting(immersive());
            held.select(selection.clone());
            let outcome = handle_key(pressed, &mut held, &view);
            assert!(
                !matches!(outcome, KeyOutcome::Act(_)),
                "{pressed:?} on {selection:?}: nothing acts before the first observation: {outcome:?}"
            );
            if matches!(control_outcome, KeyOutcome::Act(_)) {
                acted += 1;
                assert_eq!(outcome, KeyOutcome::Handled, "{pressed:?}");
                assert_eq!(
                    held.flash().map(|flash| flash.text.full.as_str()),
                    Some(STILL_READING),
                    "{pressed:?} on {selection:?}: the refusal says why"
                );
            }
            // Plain is today: the same key acts as it does after the first gather.
            let mut plain = awaiting(ui_of(ThemeMode::Plain, GlyphTier::Unicode));
            plain.select(selection.clone());
            let mut plain_control = ui_of(ThemeMode::Plain, GlyphTier::Unicode);
            plain_control.select(selection.clone());
            assert_eq!(
                std::mem::discriminant(&handle_key(pressed, &mut plain, &view)),
                std::mem::discriminant(&handle_key(pressed, &mut plain_control, &view)),
                "{pressed:?}: plain's startup is today's"
            );
        }
    }
    assert!(acted > 0, "the control: some key acts on these Cards");
}

#[test]
fn p6_2_quit_and_help_work_on_the_title_screen() {
    let scene = Scene::empty();
    let view = scene.view();
    let mut ui = awaiting(immersive());
    assert_eq!(handle_key(ch('?'), &mut ui, &view), KeyOutcome::Handled);
    assert!(
        matches!(ui.overlay(), Overlay::Help),
        "help opens over the title"
    );
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert!(matches!(ui.overlay(), Overlay::None));
    assert_eq!(handle_key(ch('q'), &mut ui, &view), KeyOutcome::Quit);
    // Resize: the title is drawn at every size without a panic and keeps its line (wrapped by
    // words where the frame is narrower than the line).
    let ui = awaiting(immersive());
    for (width, height) in [(30, 6), (41, 12), (93, 25), (124, 9), (200, 60)] {
        let drawn = text(&frame(width, height, &view, &ui));
        let words = drawn.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(words.contains(WAIT), "{width}x{height}:\n{drawn}");
    }
}

// ------------------------------------------------------------------------------------------------
// The keycap footer and its tips
// ------------------------------------------------------------------------------------------------
/// A footer's words, wrap and spacing aside.
fn words_of(lines: &[String]) -> String {
    lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Plain's footer words said in immersive's vocabulary (ADR-0051): the phrases the footer messages
/// differ in.
fn immersive_words(plain: &str) -> String {
    plain
        .replace("picked", "armed")
        .replace("cannot go to", "cannot Jump to")
        .replace("pane to go to", "pane to jump to")
        .replace("resume it", "resurrect it")
}

/// The footer's first line and the column of each key's first cell.
fn footer_row(width: u16, ui: &UiState, scene: &Scene) -> (ratatui::buffer::Buffer, u16) {
    let view = scene.view();
    let layout = frame_layout(&view, ui, ratatui::layout::Rect::new(0, 0, width, 30));
    (frame(width, 30, &view, ui), layout.footer.y)
}

#[test]
fn p6_2_the_immersive_footer_draws_todays_keys_as_keycaps() {
    let scene = world();
    for tier in [GlyphTier::Unicode, GlyphTier::NerdFont] {
        for width in [40_u16, 92, 187] {
            let mut ui = ui_of(ThemeMode::Immersive, tier);
            ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "idle")));
            let lines = footer_lines(&scene.view(), &ui, width);
            assert_eq!(
                lines.first().map(String::as_str),
                Some(FOOTER_HINT),
                "{tier:?} {width}: the same keys and words as today"
            );
            let (buffer, y) = footer_row(width, &ui, &scene);
            let theme = ui.design().theme();
            let cap_bg = theme.color(RoleName::TextDim);
            let row: Vec<&ratatui::buffer::Cell> =
                (0..width).filter_map(|x| buffer.cell((x, y))).collect();
            let joined: String = row.iter().map(|cell| cell.symbol()).collect();
            for keycap in ["j/k", "?", "q"] {
                let start = joined
                    .find(&format!("{keycap} "))
                    .unwrap_or_else(|| panic!("{keycap} in {joined:?}"));
                for cell in &row[start..start + keycap.chars().count()] {
                    assert_eq!(
                        cell.bg, cap_bg,
                        "{tier:?} {width}: the key {keycap} is a cap on text.dim"
                    );
                }
            }
            for label in ["move", "keys", "quit"] {
                let start = joined.find(label).unwrap();
                assert_ne!(
                    row[start].bg, cap_bg,
                    "{tier:?} {width}: the label {label} is not a cap"
                );
            }
        }
    }
}

#[test]
fn p6_2_the_ascii_keycaps_are_bracketed() {
    let scene = world();
    for width in [40_u16, 92] {
        let mut ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii);
        ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "idle")));
        let lines = footer_lines(&scene.view(), &ui, width);
        assert_eq!(
            lines.first().map(String::as_str),
            Some("[j/k] move  [?] keys  [q] quit"),
            "{width}"
        );
        assert!(lines.iter().all(|line| line.is_ascii()));
    }
    // At the narrowest honest width the caps still fit whole.
    let ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii);
    let lines = footer_lines(&scene.view(), &ui, agentlemancer_ui::render::MIN_WIDTH);
    assert_eq!(
        lines.first().map(String::as_str),
        Some("[j/k] move  [?] keys  [q] quit")
    );
}

#[test]
fn p6_2_the_tip_line_is_drawn_from_92_columns_with_an_eligible_tip() {
    let scene = world();
    let view = scene.view();
    let feat = agentlemancer_core::domain::ChamberId::new(std::path::PathBuf::from(FEAT));
    let main = agentlemancer_core::domain::ChamberId::new(std::path::PathBuf::from(PROJ));
    let _ = main;
    // A worktree row with agents under it: `space` folds it, so its tip is first.
    let mut ui = immersive();
    ui.select(Selection::Chamber(feat.clone()));
    let lines = footer_lines(&view, &ui, 92);
    assert_eq!(
        lines,
        vec![
            FOOTER_HINT.to_owned(),
            "✦ tip: Space folds this row".to_owned()
        ]
    );
    // An Idle agent with no pane and no ancestors: `space` folds nothing and `enter` would not
    // Jump, so only `I` is promised.
    let mut ui = immersive();
    ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "idle")));
    let lines = footer_lines(&view, &ui, 92);
    assert_eq!(
        lines,
        vec![
            FOOTER_HINT.to_owned(),
            "✦ tip: I shows all facts".to_owned()
        ]
    );
    // Ascii's mark.
    let mut ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii);
    ui.select(Selection::Chamber(feat.clone()));
    let lines = footer_lines(&view, &ui, 92);
    assert_eq!(
        lines.get(1).map(String::as_str),
        Some("* tip: Space folds this row")
    );
    // Below 92 the keys have the one line.
    for width in [40_u16, 80, 91] {
        let mut ui = immersive();
        ui.select(Selection::Chamber(feat.clone()));
        let lines = footer_lines(&view, &ui, width);
        assert_eq!(lines, vec![FOOTER_HINT.to_owned()], "{width}");
    }
    // The frame gives the footer its two lines and the click routing agrees.
    let mut ui = immersive();
    ui.select(Selection::Chamber(feat));
    let layout = frame_layout(&view, &ui, ratatui::layout::Rect::new(0, 0, 92, 30));
    assert_eq!(layout.footer.height, 2);
    assert_eq!(layout.footer_lines.len(), 2);
}

#[test]
fn p6_2_plains_footer_and_startup_are_todays() {
    let scene = world();
    let view = scene.view();
    for width in [40_u16, 92, 187] {
        for tier in [GlyphTier::Unicode, GlyphTier::Ascii] {
            let mut ui = ui_of(ThemeMode::Plain, tier);
            ui.select(Selection::Card(id(HarnessKind::ClaudeCode, "idle")));
            assert_eq!(
                footer_lines(&view, &ui, width),
                vec![FOOTER_HINT.to_owned()],
                "{width} {tier:?}"
            );
            let (buffer, y) = footer_row(width, &ui, &scene);
            let cap_bg = ui.design().theme().color(RoleName::TextDim);
            assert!(
                (0..width).all(|x| buffer.cell((x, y)).is_none_or(|cell| cell.bg != cap_bg)),
                "{width} {tier:?}: plain draws no caps"
            );
        }
    }
}

// ------------------------------------------------------------------------------------------------
// `[list] animation = "off"` stills the refusal shake
// ------------------------------------------------------------------------------------------------

#[test]
fn p6_2_off_stills_the_refusal_shake() {
    for mode in [ThemeMode::Immersive, ThemeMode::Plain] {
        let mut ui = ui_of(mode, GlyphTier::Unicode);
        ui.set_animation(Animation::Off);
        ui.start_shake(id(HarnessKind::ClaudeCode, "idle"));
        assert!(
            ui.shake().is_none(),
            "{mode:?}: no card shake with animation off"
        );
        ui.start_header_shake(agentlemancer_core::domain::CryptId::new(
            std::path::PathBuf::from(PROJ),
        ));
        assert!(
            ui.shake().is_none(),
            "{mode:?}: no header shake with animation off"
        );
        // The control: on, the shake runs as today.
        let mut on = ui_of(mode, GlyphTier::Unicode);
        on.start_shake(id(HarnessKind::ClaudeCode, "idle"));
        assert!(
            on.shake().is_some(),
            "{mode:?}: the shake runs with animation on"
        );
    }
}

// ------------------------------------------------------------------------------------------------
// The footer is a stack in a fixed order, and caps every key it composes (D1)
// ------------------------------------------------------------------------------------------------

use agentlemancer_core::domain::CryptId;
use agentlemancer_core::plan::{Intent, Refusal, RefusalReason};
use agentlemancer_ui::handle_mouse;
use agentlemancer_ui::{ActionOutcome, ArmedSubject, MouseButton, MouseEvent, MouseEventKind};

const NOTICE_SUMMARY: &str = "tick trace unavailable";

/// Whether the clause is present, in `ADR-0054`'s order: notice, progress (the sweep's),
/// armed guidance, flash.
#[derive(Clone, Copy)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "One flag per clause the stack can hold; a mask names them."
)]
struct Present {
    notice: bool,
    sweep: bool,
    armed: bool,
    flash: bool,
}

impl Present {
    fn of(mask: u8) -> Self {
        Self {
            notice: mask & 1 != 0,
            sweep: mask & 2 != 0,
            armed: mask & 4 != 0,
            flash: mask & 8 != 0,
        }
    }
    fn count(self) -> usize {
        [self.notice, self.sweep, self.armed, self.flash]
            .into_iter()
            .filter(|present| *present)
            .count()
    }
}

/// A repository project (so `R` sweeps) titled `title`, with a notice when asked.
fn stack_scene(title: &str, notice: bool) -> Scene {
    let mut scene = world().into_repository(title);
    if notice {
        scene.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Action,
            summary: NOTICE_SUMMARY.to_owned(),
            detail: String::new(),
        });
    }
    scene
}

/// The UI with the asked clauses live: the sweep from `R` on the project's header, the armed
/// clause, a refusal's flash.
fn stack_ui(scene: &Scene, mode: ThemeMode, tier: GlyphTier, present: Present) -> UiState {
    let view = scene.view();
    let mut ui = ui_of(mode, tier);
    if present.sweep {
        ui.select(Selection::Crypt(CryptId::new(std::path::PathBuf::from(
            PROJ,
        ))));
        let outcome = handle_key(ch('R'), &mut ui, &view);
        assert!(
            !matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Act(_)),
            "R on a repository header: {outcome:?}"
        );
        assert!(ui.sweep().is_some(), "the control: the list is in sweep");
    }
    if present.armed {
        ui.arm(
            ArmedSubject::Card(id(HarnessKind::ClaudeCode, "idle")),
            "refactor",
            &[],
        );
        assert!(ui.armed().is_some(), "the control: a Card is armed");
    }
    if present.flash {
        let dead = id(HarnessKind::Opencode, "dead");
        ui.report(ActionOutcome::Refused(Refusal {
            refused: Intent::Jump { card: dead.clone() },
            reason: RefusalReason::CardIsDead {
                card: dead,
                title: "docs".to_owned(),
            },
        }));
        assert!(ui.flash().is_some(), "the control: a flash is up");
    }
    ui
}

/// The text of every line, joined: the stack's order is read from where each clause's marker sits.
fn joined(lines: &[String]) -> String {
    lines.join("\n")
}

#[test]
fn p6_2_footer_clauses_stack_in_the_briefs_order_and_none_hides_another() {
    // Every one of the 16 subsets of {notice, sweep progress, armed guidance, flash}: each present
    // clause is on screen, in ADR-0054's order (notice above progress above armed above flash), none
    // hides another (Arc 17: a notice never hides the armed clause; a notice is first, a flash
    // is still the newest thing said), the keys follow only when a line is left for them, the tip
    // only when nothing is said.
    for width in [40_u16, 92, 187] {
        for mask in 0_u8..16 {
            let present = Present::of(mask);
            let scene = stack_scene("proj", present.notice);
            let view = scene.view();
            let ui = stack_ui(&scene, ThemeMode::Immersive, GlyphTier::Unicode, present);
            let lines = footer_lines(&view, &ui, width);
            let text = joined(&lines);
            let context = format!("{width} cols, mask {mask:04b}:\n{text}");
            let flash_marks: Vec<String> = ui
                .flash()
                .map(|flash| {
                    [&flash.text.full, &flash.text.compact]
                        .into_iter()
                        .map(|words| words.chars().take(8).collect::<String>())
                        .collect()
                })
                .unwrap_or_default();
            let at = |marker: &str| text.find(marker);
            let flash_at = flash_marks.iter().filter_map(|mark| at(mark)).min();
            let found = [
                (present.notice, at(NOTICE_SUMMARY), "the notice"),
                (present.sweep, at("checked"), "the sweep's progress"),
                (present.armed, at("refactor"), "the armed guidance"),
                (present.flash, flash_at, "the flash"),
            ];
            let mut last = None;
            for (wanted, position, what) in found {
                assert_eq!(
                    position.is_some(),
                    wanted,
                    "{what} {} :\n{context}",
                    if wanted { "is on screen" } else { "is not" }
                );
                if let Some(position) = position {
                    assert!(
                        last.is_none_or(|before| before < position),
                        "{what} is below the clause the brief ranks under it:\n{context}"
                    );
                    last = Some(position);
                }
            }
            if present.notice {
                assert!(
                    lines[0].contains(NOTICE_SUMMARY),
                    "the notice is the first line:\n{context}"
                );
            }
            // Keys: below 92 only when nothing is said; from 92 while fewer than two lines are.
            let hint = lines.iter().any(|line| line == FOOTER_HINT);
            let said = lines
                .iter()
                .filter(|line| *line != FOOTER_HINT && !line.contains("tip: "))
                .count();
            let room = if width < 92 { said == 0 } else { said < 2 };
            assert_eq!(hint, room, "the keys' line:\n{context}");
            // A tip only when nothing at all is said.
            if mask != 0 {
                assert!(
                    lines.iter().all(|line| !line.contains("tip: ")),
                    "no tip under a message:\n{context}"
                );
            } else {
                assert_eq!(
                    lines.first().map(String::as_str),
                    Some(FOOTER_HINT),
                    "{context}"
                );
            }
            // One clause alone says exactly today's words (plain draws them in plain's vocabulary,
            // ADR-0051: immersive says `armed`, `Jump to`, `resurrect it` where plain says `picked`,
            // `go to`, `resume it`), line wraps aside.
            if present.count() == 1 {
                let today = footer_lines(
                    &view,
                    &stack_ui(&scene, ThemeMode::Plain, GlyphTier::Unicode, present),
                    width,
                );
                let said_lines: Vec<String> = lines
                    .iter()
                    .filter(|line| *line != FOOTER_HINT && !line.contains("tip: "))
                    .cloned()
                    .collect();
                assert_eq!(
                    words_of(&said_lines),
                    immersive_words(&words_of(&today)),
                    "one clause alone is today's footer:\n{context}"
                );
            }
            // Plain is today's in every case: one clause's message, never the stack.
            let plain = stack_ui(&scene, ThemeMode::Plain, GlyphTier::Unicode, present);
            assert!(
                footer_lines(&view, &plain, width)
                    .iter()
                    .all(|line| !line.contains("tip: ")),
                "plain draws no tip:\n{context}"
            );
        }
    }
}

#[test]
fn p6_2_keys_follow_a_message_from_92_columns() {
    // A one-line flash at 92 leaves the second line to the keys, drawn as caps; at 40 the message
    // has the one line, as today.
    let scene = stack_scene("proj", false);
    let view = scene.view();
    let only_flash = Present::of(8);
    let ui = stack_ui(&scene, ThemeMode::Immersive, GlyphTier::Unicode, only_flash);
    let mut one_line_somewhere = false;
    for width in [92_u16, 187] {
        let today = footer_lines(
            &view,
            &stack_ui(&scene, ThemeMode::Plain, GlyphTier::Unicode, only_flash),
            width,
        );
        let lines = footer_lines(&view, &ui, width);
        let message: Vec<String> = lines
            .iter()
            .filter(|line| *line != FOOTER_HINT)
            .cloned()
            .collect();
        assert_eq!(
            words_of(&message),
            immersive_words(&words_of(&today)),
            "{width}: the message is today's, in immersive's vocabulary"
        );
        if message.len() >= 2 {
            assert_eq!(
                lines, message,
                "{width}: a message that fills two lines leaves none for the keys"
            );
            continue;
        }
        one_line_somewhere = true;
        let mut expected = message.clone();
        expected.push(FOOTER_HINT.to_owned());
        assert_eq!(
            lines, expected,
            "{width}: the keys follow a one-line message"
        );
        let layout = frame_layout(&view, &ui, ratatui::layout::Rect::new(0, 0, width, 30));
        assert_eq!(
            layout.footer.height, 2,
            "the frame gives the footer both lines"
        );
        let buffer = frame(width, 30, &view, &ui);
        let cap_bg = ui.design().theme().color(RoleName::TextDim);
        let y = layout.footer.y + 1;
        let row: String = (0..width)
            .filter_map(|x| buffer.cell((x, y)))
            .map(ratatui::buffer::Cell::symbol)
            .collect();
        for keycap in ["j/k", "?", "q"] {
            let start = row
                .find(&format!("{keycap} "))
                .unwrap_or_else(|| panic!("the key {keycap} on the second line"));
            let first = row[..start].chars().count();
            assert_eq!(
                buffer
                    .cell((u16::try_from(first).unwrap(), y))
                    .map(|cell| cell.bg),
                Some(cap_bg),
                "{width}: {keycap} is a cap under a message"
            );
        }
    }
    assert!(
        one_line_somewhere,
        "the control: the refusal fits one line at 187 columns"
    );
    let narrow = footer_lines(&view, &ui, 40);
    assert!(
        narrow.iter().all(|line| line != FOOTER_HINT),
        "40 columns: the message has the line"
    );
}

#[test]
fn p6_2_the_sweeps_keys_are_caps_too() {
    // The footer composes keys in two places: the resting hint and the sweep's `space check · enter
    // delete · esc leave`. A project named after the keys is foreign text and never a cap: caps are
    // found by word ordinal from the end of the clause.
    let scene = stack_scene("esc space enter", false);
    let view = scene.view();
    let sweep = Present::of(2);
    for width in [187_u16, 92] {
        let ui = stack_ui(&scene, ThemeMode::Immersive, GlyphTier::Unicode, sweep);
        let lines = footer_lines(&view, &ui, width);
        let line = &lines[0];
        assert!(line.contains("checked"), "{width}: {line}");
        let layout = frame_layout(&view, &ui, ratatui::layout::Rect::new(0, 0, width, 30));
        let buffer = frame(width, 30, &view, &ui);
        let cap_bg = ui.design().theme().color(RoleName::TextDim);
        let bg_of = |byte: usize| {
            let column = u16::try_from(line[..byte].chars().count()).unwrap();
            buffer.cell((column, layout.footer.y)).map(|cell| cell.bg)
        };
        for key in ["space", "enter", "esc"] {
            let at = line.rfind(key).unwrap_or_else(|| panic!("{key} in {line}"));
            assert_eq!(
                bg_of(at),
                Some(cap_bg),
                "{width}: the key {key} is a cap in {line:?}"
            );
            let named = line.find(key).unwrap();
            assert_ne!(
                bg_of(named),
                Some(cap_bg),
                "{width}: the word {key} in the project's name is not a cap in {line:?}"
            );
        }
        for label in ["check", "delete", "leave"] {
            if let Some(at) = line.rfind(label) {
                assert_ne!(
                    bg_of(at),
                    Some(cap_bg),
                    "{width}: {label} is a label, not a cap"
                );
            }
        }
    }
    // Ascii brackets them, like the resting hint's.
    let ui = stack_ui(&scene, ThemeMode::Immersive, GlyphTier::Ascii, sweep);
    let lines = footer_lines(&view, &ui, 187);
    let line = &lines[0];
    let at = |cap: &str| line.rfind(cap).unwrap_or_else(|| panic!("{cap} in {line}"));
    let (space, enter, esc) = (at("[space]"), at("[enter]"), at("[esc]"));
    assert!(space < enter && enter < esc, "{line}");
    // Plain is today's: no brackets, no caps.
    let plain = stack_ui(&scene, ThemeMode::Plain, GlyphTier::Unicode, sweep);
    let today = footer_lines(&view, &plain, 187);
    assert!(!today[0].contains('['), "{}", today[0]);
}

// ------------------------------------------------------------------------------------------------
// The startup policy is an allowlist (D3)
// ------------------------------------------------------------------------------------------------

/// Every key a terminal can send, with the modifiers a terminal sends.
fn every_key() -> Vec<KeyEvent> {
    let mut keys = Vec::new();
    for c in (0x20_u8..0x7f).map(char::from) {
        keys.push(ch(c));
        keys.push(KeyEvent::new(KeyCode::Char(c), KeyModifiers::SHIFT));
        if c.is_ascii_alphabetic() {
            keys.push(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
            keys.push(KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT));
        }
    }
    for code in [
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Esc,
    ] {
        keys.push(key(code));
    }
    for n in 1..=12 {
        keys.push(key(KeyCode::F(n)));
    }
    keys
}

/// The one list of keys that pass while the first gather is awaited: quit, help, escape and the
/// navigation keys. Nothing else has a world effect to be let through.
fn passes(pressed: KeyEvent) -> bool {
    let bare = pressed.modifiers.is_empty();
    match pressed.code {
        KeyCode::Char('c') => pressed.modifiers == KeyModifiers::CONTROL,
        KeyCode::Char('?') => bare || pressed.modifiers == KeyModifiers::SHIFT,
        KeyCode::Char('q' | 'j' | 'k')
        | KeyCode::Esc
        | KeyCode::Left
        | KeyCode::Right
        | KeyCode::Up
        | KeyCode::Down
        | KeyCode::Home
        | KeyCode::End
        | KeyCode::PageUp
        | KeyCode::PageDown => bare,
        _ => false,
    }
}

#[test]
fn p6_2_only_allowlisted_keys_pass_on_the_title_screen() {
    // Every key, on a world with Cards and on the empty one, from every kind of selection: a key
    // that is not on the list says `Still reading Sessions` and changes nothing — no overlay, no
    // arming, no sweep, no selection, nothing emitted (`Act`, `Spellbook`, `CreateWorktree`,
    // `DesignatePortal` and `SurveySweep` are all unreachable); a key on the list is never any of them
    // and opens no overlay but help.
    let worlds = [world().into_repository("proj"), Scene::empty()];
    let selections = [
        None,
        Some(Selection::Card(id(HarnessKind::Opencode, "dead"))),
        Some(Selection::Card(id(HarnessKind::Omp, "busy"))),
        Some(Selection::Crypt(CryptId::new(std::path::PathBuf::from(
            PROJ,
        )))),
        Some(Selection::Chamber(
            agentlemancer_core::domain::ChamberId::new(std::path::PathBuf::from(FEAT)),
        )),
    ];
    let mut refused = 0;
    for scene in &worlds {
        let view = scene.view();
        for selection in &selections {
            for pressed in every_key() {
                let mut held = awaiting(immersive());
                if let Some(selection) = selection {
                    held.select(selection.clone());
                }
                let before = held.selection().cloned();
                let outcome = handle_key(pressed, &mut held, &view);
                let context = format!("{pressed:?} on {selection:?}");
                if passes(pressed) {
                    assert!(
                        matches!(
                            outcome,
                            KeyOutcome::Handled | KeyOutcome::Ignored | KeyOutcome::Quit
                        ),
                        "{context}: {outcome:?}"
                    );
                    assert!(
                        matches!(held.overlay(), Overlay::None | Overlay::Help),
                        "{context}: opens an overlay that is not help"
                    );
                } else {
                    refused += 1;
                    assert_eq!(outcome, KeyOutcome::Handled, "{context}");
                    assert_eq!(
                        held.flash().map(|flash| flash.text.full.as_str()),
                        Some(STILL_READING),
                        "{context}"
                    );
                    assert!(
                        matches!(held.overlay(), Overlay::None),
                        "{context}: an overlay"
                    );
                    assert!(held.armed().is_none(), "{context}: armed");
                    assert!(held.sweep().is_none(), "{context}: in sweep");
                    assert_eq!(held.selection().cloned(), before, "{context}: selected");
                }
            }
        }
    }
    assert!(
        refused > 1_000,
        "the control: the sweep covered the keyboard ({refused})"
    );
    // Under help, today's handler: still nothing that reaches the world.
    let scene = world().into_repository("proj");
    let view = scene.view();
    let mut held = awaiting(immersive());
    assert_eq!(handle_key(ch('?'), &mut held, &view), KeyOutcome::Handled);
    for pressed in every_key() {
        let mut under_help = held.clone();
        let outcome = handle_key(pressed, &mut under_help, &view);
        assert!(
            matches!(
                outcome,
                KeyOutcome::Handled | KeyOutcome::Ignored | KeyOutcome::Quit
            ),
            "{pressed:?} under help: {outcome:?}"
        );
    }
}

#[test]
fn p6_2_the_title_screen_ignores_the_mouse() {
    let scene = world();
    let view = scene.view();
    for (width, height) in [(40_u16, 24_u16), (92, 30)] {
        let mut clicks_that_do_something_in_plain = 0;
        for kind in [
            MouseEventKind::Down(MouseButton::Left),
            MouseEventKind::Down(MouseButton::Right),
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::ScrollDown,
            MouseEventKind::ScrollUp,
        ] {
            for row in 0..height {
                for column in (0..width).step_by(3) {
                    let event = MouseEvent {
                        kind,
                        column,
                        row,
                        modifiers: KeyModifiers::NONE,
                    };
                    let mut held = awaiting(immersive());
                    let outcome = handle_mouse(event, &mut held, &view, width, height);
                    assert_eq!(
                        outcome,
                        KeyOutcome::Ignored,
                        "{kind:?} at ({column},{row}) on {width}x{height}"
                    );
                    assert!(held.selection().is_none() && held.armed().is_none());
                    assert!(held.flash().is_none() && matches!(held.overlay(), Overlay::None));
                    // The control: plain's startup is today's, and a click there reaches the list.
                    let mut plain = awaiting(ui_of(ThemeMode::Plain, GlyphTier::Unicode));
                    if handle_mouse(event, &mut plain, &view, width, height) != KeyOutcome::Ignored
                    {
                        clicks_that_do_something_in_plain += 1;
                    }
                }
            }
        }
        assert!(
            clicks_that_do_something_in_plain > 0,
            "{width}x{height}: the control — the mouse reaches the list when the title is not drawn"
        );
    }
}
