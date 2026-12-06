//! The one row grammar (`ADR-0035`, `ADR-0037`, Arc 17, R5–R8, R13; Arc 18): the list's rows at
//! every cut the operator uses — 40, 79 (S), 80, 92, 104, 105, 124, 125 and 187 (M, the pane
//! revealed from 105) — in all three glyph tiers.
//!
//! Each test draws real frames through [`draw`] into a `TestBackend` and reads the cells back, so
//! what is asserted is what a terminal shows: the attention rows and their columns, every agent's
//! row under its worktree (the copies, the sections hidden), the selected row's second line and
//! its height (grow, shrink, the click below it, `j`/`k` across it), the divider, the project
//! header's counts, badge glyphs, the reason's precedence, the harness spelling, short names as
//! drawn, the Lineage fold under its head's agent row, and the selection following its agent.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Contested, Crypt, CryptId,
    CryptKind, HarnessKind, ListingProvenance, PaneId, SessionId, StateReason, TickId, Timestamp,
    TrackingState, TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::plan::Intent;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::render::{LIST_CAP, frame_at, pane_width, split_list_column};
use agentlemancer_ui::{
    CatalogView, CockpitFacts, CryptCounts, DeadAgents, Design, GlyphTier, Glyphs, InfoSubject,
    KeyCode, KeyEvent, KeyModifiers, KeyOutcome, ListChoices, MouseButton, MouseEvent,
    MouseEventKind, Notices, PaneFocus, PerState, RoleName, Row, Section, Sections, Selection,
    StateSince, Structure, UiState, UiView, agent_glyph_spans, draw, handle_key, handle_mouse,
    key_help, row_fold, rows,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const FEAT: &str = "/w/proj-feat";

/// The operator's widths and every cut between the layouts: nine in all (Arc 18; s1-anchor
/// review F-4 — was [40, 79, 80, 92, 119, 120, 187]). With L
/// gone, 104 to 187 draw M's list at its cap, the pane beside it from 105.
const WIDTHS: [u16; 9] = [40, 79, 80, 92, 104, 105, 124, 125, 187];

/// Tall enough for every row of every scene here, with the footer below.
const HEIGHT: u16 = 24;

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

/// One worktree row: the main checkout reads `main`, a linked worktree its `short` name — what
/// `reconcile` hands the renderer (Q10).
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

fn tracking(collapsed: &[&str], expanded: &[CardId]) -> TrackingState {
    folded_tracking(collapsed, expanded, &[])
}

/// [`tracking`] with the worktrees at `folded` (their paths) listed in `folded_chambers`.
fn folded_tracking(collapsed: &[&str], expanded: &[CardId], folded: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: collapsed
            .iter()
            .map(|folder| CryptId::new(PathBuf::from(folder)))
            .collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: expanded.iter().cloned().collect(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: folded
            .iter()
            .map(|path| ChamberId::new(PathBuf::from(path)))
            .collect(),
    })
}

/// The owned inputs of a frame.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    /// One project, `proj`, with its main checkout and the linked worktree `proj-feat` (short
    /// name `feat`), holding `cards` where `placement` says (`true`: the main checkout).
    fn new(cards: Vec<(Card, bool)>) -> Self {
        let main: Vec<CardId> = cards
            .iter()
            .filter(|(_, main)| *main)
            .map(|(card, _)| card.id.clone())
            .collect();
        let feat: Vec<CardId> = cards
            .iter()
            .filter(|(_, main)| !*main)
            .map(|(card, _)| card.id.clone())
            .collect();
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
            tracking: tracking(&[], &[]),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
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
            cockpit: &CockpitFacts::EMPTY,
        }
    }

    fn card_mut(&mut self, card: &CardId) -> &mut Card {
        match self
            .derived
            .cards
            .iter_mut()
            .find(|found| &found.id == card)
        {
            Some(found) => found,
            None => panic!("test setup: no Card {card:?}"),
        }
    }
}

/// Every state once: Waiting (cc, cause permission) and Busy (om) and Dead (oc) in `feat`; Done
/// (oc), Idle (cc) and Unknown (om, never signalled) in the main checkout.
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

fn ui_in(tier: GlyphTier) -> UiState {
    ui_with(Glyphs::new(tier, PerState::Distinct))
}

fn ui_with(glyphs: Glyphs) -> UiState {
    UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        glyphs,
    ))
}

/// One frame drawn into a `width` × [`HEIGHT`] buffer.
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

/// The list's part of every line — the list column alone once the detail pane is revealed beside
/// it (from 105) — trailing blanks trimmed.
fn list_lines(buffer: &Buffer, width: u16) -> Vec<String> {
    let list = list_width(width);
    (0..HEIGHT)
        .map(|y| {
            let line = cells(buffer, 0, y, width);
            split_list_column(&line, list).0.trim_end().to_owned()
        })
        .collect()
}

/// The list column's width at frame `width`: the whole frame up to the list's cap, 92
/// (`ADR-0037` "No L"; EDITED Arc 18 slice 2: was `l_list_width` from 120).
fn list_width(width: u16) -> u16 {
    width.min(LIST_CAP)
}

/// The indicator a second line ends with when a vital did not fit: `… I`, `... I` in ascii
/// (ADR-0051).
fn more_of(tier: GlyphTier) -> &'static str {
    match tier {
        GlyphTier::Ascii => "... I",
        GlyphTier::Unicode | GlyphTier::NerdFont => "\u{2026} I",
    }
}

/// A grown second line as the plain presentation draws it, worked out here from ADR-0051's fit
/// rule independently of the renderer: `indent` blanks, today's `pieces` (all pieces, joined), and
/// the plain vitals — all three unknown here: `turns ?`, `context left ?`, `cost ?` — at frame
/// `width`. All three follow when `pieces` and every vital fit the room; otherwise the indicator's
/// room is reserved first, today's pieces are cut (to the tier's cut mark, `…` or ascii `~`) only if
/// they overrun what is left, each vital that still fits is drawn in order, and the indicator follows.
fn with_vitals(tier: GlyphTier, width: u16, indent: usize, pieces: String) -> String {
    let sep = tier.structure(Structure::Separator);
    let more = more_of(tier);
    let cells = |text: &str| text.chars().count();
    let room = usize::from(list_width(width)) - indent;
    let vitals = ["turns ?", "context left ?", "cost ?"];
    let used = cells(&pieces);
    let all: usize = vitals.iter().map(|vital| cells(sep) + cells(vital)).sum();
    let lead = " ".repeat(indent);
    if used + all <= room {
        return format!("{lead}{pieces}{sep}{}", vitals.join(sep));
    }
    let end = room - (cells(sep) + cells(more));
    let (shown, mut cursor) = if used > end {
        let kept: String = pieces.chars().take(end - 1).collect();
        (
            format!("{kept}{}", tier.structure(Structure::Truncate)),
            end,
        )
    } else {
        (pieces, used)
    };
    let mut drawn = vec![shown];
    for vital in vitals {
        let need = cells(sep) + cells(vital);
        if cursor + need <= end {
            drawn.push(vital.to_owned());
            cursor += need;
        }
    }
    drawn.push(more.to_owned());
    format!("{lead}{}", drawn.join(sep))
}

fn is_s(width: u16) -> bool {
    width < 80
}

/// The frame line `row` is placed on this frame, from the frame's own geometry.
fn line_of(view: &UiView<'_>, ui: &UiState, width: u16, row: &Row) -> u16 {
    let layout = frame_at(view, ui, width, HEIGHT);
    match layout.list.placed.iter().find(|placed| &placed.row == row) {
        Some(placed) => placed.y,
        None => panic!("{row:?} is not placed at {width}: {:?}", layout.list.placed),
    }
}

fn attention(card: CardId, section: Section) -> Row {
    Row::AttentionCard { card, section }
}

/// An attention row's columns at list width `list` in M under `per_state = true` (Arc 18,
/// R1), each measured from the right edge: the age (5), then to its left the reason
/// (a fixed 24), the harness (4) and the worktree (16). Returns the place column's x, the harness
/// column's x and the reason column's x and width.
fn m_columns(list: u16) -> (u16, u16, u16, u16) {
    let reason = list - 5 - 24;
    (reason - 20, reason - 4, reason, 24)
}

// ---- the grammar at every cut, in every tier ---------------------------------------------------

#[test]
fn attention_rows_draw_glyph_title_and_age_and_m_adds_project_harness_and_reason() {
    // EDITED (2026-10-24, the operator's ruling): M's first line names the project, not the
    // worktree — the worktree is on the selected row's second line.
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let linked = tier.structure(Structure::ChamberLinked);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let y = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
            let context = format!("{} at {width}", tier.key());
            assert_eq!(
                cells(&buffer, 0, y, 20),
                format!(" {} answer the prompt", tier.state(CardState::Waiting)),
                "{context}: ` g ` then the title"
            );
            assert_eq!(
                cells(&buffer, list - 1, y, 1),
                "?",
                "{context}: the age, last"
            );
            let row = cells(&buffer, 0, y, list);
            if is_s(width) {
                assert!(
                    !row.contains(" cc") && !row.contains("permission") && !row.contains("proj"),
                    "{context}: S has no project, harness or reason column: {row:?}"
                );
            } else {
                let (place, harness, reason, _) = m_columns(list);
                assert_eq!(cells(&buffer, place, y, 5), "proj ", "{context}");
                assert!(
                    !row.contains(&format!("{linked} feat")),
                    "{context}: no worktree on the first line: {row:?}"
                );
                assert_eq!(cells(&buffer, harness, y, 3), "cc ", "{context}");
                assert_eq!(cells(&buffer, reason, y, 10), "permission", "{context}");
            }
        }
    }
}

#[test]
fn quiet_rows_are_the_idle_unknown_and_dead_agents_under_their_worktrees() {
    // EDITED (Arc 18 slice 4, R3, R4): an agent row's glyph moved from column 4 to 5; a
    // worktree row lost its `> ` prefix slot to the fold arrow at column 1 (`▾`: both worktrees
    // have agent rows under them, open).
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let open = tier.structure(Structure::FoldOpen);
        for width in WIDTHS {
            let lines = list_lines(&frame(width, &view, &ui), width);
            let context = format!("{} at {width}", tier.key());
            for (state, title, harness) in [
                (CardState::Idle, "tidy up", "cc"),
                (CardState::Unknown, "silent one", "om"),
                (CardState::Dead, "old spike", "oc"),
            ] {
                let head = format!("     {} {title}", tier.state(state));
                let Some(line) = lines.iter().find(|line| line.starts_with(&head)) else {
                    panic!("{context}: no quiet row {head:?} in {lines:?}");
                };
                assert!(line.ends_with('?'), "{context}: the age ends it: {line:?}");
                assert_eq!(
                    line.contains(&format!(" {harness} ")),
                    !is_s(width),
                    "{context}: the harness column is M's: {line:?}"
                );
            }
            // EDITED (Arc 18 slice 3, `ADR-0037` C1): was "listed once, in its section"; a Waiting,
            // Done or Busy agent is now listed in its section and, as its agent row, under its
            // worktree — never a third time.
            for title in ["answer the prompt", "ship the notes", "refactor the parser"] {
                assert_eq!(
                    lines.iter().filter(|line| line.contains(title)).count(),
                    2,
                    "{context}: {title:?} is listed in its section and under its worktree: {lines:?}"
                );
            }
            let main = format!("{} main", tier.structure(Structure::ChamberMain));
            let feat = format!("{} feat", tier.structure(Structure::ChamberLinked));
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!(" {open} {main}")))
            );
            assert!(
                lines
                    .iter()
                    .any(|line| line.starts_with(&format!(" {open} {feat}")))
            );
        }
    }
}

#[test]
fn the_divider_spans_the_list_after_the_sections_and_the_header_counts_without_n_or_f() {
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let lines = list_lines(&buffer, width);
            let list = usize::from(list_width(width));
            let context = format!("{} at {width}", tier.key());
            let rule = tier.structure(Structure::Divider).repeat(list);
            let Some(at) = lines.iter().position(|line| *line == rule) else {
                panic!("{context}: no divider {rule:?} in {lines:?}");
            };
            assert!(
                lines[1].starts_with("NEEDS YOU 2") && lines[at - 3].starts_with("WORKING 1"),
                "{context}: the divider follows the sections: {lines:?}"
            );
            let counts = format!(
                "{}1 {}1 {}1",
                tier.state(CardState::Waiting),
                tier.state(CardState::Done),
                tier.state(CardState::Busy)
            );
            let header = &lines[at + 1];
            assert!(
                header.contains("proj") && header.ends_with(&counts),
                "{context}: the header's counts end it — no `(N)`, no `f`: {header:?}"
            );
            assert!(
                lines
                    .iter()
                    .all(|line| !line.ends_with("b x") && !line.contains(" b x")),
                "{context}: no action strip anywhere: {lines:?}"
            );
        }
    }
}

#[test]
fn the_divider_and_the_counts_draw_in_their_roles_and_the_ages_in_theirs() {
    // REWRITTEN (s3-rows F-5): the 40-column Unicode check, at every cut in every tier, reading
    // each layout's own columns — Done's age included. EDITED (Arc 18 slice 4, R4): a quiet
    // row's title is read at column 7, where R4 moved it from 6.
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width}", tier.key());
            let fg = |x: u16, y: u16| buffer.cell((x, y)).map_or(Color::Reset, |cell| cell.fg);
            let divider = line_of(&view, &ui, width, &Row::Divider);
            for x in 0..list {
                assert_eq!(
                    fg(x, divider),
                    theme.color(RoleName::SurfaceRule),
                    "{context}: the divider at {x}"
                );
            }
            // The Needs you header wears the colour that summons a human, so a section that only
            // exists while someone is needed is seen at a glance; Working stays passive ink
            // (2026-10-21).
            let lines = list_lines(&buffer, width);
            for (word, role) in [
                ("NEEDS YOU", RoleName::StateWaiting),
                ("WORKING", RoleName::TextDim),
            ] {
                let Some(y) = lines.iter().position(|line| line.starts_with(word)) else {
                    panic!("{context}: no {word} header in {lines:?}");
                };
                let y = u16::try_from(y).unwrap_or(u16::MAX);
                for x in 0..u16::try_from(word.len()).unwrap_or(0) {
                    assert_eq!(fg(x, y), theme.color(role), "{context}: {word} at {x}");
                }
            }
            let header = divider + 1;
            let last_cell_of = |symbol: &str| {
                (0..list)
                    .rev()
                    .find(|x| {
                        buffer
                            .cell((*x, header))
                            .is_some_and(|cell| cell.symbol() == symbol)
                    })
                    .unwrap_or_else(|| panic!("{context}: no {symbol:?} in the project header"))
            };
            for state in [CardState::Waiting, CardState::Done, CardState::Busy] {
                let glyph = last_cell_of(tier.state(state));
                for x in [glyph, glyph + 1] {
                    assert_eq!(
                        fg(x, header),
                        theme.state_color(state),
                        "{context}: the {state:?} count at {x}"
                    );
                }
            }
            // An attention row's age wears its state's colour; a quiet row's age and title are
            // quieter.
            let age = list - 1;
            for (card, section, state) in [
                (waiting(), Section::NeedsYou, CardState::Waiting),
                (done(), Section::NeedsYou, CardState::Done),
                (busy(), Section::Working, CardState::Busy),
            ] {
                let y = line_of(&view, &ui, width, &attention(card, section));
                assert_eq!(
                    fg(age, y),
                    theme.state_color(state),
                    "{context}: the {state:?} age"
                );
            }
            for (card, title) in [
                (idle(), RoleName::TextSecondary),
                (unknown(), RoleName::TextSecondary),
                (dead(), RoleName::StateDead),
            ] {
                let y = line_of(&view, &ui, width, &Row::Card { card: card.clone() });
                assert_eq!(
                    fg(age, y),
                    theme.color(RoleName::TextDim),
                    "{context}: {card:?}'s age"
                );
                assert_eq!(fg(7, y), theme.color(title), "{context}: {card:?}'s title");
            }
        }
    }
}

#[test]
fn the_divider_is_drawn_only_when_a_section_has_a_row_and_a_click_on_it_does_nothing() {
    let quiet = Scene::new(vec![(card(idle(), CardState::Idle, "tidy up"), true)]);
    assert!(
        !rows(&quiet.view(), ListChoices::default()).contains(&Row::Divider),
        "no section, no divider"
    );
    let scene = estate();
    let view = scene.view();
    let mut ui = UiState::new();
    let y = line_of(&view, &ui, 40, &Row::Divider);
    let before = ui.clone();
    let outcome = handle_mouse(left_click(5, y), &mut ui, &view, 40, HEIGHT);
    assert_eq!(outcome, KeyOutcome::Ignored);
    assert_eq!(ui, before, "the divider is passive ink");
}

