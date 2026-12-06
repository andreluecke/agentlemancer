//! Arc 16 slice 2 acceptance, Arc 17 slice 1's S and M (`ADR-0035`) and Arc 18 slice 2's revealed
//! pane (`ADR-0037` "No L"): the cockpit layout.
//!
//! Every fixture is built by hand and driven through the crate's public seam: `draw` on a
//! `TestBackend`, `render::frame_layout`, `render::detail_lines`, `handle_key` and
//! `handle_mouse`. Each test varies only the variable it claims (R36): the 79/80, 92/93, 104/105
//! and 124/125 cuts change only the width, the overflow tests only the frame height.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Contested, Crypt, CryptId,
    CryptKind, HarnessKind, InertText, ListingProvenance, ListingState, PaneId, Place, SessionId,
    StateReason, TabId, TickId, TrackingState, TrackingStateParts, VerifiedPane, WindowId,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::ports::PaneObservation;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::{
    COCKPIT_WIDTH, FrameLayout, FullFactsRoute, LIST_CAP, Layout, PANE_FACTS_INNER, PANE_MIN, Pane,
    PaneForm, detail_lines, footer_lines, frame_layout, info_lines, pane_width, planned_fact_rows,
    project_info_lines,
};
use agentlemancer_ui::{
    ActionOutcome, CatalogView, CockpitFacts, Design, GlyphTier, Glyphs, InfoSubject, KeyCode,
    KeyEvent, KeyModifiers, KeyOutcome, MouseButton, MouseEvent, MouseEventKind, Notices, Overlay,
    PerState, Row, Section, Selection, StateSince, Structure, UiState, UiView, draw, handle_key,
    handle_mouse,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;
use ratatui::style::{Color, Style};
use ratatui::text::Span;

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

const REPO: &str = "/w/tombyard";
const FEAT: &str = "/w/tombyard-feat";
const TOPO: &str = "/w/topo";

/// A frame whose detail pane's text is 78 cells wide, as Arc 16's 120-column cockpit's was: the
/// list takes its cap, 92 columns, then the blank separator and the pane's box (Arc 17 slices 1
/// and 6; Arc 18 slice 2 — was 161, with an 80-column list).
const WIDE: u16 = 173;

/// The column the detail text starts at beside the capped list, 92: the separator at 92, the
/// box's left border at 93 (Arc 17, Arc 18 — was 82 beside an 80-column list).
const DETAIL_X: u16 = 94;

/// The cells of [`WIDE`]'s detail text: inside the box's two borders.
const DETAIL_WIDTH: u16 = WIDE - DETAIL_X - 1;

/// One labelled line of the curated detail (the facts form) as drawn: the two-cell indent, the
/// label in its twelve-cell column, the value (the toy's `kv`). A label
/// that fills the column (`waiting time`, 12) is followed by one blank, never run into its value.
fn kv(label: &str, value: &str) -> String {
    let blank = if label.chars().count() >= 12 { " " } else { "" };
    format!("  {label:<12}{blank}{value}")
}

/// The detail pane's `ledger` block while the lane has published nothing for the Card: a blank
/// line, the head, and every fact reading `? (pending)` (`ADR-0051`; the plain
/// facts the slice adds to the pane, in both themes).
fn pending_ledger() -> Vec<String> {
    let mut lines = vec![String::new(), "ledger".to_owned()];
    for label in [
        "turns",
        "context",
        "cost",
        "tool calls",
        "input",
        "output",
        "cached",
        "model",
        "turn time",
        "model time",
        "tool time",
        "waiting time",
    ] {
        lines.push(kv(label, "? (pending)"));
    }
    lines
}

/// A detail-pane action label as the vocabulary the tests' `UiState` speaks spells it (the test
/// subject is the zone's behaviour; its word comes from the lexicon, never a literal).
fn zone(phrase: Phrase) -> &'static str {
    phrase.display(UiState::new().words())
}

/// An agent's `state` line in the detail pane: its glyph and state word, no reason beside it.
fn state_line(state: CardState) -> String {
    let glyphs = UiState::new().design().glyphs();
    let word = match state {
        CardState::Busy => "Busy",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Unknown => "Unknown",
        CardState::Done => "Done",
        CardState::Dead => "Dead",
    };
    kv("state", &format!("{} {word}", glyphs.state(state)))
}

/// The title on the detail pane's top border in a [`WIDE`] frame: the border's run of `─` and
/// the blanks around the title trimmed.
fn pane_title(buffer: &Buffer) -> String {
    text(buffer, DETAIL_X, 0, DETAIL_WIDTH)
        .trim_end_matches('─')
        .trim()
        .to_owned()
}

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(session: &str, state: CardState, title: &str, folder: &str) -> Card {
    Card {
        id: id(session),
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn verified(pane: u64) -> VerifiedPane {
    VerifiedPane::for_test(PaneId::new(pane), TickId::new(1))
}

fn place(pane: u64, cwd: &str) -> Place {
    Place {
        pane: verified(pane),
        window: WindowId::new(1),
        tab: TabId::new(2),
        parked: false,
        tab_title: Some(InertText::from_untrusted("build")),
        cwd: PathBuf::from(cwd),
        card: None,
    }
}

fn chamber(path: &str, main: bool, cards: &[&str]) -> Chamber {
    let title = PathBuf::from(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Chamber {
        id: ChamberId::new(PathBuf::from(path)),
        short: if main {
            "main".to_owned()
        } else {
            title.clone()
        },
        title,
        branch: None,
        main,
        tree: agentlemancer_core::domain::TreeKind::Working,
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
        cards: cards.iter().map(|session| id(session)).collect(),
        places: Vec::new(),
    }
}

fn repository(path: &str, title: &str, chambers: Vec<Chamber>) -> Crypt {
    let cards = chambers
        .iter()
        .flat_map(|chamber| chamber.cards.iter().cloned())
        .collect();
    Crypt {
        id: CryptId::new(PathBuf::from(path)),
        title: title.to_owned(),
        kind: CryptKind::Repository {
            base: GitAnswer::NotAsked,
            listing: ListingState::NotAsked,
        },
        hidden: false,
        chambers,
        cards,
    }
}

fn estate_cards() -> Vec<Card> {
    let mut busy = card("busy-1", CardState::Busy, "build the lanes", REPO);
    busy.pane = Some(verified(7));
    vec![
        busy,
        card("wait-a", CardState::Waiting, "fix the parser", FEAT),
        card("dead-c", CardState::Dead, "an old run", FEAT),
    ]
}

/// One repository with its main checkout (a Busy agent on pane 7) and a linked worktree (a
/// Waiting and a Dead agent, one place), and a second repository with an empty worktree row.
fn estate() -> Derived {
    let mut feat = chamber(FEAT, false, &["wait-a", "dead-c"]);
    feat.places = vec![place(12, FEAT)];
    Derived {
        tick: TickId::new(1),
        crypts: vec![
            repository(
                REPO,
                "tombyard",
                vec![chamber(REPO, true, &["busy-1"]), feat],
            ),
            repository(TOPO, "topo", vec![chamber(TOPO, true, &[])]),
        ],
        cards: estate_cards(),
        hidden_crypts: Vec::new(),
    }
}

fn observation(pane: u64) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(pane),
        tab: TabId::new(2),
        window: WindowId::new(1),
        workspace: "default".to_owned(),
        cwd: Some(PathBuf::from(REPO)),
        tty: None,
        tab_title: None,
        is_active: false,
        is_zoomed: false,
        pane_title: None,
    }
}

/// One frame's inputs, owned so a `UiView` can borrow them.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    panes: Vec<PaneObservation>,
    since: StateSince,
    now: Option<ElapsedMillis>,
}

impl Scene {
    fn new(derived: Derived) -> Self {
        let mut since = StateSince::default();
        since.observe(&derived.cards, at(2_000));
        Self {
            derived,
            tracking: TrackingState::default(),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            panes: vec![observation(7)],
            since,
            now: Some(at(6_000)),
        }
    }

    fn view(&self) -> UiView<'_> {
        UiView {
            derived: &self.derived,
            tracking: &self.tracking,
            catalog: &self.catalog,
            notices: &self.notices,
            panes: &self.panes,
            own_pane: None,
            occupants: &[],
            since: &self.since,
            now: self.now,
            cockpit: &CockpitFacts::EMPTY,
        }
    }
}

fn selected(selection: Selection, width: u16, height: u16) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(width, height);
    ui.select(selection);
    ui
}

fn draw_buffer(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Buffer {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    terminal.backend().buffer().clone()
}

/// The text of `width` cells of row `y` from column `x`, trailing blanks trimmed.
fn text(buffer: &Buffer, x: u16, y: u16, width: u16) -> String {
    let line: String = (x..x + width)
        .map(|column| buffer.cell((column, y)).map_or(" ", Cell::symbol))
        .collect();
    line.trim_end().to_owned()
}

fn lines(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    (0..area.height)
        .map(|y| text(buffer, 0, y, area.width))
        .collect()
}

fn layout(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> FrameLayout {
    frame_layout(view, ui, Rect::new(0, 0, width, height))
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn crypt_id(path: &str) -> CryptId {
    CryptId::new(PathBuf::from(path))
}

fn chamber_id(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

/// The Waiting agent `wait-a`'s attention row in Needs you (Arc 17, R6) — since Arc 18
/// (`ADR-0037` C1) a copy of its agent row under its worktree.
fn waiting_row() -> Selection {
    Selection::Attention(id("wait-a"), Section::NeedsYou)
}

/// The Busy agent `busy-1`'s attention row in Working — a copy of its agent row (`ADR-0037` C1).
fn busy_row() -> Selection {
    Selection::Attention(id("busy-1"), Section::Working)
}

/// Every fact of `subject`, as the `i`/`I` overlay spells it ([`detail_lines`]).
fn texts(view: &UiView<'_>, ui: &UiState, subject: &InfoSubject) -> Vec<String> {
    detail_lines(view, ui, subject)
        .iter()
        .map(|line| line.text().to_owned())
        .collect()
}

/// The lines the detail pane lays out for `selection` at `width` × `height`.
fn pane_texts(scene: &Scene, selection: Selection, width: u16, height: u16) -> Vec<String> {
    let view = scene.view();
    let ui = selected(selection, width, height);
    layout(&view, &ui, width, height)
        .detail
        .map(|detail| {
            detail
                .fact_lines
                .iter()
                .map(|line| line.text().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The labels the detail pane draws, in order.
fn labels(frame: &FrameLayout) -> Vec<String> {
    frame
        .detail
        .as_ref()
        .map(|detail| {
            detail
                .action_zones
                .iter()
                .map(|zone| zone.label.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// Draws the detail pane for `selection` at `width` × `height` and checks every line the layout
/// holds is drawn on its row, clipped only at the pane's edge, with nothing counted as not shown;
/// returns the lines.
fn assert_pane_drawn(scene: &Scene, selection: Selection, width: u16, height: u16) -> Vec<String> {
    let view = scene.view();
    let ui = selected(selection, width, height);
    let frame = layout(&view, &ui, width, height);
    let Some(detail) = &frame.detail else {
        panic!("{width}×{height} draws a detail pane");
    };
    assert_eq!(detail.overflow, None, "a tall pane draws every line");
    let drawn: Vec<String> = detail
        .fact_lines
        .iter()
        .map(|line| line.text().to_owned())
        .collect();
    let buffer = draw_buffer(width, height, &view, &ui);
    for (offset, line) in drawn.iter().enumerate() {
        let y = detail.facts.y + u16::try_from(offset).unwrap_or(u16::MAX);
        assert_eq!(
            text(&buffer, detail.facts.x, y, detail.facts.width),
            agentlemancer_ui::render::truncate(line, detail.facts.width).trim_end(),
            "pane row {offset}"
        );
    }
    drawn
}

/// Asserts the info overlay opened with `with` on `selection` shows every fact of `subject`.
fn assert_overlay_shows_every_fact(scene: &Scene, selection: Selection, with: char) {
    let view = scene.view();
    let (overlay, shown) = overlay_lines(scene, selection, with);
    let Overlay::Info { subject, .. } = &overlay else {
        panic!("{with} opens the info overlay: {overlay:?}");
    };
    for fact in texts(&view, &UiState::new(), subject) {
        assert!(
            shown.contains(&fact),
            "the {with} overlay shows {fact:?}:\n{}",
            shown.join("\n")
        );
    }
}

/// Opens the info overlay with `key` on `selection` and returns its rendered lines at 120 × 60.
fn overlay_lines(scene: &Scene, selection: Selection, with: char) -> (Overlay, Vec<String>) {
    let view = scene.view();
    let mut ui = selected(selection, 120, 60);
    assert_eq!(handle_key(key(with), &mut ui, &view), KeyOutcome::Handled);
    let overlay = ui.overlay().clone();
    (overlay, lines(&draw_buffer(120, 60, &view, &ui)))
}

// ---------------------------------------------------------------------------------------------
// The band, the list's cap and the revealed pane
// ---------------------------------------------------------------------------------------------

/// The column the pane's box starts at: right of the capped list and its blank separator.
const PANE_X: u16 = 93;

#[test]
fn the_list_grows_to_92_and_the_pane_is_revealed_short_from_105_and_whole_from_125() {
    // REWRITTEN (Arc 18 slice 2, ADR-0037 "No L"; was `the_layout_is_s_below_80_m_to_119_and_l_
    // from_120`): L is gone. Its surviving claims are kept at the new cuts — S below 80 and M
    // from 80, only the width changing; the pane right of one blank separator column, inside its
    // box; the aligned `state` line drawn only where the curated detail is — and the form
    // table is asserted at 79, 80, 92, 93, 104, 105, 124, 125 and 187.
    let scene = Scene::new(estate());
    let view = scene.view();
    let height = 30;
    let content = height - 1;
    assert_eq!(
        (COCKPIT_WIDTH, LIST_CAP, PANE_MIN, PANE_FACTS_INNER),
        (80, 92, 12, 30)
    );
    let waiting = state_line(CardState::Waiting);
    for (width, list, pane) in [
        (79, 79, None),
        (80, 80, None),
        (92, 92, None),
        (93, 92, None),
        (104, 92, None),
        (105, 92, Some((12, PaneForm::Short))),
        (124, 92, Some((31, PaneForm::Short))),
        (125, 92, Some((32, PaneForm::Facts))),
        (187, 92, Some((94, PaneForm::Facts))),
    ] {
        let ui = selected(waiting_row(), width, height);
        let frame = layout(&view, &ui, width, height);
        let list_rect = Rect::new(0, 0, list, content);
        let pane_at = |pane_width| Rect::new(PANE_X, 0, pane_width, content);
        let expected = if width < COCKPIT_WIDTH {
            Layout::S { list: list_rect }
        } else {
            Layout::M {
                list: list_rect,
                pane: pane.map(|(pane_width, form)| Pane {
                    area: pane_at(pane_width),
                    form,
                }),
            }
        };
        assert_eq!(frame.layout, expected, "{width} columns");
        assert_eq!(
            pane_width(width),
            pane.map(|(pane_width, _)| pane_width),
            "{width} columns: the one rule the first selection reads too"
        );
        assert_eq!(frame.list.area, list_rect, "{width}: the list's rectangle");
        assert_eq!(
            frame
                .detail
                .as_ref()
                .map(|detail| (detail.area, detail.form)),
            pane.map(|(pane_width, form)| (pane_at(pane_width), form)),
            "{width}: the pane's rectangle and form"
        );
        assert_eq!(frame.footer.width, width, "the footer spans the frame");

        let buffer = draw_buffer(width, height, &view, &ui);
        let right_of_list: Vec<String> = (0..content)
            .map(|y| text(&buffer, list, y, width - list))
            .collect();
        let Some((pane_width, form)) = pane else {
            assert!(
                right_of_list.iter().all(String::is_empty),
                "{width}: nothing is drawn right of the list:\n{}",
                right_of_list.join("\n")
            );
            continue;
        };
        assert!(
            (0..content).all(|y| text(&buffer, LIST_CAP, y, 1).is_empty()),
            "{width}: the separator column stays blank"
        );
        let right = PANE_X + pane_width - 1;
        for x in [PANE_X, right] {
            let border: Vec<String> = (0..content).map(|y| text(&buffer, x, y, 1)).collect();
            assert_eq!(
                border[0],
                if x == PANE_X { "╭" } else { "╮" },
                "{width}: the box's corner"
            );
            assert!(
                border[1..usize::from(content) - 1]
                    .iter()
                    .all(|cell| cell == "│")
            );
            assert_eq!(
                border[usize::from(content) - 1],
                if x == PANE_X { "╰" } else { "╯" }
            );
        }
        let inside: Vec<String> = (0..content)
            .map(|y| text(&buffer, PANE_X + 1, y, pane_width - 2))
            .collect();
        assert_eq!(
            inside.contains(&waiting),
            form == PaneForm::Facts,
            "{width}: only the facts form draws the aligned state line:\n{}",
            inside.join("\n")
        );
    }
}

#[test]
fn the_pane_takes_every_column_right_of_the_capped_list_and_its_blank() {
    // REWRITTEN (Arc 18 slice 2, ADR-0037 "No L"; was `ls_list_takes_45_percent_of_the_width_at_
    // least_80_and_leaves_the_detail_pane_at_least_40`): the 45 % share is gone — the list stops
    // at its cap and the pane takes the rest. The surviving claims are kept: one blank column,
    // then the pane to the frame's edge; the box's title on its top border between its corners;
    // the text inside the border; the footer across the frame — in both forms.
    let scene = Scene::new(estate());
    let view = scene.view();
    for width in [105, 124, 125, 150, 187, 200, 300] {
        let ui = selected(Selection::Crypt(crypt_id(REPO)), width, 50);
        let frame = layout(&view, &ui, width, 50);
        let Some(detail) = &frame.detail else {
            panic!("{width} columns draw the pane");
        };
        assert_eq!(
            frame.layout.list(),
            Rect::new(0, 0, LIST_CAP, frame.content.height)
        );
        assert_eq!(
            detail.area,
            Rect::new(PANE_X, 0, width - PANE_X, frame.content.height),
            "one blank column, then the detail pane to the frame's edge"
        );
        assert!(detail.boxed);
        assert_eq!(
            (detail.heading.x, detail.heading.y, detail.heading.width),
            (PANE_X + 1, 0, width - PANE_X - 2),
            "the title on the top border, between its corners"
        );
        assert_eq!(
            (detail.facts.x, detail.facts.y, detail.facts.width),
            (PANE_X + 1, 1, width - PANE_X - 2),
            "the text inside the border"
        );
        assert_eq!(frame.footer.width, width, "the footer spans the frame");
    }
}

#[test]
fn every_width_lists_the_same_rows_and_the_list_spans_the_frame_up_to_its_cap() {
    // REWRITTEN (Arc 18 slice 2; was `s_m_and_l_list_the_same_rows_and_m_draws_them_across_the_
    // whole_width`): L's list share is gone; the list spans the frame up to 92 columns, and the
    // same rows are on screen whether or not the pane is drawn beside it.
    let scene = Scene::new(estate());
    let view = scene.view();
    let height = 30;
    for selection in [
        Selection::Card(id("wait-a")),
        Selection::Attention(id("wait-a"), agentlemancer_ui::Section::NeedsYou),
        Selection::Chamber(chamber_id(FEAT)),
        Selection::Crypt(crypt_id(REPO)),
    ] {
        let sidebar = layout(&view, &selected(selection.clone(), 40, height), 40, height);
        for width in [92, 93, 104, 105, 124, 125, 187] {
            let ui = selected(selection.clone(), width, height);
            let wide = layout(&view, &ui, width, height);
            assert_eq!(
                wide.list_rows, sidebar.list_rows,
                "{selection:?} at {width}: the same rows are on screen"
            );
            assert_eq!(
                wide.list.area.width,
                width.min(LIST_CAP),
                "{selection:?} at {width}: the list spans the frame up to its cap"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The short form (ADR-0037 "No L")
// ---------------------------------------------------------------------------------------------

/// The estate with every fact the short form shows: the Waiting agent's title carries a hostile
/// byte and its Lineage fold is open on the Dead agent; its worktree is on a named branch, local
/// only, with uncommitted changes.
fn short_scene() -> Scene {
    let mut derived = estate();
    for card in &mut derived.cards {
        if card.id == id("wait-a") {
            "fix the parser\u{1b}[2J now".clone_into(&mut card.title);
            card.lineage = CardLineage {
                superseded: false,
                folded: vec![id("dead-c")],
            };
        }
    }
    let feat = &mut derived.crypts[0].chambers[1];
    feat.branch = Some(agentlemancer_core::git_facts::BranchName::new(
        "feat/parser".to_owned(),
    ));
    feat.location = GitAnswer::known(
        agentlemancer_core::domain::Location::LocalOnly { tracks: None },
        at(1_000),
    );
    feat.facts.changed = GitAnswer::known(2, at(1_000));
    let mut scene = Scene::new(derived);
    scene.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: [id("wait-a")].into_iter().collect(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    scene
}

/// A `UiState` in `tier` whose frame is `width` × 30, with `selection` made.
fn short_ui(tier: GlyphTier, selection: Option<Selection>, width: u16) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    ));
    ui.set_frame_size(width, 30);
    if let Some(selection) = selection {
        ui.select(selection);
    }
    ui
}

/// The short form `ui` draws at `width` × 30: the title read off the box's top border and the
/// lines inside it. Checks on the way that it is the short form, offers no action, no preview and
/// no no-room line, that every line it lays out is drawn on its row within the box's inner width,
/// that nothing else is drawn inside the box, and that no escape byte reached the screen.
fn short_form(scene: &Scene, ui: &UiState, width: u16) -> (String, Vec<String>) {
    let view = scene.view();
    let frame = layout(&view, ui, width, 30);
    let Some(detail) = frame.detail else {
        panic!("{width} columns draw the pane");
    };
    assert_eq!(detail.form, PaneForm::Short, "{width}: the short form");
    assert_eq!(detail.action_zones, [], "{width}: no actions");
    assert_eq!(
        detail.preview, None,
        "{width}: no preview, so nothing is read"
    );
    assert_eq!(
        detail.no_room, None,
        "{width}: no preview to have no room for"
    );
    assert_eq!(
        detail.overflow, None,
        "{width}: a tall pane shows every fact"
    );
    let inner = width - PANE_X - 2;
    let buffer = draw_buffer(width, 30, &view, ui);
    assert!(
        buffer
            .content()
            .iter()
            .all(|cell| !cell.symbol().contains('\u{1b}')),
        "{width}: no escape byte is drawn"
    );
    let border = text(&buffer, PANE_X + 1, 0, inner)
        .trim_end_matches(['─', '-'])
        .trim()
        .to_owned();
    let laid: Vec<String> = detail
        .fact_lines
        .iter()
        .map(|line| line.text().to_owned())
        .collect();
    let drawn: Vec<String> = (1..28)
        .map(|y| text(&buffer, PANE_X + 1, y, inner))
        .collect();
    for (at, line) in laid.iter().enumerate() {
        assert!(
            agentlemancer_ui::render::display_cells(line) <= inner,
            "{width}: {line:?} fits the box's {inner} inner cells, wrapped"
        );
        assert_eq!(&drawn[at], line, "{width}: line {at} is drawn on its row");
    }
    assert!(
        drawn[laid.len()..].iter().all(String::is_empty),
        "{width}: nothing else is drawn inside the box:\n{}",
        drawn.join("\n")
    );
    (border, laid)
}

/// Asserts the short form draws `facts` — whole, one per line at 124 columns, where each fits;
/// at 105, wrapped into ten-cell lines holding exactly the same characters in order — and no
/// labelled line, section head or indent of the facts form.
fn assert_short_facts(
    scene: &Scene,
    tier: GlyphTier,
    selection: &Selection,
    title: &str,
    facts: &[String],
) {
    for width in [105, 124] {
        let ui = short_ui(tier, Some(selection.clone()), width);
        let (border, lines) = short_form(scene, &ui, width);
        let context = format!("{selection:?} in {tier:?} at {width}");
        let cut: String = title
            .chars()
            .take(usize::from(width - PANE_X - 5))
            .collect();
        assert!(
            border.starts_with(cut.trim_end()),
            "{context}: the title {title:?} in the border, cut only at its edge: {border:?}"
        );
        if width == 124 {
            assert_eq!(lines, facts, "{context}: one fact per line");
        } else {
            let squeezed = |lines: &[String]| -> String {
                lines.concat().chars().filter(|ch| *ch != ' ').collect()
            };
            assert_eq!(
                squeezed(&lines),
                squeezed(facts),
                "{context}: the same facts, wrapped: {lines:#?}"
            );
            assert!(
                lines.len() > facts.len(),
                "{context}: ten cells wrap them: {lines:#?}"
            );
        }
        for line in &lines {
            assert!(
                !line.starts_with(' '),
                "{context}: no indent or label column: {line:?}"
            );
            for label in [
                "status",
                "state",
                "since",
                "harness",
                "worktree ",
                "branch",
                "cells",
                "changes",
                "agents",
                "places",
                "project",
                "path",
                "attention",
            ] {
                assert!(
                    !line.starts_with(label),
                    "{context}: no label or section head: {line:?}"
                );
            }
        }
    }
}

#[test]
fn the_short_form_of_an_agent_is_its_state_and_age_reason_worktree_and_harness() {
    let scene = short_scene();
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let title = InertText::from_untrusted("fix the parser\u{1b}[2J now")
            .as_str()
            .to_owned();
        assert!(
            !title.contains('\u{1b}'),
            "test setup: the title is minted inert"
        );
        assert_short_facts(
            &scene,
            tier,
            &waiting_row(),
            &title,
            &[
                format!("{} Waiting 4s", glyphs.state(CardState::Waiting)),
                "Waiting".to_owned(),
                format!(
                    "{} tombyard-feat",
                    glyphs.structure(Structure::ChamberLinked)
                ),
                HarnessKind::ClaudeCode.display_name().to_owned(),
            ],
        );
        // The Busy agent in the project's own folder: its worktree is `⌂ main`, as its row says.
        assert_short_facts(
            &scene,
            tier,
            &busy_row(),
            "build the lanes",
            &[
                format!("{} Busy 4s", glyphs.state(CardState::Busy)),
                "Busy".to_owned(),
                format!("{} main", glyphs.structure(Structure::ChamberMain)),
                HarnessKind::ClaudeCode.display_name().to_owned(),
            ],
        );
    }
}

#[test]
fn the_short_form_of_a_folded_ancestor_is_an_agents() {
    let scene = short_scene();
    let view = scene.view();
    assert!(
        agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default())
            .iter()
            .any(|row| matches!(row, Row::FoldedCard { card, .. } if *card == id("dead-c"))),
        "test setup: the Dead agent is drawn as a folded ancestor"
    );
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        assert_short_facts(
            &scene,
            tier,
            &Selection::Card(id("dead-c")),
            "an old run",
            &[
                format!("{} Dead 4s", glyphs.state(CardState::Dead)),
                "Dead".to_owned(),
                format!(
                    "{} tombyard-feat",
                    glyphs.structure(Structure::ChamberLinked)
                ),
                HarnessKind::ClaudeCode.display_name().to_owned(),
            ],
        );
    }
}

#[test]
fn the_short_form_of_a_worktree_is_its_cells_their_words_its_branch_and_every_agents_glyph() {
    let scene = short_scene();
    let view = scene.view();
    let crypt = &scene.derived.crypts[0];
    let feat = &crypt.chambers[1];
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let empty = glyphs.structure(Structure::CellEmpty);
        let parts = agentlemancer_ui::cells_word_parts(&view, glyphs, crypt, feat);
        assert_eq!(
            parts.len(),
            2,
            "test setup: git's stage and why there is no PR, two parts: {parts:?}"
        );
        assert!(
            parts[0].starts_with("local only") && parts[0].ends_with("not pushed"),
            "{tier:?}: a part keeps its own dash, even where it reads like the separator: {parts:?}"
        );
        let mut facts = vec![format!(
            "{empty} {empty} {empty} {}",
            glyphs.structure(Structure::Dirty)
        )];
        facts.extend(parts);
        facts.push("feat/parser".to_owned());
        facts.push(format!(
            "{} {}",
            glyphs.state(CardState::Waiting),
            glyphs.state(CardState::Dead)
        ));
        assert_short_facts(
            &scene,
            tier,
            &Selection::Chamber(chamber_id(FEAT)),
            &format!(
                "{} tombyard-feat",
                glyphs.structure(Structure::ChamberLinked)
            ),
            &facts,
        );
        // The project's own folder is titled by the project: `⌂ <project>`.
        let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(REPO))), 124);
        let (border, _) = short_form(&scene, &ui, 124);
        assert_eq!(
            border,
            format!("{} tombyard", glyphs.structure(Structure::ChamberMain)),
            "{tier:?}"
        );
    }
}

#[test]
fn the_short_form_of_a_project_is_its_counts_and_its_worktree_count() {
    let scene = short_scene();
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        assert_short_facts(
            &scene,
            tier,
            &Selection::Crypt(crypt_id(REPO)),
            "tombyard",
            &[
                format!(
                    "{}1 {}1",
                    glyphs.state(CardState::Waiting),
                    glyphs.state(CardState::Busy)
                ),
                "2 worktrees".to_owned(),
            ],
        );
        // No attention, one worktree: the counts line goes, the count is singular.
        for width in [105, 124] {
            let ui = short_ui(tier, Some(Selection::Crypt(crypt_id(TOPO))), width);
            let (border, lines) = short_form(&scene, &ui, width);
            assert_eq!(border, "topo", "{tier:?} at {width}");
            assert_eq!(lines, ["1 worktree"], "{tier:?} at {width}");
        }
    }
}

#[test]
fn the_short_form_with_nothing_selected_is_the_box_alone() {
    let scene = short_scene();
    for tier in TIERS {
        for width in [105, 124] {
            let ui = short_ui(tier, None, width);
            let (border, lines) = short_form(&scene, &ui, width);
            assert_eq!(border, "", "{tier:?} at {width}: no title");
            assert_eq!(lines, Vec::<String>::new(), "{tier:?} at {width}: no lines");
            let view = scene.view();
            let buffer = draw_buffer(width, 30, &view, &ui);
            assert_eq!(
                text(&buffer, PANE_X, 0, 1),
                match tier {
                    GlyphTier::Unicode | GlyphTier::NerdFont => "╭",
                    GlyphTier::Ascii => "+",
                },
                "{tier:?} at {width}: the box is drawn"
            );
        }
    }
}

// The short form's audit (slice 2 review): each test below kills a one-line mutation of
// `detail_short`, `short_title`, `short_facts`, `worktree_short_facts` or `wrap_fact` that no
// other test caught. Every line is written out at both widths — 105 columns (a ten-cell box) and
// 124 (29 cells) — and read off the drawn buffer by `short_form`.

/// Asserts the short form of `selection` in `tier` draws exactly `at_105` at 105 columns and
/// `at_124` at 124, under `title` (cut on the border like any title), with the facts' rows exactly
/// those lines — no row kept for an overflow line that is not there.
fn assert_short_rows(
    scene: &Scene,
    tier: GlyphTier,
    selection: &Selection,
    title: &str,
    (at_105, at_124): (&[String], &[String]),
) {
    for (width, expected) in [(105, at_105), (124, at_124)] {
        let context = format!("{selection:?} in {tier:?} at {width}");
        let ui = short_ui(tier, Some(selection.clone()), width);
        let (border, lines) = short_form(scene, &ui, width);
        assert_eq!(lines, expected, "{context}: every line, as drawn");
        let cut: String = title
            .chars()
            .take(usize::from(width - PANE_X - 5))
            .collect();
        assert!(
            border.starts_with(cut.trim_end()),
            "{context}: the title {title:?} in the border: {border:?}"
        );
        let view = scene.view();
        let facts = layout(&view, &ui, width, 30)
            .detail
            .map(|detail| usize::from(detail.facts.height));
        assert_eq!(
            facts,
            Some(expected.len()),
            "{context}: the facts take their lines' rows and no more"
        );
    }
}

#[test]
fn the_short_form_of_an_agent_no_worktree_lists_has_no_worktree_line() {
    // An agent the project lists under none of its worktrees (`rows` draws it under the header):
    // there is no worktree to name, so its state and age, its reason and its harness. At 105 the
    // ten-cell box breaks `claude-code`, the first word of its fact, with no blank line above.
    let mut scene = short_scene();
    scene
        .derived
        .cards
        .push(card("loose-1", CardState::Idle, "a loose run", REPO));
    scene.derived.crypts[0].cards.push(id("loose-1"));
    scene.since.observe(&scene.derived.cards, at(2_000));
    let view = scene.view();
    assert!(
        agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default())
            .iter()
            .any(|row| matches!(row, Row::Card { card } if *card == id("loose-1"))),
        "test setup: the agent has a row of its own"
    );
    for tier in TIERS {
        let idle = Glyphs::new(tier, PerState::Distinct).state(CardState::Idle);
        let state = format!("{idle} Idle 4s");
        assert_short_rows(
            &scene,
            tier,
            &Selection::Card(id("loose-1")),
            "a loose run",
            (
                &[
                    state.clone(),
                    "Idle".to_owned(),
                    "claude-cod".to_owned(),
                    "e".to_owned(),
                ],
                &[state, "Idle".to_owned(), "claude-code".to_owned()],
            ),
        );
    }
}

#[test]
fn an_agent_this_tick_does_not_hold_has_no_short_facts_and_no_glyph_in_its_worktrees() {
    // A session `FEAT` lists with no `Card` this tick draws an honest placeholder row (`rows`):
    // selected, the short form names an agent and states nothing it does not know; and the
    // worktree's census, every agent's glyph, has no glyph for it — it has no state to draw.
    let mut scene = short_scene();
    scene.derived.crypts[0].chambers[1]
        .cards
        .push(id("ghost-1"));
    scene.derived.crypts[0].cards.push(id("ghost-1"));
    let view = scene.view();
    assert!(
        agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default())
            .iter()
            .any(|row| matches!(row, Row::Card { card } if *card == id("ghost-1"))),
        "test setup: the placeholder row is drawn"
    );
    let without = short_scene();
    for tier in TIERS {
        assert_short_rows(
            &scene,
            tier,
            &Selection::Card(id("ghost-1")),
            "agent",
            (&[], &[]),
        );
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let census = format!(
            "{} {}",
            glyphs.state(CardState::Waiting),
            glyphs.state(CardState::Dead)
        );
        for width in [105, 124] {
            let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(FEAT))), width);
            let (_, lines) = short_form(&scene, &ui, width);
            assert_eq!(
                lines.last(),
                Some(&census),
                "{tier:?} at {width}: the Waiting and the Dead agent's glyphs alone: {lines:#?}"
            );
            assert_eq!(
                lines,
                short_form(&without, &ui, width).1,
                "{tier:?} at {width}: no line is added for it"
            );
        }
    }
}

#[test]
fn the_short_form_of_a_plain_folder_is_titled_by_its_project_and_says_why_it_has_no_cells() {
    // A plain folder's one row (`reconcile`'s plain row: not `main`, listed as a plain folder) is
    // the project's own folder: titled `⌂ <project>`, never by its folder name; no cells and no
    // `✎` (its git facts do not apply), so no marks line; why it has no cells, wrapped; no branch;
    // its agent's glyph.
    const NOTES: &str = "/w/notes";
    let mut scene = short_scene();
    let mut notes = chamber(NOTES, false, &["note-1"]);
    notes.listing = ListingProvenance::PlainFolder;
    notes.facts = ChamberFacts::inapplicable(Inapplicable::PlainFolder);
    notes.location = GitAnswer::NotApplicable(Inapplicable::PlainFolder);
    assert_eq!(notes.short, "notes", "test setup: the folder's own name");
    scene.derived.crypts.push(Crypt {
        id: crypt_id(NOTES),
        title: "my notes".to_owned(),
        kind: CryptKind::Folder,
        hidden: false,
        chambers: vec![notes],
        cards: vec![id("note-1")],
    });
    scene
        .derived
        .cards
        .push(card("note-1", CardState::Idle, "take notes", NOTES));
    scene.since.observe(&scene.derived.cards, at(2_000));
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let idle = glyphs.state(CardState::Idle).to_owned();
        assert_short_rows(
            &scene,
            tier,
            &Selection::Chamber(chamber_id(NOTES)),
            &format!("{} my notes", glyphs.structure(Structure::ChamberMain)),
            (
                &[
                    "no git".to_owned(),
                    "facts".to_owned(),
                    "(plain".to_owned(),
                    "folder):".to_owned(),
                    "no cells".to_owned(),
                    idle.clone(),
                ],
                &[
                    "no git facts (plain folder):".to_owned(),
                    "no cells".to_owned(),
                    idle,
                ],
            ),
        );
        let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(NOTES))), 124);
        assert_eq!(
            short_form(&scene, &ui, 124).0,
            format!("{} my notes", glyphs.structure(Structure::ChamberMain)),
            "{tier:?}: the whole title at 124"
        );
    }
}

