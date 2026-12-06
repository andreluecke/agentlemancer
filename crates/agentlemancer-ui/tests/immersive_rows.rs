//! Arc 20 slice 4, acceptance A2 (P4.2) and A4 (P4.4): the list's rows in the **plain** and
//! the **immersive** theme mode (ADR-0051) at 40, 92 and
//! 187 columns and every cut between the layouts (79/80, 92/93, 104/105, 124/125).
//!
//! Each test draws real frames through [`draw`] into a `TestBackend` and reads the cells back, and
//! resolves rows through the frame's own layout ([`frame_at`]) — what a terminal shows and what a
//! click lands on:
//!
//! - the attention sections' gaps (both themes): one blank line between NEEDS YOU and WORKING, one
//!   before the divider, none with a section alone before it, none without sections, never a row;
//! - a click on a gap and `j`/`k` across one change nothing / never stop there;
//! - the tinted bar under an immersive section header; plain's header unchanged;
//! - the `!`/`?` quest markers beside the glyph on both copies, immersive only, the right-anchored
//!   columns untouched;
//! - the static glow (no frame demand, the same frame at two clocks), its edge and its tint cell;
//! - the vitals on the grown second line in both vocabularies, whole pieces and `… I`;
//! - S without changed-line counts, M with them;
//! - the plain detail pane's ledger facts;
//! - ascii frames 7-bit, every meaning in symbols alone (`NO_COLOR`), the AA floor on the new grounds.
//!
//! This file imports the slice's new API (`ThemeMode`, `UiState::set_mode`,
//! `Quest::{Waiting, Done}` with `GlyphTier::quest`, `Structure::GlowEdge`): it compiles once they exist.

#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "A test's missing cell or row is its failure; the walks over widths, tiers and modes are each one test."
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, Location, SessionId, StateReason, TickId, Timestamp,
    TrackingState, TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{
    BranchName, ChamberFacts, FolderPresence, GitAnswer, GitFailure, Oid, PushedRemote, RemoteName,
};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneEpoch, LedgerAnswer, LedgerBook, LedgerFacts, LedgerReading,
    LedgerRequestId, ModelName, Reason, SourceGeneration, Sourced, Span, Tokens, Usd, Validity,
};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::{LIST_CAP, frame_at, split_list_column};
use agentlemancer_ui::theme::roles::{AA_FLOOR, RULE_FLOOR, Rgb, contrast};
use agentlemancer_ui::{
    Animation, CatalogView, CockpitFacts, Design, GlyphTier, Glyphs, KeyCode, KeyEvent,
    KeyModifiers, KeyOutcome, ListChoices, MouseButton, MouseEvent, MouseEventKind, Notices,
    PaneFocus, PerState, Quest, RoleName, Row, Section, Sections, Selection, StateSince, Structure,
    ThemeChoice, ThemeMode, UiState, UiView, draw, handle_key, handle_mouse, load_design, rows,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const FEAT: &str = "/w/proj-feat";

/// The operator's widths and every cut between the layouts (P4.2).
const WIDTHS: [u16; 10] = [40, 79, 80, 92, 93, 104, 105, 124, 125, 187];

/// Tall enough for every row of every scene here, with the footer below.
const HEIGHT: u16 = 32;

const MODES: [ThemeMode; 2] = [ThemeMode::Plain, ThemeMode::Immersive];
const TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

fn id(harness: HarnessKind, session: &str) -> CardId {
    CardId {
        harness,
        session: SessionId::new(session.to_owned()),
    }
}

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
fn unknown() -> CardId {
    id(HarnessKind::Omp, "unknown")
}
fn dead() -> CardId {
    id(HarnessKind::Opencode, "dead")
}

fn card(id: CardId, state: CardState, title: &str) -> Card {
    Card {
        id,
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(PROJ),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn chamber(path: &str, main: bool, short: &str, cards: &[CardId]) -> Chamber {
    let id = PathBuf::from(path);
    Chamber {
        short: short.to_owned(),
        title: id
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id: ChamberId::new(id),
        branch: None,
        main,
        tree: TreeKind::Working,
        folder: GitAnswer::NotAsked,
        hidden: false,
        created: GitAnswer::NotAsked,
        head: GitAnswer::NotAsked,
        locked: GitAnswer::NotAsked,
        prunable: GitAnswer::NotAsked,
        listing: ListingProvenance::Resolved,
        location: GitAnswer::NotAsked,
        upstream: GitAnswer::NotAsked,
        facts: ChamberFacts::not_asked(),
        cards: cards.to_vec(),
        places: Vec::new(),
    }
}

fn tracking() -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    })
}

/// The owned inputs of a frame.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
    cockpit: CockpitFacts,
}

impl Scene {
    /// One project, `proj`: its main checkout and the linked worktree `feat`, holding `cards`
    /// where `placement` says (`true`: the main checkout).
    fn new(cards: Vec<(Card, bool)>) -> Self {
        let in_place = |main: bool| -> Vec<CardId> {
            cards
                .iter()
                .filter(|(_, at)| *at == main)
                .map(|(card, _)| card.id.clone())
                .collect()
        };
        let (main, feat) = (in_place(true), in_place(false));
        let cards: Vec<Card> = cards.into_iter().map(|(card, _)| card).collect();
        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: vec![Crypt {
                    id: CryptId::new(PathBuf::from(PROJ)),
                    title: "proj".to_owned(),
                    cards: cards.iter().map(|card| card.id.clone()).collect(),
                    kind: CryptKind::Folder,
                    hidden: false,
                    chambers: vec![
                        chamber(PROJ, true, "main", &main),
                        chamber(FEAT, false, "feat", &feat),
                    ],
                }],
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: tracking(),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
            cockpit: CockpitFacts::EMPTY,
        }
    }

    fn view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &[],
            own_pane: None,
            occupants: &[],
            since: &self.since,
            now: None,
            cockpit: &self.cockpit,
        }
    }
}

/// Every state once: Waiting (cc, permission), Busy (om) and Dead (oc) in `feat`; Done (oc), Idle
/// (cc) and Unknown (om) in the main checkout.
fn estate() -> Scene {
    Scene::new(vec![
        (
            Card {
                cause: Some(Cause::Permission),
                ..card(waiting(), CardState::Waiting, "answer the prompt")
            },
            false,
        ),
        (card(done(), CardState::Done, "ship the notes"), true),
        (card(busy(), CardState::Busy, "refactor the parser"), false),
        (card(idle(), CardState::Idle, "tidy up"), true),
        (
            Card {
                reason: StateReason::NeverSignalled,
                ..card(unknown(), CardState::Unknown, "silent one")
            },
            true,
        ),
        (card(dead(), CardState::Dead, "old spike"), false),
    ])
}

/// [`estate`] with the attention states replaced: `needs` keeps Waiting and Done, `working` keeps
/// Busy; what is dropped reads Idle.
fn estate_with(needs: bool, working: bool) -> Scene {
    let mut scene = estate();
    for found in &mut scene.derived.cards {
        let keep = match found.state {
            CardState::Waiting | CardState::Done => needs,
            CardState::Busy => working,
            CardState::Idle | CardState::Unknown | CardState::Dead => true,
        };
        if !keep {
            found.state = CardState::Idle;
            found.cause = None;
        }
    }
    scene
}

fn ui_of(mode: ThemeMode, tier: GlyphTier, per_state: PerState) -> UiState {
    ui_in(
        mode,
        Design::new(
            agentlemancer_ui::theme::load::built_in(),
            Glyphs::new(tier, per_state),
        ),
    )
}

fn ui_in(mode: ThemeMode, design: Design) -> UiState {
    let mut ui = UiState::with_design(design);
    ui.set_mode(mode);
    ui
}

fn unicode(mode: ThemeMode) -> UiState {
    ui_of(mode, GlyphTier::Unicode, PerState::Distinct)
}