#[test]
fn a_collapsed_project_still_counts_what_needs_you_and_zero_counts_are_not_drawn() {
    // EDITED (Arc 18 slice 4, R3): the header starts with its arrow at column 0, no `  `
    // selection-prefix slot before it.
    let mut scene = estate();
    scene.tracking = tracking(&[PROJ], &[]);
    let rows = rows(&scene.view(), ListChoices::default());
    assert!(rows.iter().any(|row| matches!(
        row,
        Row::CryptHeader {
            collapsed: true,
            counts: CryptCounts {
                waiting: 1,
                done: 1,
                busy: 1
            },
            ..
        }
    )));
    let lines = list_lines(&frame(40, &scene.view(), &UiState::new()), 40);
    assert!(
        lines.iter().any(|line| line.starts_with("▸ proj❯ ")
            && line.ends_with(" ◆1 ✓1 ◐1")
            && line.chars().count() == 40),
        "the counts end the header at the list's right edge: {lines:?}"
    );

    let quiet = Scene::new(vec![(card(idle(), CardState::Idle, "tidy up"), true)]);
    let lines = list_lines(&frame(40, &quiet.view(), &UiState::new()), 40);
    assert_eq!(
        lines[0], "▾ proj❯",
        "nothing to count, nothing drawn: {lines:?}"
    );
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

// ---- the selected row ---------------------------------------------------------------------------

#[test]
fn the_selected_attention_row_grows_with_its_worktree_harness_and_reason_at_every_width() {
    // EDITED (the operator's ruling, 2026-10-21): the second line says the same three things in
    // every band — it was S's alone, and M's grew only to repeat a cut title.
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let mut ui = ui_in(tier);
        ui.select(Selection::Attention(waiting(), Section::NeedsYou));
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let row = attention(waiting(), Section::NeedsYou);
            let y = line_of(&view, &ui, width, &row);
            let layout = frame_at(&view, &ui, width, HEIGHT);
            let placed = layout.list.placed.iter().find(|placed| placed.row == row);
            assert_eq!(placed.map(|placed| placed.lines), Some(2), "{}", tier.key());
            let sep = tier.structure(Structure::Separator);
            let linked = tier.structure(Structure::ChamberLinked);
            let second = with_vitals(
                tier,
                width,
                3,
                format!("{linked} feat{sep}cc{sep}permission"),
            );
            assert_eq!(
                list_lines(&buffer, width)[usize::from(y) + 1],
                second,
                "{} at {width}",
                tier.key()
            );
            assert_eq!(
                cells(&buffer, 1, y + 2, 1),
                tier.state(CardState::Done),
                "{} at {width}: the next row is drawn below the grown one",
                tier.key()
            );
        }
    }
}

#[test]
fn in_m_a_cut_title_is_never_repeated_on_the_second_line_and_a_badge_word_follows_the_reason() {
    // REWRITTEN (the operator's ruling, 2026-10-21) from
    // `in_m_and_l_the_selected_row_grows_only_when_something_is_cut_or_badged`: M's second line
    // repeated a cut title whole, which read as the title twice. It now says where, which harness
    // and why, as S's does, and a badge's word follows.
    const LONG: &str = "ship the release notes for the arc seventeen polish before the review net";
    let mut scene = estate();
    scene.card_mut(&done()).title = LONG.to_owned();
    scene.card_mut(&busy()).shadowrealm = true;
    let view = scene.view();
    let word =
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Shadowrealm, UiState::new().words());
    for tier in TIERS {
        let sep = tier.structure(Structure::Separator);
        let main = tier.structure(Structure::ChamberMain);
        let linked = tier.structure(Structure::ChamberLinked);
        for width in [80_u16, 92, 104, 105, 124, 125, 187] {
            let second_of = |card: CardId, section| {
                let mut ui = ui_in(tier);
                ui.select(Selection::Attention(card.clone(), section));
                let layout = frame_at(&view, &ui, width, HEIGHT);
                let found = layout
                    .list
                    .placed
                    .iter()
                    .find(|placed| placed.row == attention(card.clone(), section))
                    .map(|placed| (placed.y, placed.lines));
                let buffer = frame(width, &view, &ui);
                found.map(|(y, lines)| {
                    (
                        lines,
                        list_lines(&buffer, width)[usize::from(y) + 1].clone(),
                    )
                })
            };
            let context = format!("{} at {width}", tier.key());
            assert_eq!(
                second_of(done(), Section::NeedsYou),
                Some((
                    2,
                    with_vitals(tier, width, 3, format!("{main} main{sep}oc{sep}Done"))
                )),
                "{context}: a cut title is not on the second line"
            );
            assert_eq!(
                second_of(busy(), Section::Working),
                Some((
                    2,
                    with_vitals(
                        tier,
                        width,
                        3,
                        format!("{linked} feat{sep}om{sep}Busy{sep}{word}")
                    )
                )),
                "{context}: the badge's word follows the reason"
            );
        }
    }
}

#[test]
fn in_m_the_fixed_reason_column_holds_the_longest_reason_whole() {
    // REWRITTEN (Arc 18 slice 1, R1) from
    // `in_m_a_cut_reason_grows_the_selected_row_and_reads_whole_on_its_second_line`: the reason
    // column is a fixed 24 cells, no longer `min(36, (w − 28) · 2/5)` (20 at 80), so the longest
    // reason word, `attention unconfirmed` (21), is whole at every M width. EDITED (2026-10-21):
    // the selected row grows in M too now, so its line count is no longer asserted here.
    let mut scene = estate();
    scene.card_mut(&waiting()).reason = StateReason::AttentionUncorroborated;
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Attention(waiting(), Section::NeedsYou));
    let row = attention(waiting(), Section::NeedsYou);
    for width in [80_u16, 92, 119, 120, 187] {
        let buffer = frame(width, &view, &ui);
        let y = line_of(&view, &ui, width, &row);
        let (_, _, reason, len) = m_columns(list_width(width));
        assert_eq!(
            cells(&buffer, reason, y, len).trim_end(),
            "attention unconfirmed",
            "at {width}"
        );
    }
}

#[test]
fn moving_the_selection_off_a_grown_row_shrinks_it_and_j_and_k_cross_it() {
    let scene = estate();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Attention(waiting(), Section::NeedsYou));
    let grown = frame_at(&view, &ui, 40, HEIGHT).list.heights;
    assert_eq!(
        handle_key(key(KeyCode::Char('j')), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(done(), Section::NeedsYou)),
        "j steps from the grown row to the row below it"
    );
    let moved = frame_at(&view, &ui, 40, HEIGHT).list.heights;
    assert_eq!(
        (grown[1], grown[2]),
        (2, 1),
        "the selected row grew, nothing else"
    );
    assert_eq!(
        (moved[1], moved[2]),
        (1, 2),
        "the old one shrank, the new one grew"
    );
    assert_eq!(
        handle_key(key(KeyCode::Char('k')), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(waiting(), Section::NeedsYou))
    );
}

#[test]
fn a_click_on_either_line_of_a_grown_row_hits_it_and_one_below_hits_the_row_drawn_there() {
    let scene = estate();
    let view = scene.view();
    let mut selected = UiState::new();
    selected.select(Selection::Attention(waiting(), Section::NeedsYou));
    let y = line_of(
        &view,
        &selected,
        40,
        &attention(waiting(), Section::NeedsYou),
    );

    let mut ui = selected.clone();
    let outcome = handle_mouse(left_click(10, y + 1), &mut ui, &view, 40, HEIGHT);
    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "the second line is the row's own"
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(waiting(), Section::NeedsYou))
    );

    let mut ui = selected.clone();
    let _ = handle_mouse(left_click(10, y + 2), &mut ui, &view, 40, HEIGHT);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(done(), Section::NeedsYou)),
        "the line below a grown row is the row drawn there"
    );
}

// ---- badges, reasons, harnesses, short names ---------------------------------------------------

#[test]
fn badge_glyphs_take_one_cell_each_out_of_the_title_and_their_words_are_on_the_grown_line() {
    let mut scene = estate();
    let head = scene.card_mut(&waiting());
    head.contested = Some(Contested {
        first: PaneId::new(3),
        second: PaneId::new(7),
        rest: Vec::new(),
    });
    head.shadowrealm = true;
    head.detached = true;
    head.lineage = CardLineage {
        superseded: true,
        folded: vec![id(HarnessKind::ClaudeCode, "ancestor")],
    };
    scene.card_mut(&idle()).lineage.folded = vec![id(HarnessKind::ClaudeCode, "older")];
    let view = scene.view();
    for tier in TIERS {
        let badges: String = [
            agentlemancer_ui::Badge::Contested,
            agentlemancer_ui::Badge::Shadowrealm,
            agentlemancer_ui::Badge::Detached,
            agentlemancer_ui::Badge::Lineage,
            agentlemancer_ui::Badge::Superseded,
        ]
        .into_iter()
        .map(|badge| tier.badge(badge))
        .collect();
        for width in WIDTHS {
            let mut ui = ui_in(tier);
            ui.select(Selection::Attention(waiting(), Section::NeedsYou));
            let buffer = frame(width, &view, &ui);
            let y = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
            let list = list_width(width);
            let title_column = if is_s(width) {
                list - 8
            } else {
                m_columns(list).0 - 3
            };
            let context = format!("{} at {width}", tier.key());
            assert_eq!(
                cells(&buffer, 3 + title_column - 6, y, 6),
                format!("{badges} "),
                "{context}"
            );
            let second = list_lines(&buffer, width)[usize::from(y) + 1].clone();
            for word in ["contested: 3, 7", "lineage: 1"] {
                assert!(
                    second.contains(word)
                        || second.ends_with(&format!(
                            "{}{}{}",
                            tier.structure(Structure::Truncate),
                            tier.structure(Structure::Separator),
                            more_of(tier)
                        )),
                    "{context}: {second:?}"
                );
            }
            let lines = list_lines(&buffer, width);
            let lineage = tier.badge(agentlemancer_ui::Badge::Lineage);
            assert!(
                lines
                    .iter()
                    .any(|line| line.contains("tidy up") && line.contains(lineage)),
                "{context}: a quiet head shows its lineage glyph: {lines:?}"
            );
        }
    }
}

#[test]
fn the_reason_is_the_honesty_word_then_the_cause_then_the_plain_state_word() {
    let cases = [
        (
            StateReason::SignalsAgree,
            None,
            CardState::Waiting,
            "Waiting",
        ),
        (
            StateReason::SignalsAgree,
            Some(Cause::Question),
            CardState::Waiting,
            "question",
        ),
        (
            StateReason::ScreenCorroborated,
            Some(Cause::Form),
            CardState::Waiting,
            "form",
        ),
        (
            StateReason::ScreenCorroborated,
            None,
            CardState::Waiting,
            "screen",
        ),
        (
            StateReason::AttentionUncorroborated,
            Some(Cause::Permission),
            CardState::Waiting,
            "attention unconfirmed",
        ),
        (StateReason::SignalsAgree, None, CardState::Done, "Done"),
        (StateReason::SignalsAgree, None, CardState::Busy, "Busy"),
        (
            StateReason::JustSpawned { millis: 0 },
            None,
            CardState::Busy,
            "starting",
        ),
    ];
    for (reason, cause, state, word) in cases {
        let one = card(waiting(), state, "x");
        let scene = Scene::new(vec![(
            Card {
                reason,
                cause,
                ..one
            },
            false,
        )]);
        let view = scene.view();
        let section = if state == CardState::Busy {
            Section::Working
        } else {
            Section::NeedsYou
        };
        // M's reason column.
        let ui = UiState::new();
        let buffer = frame(92, &view, &ui);
        let y = line_of(&view, &ui, 92, &attention(waiting(), section));
        let (_, _, at, len) = m_columns(92);
        let drawn = cells(&buffer, at, y, len);
        assert_eq!(drawn.trim_end(), word, "{reason:?} {cause:?} {state:?}");
        // S's second line.
        let mut ui = UiState::new();
        ui.select(Selection::Attention(waiting(), section));
        let buffer = frame(40, &view, &ui);
        let y = line_of(&view, &ui, 40, &attention(waiting(), section));
        let second = cells(&buffer, 0, y + 1, 40);
        let linked = GlyphTier::Unicode.structure(Structure::ChamberLinked);
        let sep = GlyphTier::Unicode.structure(Structure::Separator);
        assert_eq!(
            second.trim_end(),
            with_vitals(
                GlyphTier::Unicode,
                40,
                3,
                format!("{linked} feat{sep}cc{sep}{word}")
            ),
            "{second:?}: the reason is today's last piece, cut only by the indicator's room"
        );
    }
}

#[test]
fn the_harness_column_spells_cc_oc_and_om() {
    let scene = estate();
    let view = scene.view();
    let ui = UiState::new();
    for width in [80_u16, 92, 119, 120, 187] {
        let buffer = frame(width, &view, &ui);
        let (_, harness, _, _) = m_columns(list_width(width));
        for (card, section, spelled) in [
            (waiting(), Section::NeedsYou, "cc"),
            (done(), Section::NeedsYou, "oc"),
            (busy(), Section::Working, "om"),
        ] {
            let y = line_of(&view, &ui, width, &attention(card, section));
            assert_eq!(cells(&buffer, harness, y, 2), spelled, "at {width}");
        }
        for (card, spelled) in [(idle(), "cc"), (unknown(), "om"), (dead(), "oc")] {
            let y = line_of(&view, &ui, width, &Row::Card { card });
            assert_eq!(
                cells(&buffer, harness, y, 2),
                spelled,
                "quiet row at {width}: its harness under the attention rows' harness"
            );
        }
    }
}

#[test]
fn worktree_rows_and_a_selected_attention_rows_second_line_draw_the_short_name_minted_inert() {
    // EDITED (Arc 18 slice 4, R3): a worktree row reads its fold arrow at column 1 (`▾`:
    // open, with agent rows under it) where the `> ` prefix slot was.
    let mut scene = estate();
    scene.derived.crypts[0].chambers[1].short = "fe\u{1b}]0;x\u{7}at".to_owned();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let main = tier.structure(Structure::ChamberMain);
        let open = tier.structure(Structure::FoldOpen);
        let linked = tier.structure(Structure::ChamberLinked);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let lines = list_lines(&buffer, width);
            let context = format!("{} at {width}", tier.key());
            let rendered = lines.join("\n");
            assert!(
                !rendered.contains('\u{1b}') && !rendered.contains('\u{7}'),
                "{context}: {lines:?}"
            );
            assert!(
                !rendered.contains("proj-feat"),
                "{context}: the full folder name is not the row's: {lines:?}"
            );
            let short = format!(" {open} {linked} fe");
            assert!(
                lines.iter().any(|line| line.starts_with(&short)),
                "{context}: {lines:?}"
            );
            let main = format!(" {open} {main} main");
            assert!(
                lines.iter().any(|line| line.starts_with(&main)),
                "{context}: {lines:?}"
            );
            // EDITED (2026-10-24): the worktree left the attention row's first line for the
            // project; its short name is on the selected row's second line, as inert.
            let mut selected = ui_in(tier);
            let row = attention(busy(), Section::Working);
            selected.select(Selection::Attention(busy(), Section::Working));
            let grown = frame(width, &view, &selected);
            let y = line_of(&view, &selected, width, &row);
            assert_eq!(
                cells(&grown, 3, y + 1, 4),
                format!("{linked} fe"),
                "{context}"
            );
            let grown = list_lines(&grown, width).join("\n");
            assert!(
                !grown.contains('\u{1b}') && !grown.contains('\u{7}'),
                "{context}: {grown:?}"
            );
        }
    }
}

#[test]
fn two_worktrees_sharing_a_folder_name_draw_their_distinguishing_tails() {
    // Their short names read alike, so the rows would be two places the user cannot tell apart
    // (`ADR-0031`): the distinguishing tail is drawn instead.
    let mut scene = estate();
    scene.derived.crypts[0].chambers.extend([
        chamber("/w/team-a/fix", false, "fix", &[]),
        chamber("/w/team-b/fix", false, "fix", &[]),
    ]);
    let lines = list_lines(&frame(40, &scene.view(), &UiState::new()), 40);
    for tail in ["team-a/fix", "team-b/fix"] {
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(&format!("   ψ {tail}"))),
            "{tail}: {lines:?}"
        );
    }
}

#[test]
fn a_title_the_columns_cut_ends_in_the_truncation_mark_at_every_cut_in_every_tier() {
    let mut scene = estate();
    let long = "an agent title far longer than any title column the list can give it at any of the \
                widths the operator uses";
    scene.card_mut(&waiting()).title = long.to_owned();
    scene.card_mut(&idle()).title = long.to_owned();
    let view = scene.view();
    let mark = Structure::Truncate.tier_default();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width}", tier.key());
            let y = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
            let column = if is_s(width) {
                list - 8
            } else {
                m_columns(list).0 - 3
            };
            assert_eq!(
                cells(&buffer, 3 + column - 2, y, 2),
                format!("{mark} "),
                "{context}"
            );
            let y = line_of(&view, &ui, width, &Row::Card { card: idle() });
            let quiet = list - 11 - if is_s(width) { 0 } else { 28 };
            assert_eq!(
                cells(&buffer, 6 + quiet - 2, y, 2),
                format!("{mark} "),
                "{context}"
            );
        }
    }
}

// ---- the copies: every agent under its worktree (`ADR-0037`, Arc 18) ---------------------------

/// The widths the copies are read at: S, M at its cap, and M with the curated detail beside it.
const COPY_WIDTHS: [u16; 3] = [40, 92, 187];

/// The rows `view` flattens to under `sections`, Dead agents shown.
fn rows_with(view: &UiView<'_>, sections: Sections) -> Vec<Row> {
    rows(
        view,
        ListChoices {
            dead: DeadAgents::Shown,
            sections,
        },
    )
}