#[test]
fn the_short_form_of_a_detached_worktree_has_its_mark_alone_and_no_branch_line() {
    // `FEAT` on a detached `HEAD` with uncommitted changes: no cells, so `✎` stands alone on its
    // line with no blank before it; why there are no cells (exactly 29 cells before `cells` at
    // 124, the box's whole width); no branch, so no branch line; every agent's glyph.
    let mut scene = short_scene();
    let feat = &mut scene.derived.crypts[0].chambers[1];
    feat.branch = None;
    feat.location = GitAnswer::known(Location::Detached, at(1_000));
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let dirty = glyphs.structure(Structure::Dirty).to_owned();
        let census = format!(
            "{} {}",
            glyphs.state(CardState::Waiting),
            glyphs.state(CardState::Dead)
        );
        assert_short_rows(
            &scene,
            tier,
            &Selection::Chamber(chamber_id(FEAT)),
            &format!(
                "{} tombyard-feat",
                glyphs.structure(Structure::ChamberLinked)
            ),
            (
                &[
                    dirty.clone(),
                    "no branch".to_owned(),
                    "(detached".to_owned(),
                    "HEAD): no".to_owned(),
                    "cells".to_owned(),
                    census.clone(),
                ],
                &[
                    dirty,
                    "no branch (detached HEAD): no".to_owned(),
                    "cells".to_owned(),
                    census,
                ],
            ),
        );
    }
}

#[test]
fn the_short_form_breaks_words_at_blanks_so_a_run_of_blanks_is_one_break() {
    // `wrap_fact` splits a fact into the words between its blanks: a worktree named with two
    // blanks in a row draws one between its words, wrapped or whole, never an empty word that
    // would show as a second blank. The folded Dead ancestor of `wait-a`, in `FEAT`.
    let mut scene = short_scene();
    "fix  it".clone_into(&mut scene.derived.crypts[0].chambers[1].short);
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let state = format!("{} Dead 4s", glyphs.state(CardState::Dead));
        let worktree = format!("{} fix it", glyphs.structure(Structure::ChamberLinked));
        assert_short_rows(
            &scene,
            tier,
            &Selection::Card(id("dead-c")),
            "an old run",
            (
                &[
                    state.clone(),
                    "Dead".to_owned(),
                    worktree.clone(),
                    "claude-cod".to_owned(),
                    "e".to_owned(),
                ],
                &[state, "Dead".to_owned(), worktree, "claude-code".to_owned()],
            ),
        );
    }
}

#[test]
fn a_short_projects_overflow_line_names_i_and_a_pane_with_no_inner_row_keeps_its_border() {
    // The project's hidden facts are behind `i` (`FullFactsRoute::InfoKey`), as a worktree's:
    // with one inner row the line alone is drawn, counting both facts at 124 (and the three
    // lines `2 worktrees` wraps to at 105, where the line is cut at the box's edge). With no
    // inner row at all the overflow is still counted, but nothing is drawn over the bottom
    // border.
    let scene = short_scene();
    let view = scene.view();
    let selection = Selection::Crypt(crypt_id(REPO));
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        for (width, hidden) in [(105, 3), (124, 2)] {
            let context = format!("{tier:?} at {width}");
            let line = format!(
                "{} {hidden} more{}i shows them all",
                glyphs.structure(Structure::Truncate),
                glyphs.dash()
            );
            let inner = width - PANE_X - 2;
            for (height, rows) in [(4, 1), (3, 0)] {
                let mut ui = short_ui(tier, Some(selection.clone()), width);
                ui.set_frame_size(width, height);
                let Some(detail) = layout(&view, &ui, width, height).detail else {
                    panic!("{context}×{height}: the pane is drawn");
                };
                assert_eq!(
                    detail.area.height,
                    rows + 2,
                    "test setup: {context}×{height}: the box holds {rows} inner rows"
                );
                let Some(overflow) = detail.overflow else {
                    panic!("{context}×{height}: the facts do not fit");
                };
                assert_eq!(
                    overflow.route,
                    FullFactsRoute::InfoKey,
                    "{context}×{height}"
                );
                assert_eq!(overflow.hidden_lines, hidden, "{context}×{height}");
                assert_eq!(
                    detail.facts.height, rows,
                    "{context}×{height}: the overflow line's row, when there is one"
                );
                let buffer = draw_buffer(width, height, &view, &ui);
                let drawn = text(&buffer, PANE_X + 1, detail.area.y + 1, inner);
                if rows == 1 {
                    if width == 124 {
                        assert_eq!(drawn, line, "{context}: the line names i");
                    } else {
                        let start =
                            format!("{} {hidden} more", glyphs.structure(Structure::Truncate));
                        assert!(
                            drawn.starts_with(&start),
                            "{context}: the line, cut at the edge: {drawn:?}"
                        );
                    }
                } else {
                    assert!(
                        drawn.chars().count() == usize::from(inner)
                            && drawn.chars().all(|ch| ch == '─' || ch == '-'),
                        "{context}: the bottom border is drawn whole: {drawn:?}"
                    );
                }
            }
        }
    }
}

/// The graphemes row `y` draws in the `width` cells from column `x`, each with its foreground, as
/// a terminal shows them: the cell a wide grapheme covers is skipped, not read as a blank of its
/// own, and trailing blanks are dropped.
fn drawn_graphemes(buffer: &Buffer, x: u16, y: u16, width: u16) -> Vec<(String, Color)> {
    let mut drawn = Vec::new();
    let mut column = x;
    while column < x + width {
        let Some(cell) = buffer.cell((column, y)) else {
            break;
        };
        drawn.push((cell.symbol().to_owned(), cell.fg));
        column += agentlemancer_ui::render::display_cells(cell.symbol()).max(1);
    }
    while drawn.last().is_some_and(|(symbol, _)| symbol == " ") {
        drawn.pop();
    }
    drawn
}

/// A drawn row's graphemes spelt as one string.
fn spelt(row: &[(String, Color)]) -> String {
    row.iter().map(|(symbol, _)| symbol.as_str()).collect()
}

/// The short form's fact rows `ui` draws at `width` × 30 under `view`, read off the buffer
/// ([`drawn_graphemes`]). Checks on the way that it is the short form showing every fact, that
/// each row spells exactly the line laid out for it, and that nothing is drawn below the last.
fn short_rows(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<Vec<(String, Color)>> {
    let frame = layout(view, ui, width, 30);
    let Some(detail) = frame.detail else {
        panic!("{width} columns draw the pane");
    };
    assert_eq!(detail.form, PaneForm::Short, "{width}: the short form");
    assert_eq!(detail.overflow, None, "{width}: every fact is shown");
    let buffer = draw_buffer(width, 30, view, ui);
    let (x, inner) = (detail.facts.x, detail.facts.width);
    let mut rows = Vec::new();
    let mut y = detail.facts.y;
    for line in &detail.fact_lines {
        let drawn = drawn_graphemes(&buffer, x, y, inner);
        assert_eq!(
            spelt(&drawn),
            line.text(),
            "{width}: row {y} draws its laid-out line whole"
        );
        rows.push(drawn);
        y += 1;
    }
    assert_eq!(
        drawn_graphemes(&buffer, x, y, inner),
        [],
        "{width}: nothing is drawn below the last fact"
    );
    rows
}

/// Every non-blank grapheme of `rows`, in order, with its foreground.
fn inked(rows: &[Vec<(String, Color)>]) -> Vec<(String, Color)> {
    rows.iter()
        .flatten()
        .filter(|(symbol, _)| symbol != " ")
        .cloned()
        .collect()
}

/// `pieces` — each text drawn in its colour — as the non-blank graphemes a terminal shows.
fn ink(pieces: &[(String, Color)]) -> Vec<(String, Color)> {
    pieces
        .iter()
        .flat_map(|(text, colour)| {
            Span::raw(text.as_str())
                .styled_graphemes(Style::default())
                .filter(|grapheme| grapheme.symbol != " ")
                .map(|grapheme| (grapheme.symbol.to_owned(), *colour))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn the_short_form_of_a_worktree_shows_every_agents_glyph_whatever_dot_hides_from_the_list() {
    // Review s2-reveal F-1: `.` hides Dead agents from the list's rows — a view preference, not a
    // fact about the worktree — so the short form's census, "every agent's glyph", keeps the Dead
    // agent through shown → hidden → shown, while the list follows.
    let scene = short_scene();
    let view = scene.view();
    let selection = Selection::Chamber(chamber_id(FEAT));
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let census = format!(
            "{} {}",
            glyphs.state(CardState::Waiting),
            glyphs.state(CardState::Dead)
        );
        for width in [105, 124] {
            let context = format!("{tier:?} at {width}");
            let listed_dead = |ui: &UiState| {
                let buffer = draw_buffer(width, 30, &view, ui);
                (0..30).any(|y| text(&buffer, 0, y, LIST_CAP).contains("an old run"))
            };
            let mut ui = short_ui(tier, Some(selection.clone()), width);
            assert!(
                listed_dead(&ui),
                "{context}: test setup: the list draws the Dead ancestor"
            );
            let (_, shown) = short_form(&scene, &ui, width);
            assert_eq!(
                shown.last(),
                Some(&census),
                "{context}: every agent's glyph, the Dead included: {shown:#?}"
            );
            for (press, listed) in [(1, false), (2, true)] {
                assert_eq!(
                    handle_key(key('.'), &mut ui, &view),
                    KeyOutcome::Handled,
                    "{context}: press {press}"
                );
                assert_eq!(
                    ui.selection(),
                    Some(&selection),
                    "{context}: press {press}: the worktree stays selected"
                );
                assert_eq!(
                    listed_dead(&ui),
                    listed,
                    "{context}: press {press}: the list's rows follow d"
                );
                let (_, lines) = short_form(&scene, &ui, width);
                assert_eq!(
                    lines, shown,
                    "{context}: press {press}: the short form, its census included, is unchanged"
                );
            }
        }
    }
}

/// A ZWJ family: four people joined by U+200D, one two-cell grapheme.
const FAMILY: &str = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466}";

/// A flag: two regional indicators, one two-cell grapheme.
const FLAG: &str = "\u{1f1e9}\u{1f1ea}";

/// A base letter and its combining acute accent, one one-cell grapheme.
const ACCENTED: &str = "e\u{301}";

/// The worktree's branch in [`grapheme_scene`]: one 22-cell word with a flag in its tenth cell.
fn flag_branch() -> String {
    format!("abcdefghi{FLAG}abcdefghijk")
}

/// The worktree's name in [`grapheme_scene`]: one 13-cell word — four families, the accented
/// letter, two more families.
fn family_name() -> String {
    format!("{}{ACCENTED}{}", FAMILY.repeat(4), FAMILY.repeat(2))
}

/// [`short_scene`] with `FEAT` on [`flag_branch`] and named [`family_name`].
fn grapheme_scene() -> Scene {
    let mut scene = short_scene();
    let feat = &mut scene.derived.crypts[0].chambers[1];
    feat.branch = Some(BranchName::new(flag_branch()));
    feat.short = family_name();
    scene
}

/// Asserts no drawn row of `rows` ends inside a ZWJ sequence and every flag, family and accent
/// is drawn as one whole grapheme — never half a flag, a family fragment or a bare accent.
fn assert_clusters_whole(rows: &[Vec<(String, Color)>], context: &str) {
    for row in rows {
        let line = spelt(row);
        assert!(
            !line.ends_with('\u{200d}'),
            "{context}: no line ends inside a ZWJ sequence: {line:?}"
        );
        for (symbol, _) in row {
            let regional = symbol
                .chars()
                .any(|ch| ('\u{1f1e6}'..='\u{1f1ff}').contains(&ch));
            assert!(
                !regional || symbol == FLAG,
                "{context}: the flag is one drawn grapheme, never half: {symbol:?} in {line:?}"
            );
            assert!(
                !symbol.contains('\u{1f468}') || symbol == FAMILY,
                "{context}: the family is one drawn grapheme, never a fragment: {symbol:?} in \
                 {line:?}"
            );
            assert!(
                !symbol.contains('\u{301}') || symbol == ACCENTED,
                "{context}: the accent stays on its base: {symbol:?} in {line:?}"
            );
        }
    }
}

/// The run of `rows` that spells `expected`, line for line, from the first row spelling its first
/// line; panics when `rows` holds no such run.
fn drawn_run<'a>(
    rows: &'a [Vec<(String, Color)>],
    expected: &[String],
    context: &str,
) -> &'a [Vec<(String, Color)>] {
    let lines: Vec<String> = rows.iter().map(|row| spelt(row)).collect();
    let Some(at) = lines.iter().position(|line| *line == expected[0]) else {
        panic!(
            "{context}: {:?} is drawn on a row of its own: {lines:#?}",
            expected[0]
        );
    };
    let run = rows.get(at..at + expected.len()).unwrap_or_default();
    assert_eq!(
        run.iter().map(|row| spelt(row)).collect::<Vec<_>>(),
        expected,
        "{context}: the expected line boundaries: {lines:#?}"
    );
    run
}

#[test]
fn the_short_form_breaks_an_overlong_branch_between_grapheme_clusters_never_inside_one() {
    // Review s2-reveal F-2: a word wider than the ten-cell box (105 columns) breaks between
    // graphemes measured in drawn cells, keeping its style; whole at 124 (29 cells). The branch,
    // one dim word of 22 cells: 9 | the flag + 8 | 3 — the flag would cross the first line's edge.
    let scene = grapheme_scene();
    let view = scene.view();
    for tier in TIERS {
        for width in [105, 124] {
            let context = format!("the branch in {tier:?} at {width}");
            let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(FEAT))), width);
            let dim = ui
                .design()
                .theme()
                .color(agentlemancer_ui::RoleName::TextDim);
            let rows = short_rows(&view, &ui, width);
            assert_clusters_whole(&rows, &context);
            let expected = if width == 105 {
                vec![
                    "abcdefghi".to_owned(),
                    format!("{FLAG}abcdefgh"),
                    "ijk".to_owned(),
                ]
            } else {
                vec![flag_branch()]
            };
            let run = drawn_run(&rows, &expected, &context);
            assert!(
                run.iter().flatten().all(|(_, fg)| *fg == dim),
                "{context}: every line of the broken branch keeps its dim style"
            );
            assert!(
                run.iter()
                    .flatten()
                    .any(|(symbol, fg)| symbol == FLAG && *fg == dim),
                "{context}: the flag is drawn whole"
            );
        }
    }
}

#[test]
fn the_short_form_breaks_an_overlong_worktree_name_between_grapheme_clusters_never_inside_one() {
    // Review s2-reveal F-2: the agent's worktree, `ψ <name>`, at the ten-cell box: the name is a
    // word of 13 cells, so the glyph stands alone, then four families and the accented letter
    // (9 cells; a fifth family would make 11), then the last two families. Whole at 124.
    let scene = grapheme_scene();
    let view = scene.view();
    for tier in TIERS {
        let linked = Glyphs::new(tier, PerState::Distinct).structure(Structure::ChamberLinked);
        for width in [105, 124] {
            let context = format!("the worktree name in {tier:?} at {width}");
            let ui = short_ui(tier, Some(waiting_row()), width);
            let secondary = ui
                .design()
                .theme()
                .color(agentlemancer_ui::RoleName::TextSecondary);
            let rows = short_rows(&view, &ui, width);
            assert_clusters_whole(&rows, &context);
            let expected = if width == 105 {
                vec![
                    linked.to_owned(),
                    format!("{}{ACCENTED}", FAMILY.repeat(4)),
                    FAMILY.repeat(2),
                ]
            } else {
                vec![format!("{linked} {}", family_name())]
            };
            let run = drawn_run(&rows, &expected, &context);
            assert!(
                run.iter()
                    .flatten()
                    .filter(|(symbol, _)| symbol != " ")
                    .all(|(_, fg)| *fg == secondary),
                "{context}: every grapheme of the broken name keeps its style"
            );
            let graphemes: Vec<&str> = run
                .iter()
                .flatten()
                .map(|(symbol, _)| symbol.as_str())
                .filter(|symbol| *symbol != " " && *symbol != linked)
                .collect();
            assert_eq!(
                graphemes,
                [FAMILY, FAMILY, FAMILY, FAMILY, ACCENTED, FAMILY, FAMILY],
                "{context}: every family and the combining sequence drawn intact, in order"
            );
        }
    }
}