fn frame(width: u16, view: &UiView<'_>, ui: &UiState) -> Buffer {
    let mut terminal = match Terminal::new(TestBackend::new(width, HEIGHT)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    terminal.backend().buffer().clone()
}

/// The cells `[x, x + len)` of line `y`, joined.
fn cells(buffer: &Buffer, x: u16, y: u16, len: u16) -> String {
    (x..x + len)
        .map(|column| buffer.cell((column, y)).map_or(" ", |cell| cell.symbol()))
        .collect()
}

fn list_width(width: u16) -> u16 {
    width.min(LIST_CAP)
}

/// Line `y`'s list column, trailing blanks trimmed.
fn list_line(buffer: &Buffer, width: u16, y: u16) -> String {
    let line = cells(buffer, 0, y, width);
    split_list_column(&line, list_width(width))
        .0
        .trim_end()
        .to_owned()
}

/// Every placed row of the frame: the row, its first line and its lines.
fn placed(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<(Row, u16, u16)> {
    frame_at(view, ui, width, HEIGHT)
        .list
        .placed
        .iter()
        .map(|placed| (placed.row.clone(), placed.y, placed.lines))
        .collect()
}

fn y_of(placed: &[(Row, u16, u16)], wanted: &dyn Fn(&Row) -> bool) -> Option<u16> {
    placed
        .iter()
        .find(|(row, _, _)| wanted(row))
        .map(|(_, y, _)| *y)
}

fn is_header(section: Section) -> impl Fn(&Row) -> bool {
    move |row| matches!(row, Row::SectionHeader { section: found, .. } if *found == section)
}

fn is_divider(row: &Row) -> bool {
    matches!(row, Row::Divider)
}

fn attention(card: CardId, section: Section) -> Row {
    Row::AttentionCard { card, section }
}

/// The lines between consecutive placed rows that no row covers: the gaps, by the line they are on.
fn gaps(placed: &[(Row, u16, u16)]) -> Vec<u16> {
    placed
        .windows(2)
        .flat_map(|pair| {
            let (_, y, lines) = &pair[0];
            let (_, next, _) = &pair[1];
            (y + lines)..*next
        })
        .collect()
}

fn mode_name(mode: ThemeMode) -> &'static str {
    match mode {
        ThemeMode::Plain => "plain",
        ThemeMode::Immersive => "immersive",
    }
}

fn rgb(color: Color) -> Rgb {
    match color {
        Color::Rgb(red, green, blue) => Rgb::new(red, green, blue),
        other => panic!("the shipped themes draw truecolour, found {other:?}"),
    }
}

fn select(ui: &mut UiState, selection: Selection) {
    ui.select(selection);
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

// ---- the gaps (both themes) -----------------------------------------------------------------

#[test]
fn p4_2_both_sections_are_spaced_by_one_gap_and_one_before_the_divider_in_both_themes() {
    let scene = estate();
    let view = scene.view();
    for mode in MODES {
        let ui = unicode(mode);
        for width in WIDTHS {
            let context = format!("{} at {width}", mode_name(mode));
            let placed = placed(&view, &ui, width);
            let working = y_of(&placed, &is_header(Section::Working))
                .unwrap_or_else(|| panic!("{context}: WORKING is drawn: {placed:?}"));
            let divider = y_of(&placed, &is_divider)
                .unwrap_or_else(|| panic!("{context}: the divider is drawn: {placed:?}"));
            assert_eq!(
                gaps(&placed),
                vec![working - 1, divider - 1],
                "{context}: exactly the gap before WORKING and the one before the divider"
            );
            let buffer = frame(width, &view, &ui);
            for gap in [working - 1, divider - 1] {
                assert_eq!(
                    list_line(&buffer, width, gap),
                    "",
                    "{context}: the gap at line {gap} is blank"
                );
            }
        }
    }
}

#[test]
fn p4_2_a_section_alone_has_only_the_gap_before_the_divider_and_none_has_no_gap() {
    for (needs, working, label) in [
        (true, false, "NEEDS YOU alone"),
        (false, true, "WORKING alone"),
        (false, false, "no section"),
    ] {
        let scene = estate_with(needs, working);
        let view = scene.view();
        for mode in MODES {
            let ui = unicode(mode);
            for width in WIDTHS {
                let context = format!("{label}, {} at {width}", mode_name(mode));
                let placed = placed(&view, &ui, width);
                if let Some(divider) = y_of(&placed, &is_divider) {
                    assert!(needs || working, "{context}: no divider without a section");
                    assert_eq!(gaps(&placed), vec![divider - 1], "{context}");
                } else {
                    assert!(!needs && !working, "{context}: a section has its divider");
                    assert_eq!(gaps(&placed), Vec::<u16>::new(), "{context}: no gap");
                    assert!(
                        !placed
                            .iter()
                            .any(|(row, _, _)| matches!(row, Row::SectionHeader { .. })),
                        "{context}: no header"
                    );
                }
            }
        }
    }
}

#[test]
fn p4_2_hidden_sections_draw_no_header_no_gap_and_no_divider() {
    let scene = estate();
    let view = scene.view();
    for mode in MODES {
        let mut ui = unicode(mode);
        ui.set_sections(Sections::Hidden);
        for width in WIDTHS {
            let placed = placed(&view, &ui, width);
            let context = format!("{} at {width}", mode_name(mode));
            assert_eq!(gaps(&placed), Vec::<u16>::new(), "{context}");
            assert!(
                !placed.iter().any(|(row, _, _)| matches!(
                    row,
                    Row::SectionHeader { .. } | Row::Divider | Row::AttentionCard { .. }
                )),
                "{context}: {placed:?}"
            );
        }
    }
}

#[test]
fn p4_2_a_gap_is_no_target_for_a_click_or_a_step() {
    let scene = estate();
    let view = scene.view();
    for mode in MODES {
        for width in [40, 92, 187] {
            let context = format!("{} at {width}", mode_name(mode));
            let mut ui = unicode(mode);
            ui.set_frame_size(width, HEIGHT);
            select(&mut ui, Selection::Card(idle()));
            let placed = placed(&view, &ui, width);
            for gap in gaps(&placed) {
                for column in [0, 1, 5, list_width(width) - 1] {
                    let before = ui.clone();
                    let outcome =
                        handle_mouse(left_click(column, gap), &mut ui, &view, width, HEIGHT);
                    assert!(
                        matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Handled),
                        "{context}: a click on the gap at ({column}, {gap}) emits nothing: \
                         {outcome:?}"
                    );
                    assert_eq!(ui, before, "{context}: a click on a gap changes nothing");
                }
            }
            // `j` from the last NEEDS YOU row lands on the WORKING row, `k` back: never on a gap.
            select(&mut ui, Selection::Attention(done(), Section::NeedsYou));
            assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
            assert_eq!(
                ui.selection(),
                Some(&Selection::Attention(busy(), Section::Working)),
                "{context}"
            );
            assert_eq!(handle_key(key('k'), &mut ui, &view), KeyOutcome::Handled);
            assert_eq!(
                ui.selection(),
                Some(&Selection::Attention(done(), Section::NeedsYou)),
                "{context}"
            );
        }
    }
}

// ---- section headers ------------------------------------------------------------------------

#[test]
fn p4_2_only_the_immersive_header_is_a_tinted_bar_and_plains_is_todays() {
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    for width in WIDTHS {
        let list = list_width(width);
        for (section, word, plain_role, immersive_role, count) in [
            (
                Section::NeedsYou,
                "NEEDS YOU",
                RoleName::StateWaiting,
                RoleName::StateWaiting,
                2,
            ),
            (
                Section::Working,
                "WORKING",
                RoleName::TextDim,
                RoleName::TextSecondary,
                1,
            ),
        ] {
            // Plain: today's header — the word and the count from column 0, bold in its role, no
            // background anywhere on the line.
            let ui = unicode(ThemeMode::Plain);
            let buffer = frame(width, &view, &ui);
            let y = y_of(&placed(&view, &ui, width), &is_header(section)).unwrap();
            let text = format!("{word} {count}");
            assert_eq!(
                cells(&buffer, 0, y, display(&text)),
                text,
                "plain at {width}"
            );
            for x in 0..list {
                let cell = buffer.cell((x, y)).unwrap();
                assert_eq!(cell.bg, Color::Reset, "plain at {width}: no bar at {x}");
            }
            let first = buffer.cell((0, y)).unwrap();
            assert_eq!(first.fg, theme.color(plain_role), "plain at {width}");
            assert!(first.modifier.contains(Modifier::BOLD), "plain at {width}");

            // Immersive: one tint across the whole line, the words and count from column 1.
            let ui = unicode(ThemeMode::Immersive);
            let buffer = frame(width, &view, &ui);
            let y = y_of(&placed(&view, &ui, width), &is_header(section)).unwrap();
            let text = format!("{word} · {count}");
            assert_eq!(
                cells(&buffer, 0, y, display(&text) + 1),
                format!(" {text}"),
                "immersive at {width}"
            );
            let bar = buffer.cell((0, y)).unwrap().bg;
            assert_ne!(bar, Color::Reset, "immersive at {width}: a bar");
            assert_ne!(
                bar,
                theme.color(RoleName::SurfaceBase),
                "immersive at {width}: tinted"
            );
            for x in 0..list {
                assert_eq!(
                    buffer.cell((x, y)).unwrap().bg,
                    bar,
                    "immersive at {width}: one tint across the line, at {x}"
                );
            }
            let word_cell = buffer.cell((1, y)).unwrap();
            assert_eq!(
                word_cell.fg,
                theme.color(immersive_role),
                "immersive at {width}"
            );
            assert!(
                word_cell.modifier.contains(Modifier::BOLD),
                "immersive at {width}"
            );
        }
    }
}

fn display(text: &str) -> u16 {
    agentlemancer_ui::render::display_cells(text)
}

// ---- the quest marker in the glyph's cell (I23) and Unknown's glyph (I27) ----------------------
//
// EDITED (Arc 20 slice 5; rulings I23, I27): the slice-4 tests
// `p4_2_immersive_markers_sit_beside_the_glyph_on_both_copies_and_plain_has_none`,
// `p4_2_the_marker_moves_only_the_title_every_right_anchored_column_stays` and
// `p4_4_per_state_false_keeps_the_markers_and_the_state_words` pinned the marker cell I23 removed;
// they follow the ruling here with the same subjects and strength.

/// The glyph an agent row draws for `state` in `mode`: immersive Waiting `!`.
fn row_glyph(mode: ThemeMode, tier: GlyphTier, state: CardState) -> &'static str {
    match (mode, state) {
        (ThemeMode::Immersive, CardState::Waiting) => "!",
        _ => tier.state(state),
    }
}