#[test]
fn a_waiting_agent_has_an_attention_row_and_an_agent_row_under_its_worktree() {
    // EDITED (Arc 18 slice 4, R4): the agent row's glyph is read at column 5 (was 4).
    let scene = estate();
    let view = scene.view();
    let all = rows(&view, ListChoices::default());
    for (card, section) in [
        (waiting(), Section::NeedsYou),
        (done(), Section::NeedsYou),
        (busy(), Section::Working),
    ] {
        assert!(all.contains(&attention(card.clone(), section)), "{all:?}");
        assert!(all.contains(&Row::Card { card }), "{all:?}");
    }
    let feat = all.iter().position(|row| row == &feat_row());
    let agent = all
        .iter()
        .position(|row| row == &Row::Card { card: waiting() });
    assert!(
        matches!((feat, agent), (Some(feat), Some(agent)) if agent == feat + 1),
        "the Waiting agent's row is the first under its worktree: {all:?}"
    );
    assert_eq!(
        all.iter()
            .filter(|row| matches!(row, Row::Card { .. }))
            .count(),
        6,
        "every agent has its agent row: {all:?}"
    );
    for tier in TIERS {
        let ui = ui_in(tier);
        let glyph = tier.state(CardState::Waiting);
        for width in COPY_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let lines = list_lines(&buffer, width);
            let on_top = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
            let under = line_of(&view, &ui, width, &Row::Card { card: waiting() });
            assert!(
                lines[usize::from(on_top)].starts_with(&format!(" {glyph} answer the prompt")),
                "{context}: {lines:?}"
            );
            assert!(
                lines[usize::from(under)].starts_with(&format!("     {glyph} answer the prompt")),
                "{context}: {lines:?}"
            );
            assert_eq!(
                under,
                line_of(&view, &ui, width, &feat_row()) + 1,
                "{context}: directly under its worktree"
            );
            assert_eq!(
                lines
                    .iter()
                    .filter(|line| line.contains("answer the prompt"))
                    .count(),
                2,
                "{context}: {lines:?}"
            );
            let list = list_width(width);
            assert_eq!(
                cells(&buffer, list - 1, under, 1),
                "?",
                "{context}: its age"
            );
            if !is_s(width) {
                // M: the agent row's harness and reason line up under the attention row's, and
                // its reason is the one the attention row shows.
                let (_, harness, reason, len) = m_columns(list);
                for (card, section) in [
                    (waiting(), Section::NeedsYou),
                    (done(), Section::NeedsYou),
                    (busy(), Section::Working),
                ] {
                    let top = line_of(&view, &ui, width, &attention(card.clone(), section));
                    let tree = line_of(&view, &ui, width, &Row::Card { card: card.clone() });
                    assert_eq!(
                        cells(&buffer, harness, tree, 4),
                        cells(&buffer, harness, top, 4),
                        "{context}: {card:?}'s harness"
                    );
                    assert_eq!(
                        cells(&buffer, reason, tree, len),
                        cells(&buffer, reason, top, len),
                        "{context}: {card:?}'s reason"
                    );
                }
                assert_eq!(cells(&buffer, reason, under, 10), "permission", "{context}");
                let idle_y = line_of(&view, &ui, width, &Row::Card { card: idle() });
                assert!(
                    cells(&buffer, reason, idle_y, len).trim().is_empty(),
                    "{context}: a quiet row's reason is blank"
                );
            }
        }
    }
}

#[test]
fn an_agent_row_of_an_agent_that_needs_you_or_works_reads_like_its_attention_row() {
    // Its title drawn like the attention row's, its glyph and age in the state's
    // colour; a quiet row keeps its quieter title and dim age (checked beside the divider's roles).
    // EDITED (Arc 18 slice 4, R4): the agent row's glyph is read at 5 and its title at 7
    // (were 4 and 6).
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let fg = |x: u16, y: u16| buffer.cell((x, y)).map_or(Color::Reset, |cell| cell.fg);
            let age = list_width(width) - 1;
            for (card, section, state) in [
                (waiting(), Section::NeedsYou, CardState::Waiting),
                (done(), Section::NeedsYou, CardState::Done),
                (busy(), Section::Working, CardState::Busy),
            ] {
                let top = line_of(&view, &ui, width, &attention(card.clone(), section));
                let tree = line_of(&view, &ui, width, &Row::Card { card: card.clone() });
                let color = theme.state_color(state);
                assert_eq!(fg(age, tree), color, "{context}: the {state:?} age");
                assert_eq!(fg(5, tree), color, "{context}: the {state:?} glyph");
                assert_eq!(fg(7, tree), fg(3, top), "{context}: the {state:?} title");
            }
        }
    }
}

#[test]
fn j_and_k_walk_both_rows_of_a_waiting_agent_and_never_jump_back() {
    let scene = estate();
    let view = scene.view();
    let walk: Vec<Selection> = rows(&view, ListChoices::default())
        .iter()
        .filter_map(Row::selection)
        .collect();
    let on_top = Selection::Attention(waiting(), Section::NeedsYou);
    let under = Selection::Card(waiting());
    let (Some(from), Some(to)) = (
        walk.iter().position(|selection| *selection == on_top),
        walk.iter().position(|selection| *selection == under),
    ) else {
        panic!("both rows are selectable: {walk:?}");
    };
    let mut ui = UiState::new();
    ui.select(on_top);
    for expected in &walk[from + 1..=to] {
        assert_eq!(
            handle_key(key(KeyCode::Char('j')), &mut ui, &view),
            KeyOutcome::Handled
        );
        assert_eq!(ui.selection(), Some(expected), "j steps one row down");
    }
    for expected in walk[from..to].iter().rev() {
        assert_eq!(
            handle_key(key(KeyCode::Char('k')), &mut ui, &view),
            KeyOutcome::Handled
        );
        assert_eq!(ui.selection(), Some(expected), "k steps one row up");
    }
}

#[test]
fn a_click_on_either_row_selects_that_row_both_wear_the_arming_and_either_armed_row_jumps() {
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    let armed_tint = theme.color(RoleName::SurfaceArmed);
    let on_top = attention(waiting(), Section::NeedsYou);
    let under = Row::Card { card: waiting() };
    for width in COPY_WIDTHS {
        for (first, second) in [(&on_top, &under), (&under, &on_top)] {
            let context = format!("at {width}, armed on {first:?}");
            let mut ui = ui_in(GlyphTier::Unicode);
            ui.set_frame_size(width, HEIGHT);
            let click = |ui: &mut UiState, row: &Row| {
                let y = line_of(&view, ui, width, row);
                handle_mouse(left_click(10, y), ui, &view, width, HEIGHT)
            };
            for row in [second, first] {
                assert_eq!(click(&mut ui, row), KeyOutcome::Handled, "{context}");
                assert_eq!(ui.selection(), row.selection().as_ref(), "{context}");
                assert!(
                    ui.armed().is_none(),
                    "{context}: a first click only selects"
                );
            }
            assert_eq!(click(&mut ui, first), KeyOutcome::Handled, "{context}");
            assert_eq!(
                ui.armed().and_then(agentlemancer_ui::Armed::card),
                Some(&waiting()),
                "{context}: the second click arms the agent"
            );
            let buffer = frame(width, &view, &ui);
            for row in [first, second] {
                let y = line_of(&view, &ui, width, row);
                assert_eq!(bg_at(&buffer, 0, y), Some(armed_tint), "{context}: {row:?}");
                assert_eq!(
                    cells(&buffer, 0, y, 1),
                    GlyphTier::Unicode.structure(Structure::Armed),
                    "{context}: {row:?} wears the mark"
                );
            }
            assert_eq!(
                click(&mut ui, second),
                KeyOutcome::Act(Intent::Jump { card: waiting() }),
                "{context}: a click on the other armed row goes to the agent"
            );
            assert!(ui.armed().is_none(), "{context}: and disarms");
        }
    }
}

#[test]
fn a_busy_agent_going_idle_loses_its_attention_row_and_keeps_its_agent_row() {
    // REWRITTEN (Arc 18 slice 3, `ADR-0037` C1) from
    // `a_busy_card_going_idle_moves_from_working_to_its_worktree_on_the_next_derive`: Busy is no
    // longer listed in Working only, so its row under the worktree is there before and after,
    // in the same place; the surviving claims are that Working goes with its last agent and
    // that the row under the worktree reads Idle. EDITED (Arc 18 slice 4, R4): the agent
    // row's glyph is read at column 5 (was 4).
    let mut scene = estate();
    let under_feat = |all: &[Row]| {
        let feat = all.iter().position(|row| row == &feat_row());
        let agent = all
            .iter()
            .position(|row| row == &Row::Card { card: busy() });
        matches!((feat, agent), (Some(feat), Some(agent)) if agent == feat + 2)
    };
    let before = rows(&scene.view(), ListChoices::default());
    assert!(before.contains(&attention(busy(), Section::Working)));
    assert!(under_feat(&before), "Busy has its agent row: {before:?}");

    scene.card_mut(&busy()).state = CardState::Idle;
    let after = rows(&scene.view(), ListChoices::default());
    assert!(!after.iter().any(|row| matches!(
        row,
        Row::SectionHeader {
            section: Section::Working,
            ..
        }
    )));
    assert!(!after.contains(&attention(busy(), Section::Working)));
    assert!(under_feat(&after), "the same place: {after:?}");
    let lines = list_lines(&frame(40, &scene.view(), &UiState::new()), 40);
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("     ● refactor the parser")),
        "{lines:?}"
    );
}

#[test]
fn an_open_lineage_fold_is_drawn_under_its_heads_agent_row_only() {
    // REWRITTEN (Arc 18 slice 3, R5) from
    // `an_open_lineage_fold_follows_its_busy_head_into_working_and_back_under_its_worktree`:
    // ADR-0035 R13 drew the fold wherever the head was listed; the head now has two rows and the
    // fold is part of the tree, so it follows the agent row in every state, sections shown or
    // hidden, and never the attention row. REWRITTEN again (Arc 18 slice 4, R5, R6): `l`
    // is retired; `space` folds the head's Lineage from its agent row only — on its attention row
    // it folds nothing and says so.
    let ancestor = id(HarnessKind::Omp, "ancestor");
    let mut scene = estate();
    scene.card_mut(&busy()).lineage.folded = vec![ancestor.clone()];
    scene
        .derived
        .cards
        .push(card(ancestor.clone(), CardState::Dead, "first attempt"));
    scene.derived.crypts[0].cards.push(ancestor.clone());
    scene.derived.crypts[0].chambers[1]
        .cards
        .push(ancestor.clone());
    scene.tracking = tracking(&[], &[busy()]);
    let folded = Row::FoldedCard {
        card: ancestor.clone(),
        head: busy(),
    };

    for state in [CardState::Busy, CardState::Idle] {
        scene.card_mut(&busy()).state = state;
        for sections in [Sections::Shown, Sections::Hidden] {
            let all = rows_with(&scene.view(), sections);
            let head = all
                .iter()
                .position(|row| row == &Row::Card { card: busy() });
            let fold = all.iter().position(|row| row == &folded);
            assert!(
                matches!((head, fold), (Some(head), Some(fold)) if fold == head + 1),
                "{state:?}, {sections:?}: {all:?}"
            );
            assert_eq!(
                all.iter().filter(|row| **row == folded).count(),
                1,
                "{state:?}, {sections:?}: one fold, under the agent row: {all:?}"
            );
            assert!(
                !all.contains(&Row::Card {
                    card: ancestor.clone()
                }),
                "folded, never an agent row"
            );
        }
    }
    scene.card_mut(&busy()).state = CardState::Busy;
    let mut ui = UiState::new();
    ui.select(Selection::Card(busy()));
    let outcome = handle_key(key(KeyCode::Char(' ')), &mut ui, &scene.view());
    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::SetFold {
            fold: agentlemancer_core::domain::Fold::Lineage(busy()),
            folded: true
        })
    );
    let mut ui = UiState::new();
    ui.select(Selection::Attention(busy(), Section::Working));
    let outcome = handle_key(key(KeyCode::Char(' ')), &mut ui, &scene.view());
    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "the attention row has no fold (R5)"
    );
    assert_eq!(
        ui.flash().map(|flash| flash.text.full.as_str()),
        Some(agentlemancer_core::lexicon::Phrase::NothingToFold.display(ui.words()))
    );
}

#[test]
fn a_selected_attention_row_moves_to_the_agents_other_row_when_its_state_changes() {
    // REWRITTEN (Arc 18 slice 3, selection rule 1) from
    // `a_selected_agent_stays_selected_while_its_state_moves_its_row` (s3-rows F-2): one UiState
    // kept across ticks while the selected agent changes state, the shell rebinding the selection
    // after each install (`follow_selection`). A Waiting agent turned Busy moves Needs you →
    // Working; turned Idle, its attention row goes and the selection moves to its agent row,
    // which then stays selected whatever the state, since the agent row is always there. The
    // surviving claims: the agent's row is drawn selected, `enter` still Jumps it, and the
    // detail pane still describes it.
    let mut scene = estate();
    let mut ui = ui_in(GlyphTier::Unicode);
    ui.set_focus(PaneFocus::Focused);
    scene.card_mut(&idle()).state = CardState::Waiting;
    ui.select(Selection::Attention(idle(), Section::NeedsYou));
    let tint = agentlemancer_ui::theme::load::built_in().color(RoleName::SurfaceSelection);
    for (state, row) in [
        (CardState::Waiting, attention(idle(), Section::NeedsYou)),
        (CardState::Done, attention(idle(), Section::NeedsYou)),
        (CardState::Busy, attention(idle(), Section::Working)),
        (CardState::Waiting, attention(idle(), Section::NeedsYou)),
        (CardState::Idle, Row::Card { card: idle() }),
        (CardState::Busy, Row::Card { card: idle() }),
        (CardState::Waiting, Row::Card { card: idle() }),
    ] {
        scene.card_mut(&idle()).state = state;
        let view = scene.view();
        ui.follow_selection(&rows(&view, ListChoices::default()), &scene.derived);
        assert_eq!(ui.selection(), row.selection().as_ref(), "{state:?}");
        for width in WIDTHS {
            let context = format!("{state:?} at {width}");
            ui.set_frame_size(width, HEIGHT);
            let buffer = frame(width, &view, &ui);
            let y = line_of(&view, &ui, width, &row);
            assert_eq!(
                buffer.cell((0, y)).map(|cell| cell.bg),
                Some(tint),
                "{context}: the row is drawn selected"
            );
            let mut probe = ui.clone();
            assert_eq!(
                handle_key(key(KeyCode::Enter), &mut probe, &view),
                KeyOutcome::Act(Intent::Jump { card: idle() }),
                "{context}: enter Jumps the agent"
            );
            if pane_width(width).is_some() {
                assert_eq!(
                    frame_at(&view, &ui, width, HEIGHT)
                        .detail
                        .and_then(|detail| detail.subject),
                    Some(InfoSubject::Card(idle())),
                    "{context}: the detail pane describes the agent"
                );
            }
        }
    }
}

#[test]
fn the_selection_keeps_every_row_the_rows_still_hold_and_a_stale_section_names_the_live_one() {
    // REWRITTEN (Arc 18 slice 3) from `the_selection_follows_only_the_same_cards_one_row`:
    // "a header or a worktree row is never moved" no longer holds — rule 4 moves a worktree row
    // the rows lose to its project's header (the test below). What survives: a held selection
    // is kept, a selection with no parent in `derived` stays, and a stale section names the
    // agent's row in the other one.
    let scene = estate();
    let all = rows(&scene.view(), ListChoices::default());
    for kept in [
        Selection::Attention(waiting(), Section::NeedsYou),
        Selection::Card(waiting()),
        Selection::Card(idle()),
        Selection::Card(id(HarnessKind::Omp, "gone")),
        Selection::Crypt(CryptId::new(PathBuf::from(PROJ))),
        Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
        Selection::Chamber(ChamberId::new(PathBuf::from("/w/elsewhere"))),
    ] {
        let mut ui = UiState::new();
        ui.select(kept.clone());
        ui.follow_selection(&all, &scene.derived);
        assert_eq!(ui.selection(), Some(&kept));
    }
    let mut ui = UiState::new();
    ui.select(Selection::Attention(waiting(), Section::Working));
    ui.follow_selection(&all, &scene.derived);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(waiting(), Section::NeedsYou))
    );
}

const OTHER: &str = "/w/other";

fn other_idle() -> CardId {
    id(HarnessKind::ClaudeCode, "other-idle")
}
fn other_unplaced() -> CardId {
    id(HarnessKind::Opencode, "other-unplaced")
}
fn nowhere() -> CardId {
    id(HarnessKind::Omp, "nowhere")
}

/// [`estate`] plus a second project, `other`, whose one worktree holds an Idle agent and whose
/// header lists an Idle agent no worktree row holds; and a Waiting agent no project lists.
fn two_projects() -> Scene {
    let mut scene = estate();
    scene.derived.cards.extend([
        card(other_idle(), CardState::Idle, "other idle"),
        card(other_unplaced(), CardState::Idle, "other unplaced"),
        card(nowhere(), CardState::Waiting, "nowhere"),
    ]);
    scene.derived.crypts.push(Crypt {
        id: CryptId::new(PathBuf::from(OTHER)),
        title: "other".to_owned(),
        cards: vec![other_idle(), other_unplaced()],
        kind: CryptKind::Folder,
        hidden: false,
        chambers: vec![chamber(OTHER, true, "main", &[other_idle()])],
    });
    scene
}