/// An open, ready PR on `FEAT` whose three cells are three healths: CI passing (a full green
/// development cell), threads open (a half yellow review cell), conflicting (a half red merge
/// cell).
fn three_health_pr() -> PrAnswer {
    PrAnswer::Known {
        value: PrFacts::PullRequest(PullRequest {
            number: PrNumber::new(12),
            state: PrState::Open,
            draft: false,
            url: InertText::from_untrusted("https://github.com/o/r/pull/12"),
            head_oid: Some(oid(PR_TIP)),
            checks: Checks::Rollup {
                state: RollupState::Success,
                counts: CheckCounts::default(),
            },
            review: ReviewState::ThreadsOpen,
            merge: MergeProgress::Conflicting,
        }),
        learned: at(2_000),
    }
}

/// Each short-form subject of `view` with the pieces its facts draw in `tier`, each in its
/// semantic role's colour from `theme`: the two agents, `FEAT` under [`three_health_pr`] with
/// uncommitted changes, and the project.
fn semantic_colour_cases(
    view: &UiView<'_>,
    tier: GlyphTier,
    theme: &agentlemancer_ui::theme::Theme,
) -> Vec<(Selection, Vec<(String, Color)>)> {
    use agentlemancer_ui::RoleName;
    let glyphs = Glyphs::new(tier, PerState::Distinct);
    let state = |state: CardState| theme.state_color(state);
    let (dim, secondary) = (
        theme.color(RoleName::TextDim),
        theme.color(RoleName::TextSecondary),
    );
    let crypt = &view.derived.crypts[0];
    let parts = agentlemancer_ui::cells_word_parts(view, glyphs, crypt, &crypt.chambers[1]);
    assert!(
        parts.first().is_some_and(|part| part.starts_with("PR #12")),
        "test setup: the cells read the open PR: {parts:?}"
    );
    let agent = |card: CardState, word: &str, worktree: String| {
        vec![
            (format!("{} {word}", glyphs.state(card)), state(card)),
            ("4s".to_owned(), dim),
            (word.to_owned(), secondary),
            (worktree, secondary),
            (HarnessKind::ClaudeCode.display_name().to_owned(), dim),
        ]
    };
    let mut worktree = vec![
        (
            glyphs.structure(Structure::CellFull).to_owned(),
            theme.color(RoleName::StateIdle),
        ),
        (
            glyphs.structure(Structure::CellHalf).to_owned(),
            theme.color(RoleName::StateBusy),
        ),
        (
            glyphs.structure(Structure::CellHalf).to_owned(),
            theme.color(RoleName::RoleDanger),
        ),
        (
            glyphs.structure(Structure::Dirty).to_owned(),
            theme.color(RoleName::StateBusy),
        ),
    ];
    worktree.extend(parts.into_iter().map(|part| (part, secondary)));
    worktree.push(("feat".to_owned(), dim));
    for card in [CardState::Waiting, CardState::Dead] {
        worktree.push((glyphs.state(card).to_owned(), state(card)));
    }
    vec![
        (
            waiting_row(),
            agent(
                CardState::Waiting,
                "Waiting",
                format!(
                    "{} tombyard-feat",
                    glyphs.structure(Structure::ChamberLinked)
                ),
            ),
        ),
        (
            busy_row(),
            agent(
                CardState::Busy,
                "Busy",
                format!("{} main", glyphs.structure(Structure::ChamberMain)),
            ),
        ),
        (Selection::Chamber(chamber_id(FEAT)), worktree),
        (
            Selection::Crypt(crypt_id(REPO)),
            vec![
                (
                    format!("{}1", glyphs.state(CardState::Waiting)),
                    state(CardState::Waiting),
                ),
                (
                    format!("{}1", glyphs.state(CardState::Busy)),
                    state(CardState::Busy),
                ),
                ("2 worktrees".to_owned(), secondary),
            ],
        ),
    ]
}

/// The estate with `FEAT` holding seven agents — every state, Waiting twice — listed in an order
/// that is not R4's: Dead, Idle, Busy, Waiting, Unknown, Done, Waiting.
fn seven_agent_scene() -> Scene {
    let mut derived = estate();
    let extra = [
        ("idle-1", CardState::Idle),
        ("busy-2", CardState::Busy),
        ("unknown-1", CardState::Unknown),
        ("done-1", CardState::Done),
        ("wait-b", CardState::Waiting),
    ];
    for (session, state) in extra {
        derived
            .cards
            .push(card(session, state, "another run", FEAT));
    }
    let scrambled = [
        "dead-c",
        "idle-1",
        "busy-2",
        "wait-a",
        "unknown-1",
        "done-1",
        "wait-b",
    ];
    let crypt = &mut derived.crypts[0];
    crypt.chambers[1].cards = scrambled.iter().map(|session| id(session)).collect();
    crypt.cards = crypt
        .chambers
        .iter()
        .flat_map(|chamber| chamber.cards.iter().cloned())
        .collect();
    Scene::new(derived)
}

#[test]
fn the_short_form_of_a_worktree_shows_all_seven_agents_glyphs_most_urgent_first() {
    // Review s2-reveal-r2 F-1: the short form's census is every agent's glyph, never the row's
    // five-glyph summary, in R4's order whatever order the
    // worktree lists its agents in — Waiting, Done, Busy, Unknown, Idle, Dead — each in its
    // state's colour. Written out here, not derived through the code under test: at 124 one
    // line of 13 cells; at 105 the ten inner cells hold five one-cell glyphs and their four
    // blanks (9 cells; a sixth would make 11), then the last two.
    const ORDER: [CardState; 7] = [
        CardState::Waiting,
        CardState::Waiting,
        CardState::Done,
        CardState::Busy,
        CardState::Unknown,
        CardState::Idle,
        CardState::Dead,
    ];
    let scene = seven_agent_scene();
    let view = scene.view();
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        for state in ORDER {
            assert_eq!(
                agentlemancer_ui::render::display_cells(glyphs.state(state)),
                1,
                "test setup: {tier:?}'s {state:?} glyph is one cell"
            );
        }
        let line = |states: &[CardState]| -> String {
            states
                .iter()
                .map(|state| glyphs.state(*state))
                .collect::<Vec<_>>()
                .join(" ")
        };
        for width in [105, 124] {
            let context = format!("{tier:?} at {width}");
            let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(FEAT))), width);
            let theme = ui.design().theme();
            let rows = short_rows(&view, &ui, width);
            let expected = if width == 105 {
                vec![line(&ORDER[..5]), line(&ORDER[5..])]
            } else {
                vec![line(&ORDER)]
            };
            let Some(census) = rows.get(rows.len().saturating_sub(expected.len())..) else {
                panic!("{context}: the census is drawn");
            };
            assert_eq!(
                census.iter().map(|row| spelt(row)).collect::<Vec<_>>(),
                expected,
                "{context}: all seven glyphs, most urgent first, wrapped at the box's edge"
            );
            let coloured: Vec<(String, Color)> = ORDER
                .iter()
                .map(|state| (glyphs.state(*state).to_owned(), theme.state_color(*state)))
                .collect();
            assert_eq!(
                inked(census),
                coloured,
                "{context}: each glyph in its state's colour"
            );
        }
    }
}

#[test]
fn the_short_form_of_a_project_counts_waiting_done_and_busy_in_their_colours() {
    // s2-reveal-r5 F-1: the short project's counts are `◆n ✓m ◐k` (zero counts omitted); the other
    // project cases hold no Done agent. `seven_agent_scene` gives the project two Waiting, one
    // Done and two Busy agents (the estate's Busy one in its other worktree). Counts written
    // out here, each glyph and its number in the state's colour, read off the drawn cells.
    let scene = seven_agent_scene();
    let view = scene.view();
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let counts = [
            (CardState::Waiting, 2),
            (CardState::Done, 1),
            (CardState::Busy, 2),
        ];
        let spelled = counts
            .iter()
            .map(|(state, count)| format!("{}{count}", glyphs.state(*state)))
            .collect::<Vec<_>>()
            .join(" ");
        for (width, worktrees) in [(105, &["2", "worktrees"][..]), (124, &["2 worktrees"][..])] {
            let context = format!("{tier:?} at {width}");
            let ui = short_ui(tier, Some(Selection::Crypt(crypt_id(REPO))), width);
            let (border, lines) = short_form(&scene, &ui, width);
            assert_eq!(border, "tombyard", "{context}");
            let mut expected = vec![spelled.clone()];
            expected.extend(worktrees.iter().map(|line| (*line).to_owned()));
            assert_eq!(
                lines, expected,
                "{context}: Waiting, Done and Busy, in that order"
            );
            let theme = ui.design().theme();
            let rows = short_rows(&view, &ui, width);
            let coloured: Vec<(String, Color)> = counts
                .iter()
                .flat_map(|(state, count)| {
                    [
                        (glyphs.state(*state).to_owned(), theme.state_color(*state)),
                        (count.to_string(), theme.state_color(*state)),
                    ]
                })
                .collect();
            assert_eq!(
                inked(&rows[..1]),
                coloured,
                "{context}: each count in its state's colour"
            );
        }
    }
}

#[test]
fn the_short_forms_facts_are_drawn_in_their_semantic_colours_wrapped_or_whole() {
    // Review s2-reveal F-5: the short form's colours carry state and cell health (the toy's
    // `detail_narrow`): an agent's glyph and word in its state's colour, its age dim; a
    // worktree's cells in their health's colours (here green, yellow, red), `✎` busy, its
    // words secondary, its branch dim, every agent's glyph in its state's colour; a project's
    // counts in their states' colours. At 105 the facts wrap — the agent's `<glyph> Waiting 4s`
    // breaks before its dim age — and every grapheme keeps its colour across the break.
    let mut derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    derived.crypts[0].chambers[1].facts.changed = GitAnswer::known(2, at(1_000));
    let facts = github_facts(&derived, three_health_pr(), None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    for tier in TIERS {
        let probe = short_ui(tier, None, 124);
        let theme = probe.design().theme();
        let healths = [
            agentlemancer_ui::RoleName::StateIdle,
            agentlemancer_ui::RoleName::StateBusy,
            agentlemancer_ui::RoleName::RoleDanger,
        ]
        .map(|role| theme.color(role));
        assert!(
            healths[0] != healths[1] && healths[1] != healths[2] && healths[0] != healths[2],
            "test setup: the three healths are three colours: {healths:?}"
        );
        for (selection, pieces) in semantic_colour_cases(&view, tier, theme) {
            for width in [105, 124] {
                let context = format!("{selection:?} in {tier:?} at {width}");
                let ui = short_ui(tier, Some(selection.clone()), width);
                let rows = short_rows(&view, &ui, width);
                assert_eq!(
                    inked(&rows),
                    ink(&pieces),
                    "{context}: every grapheme in its role's colour: {:#?}",
                    rows.iter().map(|row| spelt(row)).collect::<Vec<_>>()
                );
            }
        }
        // The wrap the colours survive: at 105 the agent's first fact is two lines, the state
        // word in the state's colour on the first, its age dim on the second.
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let ui = short_ui(tier, Some(waiting_row()), 105);
        let rows = short_rows(&view, &ui, 105);
        assert_eq!(
            rows[..2].iter().map(|row| spelt(row)).collect::<Vec<_>>(),
            [
                format!("{} Waiting", glyphs.state(CardState::Waiting)),
                "4s".to_owned()
            ],
            "{tier:?}: the state fact wraps at ten cells"
        );
        let waiting = theme.state_color(CardState::Waiting);
        let dim = theme.color(agentlemancer_ui::RoleName::TextDim);
        assert!(
            rows[0]
                .iter()
                .filter(|(symbol, _)| symbol != " ")
                .all(|(_, fg)| *fg == waiting)
                && rows[1].iter().all(|(_, fg)| *fg == dim),
            "{tier:?}: each half of the wrapped fact keeps its colour"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The pane's first selection (Y11, C3)
// ---------------------------------------------------------------------------------------------

/// A fresh `UiState` that has drawn nothing, its frame `width` × 30, given the chance to pick the
/// pane's first selection.
fn initial_selection(scene: &Scene, width: u16) -> Option<Selection> {
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(width, 30);
    ui.select_initial(&agentlemancer_ui::rows(
        &view,
        agentlemancer_ui::ListChoices::default(),
    ));
    ui.selection().cloned()
}

#[test]
fn the_pane_starts_on_the_top_needs_you_agent() {
    // EDITED (Arc 18 slice 2, ADR-0037 C3; was `l_starts_on_the_top_needs_you_agent` at 120 and
    // 119): the gate is "this frame draws a pane", from 105 columns, in both forms.
    // Two Needs you agents: the Waiting one is drawn first, the Done one below it (Section's
    // rank), so a selector that took the last eligible row would pick the Done agent.
    let mut derived = estate();
    derived
        .cards
        .push(card("done-z", CardState::Done, "a finished turn", FEAT));
    derived.crypts[0].chambers[1].cards.push(id("done-z"));
    let scene = Scene::new(derived);
    let view = scene.view();
    let needs_you: Vec<Row> =
        agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default())
            .into_iter()
            .filter(|row| {
                matches!(
                    row,
                    Row::AttentionCard {
                        section: agentlemancer_ui::Section::NeedsYou,
                        ..
                    }
                )
            })
            .collect();
    assert_eq!(needs_you.len(), 2, "test setup: two Needs you rows");
    for width in [105, 124, 125, 187] {
        assert_eq!(
            initial_selection(&scene, width),
            Some(Selection::Attention(
                id("wait-a"),
                agentlemancer_ui::Section::NeedsYou
            )),
            "{width} columns draw the pane"
        );
    }
    for width in [104, 93, 92, 40] {
        assert_eq!(
            initial_selection(&scene, width),
            None,
            "{width} columns draw no pane and start with nothing"
        );
    }
}

#[test]
fn the_first_resize_from_104_to_105_selects_by_the_width_just_recorded() {
    // `ADR-0037` C3 (step0 F-4): the frame before the resize drew no pane, so a gate read
    // off the previous frame's layout would select nothing here.
    let scene = Scene::new(estate());
    let view = scene.view();
    let rows = agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default());
    let mut ui = UiState::new();
    ui.set_frame_size(104, 30);
    ui.select_initial(&rows);
    assert_eq!(ui.selection(), None, "104 columns draw no pane");
    assert_eq!(layout(&view, &ui, 104, 30).detail, None);

    ui.set_frame_size(105, 30);
    ui.select_initial(&rows);
    assert_eq!(ui.selection(), Some(&waiting_row()));
    let frame = layout(&view, &ui, 105, 30);
    assert_eq!(
        frame.detail.map(|detail| (detail.form, detail.subject)),
        Some((PaneForm::Short, Some(InfoSubject::Card(id("wait-a"))))),
        "the pane's first draw describes the top Needs you agent"
    );
}

#[test]
fn with_the_sections_hidden_the_pane_starts_on_the_first_worktree_though_an_agent_needs_you() {
    // s2-reveal-r6 F-1 (C3, step0 F-5): `[list] sections = "hidden"` draws no Needs you
    // row, so the first pick is the first worktree row — not the Waiting agent, and not nothing —
    // at startup in both forms and on the first 104→105 reveal. Rows from the UI's own choices.
    let scene = Scene::new(estate());
    let view = scene.view();
    let first_worktree = Selection::Chamber(chamber_id(REPO));
    let hidden = |width: u16| {
        let mut ui = UiState::new();
        ui.set_sections(agentlemancer_ui::Sections::Hidden);
        ui.set_frame_size(width, 30);
        ui
    };
    let rows = agentlemancer_ui::rows(&view, hidden(105).list_choices());
    assert!(
        !rows
            .iter()
            .any(|row| matches!(row, Row::AttentionCard { .. })),
        "test setup: no attention row while the sections are hidden"
    );
    assert!(
        scene
            .derived
            .cards
            .iter()
            .any(|card| card.id == id("wait-a") && card.state == CardState::Waiting),
        "test setup: an agent needs you"
    );
    for (width, form) in [(105, PaneForm::Short), (125, PaneForm::Facts)] {
        let mut ui = hidden(width);
        ui.select_initial(&rows);
        assert_eq!(ui.selection(), Some(&first_worktree), "{width}: startup");
        assert_eq!(
            layout(&view, &ui, width, 30)
                .detail
                .map(|detail| (detail.form, detail.subject)),
            Some((form, Some(InfoSubject::Chamber(chamber_id(REPO))))),
            "{width}: the pane's first draw describes the first worktree"
        );
    }
    let mut ui = hidden(104);
    ui.select_initial(&rows);
    assert_eq!(ui.selection(), None, "104 columns draw no pane");
    ui.set_frame_size(105, 30);
    ui.select_initial(&rows);
    assert_eq!(
        ui.selection(),
        Some(&first_worktree),
        "the first 104→105 reveal"
    );
}

#[test]
fn the_pane_starts_on_the_first_worktree_when_no_agent_needs_you() {
    // EDITED (Arc 18 slice 2; was `l_starts_on_the_first_worktree_when_no_agent_needs_you`, 187
    // only): also at 105, the short form's first width.
    // Only a Working agent: never a Working row, never a project header.
    let mut busy_only = estate();
    busy_only
        .cards
        .retain(|card| card.state != CardState::Waiting);
    let busy_only = Scene::new(busy_only);
    for width in [105, 187] {
        assert_eq!(
            initial_selection(&busy_only, width),
            Some(Selection::Chamber(chamber_id(REPO))),
            "{width}"
        );
    }

    // No agent at all: the first worktree, and the detail pane describes it.
    let mut empty = estate();
    empty.cards.clear();
    for crypt in &mut empty.crypts {
        for chamber in &mut crypt.chambers {
            chamber.cards.clear();
        }
    }
    let scene = Scene::new(empty);
    let view = scene.view();
    for width in [105, 187] {
        assert_eq!(
            initial_selection(&scene, width),
            Some(Selection::Chamber(chamber_id(REPO))),
            "{width}"
        );
        let ui = selected(Selection::Chamber(chamber_id(REPO)), width, 30);
        let frame = layout(&view, &ui, width, 30);
        assert_eq!(
            frame.detail.map(|detail| detail.subject),
            Some(Some(InfoSubject::Chamber(chamber_id(REPO)))),
            "{width}"
        );
    }
}

#[test]
fn the_pane_starts_with_nothing_when_no_agent_needs_you_and_no_worktree_is_drawn() {
    // EDITED (Arc 18 slice 2; was `l_starts_with_nothing_when_no_agent_needs_you_and_no_worktree_
    // is_drawn`, 187 only): also at 105.
    let mut busy_only = estate();
    busy_only
        .cards
        .retain(|card| card.state != CardState::Waiting);
    let mut scene = Scene::new(busy_only);
    scene.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: [crypt_id(REPO), crypt_id(TOPO)].into_iter().collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    for width in [105, 187] {
        assert_eq!(initial_selection(&scene, width), None, "{width}");
    }
}

#[test]
fn the_pane_never_replaces_a_selection_the_user_made() {
    // EDITED (Arc 18 slice 2; was `l_never_replaces_a_selection_the_user_made`, 187 only): also
    // at 105, and across the first 104→105 resize.
    let scene = Scene::new(estate());
    let view = scene.view();
    let rows = agentlemancer_ui::rows(&view, agentlemancer_ui::ListChoices::default());
    for width in [105, 187] {
        let mut ui = selected(Selection::Crypt(crypt_id(TOPO)), width, 30);
        ui.select_initial(&rows);
        assert_eq!(
            ui.selection(),
            Some(&Selection::Crypt(crypt_id(TOPO))),
            "{width}"
        );
    }
    let mut ui = selected(Selection::Crypt(crypt_id(TOPO)), 104, 30);
    ui.select_initial(&rows);
    ui.set_frame_size(105, 30);
    ui.select_initial(&rows);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt_id(TOPO))));
}

// ---------------------------------------------------------------------------------------------
// Each selection kind's facts
// ---------------------------------------------------------------------------------------------

#[test]
fn a_project_shows_its_path_worktrees_and_attention_and_i_shows_every_fact() {
    // REWRITTEN (Arc 17 slice 6; was
    // `a_project_shows_the_info_overlays_lines_then_its_kind_worktrees_and_agents`): the pane
    // draws the curated `project` section; the overlay's own lines and the kind, hidden and
    // agents-by-state lines are `i`'s, which still shows every one of them.
    let scene = Scene::new(estate());
    let view = scene.view();
    let subject = InfoSubject::Crypt(crypt_id(REPO));
    let glyph = |state| UiState::new().design().glyphs().state(state);
    let drawn = assert_pane_drawn(&scene, Selection::Crypt(crypt_id(REPO)), WIDE, 40);
    assert_eq!(
        drawn,
        [
            "project".to_owned(),
            kv("path", REPO),
            kv("worktrees", "2"),
            kv(
                "attention",
                &format!(
                    "{} 1 Waiting · {} 1 Busy",
                    glyph(CardState::Waiting),
                    glyph(CardState::Busy)
                )
            ),
        ]
    );
    let ui = selected(Selection::Crypt(crypt_id(REPO)), WIDE, 40);
    let frame = layout(&view, &ui, WIDE, 40);
    assert_eq!(
        labels(&frame),
        [
            "enter collapse",
            "h hide (u undoes)",
            "i info",
            zone(Phrase::ActionSummonHere),
            zone(Phrase::ActionFinderHere)
        ]
    );
    let buffer = draw_buffer(WIDE, 40, &view, &ui);
    assert_eq!(pane_title(&buffer), "tombyard", "titled with the project");

    let every = texts(&view, &ui, &subject);
    assert_eq!(
        every[..4],
        project_info_lines(&view, agentlemancer_ui::Glyphs::default(), &crypt_id(REPO))[..],
        "the overlay's own first four lines, unchanged"
    );
    assert_eq!(
        every[4..],
        [
            "kind: git repository",
            "hidden: no",
            "worktrees: 2 drawn",
            "agents: 1 Waiting · 1 Busy · 1 Dead",
        ]
    );
    assert_overlay_shows_every_fact(&scene, Selection::Crypt(crypt_id(REPO)), 'i');
}

#[test]
fn a_worktree_shows_its_status_changes_agents_and_places_and_i_shows_every_fact() {
    // REWRITTEN (Arc 17 slice 6; was
    // `a_worktree_shows_its_info_lines_then_its_pr_places_and_agents`): the pane draws the curated
    // sections — status (the cells and their words where the `PR:` line was), changes, agents,
    // places; the internals (listing, `HEAD`, locked, prunable, folder, hidden) are `i`'s, which
    // keeps every line it had and adds the cells' words.
    let scene = Scene::new(estate());
    let view = scene.view();
    let subject = InfoSubject::Chamber(chamber_id(FEAT));
    let crypt = &scene.derived.crypts[0];
    let feat = &crypt.chambers[1];
    let ui = UiState::new();
    let cells: String = agentlemancer_ui::cell_spans(
        agentlemancer_ui::worktree_cells(&view, crypt, feat),
        true,
        ui.design(),
    )
    .iter()
    .map(|span| span.content.as_ref())
    .collect();
    let words =
        agentlemancer_ui::cells_words(&view, agentlemancer_ui::Glyphs::default(), crypt, feat);
    let glyph = |state| ui.design().glyphs().state(state);
    let drawn = assert_pane_drawn(&scene, Selection::Chamber(chamber_id(FEAT)), WIDE, 40);
    assert_eq!(
        drawn,
        [
            "status".to_owned(),
            kv("branch", "none named by a listing"),
            kv("cells", &format!("{cells}  {words}")),
            kv("base", "not looked at yet"),
            String::new(),
            "changes".to_owned(),
            kv("lines", "not looked at yet"),
            kv("uncommitted", "not looked at yet"),
            kv("last commit", "not looked at yet"),
            kv("created", "not looked at yet"),
            String::new(),
            "agents 2".to_owned(),
            format!(
                "  {} Waiting  fix the parser  claude-code · 4s",
                glyph(CardState::Waiting)
            ),
            format!(
                "  {} Dead     an old run  claude-code · 4s",
                glyph(CardState::Dead)
            ),
            String::new(),
            "places 1".to_owned(),
            "  pane 12  tab 2 \u{201c}build\u{201d} · window 1".to_owned(),
        ]
    );
    let wide = selected(Selection::Chamber(chamber_id(FEAT)), WIDE, 40);
    let frame = layout(&view, &wide, WIDE, 40);
    assert_eq!(
        labels(&frame),
        [
            "enter go to its pane",
            "i info",
            zone(Phrase::ActionSummonHere),
            zone(Phrase::ActionFinderHere)
        ]
    );
    let buffer = draw_buffer(WIDE, 40, &view, &wide);
    assert_eq!(
        pane_title(&buffer),
        format!(
            "{} tombyard-feat",
            ui.design().glyphs().structure(Structure::ChamberLinked)
        ),
        "titled with the worktree's full name"
    );

    let every = texts(&view, &ui, &subject);
    let listing = info_lines(
        &view,
        agentlemancer_ui::Glyphs::default(),
        &chamber_id(FEAT),
    );
    assert_eq!(every[..listing.len()], listing[..], "the git facts first");
    assert_eq!(
        every[listing.len()..],
        [
            "PR: not asked yet".to_owned(),
            format!("cells: {words}"),
            "hidden: no".to_owned(),
            "places: 1 — pane 12".to_owned(),
            format!(
                "agent: {} fix the parser · Waiting",
                glyph(CardState::Waiting)
            ),
            format!("agent: {} an old run · Dead", glyph(CardState::Dead)),
        ]
    );
    assert_internals_only_in_i(&every, &drawn);
    assert_overlay_shows_every_fact(&scene, Selection::Chamber(chamber_id(FEAT)), 'i');
}

/// Asserts a worktree's internals — listing, `HEAD`, locked, prunable, folder, hidden — are among
/// `every` fact `i` shows and nowhere in the pane's `drawn` lines.
fn assert_internals_only_in_i(every: &[String], drawn: &[String]) {
    for internal in [
        "listing: ",
        "HEAD: ",
        "locked: ",
        "prunable: ",
        "folder: ",
        "hidden: ",
    ] {
        assert!(
            every.iter().any(|fact| fact.starts_with(internal)),
            "i keeps {internal:?}"
        );
        assert!(
            !drawn
                .iter()
                .any(|line| line.trim_start().starts_with(internal)),
            "the pane leaves {internal:?} to i"
        );
    }
}