#[test]
fn p5_a4_immersive_waiting_draws_its_marker_in_the_glyphs_cell_and_done_keeps_its_check() {
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        assert_eq!(tier.quest(Quest::Waiting), "!", "{}", tier.key());
        assert_eq!(
            tier.state(CardState::Done),
            match tier {
                GlyphTier::Unicode => "✓",
                GlyphTier::NerdFont => "\u{f00c}",
                GlyphTier::Ascii => "+",
            },
            "{}: Done keeps its check",
            tier.key()
        );
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            for mode in MODES {
                let ui = ui_of(mode, tier, PerState::Distinct);
                let buffer = frame(width, &view, &ui);
                let placed = placed(&view, &ui, width);
                for (found, state, title) in [
                    (waiting(), CardState::Waiting, "answer the prompt"),
                    (done(), CardState::Done, "ship the notes"),
                    (busy(), CardState::Busy, "refactor the parser"),
                    (idle(), CardState::Idle, "tidy up"),
                    (unknown(), CardState::Unknown, "silent one"),
                    (dead(), CardState::Dead, "old spike"),
                ] {
                    let glyph = row_glyph(mode, tier, state);
                    let agent_y = y_of(
                        &placed,
                        &|row: &Row| matches!(row, Row::Card { card } if *card == found),
                    )
                    .unwrap_or_else(|| panic!("{context}: {title}'s agent row"));
                    // Today's lead in both modes: the glyph at column 5, the title at 7. Immersive
                    // M's bar and gold (I24) leave an agent row's title column 80 − 7 − 15 − 11 −
                    // 24 − 5 = 18 cells at width 80, 17 beside the separating blank: a longer
                    // title is cut there to its first 16 cells and the tier's own
                    // truncation mark. Every other width, and plain at 80, holds the title whole.
                    let cut = mode == ThemeMode::Immersive && width == 80 && display(title) > 17;
                    let drawn = if cut {
                        let head: String = title.chars().take(16).collect();
                        format!("{head}{}", tier.structure(Structure::Truncate))
                    } else {
                        title.to_owned()
                    };
                    assert_eq!(
                        cells(&buffer, 5, agent_y, 2 + display(&drawn)),
                        format!("{glyph} {drawn}"),
                        "{context}: {} agent row of {title}",
                        mode_name(mode)
                    );
                    if cut {
                        assert_eq!(
                            cells(&buffer, 5 + 2 + display(&drawn), agent_y, 1),
                            " ",
                            "{context}: the cut title ends at its column's blank"
                        );
                    }
                    if let Some(y) = y_of(
                        &placed,
                        &|row: &Row| matches!(row, Row::AttentionCard { card, .. } if *card == found),
                    ) {
                        // Today's lead in both modes: the glyph at column 1, the title at 3.
                        assert_eq!(
                            cells(&buffer, 0, y, 3 + display(title)),
                            format!(" {glyph} {title}"),
                            "{context}: {} attention row of {title}",
                            mode_name(mode)
                        );
                    }
                }
                // No `?` marker anywhere: a Done row's cell right of its glyph is a blank, in
                // both copies.
                for (row, y, _) in &placed {
                    let (glyph_x, card) = match row {
                        Row::AttentionCard { card, .. } => (1, card),
                        Row::Card { card } => (5, card),
                        _ => continue,
                    };
                    if *card == done() {
                        assert_eq!(
                            cells(&buffer, glyph_x + 1, *y, 1),
                            " ",
                            "{context} {}: no marker beside Done's check",
                            mode_name(mode)
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn p5_a4_titles_sit_at_todays_column_in_both_modes_and_the_age_and_reason_columns_stay() {
    let scene = estate();
    let view = scene.view();
    for width in WIDTHS {
        let list = list_width(width);
        let plain = unicode(ThemeMode::Plain);
        let immersive = unicode(ThemeMode::Immersive);
        let (pb, ib) = (frame(width, &view, &plain), frame(width, &view, &immersive));
        let (pp, ip) = (
            placed(&view, &plain, width),
            placed(&view, &immersive, width),
        );
        for (row, title) in [
            (attention(waiting(), Section::NeedsYou), "answer the prompt"),
            (attention(done(), Section::NeedsYou), "ship the notes"),
            (attention(busy(), Section::Working), "refactor the parser"),
            (Row::Card { card: idle() }, "tidy up"),
            (Row::Card { card: dead() }, "old spike"),
        ] {
            let py = y_of(&pp, &|found: &Row| *found == row).unwrap();
            let iy = y_of(&ip, &|found: &Row| *found == row).unwrap();
            let lead = if matches!(row, Row::AttentionCard { .. }) {
                3
            } else {
                7
            };
            let room = display(title).min(list.saturating_sub(lead + 5 + 1));
            assert_eq!(
                cells(&ib, lead, iy, room),
                cells(&pb, lead, py, room),
                "at {width}: {row:?}'s title starts at today's column in both modes"
            );
            // The age (5) and, in M, the reason (24): the blocks I24 leaves where they were.
            let fixed = if width < 80 { 5 } else { 5 + 24 }.min(list);
            assert_eq!(
                cells(&pb, list - fixed, py, fixed),
                cells(&ib, list - fixed, iy, fixed),
                "at {width}: {row:?}'s age and reason columns are the same in both modes"
            );
        }
    }
}

#[test]
fn p5_a4_per_state_false_keeps_waitings_marker_and_every_state_word() {
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        for width in [40, 92, 187] {
            let ui = ui_of(ThemeMode::Immersive, tier, PerState::OneShape);
            let buffer = frame(width, &view, &ui);
            let placed = placed(&view, &ui, width);
            for (found, glyph, word) in [
                (waiting(), "!", "Waiting"),
                (done(), tier.state(CardState::Idle), "Done"),
            ] {
                let y = y_of(
                    &placed,
                    &|row: &Row| matches!(row, Row::AttentionCard { card, .. } if *card == found),
                )
                .unwrap();
                assert_eq!(
                    cells(&buffer, 1, y, 1),
                    glyph,
                    "{} at {width}: {word}'s glyph cell",
                    tier.key()
                );
                assert!(
                    list_line(&buffer, width, y).contains(word),
                    "{} at {width}: the state word stays under per_state = false",
                    tier.key()
                );
            }
        }
    }
}

#[test]
fn p5_a4_unknown_is_a_dotted_circle_in_nerdfont_and_a_dash_in_ascii_in_both_modes() {
    assert_eq!(GlyphTier::Unicode.state(CardState::Unknown), "◌");
    assert_eq!(GlyphTier::NerdFont.state(CardState::Unknown), "◌");
    assert_eq!(GlyphTier::Ascii.state(CardState::Unknown), "-");
    let scene = estate();
    let view = scene.view();
    for (tier, glyph) in [
        (GlyphTier::Unicode, "◌"),
        (GlyphTier::NerdFont, "◌"),
        (GlyphTier::Ascii, "-"),
    ] {
        for mode in MODES {
            for width in [40, 92, 187] {
                let ui = ui_of(mode, tier, PerState::Distinct);
                let buffer = frame(width, &view, &ui);
                let y = y_of(
                    &placed(&view, &ui, width),
                    &|row: &Row| matches!(row, Row::Card { card } if *card == unknown()),
                )
                .unwrap();
                assert_eq!(
                    cells(&buffer, 5, y, 1),
                    glyph,
                    "{} {} at {width}: Unknown's glyph",
                    tier.key(),
                    mode_name(mode)
                );
            }
        }
    }
}

// ---- the static glow ------------------------------------------------------------------------

/// A scene that animates nothing by itself: no NEEDS YOU, no Busy agent, no sweep.
fn still_scene() -> Scene {
    estate_with(false, false)
}

#[test]
fn p4_2_the_glow_is_static_and_asks_for_no_frame() {
    let scene = still_scene();
    let view = scene.view();
    for animation in [Animation::On, Animation::Off] {
        for width in [40, 92, 187] {
            let mut ui = unicode(ThemeMode::Immersive);
            ui.set_animation(animation);
            select(&mut ui, Selection::Card(idle()));
            let all = rows(&view, ListChoices::default());
            assert!(
                !ui.animating(&all, view.derived),
                "{animation:?} at {width}: the glow asks for no frame"
            );
            ui.set_clock(Timestamp::new(1_000));
            let first = frame(width, &view, &ui);
            ui.set_clock(Timestamp::new(987_654));
            let later = frame(width, &view, &ui);
            assert_eq!(
                first, later,
                "{animation:?} at {width}: the same frame at two clocks"
            );
        }
    }
}

#[test]
fn p4_2_the_glow_fades_from_its_edge_through_the_tint_and_only_while_focused_and_unarmed() {
    let scene = still_scene();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    let tint = theme.color(RoleName::SurfaceSelection);
    for width in WIDTHS {
        let list = list_width(width);
        let k = list * 35 / 100;
        for tier in TIERS {
            let context = format!("{} at {width}", tier.key());
            // Immersive, focused: the edge shape, a brighter start, the tint at 35 %, a fade.
            let mut ui = ui_of(ThemeMode::Immersive, tier, PerState::Distinct);
            select(&mut ui, Selection::Card(idle()));
            let buffer = frame(width, &view, &ui);
            let y = y_of(&placed(&view, &ui, width), &|row: &Row| {
                *row == Row::Card { card: idle() }
            })
            .unwrap();
            let edge = buffer.cell((0, y)).unwrap();
            assert_eq!(
                edge.symbol(),
                tier.structure(Structure::GlowEdge),
                "{context}"
            );
            assert_eq!(edge.fg, theme.color(RoleName::RoleFacet), "{context}");
            assert_eq!(
                buffer.cell((k, y)).unwrap().bg,
                tint,
                "{context}: the tint at 35 %"
            );
            assert_ne!(
                buffer.cell((1, y)).unwrap().bg,
                tint,
                "{context}: brighter at the edge"
            );
            assert_ne!(
                buffer.cell((list - 1, y)).unwrap().bg,
                tint,
                "{context}: faded at the end"
            );
            // Plain: today's flat tint, cell 0 blank.
            let mut plain = ui_of(ThemeMode::Plain, tier, PerState::Distinct);
            select(&mut plain, Selection::Card(idle()));
            let buffer = frame(width, &view, &plain);
            assert_eq!(cells(&buffer, 0, y, 1), " ", "{context}: plain has no edge");
            for x in 0..list {
                assert_eq!(
                    buffer.cell((x, y)).unwrap().bg,
                    tint,
                    "{context}: plain at {x}"
                );
            }
            // Unfocused: the flat idle tint, no edge.
            ui.set_focus(PaneFocus::Unfocused);
            let buffer = frame(width, &view, &ui);
            assert_eq!(
                cells(&buffer, 0, y, 1),
                " ",
                "{context}: unfocused has no edge"
            );
            let idle_tint = theme.color(RoleName::SurfaceSelectionIdle);
            for x in 0..list {
                assert_eq!(
                    buffer.cell((x, y)).unwrap().bg,
                    idle_tint,
                    "{context}: at {x}"
                );
            }
            // Armed: the armed tint and mark outrank the glow.
            ui.set_focus(PaneFocus::Focused);
            ui.set_frame_size(width, HEIGHT);
            let ctrl_t = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
            let _ = handle_key(ctrl_t, &mut ui, &view);
            assert!(
                ui.armed().is_some(),
                "{context}: ctrl-t arms the selected agent"
            );
            let buffer = frame(width, &view, &ui);
            assert_eq!(
                cells(&buffer, 0, y, 1),
                tier.structure(Structure::Armed),
                "{context}: the armed mark, not the edge"
            );
            let armed = theme.color(RoleName::SurfaceArmed);
            for x in 0..list {
                assert_eq!(
                    buffer.cell((x, y)).unwrap().bg,
                    armed,
                    "{context}: armed at {x}"
                );
            }
        }
    }
}

// ---- the vitals -----------------------------------------------------------------------------

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

fn sourced<T>(fact: Fact<T>, source: FactSource) -> Sourced<T> {
    Sourced::new(fact, source)
}

/// Waiting (cc): 12 turns, 61 % of an assumed 1,000,000 window left, an estimated $4.12, 37 tool
/// calls, 52.4k in, 3.1k out, cached 100,000 of 152,400, `claude-opus-5-5`, 3.4 s model time,
/// 12.0 s tool time. Done (oc): 3 turns, a recorded zero cost, an exact window. Busy (om): no reading.
fn waiting_facts() -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.turns = sourced(Fact::Exact(12), FactSource::Transcript);
    facts.tool_calls = sourced(Fact::Exact(37), FactSource::Transcript);
    facts.input = sourced(Fact::Exact(Tokens::new(52_400)), FactSource::Transcript);
    facts.output = sourced(Fact::Exact(Tokens::new(3_100)), FactSource::Transcript);
    facts.cache_read = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::Transcript);
    facts.cache_write = sourced(Fact::Exact(Tokens::new(0)), FactSource::Transcript);
    facts.context_used = sourced(Fact::Exact(Tokens::new(390_000)), FactSource::LatestRequest);
    facts.window = sourced(
        Fact::Assumed(Tokens::new(1_000_000)),
        FactSource::AssumedWindow,
    );
    facts.cost = sourced(
        Fact::Estimated(Usd::from_nanos(4_120_000_000)),
        FactSource::PriceTable,
    );
    facts.model = sourced(
        Fact::Exact(ModelName {
            provider: None,
            model: "claude-opus-5-5".to_owned(),
        }),
        FactSource::LatestRequest,
    );
    let busy = |ms| {
        let component = agentlemancer_core::ledger::TimeComponent::new(
            Fact::Exact(Span::from_millis(ms)),
            FactSource::TurnRecords,
        );
        agentlemancer_core::ledger::BusyTime {
            wall: component.clone(),
            busy: component,
        }
    };
    facts.model_time = busy(3_400);
    facts.tool_time = busy(12_000);
    facts
}

fn done_facts() -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.turns = sourced(Fact::Exact(3), FactSource::MessageRows);
    facts.context_used = sourced(Fact::Exact(Tokens::new(10_000)), FactSource::MessageRows);
    facts.window = sourced(Fact::Exact(Tokens::new(200_000)), FactSource::ModelCatalog);
    facts.cost = sourced(Fact::Exact(Usd::from_nanos(0)), FactSource::SessionRow);
    facts
}

fn book() -> LedgerBook {
    book_of(waiting_facts(), done_facts())
}

/// [`book`] over the given facts for the Waiting and the Done agent.
fn book_of(waiting_read: LedgerFacts, done_read: LedgerFacts) -> LedgerBook {
    let mut book = LedgerBook::new();
    for (n, (card, facts)) in [(waiting(), waiting_read), (done(), done_read)]
        .into_iter()
        .enumerate()
    {
        let request = LedgerRequestId::new(u64::try_from(n).unwrap() + 1);
        book.demand(card.clone(), request);
        let installed = book.install(LedgerAnswer {
            card,
            validity: Validity {
                request,
                epoch: LaneEpoch::ZERO,
            },
            at: at(1_000),
            outcome: Ok(LedgerReading {
                generation: SourceGeneration::new(1),
                coverage: Coverage {
                    bytes: 1_000,
                    lines: 10,
                    files: 1,
                },
                prices: None,
                facts,
                timing: agentlemancer_core::ledger::TimingEvidence::default(),
                timing_revision: 0,
            }),
        });
        assert!(
            matches!(
                installed,
                agentlemancer_core::ledger::Installed::Accepted(_)
            ),
            "test setup: the reading is installed"
        );
    }
    book
}

fn ledger_scene() -> Scene {
    let mut scene = estate();
    scene.cockpit = CockpitFacts {
        ledger: Some(book()),
        ..CockpitFacts::EMPTY
    };
    scene
}

/// The grown second line of `row` (selected) at `width`, list column only.
fn second_line(
    scene: &Scene,
    ui: &mut UiState,
    width: u16,
    row: &Row,
    selection: Selection,
) -> String {
    let view = scene.view();
    select(ui, selection);
    let placed = placed(&view, ui, width);
    let (_, y, lines) = placed
        .iter()
        .find(|(found, _, _)| found == row)
        .cloned()
        .unwrap_or_else(|| panic!("{row:?} is placed at {width}"));
    assert_eq!(lines, 2, "the selected row grows at {width}");
    list_line(&frame(width, &view, ui), width, y + 1)
}

/// A line split into whether it opens with the glow's edge (`▌`, unicode tier) and what follows it,
/// leading blanks trimmed.
fn split_glow_edge(line: &str) -> (bool, &str) {
    match line.strip_prefix('▌') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, line.trim_start()),
    }
}

/// The vitals each attention agent's grown line ends with, by mode and width, in full (wide
/// enough for all). EDITED (Arc 20 slice 5, I24): from 80 columns the immersive
/// line carries the level alone — HP and gold are on the row's first line.
fn expected_vitals(mode: ThemeMode, width: u16, card: &CardId) -> Vec<&'static str> {
    let all = match (mode, card.session.as_str()) {
        (ThemeMode::Immersive, "waiting") => ["Lv 12", "HP 61%*", "~$4.12"],
        (ThemeMode::Plain, "waiting") => ["turns 12", "context left 61%*", "cost ~$4.12"],
        (ThemeMode::Immersive, "done") => ["Lv 3", "HP 95%", "$0.00"],
        (ThemeMode::Plain, "done") => ["turns 3", "context left 95%", "cost $0.00"],
        (ThemeMode::Immersive, _) => ["Lv ?", "HP ?", "$?"],
        (ThemeMode::Plain, _) => ["turns ?", "context left ?", "cost ?"],
    };
    match (mode, width >= 80) {
        (ThemeMode::Immersive, true) => all[..1].to_vec(),
        _ => all.to_vec(),
    }
}