/// The selection `start` moves to once `scene` is installed under `choices`.
fn followed(scene: &Scene, choices: ListChoices, start: Selection) -> Option<Selection> {
    let mut ui = UiState::new();
    ui.select(start);
    ui.follow_selection(&rows(&scene.view(), choices), &scene.derived);
    ui.selection().cloned()
}

#[test]
fn a_selection_whose_row_goes_moves_up_the_tree_to_its_actual_parent() {
    // Selection rules 2-4, the parents read from `derived`, never from the row drawn above.
    let crypt = |path: &str| Selection::Crypt(CryptId::new(PathBuf::from(path)));
    let worktree = |path: &str| Selection::Chamber(ChamberId::new(PathBuf::from(path)));
    let scene = two_projects();
    // `.` hides a Dead agent: its worktree row `feat` — not Busy's row drawn above it, not the
    // main checkout.
    let hide_dead = ListChoices {
        dead: DeadAgents::Hidden,
        sections: Sections::Shown,
    };
    assert_eq!(
        followed(&scene, hide_dead, Selection::Card(dead())),
        Some(worktree(FEAT))
    );

    // A collapsed project: its agent rows and worktree rows go to its own header, never another
    // project's; the other project's rows stay.
    let mut collapsed = two_projects();
    collapsed.tracking = tracking(&[OTHER], &[]);
    for start in [
        Selection::Card(other_idle()),
        Selection::Card(other_unplaced()),
        worktree(OTHER),
    ] {
        assert_eq!(
            followed(&collapsed, ListChoices::default(), start.clone()),
            Some(crypt(OTHER)),
            "{start:?}"
        );
    }
    assert_eq!(
        followed(&collapsed, ListChoices::default(), Selection::Card(idle())),
        Some(Selection::Card(idle()))
    );

    // A Waiting agent of a collapsed project goes up the tree first: its project's header, not
    // its attention row.
    let mut collapsed = two_projects();
    collapsed.tracking = tracking(&[PROJ], &[]);
    assert_eq!(
        followed(
            &collapsed,
            ListChoices::default(),
            Selection::Card(waiting())
        ),
        Some(crypt(PROJ))
    );

    // An agent no project lists has no agent row and no parent: its attention row is the last
    // place up the tree.
    assert_eq!(
        followed(&scene, ListChoices::default(), Selection::Card(nowhere())),
        Some(Selection::Attention(nowhere(), Section::NeedsYou))
    );
}

#[test]
fn with_the_sections_hidden_there_is_no_section_header_no_divider_and_every_agent_is_under_its_worktree()
 {
    let scene = estate();
    let view = scene.view();
    let hidden = rows_with(&view, Sections::Hidden);
    assert!(
        !hidden.iter().any(|row| matches!(
            row,
            Row::SectionHeader { .. } | Row::AttentionCard { .. } | Row::Divider
        )),
        "{hidden:?}"
    );
    let shown = rows_with(&view, Sections::Shown);
    let tree: Vec<&Row> = shown
        .iter()
        .skip_while(|row| !matches!(row, Row::CryptHeader { .. }))
        .collect();
    assert_eq!(
        hidden.iter().collect::<Vec<_>>(),
        tree,
        "the tree is the same tree, only the copies on top go"
    );
    assert!(hidden.iter().any(|row| matches!(
        row,
        Row::CryptHeader {
            counts: CryptCounts {
                waiting: 1,
                done: 1,
                busy: 1
            },
            ..
        }
    )));
    for tier in TIERS {
        let mut ui = ui_in(tier);
        ui.set_sections(Sections::Hidden);
        assert_eq!(ui.list_choices().sections, Sections::Hidden);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let lines = list_lines(&frame(width, &view, &ui), width);
            let counts = format!(
                "{}1 {}1",
                tier.state(CardState::Waiting),
                tier.state(CardState::Done)
            );
            assert!(
                lines[0].starts_with(&counts),
                "{context}: the top line still counts: {lines:?}"
            );
            assert!(
                lines[1].contains(" proj")
                    && lines[1].ends_with(&format!(
                        " {}1 {}1 {}1",
                        tier.state(CardState::Waiting),
                        tier.state(CardState::Done),
                        tier.state(CardState::Busy)
                    )),
                "{context}: the project header comes next and counts: {lines:?}"
            );
            let rule = tier.structure(Structure::Divider);
            assert!(
                !lines.iter().any(|line| line.starts_with("NEEDS YOU")
                    || line.starts_with("WORKING")
                    || line.starts_with(&rule.repeat(3))),
                "{context}: {lines:?}"
            );
            for title in [
                "answer the prompt",
                "ship the notes",
                "refactor the parser",
                "tidy up",
                "silent one",
                "old spike",
            ] {
                assert_eq!(
                    lines.iter().filter(|line| line.contains(title)).count(),
                    1,
                    "{context}: {title:?} once, under its worktree: {lines:?}"
                );
            }
        }
    }
    // A selection on an attention row moves to the agent's row once the sections are hidden
    // (rule 1).
    let mut ui = UiState::new();
    ui.select(Selection::Attention(waiting(), Section::NeedsYou));
    ui.follow_selection(&hidden, &scene.derived);
    assert_eq!(ui.selection(), Some(&Selection::Card(waiting())));
}

#[test]
fn a_selected_agent_row_of_a_waiting_agent_grows_with_harness_reason_and_badges_not_its_worktree() {
    // Q8 (a): one rule wherever the agent is listed, less the worktree the agent row
    // sits under; with the sections hidden it is the only place S says the reason. EDITED (Arc 18
    // slice 4, R4): the second line starts under the title, now at column 7 (was 6).
    // EDITED (2026-10-21): the same line in every band, M and the revealed pane's widths too.
    let mut scene = estate();
    let view = scene.view();
    let under = Row::Card { card: waiting() };
    for tier in TIERS {
        let sep = tier.structure(Structure::Separator);
        for sections in [Sections::Shown, Sections::Hidden] {
            let mut ui = ui_in(tier);
            ui.set_sections(sections);
            ui.select(Selection::Card(waiting()));
            for width in WIDTHS {
                let context = format!("{} {sections:?} at {width}", tier.key());
                let (y, lines) = placed_lines(&view, &ui, width, &under);
                assert_eq!(lines, 2, "{context}");
                let buffer = frame(width, &view, &ui);
                assert_eq!(
                    list_lines(&buffer, width)[usize::from(y) + 1],
                    with_vitals(tier, width, 7, format!("cc{sep}permission")),
                    "{context}: under the title, no worktree"
                );
                let next = Row::Card { card: busy() };
                assert_eq!(
                    placed_lines(&view, &ui, width, &next).0,
                    y + 2,
                    "{context}: the next row is drawn below the grown one"
                );
            }
        }
    }
    scene.card_mut(&waiting()).shadowrealm = true;
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Card(waiting()));
    let (y, _) = placed_lines(&view, &ui, 40, &under);
    let word =
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Shadowrealm, UiState::new().words());
    assert_eq!(
        cells(&frame(40, &view, &ui), 0, y + 1, 40).trim_end(),
        with_vitals(
            GlyphTier::Unicode,
            40,
            7,
            format!("cc · permission · {word}")
        ),
        "the badge's word follows"
    );
    ui.select(Selection::Attention(waiting(), Section::NeedsYou));
    assert_eq!(
        placed_lines(&view, &ui, 40, &under).1,
        1,
        "only the selected row grows"
    );
}

#[test]
fn in_m_a_selected_agent_row_never_repeats_its_cut_title_and_a_quiet_row_never_grows() {
    // REWRITTEN (the operator's ruling, 2026-10-21) from
    // `in_m_a_selected_agent_row_grows_only_when_something_is_cut_or_badged_and_a_quiet_row_never`:
    // M's second line repeated a cut title whole; it now says the harness and the reason, as S's
    // does, a badge's word after them, and a quiet row still never grows.
    const LONG: &str = "ship the release notes for the arc seventeen polish before the review net";
    let mut scene = estate();
    scene.card_mut(&done()).title = LONG.to_owned();
    scene.card_mut(&busy()).shadowrealm = true;
    scene.card_mut(&idle()).title = LONG.to_owned();
    scene.card_mut(&idle()).shadowrealm = true;
    let view = scene.view();
    let word =
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Shadowrealm, UiState::new().words());
    for tier in TIERS {
        let sep = tier.structure(Structure::Separator);
        for width in [80_u16, 92, 104, 105, 124, 125, 187] {
            let context = format!("{} at {width}", tier.key());
            let grown = |card: CardId| {
                let mut ui = ui_in(tier);
                ui.select(Selection::Card(card.clone()));
                let (y, lines) = placed_lines(&view, &ui, width, &Row::Card { card });
                let below =
                    list_lines(&frame(width, &view, &ui), width)[usize::from(y) + 1].clone();
                (lines, below)
            };
            assert_eq!(
                grown(waiting()),
                (2, with_vitals(tier, width, 7, format!("cc{sep}permission"))),
                "{context}: nothing cut, no badge, and still the harness and the reason"
            );
            assert_eq!(
                grown(done()),
                (2, with_vitals(tier, width, 7, format!("oc{sep}Done"))),
                "{context}: a cut title is not repeated"
            );
            assert_eq!(
                grown(busy()),
                (
                    2,
                    with_vitals(tier, width, 7, format!("om{sep}Busy{sep}{word}"))
                ),
                "{context}: a badge's word follows the reason"
            );
            assert_eq!(grown(idle()).0, 1, "{context}: a quiet row never grows");
        }
    }
    for width in [40_u16, 79] {
        let mut ui = UiState::new();
        ui.select(Selection::Card(idle()));
        assert_eq!(
            placed_lines(&view, &ui, width, &Row::Card { card: idle() }).1,
            1,
            "at {width}: a quiet row never grows"
        );
    }
}

/// Five agents alike in everything but their state, all in the main checkout: Idle, Unknown and
/// Dead quiet rows; a Waiting with no cause, a Waiting whose reason is an honesty word, and a
/// Done.
fn alike() -> Scene {
    let same =
        |session: &str, state| card(id(HarnessKind::ClaudeCode, session), state, "same agent");
    Scene::new(vec![
        (same("idle", CardState::Idle), true),
        (same("unknown", CardState::Unknown), true),
        (same("dead", CardState::Dead), true),
        (same("waiting", CardState::Waiting), true),
        (
            Card {
                reason: StateReason::AttentionUncorroborated,
                ..same("unsure", CardState::Waiting)
            },
            true,
        ),
        (same("done", CardState::Done), true),
    ])
}

#[test]
fn in_one_shape_every_agent_row_spells_its_state_in_one_block_before_its_age() {
    // REWRITTEN (Arc 18 slice 1, R15) from
    // `in_one_shape_a_row_spells_its_state_where_nothing_else_on_it_does` (s3-rows F-1, R22):
    // under `per_state = false` every state draws one glyph, so every attention and quiet row
    // draws its plain state word dim, right-aligned in one block before its age — in S and M
    // alike, also where M's reason column already reads the state word or a cause, so the block
    // never comes and goes between rows or widths. The claim kept: no row reads like another
    // state's row, and Distinct adds no state word.
    let scene = alike();
    let view = scene.view();
    let cc = |session: &str| id(HarnessKind::ClaudeCode, session);
    let theme = agentlemancer_ui::theme::load::built_in();
    for tier in TIERS {
        for width in [40, 92, 187] {
            let list = list_width(width);
            let one = ui_with(Glyphs::new(tier, PerState::OneShape));
            let distinct = ui_in(tier);
            let (one_buffer, distinct_buffer) =
                (frame(width, &view, &one), frame(width, &view, &distinct));
            let context = format!("{} at {width}", tier.key());
            let row_text = |ui: &UiState, buffer: &Buffer, row: &Row| {
                cells(buffer, 0, line_of(&view, ui, width, row), list)
                    .trim_end()
                    .to_owned()
            };
            // Each row, its state word, and whether its reason column reads that word (M's
            // plain-state reasons only).
            let in_m = !is_s(width);
            let rows = [
                (Row::Card { card: cc("idle") }, "Idle", false),
                (
                    Row::Card {
                        card: cc("unknown"),
                    },
                    "Unknown",
                    false,
                ),
                (Row::Card { card: cc("dead") }, "Dead", false),
                (attention(cc("waiting"), Section::NeedsYou), "Waiting", in_m),
                (attention(cc("unsure"), Section::NeedsYou), "Waiting", false),
                (attention(cc("done"), Section::NeedsYou), "Done", in_m),
            ];
            let mut seen: Vec<(&str, String)> = Vec::new();
            for (row, word, reason_reads_it) in &rows {
                let text = row_text(&one, &one_buffer, row);
                assert!(
                    text.ends_with(&format!("{word}     ?")),
                    "{context}: {row:?} in OneShape: {text:?}"
                );
                assert_eq!(
                    text.matches(word).count(),
                    1 + usize::from(*reason_reads_it),
                    "{context}: {row:?} says {word:?} in its block (and its reason): {text:?}"
                );
                let x = list - 5 - u16::try_from(word.len()).unwrap_or(u16::MAX) - 1;
                let y = line_of(&view, &one, width, row);
                assert_eq!(
                    one_buffer.cell((x, y)).map(|cell| cell.fg),
                    Some(theme.color(RoleName::TextDim)),
                    "{context}: {row:?}'s state word is dim"
                );
                assert!(
                    seen.iter()
                        .all(|(other, drawn)| other == word || *drawn != text),
                    "{context}: {row:?} reads like another state's row: {text:?} in {seen:?}"
                );
                seen.push((*word, text));
                // Distinct is unchanged: its glyph tells the state, no state word is added.
                let plain = row_text(&distinct, &distinct_buffer, row);
                assert_eq!(
                    plain.matches(word).count(),
                    usize::from(*reason_reads_it),
                    "{context}: {row:?} in Distinct: {plain:?}"
                );
            }
        }
    }
}

// ---- `.`: Dead agents hidden and shown -----------------------------------------------------------

/// The widths the operator reads the toggle at: S, M at the list's cap, and M with the curated
/// detail revealed beside it.
const DEAD_WIDTHS: [u16; 3] = [40, 92, 187];

fn ancestor() -> CardId {
    id(HarnessKind::ClaudeCode, "ancestor")
}
fn older() -> CardId {
    id(HarnessKind::ClaudeCode, "older")
}

/// [`estate`] plus two open Lineage folds: the living Idle agent's Dead `ancestor` and the Dead
/// agent's own Dead `older` ancestor, each listed under its head's worktree like `reconcile`
/// lists a folded Card.
fn estate_with_folds() -> Scene {
    let mut scene = estate();
    scene.card_mut(&idle()).lineage.folded = vec![ancestor()];
    scene.card_mut(&dead()).lineage.folded = vec![older()];
    for (folded, title, chamber) in [(ancestor(), "first try", 0), (older(), "older spike", 1)] {
        scene
            .derived
            .cards
            .push(card(folded.clone(), CardState::Dead, title));
        scene.derived.crypts[0].cards.push(folded.clone());
        scene.derived.crypts[0].chambers[chamber]
            .cards
            .push(folded.clone());
    }
    scene.tracking = tracking(&[], &[idle(), dead()]);
    scene
}

fn feat_row() -> Row {
    Row::ChamberRow {
        group: CryptId::new(PathBuf::from(PROJ)),
        chamber: ChamberId::new(PathBuf::from(FEAT)),
    }
}

#[test]
fn dot_hides_every_dead_row_and_the_header_line_says_how_many_and_dot_shows_them_again() {
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        for width in DEAD_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let mut ui = ui_in(tier);
            assert_eq!(
                ui.dead_agents(),
                DeadAgents::Shown,
                "{context}: shown first"
            );
            let shown = list_lines(&frame(width, &view, &ui), width);
            assert!(
                shown.iter().any(|line| line.contains("old spike")),
                "{context}: {shown:?}"
            );
            assert!(
                !shown[0].contains("dead hidden"),
                "{context}: nothing hidden, nothing said: {shown:?}"
            );

            let outcome = handle_key(key(KeyCode::Char('.')), &mut ui, &view);
            assert_eq!(outcome, KeyOutcome::Handled, "{context}");
            assert_eq!(ui.dead_agents(), DeadAgents::Hidden, "{context}");
            let all = rows(&view, ui.list_choices());
            assert!(
                !all.contains(&Row::Card { card: dead() }),
                "{context}: {all:?}"
            );
            let hidden = list_lines(&frame(width, &view, &ui), width);
            assert!(
                !hidden.iter().any(|line| line.contains("old spike")),
                "{context}: the Dead quiet row is gone: {hidden:?}"
            );
            for title in [
                "tidy up",
                "silent one",
                "answer the prompt",
                "refactor the parser",
            ] {
                assert!(
                    hidden.iter().any(|line| line.contains(title)),
                    "{context}: {title:?} stays: {hidden:?}"
                );
            }
            let counts = format!(
                "{}1 {}1",
                tier.state(CardState::Waiting),
                tier.state(CardState::Done)
            );
            assert!(
                hidden[0].starts_with(&counts) && hidden[0].ends_with("1 dead hidden"),
                "{context}: the header line keeps its counts and says what is hidden: {hidden:?}"
            );
            assert!(
                hidden[1].starts_with("NEEDS YOU 2"),
                "{context}: the section counts stay at column 0: {hidden:?}"
            );

            assert_eq!(
                handle_key(key(KeyCode::Char('.')), &mut ui, &view),
                KeyOutcome::Handled
            );
            assert_eq!(ui.dead_agents(), DeadAgents::Shown, "{context}");
            let again = list_lines(&frame(width, &view, &ui), width);
            assert!(
                again.iter().any(|line| line.contains("old spike"))
                    && !again[0].contains("dead hidden"),
                "{context}: {again:?}"
            );
        }
    }
}