#[test]
fn an_agent_shows_its_state_since_harness_and_worktree_and_i_shows_every_fact() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    // REWRITTEN (Arc 17 slice 6; was
    // `an_agent_shows_its_state_since_harness_pane_process_and_badges`): the pane draws the
    // curated `status` section; the session, folder, project, pane, process and recorded
    // worktree are `I`'s, which still shows every one of them.
    let scene = Scene::new(estate());
    let view = scene.view();
    let waiting = InfoSubject::Card(id("wait-a"));
    let linked = UiState::new()
        .design()
        .glyphs()
        .structure(Structure::ChamberLinked);
    let drawn = assert_pane_drawn(&scene, waiting_row(), WIDE, 40);
    let mut expected = vec![
        "status".to_owned(),
        state_line(CardState::Waiting),
        kv("since", "4s ago"),
        kv("harness", "claude-code"),
        kv("worktree", &format!("{linked} tombyard-feat")),
    ];
    expected.extend(pending_ledger());
    assert_eq!(drawn, expected);
    let ui = selected(waiting_row(), WIDE, 40);
    let buffer = draw_buffer(WIDE, 40, &view, &ui);
    assert_eq!(
        pane_title(&buffer),
        "fix the parser",
        "titled with the agent"
    );
    assert_eq!(
        texts(&view, &ui, &waiting),
        [
            "title: fix the parser",
            "state: Waiting",
            "since: 4s ago",
            "harness: claude-code · session wait-a",
            "folder: /w/tombyard-feat",
            "project: tombyard",
            "worktree: tombyard-feat",
            "branch: none named by a listing",
            "pane: no pane this tick",
            "agent process: not identified — Slay refuses",
            "badges: none",
            "recorded worktree: none (not in a linked worktree)",
        ],
        "every fact I shows"
    );

    // The Busy agent on an observed pane, from its section row: the same Card.
    let busy = texts(&view, &ui, &InfoSubject::Card(id("busy-1")));
    assert!(
        busy.contains(&"pane: 7 · window 1 · tab 2 · workspace default".to_owned()),
        "{busy:#?}"
    );

    // An agent the shell has not seen change yet reads so, never an invented age.
    let mut unseen = Scene::new(estate());
    unseen.since = StateSince::default();
    let unseen_lines = texts(&unseen.view(), &ui, &waiting);
    assert!(
        unseen_lines.contains(&"since: not seen changing yet".to_owned()),
        "{unseen_lines:#?}"
    );
    assert!(
        pane_texts(&unseen, waiting_row(), WIDE, 40)
            .contains(&kv("since", "not seen changing yet")),
        "the pane says so too"
    );

    assert_overlay_shows_every_fact(&scene, waiting_row(), 'I');
}

#[test]
fn with_nothing_selected_the_detail_pane_says_so() {
    // REWRITTEN (Arc 17 slice 6): the words sit on the box's first line inside its
    // border; the border has no title.
    let scene = Scene::new(estate());
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(WIDE, 30);
    let frame = layout(&view, &ui, WIDE, 30);
    let Some(detail) = &frame.detail else {
        panic!("{WIDE} columns draw the detail pane");
    };
    assert_eq!(detail.subject, None);
    assert_eq!(detail.action_zones, []);
    let buffer = draw_buffer(WIDE, 30, &view, &ui);
    assert_eq!(pane_title(&buffer), "", "no title");
    assert_eq!(
        text(&buffer, DETAIL_X, 1, DETAIL_WIDTH),
        "nothing selected — j/k choose a row"
    );
}

#[test]
fn an_overlay_covers_the_whole_content_area_and_no_detail_pane_is_drawn_under_it() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row, so a
    // detail pane would describe it were it not covered.
    // EDITED (Arc 17 slice 6): the pane's state line is its aligned `state` line, and
    // its box's corner is what would show through.
    let scene = Scene::new(estate());
    let view = scene.view();
    let mut ui = selected(waiting_row(), 120, 30);
    assert_eq!(handle_key(key('?'), &mut ui, &view), KeyOutcome::Handled);
    let frame = layout(&view, &ui, 120, 30);
    assert_eq!(
        frame.detail, None,
        "R5: the detail pane is not drawn under an overlay"
    );
    assert_eq!(frame.list_rows, []);
    let screen = lines(&draw_buffer(120, 30, &view, &ui)).join("\n");
    assert!(
        !screen.contains(&state_line(CardState::Waiting)) && !screen.contains('╭'),
        "nothing of the detail pane shows through:\n{screen}"
    );
}

// ---------------------------------------------------------------------------------------------
// One geometry (step0 F-9)
// ---------------------------------------------------------------------------------------------

/// Twelve worktree rows, so a frame's last list row is a worktree row the fact lane plans.
fn many_worktrees() -> Derived {
    let chambers: Vec<Chamber> = (1..=14)
        .map(|n| chamber(&format!("/w/wt-{n:02}"), n == 1, &[]))
        .collect();
    Derived {
        tick: TickId::new(1),
        crypts: vec![repository("/w/wt-01", "wt", chambers)],
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    }
}

#[test]
fn the_footer_is_wrapped_at_the_frame_width_once_and_every_reader_agrees_on_the_last_row() {
    // REWRITTEN (Arc 17): rows are one line each, so the scroll keeps the content
    // area's last line for `… n more` while rows follow; the last row drawn is the line above it.
    let scene = Scene::new(many_worktrees());
    let view = scene.view();
    let (width, height) = (120, 12);
    let mut ui = selected(Selection::Crypt(crypt_id("/w/wt-01")), width, height);
    ui.report(ActionOutcome::Unavailable {
        action: "Summon".to_owned(),
        reason: "no folder is selected here, so there is nowhere at all to start a fresh \
                 session in this frame"
            .to_owned(),
    });
    assert_eq!(
        footer_lines(&view, &ui, 40).len(),
        3,
        "test setup: at the list's width this footer takes three lines"
    );
    assert_eq!(
        footer_lines(&view, &ui, width).len(),
        1,
        "test setup: at the frame's width it takes one"
    );

    let frame = layout(&view, &ui, width, height);
    assert_eq!(
        frame.footer.height, 1,
        "the footer is wrapped at the frame width"
    );
    assert_eq!(frame.content.height, height - 1);

    // The last row of `list_rows`.
    let Some(Row::ChamberRow {
        chamber: last_listed,
        ..
    }) = frame.list_rows.last().cloned()
    else {
        panic!("the list ends on a worktree row: {:?}", frame.list_rows);
    };
    // The last row the fact lane plans.
    assert_eq!(planned_fact_rows(&ui, &frame).last(), Some(&last_listed));
    // The last row `draw` shows: the line above the content area's last, which says how many
    // rows follow.
    let buffer = draw_buffer(width, height, &view, &ui);
    let more_line = height - 2;
    assert_eq!(frame.list.more.map(|more| more.y), Some(more_line));
    assert_eq!(text(&buffer, 0, more_line, 40), "  … 5 more");
    let last_line = more_line - 1;
    let label = last_listed
        .as_path()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    assert!(
        text(&buffer, 0, last_line, 40).contains(&label),
        "the last row's line draws {label}: {:?}",
        text(&buffer, 0, last_line, 40)
    );
    // The last row a click selects is the same row; a click on the `… n more` line below it, or
    // on the footer below that, selects nothing.
    let mut clicked = ui.clone();
    assert_eq!(
        handle_mouse(left_click(6, last_line), &mut clicked, &view, width, height),
        KeyOutcome::Handled
    );
    assert_eq!(clicked.selection(), Some(&Selection::Chamber(last_listed)));
    for below_line in [more_line, more_line + 1] {
        let mut below = ui.clone();
        assert_eq!(
            handle_mouse(left_click(6, below_line), &mut below, &view, width, height),
            KeyOutcome::Ignored,
            "line {below_line}"
        );
        assert_eq!(below.selection(), ui.selection());
    }
}

// ---------------------------------------------------------------------------------------------
// Overflow (step0 F-8)
// ---------------------------------------------------------------------------------------------

/// The estate with the Waiting agent wearing every badge, so its last fact line is long-lived.
fn badged() -> Derived {
    let mut derived = estate();
    for card in &mut derived.cards {
        if card.id == id("wait-a") {
            card.shadowrealm = true;
            card.contested = Some(Contested {
                first: PaneId::new(3),
                second: PaneId::new(9),
                rest: Vec::new(),
            });
            card.lineage = CardLineage {
                superseded: true,
                folded: vec![id("dead-c")],
            };
        }
    }
    derived
}

/// The detail pane of `selection` in a [`WIDE`] frame `height` rows tall.
fn short_detail(
    scene: &Scene,
    selection: Selection,
    height: u16,
) -> agentlemancer_ui::render::DetailLayout {
    let view = scene.view();
    let ui = selected(selection, WIDE, height);
    match layout(&view, &ui, WIDE, height).detail {
        Some(detail) => detail,
        None => panic!("{WIDE} columns draw the detail pane"),
    }
}

#[test]
fn a_title_longer_than_the_pane_is_counted_and_i_shows_its_last_character() {
    // F-1 (slice-2 review): the heading clips a long title; the title is a fact line too, so
    // the pane counts it and the `I` overlay wraps it to its last character.
    // REWRITTEN (Arc 17, R6): the Busy agent is selected as its Working row.
    let mut derived = estate();
    for card in &mut derived.cards {
        if card.id == id("busy-1") {
            card.title = format!("{}TITLE_TAIL_CANARY", "long-title-".repeat(30));
        }
    }
    let scene = Scene::new(derived);
    let view = scene.view();
    let selection = busy_row();
    let detail = short_detail(&scene, selection.clone(), 50);
    let Some(overflow) = detail.overflow else {
        panic!("a title wider than the pane is drawn clipped, so counted");
    };
    assert!(overflow.clipped_lines >= 1, "{overflow:?}");
    let ui = selected(selection.clone(), WIDE, 50);
    let cockpit = lines(&draw_buffer(WIDE, 50, &view, &ui)).join("\n");
    assert!(!cockpit.contains("TITLE_TAIL_CANARY"), "the pane clips it");
    assert!(cockpit.contains("I shows them all"), "{cockpit}");
    let (_, shown) = overlay_lines(&scene, selection, 'I');
    assert!(
        shown.iter().any(|line| line.contains("TITLE_TAIL_CANARY")),
        "I wraps the title to its last character:\n{}",
        shown.join("\n")
    );
}

#[test]
fn an_agents_recorded_worktree_badge_is_a_fact_beside_the_listings_own() {
    // F-2 (slice-2 review): a Card-proven worktree with no listed branch, whose Card recorded
    // `observed-wt/observed-branch`: the listing's honest absence stays, and the badge's branch
    // is shown beside it, on the pane and under `I`.
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    let mut derived = estate();
    for card in &mut derived.cards {
        if card.id == id("wait-a") {
            card.worktree = Some(agentlemancer_core::domain::WorktreeBadge::from_untrusted(
                "observed-wt",
                "observed-branch",
            ));
        }
    }
    let scene = Scene::new(derived);
    let view = scene.view();
    let subject = InfoSubject::Card(id("wait-a"));
    let facts = texts(&view, &UiState::new(), &subject);
    assert!(facts.contains(&"branch: none named by a listing".to_owned()));
    assert!(
        facts.contains(&"recorded worktree: observed-wt · branch observed-branch".to_owned()),
        "{facts:#?}"
    );
    let (_, shown) = overlay_lines(&scene, waiting_row(), 'I');
    assert!(
        shown.iter().any(|line| line.contains("observed-branch")),
        "{}",
        shown.join("\n")
    );
}

#[test]
fn a_short_pane_counts_the_agent_lines_it_hides_and_i_shows_them_all() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    // REWRITTEN (Arc 17 slice 6; was
    // `a_short_pane_counts_the_agent_facts_it_hides_and_i_shows_them_all`): the pane's lines are
    // its curated `status` section, the badges in words last; a frame too short for them counts
    // the ones it hides, and `I` still holds the badges fact.
    let scene = Scene::new(badged());
    let view = scene.view();
    let subject = InfoSubject::Card(id("wait-a"));
    let every = texts(&view, &UiState::new(), &subject);
    let badges_fact = every
        .iter()
        .find(|line| line.starts_with("badges: "))
        .cloned()
        .unwrap_or_default();
    assert!(
        badges_fact.starts_with("badges: contested: 3, 9"),
        "{badges_fact}"
    );

    // Tall: every line, no overflow. Short: the same frame, fewer rows.
    let tall = short_detail(&scene, waiting_row(), 40);
    assert_eq!(tall.overflow, None);
    let pane: Vec<String> = tall
        .fact_lines
        .iter()
        .map(|line| line.text().to_owned())
        .collect();
    // The ledger block (ADR-0051, slice 4) follows the status section after one blank line; a
    // frame too short for the pane hides the lines from the end, so the last line is the ledger's.
    let badges = pane
        .iter()
        .take_while(|line| !line.is_empty())
        .last()
        .cloned()
        .unwrap_or_default();
    let last = pane.last().cloned().unwrap_or_default();
    assert!(
        badges.starts_with(&kv("badges", "contested: 3, 9")),
        "the status section's last line is the badges in words: {pane:#?}"
    );
    let height = 10;
    let detail = short_detail(&scene, waiting_row(), height);
    let Some(overflow) = detail.overflow else {
        panic!("a {height}-row frame cannot hold every line");
    };
    assert_eq!(overflow.route, FullFactsRoute::AgentInfoKey);
    assert_eq!(overflow.clipped_lines, 0);
    // The count never includes a blank spacer (`fit_facts`: "never a blank between sections"); the
    // ledger block's own spacer is among the hidden lines now.
    let hidden_blanks = pane[detail.fact_lines.len()..]
        .iter()
        .filter(|line| line.is_empty())
        .count();
    assert_eq!(
        usize::from(overflow.hidden_lines) + hidden_blanks + detail.fact_lines.len(),
        pane.len()
    );
    assert!(
        !detail.fact_lines.iter().any(|line| line.text() == last),
        "the pane's last line is not drawn"
    );
    let ui = selected(waiting_row(), WIDE, height);
    let buffer = draw_buffer(WIDE, height, &view, &ui);
    let last_fact_row = detail.facts.y + detail.facts.height - 1;
    assert_eq!(
        text(&buffer, DETAIL_X, last_fact_row, DETAIL_WIDTH),
        format!("… {} more — I shows them all", overflow.hidden_lines)
    );
    assert!(
        !detail.action_zones.is_empty(),
        "the actions keep their rows"
    );

    let (overlay, shown) = overlay_lines(&scene, waiting_row(), 'I');
    assert_eq!(
        overlay,
        Overlay::Info {
            subject,
            scroll: 0,
            back: None
        }
    );
    assert!(
        shown.contains(&badges_fact),
        "the I overlay holds the badges line:\n{}",
        shown.join("\n")
    );
}

#[test]
fn a_short_pane_counts_the_project_lines_it_hides_and_i_shows_them_all() {
    // REWRITTEN (Arc 17 slice 6; was
    // `a_short_pane_counts_the_project_facts_it_hides_and_i_shows_them_all`): the pane's last
    // line is the attention counts, which a short frame hides and counts; the agents-by-state
    // fact is `i`'s.
    let scene = Scene::new(badged());
    let view = scene.view();
    let subject = InfoSubject::Crypt(crypt_id(REPO));
    let every = texts(&view, &UiState::new(), &subject);
    let agents = every.last().cloned().unwrap_or_default();
    assert!(agents.starts_with("agents: "), "{agents}");
    let attention = pane_texts(&scene, Selection::Crypt(crypt_id(REPO)), WIDE, 40)
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(attention.starts_with(&kv("attention", "")), "{attention}");

    let height = 8;
    let detail = short_detail(&scene, Selection::Crypt(crypt_id(REPO)), height);
    let Some(overflow) = detail.overflow else {
        panic!("a {height}-row frame cannot hold every line");
    };
    assert_eq!(overflow.route, FullFactsRoute::InfoKey);
    assert!(
        !detail
            .fact_lines
            .iter()
            .any(|line| line.text() == attention)
    );
    let ui = selected(Selection::Crypt(crypt_id(REPO)), WIDE, height);
    let buffer = draw_buffer(WIDE, height, &view, &ui);
    assert_eq!(
        text(
            &buffer,
            DETAIL_X,
            detail.facts.y + detail.facts.height - 1,
            DETAIL_WIDTH
        ),
        format!("… {} more — i shows them all", overflow.count())
    );

    let (overlay, shown) = overlay_lines(&scene, Selection::Crypt(crypt_id(REPO)), 'i');
    assert_eq!(
        overlay,
        Overlay::Info {
            subject,
            scroll: 0,
            back: None
        }
    );
    assert!(
        shown.contains(&agents),
        "the i overlay holds the agents line:\n{}",
        shown.join("\n")
    );
}

#[test]
fn a_fact_drawn_clipped_is_counted_and_the_overlay_wraps_it_whole() {
    // EDITED (Arc 17 slice 6): a worktree's pane no longer draws its path (an internal,
    // `i`'s), so the long path is the project's, whose pane draws it on its `path` line.
    let long = format!("/w/{}TAIL", "deep/".repeat(30));
    let mut derived = estate();
    derived.crypts[0].id = CryptId::new(PathBuf::from(&long));
    let scene = Scene::new(derived);
    let view = scene.view();
    let selection = Selection::Crypt(CryptId::new(PathBuf::from(&long)));
    let detail = short_detail(&scene, selection.clone(), 40);
    let Some(overflow) = detail.overflow else {
        panic!("a path wider than the pane is drawn clipped, so counted");
    };
    assert_eq!(overflow.hidden_lines, 0, "every line has a row");
    assert_eq!(overflow.clipped_lines, 1, "the path line is cut");
    let ui = selected(selection.clone(), WIDE, 40);
    let buffer = draw_buffer(WIDE, 40, &view, &ui);
    assert_eq!(
        text(
            &buffer,
            DETAIL_X,
            detail.facts.y + detail.facts.height - 1,
            DETAIL_WIDTH
        ),
        "… 1 more — i shows them all"
    );
    let path_row = text(&buffer, DETAIL_X, detail.facts.y + 1, DETAIL_WIDTH);
    assert!(
        path_row.starts_with(&kv("path", "/w/deep/"))
            && path_row.ends_with('…')
            && !path_row.contains("TAIL"),
        "{path_row}"
    );

    let (_, shown) = overlay_lines(&scene, selection, 'i');
    assert!(
        shown.iter().any(|line| line.contains("TAIL")),
        "the overlay wraps the path to its last character:\n{}",
        shown.join("\n")
    );
}

#[test]
fn a_tall_agent_pane_reserves_the_rows_below_its_actions_for_the_preview_and_others_do_not() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    // EDITED (Arc 17 slice 6): the agent's pane is five lines now, so the frame with
    // fewer than four rows left below its actions is 12 rows tall (was 16).
    // EDITED (Arc 17 slice 6 visual pass): one blank line separates the actions from the preview,
    // whose first row is its rule line, as the toy draws it.
    let scene = Scene::new(estate());
    let agent = short_detail(&scene, waiting_row(), 40);
    let Some(preview) = agent.preview else {
        panic!("a tall agent pane has room for the preview");
    };
    assert_eq!(preview.y, agent.actions.y + agent.actions.height + 1);
    let worktree = short_detail(&scene, Selection::Chamber(chamber_id(FEAT)), 40);
    assert_eq!(worktree.preview, None, "only an agent has a preview");
    let tight = short_detail(&scene, waiting_row(), 12);
    assert!(
        tight.area.y + tight.area.height - 1 - (tight.actions.y + tight.actions.height) < 4,
        "test setup: fewer than four rows left inside the box: {tight:#?}"
    );
    assert_eq!(tight.preview, None, "fewer than four rows left: no preview");
}

// ---------------------------------------------------------------------------------------------
// Slice 4: the preview area and its display policy (ADR-0034)
// ---------------------------------------------------------------------------------------------

use agentlemancer_core::preview::{PanePreview, PreviewFailure, PreviewReading};
use agentlemancer_ui::render::{preview_row, preview_target};

/// The Busy agent on pane 7 (`busy-1`), whose tick was accepted at `accepted` ms; the scene's
/// frame is drawn at 6000 ms.
fn previewing(accepted: u64, preview: Option<PreviewReading>) -> CockpitFacts {
    CockpitFacts {
        preview,
        accepted_at: Some(at(accepted)),
        ..CockpitFacts::EMPTY
    }
}

/// A reading of `busy-1`'s pane 7, started at 5000 ms.
fn read_of_pane_7(rows: &[&str]) -> PreviewReading {
    PreviewReading::Read(PanePreview {
        card: id("busy-1"),
        pane: PaneId::new(7),
        read_at: at(5_000),
        rows: rows
            .iter()
            .map(|row| InertText::from_untrusted(row))
            .collect(),
    })
}

/// The frame drawn with `busy-1` selected (its Working attention row, [`busy_row`]) and
/// `facts` lent, at `width` × `height`.
fn preview_frame(facts: &CockpitFacts, width: u16, height: u16) -> Vec<String> {
    let scene = Scene::new(estate());
    let view = UiView {
        cockpit: facts,
        ..scene.view()
    };
    let ui = selected(busy_row(), width, height);
    lines(&draw_buffer(width, height, &view, &ui))
}