/// The widest S list (I24: below 80 the immersive second line keeps slice 4's text vitals).
const S_WIDE: u16 = 79;

/// Where a single-width test reads the three text vitals: immersive in S, plain at 187.
const fn text_vitals_width(mode: ThemeMode) -> u16 {
    match mode {
        ThemeMode::Immersive => S_WIDE,
        ThemeMode::Plain => 187,
    }
}

#[test]
fn p4_2_the_grown_line_ends_with_the_vitals_in_each_vocabulary() {
    let scene = ledger_scene();
    for mode in MODES {
        for width in [S_WIDE, 187] {
            for (card, section) in [
                (waiting(), Section::NeedsYou),
                (done(), Section::NeedsYou),
                (busy(), Section::Working),
            ] {
                let mut ui = unicode(mode);
                let row = attention(card.clone(), section);
                let line = second_line(
                    &scene,
                    &mut ui,
                    width,
                    &row,
                    Selection::Attention(card.clone(), section),
                );
                let vitals = expected_vitals(mode, width, &card).join(" · ");
                assert!(
                    line.ends_with(&vitals),
                    "{} {} at {width}: the vitals end today's second line: {line:?}",
                    mode_name(mode),
                    card.session.as_str()
                );
                // Today's pieces first: the worktree, the harness, the reason — after the glow's
                // edge (immersive only: it is laid on both lines of the grown row);
                // from 80 the immersive line opens with the project (I24).
                let (edge, content) = split_glow_edge(&line);
                assert_eq!(edge, mode == ThemeMode::Immersive, "{line:?}");
                let content = match (mode, width >= 80) {
                    (ThemeMode::Immersive, true) => content
                        .strip_prefix("proj · ")
                        .unwrap_or_else(|| panic!("the project first at {width}: {line:?}")),
                    _ => content,
                };
                assert!(
                    content.starts_with("ψ ") || content.starts_with("⌂ "),
                    "{line:?}"
                );
                // The same vitals on the agent row's grown line (no worktree there).
                let mut ui = unicode(mode);
                let line = second_line(
                    &scene,
                    &mut ui,
                    width,
                    &Row::Card { card: card.clone() },
                    Selection::Card(card.clone()),
                );
                assert!(
                    line.ends_with(&vitals),
                    "{} at {width}: agent row {line:?}",
                    mode_name(mode)
                );
            }
        }
    }
}

#[test]
fn p4_2_an_unknown_context_is_a_question_mark_never_starred_even_under_an_assumed_window() {
    // `*` marks a KNOWN value whose window is only assumed (ADR-0051); an unknown value is
    // `?` alone. A starred `?` would read as an estimate (N1 (2) of the operator's ruling).
    let mut unread = waiting_facts();
    unread.context_used = sourced(
        Fact::Unknown(Reason::NotRecorded),
        FactSource::LatestRequest,
    );
    let mut scene = estate();
    scene.cockpit = CockpitFacts {
        ledger: Some(book_of(unread, done_facts())),
        ..CockpitFacts::EMPTY
    };
    for mode in MODES {
        let mut ui = unicode(mode);
        let line = second_line(
            &scene,
            &mut ui,
            text_vitals_width(mode),
            &attention(waiting(), Section::NeedsYou),
            Selection::Attention(waiting(), Section::NeedsYou),
        );
        let piece = match mode {
            ThemeMode::Immersive => "HP ?",
            ThemeMode::Plain => "context left ?",
        };
        assert!(
            line.contains(&format!("{piece} · ")),
            "{}: the unknown context reads `?` between its neighbours: {line:?}",
            mode_name(mode)
        );
        assert!(
            !line.contains("?*"),
            "{}: nothing is starred on an unknown value: {line:?}",
            mode_name(mode)
        );
    }
}

#[test]
fn p4_2_hp_is_idle_from_exactly_half_busy_from_a_fifth_and_danger_below() {
    // HP reads `state.idle` at 50 % or more, `state.busy` at 20 % or more, else
    // `role.danger`; the boundaries are the claim, so each side of each is drawn.
    let theme = agentlemancer_ui::theme::load::built_in();
    for (used, shown, role) in [
        (50_000, "HP 50%", RoleName::StateIdle),
        (51_000, "HP 49%", RoleName::StateBusy),
        (80_000, "HP 20%", RoleName::StateBusy),
        (81_000, "HP 19%", RoleName::RoleDanger),
    ] {
        let mut read = waiting_facts();
        read.context_used = sourced(Fact::Exact(Tokens::new(used)), FactSource::LatestRequest);
        read.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
        let mut scene = estate();
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(read, done_facts())),
            ..CockpitFacts::EMPTY
        };
        let view = scene.view();
        let mut ui = unicode(ThemeMode::Immersive);
        select(&mut ui, Selection::Attention(waiting(), Section::NeedsYou));
        let row = attention(waiting(), Section::NeedsYou);
        let placed = placed(&view, &ui, S_WIDE);
        let (_, y, _) = placed
            .iter()
            .find(|(found, _, _)| *found == row)
            .cloned()
            .unwrap_or_else(|| panic!("{row:?} is placed"));
        let buffer = frame(S_WIDE, &view, &ui);
        let line = cells(&buffer, 0, y + 1, S_WIDE);
        let Some(byte) = line.find(shown) else {
            panic!("{shown:?} is on the grown line: {line:?}");
        };
        let at = u16::try_from(line[..byte].chars().count())
            .unwrap_or_else(|_| panic!("column of {shown:?}"));
        for offset in 0..u16::try_from(shown.chars().count()).unwrap_or(0) {
            let cell = buffer.cell((at + offset, y + 1)).unwrap();
            assert_eq!(
                cell.fg,
                theme.color(role),
                "{shown}: cell {offset} is drawn in {role:?}"
            );
        }
    }
}

#[test]
fn p4_2_a_context_over_the_window_reads_zero_left_in_each_vocabulary() {
    // Used above the window is `ContextLeft::Over`, drawn as 0 % left — never a
    // full bar, never a number invented from the overshoot.
    for mode in MODES {
        let mut read = waiting_facts();
        read.context_used = sourced(Fact::Exact(Tokens::new(110_000)), FactSource::LatestRequest);
        read.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
        let mut scene = estate();
        scene.cockpit = CockpitFacts {
            ledger: Some(book_of(read, done_facts())),
            ..CockpitFacts::EMPTY
        };
        let view = scene.view();
        let mut ui = unicode(mode);
        select(&mut ui, Selection::Attention(waiting(), Section::NeedsYou));
        let row = attention(waiting(), Section::NeedsYou);
        let placed = placed(&view, &ui, text_vitals_width(mode));
        let (_, y, _) = placed
            .iter()
            .find(|(found, _, _)| *found == row)
            .cloned()
            .unwrap_or_else(|| panic!("{row:?} is placed"));
        let buffer = frame(text_vitals_width(mode), &view, &ui);
        let line = cells(&buffer, 0, y + 1, text_vitals_width(mode));
        let piece = match mode {
            ThemeMode::Immersive => "HP 0% · ",
            ThemeMode::Plain => "context left 0% · ",
        };
        assert!(
            line.contains(piece),
            "{mode:?}: an over-window context reads 0% left: {line:?}"
        );
    }
}

#[test]
fn p4_2_vitals_are_whole_pieces_and_a_left_out_one_says_i_at_every_width() {
    let scene = ledger_scene();
    for tier in TIERS {
        let more = match tier {
            GlyphTier::Ascii => "... I",
            GlyphTier::Unicode | GlyphTier::NerdFont => "… I",
        };
        for mode in MODES {
            for width in WIDTHS {
                let mut ui = ui_of(mode, tier, PerState::Distinct);
                let line = second_line(
                    &scene,
                    &mut ui,
                    width,
                    &attention(waiting(), Section::NeedsYou),
                    Selection::Attention(waiting(), Section::NeedsYou),
                );
                let context = format!("{} {} at {width}: {line:?}", tier.key(), mode_name(mode));
                let pieces = expected_vitals(mode, width, &waiting());
                let shown: Vec<bool> = pieces.iter().map(|piece| line.contains(piece)).collect();
                if shown.iter().all(|shown| *shown) {
                    assert!(!line.ends_with(more), "{context}: nothing left out");
                } else {
                    assert!(
                        line.ends_with(more),
                        "{context}: a left-out vital says {more:?}"
                    );
                }
                // Never a cut piece: a label is followed by its whole value or absent.
                for (piece, shown) in pieces.iter().zip(&shown) {
                    let label = piece.split(' ').next().unwrap_or(piece);
                    if !shown && piece.contains(' ') {
                        assert!(
                            !line.contains(&format!("{label} ")),
                            "{context}: {piece:?} is whole or absent"
                        );
                    }
                }
            }
        }
        // At 187 there is room for all three in every tier.
        for mode in MODES {
            let mut ui = ui_of(mode, tier, PerState::Distinct);
            let line = second_line(
                &scene,
                &mut ui,
                187,
                &attention(waiting(), Section::NeedsYou),
                Selection::Attention(waiting(), Section::NeedsYou),
            );
            assert!(!line.ends_with(more), "{}: {line:?}", tier.key());
        }
    }
}

/// [`ledger_scene`] with the worktree `feat` short-named `short` and, when `parked`, the Waiting
/// agent in the Shadowrealm (its badge word joins the grown line).
fn crowded_scene(short: &str, parked: bool) -> Scene {
    let mut scene = ledger_scene();
    for crypt in &mut scene.derived.crypts {
        for chamber in &mut crypt.chambers {
            if !chamber.main {
                short.clone_into(&mut chamber.short);
            }
        }
    }
    for found in &mut scene.derived.cards {
        if found.id == waiting() {
            found.shadowrealm = parked;
        }
    }
    scene
}