#[test]
fn the_hidden_count_is_every_dead_agent_and_takes_the_header_line_only_while_one_is_hidden() {
    // EDITED (Arc 18 slice 4, R3): the project header starts with its arrow at column 0,
    // no `  ` selection-prefix slot before it.
    let scene = Scene::new(vec![
        (card(idle(), CardState::Idle, "tidy up"), true),
        (card(dead(), CardState::Dead, "old spike"), true),
        (
            card(id(HarnessKind::Omp, "dead-two"), CardState::Dead, "older"),
            false,
        ),
    ]);
    for width in DEAD_WIDTHS {
        let mut ui = UiState::new();
        let shown = list_lines(&frame(width, &scene.view(), &ui), width);
        assert_eq!(shown[0], "▾ proj❯", "{width}: no count, no line: {shown:?}");
        ui.set_dead_agents(DeadAgents::Hidden);
        let hidden = list_lines(&frame(width, &scene.view(), &ui), width);
        assert_eq!(
            hidden[0].trim_start(),
            "2 dead hidden",
            "{width}: the line is taken for the hidden count alone: {hidden:?}"
        );
        assert_eq!(hidden[1], "▾ proj❯", "{width}: {hidden:?}");
        assert!(
            !hidden
                .iter()
                .any(|line| line.contains("old spike") || line.contains("older")),
            "{width}: {hidden:?}"
        );
    }
    // A collapsed project's Dead agents are counted too, like `◆n ✓m` counts what no row shows.
    let mut collapsed = Scene::new(vec![(card(dead(), CardState::Dead, "old spike"), true)]);
    collapsed.tracking = tracking(&[PROJ], &[]);
    let mut ui = UiState::new();
    ui.set_dead_agents(DeadAgents::Hidden);
    let lines = list_lines(&frame(40, &collapsed.view(), &ui), 40);
    assert_eq!(lines[0].trim_start(), "1 dead hidden", "{lines:?}");
    // Hidden with no Dead agent: nothing is hidden, so nothing is said and no line is taken.
    let quiet = Scene::new(vec![(card(idle(), CardState::Idle, "tidy up"), true)]);
    let lines = list_lines(&frame(40, &quiet.view(), &ui), 40);
    assert_eq!(lines[0], "▾ proj❯", "{lines:?}");
}

#[test]
fn hidden_dead_agents_leave_open_folds_empty_and_their_living_heads_listed() {
    let scene = estate_with_folds();
    let view = scene.view();
    let shown = rows(&view, ListChoices::default());
    for folded in [
        Row::FoldedCard {
            card: ancestor(),
            head: idle(),
        },
        Row::FoldedCard {
            card: older(),
            head: dead(),
        },
    ] {
        assert!(shown.contains(&folded), "shown: {folded:?} in {shown:?}");
    }
    let hidden = rows(
        &view,
        ListChoices {
            dead: DeadAgents::Hidden,
            ..ListChoices::default()
        },
    );
    assert!(
        hidden.contains(&Row::Card { card: idle() }),
        "the living head stays: {hidden:?}"
    );
    assert!(
        !hidden
            .iter()
            .any(|row| matches!(row, Row::FoldedCard { .. })),
        "an open fold shows no Dead ancestor: {hidden:?}"
    );
    assert!(
        !hidden.iter().any(|row| row.card() == Some(&dead())
            || row.card() == Some(&older())
            || row.card() == Some(&ancestor())),
        "no Dead agent has a row: {hidden:?}"
    );
    for width in DEAD_WIDTHS {
        let mut ui = UiState::new();
        ui.set_dead_agents(DeadAgents::Hidden);
        let lines = list_lines(&frame(width, &view, &ui), width);
        assert!(
            lines[0].ends_with("3 dead hidden"),
            "{width}: both ancestors and the Dead head are counted: {lines:?}"
        );
        assert!(
            !lines
                .iter()
                .any(|line| line.contains("first try") || line.contains("older spike")),
            "{width}: {lines:?}"
        );
    }
}

#[test]
fn an_open_worktree_row_draws_no_agent_glyphs_whether_or_not_dot_hides_the_dead() {
    // REWRITTEN (Arc 18 slice 3, `ADR-0037` "Glyphs on a worktree row") from
    // `the_worktree_rows_agent_glyphs_leave_dead_agents_out_while_hidden`: an open worktree shows
    // its agents as rows, so its glyph block is blank — and every worktree is open until the
    // worktree fold (slice 4) brings back the glyphs, `.`'s filter included, on folded rows. A
    // worktree with nothing under it draws no glyphs either.
    let scene = estate();
    let empty = Scene::new(vec![(card(idle(), CardState::Idle, "tidy up"), true)]);
    for tier in TIERS {
        for width in DEAD_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let mut ui = ui_in(tier);
            let glyphs = |states: &[CardState], ui: &UiState| -> String {
                agent_glyph_spans(states, ui.design())
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            };
            let with_dead = glyphs(&[CardState::Waiting, CardState::Busy, CardState::Dead], &ui);
            let without = glyphs(&[CardState::Waiting, CardState::Busy], &ui);
            let block = |ui: &UiState, scene: &Scene| {
                let view = scene.view();
                let buffer = frame(width, &view, ui);
                let y = line_of(&view, ui, width, &feat_row());
                let list = list_width(width);
                (
                    cells(&buffer, 0, y, list).trim_end().to_owned(),
                    from_edge(&buffer, list, y, 5, 5),
                )
            };
            for dead in [DeadAgents::Shown, DeadAgents::Hidden] {
                ui.set_dead_agents(dead);
                let (line, glyph_block) = block(&ui, &scene);
                assert!(
                    glyph_block.trim().is_empty()
                        && !line.ends_with(&with_dead)
                        && !line.ends_with(&without),
                    "{context} {dead:?}: {line:?}"
                );
                let (line, glyph_block) = block(&ui, &empty);
                assert!(
                    glyph_block.trim().is_empty(),
                    "{context} {dead:?}: nothing under it: {line:?}"
                );
            }
        }
    }
}

#[test]
fn a_selection_on_a_row_dot_hides_moves_as_j_would_and_one_dot_keeps_stays() {
    // The selected Dead agent is the last row: nothing below, so it moves up to the row above —
    // Busy's agent row since every agent has one (EDITED Arc 18 slice 3: was the worktree row,
    // when Busy was listed in Working only).
    let scene = estate();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Card(dead()));
    let _ = handle_key(key(KeyCode::Char('.')), &mut ui, &view);
    assert_eq!(ui.selection(), Some(&Selection::Card(busy())));
    // Shown again: nothing vanished, nothing moves.
    let _ = handle_key(key(KeyCode::Char('.')), &mut ui, &view);
    assert_eq!(ui.selection(), Some(&Selection::Card(busy())));

    // A Dead agent above a living one: down, to the row `j` would select.
    let above = Scene::new(vec![
        (card(dead(), CardState::Dead, "old spike"), true),
        (card(idle(), CardState::Idle, "tidy up"), true),
    ]);
    let mut ui = UiState::new();
    ui.select(Selection::Card(dead()));
    let _ = handle_key(key(KeyCode::Char('.')), &mut ui, &above.view());
    assert_eq!(ui.selection(), Some(&Selection::Card(idle())));

    // A folded Dead ancestor selected in its open fold: the row after the fold.
    let folds = estate_with_folds();
    let mut ui = UiState::new();
    ui.select(Selection::Card(ancestor()));
    let _ = handle_key(key(KeyCode::Char('.')), &mut ui, &folds.view());
    assert_eq!(ui.selection(), Some(&Selection::Card(unknown())));

    // A living selection stays where it is.
    let mut ui = UiState::new();
    ui.select(Selection::Card(idle()));
    let _ = handle_key(key(KeyCode::Char('.')), &mut ui, &view);
    assert_eq!(ui.selection(), Some(&Selection::Card(idle())));
}

#[test]
fn the_key_map_lists_dot_in_both_vocabularies() {
    for words in [Words::Necromancer, Words::Plain] {
        assert!(
            key_help(words).iter().any(|entry| entry.keys == "."),
            "{words:?}"
        );
    }
}

// ---- the armed row (Arc 17 follow-up) -----------------------------------------------------------

/// The background of cell `(x, y)`.
fn bg_at(buffer: &Buffer, x: u16, y: u16) -> Option<Color> {
    buffer.cell((x, y)).map(|cell| cell.bg)
}

/// Where `row` is placed this frame: its first line and how many lines it takes.
fn placed_lines(view: &UiView<'_>, ui: &UiState, width: u16, row: &Row) -> (u16, u16) {
    let layout = frame_at(view, ui, width, HEIGHT);
    match layout.list.placed.iter().find(|placed| &placed.row == row) {
        Some(placed) => (placed.y, placed.lines),
        None => panic!("{row:?} is not placed at {width}: {:?}", layout.list.placed),
    }
}

/// Whether `row` names an agent.
const fn is_agent_row(row: &Row) -> bool {
    match row {
        Row::AttentionCard { .. } | Row::Card { .. } | Row::FoldedCard { .. } => true,
        Row::SectionHeader { .. }
        | Row::Divider
        | Row::CryptHeader { .. }
        | Row::ChamberRow { .. } => false,
    }
}

#[test]
fn the_armed_agent_row_draws_on_its_own_tint_and_mark_in_every_band() {
    // The operator could not tell which agent a double click had armed: an armed row was drawn
    // exactly like a selected one. It is washed in `surface.armed` instead — every line of it, a
    // grown row's second line included — focused or not, and opens with the tier's armed mark,
    // so the arming is never said in colour alone (`NO_COLOR`, a colour-blind eye).
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    let armed_tint = theme.color(RoleName::SurfaceArmed);
    let row = attention(waiting(), Section::NeedsYou);
    let Some(selection) = row.selection() else {
        panic!("an attention row names a selection");
    };
    for tier in TIERS {
        let mark = tier.structure(Structure::Armed);
        for focus in [PaneFocus::Focused, PaneFocus::Unfocused] {
            for width in WIDTHS {
                let context = format!("{tier:?} {focus:?} at {width}");
                let mut ui = ui_in(tier);
                ui.set_focus(focus);
                ui.set_frame_size(width, HEIGHT);
                ui.select(selection.clone());
                ui.arm(
                    agentlemancer_ui::ArmedSubject::Card(waiting()),
                    "answer the prompt",
                    &[],
                );
                let buffer = frame(width, &view, &ui);
                let (y, lines) = placed_lines(&view, &ui, width, &row);
                if is_s(width) {
                    assert_eq!(lines, 2, "{context}: the selected row grows in S");
                }
                let list = list_width(width);
                for line in y..y + lines {
                    for x in [0, list / 2, list - 1] {
                        assert_eq!(
                            bg_at(&buffer, x, line),
                            Some(armed_tint),
                            "{context}: line {line} cell {x} of the armed row"
                        );
                    }
                }
                assert_eq!(
                    cells(&buffer, 0, y, 1),
                    mark,
                    "{context}: the armed mark opens the row"
                );
                // EDITED (Arc 18 slice 3): the arming is the Card's, so its agent row
                // under its worktree wears it too; every other agent row stays unarmed.
                let (tree_y, _) = placed_lines(&view, &ui, width, &Row::Card { card: waiting() });
                assert_eq!(bg_at(&buffer, 0, tree_y), Some(armed_tint), "{context}");
                assert_eq!(
                    cells(&buffer, 0, tree_y, 1),
                    mark,
                    "{context}: the agent row wears the mark too"
                );
                for other in frame_at(&view, &ui, width, HEIGHT)
                    .list
                    .placed
                    .iter()
                    .filter(|placed| {
                        placed.row != row
                            && placed.row != Row::Card { card: waiting() }
                            && is_agent_row(&placed.row)
                    })
                {
                    assert_eq!(
                        cells(&buffer, 0, other.y, 1),
                        " ",
                        "{context}: {:?} is not armed",
                        other.row
                    );
                    assert_ne!(
                        bg_at(&buffer, 0, other.y),
                        Some(armed_tint),
                        "{context}: {:?} is not armed",
                        other.row
                    );
                }
            }
        }
    }
}

#[test]
fn an_armed_quiet_row_keeps_its_tint_while_the_selection_tints_another_row() {
    // Navigation keeps an arming (`ADR-0025` D2), so the armed row and the selected row can be two
    // rows: each keeps its own wash, and the two never read alike.
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    let armed_tint = theme.color(RoleName::SurfaceArmed);
    let selected_tint = theme.color(RoleName::SurfaceSelection);
    assert_ne!(armed_tint, selected_tint);
    let quiet = Row::Card { card: idle() };
    let selected = attention(waiting(), Section::NeedsYou);
    let Some(selection) = selected.selection() else {
        panic!("an attention row names a selection");
    };
    for width in WIDTHS {
        let mut ui = ui_in(GlyphTier::Unicode);
        ui.set_focus(PaneFocus::Focused);
        ui.set_frame_size(width, HEIGHT);
        ui.select(selection.clone());
        ui.arm(agentlemancer_ui::ArmedSubject::Card(idle()), "tidy up", &[]);
        let buffer = frame(width, &view, &ui);
        let (quiet_y, quiet_lines) = placed_lines(&view, &ui, width, &quiet);
        assert_eq!(quiet_lines, 1, "at {width}: a quiet row never grows");
        let list = list_width(width);
        for x in [0, list / 2, list - 1] {
            assert_eq!(
                bg_at(&buffer, x, quiet_y),
                Some(armed_tint),
                "at {width}: cell {x} of the armed quiet row"
            );
        }
        assert_eq!(
            cells(&buffer, 0, quiet_y, 1),
            GlyphTier::Unicode.structure(Structure::Armed)
        );
        let (selected_y, _) = placed_lines(&view, &ui, width, &selected);
        assert_eq!(
            bg_at(&buffer, 0, selected_y),
            Some(selected_tint),
            "at {width}: the selected row keeps the selection tint"
        );
    }
}

// ---- the anchoring rule (Arc 18, R1, R15, R16) -------------------------------------------------

/// The `len` cells of line `y` that start `distance` cells before the list's right edge `list`.
fn from_edge(buffer: &Buffer, list: u16, y: u16, distance: u16, len: u16) -> String {
    cells(buffer, list - distance, y, len)
}

/// Whether every cell of line `y` up to the list's right edge is 7-bit.
fn ascii_line(buffer: &Buffer, list: u16, y: u16) -> bool {
    cells(buffer, 0, y, list).is_ascii()
}

/// Every attention and agent row of [`estate`] with the word its state-word block draws under
/// `per_state = false` — the Waiting, Done and Busy agents twice, as their attention rows and as
/// their agent rows under the worktree (R15: "every attention and agent row"). EDITED (final-r3
/// F-1): the three agent-row copies added; the roster had only the quiet agents' agent rows.
fn agent_rows() -> [(Row, &'static str); 9] {
    [
        (attention(waiting(), Section::NeedsYou), "Waiting"),
        (attention(done(), Section::NeedsYou), "Done"),
        (attention(busy(), Section::Working), "Busy"),
        (Row::Card { card: waiting() }, "Waiting"),
        (Row::Card { card: done() }, "Done"),
        (Row::Card { card: busy() }, "Busy"),
        (Row::Card { card: idle() }, "Idle"),
        (Row::Card { card: unknown() }, "Unknown"),
        (Row::Card { card: dead() }, "Dead"),
    ]
}

#[test]
fn every_agent_rows_fact_column_keeps_its_distance_from_the_right_edge() {
    // The age is the last 5 cells; M adds, to its left, the reason (24), the harness
    // (4) and, on an attention row, the project (16); a quiet row's reason column is blank, so
    // its harness sits under the attention rows' harness. EDITED (Arc 18 slice 4, R4): a
    // quiet row's title is read from column 7 (was 6). EDITED (2026-10-24): the attention row's
    // 16 cells name the project, where they named the worktree.
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width} (list {list})", tier.key());
            let y_of = |row: &Row| line_of(&view, &ui, width, row);
            let edge = |row: &Row, distance: u16, len: u16| {
                from_edge(&buffer, list, y_of(row), distance, len)
            };
            let row = attention(waiting(), Section::NeedsYou);
            assert_eq!(cells(&buffer, 3, y_of(&row), 6), "answer", "{context}");
            assert_eq!(edge(&row, 5, 5), "    ?", "{context}: the age, last");
            if !is_s(width) {
                assert_eq!(
                    edge(&row, 49, 16),
                    format!("proj{}", " ".repeat(12)),
                    "{context}: the project, 49 cells from the edge"
                );
                assert_eq!(edge(&row, 33, 4), "cc  ", "{context}: the harness, 33");
                assert_eq!(
                    edge(&row, 29, 24),
                    format!("{:<24}", "permission"),
                    "{context}: the reason, 29"
                );
            }
            for (card, harness, title) in [
                (idle(), "cc", "tidy up"),
                (unknown(), "om", "silent one"),
                (dead(), "oc", "old spike"),
            ] {
                let row = Row::Card { card };
                assert_eq!(cells(&buffer, 7, y_of(&row), 7), &title[..7], "{context}");
                assert_eq!(edge(&row, 5, 5), "    ?", "{context}: {title}'s age");
                if !is_s(width) {
                    assert_eq!(
                        edge(&row, 33, 4),
                        format!("{harness}  "),
                        "{context}: {title}'s harness under the attention rows'"
                    );
                    assert_eq!(
                        edge(&row, 29, 24),
                        " ".repeat(24),
                        "{context}: {title}'s reason column is blank"
                    );
                }
            }
            if tier == GlyphTier::Ascii {
                for (row, _) in agent_rows() {
                    assert!(
                        ascii_line(&buffer, list, y_of(&row)),
                        "{context}: {row:?} is 7-bit"
                    );
                }
            }
        }
    }
}