/// The detail pane's own text on every line, inside its box's two borders, of a [`WIDE`] frame.
fn detail_text(frame: &[String]) -> Vec<String> {
    frame
        .iter()
        .map(|line| {
            line.chars()
                .skip(usize::from(DETAIL_X))
                .take(usize::from(DETAIL_WIDTH))
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn inert_row(text: &str) -> InertText {
    InertText::from_untrusted(text)
}

#[test]
fn every_residue_class_is_shown_as_its_placeholder_in_the_preview() {
    for (raw, placeholder) in [
        ('\u{2028}', "<U+2028>"),
        ('\u{2029}', "<U+2029>"),
        ('\u{200C}', "<U+200C>"),
        ('\u{200D}', "<U+200D>"),
        ('\u{2060}', "<U+2060>"),
        ('\u{2064}', "<U+2064>"),
        ('\u{034F}', "<U+034F>"),
        ('\u{00AD}', "<U+00AD>"),
        ('\u{180E}', "<U+180E>"),
        ('\u{FE0F}', "<U+FE0F>"),
        ('\u{E0100}', "<U+E0100>"),
        ('\u{1F3FB}', "<U+1F3FB>"),
        ('\u{E0041}', "<U+E0041>"),
        ('\u{E007F}', "<U+E007F>"),
        ('\t', "<U+0009>"),
    ] {
        let shown = preview_row(&inert_row(&format!("a{raw}b")), 200);
        assert_eq!(shown, format!("a{placeholder}b"), "{:04X}", u32::from(raw));
    }
    // Emoji joined by ZWJ show as their parts with the joiner between them.
    assert_eq!(
        preview_row(&inert_row("\u{1F468}\u{200D}\u{1F469}"), 200),
        "\u{1F468}<U+200D>\u{1F469}"
    );
}

#[test]
fn a_combining_run_keeps_two_marks_and_shows_every_further_one() {
    let row = format!("e{}", "\u{0301}".repeat(30));
    let shown = preview_row(&inert_row(&row), 1_000);
    assert_eq!(shown, format!("e\u{0301}\u{0301}{}", "<U+0301>".repeat(28)));
    // Two stacked marks, enough for Vietnamese, stay as written.
    let vietnamese = "Vie\u{0323}\u{0302}t";
    assert_eq!(preview_row(&inert_row(vietnamese), 100), vietnamese);
    // A mark with no base before it on the row would join whatever lies to its left.
    assert_eq!(preview_row(&inert_row("\u{0301}x"), 100), "<U+0301>x");
}

#[test]
fn a_row_wider_than_the_pane_is_clipped_with_the_mark_in_its_last_cell_never_wrapped() {
    let shown = preview_row(&inert_row("0123456789abcdef"), 10);
    assert_eq!(shown, "012345678…");
    assert_eq!(preview_row(&inert_row("short"), 10), "short");
    // Placeholders count toward the width like any other cell.
    assert_eq!(preview_row(&inert_row("ab\u{2028}cdefgh"), 6), "ab<U+…");
    // `get-text` keeps a row's trailing blank cells: a cut made only of blanks hides no text.
    assert_eq!(preview_row(&inert_row("0123456   "), 8), "0123456");
    assert_eq!(preview_row(&inert_row("012345678   "), 8), "0123456…");

    let long = "x".repeat(300);
    let frame = preview_frame(
        &previewing(5_000, Some(read_of_pane_7(&[&long, "tail"]))),
        WIDE,
        40,
    );
    let detail = detail_text(&frame);
    let Some(row) = detail.iter().position(|line| line.starts_with("xxx")) else {
        panic!("the long row is drawn: {frame:#?}");
    };
    assert_eq!(
        detail[row].chars().count(),
        78,
        "clipped at the pane's 78 cells"
    );
    assert!(detail[row].ends_with('…'));
    assert_eq!(
        detail[row + 1],
        "tail",
        "the next row is the next read row, not a wrap"
    );
}

#[test]
fn the_preview_draws_the_last_rows_under_its_header_and_nothing_spills_out_of_its_cells() {
    let rows: Vec<String> = (0..60).map(|n| format!("row {n:02}")).collect();
    let mut hostile: Vec<&str> = rows.iter().map(String::as_str).collect();
    let residue =
        "z\u{2028}\u{2029}\u{200D}\u{E0041}e\u{0301}\u{0301}\u{0301}\u{0301} \u{1b}[2J\u{9b}";
    hostile.push(residue);
    let facts = previewing(5_000, Some(read_of_pane_7(&hostile)));
    let frame = preview_frame(&facts, WIDE, 40);
    let text = frame.join("\n");

    assert!(text.contains("Preview · pane 7 · read 1s ago"), "{text}");
    assert!(text.contains("row 59"), "the tail is drawn: {text}");
    assert!(!text.contains("row 00"), "never the head: {text}");
    for raw in [
        '\u{2028}',
        '\u{2029}',
        '\u{200D}',
        '\u{E0041}',
        '\u{1b}',
        '\u{9b}',
    ] {
        assert!(
            !text.contains(raw),
            "{:04X} is never drawn raw",
            u32::from(raw)
        );
    }
    assert!(text.contains("<U+2028><U+2029><U+200D><U+E0041>"), "{text}");
    assert!(text.contains("<U+0301><U+0301>"), "{text}");

    // The list column is cell for cell the frame drawn with no preview at all.
    let bare = preview_frame(&CockpitFacts::EMPTY, WIDE, 40);
    let list = |frame: &[String]| -> Vec<String> {
        frame
            .iter()
            .map(|line| {
                line.chars()
                    .take(80)
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    };
    assert_eq!(list(&frame), list(&bare));
}

#[test]
fn each_failed_read_replaces_the_rows_with_its_fixed_label() {
    // EDITED (Arc 20 slice 5, ADR-0052): the fixed label is now the tail of the
    // status line `preview unavailable · <label>` (`preview unavailable` is named as a
    // status); the line is still compared whole, and still carries nothing the pane held.
    for (why, label) in [
        (PreviewFailure::NotReadable, "pane 7 not readable"),
        (PreviewFailure::TimedOut, "pane 7 read timed out"),
        (PreviewFailure::MuxUnavailable, "wezterm could not be run"),
        (PreviewFailure::NotText, "pane 7 did not return text"),
        (
            PreviewFailure::LaneStopped,
            "preview stopped — restart agentlemancer",
        ),
    ] {
        let failed = PreviewReading::Failed {
            card: id("busy-1"),
            pane: PaneId::new(7),
            at: at(5_500),
            why,
        };
        let frame = preview_frame(&previewing(5_000, Some(failed)), WIDE, 40);
        let detail = detail_text(&frame);
        let line = format!("preview unavailable · {label}");
        assert!(detail.contains(&line), "{why:?}: {frame:#?}");
    }
}

#[test]
fn a_reading_of_another_identity_is_never_drawn() {
    let other = PreviewReading::Read(PanePreview {
        card: id("wait-a"),
        pane: PaneId::new(7),
        read_at: at(5_000),
        rows: vec![InertText::from_untrusted("someone else's row")],
    });
    let frame = preview_frame(&previewing(5_000, Some(other)), WIDE, 40);
    let text = frame.join("\n");
    assert!(!text.contains("someone else's row"), "{text}");
    assert!(text.contains("waiting for the first read"), "{text}");
}

#[test]
fn a_stale_list_pauses_the_preview_and_drops_its_rows() {
    let facts = previewing(3_000, Some(read_of_pane_7(&["old row"])));
    let frame = preview_frame(&facts, WIDE, 40);
    let text = frame.join("\n");
    assert!(
        text.contains("preview stale · the list last refreshed 3s ago"),
        "{text}"
    );
    assert!(!text.contains("old row"), "{text}");
}

#[test]
fn a_closed_gate_says_why_and_plans_no_read() {
    // REWRITTEN (Arc 17, R6): the Busy and the Waiting agent are selected as their
    // section rows; the Dead one stays a quiet row under its worktree.
    // EDITED (Arc 17 slice 6): the agent's pane is five lines inside a box, so the
    // frame with no room for the preview is 12 rows tall (was 16).
    let scene = Scene::new(estate());
    let fresh = previewing(5_000, None);
    let view = UiView {
        cockpit: &fresh,
        ..scene.view()
    };
    let plan = |selection: Selection, width: u16, height: u16| {
        let ui = selected(selection, width, height);
        preview_target(&view, &layout(&view, &ui, width, height))
    };
    let Some(target) = plan(busy_row(), WIDE, 40) else {
        panic!("a fresh, alive agent with room is read");
    };
    assert_eq!(target.pane.pane(), PaneId::new(7));
    assert_eq!(
        target.verified_at,
        at(5_000),
        "the permit is the tick's, not the frame's"
    );
    assert_eq!(plan(busy_row(), 119, 40), None, "M draws no detail pane");
    assert_eq!(plan(busy_row(), WIDE, 12), None, "no room");
    assert_eq!(plan(Selection::Card(id("dead-c")), WIDE, 40), None, "Dead");
    assert_eq!(plan(waiting_row(), WIDE, 40), None, "no pane");
    assert_eq!(
        plan(Selection::Chamber(chamber_id(FEAT)), WIDE, 40),
        None,
        "not an agent"
    );

    let stale = previewing(3_500, None);
    let stale_view = UiView {
        cockpit: &stale,
        ..scene.view()
    };
    let ui = selected(busy_row(), WIDE, 40);
    assert_eq!(
        preview_target(&stale_view, &layout(&stale_view, &ui, WIDE, 40)),
        None,
        "a tick accepted 2500 ms before the frame"
    );
    let mut covered = selected(busy_row(), WIDE, 40);
    assert!(matches!(
        handle_key(key('I'), &mut covered, &view),
        KeyOutcome::Handled
    ));
    assert_eq!(
        preview_target(&view, &layout(&view, &covered, WIDE, 40)),
        None,
        "under an overlay"
    );

    let alive = preview_frame(&fresh, WIDE, 40);
    assert!(
        alive.iter().all(|line| !line.contains("no verified pane")),
        "{alive:#?}"
    );
    let say = |selection: Selection, height: u16| {
        let ui = selected(selection, WIDE, height);
        lines(&draw_buffer(WIDE, height, &view, &ui)).join("\n")
    };
    assert!(say(Selection::Card(id("dead-c")), 40).contains("no verified pane"));
    assert!(say(waiting_row(), 40).contains("no verified pane"));
    let short = say(busy_row(), 12);
    assert!(short.contains("Preview needs more room"), "{short}");
}

// ---------------------------------------------------------------------------------------------
// Slice 6: the PR and checks lines, the overlay's GitHub line, and the PR planner (R15, R25)
// ---------------------------------------------------------------------------------------------

use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::git_facts::{BranchName, Oid, PushedRemote, RemoteName};
use agentlemancer_core::github::{
    AnswerKey, BranchEpochs, CheckCounts, Checks, GhUnknown, GithubFacts, GithubHost,
    MergeProgress, PrAnswer, PrFacts, PrNumber, PrState, PullRequest, RateReading, ReviewState,
    RollupState,
};
use agentlemancer_ui::render::planned_pr_rows;

const LOCAL_TIP: &str = "1111111111111111111111111111111111111111";
const PR_TIP: &str = "2222222222222222222222222222222222222222";

fn oid(text: &str) -> Oid {
    match Oid::parse(text) {
        Some(oid) => oid,
        None => panic!("{text} is a full id"),
    }
}

/// The estate with `FEAT` listed on branch `feat`, its `HEAD` at `LOCAL_TIP` and `origin/feat`
/// beside it: a row the planner may ask about.
fn listed_estate(head: &GitAnswer<Option<Oid>>) -> Derived {
    let mut derived = estate();
    for crypt in &mut derived.crypts {
        for row in &mut crypt.chambers {
            if row.id == chamber_id(FEAT) {
                row.branch = Some(BranchName::new("feat".to_owned()));
                row.listing = ListingProvenance::Fresh { sampled: at(1_000) };
                row.head = head.clone();
                row.location = GitAnswer::known(
                    agentlemancer_core::domain::Location::Pushed(vec![PushedRemote {
                        remote: RemoteName::new("origin".to_owned()),
                        tip: oid(LOCAL_TIP),
                        ahead_behind: GitAnswer::NotAsked,
                    }]),
                    at(1_000),
                );
            }
        }
    }
    derived
}

fn feat_key() -> AnswerKey {
    AnswerKey {
        crypt: crypt_id(REPO),
        chamber: chamber_id(FEAT),
        branch: BranchName::new("feat".to_owned()),
    }
}

/// Cockpit facts holding `answer` for `FEAT`'s `feat`, the epochs `derived` gives, and `rate`.
fn github_facts(derived: &Derived, answer: PrAnswer, rate: Option<RateReading>) -> CockpitFacts {
    let mut epochs = BranchEpochs::new();
    epochs.observe(derived);
    let epoch = epochs.map()[&chamber_id(FEAT)];
    let mut github = GithubFacts::NONE;
    github.answers.insert(feat_key(), (answer, epoch));
    if let Some(rate) = rate {
        github.last_calls.insert(rate.host.clone(), rate);
    }
    CockpitFacts {
        github: Some(github),
        epochs: Some(epochs),
        ..CockpitFacts::EMPTY
    }
}

fn pull_request(state: PrState, checks: Checks) -> PrAnswer {
    PrAnswer::Known {
        value: PrFacts::PullRequest(PullRequest {
            number: PrNumber::new(12),
            state,
            draft: true,
            url: InertText::from_untrusted("https://github.com/o/r/pull/12"),
            head_oid: Some(oid(PR_TIP)),
            checks,
            review: ReviewState::NoneYet,
            merge: MergeProgress::Open,
        }),
        learned: at(2_000),
    }
}

/// `FEAT`'s fact lines from `PR` on, under `facts`.
fn pr_and_after(scene: &Scene, facts: &CockpitFacts) -> Vec<String> {
    let view = UiView {
        cockpit: facts,
        ..scene.view()
    };
    let ui = selected(Selection::Chamber(chamber_id(FEAT)), 120, 40);
    let all = texts(&view, &ui, &InfoSubject::Chamber(chamber_id(FEAT)));
    let first = info_lines(
        &view,
        agentlemancer_ui::Glyphs::default(),
        &chamber_id(FEAT),
    )
    .len();
    all[first..].to_vec()
}

#[test]
fn a_known_pull_request_draws_its_state_checks_commit_and_age() {
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let merged = PrState::Merged {
        at: Timestamp::new(1_792_141_200_000),
    };
    let checks = Checks::Rollup {
        state: RollupState::Failure,
        counts: CheckCounts {
            passed: 1,
            failed: 2,
            pending: 0,
            skipped: 0,
            unrecognized: 1,
            total: 5,
        },
    };
    let facts = github_facts(&derived, pull_request(merged, checks), None);
    let scene = Scene::new(derived);
    let lines = pr_and_after(&scene, &facts);
    assert_eq!(
        lines[..2],
        [
            "PR #12 merged 2026-10-16 09:00 UTC · draft · https://github.com/o/r/pull/12 · 4s ago"
                .to_owned(),
            "checks: FAILURE · 1 passed · 2 failed · 1 in a state agentlemancer does not know of 5 · \
             on 222222222222 · local tip differs (last commit before the merge)"
                .to_owned(),
        ]
    );
    // EDITED (Arc 17 slice 6): the cells' words follow the PR facts in `i`.
    assert_eq!(lines[2], "cells: PR #12 merged");
    assert_eq!(lines[3], "hidden: no", "the worktree's other facts follow");
}

#[test]
fn no_checks_is_not_zero_checks_and_an_unknown_local_tip_says_so() {
    let derived = listed_estate(&GitAnswer::NotAsked);
    let none = github_facts(&derived, pull_request(PrState::Open, Checks::None), None);
    let zero = github_facts(
        &derived,
        pull_request(
            PrState::Open,
            Checks::Rollup {
                state: RollupState::Success,
                counts: CheckCounts::default(),
            },
        ),
        None,
    );
    let scene = Scene::new(derived);
    assert_eq!(
        pr_and_after(&scene, &none)[1],
        "checks: no checks · on 222222222222 · local tip Unknown"
    );
    assert_eq!(
        pr_and_after(&scene, &zero)[1],
        "checks: SUCCESS · none grouped of 0 · on 222222222222 · local tip Unknown"
    );
}

#[test]
fn no_pr_unknown_off_and_not_asked_read_fixed_words_with_no_checks_line() {
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let cases = [
        (
            PrAnswer::Known {
                value: PrFacts::NoPullRequest,
                learned: at(5_000),
            },
            "PR: no PR · 1s ago".to_owned(),
        ),
        (
            PrAnswer::Unknown(GhUnknown::NotLoggedIn),
            "PR: Unknown — gh is not logged in".to_owned(),
        ),
        (
            PrAnswer::Unknown(GhUnknown::NotGitHub {
                remote: RemoteName::new("lan\u{1b}[31m".to_owned()),
                host: InertText::from_untrusted("git.example\u{7}"),
            }),
            format!(
                "PR: Unknown — push remote `{}` is on {} (not github.com or a `[github] hosts` \
                 entry)",
                InertText::from_untrusted("lan\u{1b}[31m").as_str(),
                InertText::from_untrusted("git.example\u{7}").as_str()
            ),
        ),
    ];
    for (answer, line) in cases {
        let facts = github_facts(&derived, answer, None);
        let scene = Scene::new(derived.clone());
        let after = pr_and_after(&scene, &facts);
        assert_eq!(after[0], line);
        // EDITED (Arc 17 slice 6): the cells' words follow the PR line in `i`.
        assert!(after[1].starts_with("cells: "), "{after:#?}");
        assert_eq!(after[2], "hidden: no", "no checks line without a known PR");
        assert!(!after[0].contains('\u{1b}') && !after[0].contains('\u{7}'));
    }
    let scene = Scene::new(derived.clone());
    let off = CockpitFacts {
        github: Some(GithubFacts {
            pull_requests: false,
            ..GithubFacts::NONE
        }),
        ..CockpitFacts::EMPTY
    };
    assert_eq!(
        pr_and_after(&scene, &off)[0],
        "PR: off (config.toml [github] pull_requests = false)"
    );
    assert_eq!(
        pr_and_after(&scene, &CockpitFacts::EMPTY)[0],
        "PR: not asked yet"
    );
}

#[test]
fn the_overlay_alone_adds_what_reaching_github_cost() {
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let rate = RateReading {
        host: GithubHost::github_com(),
        at: at(4_000),
        cost: 2,
        remaining: 4_811,
        limit: 5_000,
        reset_at: Timestamp::new(1_792_141_200_000),
    };
    let called = github_facts(
        &derived,
        PrAnswer::Unknown(GhUnknown::Unreachable),
        Some(rate),
    );
    let uncalled = github_facts(&derived, PrAnswer::Unknown(GhUnknown::Unreachable), None);
    // ADR-0048: each GitHub host's own window, the Enterprise host's named, github.com's line
    // unchanged beside it.
    let mut both = called.clone();
    if let Some(github) = both.github.as_mut() {
        let enterprise = match GithubHost::parse("ghe.example.com") {
            Ok(host) => host,
            Err(refusal) => panic!("a bare hostname: {refusal:?}"),
        };
        github.last_calls.insert(
            enterprise.clone(),
            RateReading {
                host: enterprise,
                at: at(5_000),
                cost: 1,
                remaining: 50,
                limit: 5_000,
                reset_at: Timestamp::new(1_792_141_200_000),
            },
        );
    }
    let off = CockpitFacts {
        github: Some(GithubFacts {
            pull_requests: false,
            ..GithubFacts::NONE
        }),
        ..CockpitFacts::EMPTY
    };
    let scene = Scene::new(derived);
    for (facts, line) in [
        (
            &called,
            "GitHub: last call 2s ago · cost 2 points · 4811 of 5000 left",
        ),
        (&uncalled, "GitHub: no call yet"),
        (
            &both,
            "GitHub: last call 2s ago · cost 2 points · 4811 of 5000 left",
        ),
        (
            &both,
            "GitHub ghe.example.com: last call 1s ago · cost 1 points · 50 of 5000 left",
        ),
        (&off, "GitHub: off"),
    ] {
        let view = UiView {
            cockpit: facts,
            ..scene.view()
        };
        let mut ui = selected(Selection::Chamber(chamber_id(FEAT)), 120, 60);
        assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
        let shown = lines(&draw_buffer(120, 60, &view, &ui));
        assert!(
            shown.iter().any(|shown| shown == line),
            "{line}:\n{}",
            shown.join("\n")
        );
        let pane = texts(
            &view,
            &selected(Selection::Chamber(chamber_id(FEAT)), 120, 40),
            &InfoSubject::Chamber(chamber_id(FEAT)),
        );
        assert!(
            pane.iter().all(|fact| !fact.starts_with("GitHub:")),
            "the detail pane has no GitHub line: {pane:#?}"
        );
    }
}

/// The branches `ask` names, per project, in order.
fn asked(ask: &agentlemancer_core::github::GhAsk) -> Vec<(CryptId, Vec<String>)> {
    ask.repos
        .iter()
        .map(|repo| {
            (
                repo.crypt.clone(),
                repo.branches
                    .iter()
                    .map(|branch| branch.branch.as_str().to_owned())
                    .collect(),
            )
        })
        .collect()
}

/// Arc 17 R9 (ADR-0035 amends ADR-0034): the drawn `PR:` line's worktree is asked first, with its
/// tips; and every visible worktree row is asked beside it.
#[test]
fn the_drawn_pr_line_is_asked_first_with_its_tips() {
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let facts = github_facts(&derived, PrAnswer::NotAsked, None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let feat = selected(Selection::Chamber(chamber_id(FEAT)), 120, 40);
    let drawn = planned_pr_rows(&view, &feat, &layout(&view, &feat, 120, 40));
    assert_eq!(
        asked(&drawn),
        [(crypt_id(REPO), vec!["feat".to_owned()])],
        "once, though both its PR line and its row are drawn; the main checkout has no listed \
         branch here"
    );
    assert_eq!(
        drawn.repos[0].branches[0].tips.local,
        agentlemancer_core::github::Observed::Seen(oid(LOCAL_TIP))
    );
}

/// R9: the visible worktree rows are asked in every band — S (the 40-column sidebar included),
/// M with the detail pane and without — whatever is selected, and a row the list does not draw is
/// not asked. (Before Arc 17 the sidebar, an agent or a project selection and a clipped `PR:`
/// line asked nothing.)
#[test]
fn every_band_asks_the_visible_worktree_rows_and_only_those() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row, so
    // the agent cases select a row that is drawn.
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let facts = github_facts(&derived, PrAnswer::NotAsked, None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let ask = |ui: &UiState, width: u16, height: u16| {
        planned_pr_rows(&view, ui, &layout(&view, ui, width, height))
    };
    let feat_asked = [(crypt_id(REPO), vec!["feat".to_owned()])];
    let mut sidebar = UiState::new();
    sidebar.set_frame_size(40, 30);
    assert_eq!(
        asked(&ask(&sidebar, 40, 30)),
        feat_asked,
        "the 40-column sidebar, nothing selected, no overlay"
    );
    for (selection, width, height) in [
        (Selection::Chamber(chamber_id(FEAT)), 40, 30),
        (Selection::Chamber(chamber_id(FEAT)), 79, 40),
        (waiting_row(), 92, 40),
        (Selection::Crypt(crypt_id(REPO)), 100, 40),
        (Selection::Chamber(chamber_id(FEAT)), 120, 10),
        (waiting_row(), 120, 40),
        (Selection::Crypt(crypt_id(REPO)), 187, 42),
    ] {
        assert_eq!(
            asked(&ask(
                &selected(selection.clone(), width, height),
                width,
                height
            )),
            feat_asked,
            "{selection:?} at {width}×{height}"
        );
    }

    // With an agent selected (no `PR:` line anywhere), `feat` is asked exactly while its row is
    // drawn whole: in every band, from too short a frame to a tall one.
    for width in [40, 92, 161] {
        let (mut drawn, mut undrawn) = (0, 0);
        for height in 1..=30 {
            let ui = selected(waiting_row(), width, height);
            let frame = layout(&view, &ui, width, height);
            let row_drawn = frame.list_rows.iter().any(|row| {
                matches!(row, Row::ChamberRow { chamber, .. } if *chamber == chamber_id(FEAT))
            });
            let planned = planned_pr_rows(&view, &ui, &frame);
            if row_drawn {
                drawn += 1;
                assert_eq!(asked(&planned), feat_asked, "{width}×{height}");
            } else {
                undrawn += 1;
                assert!(planned.repos.is_empty(), "{width}×{height}: {planned:?}");
            }
        }
        assert!(
            drawn > 0 && undrawn > 0,
            "{width}: both sides of the fixture"
        );
    }
}

/// R9: one `RepoAsk` per project, in list order — the drawn `PR:` line's project first.
#[test]
fn each_project_with_a_visible_worktree_row_gets_its_own_ask() {
    let mut derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    for crypt in &mut derived.crypts {
        for row in &mut crypt.chambers {
            if row.id == chamber_id(TOPO) {
                row.branch = Some(BranchName::new("main".to_owned()));
                row.listing = ListingProvenance::Fresh { sampled: at(1_000) };
            }
        }
    }
    let facts = github_facts(&derived, PrAnswer::NotAsked, None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let ask = |ui: &UiState, width: u16, height: u16| {
        asked(&planned_pr_rows(
            &view,
            ui,
            &layout(&view, ui, width, height),
        ))
    };
    let mut sidebar = UiState::new();
    sidebar.set_frame_size(40, 30);
    let in_list_order = vec![
        (crypt_id(REPO), vec!["feat".to_owned()]),
        (crypt_id(TOPO), vec!["main".to_owned()]),
    ];
    assert_eq!(ask(&sidebar, 40, 30), in_list_order);
    // With the curated detail drawn and TOPO's main checkout selected, its drawn `PR:` line's
    // project comes first.
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"): at 132, the curated detail L drew at 120; at 124
    // the short form draws no `PR:` line, so the ask stays in list order.
    let topo = selected(Selection::Chamber(chamber_id(TOPO)), 132, 40);
    assert_eq!(
        ask(&topo, 132, 40),
        vec![
            (crypt_id(TOPO), vec!["main".to_owned()]),
            (crypt_id(REPO), vec!["feat".to_owned()]),
        ]
    );
    let short = selected(Selection::Chamber(chamber_id(TOPO)), 124, 40);
    assert_eq!(ask(&short, 124, 40), in_list_order);
    // The lane off asks nothing, in the sidebar too.
    let off = CockpitFacts {
        github: Some(GithubFacts {
            pull_requests: false,
            ..GithubFacts::NONE
        }),
        ..facts.clone()
    };
    let view = UiView {
        cockpit: &off,
        ..scene.view()
    };
    for (ui, width, height) in [(&sidebar, 40, 30), (&topo, 132, 40)] {
        assert!(
            planned_pr_rows(&view, ui, &layout(&view, ui, width, height))
                .repos
                .is_empty(),
            "off at {width}×{height}"
        );
    }
}

/// R9: an overlay that covers the list asks only for what it draws — the `i` overlay's `PR:` line
/// while its window shows it, and nothing for the rows beneath.
#[test]
fn an_overlay_over_the_list_asks_only_for_what_it_draws() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    let facts = github_facts(&derived, PrAnswer::NotAsked, None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let ask = |ui: &UiState, width: u16, height: u16| {
        planned_pr_rows(&view, ui, &layout(&view, ui, width, height))
    };
    // The help overlay over a list that draws `feat`'s row: nothing.
    let mut help = selected(Selection::Chamber(chamber_id(FEAT)), 92, 40);
    assert!(
        !ask(&help, 92, 40).repos.is_empty(),
        "the control: the row is asked"
    );
    assert_eq!(handle_key(key('?'), &mut help, &view), KeyOutcome::Handled);
    assert_eq!(
        ask(&help, 92, 40),
        agentlemancer_core::github::GhAsk::default()
    );
    // The agent's `I` overlay draws no `PR:` line: nothing.
    let mut agent = selected(waiting_row(), 92, 40);
    assert_eq!(handle_key(key('I'), &mut agent, &view), KeyOutcome::Handled);
    assert!(
        matches!(
            agent.overlay(),
            Overlay::Info {
                subject: InfoSubject::Card(_),
                ..
            }
        ),
        "{:?}",
        agent.overlay()
    );
    assert_eq!(
        ask(&agent, 92, 40),
        agentlemancer_core::github::GhAsk::default()
    );

    // The `i` overlay on the worktree in a short frame: asked only while its window shows the
    // PR line.
    let mut overlay = selected(Selection::Chamber(chamber_id(FEAT)), 79, 9);
    assert_eq!(
        handle_key(key('i'), &mut overlay, &view),
        KeyOutcome::Handled
    );
    assert!(
        ask(&overlay, 79, 9).repos.is_empty(),
        "scrolled to the top, the PR line is below the window"
    );
    let mut seen = false;
    for _ in 0..40 {
        let _ = handle_key(key('j'), &mut overlay, &view);
        let planned = ask(&overlay, 79, 9);
        if !planned.repos.is_empty() {
            assert_eq!(asked(&planned), [(crypt_id(REPO), vec!["feat".to_owned()])]);
            seen = true;
            break;
        }
    }
    assert!(
        seen,
        "scrolled down, the PR line is in the window and asked"
    );
    for _ in 0..40 {
        let _ = handle_key(key('j'), &mut overlay, &view);
    }
    assert!(
        ask(&overlay, 79, 9).repos.is_empty(),
        "scrolled past it to the end, it is not drawn again"
    );
}

// ---------------------------------------------------------------------------------------------
// Slice 2 r2: one layout per state, drawn from the frame's actual area; emoji at the list column
// ---------------------------------------------------------------------------------------------

/// Draws through `draw_in` at `area` — the area the caller measured, possibly stale — and returns
/// the layout drawn.
fn draw_measured(
    terminal: &mut Terminal<TestBackend>,
    view: &UiView<'_>,
    ui: &UiState,
    area: Rect,
) -> FrameLayout {
    let mut drawn = None;
    if let Err(error) = terminal.draw(|frame| {
        drawn = Some(agentlemancer_ui::render::draw_in(frame, area, view, ui));
    }) {
        panic!("draw failed: {error}");
    }
    drawn.unwrap_or_else(|| panic!("the draw closure ran"))
}

#[test]
fn the_layout_drawn_is_the_layout_every_planner_computes_for_the_same_state() {
    // r2 F-1 / slice 4 F-1: the planner (`frame_layout`) and the drawer (`draw_in`) agree for one
    // state — so the preview gate planned from the drawn layout is the gate of what is drawn.
    // REWRITTEN (Arc 17, R6): the Busy agent is selected as its Working row.
    let scene = Scene::new(estate());
    let view = scene.view();
    for selection in [busy_row(), Selection::Chamber(chamber_id(FEAT))] {
        for (width, height) in [(40, 30), (92, 30), (120, 40), (187, 40)] {
            let ui = selected(selection.clone(), width, height);
            let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
                Ok(terminal) => terminal,
                Err(error) => panic!("{error}"),
            };
            let drawn = draw_measured(&mut terminal, &view, &ui, Rect::new(0, 0, width, height));
            let planned = layout(&view, &ui, width, height);
            assert_eq!(drawn, planned, "{selection:?} at {width}×{height}");
            assert_eq!(
                preview_target(&view, &drawn),
                preview_target(&view, &planned)
            );
        }
    }
}

#[test]
fn a_terminal_that_shrank_after_it_was_measured_is_drawn_at_its_real_size() {
    // r2 F-2: a size measured at 120×40, then the terminal shrinks to 40×3 before the draw. The
    // frame is laid out from the area actually drawn — no out-of-buffer write, no panic — and
    // the layout returned is the 40×3 one, which the lanes are then told of.
    // REWRITTEN (Arc 17, R6): the Busy agent is selected as its Working row.
    let scene = Scene::new(estate());
    let view = scene.view();
    let ui = selected(busy_row(), 120, 40);
    let mut terminal = match Terminal::new(TestBackend::new(120, 40)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("{error}"),
    };
    let stale = Rect::new(0, 0, 120, 40);
    assert!(
        layout(&view, &ui, 120, 40).detail.is_some(),
        "measured: a cockpit"
    );
    terminal.backend_mut().resize(40, 3);
    let drawn = draw_measured(&mut terminal, &view, &ui, stale);
    assert_eq!(drawn, layout(&view, &ui, 40, 3));
    assert_eq!(
        drawn.detail, None,
        "drawn: the sidebar, no preview permitted"
    );
    assert_eq!(preview_target(&view, &drawn), None);
}

/// One terminal line as a terminal hands its text back: each drawn grapheme once, the cells a
/// wide grapheme covers not repeated (what `wezterm cli get-text` returns).
fn terminal_text(buffer: &Buffer, y: u16) -> String {
    let mut line = String::new();
    let mut x = 0;
    while x < buffer.area.width {
        let symbol = buffer.cell((x, y)).map_or(" ", Cell::symbol);
        line.push_str(symbol);
        x += agentlemancer_ui::render::display_cells(symbol).max(1);
    }
    line.trim_end().to_owned()
}

#[test]
fn the_list_column_split_of_a_drawn_pane_keeps_emoji_titles_whole_and_the_state_apart() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    // r2 F-3: a selected agent titled with a variation-selector heart, a ZWJ family, a flag, a
    // keycap and a skin tone, drawn with the detail pane. Every terminal line splits at the list
    // column into exactly M's line at the list's width (the list is the same beside the pane) and
    // the detail pane's text; the detail pane's `state` line is on the right, never in the list.
    // EDITED (Arc 17 slice 6): the pane's state line is its aligned `state` line, inside
    // the box's borders.
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"; was `..._of_a_drawn_l_...` at 120 columns with an
    // 80-column list): 132 columns, the capped 92-column list beside a 39-column pane — the
    // width L's pane had at 120.
    let title = "\u{2764}\u{FE0F}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{1F1E9}\u{1F1EA}\
                 1\u{FE0F}\u{20E3}\u{1F44D}\u{1F3FD}"
        .repeat(8);
    let mut derived = estate();
    for card in &mut derived.cards {
        if card.id == id("wait-a") {
            card.title.clone_from(&title);
        }
    }
    let scene = Scene::new(derived);
    let view = scene.view();
    let selection = waiting_row();
    let list_width = LIST_CAP;
    let wide = draw_buffer(132, 30, &view, &selected(selection.clone(), 132, 30));
    let m = draw_buffer(list_width, 30, &view, &selected(selection, list_width, 30));
    let waiting = state_line(CardState::Waiting);
    let mut states = 0;
    for y in 0..29 {
        let line = terminal_text(&wide, y);
        let (list, detail) = agentlemancer_ui::render::split_list_column(&line, list_width);
        assert_eq!(list.trim_end(), terminal_text(&m, y), "line {y}");
        assert!(!list.contains(&waiting), "line {y}: {list:?}");
        if detail
            .trim_start_matches([' ', '│'])
            .trim_end_matches([' ', '│'])
            == waiting.trim()
        {
            states += 1;
        }
    }
    assert_eq!(
        states, 1,
        "the detail pane's state line is read on the right"
    );
}

#[test]
fn a_double_width_row_cut_short_of_the_pane_keeps_its_mark_in_the_last_cell() {
    // Slice 4 r1 F-6: a double-width character that does not fit whole leaves a cell; the mark
    // still takes the pane's last cell, never the one before it.
    let shown = preview_row(&inert_row("漢漢漢"), 4);
    assert_eq!(shown, "漢 …");
    assert_eq!(
        u16::try_from(ratatui::text::Span::raw(shown.as_str()).width()).unwrap_or(u16::MAX),
        4
    );
    assert_eq!(preview_row(&inert_row("漢漢漢"), 5), "漢漢…");
    assert_eq!(
        preview_row(&inert_row("漢漢"), 4),
        "漢漢",
        "a row that fits is not cut"
    );
}

#[test]
fn the_narrowest_short_cockpit_says_there_is_no_room_and_plans_no_read() {
    // Slice 4 r1 F-5: in what was the narrowest L (a 40-column detail pane), short, the selected
    // live agent's actions fill the pane's foot; the no-room status still shows, on the action
    // area's last line, and no read is planned.
    // REWRITTEN (Arc 17, R6): the Busy agent is selected as its Working row.
    // EDITED (Arc 17 slice 6): the agent's pane is five lines inside a box, so the
    // short frames are 14 and 12 rows at 121 columns and 12 at [`WIDE`] (were 16, 12 and 16).
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"): the same 40-column pane beside the capped list is
    // drawn at 133 columns (was 121, beside an 80-column list).
    let scene = Scene::new(estate());
    let fresh = previewing(5_000, None);
    let view = UiView {
        cockpit: &fresh,
        ..scene.view()
    };
    for (width, height) in [(133_u16, 14_u16), (133, 12), (WIDE, 12)] {
        let ui = selected(busy_row(), width, height);
        let frame = layout(&view, &ui, width, height);
        assert_eq!(preview_target(&view, &frame), None, "{width}x{height}");
        let Some(detail) = frame.detail.as_ref() else {
            panic!("{width} columns draw the detail pane");
        };
        let Some(at) = detail.no_room else {
            panic!("{width}x{height}: the no-room status has a place: {detail:#?}");
        };
        assert_eq!(
            at.y,
            detail.actions.y + detail.actions.height - 1,
            "{width}x{height}: on the action area's last line"
        );
        let drawn = lines(&draw_buffer(width, height, &view, &ui));
        assert!(
            drawn[usize::from(at.y)].contains("Preview needs more room"),
            "{width}x{height}: {drawn:#?}"
        );
        for zone in &detail.action_zones {
            assert!(
                zone.area.y != at.y || zone.area.x + zone.area.width <= at.x,
                "{width}x{height}: the status never covers a clickable label"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Slice 7: the full-screen Finder (W5, R6, R7)
// ---------------------------------------------------------------------------------------------

use agentlemancer_core::domain::{Catalog, SessionListing};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_ui::FinderPick;
use agentlemancer_ui::render::{Column, table_columns};

const REFRESHED: i64 = 1_700_000_000_000;

fn listing(session: &str, title: &str, folder: &str, ago: Option<i64>) -> SessionListing {
    SessionListing {
        id: id(session),
        title: title.to_owned(),
        title_is_derived: false,
        folder: PathBuf::from(folder),
        last_active: ago.map(|ago| Timestamp::new(REFRESHED - ago)),
    }
}

/// The estate's three agents, Raised, newest first (`busy-1` 1m, `wait-a` 2m, `dead-c` 1h), and a
/// Catalog-only Session nobody recorded an activity stamp for, in a folder no project draws.
fn finder_scene() -> Scene {
    let tracked: std::collections::BTreeSet<CardId> = ["busy-1", "wait-a", "dead-c"]
        .iter()
        .map(|s| id(s))
        .collect();
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked,
        buried: std::collections::BTreeSet::new(),
        adopted: std::collections::BTreeSet::new(),
        aliases: std::collections::BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: std::collections::BTreeSet::new(),
        card_order: std::collections::BTreeMap::new(),
        lineage_expanded: std::collections::BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let catalog = Catalog {
        sessions: vec![
            listing("busy-1", "build the lanes", REPO, Some(60_000)),
            listing("wait-a", "fix the parser", FEAT, Some(120_000)),
            listing("dead-c", "an old run", FEAT, Some(3_600_000)),
            listing("loose", "a loose end", "/w/elsewhere", None),
        ],
        skipped: Vec::new(),
    };
    let mut scene = Scene::new(estate());
    // One Raised row with a known branch (its Card's own worktree badge), beside rows that have
    // none, so the table's known-value branch cell is pinned as well as its `?`.
    if let Some(waiting) = scene
        .derived
        .cards
        .iter_mut()
        .find(|card| card.id == id("wait-a"))
    {
        waiting.worktree = Some(agentlemancer_core::domain::WorktreeBadge::from_untrusted(
            "tombyard-feat",
            "parse-fix",
        ));
    }
    scene.catalog = CatalogView::from_catalog(
        &catalog,
        &tracking,
        &LineageResolution::default(),
        None,
        Timestamp::new(REFRESHED),
    );
    scene.tracking = tracking;
    scene
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The Finder opened by `f` in a `width` × `height` frame.
fn finder_open(view: &UiView<'_>, width: u16, height: u16) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(width, height);
    assert_eq!(handle_key(key('f'), &mut ui, view), KeyOutcome::Handled);
    ui
}

fn finder_selected(ui: &UiState) -> Option<FinderPick> {
    match ui.overlay() {
        Overlay::Finder { selected, .. } => selected.clone(),
        other => panic!("the Finder is open, not {other:?}"),
    }
}

/// `↓` until the Finder's selection is `pick`.
fn finder_select(ui: &mut UiState, view: &UiView<'_>, pick: &FinderPick) {
    for _ in 0..8 {
        if finder_selected(ui).as_ref() == Some(pick) {
            return;
        }
        let _ = handle_key(press(KeyCode::Down), ui, view);
    }
    panic!("{pick:?} is a Finder row");
}

fn session(name: &str) -> FinderPick {
    FinderPick::Session(id(name))
}

fn columns_of(frame: &FrameLayout) -> Vec<(Column, u16, u16)> {
    frame
        .finder
        .as_ref()
        .map(|wide| {
            wide.columns
                .iter()
                .map(|(column, cell)| (*column, cell.x, cell.width))
                .collect()
        })
        .unwrap_or_default()
}

/// Each cell of the table line `pick` is drawn on, trimmed, by column.
fn table_cells(buffer: &Buffer, frame: &FrameLayout, pick: &FinderPick) -> Vec<(Column, String)> {
    let Some(wide) = &frame.finder else {
        panic!("the full-screen Finder is laid out");
    };
    let Some((_, y)) = wide.rows.iter().find(|(row, _)| row == pick) else {
        panic!("{pick:?} is drawn: {:?}", wide.rows);
    };
    wide.columns
        .iter()
        .map(|(column, cell)| (*column, text(buffer, cell.x, *y, cell.width)))
        .collect()
}

#[test]
fn the_finder_table_takes_the_left_half_and_sheds_columns_at_80_120_and_200() {
    let scene = finder_scene();
    let view = scene.view();
    for (width, expected) in [
        (
            80_u16,
            vec![
                (Column::Title, 0, 22),
                (Column::State, 23, 8),
                (Column::Harness, 32, 3),
                (Column::Age, 36, 4),
            ],
        ),
        (
            120,
            vec![
                (Column::Title, 0, 20),
                (Column::State, 21, 8),
                (Column::Harness, 30, 3),
                (Column::Project, 34, 10),
                (Column::Branch, 45, 10),
                (Column::Age, 56, 4),
            ],
        ),
        (
            200,
            vec![
                (Column::Title, 0, 40),
                (Column::State, 41, 8),
                (Column::Harness, 50, 3),
                (Column::Project, 54, 20),
                (Column::Branch, 75, 20),
                (Column::Age, 96, 4),
            ],
        ),
    ] {
        let ui = finder_open(&view, width, 30);
        let frame = layout(&view, &ui, width, 30);
        let Some(wide) = &frame.finder else {
            panic!("{width} columns draw the full-screen Finder");
        };
        assert_eq!(wide.table.x, 0);
        assert_eq!(wide.table.width, width.div_ceil(2), "{width}: ⌈W/2⌉");
        let Some(detail) = &wide.detail else {
            panic!("{width}: the selected row's detail pane is drawn");
        };
        assert_eq!(detail.area.x, width.div_ceil(2), "{width}: the right half");
        assert_eq!(detail.area.width, width / 2, "{width}: ⌊W/2⌋");
        assert_eq!(columns_of(&frame), expected, "{width}");
        assert_eq!(
            frame.detail, None,
            "the list's own pane is not drawn under the Finder"
        );

        // One line per row, in screen order, below the query line.
        let rows: Vec<FinderPick> = wide.rows.iter().map(|(pick, _)| pick.clone()).collect();
        assert_eq!(
            rows,
            vec![
                session("busy-1"),
                session("wait-a"),
                session("dead-c"),
                session("loose")
            ]
        );
        let lines_at: Vec<u16> = wide.rows.iter().map(|(_, y)| *y).collect();
        assert!(
            lines_at.windows(2).all(|pair| pair[1] == pair[0] + 1),
            "{lines_at:?}"
        );

        let buffer = draw_buffer(width, 30, &view, &ui);
        let drawn = lines(&buffer);
        assert!(drawn[0].starts_with("find"), "{drawn:#?}");
        let busy = table_cells(&buffer, &frame, &session("busy-1"));
        let cell = |column: Column| {
            busy.iter()
                .find(|(have, _)| *have == column)
                .map(|(_, text)| text.clone())
        };
        assert!(
            cell(Column::Title).is_some_and(|title| title.starts_with("build the lanes")),
            "{width}: {busy:?}"
        );
        assert_eq!(cell(Column::State).as_deref(), Some("Busy"), "{width}");
        assert_eq!(cell(Column::Harness).as_deref(), Some("cc"), "{width}");
        assert_eq!(cell(Column::Age).as_deref(), Some("1m"), "{width}");
        if width >= 120 {
            assert_eq!(
                cell(Column::Project).as_deref(),
                Some("tombyard"),
                "{width}"
            );
        }
    }
}

#[test]
fn the_shed_order_is_branch_then_project_then_harness_then_age_and_never_title_or_state() {
    let kinds = |width: u16| -> Vec<Column> {
        table_columns(width)
            .into_iter()
            .map(|(column, _, _)| column)
            .collect()
    };
    let all = vec![
        Column::Title,
        Column::State,
        Column::Harness,
        Column::Project,
        Column::Branch,
        Column::Age,
    ];
    assert_eq!(kinds(100), all);
    assert_eq!(kinds(60), all);
    assert_eq!(
        kinds(50),
        [
            Column::Title,
            Column::State,
            Column::Harness,
            Column::Project,
            Column::Age
        ],
        "branch goes first"
    );
    assert_eq!(
        kinds(45),
        [Column::Title, Column::State, Column::Harness, Column::Age],
        "then project/worktree"
    );
    assert_eq!(
        kinds(30),
        [Column::Title, Column::State, Column::Age],
        "then harness"
    );
    assert_eq!(kinds(26), [Column::Title, Column::State], "then age");
    assert_eq!(
        kinds(20),
        [Column::Title, Column::State],
        "never title or state"
    );
    for width in [20_u16, 26, 30, 45, 50, 60, 100, 157] {
        let columns = table_columns(width);
        let end = columns
            .iter()
            .map(|(_, x, cells)| x + cells)
            .max()
            .unwrap_or(0);
        assert!(end <= width, "{width}: {columns:?}");
        for pair in columns.windows(2) {
            assert!(
                pair[0].1 + pair[0].2 < pair[1].1,
                "{width}: a blank between: {columns:?}"
            );
        }
    }
}

#[test]
fn a_cell_nobody_knows_reads_a_question_mark_never_blank() {
    let scene = finder_scene();
    let view = scene.view();
    let ui = finder_open(&view, 120, 30);
    let frame = layout(&view, &ui, 120, 30);
    let buffer = draw_buffer(120, 30, &view, &ui);
    let loose = table_cells(&buffer, &frame, &session("loose"));
    assert!(
        loose.contains(&(Column::Branch, "?".to_owned())),
        "no branch is known: {loose:?}"
    );
    assert!(
        loose.contains(&(Column::Age, "?".to_owned())),
        "no activity stamp: {loose:?}"
    );
    assert!(
        loose.contains(&(Column::State, "Unknown".to_owned())),
        "{loose:?}"
    );
    assert!(
        loose.contains(&(Column::Project, "elsewhere".to_owned())),
        "{loose:?}"
    );
    let waiting = table_cells(&buffer, &frame, &session("wait-a"));
    let wide_ui = finder_open(&view, 200, 30);
    let wide = table_cells(
        &draw_buffer(200, 30, &view, &wide_ui),
        &layout(&view, &wide_ui, 200, 30),
        &session("wait-a"),
    );
    assert!(
        wide.iter()
            .any(|(column, text)| *column == Column::Project
                && text.starts_with("tombyard/tombyard-f")),
        "a linked worktree names its project, then itself: {wide:?}"
    );
    assert!(
        waiting.contains(&(Column::Branch, "parse-fix".to_owned())),
        "a known branch is drawn whole: {waiting:?}"
    );
    assert!(
        wide.contains(&(Column::Branch, "parse-fix".to_owned())),
        "{wide:?}"
    );
    for (_, cell) in loose.iter().chain(&waiting) {
        assert!(!cell.is_empty(), "no cell is blank: {loose:?} {waiting:?}");
    }
}

#[test]
fn a_raised_rows_branch_is_its_worktree_rows_main_checkout_included() {
    // Seen live on 2026-10-16: a Session in the main checkout read `?` while its detail said
    // `branch: main` — the cell read only the Card's `worktree/branch` badge, which a main
    // checkout never has. The listing's branch is the one the detail pane spells, so it wins
    // over the badge recorded when the Card was read; the badge answers only when no listing
    // names a branch (the fixture's own `parse-fix`, above).
    let mut scene = finder_scene();
    for crypt in &mut scene.derived.crypts {
        for row in &mut crypt.chambers {
            let name = if row.main { "main" } else { "feat" };
            row.branch = Some(BranchName::new(name.to_owned()));
        }
    }
    let view = scene.view();
    let ui = finder_open(&view, 200, 30);
    let frame = layout(&view, &ui, 200, 30);
    let buffer = draw_buffer(200, 30, &view, &ui);
    let busy = table_cells(&buffer, &frame, &session("busy-1"));
    assert!(
        busy.contains(&(Column::Branch, "main".to_owned())),
        "the main checkout's branch: {busy:?}"
    );
    let waiting = table_cells(&buffer, &frame, &session("wait-a"));
    assert!(
        waiting.contains(&(Column::Branch, "feat".to_owned())),
        "the listing's branch, not the recorded badge's: {waiting:?}"
    );
    let loose = table_cells(&buffer, &frame, &session("loose"));
    assert!(
        loose.contains(&(Column::Branch, "?".to_owned())),
        "a Catalog-only row still knows none: {loose:?}"
    );
}

#[test]
fn up_and_down_move_the_selection_and_the_detail_pane_follows_while_letters_type() {
    let scene = finder_scene();
    let view = scene.view();
    let mut ui = finder_open(&view, 120, 30);
    let heading = |ui: &UiState| {
        let frame = layout(&view, ui, 120, 30);
        let Some(detail) = frame.finder.as_ref().and_then(|wide| wide.detail.clone()) else {
            panic!("a detail pane is drawn");
        };
        text(
            &draw_buffer(120, 30, &view, ui),
            detail.heading.x,
            detail.heading.y,
            detail.heading.width,
        )
    };
    assert_eq!(finder_selected(&ui), Some(session("busy-1")));
    assert!(heading(&ui).contains("build the lanes"), "{}", heading(&ui));

    assert_eq!(
        handle_key(press(KeyCode::Down), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(finder_selected(&ui), Some(session("wait-a")));
    assert!(heading(&ui).contains("fix the parser"), "{}", heading(&ui));

    assert_eq!(
        handle_key(press(KeyCode::Up), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(finder_selected(&ui), Some(session("busy-1")));
    assert!(heading(&ui).contains("build the lanes"), "{}", heading(&ui));

    // A printable key, `j` included, still types into the query (W5).
    let _ = handle_key(key('j'), &mut ui, &view);
    assert!(
        matches!(ui.overlay(), Overlay::Finder { query, .. } if query == "j"),
        "{:?}",
        ui.overlay()
    );
}

#[test]
fn the_detail_pane_shows_the_selected_sessions_facts_and_a_live_ones_preview() {
    let scene = finder_scene();
    let facts = previewing(
        5_000,
        Some(read_of_pane_7(&["first row", "the latest row"])),
    );
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let mut ui = finder_open(&view, 120, 40);
    let frame = layout(&view, &ui, 120, 40);
    let Some(detail) = frame.finder.as_ref().and_then(|wide| wide.detail.as_ref()) else {
        panic!("the selected row's detail pane is drawn");
    };
    let subject = InfoSubject::Finder(session("busy-1"));
    let spelled = texts(&view, &ui, &subject);
    let drawn: Vec<String> = detail
        .fact_lines
        .iter()
        .map(|line| line.text().to_owned())
        .collect();
    assert_eq!(
        drawn,
        spelled[..drawn.len()],
        "the pane draws the overlay's own lines"
    );
    let standing = format!(
        "standing: {}",
        agentlemancer_ui::badge_word(agentlemancer_ui::Badge::Raised, ui.words())
    );
    for fact in [
        "title: build the lanes",
        standing.as_str(),
        "state: Busy",
        "branch: ?",
        "age: 1m",
    ] {
        assert!(
            spelled.iter().any(|line| line == fact),
            "{fact}: {spelled:#?}"
        );
    }
    assert!(
        spelled.iter().any(|line| line.starts_with("pane: 7")),
        "a Raised Session's agent facts follow: {spelled:#?}"
    );
    let Some(target) = preview_target(&view, &frame) else {
        panic!("an alive, verified, fresh Session with room is read");
    };
    assert_eq!(target.pane.pane(), PaneId::new(7));
    assert_eq!(target.verified_at, at(5_000));
    let shown = lines(&draw_buffer(120, 40, &view, &ui));
    let right: Vec<String> = shown
        .iter()
        .map(|line| line.chars().skip(60).collect())
        .collect();
    assert!(
        right.iter().any(|line| line.contains("Preview · pane 7")),
        "{right:#?}"
    );
    assert!(
        right.iter().any(|line| line.contains("the latest row")),
        "{right:#?}"
    );

    // A Raised Session with no pane: its pane says so and nothing is read.
    finder_select(&mut ui, &view, &session("wait-a"));
    let frame = layout(&view, &ui, 120, 40);
    assert_eq!(preview_target(&view, &frame), None);
    assert!(
        lines(&draw_buffer(120, 40, &view, &ui))
            .join("\n")
            .contains("no verified pane")
    );

    // A Catalog-only Session: no preview area and nothing read.
    finder_select(&mut ui, &view, &session("loose"));
    let frame = layout(&view, &ui, 120, 40);
    let Some(detail) = frame.finder.as_ref().and_then(|wide| wide.detail.as_ref()) else {
        panic!("the Catalog-only row's detail pane is drawn");
    };
    assert_eq!((detail.preview, detail.no_room), (None, None));
    assert_eq!(preview_target(&view, &frame), None);
    let text = lines(&draw_buffer(120, 40, &view, &ui)).join("\n");
    assert!(text.contains("title: a loose end"), "{text}");
    assert!(!text.contains("preview"), "{text}");
}

#[test]
fn the_finders_preview_needs_four_rows_and_only_the_height_changes() {
    // The threshold is computed from the pane's own parts, never discovered from the layout's
    // answer: at 200 columns the Finder's detail pane is 100 cells (98 after the gutter); it
    // stacks the heading (1), every fact of `busy-1` (F, none wider than 98), one blank, one line
    // of Finder labels and the two-line note — then the preview, which needs its header and
    // three rows (four rows in all). The footer is one line.
    let scene = finder_scene();
    let facts = previewing(5_000, Some(read_of_pane_7(&["a row"])));
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let ui = finder_open(&view, 200, 40);
    assert_eq!(finder_selected(&ui), Some(session("busy-1")));
    let fact_count = texts(&view, &ui, &InfoSubject::Finder(session("busy-1"))).len();
    let (labels, notes, footer) = (1_u16, 2_u16, 1_u16);
    let fixed = 1 + u16::try_from(fact_count).unwrap_or(u16::MAX) + 1 + labels + notes + footer;
    let four_rows = fixed + 4;
    let three_rows = fixed + 3;

    let frame = layout(&view, &ui, 200, four_rows);
    assert_eq!(frame.footer.height, footer);
    let Some(detail) = frame.finder.as_ref().and_then(|wide| wide.detail.as_ref()) else {
        panic!("the detail pane is drawn");
    };
    assert_eq!(detail.overflow, None, "every fact fits: {detail:#?}");
    assert_eq!(detail.note.len(), usize::from(notes), "{detail:#?}");
    assert!(
        detail
            .action_zones
            .iter()
            .all(|zone| zone.area.y == detail.action_zones[0].area.y),
        "one line of labels: {detail:#?}"
    );
    assert_eq!(
        detail.preview.map(|area| area.height),
        Some(4),
        "four rows left: a header and three rows"
    );
    let Some(target) = preview_target(&view, &frame) else {
        panic!("four rows: the selected Session's pane is read");
    };
    assert_eq!(target.pane.pane(), PaneId::new(7));
    let drawn = lines(&draw_buffer(200, four_rows, &view, &ui)).join("\n");
    assert!(drawn.contains("Preview · pane 7"), "{drawn}");
    assert!(drawn.contains("a row"), "{drawn}");

    // One row shorter, everything else the same: three rows left — no preview, no read, and the
    // pane says so.
    let frame = layout(&view, &ui, 200, three_rows);
    assert_eq!(preview_target(&view, &frame), None, "three rows: no read");
    let Some(detail) = frame.finder.as_ref().and_then(|wide| wide.detail.as_ref()) else {
        panic!("the detail pane is drawn");
    };
    assert_eq!(detail.preview, None);
    let Some(at) = detail.no_room else {
        panic!("the no-room status has a row: {detail:#?}");
    };
    let drawn = lines(&draw_buffer(200, three_rows, &view, &ui));
    assert!(
        drawn[usize::from(at.y)].contains("Preview needs more room"),
        "{drawn:#?}"
    );
    assert!(!drawn.join("\n").contains("a row"), "{drawn:#?}");
}

#[test]
fn below_eighty_columns_the_finder_is_the_narrow_overlay_it_always_was() {
    let scene = finder_scene();
    let view = scene.view();
    let ui = finder_open(&view, 79, 30);
    let frame = layout(&view, &ui, 79, 30);
    assert_eq!(frame.finder, None);
    let drawn = lines(&draw_buffer(79, 30, &view, &ui));
    let title = drawn
        .iter()
        .position(|line| line.contains("build the lanes"))
        .unwrap_or_else(|| panic!("{drawn:#?}"));
    assert!(
        drawn[title + 1].contains("Busy"),
        "the two-line card: its state on the next line: {drawn:#?}"
    );
    assert!(
        !drawn.iter().any(|line| line.contains("standing:")),
        "no detail pane: {drawn:#?}"
    );
    assert!(
        layout(&view, &finder_open(&view, 80, 30), 80, 30)
            .finder
            .is_some()
    );
}

#[test]
fn a_rate_limited_answer_names_githubs_reset_when_it_is_known() {
    let derived = listed_estate(&GitAnswer::known(Some(oid(LOCAL_TIP)), at(1_000)));
    for (resume_at, line) in [
        (
            Some(Timestamp::new(1_792_141_200_000)),
            "PR: Unknown — GitHub's rate limit is nearly spent; asking again after 2026-10-16 \
             09:00 UTC",
        ),
        (
            None,
            "PR: Unknown — GitHub's rate limit is spent, and GitHub named no reset",
        ),
    ] {
        let facts = github_facts(
            &derived,
            PrAnswer::Unknown(GhUnknown::RateLimited { resume_at }),
            None,
        );
        let scene = Scene::new(derived.clone());
        assert_eq!(pr_and_after(&scene, &facts)[0], line);
    }
}

#[test]
fn the_cockpits_preview_needs_four_rows_and_only_the_height_changes() {
    // Final review F-2: the cockpit's own three/four-row boundary, the threshold computed from the
    // pane's parts and never discovered from the layout's answer. At 200 columns the detail pane is
    // 109 cells (107 inside its box); for the selected living agent `busy-1` it stacks the box's
    // top border (1), every line of its pane (F, none wider than 107), one blank, one line of
    // action labels — then one blank and the preview, which needs its rule line and three rows
    // (four rows in all) — and the box's bottom border (1). The footer is one line. Only the
    // frame height changes between the two halves (R36).
    // REWRITTEN (Arc 17, R6): `busy-1` is selected as its Working row.
    // EDITED (Arc 17 slice 6): the pane's lines are its curated section, inside a box
    // whose two borders replace the heading line.
    // EDITED (Arc 17 slice 6 visual pass): the preview starts after one blank line (the toy's),
    // so the fixed part counts one more row; the preview itself still needs four.
    let scene = Scene::new(estate());
    let facts = previewing(5_000, Some(read_of_pane_7(&["a row"])));
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    let fact_lines = pane_texts(&scene, busy_row(), 200, 40);
    assert!(
        fact_lines.iter().all(|line| line.chars().count() < 107),
        "no line is clipped at 107 cells: {fact_lines:#?}"
    );
    let (labels, footer, borders, blank) = (1_u16, 1_u16, 2_u16, 1_u16);
    let fixed =
        borders + u16::try_from(fact_lines.len()).unwrap_or(u16::MAX) + 1 + labels + blank + footer;
    let four_rows = fixed + 4;
    let three_rows = fixed + 3;

    let ui = selected(busy_row(), 200, four_rows);
    let frame = layout(&view, &ui, 200, four_rows);
    assert_eq!(frame.footer.height, footer);
    let Some(detail) = frame.detail.as_ref() else {
        panic!("200 columns draw the cockpit");
    };
    assert_eq!(detail.overflow, None, "every fact fits: {detail:#?}");
    assert!(
        detail
            .action_zones
            .iter()
            .all(|zone| zone.area.y == detail.action_zones[0].area.y),
        "one line of labels: {detail:#?}"
    );
    assert_eq!(
        detail.preview.map(|area| area.height),
        Some(4),
        "four rows left: the rule line and three rows"
    );
    assert_eq!(detail.no_room, None);
    let Some(target) = preview_target(&view, &frame) else {
        panic!("four rows: the selected agent's pane is read");
    };
    assert_eq!(target.pane.pane(), PaneId::new(7));
    let drawn = lines(&draw_buffer(200, four_rows, &view, &ui)).join("\n");
    assert!(drawn.contains("Preview · pane 7"), "{drawn}");
    assert!(drawn.contains("a row"), "{drawn}");

    // One row shorter, everything else the same: three rows left — no preview, no read, and the
    // pane says so.
    let ui = selected(busy_row(), 200, three_rows);
    let frame = layout(&view, &ui, 200, three_rows);
    assert_eq!(preview_target(&view, &frame), None, "three rows: no read");
    let Some(detail) = frame.detail.as_ref() else {
        panic!("200 columns draw the cockpit");
    };
    assert_eq!(detail.preview, None);
    let Some(at) = detail.no_room else {
        panic!("the no-room status has a place: {detail:#?}");
    };
    let drawn = lines(&draw_buffer(200, three_rows, &view, &ui));
    assert!(
        drawn[usize::from(at.y)].contains("Preview needs more room"),
        "{drawn:#?}"
    );
    assert!(!drawn.join("\n").contains("a row"), "{drawn:#?}");
}

// ---------------------------------------------------------------------------------------------
// Arc 17 slice 6: the curated detail pane, `i`, and the preview's blank tail (ADR-0035
// "The detail pane"; X4 (3), (6); Q8 (a), Q9 (a))
// ---------------------------------------------------------------------------------------------

use agentlemancer_core::domain::Location;
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, CommitSummary, GitFailure, Inapplicable, MergeState, RefName, Upstream,
};

/// The worktree's sampled `HEAD`, whose summary the fact lane read.
const LAST_COMMIT: &str = "3333333333333333333333333333333333333333";

/// When every fact of [`rich_estate`] was learned: a second before the scene's frame, fresh.
const LEARNED: u64 = 5_000;

/// The last commit's committer date: `2026-10-16 09:00 UTC`.
const COMMITTED: i64 = 1_792_141_200_000;

/// The worktree's creation time.
const CREATED: i64 = 1_792_000_000_000;

/// The three glyph tiers.
const TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

fn learned<T>(value: T) -> GitAnswer<T> {
    GitAnswer::known(value, at(LEARNED))
}

/// A worktree everything is known about, fresh at the scene's frame: `FEAT` on `feat`, pushed to
/// `origin` 3 ahead and 1 behind with `origin/feat` its upstream, +230 −41, two changed files and
/// one untracked, its last commit, three agents (Waiting, Busy, Idle) and four places (the Busy
/// agent's pane among them); the project's base `main` from `origin/HEAD`.
fn rich_estate() -> Derived {
    let mut feat = chamber(FEAT, false, &["wait-a", "busy-b", "idle-c"]);
    feat.branch = Some(BranchName::new("feat".to_owned()));
    feat.listing = ListingProvenance::Fresh {
        sampled: at(LEARNED),
    };
    feat.head = learned(Some(oid(LAST_COMMIT)));
    feat.created = learned(Timestamp::new(CREATED));
    feat.location = learned(Location::Pushed(vec![PushedRemote {
        remote: RemoteName::new("origin".to_owned()),
        tip: oid(LOCAL_TIP),
        ahead_behind: learned((3, 1)),
    }]));
    feat.upstream = learned(Some(Upstream {
        name: RefName::new("refs/remotes/origin/feat".to_owned()),
        gone: false,
    }));
    feat.facts = ChamberFacts {
        merge: learned(MergeState::Unmerged),
        changed: learned(2),
        untracked: learned(1),
        conflicted: learned(0),
        lines: learned((230, 41)),
        last_commit: learned(CommitSummary {
            oid: oid(LAST_COMMIT),
            subject: "review seat: verdict schema".to_owned(),
            at: Timestamp::new(COMMITTED),
        }),
    };
    feat.places = (12..16).map(|pane| place(pane, FEAT)).collect();
    feat.places[0].card = Some(id("busy-b"));
    let mut repo = repository(REPO, "tombyard", vec![chamber(REPO, true, &[]), feat]);
    repo.kind = CryptKind::Repository {
        base: learned(BaseBranch {
            name: BranchName::new("main".to_owned()),
            tip: oid(PR_TIP),
            source: BaseSource::OriginHeadLocal,
        }),
        listing: ListingState::Fresh {
            sampled: at(LEARNED),
        },
    };
    let mut busy = card("busy-b", CardState::Busy, "build the lanes", FEAT);
    busy.pane = Some(verified(12));
    Derived {
        tick: TickId::new(1),
        crypts: vec![repo],
        cards: vec![
            card("wait-a", CardState::Waiting, "fix the parser", FEAT),
            busy,
            card("idle-c", CardState::Idle, "read the spec", FEAT),
        ],
        hidden_crypts: Vec::new(),
    }
}

/// The rich worktree's `FEAT` row and its project, from `scene`.
fn feat_of(scene: &Scene) -> (&Crypt, &Chamber) {
    let crypt = &scene.derived.crypts[0];
    (crypt, &crypt.chambers[1])
}

/// The cells the pane draws for `FEAT` in `ui`'s tier, as text.
fn cells_text(view: &UiView<'_>, ui: &UiState, crypt: &Crypt, feat: &Chamber) -> String {
    agentlemancer_ui::cell_spans(
        agentlemancer_ui::worktree_cells(view, crypt, feat),
        true,
        ui.design(),
    )
    .iter()
    .map(|span| span.content.as_ref())
    .collect()
}

/// `ui` in `tier`, `selection` selected, at `width` × `height`.
fn tiered(tier: GlyphTier, selection: Selection, width: u16, height: u16) -> UiState {
    let mut ui = UiState::with_design(Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    ));
    ui.set_frame_size(width, height);
    ui.select(selection);
    ui
}

#[test]
fn l_at_187_by_42_shows_every_section_of_a_worktree_with_three_agents_and_four_places() {
    // Boundary test: every section, nothing counted as not shown. No age
    // anywhere: every fact is younger than its lane's refresh.
    let scene = Scene::new(rich_estate());
    let view = scene.view();
    let ui = UiState::new();
    let glyphs = ui.design().glyphs();
    let glyph = |state| glyphs.state(state);
    let selection = Selection::Chamber(chamber_id(FEAT));
    let drawn = assert_pane_drawn(&scene, selection.clone(), 187, 42);
    let agent = |state, word: &str, title: &str| {
        format!("  {} {word:<9}{title}  claude-code · 4s", glyph(state))
    };
    let place = |pane: u64, who: &str| {
        format!("  pane {pane}{who}  tab 2 \u{201c}build\u{201d} · window 1")
    };
    assert_eq!(
        drawn,
        [
            "status".to_owned(),
            kv("branch", "feat"),
            kv(
                "cells",
                "\u{2b13} \u{25a1} \u{25a1}  pushed · no PR read yet"
            ),
            kv("base", "main (origin/HEAD)"),
            String::new(),
            "changes".to_owned(),
            kv("lines", "+230 \u{2212}41 · origin 3 ahead, 1 behind"),
            kv(
                "uncommitted",
                &format!(
                    "{} 2 changed · 1 untracked",
                    glyphs.structure(Structure::Dirty)
                )
            ),
            kv(
                "last commit",
                "review seat: verdict schema · 2026-10-16 09:00 UTC"
            ),
            kv("created", &Timestamp::new(CREATED).utc_minute()),
            String::new(),
            "agents 3".to_owned(),
            agent(CardState::Waiting, "Waiting", "fix the parser"),
            agent(CardState::Busy, "Busy", "build the lanes"),
            agent(CardState::Idle, "Idle", "read the spec"),
            String::new(),
            "places 4".to_owned(),
            place(12, &format!("  {} build the lanes", glyph(CardState::Busy))),
            place(13, ""),
            place(14, ""),
            place(15, ""),
        ]
    );
    let wide = selected(selection, 187, 42);
    let frame = layout(&view, &wide, 187, 42);
    let Some(detail) = &frame.detail else {
        panic!("187 columns draw the detail pane");
    };
    assert_eq!(
        labels(&frame)[0],
        "enter pick a place",
        "the actions follow"
    );
    let screen = lines(&draw_buffer(187, 42, &view, &wide)).join("\n");
    assert!(!screen.contains(" more — "), "no `… n more`:\n{screen}");
    assert!(!screen.contains(" ago"), "no fact is stale:\n{screen}");
    assert!(
        detail.actions.y + detail.actions.height < detail.area.y + detail.area.height,
        "inside the box"
    );
}

#[test]
fn the_curated_detail_draws_in_every_tier_at_132_and_187_and_never_at_124() {
    // Every tier at the pane's narrowest (120) and at 187 — the box, the title's
    // glyph, the cells, the state glyphs.
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"; was `..._at_120_and_187_and_never_at_119`): 132
    // draws the 39-column pane L drew at 120, beside the capped list; at 124 the pane draws its
    // short form instead.
    let scene = Scene::new(rich_estate());
    let view = scene.view();
    let (crypt, feat) = feat_of(&scene);
    for tier in TIERS {
        let glyphs = Glyphs::new(tier, PerState::Distinct);
        let (corner, side) = match tier {
            GlyphTier::Unicode | GlyphTier::NerdFont => ("╭", "│"),
            GlyphTier::Ascii => ("+", "|"),
        };
        let ui = tiered(tier, Selection::Chamber(chamber_id(FEAT)), 124, 42);
        assert_eq!(
            layout(&view, &ui, 124, 42)
                .detail
                .map(|detail| (detail.form, detail.action_zones.is_empty())),
            Some((PaneForm::Short, true)),
            "{tier:?}: 124 draws the short form"
        );
        for width in [132_u16, 187] {
            let worktree = tiered(tier, Selection::Chamber(chamber_id(FEAT)), width, 42);
            let frame = layout(&view, &worktree, width, 42);
            let Some(detail) = &frame.detail else {
                panic!("{tier:?} at {width}: the pane");
            };
            assert_eq!(detail.form, PaneForm::Facts, "{tier:?} at {width}");
            let buffer = draw_buffer(width, 42, &view, &worktree);
            let (x, inner) = (detail.facts.x, detail.facts.width);
            assert_eq!(text(&buffer, x - 1, 0, 1), corner, "{tier:?} at {width}");
            assert_eq!(text(&buffer, x - 1, 1, 1), side, "{tier:?} at {width}");
            assert_eq!(text(&buffer, x + inner, 1, 1), side, "{tier:?} at {width}");
            assert!(
                text(&buffer, x, 0, inner).starts_with(&format!(
                    " {} tombyard-feat ",
                    glyphs.structure(Structure::ChamberLinked)
                )),
                "{tier:?} at {width}: the title"
            );
            let cells = text(&buffer, x, detail.facts.y + 2, inner);
            assert!(
                cells.starts_with(&kv("cells", &cells_text(&view, &worktree, crypt, feat))),
                "{tier:?} at {width}: {cells:?}"
            );
            let agents = (0..42).map(|y| text(&buffer, x, y, inner)).find(|line| {
                line.starts_with(&format!("  {} Waiting", glyphs.state(CardState::Waiting)))
            });
            assert!(
                agents.is_some() || detail.overflow.is_some(),
                "{tier:?} at {width}: the agent's glyph, or the pane counts what it cannot show"
            );

            let agent = tiered(tier, waiting_row(), width, 42);
            let buffer = draw_buffer(width, 42, &view, &agent);
            assert_eq!(
                text(&buffer, x, 2, inner),
                state_line_in(glyphs, CardState::Waiting, "Waiting"),
                "{tier:?} at {width}: the agent's state line"
            );
            let project = tiered(tier, Selection::Crypt(crypt_id(REPO)), width, 42);
            let buffer = draw_buffer(width, 42, &view, &project);
            assert_eq!(
                text(&buffer, x, 4, inner),
                kv(
                    "attention",
                    &format!(
                        "{} 1 Waiting{}{} 1 Busy",
                        glyphs.state(CardState::Waiting),
                        glyphs.separator(),
                        glyphs.state(CardState::Busy)
                    )
                ),
                "{tier:?} at {width}: the project's counts"
            );
        }
    }
}

/// An agent's `state` line in `glyphs`' tier.
fn state_line_in(glyphs: Glyphs, state: CardState, word: &str) -> String {
    kv("state", &format!("{} {word}", glyphs.state(state)))
}

#[test]
fn i_keeps_every_line_it_had_and_adds_the_upstream_the_last_commit_and_the_cells() {
    // The internals move to `i`, which loses nothing and gains the new facts.
    let scene = Scene::new(rich_estate());
    let view = scene.view();
    let every = texts(
        &view,
        &UiState::new(),
        &InfoSubject::Chamber(chamber_id(FEAT)),
    );
    for fact in [
        "listing: fresh · listed 1s ago".to_owned(),
        "HEAD: 333333333333 · 1s ago".to_owned(),
        "upstream: origin/feat · 1s ago".to_owned(),
        "last commit: 333333333333 review seat: verdict schema · 2026-10-16 09:00 UTC · 1s ago"
            .to_owned(),
        "cells: pushed · no PR read yet".to_owned(),
    ] {
        assert!(every.contains(&fact), "{fact:?} in {every:#?}");
    }
    assert_overlay_shows_every_fact(&scene, Selection::Chamber(chamber_id(FEAT)), 'i');
}

#[test]
fn an_approved_pr_reads_approved_in_ls_drawn_detail_and_in_the_i_overlay() {
    // The cells and their words agree on every surface (`ADR-0035`): an open, ready PR with no
    // checks that GitHub reports approved draws a full development cell (no CI data: grey), a
    // full review cell and an empty merge cell, and says `approved` — in the drawn detail pane
    // and in `i`'s drawn overlay alike.
    let derived = rich_estate();
    let approved = PrAnswer::Known {
        value: PrFacts::PullRequest(PullRequest {
            number: PrNumber::new(12),
            state: PrState::Open,
            draft: false,
            url: InertText::from_untrusted("https://github.com/o/r/pull/12"),
            head_oid: Some(oid(PR_TIP)),
            checks: Checks::None,
            review: ReviewState::Approved,
            merge: MergeProgress::Open,
        }),
        learned: at(2_000),
    };
    let facts = github_facts(&derived, approved, None);
    let scene = Scene::new(derived);
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };

    let ui = selected(Selection::Chamber(chamber_id(FEAT)), 187, 42);
    let screen = lines(&draw_buffer(187, 42, &view, &ui));
    let cells = kv(
        "cells",
        "\u{25a0} \u{25a0} \u{25a1}  PR #12 · no checks · approved · not merged",
    );
    assert!(
        screen.iter().any(|line| line.contains(&cells)),
        "the detail pane draws {cells:?}:\n{}",
        screen.join("\n")
    );

    let mut ui = selected(Selection::Chamber(chamber_id(FEAT)), 120, 60);
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    let shown = lines(&draw_buffer(120, 60, &view, &ui));
    let words = "cells: PR #12 · no checks · approved · not merged";
    assert!(
        shown.iter().any(|line| line.contains(words)),
        "i draws {words:?}:\n{}",
        shown.join("\n")
    );
}

#[test]
fn the_last_commit_reads_its_subject_inert_no_commit_yet_or_unknown() {
    // Q8 (a): the subject minted inert; an unborn branch reads `no commit yet`; a failed read says
    // Unknown with its reason, never a blank.
    let hostile = "fix\u{1b}[2J the parser\u{7}";
    let cases = [
        (
            learned(CommitSummary {
                oid: oid(LAST_COMMIT),
                subject: hostile.to_owned(),
                at: Timestamp::new(COMMITTED),
            }),
            format!(
                "{} · 2026-10-16 09:00 UTC",
                InertText::from_untrusted(hostile).as_str()
            ),
        ),
        (
            GitAnswer::NotApplicable(Inapplicable::Unborn),
            "no commit yet".to_owned(),
        ),
        (
            GitAnswer::Unknown(GitFailure {
                expected: "`git log -1` to answer".to_owned(),
                found: "exit 128: bad\u{1b}[31m object".to_owned(),
                at: at(LEARNED),
            }),
            format!(
                "Unknown — {}",
                InertText::from_untrusted("exit 128: bad\u{1b}[31m object").as_str()
            ),
        ),
    ];
    for (answer, value) in cases {
        let mut derived = rich_estate();
        derived.crypts[0].chambers[1].facts.last_commit = answer;
        let scene = Scene::new(derived);
        let pane = pane_texts(&scene, Selection::Chamber(chamber_id(FEAT)), 187, 42);
        let line = kv("last commit", &value);
        assert!(pane.contains(&line), "{line:?} in {pane:#?}");
        assert!(
            pane.iter()
                .all(|line| !line.contains('\u{1b}') && !line.contains('\u{7}'))
        );
    }
}

#[test]
fn a_failing_ci_reads_as_counts_in_words_and_a_stale_answer_says_its_age() {
    // Q9 (a): the cells line says how many checks failed of GitHub's total, never a check's name;
    // the `gh` answer's age shows only once it is older than twice the lane's 60 s TTL (R21).
    let derived = rich_estate();
    let checks = Checks::Rollup {
        state: RollupState::Failure,
        counts: CheckCounts {
            passed: 3,
            failed: 2,
            pending: 0,
            skipped: 0,
            unrecognized: 0,
            total: 5,
        },
    };
    let facts = github_facts(&derived, pull_request(PrState::Open, checks), None);
    let mut scene = Scene::new(derived);
    let cells_line = |scene: &Scene| {
        let view = UiView {
            cockpit: &facts,
            ..scene.view()
        };
        let ui = selected(Selection::Chamber(chamber_id(FEAT)), 187, 42);
        layout(&view, &ui, 187, 42)
            .detail
            .and_then(|detail| {
                detail
                    .fact_lines
                    .iter()
                    .find(|line| line.text().starts_with(&kv("cells", "")))
                    .map(|line| (line.text().to_owned(), line.shows_pr()))
            })
            .unwrap_or_default()
    };
    let (fresh, shows_pr) = cells_line(&scene);
    assert!(
        shows_pr,
        "the cells line carries the PR's facts: drawing it asks gh"
    );
    assert!(
        fresh.ends_with("PR #12 draft · CI failing: 2 of 5 checks · no review yet · not merged"),
        "{fresh}"
    );
    // The answer was learned at 2 s; 120 s later it is exactly twice the TTL old — no age yet —
    // and one millisecond later it is older.
    scene.now = Some(at(122_000));
    let (boundary, _) = cells_line(&scene);
    assert!(boundary.ends_with("not merged"), "{boundary}");
    scene.now = Some(at(122_001));
    let (stale, _) = cells_line(&scene);
    assert!(stale.ends_with("not merged · 2m ago"), "{stale}");
}

#[test]
fn a_gone_upstream_is_said_and_a_stale_fact_says_its_age_while_fresh_ones_do_not() {
    // A `[gone]` upstream is a status line; an age only where a fact is older
    // than twice its lane's refresh (the fact lane's 10 s; R21). The stale fact is the status
    // counts: lines, ahead/behind and the last commit draw no age (ADR-0035's bugfix-2 addendum).
    let mut derived = rich_estate();
    let feat = &mut derived.crypts[0].chambers[1];
    feat.upstream = learned(Some(Upstream {
        name: RefName::new("refs/remotes/origin/feat".to_owned()),
        gone: true,
    }));
    feat.facts.changed = GitAnswer::known(2, at(0));
    feat.facts.untracked = GitAnswer::known(1, at(0));
    feat.facts.conflicted = GitAnswer::known(0, at(0));
    let mut scene = Scene::new(derived);
    let lines_of = |scene: &Scene| {
        let pane = pane_texts(scene, Selection::Chamber(chamber_id(FEAT)), 187, 42);
        let uncommitted = pane
            .iter()
            .find(|line| line.starts_with(&kv("uncommitted", "")))
            .cloned()
            .unwrap_or_default();
        (pane, uncommitted)
    };
    // At 20 s the counts are exactly twice the refresh old: no age.
    scene.now = Some(at(20_000));
    let (pane, uncommitted) = lines_of(&scene);
    assert_eq!(pane[4], kv("upstream", "origin/feat: gone"), "{pane:#?}");
    assert!(!uncommitted.contains(" ago"), "{uncommitted}");
    assert!(
        pane.iter().all(|line| !line.contains(" ago")),
        "nothing is older than twice the refresh: {pane:#?}"
    );
    // One millisecond later they are older.
    scene.now = Some(at(20_001));
    let (pane, uncommitted) = lines_of(&scene);
    assert!(
        uncommitted.ends_with("1 untracked · 20s ago"),
        "{uncommitted}"
    );
    assert_eq!(
        pane.iter().filter(|line| line.contains(" ago")).count(),
        1,
        "only the stale fact is aged (the others are 15 s old, under twice the refresh): \
         {pane:#?}"
    );
}

#[test]
fn an_answer_kept_by_its_oids_draws_no_age_and_status_keeps_its_age() {
    // ADR-0035's bugfix-2 addendum (G4): lines, each remote's ahead/behind and the last commit are
    // kept by the OIDs the refs lane still samples and never asked again meanwhile, so they draw
    // no age however old; status, the base and the cells line keep R21's.
    const FORTY_MINUTES: u64 = 40 * 60 * 1_000;
    let mut derived = rich_estate();
    let crypt = &mut derived.crypts[0];
    if let CryptKind::Repository { base, .. } = &mut crypt.kind
        && let GitAnswer::Known { learned, .. } = base
    {
        *learned = at(0);
    }
    let feat = &mut crypt.chambers[1];
    feat.location = GitAnswer::known(
        Location::Pushed(vec![PushedRemote {
            remote: RemoteName::new("origin".to_owned()),
            tip: oid(LOCAL_TIP),
            ahead_behind: GitAnswer::known((3, 1), at(0)),
        }]),
        at(0),
    );
    feat.facts.lines = GitAnswer::known((230, 41), at(0));
    feat.facts.changed = GitAnswer::known(2, at(0));
    feat.facts.untracked = GitAnswer::known(1, at(0));
    feat.facts.conflicted = GitAnswer::known(0, at(0));
    if let GitAnswer::Known { learned, .. } = &mut feat.facts.last_commit {
        *learned = at(0);
    }
    let mut scene = Scene::new(derived);
    scene.now = Some(at(FORTY_MINUTES));
    let pane = pane_texts(&scene, Selection::Chamber(chamber_id(FEAT)), 187, 42);
    let line = |key: &str| {
        pane.iter()
            .find(|line| line.starts_with(&kv(key, "")))
            .cloned()
            .unwrap_or_else(|| panic!("a {key} line: {pane:#?}"))
    };

    assert_eq!(
        line("lines"),
        kv("lines", "+230 \u{2212}41 · origin 3 ahead, 1 behind"),
        "lines and ahead/behind draw no age"
    );
    assert!(!line("last commit").contains(" ago"), "{pane:#?}");
    for aged in ["uncommitted", "base", "cells"] {
        assert!(
            line(aged).ends_with(" · 40m ago"),
            "{aged} keeps R21's age: {pane:#?}"
        );
    }
}

/// `FEAT`'s lines in the detail pane at 187 × 42 under `facts`, at the scene's frame.
fn pane_under(scene: &Scene, facts: &CockpitFacts) -> Vec<String> {
    let view = UiView {
        cockpit: facts,
        ..scene.view()
    };
    let ui = selected(Selection::Chamber(chamber_id(FEAT)), 187, 42);
    layout(&view, &ui, 187, 42)
        .detail
        .map(|detail| {
            detail
                .fact_lines
                .iter()
                .map(|line| line.text().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

/// The line of `pane` labelled `label`, or an empty string when it has none.
fn line_of(pane: &[String], label: &str) -> String {
    pane.iter()
        .find(|line| line.starts_with(&kv(label, "")))
        .cloned()
        .unwrap_or_default()
}

/// Cockpit facts with the `gh` lane switched off (`[github] pull_requests = false`).
fn lookups_off() -> CockpitFacts {
    CockpitFacts {
        github: Some(GithubFacts {
            pull_requests: false,
            ..GithubFacts::NONE
        }),
        ..CockpitFacts::EMPTY
    }
}

/// `origin/feat` as `FEAT`'s upstream, gone, learned at `millis`.
fn gone_upstream(millis: u64) -> GitAnswer<Option<Upstream>> {
    GitAnswer::known(
        Some(Upstream {
            name: RefName::new("refs/remotes/origin/feat".to_owned()),
            gone: true,
        }),
        at(millis),
    )
}

/// `FEAT` pushed to `origin`, 3 ahead and 1 behind as [`rich_estate`] has it, the location
/// learned at `millis`.
fn pushed_at(millis: u64) -> GitAnswer<Location> {
    GitAnswer::known(
        Location::Pushed(vec![PushedRemote {
            remote: RemoteName::new("origin".to_owned()),
            tip: oid(LOCAL_TIP),
            ahead_behind: learned((3, 1)),
        }]),
        at(millis),
    )
}

#[test]
fn a_stale_upstream_says_its_age_on_its_line_and_on_the_cells_words_resting_on_it() {
    // R21: the gone upstream's line ages once the upstream is older than twice the fact lane's
    // 10 s refresh — and so do the cells' words where they rest on it: a local-only branch whose
    // upstream is gone reads as pushed (Y7). A pushed branch's words rest on its location alone.
    let off = lookups_off();
    let mut derived = rich_estate();
    derived.crypts[0].chambers[1].upstream = gone_upstream(0);
    let mut scene = Scene::new(derived);
    let pushed = kv(
        "cells",
        "\u{2b13} \u{25a1} \u{25a1}  pushed · no PR read (PR lookups off)",
    );
    scene.now = Some(at(20_000));
    let pane = pane_under(&scene, &off);
    assert_eq!(
        line_of(&pane, "upstream"),
        kv("upstream", "origin/feat: gone"),
        "exactly twice the refresh: no age"
    );
    assert_eq!(line_of(&pane, "cells"), pushed);
    scene.now = Some(at(20_001));
    let pane = pane_under(&scene, &off);
    assert_eq!(
        line_of(&pane, "upstream"),
        kv("upstream", "origin/feat: gone · 20s ago")
    );
    assert_eq!(
        line_of(&pane, "cells"),
        pushed,
        "a pushed branch's words do not rest on its upstream"
    );

    let mut derived = rich_estate();
    let feat = &mut derived.crypts[0].chambers[1];
    feat.location = learned(Location::LocalOnly {
        tracks: Some(RefName::new("refs/remotes/origin/feat".to_owned())),
    });
    feat.upstream = gone_upstream(0);
    let mut scene = Scene::new(derived);
    let gone = "\u{2b13} \u{25a1} \u{25a1}  pushed, upstream since deleted · no PR read (PR lookups \
                off)";
    scene.now = Some(at(20_000));
    let pane = pane_under(&scene, &off);
    assert_eq!(line_of(&pane, "cells"), kv("cells", gone));
    assert_eq!(
        line_of(&pane, "upstream"),
        kv("upstream", "origin/feat: gone")
    );
    scene.now = Some(at(20_001));
    let pane = pane_under(&scene, &off);
    assert_eq!(
        line_of(&pane, "cells"),
        kv("cells", &format!("{gone} · 20s ago")),
        "the location is fresh, the upstream the words rest on is not"
    );
    assert_eq!(
        line_of(&pane, "upstream"),
        kv("upstream", "origin/feat: gone · 20s ago")
    );
}

#[test]
fn a_stale_location_ages_the_cells_words_it_explains_with_lookups_off() {
    // R21: with `gh` off the cells' words are git's alone; once the location is older than twice
    // the fact lane's refresh, the cells line says its age — and nothing else in the pane does.
    let off = lookups_off();
    let mut derived = rich_estate();
    derived.crypts[0].chambers[1].location = pushed_at(0);
    let mut scene = Scene::new(derived);
    let words = "\u{2b13} \u{25a1} \u{25a1}  pushed · no PR read (PR lookups off)";
    scene.now = Some(at(20_000));
    let pane = pane_under(&scene, &off);
    assert_eq!(line_of(&pane, "cells"), kv("cells", words));
    assert!(
        pane.iter().all(|line| !line.contains(" ago")),
        "exactly twice the refresh: no age anywhere: {pane:#?}"
    );
    scene.now = Some(at(20_001));
    let pane = pane_under(&scene, &off);
    assert_eq!(
        line_of(&pane, "cells"),
        kv("cells", &format!("{words} · 20s ago"))
    );
    assert_eq!(
        pane.iter().filter(|line| line.contains(" ago")).count(),
        1,
        "only the cells line rests on the stale location: {pane:#?}"
    );
}

#[test]
fn when_git_and_gh_both_explain_the_cells_the_stale_ones_age_shows() {
    // R21 with no PR: the words rest on git's location (10 s refresh) and on `gh`'s answer (60 s
    // TTL). Whichever is older than twice its lane's refresh says its age — a fresh `gh` answer
    // never hides a stale location — and when both are, the older one's.
    let words = "\u{2b13} \u{25a1} \u{25a1}  pushed · no PR";
    let no_pr = |millis| PrAnswer::Known {
        value: PrFacts::NoPullRequest,
        learned: at(millis),
    };
    // (location learned, gh learned, now, the age the line ends with)
    let cases: [(u64, u64, u64, &str); 7] = [
        // Fresh, both.
        (LEARNED, 2_000, 6_000, ""),
        // gh stale alone: at exactly twice its TTL no age, a millisecond later its own.
        (110_000, 2_000, 122_000, ""),
        (110_000, 2_000, 122_001, " · 2m ago"),
        // git stale alone, gh fresh: the location's age, not hidden by the fresh answer.
        (0, 2_000, 20_000, ""),
        (0, 2_000, 20_001, " · 20s ago"),
        // Both stale: the older one's age (the location's 200 s, not gh's 140 s).
        (0, 60_000, 200_000, " · 3m ago"),
        // Both stale, gh the older: gh's 200 s, not the location's 140 s.
        (60_000, 0, 200_000, " · 3m ago"),
    ];
    for (location, gh, now, age) in cases {
        let mut derived = rich_estate();
        derived.crypts[0].chambers[1].location = pushed_at(location);
        let facts = github_facts(&derived, no_pr(gh), None);
        let mut scene = Scene::new(derived);
        scene.now = Some(at(now));
        assert_eq!(
            line_of(&pane_under(&scene, &facts), "cells"),
            kv("cells", &format!("{words}{age}")),
            "location learned at {location}, gh at {gh}, now {now}"
        );
    }
}

#[test]
fn the_preview_drops_a_screens_blank_tail_and_a_blank_screen_says_so() {
    // X4 (6): text at the top of a mostly blank screen is shown, not the blank rows below it; a
    // screen blank throughout reads one dim line.
    let mut rows: Vec<&str> = vec!["$ cargo test", "test result: ok"];
    rows.extend(std::iter::repeat_n("      ", 58));
    let frame = preview_frame(&previewing(5_000, Some(read_of_pane_7(&rows))), WIDE, 40);
    let detail = detail_text(&frame);
    let Some(header) = detail
        .iter()
        .position(|line| line.starts_with("── Preview · pane 7"))
    else {
        panic!("the preview's rule line is drawn: {frame:#?}");
    };
    assert_eq!(detail[header + 1], "$ cargo test", "{detail:#?}");
    assert_eq!(detail[header + 2], "test result: ok");

    let blank = vec!["   "; 60];
    let frame = preview_frame(&previewing(5_000, Some(read_of_pane_7(&blank))), WIDE, 40);
    let detail = detail_text(&frame);
    let Some(header) = detail
        .iter()
        .position(|line| line.starts_with("── Preview · pane 7"))
    else {
        panic!("the preview's rule line is drawn: {frame:#?}");
    };
    assert_eq!(detail[header + 1], "blank screen");
    // Above the box's bottom border (the frame's last line but one; the footer is the last).
    let bottom = detail.len() - 2;
    assert!(
        detail[header + 2..bottom].iter().all(String::is_empty),
        "nothing else inside the box: {detail:#?}"
    );
}

#[test]
fn the_actions_are_indented_two_cells_in_every_kind_and_their_zones_follow() {
    // Slice 6 visual pass (the toy's `actions`): each action line starts two cells in, as the
    // labelled lines do; every zone is the label's own cells on screen.
    let scene = Scene::new(estate());
    let view = scene.view();
    for selection in [
        Selection::Crypt(crypt_id(REPO)),
        Selection::Chamber(chamber_id(FEAT)),
        waiting_row(),
        busy_row(),
    ] {
        // EDITED (Arc 18 slice 2, ADR-0037 "No L"): the facts form's narrowest frame, 125, and
        // 132, whose pane is L's at 120 (was [120, WIDE]).
        for width in [125_u16, 132, WIDE] {
            let ui = selected(selection.clone(), width, 40);
            let frame = layout(&view, &ui, width, 40);
            let Some(detail) = &frame.detail else {
                panic!("{width} columns draw the pane");
            };
            assert!(!detail.action_zones.is_empty(), "{selection:?} at {width}");
            let buffer = draw_buffer(width, 40, &view, &ui);
            for y in detail.actions.y..detail.actions.y + detail.actions.height {
                let first = detail
                    .action_zones
                    .iter()
                    .filter(|zone| zone.area.y == y)
                    .map(|zone| zone.area.x)
                    .min();
                assert_eq!(
                    first,
                    Some(detail.facts.x + 2),
                    "{selection:?} at {width}: line {y} starts two cells in"
                );
                assert_eq!(
                    text(&buffer, detail.facts.x, y, 2),
                    "",
                    "the indent is blank"
                );
            }
            for zone in &detail.action_zones {
                assert_eq!(
                    text(&buffer, zone.area.x, zone.area.y, zone.area.width),
                    zone.label,
                    "{selection:?} at {width}: the zone is the label's cells"
                );
                assert!(
                    zone.area.x + zone.area.width <= detail.facts.x + detail.facts.width,
                    "{selection:?} at {width}: inside the box"
                );
            }
        }
    }
}

#[test]
fn the_preview_follows_one_blank_line_under_a_dim_rule_carrying_its_pane_and_age() {
    // Slice 6 visual pass (the toy's `── preview ───`): the actions, one blank line, the rule
    // line with the read's pane and age after the word `preview`, then the read's rows.
    let facts = previewing(5_000, Some(read_of_pane_7(&["first row", "last row"])));
    let scene = Scene::new(estate());
    let view = UiView {
        cockpit: &facts,
        ..scene.view()
    };
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"): 132, whose pane is L's at 120 (was [120, WIDE]);
    // the facts form's narrower 125-column pane cuts this header, which this test does not claim.
    for width in [132_u16, WIDE] {
        let ui = selected(busy_row(), width, 40);
        let frame = layout(&view, &ui, width, 40);
        let Some(detail) = &frame.detail else {
            panic!("{width} columns draw the pane");
        };
        let Some(preview) = detail.preview else {
            panic!("{width}: room for the preview");
        };
        let buffer = draw_buffer(width, 40, &view, &ui);
        let (x, inner) = (detail.facts.x, detail.facts.width);
        assert_eq!(
            text(&buffer, x, preview.y - 1, inner),
            "",
            "{width}: one blank line"
        );
        let rule = text(&buffer, x, preview.y, inner);
        assert!(
            rule.starts_with("── Preview · pane 7 · read 1s ago ─"),
            "{width}: {rule:?}"
        );
        assert_eq!(
            rule.chars().count(),
            38.min(usize::from(inner)),
            "{width}: the toy's fixed rule width, within the pane"
        );
        let dim = UiState::new()
            .design()
            .theme()
            .color(agentlemancer_ui::RoleName::TextDim);
        assert_eq!(
            buffer.cell((x, preview.y)).map(|cell| cell.fg),
            Some(dim),
            "{width}: the rule is dim"
        );
        assert_eq!(text(&buffer, x, preview.y + 1, inner), "first row");
        assert_eq!(text(&buffer, x, preview.y + 2, inner), "last row");
    }
}

/// The right-to-left override: a valid character in a git branch name, a folder and a title, which
/// the inert boundary spells `<U+202E>` (`ADR-0026`) and which must never reach the buffer raw.
const RLO: char = '\u{202e}';

/// The detail pane's own cells for `selection` at 187 × 42 — its title on the box's top border,
/// then every line inside the box — never the list beside it, which draws titles of its own.
fn drawn_pane(scene: &Scene, selection: Selection) -> Vec<String> {
    let view = scene.view();
    let ui = selected(selection, 187, 42);
    let Some(detail) = layout(&view, &ui, 187, 42).detail else {
        panic!("187 columns draw the detail pane");
    };
    let buffer = draw_buffer(187, 42, &view, &ui);
    (detail.area.y..detail.area.y + detail.area.height)
        .map(|y| text(&buffer, detail.facts.x, y, detail.facts.width))
        .collect()
}

#[test]
fn foreign_text_on_the_curated_pane_is_drawn_inert_wherever_it_is_interpolated() {
    // Saboteur S-13 (ADR-0026): every foreign string the curated pane interpolates
    // — the agent pane's branch first (the selected agent's worktree line), then the worktree
    // pane's branch, its gone upstream, its remote, its agents' and places' titles, the agent's
    // title on the border and the project's path — is minted inert: each reads its placeholder,
    // so the character's presence is never lost, and none reaches the buffer raw.
    let mut derived = rich_estate();
    let path = format!("/w/agm{RLO}ancer");
    derived.crypts[0].id = CryptId::new(PathBuf::from(&path));
    let feat = &mut derived.crypts[0].chambers[1];
    feat.branch = Some(BranchName::new(format!("feat{RLO}tail")));
    feat.upstream = learned(Some(Upstream {
        name: RefName::new(format!("refs/remotes/origin/up{RLO}stream")),
        gone: true,
    }));
    feat.location = learned(Location::Pushed(vec![PushedRemote {
        remote: RemoteName::new(format!("or{RLO}igin")),
        tip: oid(LOCAL_TIP),
        ahead_behind: learned((3, 1)),
    }]));
    for card in &mut derived.cards {
        card.title = card.title.replacen(' ', &format!(" {RLO}"), 1);
    }
    let scene = Scene::new(derived);
    let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
    let holds = |pane: &[String], line: &str, spelled: &str| {
        assert!(
            pane.iter()
                .any(|drawn| drawn.starts_with(line) && drawn.contains(spelled)),
            "{line:?} holds {spelled:?}:\n{}",
            pane.join("\n")
        );
    };

    let agent = drawn_pane(&scene, waiting_row());
    holds(
        &agent,
        &kv("worktree", ""),
        &inert(&format!("feat{RLO}tail")),
    );
    assert!(
        agent[0].contains(&inert(&format!("fix {RLO}the parser"))),
        "the title on the border: {:?}",
        agent[0]
    );

    let worktree = drawn_pane(&scene, Selection::Chamber(chamber_id(FEAT)));
    holds(
        &worktree,
        &kv("branch", ""),
        &inert(&format!("feat{RLO}tail")),
    );
    holds(
        &worktree,
        &kv("upstream", ""),
        &inert(&format!("origin/up{RLO}stream: gone")),
    );
    holds(&worktree, &kv("lines", ""), &inert(&format!("or{RLO}igin")));
    holds(&worktree, "  ", &inert(&format!("read {RLO}the spec")));
    holds(
        &worktree,
        "  pane 12",
        &inert(&format!("build {RLO}the lanes")),
    );

    let project = drawn_pane(&scene, Selection::Crypt(CryptId::new(PathBuf::from(&path))));
    holds(&project, &kv("path", ""), &inert(&path));

    for (kind, pane) in [
        ("agent", &agent),
        ("worktree", &worktree),
        ("project", &project),
    ] {
        assert!(
            pane.iter().all(|line| !line.contains(RLO)),
            "the {kind} pane draws nothing raw:\n{}",
            pane.join("\n")
        );
    }
}

#[test]
fn the_short_forms_overflow_line_names_the_key_that_shows_every_hidden_fact() {
    // s2-reveal-r3 F-1: the short form keeps its own overflow route. An agent's hidden facts are
    // behind `I`, a worktree's behind `i` (`FullFactsRoute`); the facts-form tests at 173 columns
    // never reach `detail_short`. 124 × 6 leaves the box three inner rows: two facts and the line.
    const WIDTH: u16 = 124;
    const HEIGHT: u16 = 6;
    let scene = short_scene();
    let view = scene.view();
    for (selection, with, route, subject) in [
        (
            waiting_row(),
            'I',
            FullFactsRoute::AgentInfoKey,
            InfoSubject::Card(id("wait-a")),
        ),
        (
            Selection::Chamber(chamber_id(FEAT)),
            'i',
            FullFactsRoute::InfoKey,
            InfoSubject::Chamber(chamber_id(FEAT)),
        ),
    ] {
        let tall: Vec<String> = layout(
            &view,
            &short_ui(GlyphTier::Unicode, Some(selection.clone()), WIDTH),
            WIDTH,
            30,
        )
        .detail
        .map(|detail| {
            detail
                .fact_lines
                .iter()
                .map(|line| line.text().to_owned())
                .collect()
        })
        .unwrap_or_default();
        let mut ui = short_ui(GlyphTier::Unicode, Some(selection.clone()), WIDTH);
        ui.set_frame_size(WIDTH, HEIGHT);
        let Some(detail) = layout(&view, &ui, WIDTH, HEIGHT).detail else {
            panic!("{subject:?}: {WIDTH} columns draw the pane");
        };
        assert_eq!(detail.form, PaneForm::Short, "{subject:?}");
        let Some(overflow) = detail.overflow else {
            panic!(
                "{subject:?}: {HEIGHT} rows cannot hold {} facts",
                tall.len()
            );
        };
        assert_eq!(overflow.route, route, "{subject:?}");
        let shown: Vec<String> = detail
            .fact_lines
            .iter()
            .map(|line| line.text().to_owned())
            .collect();
        assert_eq!(shown.len(), 2, "{subject:?}: two facts above the line");
        assert_eq!(
            shown[..],
            tall[..2],
            "{subject:?}: the first facts, in order"
        );
        assert_eq!(
            usize::from(overflow.hidden_lines) + shown.len(),
            tall.len(),
            "{subject:?}: the line counts exactly what is not drawn"
        );
        let buffer = draw_buffer(WIDTH, HEIGHT, &view, &ui);
        let inner = WIDTH - PANE_X - 2;
        assert_eq!(
            text(
                &buffer,
                PANE_X + 1,
                detail.facts.y + detail.facts.height - 1,
                inner
            ),
            format!("… {} more — {with} shows them all", overflow.hidden_lines),
            "{subject:?}"
        );
        // The key it names opens every fact of the same subject, the hidden ones included.
        let (overlay, drawn) = overlay_lines(&scene, selection, with);
        let hidden_harness = matches!(subject, InfoSubject::Card(_));
        assert_eq!(
            overlay,
            Overlay::Info {
                subject,
                scroll: 0,
                back: None
            }
        );
        if hidden_harness {
            assert!(
                !shown.iter().any(|fact| fact.contains("claude-code"))
                    && drawn.iter().any(|line| line.contains("claude-code")),
                "the agent's harness is hidden in the pane and drawn by I:\n{}",
                drawn.join("\n")
            );
        }
    }
}

#[test]
fn the_short_forms_reason_is_the_rows_honesty_word_else_its_cause_wrapped_whole() {
    // s2-reveal-r4 F-1: the short form's own call for the agent's reason is the row's (honesty
    // word, else the Cause, else the state word); the other short-form tests only ever see the
    // state word. Expected lines written out, not asked of the production reason helper; read
    // through `short_form`, which checks the laid-out lines are the drawn cells. At 105 the box has
    // ten inner cells, so the state fact `◆ Waiting 4s` takes two lines and `attention
    // unconfirmed` three.
    for (reason, expected_105, expected_124) in [
        (
            StateReason::SignalsAgree,
            &["permission"][..],
            &["permission"][..],
        ),
        (
            StateReason::AttentionUncorroborated,
            &["attention", "unconfirme", "d"][..],
            &["attention unconfirmed"][..],
        ),
    ] {
        let mut scene = short_scene();
        for card in &mut scene.derived.cards {
            if card.id == id("wait-a") {
                card.cause = Some(Cause::Permission);
                card.reason = reason;
            }
        }
        for tier in [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii] {
            for (width, state_lines, expected) in [(105, 2, expected_105), (124, 1, expected_124)] {
                let ui = short_ui(tier, Some(waiting_row()), width);
                let (_, facts) = short_form(&scene, &ui, width);
                let reason_lines: Vec<&str> = facts
                    .iter()
                    .skip(state_lines)
                    .take(expected.len())
                    .map(String::as_str)
                    .collect();
                assert_eq!(
                    reason_lines, expected,
                    "{reason:?} {tier:?} at {width}: the reason follows the state fact: {facts:#?}"
                );
                assert!(
                    !facts.iter().any(|fact| fact == "Waiting"),
                    "{reason:?} {tier:?} at {width}: the state word is not the reason: {facts:#?}"
                );
            }
        }
    }
}

#[test]
fn the_short_forms_worktree_title_and_branch_draw_a_foreign_bidi_character_as_its_placeholder() {
    // Saboteur S-17, S-18 (`ADR-0026`): the short form interpolates two foreign names —
    // the linked worktree's short name in its border title and its branch on a fact line — each
    // minted inert at the interpolation, so U+202E is drawn as its visible placeholder: neither
    // raw nor silently dropped (a dropped character makes two names look alike).
    const PLACEHOLDER: &str = "a<U+202E>b";
    let mut scene = short_scene();
    let feat = &mut scene.derived.crypts[0].chambers[1];
    assert_eq!(feat.id, chamber_id(FEAT), "test setup: the linked worktree");
    "a\u{202e}b".clone_into(&mut feat.short);
    feat.branch = Some(agentlemancer_core::git_facts::BranchName::new(
        "a\u{202e}b".to_owned(),
    ));
    for tier in TIERS {
        for width in [105, 124] {
            let context = format!("{tier:?} at {width}");
            let ui = short_ui(tier, Some(Selection::Chamber(chamber_id(FEAT))), width);
            let (border, lines) = short_form(&scene, &ui, width);
            assert!(
                lines.iter().any(|line| line == PLACEHOLDER),
                "{context}: the branch line is the placeholder: {lines:#?}"
            );
            assert!(
                !lines
                    .iter()
                    .chain([&border])
                    .any(|text| text.contains('\u{202e}')),
                "{context}: no raw U+202E"
            );
            if width == 124 {
                assert!(
                    border.ends_with(PLACEHOLDER),
                    "{context}: the title names the worktree inert: {border:?}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The ledger block of `I` (ADR-0049)
// ---------------------------------------------------------------------------------------------

#[test]
fn the_ledger_block_ages_a_stale_reading_from_the_change_and_its_last_read_from_the_read() {
    // A reading taken at 1 s whose source changed at 10 s, drawn at 12 s: it has been stale for
    // 2 s and was last read 11 s ago — two different origins. Reading one's age
    // for the other would tell the operator a fresh change is an old one.
    use agentlemancer_core::ledger::{
        Coverage, Fact, FactSource, LaneEpoch, LedgerAnswer, LedgerBook, LedgerFacts,
        LedgerReading, LedgerRequestId, SourceGeneration, Sourced, Usd, Validity,
    };
    let card = id("wait-a");
    let mut facts = LedgerFacts::pending();
    facts.turns = Sourced::new(Fact::Exact(3), FactSource::Transcript);
    facts.cost = Sourced::new(
        Fact::Estimated(Usd::from_nanos(13_006_000)),
        FactSource::PriceTable,
    );
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    let installed = book.install(LedgerAnswer {
        card: card.clone(),
        validity: Validity {
            request: LedgerRequestId::new(1),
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
    assert!(matches!(
        installed,
        agentlemancer_core::ledger::Installed::Accepted(_)
    ));
    book.dirty(&card, at(10_000), LaneEpoch::new(1));

    let mut scene = Scene::new(estate());
    scene.now = Some(at(12_000));
    let cockpit = CockpitFacts {
        ledger: Some(book),
        ..CockpitFacts::EMPTY
    };
    let view = UiView {
        cockpit: &cockpit,
        ..scene.view()
    };
    let mut ui = selected(waiting_row(), 120, 60);
    assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
    let shown = lines(&draw_buffer(120, 60, &view, &ui));
    let text = shown.join("\n");
    let line = |needle: &str| {
        shown
            .iter()
            .find(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("no `{needle}` line in\n{text}"))
    };
    assert!(
        line("ledger: Claude Code transcript").contains("stale 2s"),
        "the block is stale for 2 s:\n{text}"
    );
    assert!(
        line("turns:").contains("stale 2s"),
        "a fact is stale for as long as the block:\n{text}"
    );
    assert!(
        line("last read:").contains("11s ago"),
        "the reading itself was taken 11 s ago:\n{text}"
    );
    assert!(
        !text.contains("stale 11s"),
        "no fact is stale since its read:\n{text}"
    );
}