#[test]
fn p4_2_a_left_out_vital_always_leaves_the_indicator_even_when_today_s_pieces_fill_the_row() {
    // Critic D2: the indicator is reserved before today's pieces are laid out, so a permitted long
    // worktree short name or a badge word is cut before `… I` is.
    let long = "feature-extremely-long-worktree-name";
    for (short, parked) in [("feat", false), (long, false), ("feat", true), (long, true)] {
        let scene = crowded_scene(short, parked);
        for tier in TIERS {
            let more = match tier {
                GlyphTier::Ascii => "... I",
                GlyphTier::Unicode | GlyphTier::NerdFont => "… I",
            };
            for mode in MODES {
                for width in WIDTHS {
                    for (row, selection) in [
                        (
                            attention(waiting(), Section::NeedsYou),
                            Selection::Attention(waiting(), Section::NeedsYou),
                        ),
                        (Row::Card { card: waiting() }, Selection::Card(waiting())),
                    ] {
                        let mut ui = ui_of(mode, tier, PerState::Distinct);
                        let line = second_line(&scene, &mut ui, width, &row, selection);
                        let context = format!(
                            "{} {} at {width}, {short:?}, parked {parked}, {row:?}: {line:?}",
                            tier.key(),
                            mode_name(mode)
                        );
                        let pieces = expected_vitals(mode, width, &waiting());
                        let all = pieces.iter().all(|piece| line.contains(piece));
                        if all {
                            assert!(!line.ends_with(more), "{context}: nothing left out");
                        } else {
                            assert!(
                                line.ends_with(more),
                                "{context}: a left-out vital says {more:?}"
                            );
                        }
                        // Never a cut vital: a label shown is followed by its whole value.
                        for piece in pieces {
                            let label = piece.split(' ').next().unwrap_or(piece);
                            if piece.contains(' ') && line.contains(&format!("{label} ")) {
                                assert!(line.contains(piece), "{context}: {piece:?} is whole");
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn p4_4_zero_unknown_and_estimate_read_differently_in_symbols() {
    let scene = ledger_scene();
    for mode in MODES {
        let gold = |card: CardId, section| {
            let mut ui = unicode(mode);
            let line = second_line(
                &scene,
                &mut ui,
                text_vitals_width(mode),
                &attention(card.clone(), section),
                Selection::Attention(card, section),
            );
            line.rsplit(" · ").next().unwrap_or_default().to_owned()
        };
        let (estimate, zero, unknown) = (
            gold(waiting(), Section::NeedsYou),
            gold(done(), Section::NeedsYou),
            gold(busy(), Section::Working),
        );
        let (e, z, u) = match mode {
            ThemeMode::Immersive => ("~$4.12", "$0.00", "$?"),
            ThemeMode::Plain => ("cost ~$4.12", "cost $0.00", "cost ?"),
        };
        assert_eq!(
            (estimate.as_str(), zero.as_str(), unknown.as_str()),
            (e, z, u)
        );
    }
}

#[test]
fn p4_2_a_quiet_row_never_grows_and_carries_no_vitals() {
    let scene = ledger_scene();
    let view = scene.view();
    for mode in MODES {
        for width in WIDTHS {
            let mut ui = unicode(mode);
            select(&mut ui, Selection::Card(idle()));
            let placed = placed(&view, &ui, width);
            let (_, _, lines) = placed
                .iter()
                .find(|(row, _, _)| *row == Row::Card { card: idle() })
                .unwrap();
            assert_eq!(*lines, 1, "{} at {width}", mode_name(mode));
        }
    }
}

// ---- S without changed lines ----------------------------------------------------------------

#[test]
fn p4_2_s_draws_no_changed_line_counts_and_m_does() {
    let mut scene = estate();
    scene.derived.crypts[0].chambers[1].facts.lines = GitAnswer::known((412, 37), at(1_000));
    let view = scene.view();
    for mode in MODES {
        for width in WIDTHS {
            let ui = unicode(mode);
            let buffer = frame(width, &view, &ui);
            let y = y_of(&placed(&view, &ui, width), &|row: &Row| {
                matches!(row, Row::ChamberRow { chamber, .. }
                    if *chamber == ChamberId::new(PathBuf::from(FEAT)))
            })
            .unwrap();
            let line = list_line(&buffer, width, y);
            assert_eq!(
                line.contains("+412"),
                width >= 80,
                "{} at {width}: the counts are M's: {line:?}",
                mode_name(mode)
            );
        }
    }
}

// ---- the plain detail pane's ledger facts ---------------------------------------------------

#[test]
fn p4_4_the_plain_detail_pane_adds_the_ledger_facts() {
    let scene = ledger_scene();
    let view = scene.view();
    let mut ui = unicode(ThemeMode::Plain);
    select(&mut ui, Selection::Attention(waiting(), Section::NeedsYou));
    let width = 187;
    let buffer = frame(width, &view, &ui);
    let list = list_width(width);
    let pane: Vec<String> = (0..HEIGHT)
        .map(|y| cells(&buffer, list, y, width - list).trim().to_owned())
        .collect();
    let text = pane.join("\n");
    let fact = |label: &str, value: &str| {
        assert!(
            pane.iter().any(|line| {
                line.split_once(label)
                    .is_some_and(|(_, rest)| rest.trim_start().starts_with(value))
            }),
            "the pane has `{label}` {value}:\n{text}"
        );
    };
    fact("turns", "12");
    fact("context", "61% left*");
    fact("cost", "~$4.12");
    fact("tool calls", "37");
    fact("input", "52.4k");
    fact("output", "3.1k");
    fact("cached", "66%");
    fact("model time", "3.4 s");
    fact("tool time", "12.0 s");
    fact("model", "claude-opus-5-5");
}

// ---- accessibility --------------------------------------------------------------------------

#[test]
fn p4_4_ascii_frames_hold_no_character_outside_7_bit() {
    let scene = ledger_scene();
    let view = scene.view();
    for mode in MODES {
        for per_state in [PerState::Distinct, PerState::OneShape] {
            for width in WIDTHS {
                let mut ui = ui_of(mode, GlyphTier::Ascii, per_state);
                select(&mut ui, Selection::Attention(waiting(), Section::NeedsYou));
                let buffer = frame(width, &view, &ui);
                for y in 0..HEIGHT {
                    let line = cells(&buffer, 0, y, width);
                    assert!(
                        line.is_ascii(),
                        "{} at {width}, line {y}: {line:?}",
                        mode_name(mode)
                    );
                }
            }
        }
    }
}

#[test]
fn p4_4_without_colour_a_done_tree_row_and_an_unknown_one_differ() {
    // Done's ascii check `+` and Unknown's `-` (I27; was `?`) must differ without colour.
    let scene = estate();
    let view = scene.view();
    for width in [40, 79] {
        let ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii, PerState::Distinct);
        let buffer = frame(width, &view, &ui);
        let placed = placed(&view, &ui, width);
        let lead = |found: CardId| {
            let y = y_of(
                &placed,
                &|row: &Row| matches!(row, Row::Card { card } if *card == found),
            )
            .unwrap();
            cells(&buffer, 0, y, 8)
        };
        assert_ne!(lead(done()), lead(unknown()), "ascii at {width}");
    }
}

/// Critic D3: the bar and the glow are held to the floor the role table already gives each
/// foreground — `AA_FLOOR` for every text, state and role foreground, `RULE_FLOOR` for
/// `surface.rule` (a worktree's no-data cell) and for the glow's edge shape — on every kind of
/// selected row, not only a Waiting attention row.
#[test]
fn p4_4_the_bar_and_the_glow_clear_each_roles_floor_on_every_selected_subject() {
    let scene = ledger_scene();
    let view = scene.view();
    let subjects = [
        Selection::Attention(waiting(), Section::NeedsYou),
        Selection::Attention(done(), Section::NeedsYou),
        Selection::Attention(busy(), Section::Working),
        Selection::Card(waiting()),
        Selection::Card(idle()),
        Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
        Selection::Chamber(ChamberId::new(PathBuf::from(PROJ))),
        Selection::Crypt(CryptId::new(PathBuf::from(PROJ))),
    ];
    for choice in [
        ThemeChoice::ColdCrypt,
        ThemeChoice::Votive,
        ThemeChoice::Seance,
    ] {
        let loaded = load_design(choice, Glyphs::new(GlyphTier::Unicode, PerState::Distinct));
        assert!(loaded.refusal.is_none(), "{choice:?} loads");
        let rule = loaded.design.theme().color(RoleName::SurfaceRule);
        for width in [40, 92, 187] {
            let list = list_width(width);
            for subject in &subjects {
                let mut ui = ui_in(ThemeMode::Immersive, loaded.design.clone());
                select(&mut ui, subject.clone());
                let buffer = frame(width, &view, &ui);
                let placed = placed(&view, &ui, width);
                let is_subject = |row: &Row| match (subject, row) {
                    (Selection::Attention(c, s), Row::AttentionCard { card, section }) => {
                        c == card && s == section
                    }
                    (Selection::Card(c), Row::Card { card }) => c == card,
                    (Selection::Chamber(id), Row::ChamberRow { chamber, .. }) => id == chamber,
                    (Selection::Crypt(id), Row::CryptHeader { group, .. }) => id == group,
                    _ => false,
                };
                let mut checked = 0;
                for (row, y, lines) in &placed {
                    if !(is_subject(row) || matches!(row, Row::SectionHeader { .. })) {
                        continue;
                    }
                    for line in *y..y + lines {
                        for x in 0..list {
                            let cell = buffer.cell((x, line)).unwrap();
                            if cell.symbol().trim().is_empty() {
                                continue;
                            }
                            let ratio = contrast(rgb(cell.fg), rgb(cell.bg));
                            // Column 0 is the glow's edge (or a fold arrow): a shape, not text.
                            let floor = if x == 0 || cell.fg == rule {
                                RULE_FLOOR
                            } else {
                                AA_FLOOR
                            };
                            assert!(
                                ratio >= floor,
                                "{choice:?} at {width}, {subject:?}: {:?} at ({x}, {line}) on \
                                 {row:?} is {ratio:.2}:1, floor {floor}",
                                cell.symbol()
                            );
                            checked += 1;
                        }
                    }
                }
                assert!(
                    checked > 0,
                    "{choice:?} at {width}, {subject:?}: cells were checked"
                );
            }
        }
    }
}

// ---- populated cells, missing facts, hostile and multibyte names (review F-4) -----------------

const TIP: &str = "1111111111111111111111111111111111111111";

/// A worktree short name and an agent title that are not today's plain ASCII: multibyte, wide,
/// hostile (a CSI introducer, a bell, a NUL, a bidi override) and far longer than any row.
const NAMES: [&str; 4] = [
    "feat",
    "日本語-ブランチ-é",
    "x\u{1b}[31mred\u{7}\u{0}\u{202e}z",
    "feature-extremely-long-worktree-name-with-日本語-and-more-and-more-and-more",
];

fn tip() -> Oid {
    Oid::parse(TIP).unwrap_or_else(|| panic!("{TIP} is a full id"))
}

fn failure() -> GitFailure {
    GitFailure {
        expected: "git to answer".to_owned(),
        found: "timed out".to_owned(),
        at: at(1_000),
    }
}

/// [`estate`] whose worktree `feat` is short-named `short` and whose Busy agent is titled `title`,
/// with every git fact answered (`answered`: pushed, three changes, one untracked, +412 −37) or
/// every one of them failed (the cells have no stage, and say so).
fn worktree_scene(short: &str, title: &str, answered: bool) -> Scene {
    let mut scene = estate();
    for found in &mut scene.derived.cards {
        if found.id == busy() {
            title.clone_into(&mut found.title);
        }
    }
    let feat = &mut scene.derived.crypts[0].chambers[1];
    short.clone_into(&mut feat.short);
    feat.branch = Some(BranchName::new("feat".to_owned()));
    if answered {
        feat.folder = GitAnswer::known(FolderPresence::Present, at(1_000));
        feat.location = GitAnswer::known(
            Location::Pushed(vec![PushedRemote {
                remote: RemoteName::new("origin".to_owned()),
                tip: tip(),
                ahead_behind: GitAnswer::known((2, 1), at(1_000)),
            }]),
            at(1_000),
        );
        feat.facts.changed = GitAnswer::known(3, at(1_000));
        feat.facts.untracked = GitAnswer::known(1, at(1_000));
        feat.facts.conflicted = GitAnswer::known(0, at(1_000));
        feat.facts.lines = GitAnswer::known((412, 37), at(1_000));
    } else {
        feat.folder = GitAnswer::Unknown(failure());
        feat.location = GitAnswer::Unknown(failure());
        feat.facts.changed = GitAnswer::Unknown(failure());
        feat.facts.untracked = GitAnswer::Unknown(failure());
        feat.facts.conflicted = GitAnswer::Unknown(failure());
        feat.facts.lines = GitAnswer::Unknown(failure());
    }
    scene
}

/// The list column's cell symbols of line `y`.
fn symbols(buffer: &Buffer, width: u16, y: u16) -> Vec<String> {
    (0..list_width(width))
        .map(|column| {
            buffer
                .cell((column, y))
                .map_or(" ", |cell| cell.symbol())
                .to_owned()
        })
        .collect()
}

/// Whether any cell of `buffer` holds a character another program could steer a terminal with.
fn holds_control(buffer: &Buffer) -> bool {
    buffer.content().iter().any(|cell| {
        cell.symbol()
            .chars()
            .any(|ch| ch.is_control() || ch == '\u{202e}')
    })
}

/// The `feat` worktree row's line and the Busy agent's row line of `scene` drawn at `width`.
fn feat_lines(scene: &Scene, ui: &UiState, width: u16) -> (Buffer, u16, u16) {
    let view = scene.view();
    let buffer = frame(width, &view, ui);
    let placed = placed(&view, ui, width);
    let chamber_y = y_of(&placed, &|row: &Row| {
        matches!(row, Row::ChamberRow { chamber, .. }
            if *chamber == ChamberId::new(PathBuf::from(FEAT)))
    })
    .unwrap_or_else(|| panic!("the feat worktree row at {width}"));
    let agent_y = y_of(
        &placed,
        &|row: &Row| matches!(row, Row::Card { card } if *card == busy()),
    )
    .unwrap_or_else(|| panic!("the busy agent's row at {width}"));
    (buffer, chamber_y, agent_y)
}

#[test]
fn p4_2_populated_cells_hold_their_columns_and_hits_whatever_the_name_or_title_says() {
    for tier in [GlyphTier::Unicode, GlyphTier::NerdFont] {
        let half = tier.structure(Structure::CellHalf);
        let empty = tier.structure(Structure::CellEmpty);
        assert_ne!(
            half,
            empty,
            "{}: a reached stage is not an empty one",
            tier.key()
        );
        for mode in MODES {
            for width in WIDTHS {
                let context = format!("{} {} at {width}", mode_name(mode), tier.key());
                let ui = ui_of(mode, tier, PerState::Distinct);
                let base = worktree_scene("feat", "refactor the parser", true);
                let (base_buffer, base_y, base_agent) = feat_lines(&base, &ui, width);
                let base_row = symbols(&base_buffer, width, base_y);
                let column = base_row
                    .iter()
                    .rposition(|symbol| symbol == half)
                    .unwrap_or_else(|| {
                        panic!("{context}: the development cell is half: {base_row:?}")
                    });
                // Today's agent columns (the age, in M the reason and harness).
                let fixed = usize::from(if width < 80 { 5u16 } else { 5 + 24 + 4 })
                    .min(usize::from(list_width(width)));
                let base_agent_row = symbols(&base_buffer, width, base_agent);
                let agent_from = base_agent_row.len() - fixed;
                for name in NAMES {
                    let scene = worktree_scene(name, name, true);
                    let (buffer, y, agent_y) = feat_lines(&scene, &ui, width);
                    assert!(
                        !holds_control(&buffer),
                        "{context}: {name:?} reaches the terminal"
                    );
                    let row = symbols(&buffer, width, y);
                    assert_eq!(
                        row[column..],
                        base_row[column..],
                        "{context}: {name:?} moves a cell, a count or a mark"
                    );
                    assert_eq!(
                        symbols(&buffer, width, agent_y)[agent_from..],
                        base_agent_row[agent_from..],
                        "{context}: {name:?} as a title moves the agent row's columns"
                    );
                    // Hits: the cell's own column and the row's last column select the worktree,
                    // the agent row's last column its agent — whatever the name.
                    let view = scene.view();
                    for (hit_y, hit_column, want) in [
                        (
                            y,
                            u16::try_from(column).unwrap_or(0),
                            Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
                        ),
                        (
                            y,
                            list_width(width) - 1,
                            Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
                        ),
                        (agent_y, list_width(width) - 1, Selection::Card(busy())),
                    ] {
                        let mut ui = ui_of(mode, tier, PerState::Distinct);
                        ui.set_frame_size(width, HEIGHT);
                        select(&mut ui, Selection::Card(idle()));
                        let outcome = handle_mouse(
                            left_click(hit_column, hit_y),
                            &mut ui,
                            &view,
                            width,
                            HEIGHT,
                        );
                        assert!(
                            matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Handled),
                            "{context}: {name:?}: {outcome:?}"
                        );
                        assert_eq!(
                            ui.selection(),
                            Some(&want),
                            "{context}: {name:?}: a click at ({hit_column}, {hit_y})"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn p4_2_unanswered_git_facts_draw_empty_cells_in_the_same_columns_and_no_counts() {
    for tier in [GlyphTier::Unicode, GlyphTier::NerdFont] {
        let half = tier.structure(Structure::CellHalf);
        let empty = tier.structure(Structure::CellEmpty);
        for mode in MODES {
            for width in WIDTHS {
                let context = format!("{} {} at {width}", mode_name(mode), tier.key());
                let ui = ui_of(mode, tier, PerState::Distinct);
                let (answered, y, _) = feat_lines(&worktree_scene("feat", "x", true), &ui, width);
                let answered_row = symbols(&answered, width, y);
                let column = answered_row
                    .iter()
                    .rposition(|symbol| symbol == half)
                    .unwrap_or_else(|| panic!("{context}: {answered_row:?}"));
                for name in NAMES {
                    let (buffer, y, _) = feat_lines(&worktree_scene(name, "x", false), &ui, width);
                    assert!(!holds_control(&buffer), "{context}: {name:?}");
                    let row = symbols(&buffer, width, y);
                    assert_eq!(
                        row[column], empty,
                        "{context}: {name:?}: a failed fact is an empty cell where the stage was: {row:?}"
                    );
                    assert!(
                        !row.iter().any(|symbol| symbol == half),
                        "{context}: {name:?}: no stage is invented: {row:?}"
                    );
                    assert!(
                        !row.concat().contains("412"),
                        "{context}: {name:?}: a failed count is not drawn: {row:?}"
                    );
                }
            }
        }
    }
}

// ---- I24: the health bar and the gold on the rows from 80 columns ------------------------------

/// The widths from M up (A5: the cuts 79/80, 92/93, 104/105, 124/125 and 187).
const M_WIDTHS: [u16; 8] = [80, 92, 93, 104, 105, 124, 125, 187];

/// The immersive M blocks: the age (5), the reason (24), then leftwards the gold
/// (11) and the bar (15), measured from the list's right edge (`per_state = true`: no state-word
/// block). Answers `(bar, gold)`, each trimmed at its end.
fn vitals_blocks(buffer: &Buffer, width: u16, y: u16) -> (String, String) {
    let list = list_width(width);
    let gold_x = list - 5 - 24 - 11;
    let hp_x = gold_x - 15;
    (
        cells(buffer, hp_x, y, 15).trim_end().to_owned(),
        cells(buffer, gold_x, y, 11).trim_end().to_owned(),
    )
}

/// The bar and gold [`ledger_scene`]'s Cards draw in the unicode tier: Waiting 61 % of an assumed
/// window and an estimate; Done 95 % and a recorded zero; every other Card unread.
fn expected_blocks(card: &CardId) -> (&'static str, &'static str) {
    match card.session.as_str() {
        // EDITED (slice 5b, I33): 61 % of five cells is 3.05, the nearest cell 3 (was ⌈⌉: 4).
        "waiting" => ("♥▰▰▰▱▱ 61%*", "~$4.12"),
        "done" => ("♥▰▰▰▰▰ 95%", "$0.00"),
        _ => ("♥ ?", "$?"),
    }
}

/// Every agent row the frame places: its Card and first line.
fn agent_rows_of(placed: &[(Row, u16, u16)]) -> Vec<(CardId, u16, bool)> {
    placed
        .iter()
        .filter_map(|(row, y, _)| match row {
            Row::AttentionCard { card, .. } => Some((card.clone(), *y, true)),
            Row::Card { card } => Some((card.clone(), *y, false)),
            _ => None,
        })
        .collect()
}

#[test]
fn p5_a5_from_80_every_immersive_agent_row_draws_the_bar_and_the_gold_where_project_and_harness_were()
 {
    let scene = ledger_scene();
    let view = scene.view();
    for width in M_WIDTHS {
        let ui = unicode(ThemeMode::Immersive);
        let buffer = frame(width, &view, &ui);
        let placed = placed(&view, &ui, width);
        let rows = agent_rows_of(&placed);
        assert_eq!(
            rows.iter().filter(|(_, _, attention)| !attention).count(),
            6,
            "at {width}: every agent's tree row, quiet ones included"
        );
        for (card, y, attention) in rows {
            let context = format!(
                "at {width}: {} {}",
                card.session.as_str(),
                if attention {
                    "attention row"
                } else {
                    "agent row"
                }
            );
            let (bar, gold) = vitals_blocks(&buffer, width, y);
            let (want_bar, want_gold) = expected_blocks(&card);
            assert_eq!(
                (bar.as_str(), gold.as_str()),
                (want_bar, want_gold),
                "{context}"
            );
            let line = list_line(&buffer, width, y);
            for gone in [" cc ", " oc ", " om ", " proj "] {
                assert!(
                    !line.contains(gone),
                    "{context}: no {gone:?} on the first line: {line:?}"
                );
            }
        }
    }
}

#[test]
fn p5_a5_below_80_and_in_plain_the_rows_are_todays() {
    let scene = ledger_scene();
    let view = scene.view();
    for width in [40, 79] {
        let ui = unicode(ThemeMode::Immersive);
        let buffer = frame(width, &view, &ui);
        for (card, y, _) in agent_rows_of(&placed(&view, &ui, width)) {
            let line = list_line(&buffer, width, y);
            assert!(
                !line.contains('♥') && !line.contains('$'),
                "at {width}: S draws no bar or gold on {}'s row: {line:?}",
                card.session.as_str()
            );
        }
    }
    for width in WIDTHS {
        let ui = unicode(ThemeMode::Plain);
        let buffer = frame(width, &view, &ui);
        for (card, y, attention) in agent_rows_of(&placed(&view, &ui, width)) {
            let line = list_line(&buffer, width, y);
            assert!(!line.contains('♥'), "plain at {width}: {line:?}");
            if width >= 80 {
                let harness = format!(" {} ", card.harness.short_name());
                assert!(
                    line.contains(&harness),
                    "plain at {width}: the harness column: {line:?}"
                );
                if attention {
                    assert!(
                        line.contains(" proj "),
                        "plain at {width}: the project column: {line:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn p5_a5_the_selected_rows_second_line_names_project_and_harness_and_repeats_no_hp_or_gold() {
    let scene = ledger_scene();
    for width in M_WIDTHS {
        for (row, selection, opens) in [
            (
                attention(waiting(), Section::NeedsYou),
                Selection::Attention(waiting(), Section::NeedsYou),
                "proj · ψ feat · cc · ",
            ),
            (
                Row::Card { card: waiting() },
                Selection::Card(waiting()),
                "proj · cc · ",
            ),
        ] {
            let mut ui = unicode(ThemeMode::Immersive);
            let line = second_line(&scene, &mut ui, width, &row, selection);
            let (_, content) = split_glow_edge(&line);
            assert!(
                content.starts_with(opens),
                "at {width}: {row:?} opens {opens:?}: {line:?}"
            );
            assert!(
                content.ends_with("Lv 12"),
                "at {width}: the level ends it: {line:?}"
            );
            assert!(
                !content.contains("HP") && !content.contains('$') && !content.contains('♥'),
                "at {width}: HP and gold are on the first line only: {line:?}"
            );
        }
    }
}

/// [`ledger_scene`] with the Waiting agent's facts changed by `change`.
fn waiting_scene(change: impl FnOnce(&mut LedgerFacts)) -> Scene {
    let mut facts = waiting_facts();
    change(&mut facts);
    let mut scene = estate();
    scene.cockpit = CockpitFacts {
        ledger: Some(book_of(facts, done_facts())),
        ..CockpitFacts::EMPTY
    };
    scene
}

/// The Waiting attention row's bar and gold at `width` in `tier`.
fn waiting_blocks(scene: &Scene, tier: GlyphTier, width: u16) -> (String, String) {
    let view = scene.view();
    let ui = ui_of(ThemeMode::Immersive, tier, PerState::Distinct);
    let y = y_of(&placed(&view, &ui, width), &|row: &Row| {
        *row == attention(waiting(), Section::NeedsYou)
    })
    .unwrap();
    vitals_blocks(&frame(width, &view, &ui), width, y)
}

#[test]
fn p5_a5_unknown_zero_over_below_one_assumed_and_estimate_read_apart_on_the_bar() {
    let exact = |used: u64, window: u64| {
        move |facts: &mut LedgerFacts| {
            facts.context_used = sourced(Fact::Exact(Tokens::new(used)), FactSource::LatestRequest);
            facts.window = sourced(Fact::Exact(Tokens::new(window)), FactSource::ModelCatalog);
        }
    };
    let cases: Vec<(&str, Scene, &str)> = vec![
        (
            "unknown",
            waiting_scene(|facts| {
                facts.context_used = sourced(
                    Fact::Unknown(Reason::NotRecorded),
                    FactSource::LatestRequest,
                );
            }),
            "♥ ?",
        ),
        (
            "zero left",
            waiting_scene(exact(100_000, 100_000)),
            "♥▱▱▱▱▱ 0%",
        ),
        (
            "over",
            waiting_scene(exact(110_000, 100_000)),
            "♥▱▱▱▱▱ over",
        ),
        (
            "below one",
            waiting_scene(exact(999_995, 1_000_000)),
            // EDITED (slice 5b, I33): below 10 % a five-cell bar is empty, the number beside it.
            "♥▱▱▱▱▱ <1%",
        ),
        // EDITED (slice 5b, I33): 61 % rounds to the nearest cell, 3 of 5.
        ("assumed", ledger_scene(), "♥▰▰▰▱▱ 61%*"),
    ];
    for width in [92, 187] {
        for (label, scene, want) in &cases {
            let (bar, gold) = waiting_blocks(scene, GlyphTier::Unicode, width);
            assert_eq!(bar, *want, "{label} at {width}");
            assert!(!bar.contains("?*"), "{label}: never a starred unknown");
            assert_eq!(gold, "~$4.12", "{label} at {width}: the estimate's `~`");
        }
    }
}

#[test]
fn p5_a5_the_fill_wears_the_health_roles_and_the_number_stays_beside_it() {
    let theme = agentlemancer_ui::theme::load::built_in();
    for (used, filled, value, role) in [
        (50_000, 3, "50%", RoleName::StateIdle),
        // EDITED (slice 5b, I33): 49 % is 2.45 cells, the nearest 2 (was ⌈⌉: 3).
        (51_000, 2, "49%", RoleName::StateBusy),
        (80_000, 1, "20%", RoleName::StateBusy),
        (81_000, 1, "19%", RoleName::RoleDanger),
    ] {
        let scene = waiting_scene(|facts| {
            facts.context_used = sourced(Fact::Exact(Tokens::new(used)), FactSource::LatestRequest);
            facts.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
        });
        let view = scene.view();
        let ui = unicode(ThemeMode::Immersive);
        let width = 92;
        let y = y_of(&placed(&view, &ui, width), &|row: &Row| {
            *row == attention(waiting(), Section::NeedsYou)
        })
        .unwrap();
        let buffer = frame(width, &view, &ui);
        let hp_x = list_width(width) - 5 - 24 - 11 - 15;
        assert_eq!(
            buffer.cell((hp_x, y)).unwrap().fg,
            theme.color(RoleName::RoleDanger),
            "the heart"
        );
        for offset in 1..=5 {
            let cell = buffer.cell((hp_x + offset, y)).unwrap();
            let (symbol, colour) = if offset <= filled {
                ("▰", theme.color(role))
            } else {
                ("▱", theme.color(RoleName::SurfaceRule))
            };
            assert_eq!(
                (cell.symbol(), cell.fg),
                (symbol, colour),
                "{value}: cell {offset}"
            );
        }
        assert_eq!(
            cells(&buffer, hp_x + 7, y, u16::try_from(value.len()).unwrap()),
            value,
            "{value}: the number beside the cells"
        );
    }
}

#[test]
fn p5_a5_every_tier_draws_its_own_bar_and_ascii_stays_seven_bit() {
    let scene = ledger_scene();
    for width in [92, 187] {
        // EDITED (slice 5b, I33): 61 % fills 3 of 5 cells, the nearest.
        assert_eq!(
            waiting_blocks(&scene, GlyphTier::NerdFont, width),
            ("♥▰▰▰▱▱ 61%*".to_owned(), "~$4.12".to_owned()),
            "nerdfont at {width}"
        );
        assert_eq!(
            waiting_blocks(&scene, GlyphTier::Ascii, width),
            ("[###..] 61%*".to_owned(), "~$4.12".to_owned()),
            "ascii at {width}"
        );
        let view = scene.view();
        let ui = ui_of(ThemeMode::Immersive, GlyphTier::Ascii, PerState::Distinct);
        let buffer = frame(width, &view, &ui);
        let y = y_of(&placed(&view, &ui, width), &|row: &Row| {
            *row == Row::Card { card: busy() }
        })
        .unwrap();
        assert_eq!(
            vitals_blocks(&buffer, width, y),
            ("[?]".to_owned(), "$?".to_owned()),
            "ascii unknown at {width}"
        );
        for line in 0..HEIGHT {
            assert!(
                cells(&buffer, 0, line, width).is_ascii(),
                "ascii at {width}, line {line}"
            );
        }
    }
}

#[test]
fn p5_a5_the_blocks_keep_their_distance_from_the_right_edge_and_belong_to_the_rows_hit_zone() {
    let scene = ledger_scene();
    let view = scene.view();
    for width in (80..=187)
        .step_by(7)
        .chain([92, 93, 104, 105, 124, 125, 187])
    {
        let mut ui = unicode(ThemeMode::Immersive);
        ui.set_frame_size(width, HEIGHT);
        let row = attention(waiting(), Section::NeedsYou);
        let y = y_of(&placed(&view, &ui, width), &|found: &Row| *found == row).unwrap();
        let hp_x = list_width(width) - 5 - 24 - 11 - 15;
        let buffer = frame(width, &view, &ui);
        assert_eq!(
            cells(&buffer, hp_x, y, 1),
            "♥",
            "at {width}: the heart's column"
        );
        let outcome = handle_mouse(left_click(hp_x + 2, y), &mut ui, &view, width, HEIGHT);
        assert!(
            matches!(outcome, KeyOutcome::Handled),
            "at {width}: a click on the bar is a click on the row: {outcome:?}"
        );
        assert_eq!(
            ui.selection(),
            Some(&Selection::Attention(waiting(), Section::NeedsYou)),
            "at {width}: it selects the row"
        );
    }
}

/// [`ledger_scene`] with `feat` folded.
fn folded_scene() -> Scene {
    let mut scene = ledger_scene();
    scene.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::from([ChamberId::new(PathBuf::from(FEAT))]),
    });
    scene
}

/// The Cards `ledger_targets` demands for `ui` over `scene` at `width` × `height`.
fn demanded(scene: &Scene, ui: &mut UiState, width: u16, height: u16) -> Vec<CardId> {
    ui.set_frame_size(width, height);
    agentlemancer_ui::render::ledger_targets(&scene.view(), ui)
        .into_iter()
        .map(|target| target.card)
        .collect()
}

/// The agent Cards `ui`'s frame places at `width` × `height`, top to bottom, each once.
fn drawn_cards(scene: &Scene, ui: &UiState, width: u16, height: u16) -> Vec<CardId> {
    let mut cards: Vec<CardId> = Vec::new();
    for placed in frame_at(&scene.view(), ui, width, height).list.placed {
        if let Row::AttentionCard { card, .. } | Row::Card { card } = placed.row
            && !cards.contains(&card)
        {
            cards.push(card);
        }
    }
    cards
}

#[test]
fn p5_a5_the_ledger_demand_is_the_selected_card_then_the_drawn_agent_rows() {
    let all = [waiting(), done(), busy(), idle(), unknown(), dead()];
    let selected = idle();
    let fresh = |mode| {
        let mut ui = unicode(mode);
        ui.select(Selection::Card(selected.clone()));
        ui
    };
    // Immersive M: the selected first, then every drawn agent row's Card, top to bottom, once.
    let scene = ledger_scene();
    for width in [80, 92, 187] {
        let mut ui = fresh(ThemeMode::Immersive);
        let got = demanded(&scene, &mut ui, width, HEIGHT);
        let mut want = vec![selected.clone()];
        want.extend(
            drawn_cards(&scene, &ui, width, HEIGHT)
                .into_iter()
                .filter(|card| *card != selected),
        );
        assert_eq!(got, want, "immersive at {width}");
        assert_eq!(
            want.len(),
            all.len(),
            "immersive at {width}: all six are drawn"
        );
    }

    // A folded worktree's Dead agent (it has no attention copy) is not drawn, so not demanded.
    let folded = folded_scene();
    let mut ui = fresh(ThemeMode::Immersive);
    let got = demanded(&folded, &mut ui, 92, HEIGHT);
    assert_eq!(got.first(), Some(&selected));
    assert!(!got.contains(&dead()), "folded away: {got:?}");
    assert!(
        got.contains(&waiting()),
        "its attention copy is drawn: {got:?}"
    );

    // `.` hides the Dead agent: not demanded.
    let mut ui = fresh(ThemeMode::Immersive);
    ui.set_dead_agents(agentlemancer_ui::DeadAgents::Hidden);
    let got = demanded(&scene, &mut ui, 92, HEIGHT);
    assert!(!got.contains(&dead()), "d-hidden: {got:?}");

    // A short frame: the rows below the viewport are not demanded.
    let mut ui = fresh(ThemeMode::Immersive);
    let height = 9;
    let got = demanded(&scene, &mut ui, 92, height);
    let drawn = drawn_cards(&scene, &ui, 92, height);
    assert!(
        drawn.len() < all.len(),
        "the short frame scrolls rows off: {drawn:?}"
    );
    for card in &all {
        if *card != selected {
            assert_eq!(
                got.contains(card),
                drawn.contains(card),
                "{}: demanded exactly when drawn",
                card.session.as_str()
            );
        }
    }

    // S and plain at every width: the selected Card alone.
    for (label, mode, width) in [
        ("immersive S", ThemeMode::Immersive, 40),
        ("immersive S", ThemeMode::Immersive, 79),
        ("plain", ThemeMode::Plain, 92),
        ("plain", ThemeMode::Plain, 187),
    ] {
        let mut ui = fresh(mode);
        assert_eq!(
            demanded(&scene, &mut ui, width, HEIGHT),
            vec![selected.clone()],
            "{label} at {width}"
        );
    }
    // EDITED (slice 5b, I28): an overlay over the list no longer changes its demand — the rows the
    // list draws beneath it stay demanded (was: the selected Card alone).
    let mut ui = fresh(ThemeMode::Immersive);
    let bare = demanded(&scene, &mut ui, 92, HEIGHT);
    assert_eq!(
        handle_key(key('?'), &mut ui, &scene.view()),
        KeyOutcome::Handled
    );
    assert_eq!(
        demanded(&scene, &mut ui, 92, HEIGHT),
        bare,
        "an overlay over the list"
    );
}

// ---- Arc 20 slice 5b: I33's rounding on the rows, I28's demand under an overlay ----------------

/// The Waiting attention row's bar at 92 columns in `tier` for `left` per cent of an exact
/// 100,000-token window left.
fn bar_at(left: u64, tier: GlyphTier) -> String {
    let scene = waiting_scene(|facts| {
        facts.context_used = sourced(
            Fact::Exact(Tokens::new(100_000 - left * 1_000)),
            FactSource::LatestRequest,
        );
        facts.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
    });
    waiting_blocks(&scene, tier, 92).0
}

#[test]
fn s5b_a3_the_row_bar_rounds_to_the_nearest_cell_with_the_number_beside_it() {
    // I33: a five-cell bar is full only from 90 % and empty only below 10 %; each cell is the
    // nearest (half a cell rounds up), the number always beside the cells, in every tier.
    for (left, filled) in [
        (0, 0),
        (9, 0),
        (10, 1),
        (49, 2),
        (50, 3),
        (79, 4),
        (80, 4),
        (89, 4),
        (90, 5),
        (95, 5),
        (100, 5),
    ] {
        let empty = 5 - filled;
        for tier in TIERS {
            let want = match tier {
                GlyphTier::Ascii => {
                    format!("[{}{}] {left}%", "#".repeat(filled), ".".repeat(empty))
                }
                GlyphTier::Unicode | GlyphTier::NerdFont => {
                    format!("♥{}{} {left}%", "▰".repeat(filled), "▱".repeat(empty))
                }
            };
            assert_eq!(bar_at(left, tier), want, "{left} % in {}", tier.key());
        }
    }
    // Unknown is never an empty bar, and an over-window reads `over`, never a percentage.
    let unknown = waiting_scene(|facts| {
        facts.context_used = sourced(
            Fact::Unknown(Reason::NotRecorded),
            FactSource::LatestRequest,
        );
    });
    let over = waiting_scene(|facts| {
        facts.context_used = sourced(Fact::Exact(Tokens::new(110_000)), FactSource::LatestRequest);
        facts.window = sourced(Fact::Exact(Tokens::new(100_000)), FactSource::ModelCatalog);
    });
    for tier in TIERS {
        let (unknown_bar, _) = waiting_blocks(&unknown, tier, 92);
        assert!(
            !unknown_bar.contains('▱') && !unknown_bar.contains('.') && unknown_bar.contains('?'),
            "unknown in {}: {unknown_bar:?}",
            tier.key()
        );
        let (over_bar, _) = waiting_blocks(&over, tier, 92);
        assert!(
            over_bar.ends_with(" over") && !over_bar.contains('%'),
            "over-window in {}: {over_bar:?}",
            tier.key()
        );
        assert_ne!(over_bar, bar_at(0, tier), "over is not 0 % left");
    }
}

fn esc() -> KeyEvent {
    KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)
}

#[test]
fn s5b_a4_an_overlay_keeps_the_drawn_rows_demanded_and_its_subject_first() {
    // I28: opening `I`, the Finder or any other overlay does not change the demand of the list
    // beneath it; the `I` overlay's own subject is demanded first.
    let scene = ledger_scene();
    for width in [80, 92, 187] {
        let mut ui = unicode(ThemeMode::Immersive);
        ui.select(Selection::Card(idle()));
        let bare = demanded(&scene, &mut ui, width, HEIGHT);
        assert_eq!(bare.first(), Some(&idle()), "{width}: the selected first");
        assert_eq!(bare.len(), 6, "{width}: every drawn agent row");
        // `I` on the selection: the same Cards, its subject (the selection) first.
        assert_eq!(
            handle_key(key('I'), &mut ui, &scene.view()),
            KeyOutcome::Handled
        );
        assert_eq!(
            demanded(&scene, &mut ui, width, HEIGHT),
            bare,
            "{width}: `I` keeps the drawn rows"
        );
        // The list's selection moves under the open `I`: the overlay's subject stays first.
        ui.select(Selection::Card(waiting()));
        let under = demanded(&scene, &mut ui, width, HEIGHT);
        assert_eq!(
            under.get(..2),
            Some(&[idle(), waiting()][..]),
            "{width}: the subject, then the selection"
        );
        let as_set = |cards: &[CardId]| cards.iter().cloned().collect::<BTreeSet<_>>();
        assert_eq!(
            as_set(&under),
            as_set(&bare),
            "{width}: the same drawn rows"
        );
        assert_eq!(
            handle_key(esc(), &mut ui, &scene.view()),
            KeyOutcome::Handled
        );
        let closed = demanded(&scene, &mut ui, width, HEIGHT);
        assert_eq!(
            closed.first(),
            Some(&waiting()),
            "{width}: closed, the selection first"
        );
        // The Finder and the key map: the list's demand, unchanged.
        for (opens, label) in [('f', "the Finder"), ('?', "the key map")] {
            assert_eq!(
                handle_key(key(opens), &mut ui, &scene.view()),
                KeyOutcome::Handled,
                "{width}: {label} opens"
            );
            assert!(
                !matches!(ui.overlay(), agentlemancer_ui::Overlay::None),
                "{width}: {label} is open"
            );
            assert_eq!(
                demanded(&scene, &mut ui, width, HEIGHT),
                closed,
                "{width}: under {label}"
            );
            let _ = handle_key(esc(), &mut ui, &scene.view());
        }
    }
}

#[test]
fn s5b_a4_under_an_overlay_folded_scrolled_off_hidden_s_and_plain_rows_stay_undemanded() {
    // I28 changes only what an overlay does; the limits of ADR-0050 Rule 2 stay, overlay or not.
    let open = |scene: &Scene, mut ui: UiState, width: u16, height: u16| {
        ui.select(Selection::Card(idle()));
        ui.set_frame_size(width, height);
        assert_eq!(
            handle_key(key('I'), &mut ui, &scene.view()),
            KeyOutcome::Handled
        );
        demanded(scene, &mut ui, width, height)
    };
    // A folded worktree's Dead agent.
    let got = open(&folded_scene(), unicode(ThemeMode::Immersive), 92, HEIGHT);
    assert!(!got.contains(&dead()), "folded away: {got:?}");
    assert!(
        got.contains(&waiting()),
        "its attention copy is drawn: {got:?}"
    );
    // `.` hides the Dead agent.
    let mut hidden = unicode(ThemeMode::Immersive);
    hidden.set_dead_agents(agentlemancer_ui::DeadAgents::Hidden);
    let got = open(&ledger_scene(), hidden, 92, HEIGHT);
    assert!(!got.contains(&dead()), "d-hidden: {got:?}");
    // A short frame: what the list would draw beneath, nothing scrolled off.
    let scene = ledger_scene();
    let height = 9;
    let got = open(&scene, unicode(ThemeMode::Immersive), 92, height);
    let mut bare_ui = unicode(ThemeMode::Immersive);
    bare_ui.select(Selection::Card(idle()));
    let drawn = drawn_cards(&scene, &bare_ui, 92, height);
    assert!(
        drawn.len() < 6,
        "the short frame scrolls rows off: {drawn:?}"
    );
    for card in [waiting(), done(), busy(), unknown(), dead()] {
        assert_eq!(
            got.contains(&card),
            drawn.contains(&card),
            "{}: demanded under `I` exactly when the list draws it",
            card.session.as_str()
        );
    }
    // S and plain: the subject alone.
    for (label, mode, width) in [
        ("immersive S", ThemeMode::Immersive, 40),
        ("immersive S", ThemeMode::Immersive, 79),
        ("plain", ThemeMode::Plain, 92),
        ("plain", ThemeMode::Plain, 187),
    ] {
        assert_eq!(
            open(&scene, unicode(mode), width, HEIGHT),
            vec![idle()],
            "{label} at {width}"
        );
    }
}

/// A scripted reader for every harness: each Session's first read takes `CHUNKS` in-progress
/// steps, then completes; it records every read and every `forget` (a restart's cold start).
struct Chunked {
    harness: HarnessKind,
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    steps: std::collections::BTreeMap<String, u64>,
}

const CHUNKS: u64 = 3;

impl agentlemancer_core::ports::LedgerReader for Chunked {
    fn harness(&self) -> HarnessKind {
        self.harness
    }
    fn read(
        &mut self,
        request: &agentlemancer_core::ports::LedgerRequest,
    ) -> Result<agentlemancer_core::ports::LedgerStep, agentlemancer_core::ports::LedgerReadError>
    {
        let session = request.session.as_str().to_owned();
        let step = self.steps.entry(session.clone()).or_insert(0);
        *step += 1;
        if let Ok(mut log) = self.log.lock() {
            log.push(format!("read {session}"));
        }
        if *step <= CHUNKS {
            return Ok(agentlemancer_core::ports::LedgerStep::InProgress {
                generation: SourceGeneration::new(1),
                cost: agentlemancer_core::ports::ReadCost::default(),
                read: *step,
                total: Some(CHUNKS + 1),
            });
        }
        Ok(agentlemancer_core::ports::LedgerStep::Complete {
            reading: Box::new(LedgerReading {
                generation: SourceGeneration::new(1),
                coverage: Coverage {
                    bytes: 1,
                    lines: 1,
                    files: 1,
                },
                prices: None,
                facts: LedgerFacts::pending(),
                timing: agentlemancer_core::ledger::TimingEvidence::default(),
                timing_revision: 0,
            }),
            cost: agentlemancer_core::ports::ReadCost::default(),
        })
    }
    fn watch_plan(
        &self,
        request: &agentlemancer_core::ports::LedgerRequest,
    ) -> agentlemancer_core::ports::LedgerWatchPlan {
        agentlemancer_core::ports::LedgerWatchPlan {
            dirs: vec![PathBuf::from("/w")],
            sources: vec![PathBuf::from(format!("/w/{}", request.session.as_str()))],
            containers: Vec::new(),
        }
    }
    fn forget(&mut self, session: &SessionId) {
        self.steps.remove(session.as_str());
        if let Ok(mut log) = self.log.lock() {
            log.push(format!("forget {}", session.as_str()));
        }
    }
}

#[test]
fn s5b_a4_a_first_read_under_way_completes_without_restarting_when_i_opens_and_closes() {
    // I28: "a half-read file is not restarted when `I` closes". The real lane driver is fed the
    // demand `ledger_targets` makes before `I`, with `I` open and after it closed, exactly as the
    // shell sends it (`targets[0]` selected, the rest shown); a drawn Card whose first read is
    // under way when `I` opens finishes that read — no `forget`, no read beyond its chunks.
    use agentlemancer_core::ledger::{LaneCommand, LedgerDemand, LedgerTarget};
    use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver};
    let scene = ledger_scene();
    let mut ui = unicode(ThemeMode::Immersive);
    ui.select(Selection::Card(idle()));
    let log = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let reader = |harness| -> Box<dyn agentlemancer_core::ports::LedgerReader> {
        Box::new(Chunked {
            harness,
            log: std::sync::Arc::clone(&log),
            steps: std::collections::BTreeMap::new(),
        })
    };
    let mut readers = agentlemancer_core::ports::LedgerReaders::new(vec![
        reader(HarnessKind::ClaudeCode),
        reader(HarnessKind::Opencode),
        reader(HarnessKind::Omp),
    ])
    .unwrap();
    let mut driver = LedgerDriver::new();
    let mut request = 0;
    let mut now = 0_u64;
    let mut demand = |driver: &mut LedgerDriver, ui: &mut UiState, now: u64| {
        ui.set_frame_size(92, HEIGHT);
        let targets: Vec<LedgerTarget> =
            agentlemancer_ui::render::ledger_targets(&scene.view(), ui);
        request += 1;
        let mut wakes = Vec::new();
        driver.command(
            LaneCommand::Demand(LedgerDemand {
                request: LedgerRequestId::new(request),
                selected: targets.first().cloned(),
                shown: targets.iter().skip(1).cloned().collect(),
            }),
            ElapsedMillis::new(now),
            &mut wakes,
        );
        targets.into_iter().map(|t| t.card).collect::<Vec<_>>()
    };
    let mut step = |driver: &mut LedgerDriver, now: &mut u64| -> bool {
        let at = ElapsedMillis::new(*now);
        let mut wakes = Vec::new();
        match driver.step(&mut readers, &mut || at, &mut |_, _, _| {}, &mut wakes) {
            Driven::Read => true,
            Driven::Idle(Idle::Until(until)) => {
                *now = until.as_u64().max(*now + 1);
                true
            }
            Driven::Idle(Idle::Blocked | Idle::Exit) => false,
        }
    };
    let reads_of = |log: &[String], session: &str| {
        log.iter()
            .filter(|line| *line == &format!("read {session}"))
            .count()
    };
    let before = demand(&mut driver, &mut ui, now);
    assert!(
        before.len() > 2,
        "a selected Card and drawn rows: {before:?}"
    );
    // Read until a drawn row other than the selected one is half-read.
    let half_read = loop {
        assert!(
            step(&mut driver, &mut now),
            "the driver went idle before a drawn row began"
        );
        let log = log.lock().unwrap().clone();
        if let Some(card) = before.iter().skip(1).find(|card| {
            (1..=usize::try_from(CHUNKS).unwrap()).contains(&reads_of(&log, card.session.as_str()))
        }) {
            break card.clone();
        }
    };
    // `I` opens on the selected agent, the driver reads on, `I` closes.
    assert_eq!(
        handle_key(key('I'), &mut ui, &scene.view()),
        KeyOutcome::Handled
    );
    let under = demand(&mut driver, &mut ui, now);
    assert!(
        under.contains(&half_read),
        "the half-read row stays demanded under `I`: {under:?}"
    );
    for _ in 0..2 {
        step(&mut driver, &mut now);
    }
    assert_eq!(
        handle_key(esc(), &mut ui, &scene.view()),
        KeyOutcome::Handled
    );
    demand(&mut driver, &mut ui, now);
    for _ in 0..256 {
        if !step(&mut driver, &mut now) {
            break;
        }
    }
    let log = log.lock().unwrap().clone();
    assert!(
        !log.iter().any(|line| line.starts_with("forget ")),
        "no first read was abandoned and restarted cold: {log:#?}"
    );
    for card in &before {
        assert_eq!(
            reads_of(&log, card.session.as_str()),
            usize::try_from(CHUNKS).unwrap() + 1,
            "{}: one first read, its chunks and its completion, never again: {log:#?}",
            card.session.as_str()
        );
    }
}