#[test]
fn in_one_shape_the_state_word_block_sits_before_the_age_and_m_adds_its_columns_left_of_it() {
    // R15: under `per_state = false` every attention and quiet row reserves one block before its
    // age, as wide as the widest state label (`Waiting`, `Unknown`: 7) plus its blank, its word
    // right-aligned in it; M's columns move 8 cells left of where `per_state = true` has them.
    let scene = estate();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_with(Glyphs::new(tier, PerState::OneShape));
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width} (list {list})", tier.key());
            for (row, word) in agent_rows() {
                let y = line_of(&view, &ui, width, &row);
                assert_eq!(
                    from_edge(&buffer, list, y, 13, 13),
                    format!("{word:>7}     ?"),
                    "{context}: {row:?}"
                );
            }
            if !is_s(width) {
                let y = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
                assert_eq!(from_edge(&buffer, list, y, 41, 4), "cc  ", "{context}");
                assert_eq!(
                    from_edge(&buffer, list, y, 37, 24),
                    format!("{:<24}", "permission"),
                    "{context}"
                );
                let y = line_of(&view, &ui, width, &Row::Card { card: idle() });
                assert_eq!(from_edge(&buffer, list, y, 41, 4), "cc  ", "{context}");
            }
        }
    }
}

#[test]
fn from_79_to_80_no_agent_row_moves_its_age_or_its_state_word_block() {
    // R15's boundary: `per_state = false` at 79 (S) and 80 (M) with a Cause reason (Waiting,
    // `permission`), a plain-state reason (Done) and an honesty reason (Busy, `starting`) — the
    // S blocks (the state word and the age) keep their cells; under `per_state = true` the age
    // does. M's columns appear left of them.
    let mut scene = estate();
    scene.card_mut(&busy()).reason = StateReason::JustSpawned { millis: 0 };
    let view = scene.view();
    for tier in TIERS {
        for (per_state, block) in [(PerState::OneShape, 13_u16), (PerState::Distinct, 5)] {
            let ui = ui_with(Glyphs::new(tier, per_state));
            let (s, m) = (frame(79, &view, &ui), frame(80, &view, &ui));
            for (row, word) in agent_rows() {
                let context = format!("{} {per_state:?}: {row:?}", tier.key());
                let (ys, ym) = (line_of(&view, &ui, 79, &row), line_of(&view, &ui, 80, &row));
                let (at_79, at_80) = (
                    from_edge(&s, 79, ys, block, block),
                    from_edge(&m, 80, ym, block, block),
                );
                assert_eq!(at_79, at_80, "{context}: the S blocks keep their place");
                assert_eq!(cells(&s, 0, ys, 9), cells(&m, 0, ym, 9), "{context}");
                if per_state == PerState::OneShape {
                    assert!(at_79.starts_with(&format!("{word:>7} ")), "{context}");
                }
            }
            let y = line_of(&view, &ui, 80, &attention(busy(), Section::Working));
            assert_eq!(
                from_edge(&m, 80, y, block + 24, 8),
                "starting",
                "{} {per_state:?}: M's reason column left of the S blocks",
                tier.key()
            );
        }
    }
}

#[test]
fn the_project_headers_counts_are_one_block_against_the_right_edge() {
    // R16: the counts end the header at the list's edge, as wide as their own text, whatever the
    // width; the pill keeps its place at the left. EDITED (Arc 18 slice 4, R3): the header
    // is found by its arrow at column 0 — no `  ` selection-prefix slot before it.
    let scene = estate();
    let one = Scene::new(vec![(
        Card {
            cause: Some(Cause::Permission),
            ..card(waiting(), CardState::Waiting, "answer the prompt")
        },
        true,
    )]);
    for tier in TIERS {
        let ui = ui_in(tier);
        let marker = tier.structure(Structure::FoldOpen);
        let edge = tier.structure(Structure::CryptTagEdge);
        let [w, d, b] =
            [CardState::Waiting, CardState::Done, CardState::Busy].map(|state| tier.state(state));
        for width in WIDTHS {
            let list = list_width(width);
            let context = format!("{} at {width} (list {list})", tier.key());
            for (scene, counts) in [
                (&scene, format!(" {w}1 {d}1 {b}1")),
                (&one, format!(" {w}1")),
            ] {
                let view = scene.view();
                let buffer = frame(width, &view, &ui);
                let header = format!("{marker} proj{edge}");
                let Some(y) = (0..HEIGHT).find(|y| cells(&buffer, 0, *y, 7) == header) else {
                    panic!("{context}: no header {header:?}");
                };
                let len = u16::try_from(counts.chars().count()).unwrap_or(u16::MAX);
                assert_eq!(
                    from_edge(&buffer, list, y, len, len),
                    counts,
                    "{context}: the counts against the edge"
                );
                assert_eq!(
                    from_edge(&buffer, list, y, len + 1, 1),
                    " ",
                    "{context}: and nothing else beside them"
                );
                if tier == GlyphTier::Ascii {
                    assert!(ascii_line(&buffer, list, y), "{context}: 7-bit");
                }
            }
        }
    }
}

#[test]
fn a_folded_ancestors_facts_are_one_block_against_the_edge_shed_below_twelve_title_cells() {
    // R16: `Dead · superseded` ends the row at the list's edge; the title takes what is left
    // after the lead (the five-cell indent, the prefix and `└ `) and the block. Only when the
    // title would get fewer than 12 cells does the block shed its badge word, then the label.
    // EDITED (Arc 18 slice 4, R4): the indent grew from four cells to five, so the title
    // starts at 9 (was 8) and every threshold counts a lead of 9.
    let scene = estate_with_folds();
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let sep = tier.structure(Structure::Separator);
        let superseded =
            agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Superseded, ui.words());
        let full = format!("Dead{sep}{superseded}");
        let full_len = u16::try_from(full.chars().count()).unwrap_or(u16::MAX);
        let ancestor_line = |width: u16| {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let lines = list_lines(&buffer, width);
            let Some(y) = lines.iter().position(|line| line.contains("first try")) else {
                panic!("{} at {width}: no folded row in {lines:?}", tier.key());
            };
            let y = u16::try_from(y).unwrap_or(u16::MAX);
            (buffer, list, y)
        };
        // EDITED (Arc 18 slice 2, s1-anchor review F-4; was [40, 92, 187]): all nine
        // widths in every tier, so the block's place is pinned across 79/80 (S to M) and beside
        // the pane too — the same facts against the list's edge at every one.
        for width in WIDTHS {
            let (buffer, list, y) = ancestor_line(width);
            let context = format!("{} at {width}", tier.key());
            assert_eq!(cells(&buffer, 9, y, 9), "first try", "{context}");
            assert_eq!(
                from_edge(&buffer, list, y, full_len, full_len),
                full,
                "{context}: the facts against the edge"
            );
            if tier == GlyphTier::Ascii {
                assert!(ascii_line(&buffer, list, y), "{context}: 7-bit");
            }
        }
        // lead 9 + block + its blank + 12 title cells: the narrowest width keeping the block whole.
        let keeps_all = 9 + full_len + 1 + 12;
        for (width, block) in [
            (keeps_all, Some(full.as_str())),
            (keeps_all - 1, Some("Dead")),
            (9 + 5 + 12, Some("Dead")),
            (9 + 5 + 11, None),
        ] {
            let (buffer, list, y) = ancestor_line(width);
            let context = format!("{} at {width}", tier.key());
            let row = cells(&buffer, 0, y, list);
            assert!(
                row.contains("first try"),
                "{context}: the title stays: {row:?}"
            );
            match block {
                Some(block) => assert!(
                    row.ends_with(block) && (block == full || !row.contains(superseded)),
                    "{context}: {block:?} against the edge: {row:?}"
                ),
                None => assert!(
                    !row.contains("Dead") && !row.contains(superseded),
                    "{context}: the block is shed: {row:?}"
                ),
            }
        }
    }
}

#[test]
fn a_resize_sweep_moves_no_agent_row_column_but_the_title_within_a_band() {
    // Slice 1's boundary sweep: 62 to 138 columns, every column read from the
    // list's right edge stays where it is within S and within M; only the title's width follows.
    let scene = estate();
    let view = scene.view();
    let ui = ui_in(GlyphTier::Unicode);
    for width in 62..=138 {
        let buffer = frame(width, &view, &ui);
        let list = list_width(width);
        let context = format!("at {width} (list {list})");
        let y = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
        assert_eq!(cells(&buffer, 0, y, 9), " ◆ answer", "{context}");
        assert_eq!(from_edge(&buffer, list, y, 5, 5), "    ?", "{context}");
        let quiet = line_of(&view, &ui, width, &Row::Card { card: idle() });
        assert_eq!(from_edge(&buffer, list, quiet, 5, 5), "    ?", "{context}");
        if !is_s(width) {
            assert_eq!(
                from_edge(&buffer, list, y, 29, 10),
                "permission",
                "{context}"
            );
            assert_eq!(from_edge(&buffer, list, y, 33, 2), "cc", "{context}");
            // EDITED (2026-10-24): the 16 cells name the project, where they named the worktree.
            assert_eq!(from_edge(&buffer, list, y, 49, 6), "proj  ", "{context}");
            assert_eq!(from_edge(&buffer, list, quiet, 33, 2), "cc", "{context}");
        }
    }
}

// ---- the age on both rows of one agent (s3-copies review F-2) ----------------------------------

#[test]
fn a_waiting_agents_attention_row_and_agent_row_draw_the_same_age_and_both_reset_on_a_transition() {
    // Explicit observation instants and an explicit `UiView::now`, so the age is a number, never
    // the unknown `?`: every agent first seen at 1 s, the frame drawn at 181 s — three minutes.
    // Then the Waiting agent is observed Busy at 200 s and the frame drawn at 245 s: both of its
    // rows reset to 45 s, in Working and under its worktree alike.
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    let mut scene = estate();
    scene
        .since
        .observe(&scene.derived.cards, ElapsedMillis::new(1_000));
    let age_of = |scene: &Scene, now: u64, rows: [Row; 2], expected: &str| {
        let view = UiView {
            now: Some(ElapsedMillis::new(now)),
            ..scene.view()
        };
        let ui = UiState::new();
        for width in COPY_WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            for row in &rows {
                let y = line_of(&view, &ui, width, row);
                assert_eq!(
                    from_edge(&buffer, list, y, 5, 5).trim_start(),
                    expected,
                    "at {width}: {row:?}'s age"
                );
            }
        }
    };
    age_of(
        &scene,
        181_000,
        [
            attention(waiting(), Section::NeedsYou),
            Row::Card { card: waiting() },
        ],
        "3m",
    );

    scene.card_mut(&waiting()).state = CardState::Busy;
    scene
        .since
        .observe(&scene.derived.cards, ElapsedMillis::new(200_000));
    age_of(
        &scene,
        245_000,
        [
            attention(waiting(), Section::Working),
            Row::Card { card: waiting() },
        ],
        "45s",
    );
}

// ---- one fold (`ADR-0037` "One fold", Arc 18) --------------------------------------------------

const EMPTY: &str = "/w/proj-empty";

fn main_row() -> Row {
    Row::ChamberRow {
        group: CryptId::new(PathBuf::from(PROJ)),
        chamber: ChamberId::new(PathBuf::from(PROJ)),
    }
}

fn empty_row() -> Row {
    Row::ChamberRow {
        group: CryptId::new(PathBuf::from(PROJ)),
        chamber: ChamberId::new(PathBuf::from(EMPTY)),
    }
}

/// The first line of the first row `wanted` picks this frame.
fn y_where(view: &UiView<'_>, ui: &UiState, width: u16, wanted: impl Fn(&Row) -> bool) -> u16 {
    let layout = frame_at(view, ui, width, HEIGHT);
    match layout.list.placed.iter().find(|placed| wanted(&placed.row)) {
        Some(placed) => placed.y,
        None => panic!("no such row at {width}: {:?}", layout.list.placed),
    }
}

/// The project header's first line this frame.
fn header_y(view: &UiView<'_>, ui: &UiState, width: u16) -> u16 {
    y_where(view, ui, width, |row| {
        matches!(row, Row::CryptHeader { .. })
    })
}

/// The glyph block's text for `states` (`agent_glyph_spans`), as a folded worktree row draws it.
fn glyph_text(states: &[CardState], ui: &UiState) -> String {
    agent_glyph_spans(states, ui.design())
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn a_folded_worktree_hides_its_agent_rows_and_draws_every_agents_glyph_the_dead_only_while_shown() {
    // A folded worktree contributes its row alone; its glyph block (the last five
    // cells) draws every agent's glyph — the Dead left out while `.` hides them — and an open
    // worktree's block stays blank.
    let mut scene = estate();
    scene.tracking = folded_tracking(&[], &[], &[FEAT]);
    let view = scene.view();
    for shown in [DeadAgents::Shown, DeadAgents::Hidden] {
        let all = rows(
            &view,
            ListChoices {
                dead: shown,
                ..ListChoices::default()
            },
        );
        assert!(all.contains(&feat_row()), "{shown:?}: {all:?}");
        for card in [waiting(), busy(), dead()] {
            assert!(
                !all.contains(&Row::Card { card: card.clone() }),
                "{shown:?}: {card:?} is folded away: {all:?}"
            );
        }
        for card in [done(), idle(), unknown()] {
            assert!(
                all.contains(&Row::Card { card: card.clone() }),
                "{shown:?}: {card:?} under the open main checkout: {all:?}"
            );
        }
    }
    for tier in TIERS {
        for width in COPY_WIDTHS {
            for (dead, states) in [
                (
                    DeadAgents::Shown,
                    &[CardState::Waiting, CardState::Busy, CardState::Dead][..],
                ),
                (
                    DeadAgents::Hidden,
                    &[CardState::Waiting, CardState::Busy][..],
                ),
            ] {
                let context = format!("{} {dead:?} at {width}", tier.key());
                let mut ui = ui_in(tier);
                ui.set_dead_agents(dead);
                let buffer = frame(width, &view, &ui);
                let list = list_width(width);
                let feat = line_of(&view, &ui, width, &feat_row());
                assert_eq!(
                    from_edge(&buffer, list, feat, 5, 5).trim_end(),
                    glyph_text(states, &ui),
                    "{context}: the folded worktree's glyph block"
                );
                let main = line_of(&view, &ui, width, &main_row());
                assert_eq!(
                    from_edge(&buffer, list, main, 5, 5),
                    "     ",
                    "{context}: the open worktree's block is blank"
                );
                let lines = list_lines(&buffer, width);
                for title in ["answer the prompt", "refactor the parser"] {
                    assert_eq!(
                        lines.iter().filter(|line| line.contains(title)).count(),
                        1,
                        "{context}: {title:?} only in its section: {lines:?}"
                    );
                }
                assert!(
                    !lines.iter().any(|line| line.contains("old spike")),
                    "{context}: {lines:?}"
                );
            }
        }
    }
}

#[test]
fn a_folded_worktrees_waiting_agent_keeps_its_attention_row_and_its_glyph_on_the_worktree_row() {
    // Boundary test: the fold hides the agent row under the worktree, never the copy in
    // Needs you; the worktree row says the agent is there by its glyph, in the state's colour.
    let mut scene = estate();
    scene.tracking = folded_tracking(&[], &[], &[FEAT]);
    let view = scene.view();
    let all = rows(&view, ListChoices::default());
    assert!(
        all.contains(&attention(waiting(), Section::NeedsYou)),
        "{all:?}"
    );
    assert!(!all.contains(&Row::Card { card: waiting() }), "{all:?}");
    let theme = agentlemancer_ui::theme::load::built_in();
    for tier in TIERS {
        let ui = ui_in(tier);
        let glyph = tier.state(CardState::Waiting);
        for width in COPY_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let lines = list_lines(&buffer, width);
            let on_top = line_of(&view, &ui, width, &attention(waiting(), Section::NeedsYou));
            assert!(
                lines[usize::from(on_top)].starts_with(&format!(" {glyph} answer the prompt")),
                "{context}: {lines:?}"
            );
            let feat = line_of(&view, &ui, width, &feat_row());
            assert_eq!(
                from_edge(&buffer, list, feat, 5, 1),
                glyph,
                "{context}: the Waiting glyph leads the block, the most urgent first"
            );
            assert_eq!(
                buffer.cell((list - 5, feat)).map(|cell| cell.fg),
                Some(theme.state_color(CardState::Waiting)),
                "{context}"
            );
        }
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Every row kind's arrow, open and closed, in every tier."
)]
fn every_fold_wears_one_dim_arrow_where_its_kind_puts_it_and_a_row_with_nothing_to_fold_none() {
    // R3, R4, R5: a project header's arrow at column 0, always; a worktree row's at
    // 1 while an agent row would be drawn under it open; an agent row's at 3 while its Card has a
    // folded ancestor whose row would be drawn expanded. `▾` open, `▸` closed (ascii `v`, `>`),
    // in `text.dim`. An attention row, a folded ancestor and a worktree with nothing under it
    // have none — the empty worktree never looks folded, though `folded_chambers` lists it.
    let mut base = estate_with_folds();
    // The head of the Lineage needs you, so it has an attention row as well as its agent row.
    base.card_mut(&idle()).state = CardState::Waiting;
    base.derived.crypts[0]
        .chambers
        .push(chamber(EMPTY, false, "empty", &[]));
    let theme = agentlemancer_ui::theme::load::built_in();
    let dim = theme.color(RoleName::TextDim);
    for tier in TIERS {
        let (open, closed) = match tier {
            GlyphTier::Unicode | GlyphTier::NerdFont => ("▾", "▸"),
            GlyphTier::Ascii => ("v", ">"),
        };
        assert_eq!(
            (
                tier.structure(Structure::FoldOpen),
                tier.structure(Structure::FoldClosed)
            ),
            (open, closed),
            "{}",
            tier.key()
        );
        for width in COPY_WIDTHS {
            let list = list_width(width);
            let context = format!("{} at {width}", tier.key());
            let arrow_at = |buffer: &Buffer, x: u16, y: u16, glyph: &str, what: &str| {
                assert_eq!(cells(buffer, x, y, 1), glyph, "{context}: {what}");
                assert_eq!(
                    buffer.cell((x, y)).map(|cell| cell.fg),
                    Some(dim),
                    "{context}: {what}'s arrow is dim"
                );
            };

            // The main checkout open, `feat` folded, the empty worktree listed folded, the head's
            // Lineage open.
            let mut scene = estate_with_folds();
            scene.derived = base.derived.clone();
            scene.tracking = folded_tracking(&[], &[idle(), dead()], &[FEAT, EMPTY]);
            let view = scene.view();
            let ui = ui_in(tier);
            let buffer = frame(width, &view, &ui);
            arrow_at(&buffer, 0, header_y(&view, &ui, width), open, "the header");
            arrow_at(
                &buffer,
                1,
                line_of(&view, &ui, width, &main_row()),
                open,
                "the open worktree",
            );
            arrow_at(
                &buffer,
                1,
                line_of(&view, &ui, width, &feat_row()),
                closed,
                "the folded worktree",
            );
            let head = line_of(&view, &ui, width, &Row::Card { card: idle() });
            arrow_at(&buffer, 3, head, open, "the head's agent row");
            let empty = line_of(&view, &ui, width, &empty_row());
            assert_eq!(
                cells(&buffer, 0, empty, 3),
                "   ",
                "{context}: nothing under it, no arrow"
            );
            assert_eq!(
                from_edge(&buffer, list, empty, 5, 5),
                "     ",
                "{context}: and no glyphs"
            );
            assert_eq!(row_fold(&view, &empty_row(), DeadAgents::Shown), None);
            for card in [done(), unknown()] {
                let row = Row::Card { card };
                let y = line_of(&view, &ui, width, &row);
                assert_eq!(
                    cells(&buffer, 0, y, 5),
                    "     ",
                    "{context}: {row:?} has no ancestor, no arrow"
                );
                assert_eq!(row_fold(&view, &row, DeadAgents::Shown), None);
            }
            for (card, section) in [
                (idle(), Section::NeedsYou),
                (waiting(), Section::NeedsYou),
                (done(), Section::NeedsYou),
                (busy(), Section::Working),
            ] {
                let row = attention(card, section);
                let y = line_of(&view, &ui, width, &row);
                assert_eq!(
                    (cells(&buffer, 0, y, 1), cells(&buffer, 2, y, 1)),
                    (" ".to_owned(), " ".to_owned()),
                    "{context}: {row:?} draws no arrow"
                );
                assert_eq!(row_fold(&view, &row, DeadAgents::Shown), None, "{context}");
            }
            let ancestor_row = Row::FoldedCard {
                card: ancestor(),
                head: idle(),
            };
            let y = line_of(&view, &ui, width, &ancestor_row);
            assert_eq!(cells(&buffer, 0, y, 5), "     ", "{context}: the ancestor");
            assert_eq!(row_fold(&view, &ancestor_row, DeadAgents::Shown), None);

            // The head's Lineage closed, the project collapsed: the closed arrows.
            scene.tracking = folded_tracking(&[], &[], &[FEAT, EMPTY]);
            let view = scene.view();
            let buffer = frame(width, &view, &ui);
            let head = line_of(&view, &ui, width, &Row::Card { card: idle() });
            arrow_at(&buffer, 3, head, closed, "the head's closed Lineage");
            scene.tracking = folded_tracking(&[PROJ], &[], &[FEAT, EMPTY]);
            let view = scene.view();
            let buffer = frame(width, &view, &ui);
            arrow_at(
                &buffer,
                0,
                header_y(&view, &ui, width),
                closed,
                "the collapsed header",
            );

            // `.` hides the head's only ancestor, which is Dead: nothing would be drawn
            // expanded, so the agent row has no arrow.
            scene.tracking = folded_tracking(&[], &[idle()], &[]);
            let view = scene.view();
            let mut ui = ui_in(tier);
            ui.set_dead_agents(DeadAgents::Hidden);
            let buffer = frame(width, &view, &ui);
            let head = line_of(&view, &ui, width, &Row::Card { card: idle() });
            assert_eq!(
                cells(&buffer, 0, head, 5),
                "     ",
                "{context}: only a hidden Dead ancestor, no arrow"
            );
            assert_eq!(
                row_fold(&view, &Row::Card { card: idle() }, DeadAgents::Hidden),
                None
            );
        }
    }
}

#[test]
fn a_worktree_whose_only_agents_are_dead_has_no_arrow_and_no_glyphs_while_dot_hides_them() {
    // Boundary test: with `.` hiding the Dead, `feat` (its only agent Dead) has nothing
    // under it — no arrow, no glyphs, though `folded_chambers` lists it; shown again, it is a
    // folded worktree with the Dead agent's glyph.
    let mut scene = Scene::new(vec![
        (card(idle(), CardState::Idle, "tidy up"), true),
        (
            card(id(HarnessKind::Omp, "dead-two"), CardState::Dead, "older"),
            false,
        ),
    ]);
    scene.tracking = folded_tracking(&[], &[], &[FEAT]);
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    for tier in TIERS {
        for width in COPY_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let list = list_width(width);
            let mut ui = ui_in(tier);
            ui.set_dead_agents(DeadAgents::Hidden);
            let buffer = frame(width, &view, &ui);
            let feat = line_of(&view, &ui, width, &feat_row());
            assert_eq!(cells(&buffer, 0, feat, 3), "   ", "{context}: no arrow");
            assert_eq!(
                from_edge(&buffer, list, feat, 5, 5),
                "     ",
                "{context}: no glyphs"
            );
            assert_eq!(row_fold(&view, &feat_row(), DeadAgents::Hidden), None);

            ui.set_dead_agents(DeadAgents::Shown);
            let buffer = frame(width, &view, &ui);
            // The hidden count's line is gone, so the row is drawn one line higher.
            let feat = line_of(&view, &ui, width, &feat_row());
            assert_eq!(
                cells(&buffer, 1, feat, 1),
                tier.structure(Structure::FoldClosed),
                "{context}: shown, it is folded"
            );
            assert_eq!(
                from_edge(&buffer, list, feat, 5, 5).trim_end(),
                tier.state(CardState::Dead),
                "{context}: the Dead agent's glyph"
            );
            assert_eq!(
                buffer.cell((list - 5, feat)).map(|cell| cell.fg),
                Some(theme.state_color(CardState::Dead)),
                "{context}"
            );
        }
    }
}

#[test]
fn a_lineage_heads_lineage_count_reads_the_same_whether_its_worktree_is_folded_or_open() {
    // Trap 2: `lineage: N` counts the rows the head's own Lineage fold hides; a
    // worktree fold around the head changes neither N nor the badge on its attention row — the
    // selected row's second line in S and M, and the detail pane beside the list.
    let first = id(HarnessKind::ClaudeCode, "first");
    let mut scene = estate();
    scene.card_mut(&waiting()).lineage.folded = vec![first.clone()];
    scene
        .derived
        .cards
        .push(card(first.clone(), CardState::Dead, "first attempt"));
    scene.derived.crypts[0].cards.push(first.clone());
    scene.derived.crypts[0].chambers[1].cards.push(first);
    let row = attention(waiting(), Section::NeedsYou);
    for tier in TIERS {
        let mut ui = ui_in(tier);
        ui.select(Selection::Attention(waiting(), Section::NeedsYou));
        let word = format!(
            "{}: 1",
            agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Lineage, ui.words())
        );
        for width in COPY_WIDTHS {
            let context = format!("{} at {width}", tier.key());
            ui.set_frame_size(width, HEIGHT);
            let drawn = |folded: &[&str]| {
                let mut scene_at = estate();
                scene_at.derived = scene.derived.clone();
                scene_at.tracking = folded_tracking(&[], &[], folded);
                let view = scene_at.view();
                let (y, lines) = placed_lines(&view, &ui, width, &row);
                let buffer = frame(width, &view, &ui);
                let list = list_width(width);
                let second = cells(&buffer, 0, y + 1, list);
                let detail: Vec<String> = (0..HEIGHT)
                    .map(|line| cells(&buffer, list, line, width - list))
                    .filter(|line| line.contains(&word))
                    .collect();
                (cells(&buffer, 0, y, list), lines, second, detail)
            };
            let open = drawn(&[]);
            let folded = drawn(&[FEAT]);
            assert_eq!(open.1, 2, "{context}: the badge grows the selected row");
            assert!(
                open.2.contains(&word)
                    || open.2.trim_end().ends_with(&format!(
                        "{}{}{}",
                        tier.structure(Structure::Truncate),
                        tier.structure(Structure::Separator),
                        more_of(tier)
                    )),
                "{context}: the second line says {word:?}: {:?}",
                open.2
            );
            assert_eq!(open, folded, "{context}: the worktree fold changes neither");
            if pane_width(width).is_some() {
                assert!(
                    !open.3.is_empty(),
                    "{context}: the detail pane says {word:?}"
                );
            }
        }
    }
}

#[test]
fn a_project_whose_worktrees_are_folded_or_collapsed_counts_every_agent_on_both_header_lines() {
    // Trap 5: the project header's `◆n ✓m ◐k` and the list's header line count
    // agents, never rows — a folded worktree's agents and a collapsed project's are counted as
    // before, and so is the Dead `.` hides under a folded worktree.
    for (collapsed, folded) in [
        (&[][..], &[PROJ, FEAT][..]),
        (&[PROJ][..], &[][..]),
        (&[PROJ][..], &[PROJ, FEAT][..]),
    ] {
        let mut scene = estate();
        scene.tracking = folded_tracking(collapsed, &[], folded);
        let view = scene.view();
        let all = rows(&view, ListChoices::default());
        assert!(
            all.iter().any(|row| matches!(
                row,
                Row::CryptHeader {
                    counts: CryptCounts {
                        waiting: 1,
                        done: 1,
                        busy: 1
                    },
                    ..
                }
            )),
            "{collapsed:?} {folded:?}: {all:?}"
        );
        for tier in TIERS {
            let [w, d, b] = [CardState::Waiting, CardState::Done, CardState::Busy]
                .map(|state| tier.state(state));
            for width in COPY_WIDTHS {
                let context = format!("{} at {width}: {collapsed:?} {folded:?}", tier.key());
                let mut ui = ui_in(tier);
                let buffer = frame(width, &view, &ui);
                let lines = list_lines(&buffer, width);
                assert!(
                    lines[0].starts_with(&format!("{w}1 {d}1")),
                    "{context}: the header line: {lines:?}"
                );
                let header = &lines[usize::from(header_y(&view, &ui, width))];
                assert!(
                    header.ends_with(&format!(" {w}1 {d}1 {b}1")),
                    "{context}: the project header: {header:?}"
                );
                ui.set_dead_agents(DeadAgents::Hidden);
                let lines = list_lines(&frame(width, &view, &ui), width);
                assert!(
                    lines[0].starts_with(&format!("{w}1 {d}1"))
                        && lines[0].ends_with("1 dead hidden"),
                    "{context}: {lines:?}"
                );
            }
        }
    }
}

#[test]
fn a_hidden_glob_worktree_holding_a_live_agent_keeps_its_row_when_folded() {
    // Trap 3 (`ADR-0031` V8): whether a worktree row is drawn is V8's rule — a live
    // agent keeps a `[worktrees] hide` worktree listed — never its fold. Folded, the row stays,
    // with its `hidden` mark, its closed arrow and its agents' glyphs.
    let mut scene = estate();
    scene.derived.crypts[0].chambers[1].hidden = true;
    for folded in [&[][..], &[FEAT][..]] {
        scene.tracking = folded_tracking(&[], &[], folded);
        let view = scene.view();
        let all = rows(&view, ListChoices::default());
        assert!(all.contains(&feat_row()), "{folded:?}: {all:?}");
        for tier in TIERS {
            let ui = ui_in(tier);
            for width in COPY_WIDTHS {
                let context = format!("{} at {width}: {folded:?}", tier.key());
                let buffer = frame(width, &view, &ui);
                let list = list_width(width);
                let y = line_of(&view, &ui, width, &feat_row());
                let line = cells(&buffer, 0, y, list);
                assert!(
                    line.contains(agentlemancer_ui::HIDDEN_MARK),
                    "{context}: {line:?}"
                );
                let (arrow, block) = if folded.is_empty() {
                    (Structure::FoldOpen, String::new())
                } else {
                    (
                        Structure::FoldClosed,
                        glyph_text(&[CardState::Waiting, CardState::Busy, CardState::Dead], &ui),
                    )
                };
                assert_eq!(cells(&buffer, 1, y, 1), tier.structure(arrow), "{context}");
                assert_eq!(
                    from_edge(&buffer, list, y, 5, 5).trim_end(),
                    block,
                    "{context}"
                );
            }
        }
    }
}

/// The widths the fold's geometry is read at: both sides of the S/M cut, M at its cap, the pane
/// at its short and its facts form, and the widest frame the journeys draw.
const FOLD_WIDTHS: [u16; 7] = [40, 79, 80, 92, 105, 125, 187];

#[test]
fn a_fold_arrow_and_its_state_move_no_right_anchored_column_in_any_tier() {
    // R3, R4: the arrows sit in the lead's own cells, so folding or opening a
    // row changes its arrow — and, on a worktree row, its glyph block, the last 5 cells — and
    // nothing else on it: the name or title and every block from the right edge keep their
    // cells, in S and M, beside either pane form, in every tier. An agent row with an arrow
    // reads its title and age where an agent row without one does.
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in FOLD_WIDTHS {
            let list = list_width(width);
            let context = format!("{} at {width} (list {list})", tier.key());

            // A worktree row, open and folded; the main checkout beside it stays open.
            let drawn = |collapsed: &[&str], folded: &[&str]| {
                let mut scene = estate();
                scene.tracking = folded_tracking(collapsed, &[], folded);
                let view = scene.view();
                let buffer = frame(width, &view, &ui);
                let header = header_y(&view, &ui, width);
                let rows = if collapsed.is_empty() {
                    [feat_row(), main_row()].map(|row| {
                        let y = line_of(&view, &ui, width, &row);
                        (cells(&buffer, 0, y, 1), cells(&buffer, 2, y, list - 7))
                    })
                } else {
                    [
                        (String::new(), String::new()),
                        (String::new(), String::new()),
                    ]
                };
                (cells(&buffer, 1, header, list - 1), rows)
            };
            let (open_header, [open_feat, open_main]) = drawn(&[], &[]);
            let (_, [folded_feat, folded_main]) = drawn(&[], &[FEAT]);
            assert_eq!(open_feat, folded_feat, "{context}: the worktree row");
            assert_eq!(open_main, folded_main, "{context}: its neighbour");
            let (collapsed_header, _) = drawn(&[PROJ], &[]);
            assert_eq!(
                open_header, collapsed_header,
                "{context}: the project header, its counts against the edge"
            );

            // The Lineage head's agent row, its fold open and closed, beside an agent row with
            // no arrow.
            let head = |expanded: &[CardId]| {
                let mut scene = estate_with_folds();
                scene.tracking = tracking(&[], expanded);
                let view = scene.view();
                let buffer = frame(width, &view, &ui);
                let y = line_of(&view, &ui, width, &Row::Card { card: idle() });
                let plain = line_of(&view, &ui, width, &Row::Card { card: unknown() });
                (
                    cells(&buffer, 0, y, 3),
                    cells(&buffer, 4, y, list - 4),
                    (cells(&buffer, 7, y, 7), from_edge(&buffer, list, y, 5, 5)),
                    (
                        cells(&buffer, 7, plain, 7),
                        from_edge(&buffer, list, plain, 5, 5),
                    ),
                )
            };
            let open = head(&[idle(), dead()]);
            let closed = head(&[]);
            assert_eq!(
                (&open.0, &open.1),
                (&closed.0, &closed.1),
                "{context}: the head's agent row"
            );
            assert_eq!(
                open.2,
                ("tidy up".to_owned(), "    ?".to_owned()),
                "{context}: with its arrow, the title at 7 and the age last"
            );
            assert_eq!(
                open.3,
                ("silent ".to_owned(), "    ?".to_owned()),
                "{context}: without one, the same columns"
            );
        }
    }
}

#[test]
fn a_selection_on_a_row_a_fold_hides_moves_up_the_tree_to_its_worktree_or_its_project() {
    // Selection rules 2-4 through `follow_selection`: an agent row a worktree fold hides goes to
    // that worktree's row (trap 1); an agent row or a worktree row a project collapse hides goes
    // to the project header; a Lineage ancestor whose head's fold closes is an agent row gone,
    // so it goes to its own worktree's row (rule 3 — never the head's agent row, which only
    // `space` on the ancestor selects, R6). A selection the fold leaves drawn stays.
    let worktree = |path: &str| Selection::Chamber(ChamberId::new(PathBuf::from(path)));
    let mut folded = estate();
    folded.tracking = folded_tracking(&[], &[], &[FEAT]);
    for card in [waiting(), busy(), dead()] {
        assert_eq!(
            followed(
                &folded,
                ListChoices::default(),
                Selection::Card(card.clone())
            ),
            Some(worktree(FEAT)),
            "{card:?}"
        );
    }
    for kept in [
        Selection::Card(idle()),
        Selection::Attention(waiting(), Section::NeedsYou),
        worktree(FEAT),
    ] {
        assert_eq!(
            followed(&folded, ListChoices::default(), kept.clone()),
            Some(kept)
        );
    }

    let mut collapsed = estate();
    collapsed.tracking = folded_tracking(&[PROJ], &[], &[FEAT]);
    for start in [
        Selection::Card(idle()),
        Selection::Card(waiting()),
        worktree(FEAT),
        worktree(PROJ),
    ] {
        assert_eq!(
            followed(&collapsed, ListChoices::default(), start.clone()),
            Some(Selection::Crypt(CryptId::new(PathBuf::from(PROJ)))),
            "{start:?}"
        );
    }

    // `ancestor` sits in the main checkout, folded behind the Idle head there.
    let mut closed = estate_with_folds();
    closed.tracking = tracking(&[], &[dead()]);
    assert_eq!(
        followed(&closed, ListChoices::default(), Selection::Card(ancestor())),
        Some(worktree(PROJ))
    );
}

// ---- unread, the shimmer and the entry sweep (`ADR-0041`) -----------------------------------------

/// The first cell of `title` on line `y`, read off the frame.
fn title_cell(buffer: &Buffer, width: u16, y: u16, title: &str) -> u16 {
    let line = cells(buffer, 0, y, list_width(width));
    let Some(byte) = line.find(title) else {
        panic!("{title:?} is not on line {y}: {line:?}");
    };
    u16::try_from(line[..byte].chars().count()).unwrap_or(u16::MAX)
}

/// Whether `title` on `row` is drawn bold, every cell of it.
fn bold_title(view: &UiView<'_>, ui: &UiState, width: u16, row: &Row, title: &str) -> bool {
    let buffer = frame(width, view, ui);
    let y = line_of(view, ui, width, row);
    let x = title_cell(&buffer, width, y, title);
    (x..x + u16::try_from(title.len()).unwrap_or(0)).all(|column| {
        buffer
            .cell((column, y))
            .is_some_and(|cell| cell.modifier.contains(Modifier::BOLD))
    })
}

#[test]
fn an_agent_in_needs_you_is_bold_on_both_rows_until_a_click_on_either_reads_it() {
    let scene = estate();
    let view = scene.view();
    for width in COPY_WIDTHS {
        for clicked in [
            attention(waiting(), Section::NeedsYou),
            Row::Card { card: waiting() },
        ] {
            let context = format!("at {width}, clicking {clicked:?}");
            let mut ui = ui_in(GlyphTier::Unicode);
            ui.set_frame_size(width, HEIGHT);
            ui.note_needs_you(&scene.derived, Timestamp::new(1_000));
            let rows_of_waiting = [
                attention(waiting(), Section::NeedsYou),
                Row::Card { card: waiting() },
            ];
            for row in &rows_of_waiting {
                assert!(
                    bold_title(&view, &ui, width, row, "answer the prompt"),
                    "{context}: {row:?} is unread"
                );
            }
            assert!(
                !bold_title(
                    &view,
                    &ui,
                    width,
                    &attention(busy(), Section::Working),
                    "refactor"
                ),
                "{context}: Working is never unread"
            );
            let y = line_of(&view, &ui, width, &clicked);
            assert_eq!(
                handle_mouse(left_click(10, y), &mut ui, &view, width, HEIGHT),
                KeyOutcome::Handled,
                "{context}"
            );
            // Read at once, on the selected row too: a selected title is bright, never bold, so
            // bold says unread alone (design rule 7, 2026-10-23).
            for row in &rows_of_waiting {
                assert!(
                    !bold_title(&view, &ui, width, row, "answer the prompt"),
                    "{context}: {row:?} is read"
                );
            }
            assert!(
                bold_title(
                    &view,
                    &ui,
                    width,
                    &attention(done(), Section::NeedsYou),
                    "ship"
                ),
                "{context}: the other agent stays unread"
            );
            assert_eq!(
                ui.take_reads(),
                vec![waiting()],
                "{context}: one read logged"
            );
            assert_eq!(
                ui.take_reads(),
                Vec::<CardId>::new(),
                "{context}: the log is drained"
            );
        }
    }
}

#[test]
fn enter_reads_the_selected_agent_and_j_and_k_read_nothing() {
    let scene = estate();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(40, HEIGHT);
    ui.note_needs_you(&scene.derived, Timestamp::new(1_000));
    // j selects the first row (Waiting's attention row), then walks onto Done's and back.
    for code in [KeyCode::Char('j'), KeyCode::Char('j'), KeyCode::Char('k')] {
        assert_eq!(handle_key(key(code), &mut ui, &view), KeyOutcome::Handled);
    }
    assert!(
        ui.is_unread(&waiting()) && ui.is_unread(&done()),
        "walking reads nothing"
    );
    assert_eq!(ui.take_reads(), Vec::<CardId>::new());
    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Act(Intent::Jump { card: waiting() })
    );
    assert!(!ui.is_unread(&waiting()), "enter reads it");
    assert!(ui.is_unread(&done()));
    assert_eq!(ui.take_reads(), vec![waiting()]);
}

#[test]
fn a_click_on_a_done_agent_holds_its_read_until_the_selection_leaves_it() {
    let mut scene = estate();
    let width = 92;
    let mut ui = ui_in(GlyphTier::Unicode);
    ui.set_frame_size(width, HEIGHT);
    ui.note_needs_you(&scene.derived, Timestamp::new(1_000));
    let row = attention(done(), Section::NeedsYou);
    {
        let view = scene.view();
        let y = line_of(&view, &ui, width, &row);
        assert_eq!(
            handle_mouse(left_click(10, y), &mut ui, &view, width, HEIGHT),
            KeyOutcome::Handled
        );
        assert!(!ui.is_unread(&done()), "the click reads it at once");
        assert!(
            !bold_title(&view, &ui, width, &row, "ship"),
            "and its selected title is not bold"
        );
        assert_eq!(
            ui.take_reads(),
            Vec::<CardId>::new(),
            "the read that would clear the Done waits while the Card is selected"
        );
        // The second click arms, the third Jumps — on the same line, which nothing moved.
        assert_eq!(
            handle_mouse(left_click(10, y), &mut ui, &view, width, HEIGHT),
            KeyOutcome::Handled
        );
        assert_eq!(
            handle_mouse(left_click(10, y), &mut ui, &view, width, HEIGHT),
            KeyOutcome::Act(Intent::Jump { card: done() })
        );
        assert_eq!(ui.take_reads(), Vec::<CardId>::new(), "still selected");
        ui.select(Selection::Attention(busy(), Section::Working));
        assert_eq!(
            ui.take_reads(),
            vec![done()],
            "released once the selection left it"
        );
        assert_eq!(ui.take_reads(), Vec::<CardId>::new(), "and only once");

        let y = line_of(&view, &ui, width, &row);
        assert_eq!(
            handle_mouse(left_click(10, y), &mut ui, &view, width, HEIGHT),
            KeyOutcome::Handled
        );
    }
    // A held read whose Card stopped being Done is dropped: a later Done is a later turn.
    scene.card_mut(&done()).state = CardState::Busy;
    ui.note_needs_you(&scene.derived, Timestamp::new(2_000));
    scene.card_mut(&done()).state = CardState::Done;
    ui.note_needs_you(&scene.derived, Timestamp::new(3_000));
    ui.select(Selection::Attention(busy(), Section::Working));
    assert_eq!(
        ui.take_reads(),
        Vec::<CardId>::new(),
        "dropped, never released"
    );
}

#[test]
fn only_an_entry_after_the_first_install_sweeps_for_three_seconds_and_a_return_is_unread_again() {
    let mut scene = estate();
    let mut ui = UiState::new();
    ui.note_needs_you(&scene.derived, Timestamp::new(1_000));
    ui.set_clock(Timestamp::new(1_000));
    assert_eq!(
        ui.sweep_frame(&waiting()),
        None,
        "the first install saw nothing enter"
    );
    assert!(ui.is_unread(&waiting()), "but it is unread");

    // Busy turns Waiting at 10 s: it entered, so it sweeps from 10 s for three seconds.
    scene.card_mut(&busy()).state = CardState::Waiting;
    ui.note_needs_you(&scene.derived, Timestamp::new(10_000));
    for (at, frame) in [
        (10_000, Some(0)),
        (10_350, Some(3)),
        (12_999, Some(29)),
        (13_000, None),
    ] {
        ui.set_clock(Timestamp::new(at));
        assert_eq!(ui.sweep_frame(&busy()), frame, "at {at}");
    }
    ui.set_clock(Timestamp::new(10_500));
    ui.read(&busy());
    assert_eq!(ui.sweep_frame(&busy()), None, "a read ends the sweep");

    // It leaves Needs you and comes back: unread again, sweeping from its return.
    scene.card_mut(&busy()).state = CardState::Busy;
    ui.note_needs_you(&scene.derived, Timestamp::new(20_000));
    assert!(!ui.is_unread(&busy()));
    scene.card_mut(&busy()).state = CardState::Done;
    ui.note_needs_you(&scene.derived, Timestamp::new(30_000));
    ui.set_clock(Timestamp::new(30_100));
    assert!(ui.is_unread(&busy()));
    assert_eq!(ui.sweep_frame(&busy()), Some(1));

    ui.set_animation(agentlemancer_ui::Animation::Off);
    assert_eq!(
        ui.sweep_frame(&busy()),
        None,
        "nothing moves with animation off"
    );
    assert!(ui.is_unread(&busy()), "but it is still unread");
}

#[test]
fn the_entry_sweep_lights_one_title_cell_per_frame_in_text_selected() {
    let mut scene = estate();
    let theme = agentlemancer_ui::theme::load::built_in();
    let bright = theme.color(RoleName::TextSelected);
    let mut ui = ui_in(GlyphTier::Unicode);
    ui.note_needs_you(&scene.derived, Timestamp::new(0));
    scene.card_mut(&busy()).state = CardState::Waiting;
    ui.note_needs_you(&scene.derived, Timestamp::new(10_000));
    let view = scene.view();
    for (at, head) in [(10_000_i64, 0_u16), (10_400, 4)] {
        ui.set_clock(Timestamp::new(at));
        let buffer = frame(40, &view, &ui);
        for row in [
            attention(busy(), Section::NeedsYou),
            Row::Card { card: busy() },
        ] {
            let y = line_of(&view, &ui, 40, &row);
            let x = title_cell(&buffer, 40, y, "refactor the parser");
            let lit: Vec<u16> = (0..19)
                .filter(|offset| buffer.cell((x + offset, y)).map(|cell| cell.fg) == Some(bright))
                .collect();
            assert_eq!(lit, vec![head], "at {at}: {row:?}");
        }
    }
}

#[test]
fn the_needs_you_header_shimmers_with_the_clock_and_working_and_a_still_list_never_do() {
    let scene = estate();
    let view = scene.view();
    let theme = agentlemancer_ui::theme::load::built_in();
    let base = theme.color(RoleName::StateWaiting);
    let bright = theme.color(RoleName::TextSelected);
    let header_fgs = |ui: &UiState, word: &str| {
        let buffer = frame(40, &view, ui);
        let lines = list_lines(&buffer, 40);
        let Some(y) = lines.iter().position(|line| line.starts_with(word)) else {
            panic!("no {word} header in {lines:?}");
        };
        let header = u16::try_from(lines[y].chars().count()).unwrap_or(0);
        let y = u16::try_from(y).unwrap_or(u16::MAX);
        (0..header)
            .map(|x| buffer.cell((x, y)).map_or(Color::Reset, |cell| cell.fg))
            .collect::<Vec<Color>>()
    };
    let mut ui = ui_in(GlyphTier::Unicode);
    // Frame 3 (`NEEDS YOU 2` is 11 cells, a pass is 17 frames): the head on cell 3.
    ui.set_clock(Timestamp::new(300));
    let lit = header_fgs(&ui, "NEEDS YOU");
    assert_eq!(lit[3], bright);
    assert!(
        lit[2] != base && lit[2] != bright,
        "a halo beside the head: {lit:?}"
    );
    assert!(
        lit[..2].iter().chain(&lit[5..]).all(|fg| *fg == base),
        "{lit:?}"
    );
    assert!(
        header_fgs(&ui, "WORKING")
            .iter()
            .all(|fg| *fg == theme.color(RoleName::TextDim)),
        "Working never shimmers"
    );
    ui.set_animation(agentlemancer_ui::Animation::Off);
    assert!(header_fgs(&ui, "NEEDS YOU").iter().all(|fg| *fg == base));
}

#[test]
fn the_list_animates_while_needs_you_is_drawn_a_row_sweeps_or_a_busy_glyph_turns() {
    let mut scene = estate();
    let mut ui = UiState::new();
    ui.note_needs_you(&scene.derived, Timestamp::new(0));
    ui.set_clock(Timestamp::new(5_000));
    let shown = rows(&scene.view(), ListChoices::default());
    let hidden = rows_with(&scene.view(), Sections::Hidden);
    assert!(
        ui.animating(&shown, &scene.derived),
        "the Needs you header shimmers"
    );
    assert!(
        ui.animating(&hidden, &scene.derived),
        "the Busy agent's glyph turns under its worktree"
    );
    for glyphs in [
        Glyphs::new(GlyphTier::Ascii, PerState::Distinct),
        Glyphs::new(GlyphTier::Unicode, PerState::OneShape),
    ] {
        let mut still = UiState::with_design(Design::new(
            agentlemancer_ui::theme::load::built_in(),
            glyphs,
        ));
        still.note_needs_you(&scene.derived, Timestamp::new(0));
        still.set_clock(Timestamp::new(5_000));
        assert!(
            !still.animating(&hidden, &scene.derived),
            "no header, nothing sweeping, a glyph that does not turn: still ({glyphs:?})"
        );
    }

    scene.card_mut(&busy()).state = CardState::Waiting;
    ui.note_needs_you(&scene.derived, Timestamp::new(5_000));
    let hidden = rows_with(&scene.view(), Sections::Hidden);
    assert!(
        ui.animating(&hidden, &scene.derived),
        "a row sweeps under its worktree"
    );
    ui.set_clock(Timestamp::new(8_000));
    assert!(
        !ui.animating(&hidden, &scene.derived),
        "and stops after three seconds"
    );

    assert_eq!(
        handle_key(key(KeyCode::Char('?')), &mut ui, &scene.view()),
        KeyOutcome::Handled
    );
    assert!(
        !ui.animating(&shown, &scene.derived),
        "an overlay covers the list"
    );
    ui.close_overlay();
    ui.set_animation(agentlemancer_ui::Animation::Off);
    assert!(!ui.animating(&shown, &scene.derived));
}

#[test]
fn a_busy_agents_glyph_turns_on_both_its_rows_with_the_clock_and_rests_with_animation_off() {
    // The operator's ask (2026-10-24): the Working glyph turns, one frame per 200 ms, on the
    // attention row and the agent row alike; with `[list] animation` off it is the still `◐`.
    let scene = estate();
    let glyph_cells = |ui: &UiState| -> Vec<String> {
        list_lines(&frame(92, &scene.view(), ui), 92)
            .into_iter()
            .filter(|line| line.contains("refactor the parser"))
            .map(|line| {
                line.chars()
                    .find(|c| "◐◓◑◒".contains(*c))
                    .map_or_else(String::new, String::from)
            })
            .collect()
    };
    let mut ui = UiState::new();
    let mut seen = Vec::new();
    for millis in [0, 200, 400, 600, 800] {
        ui.set_clock(Timestamp::new(millis));
        let cells = glyph_cells(&ui);
        assert_eq!(
            cells.len(),
            2,
            "an attention row and an agent row: {cells:?}"
        );
        assert_eq!(cells[0], cells[1], "both rows turn together at {millis}");
        seen.push(cells[0].clone());
    }
    assert_eq!(seen, ["◐", "◓", "◑", "◒", "◐"]);
    ui.set_animation(agentlemancer_ui::Animation::Off);
    ui.set_clock(Timestamp::new(200));
    assert_eq!(glyph_cells(&ui), ["◐", "◐"]);
}
