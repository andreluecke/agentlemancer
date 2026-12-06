//! Arc 15 slice 6 acceptance, the UI half: `enter` and the
//! click on an armed worktree row (Arc 18: its third) decide 0, 1 or ≥2 places from the `Derived`
//! on screen and always send an explicit `GoChoice`; the go-to picker groups the places by window
//! and tab, marks a parked one, offers the two create rows, preselects the most recently focused
//! place, and says `tab order` when nothing has been seen.
//!
//! Every fixture is built by hand and driven through the crate's public seam: `handle_key`,
//! `handle_mouse`, `draw` on a `TestBackend`, and `UiState::note_focus` for the ranking — the
//! shell-side numbering is `agentlemancer::run`'s own tests.

use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, InertText, ListingProvenance, ListingState, PaneId, Place, SessionId, StateReason,
    TabId, TickId, TrackingState, VerifiedPane, WindowId,
};
use agentlemancer_core::git_facts::{ChamberFacts, FolderPresence, GitAnswer};
use agentlemancer_core::plan::{GoChoice, Intent};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, FocusSeq, GO_PICKER_TAB_ORDER, KeyCode, KeyEvent, KeyModifiers,
    KeyOutcome, MouseButton, MouseEvent, MouseEventKind, Notices, Overlay, Selection, StateSince,
    UiState, UiView, draw, handle_key, handle_mouse,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const REPO: &str = "/w/tombyard";
const FEAT: &str = "/w/tombyard-feat";

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(session: &str, state: CardState, title: &str) -> Card {
    Card {
        id: id(session),
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from(FEAT),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

/// A place in `window`/`tab`, its cwd `cwd`, its tab titled `tab_title`.
fn place(pane: u64, window: u64, tab: u64, cwd: &str) -> Place {
    Place {
        pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
        window: WindowId::new(window),
        tab: TabId::new(tab),
        parked: false,
        tab_title: Some(InertText::from_untrusted("build")),
        cwd: PathBuf::from(cwd),
        card: None,
    }
}

/// The linked worktree row at `FEAT`, its folder known present, holding `places`.
fn feat(places: Vec<Place>) -> Chamber {
    Chamber {
        id: ChamberId::new(PathBuf::from(FEAT)),
        short: "tombyard-feat".to_owned(),
        title: "tombyard-feat".to_owned(),
        branch: None,
        main: false,
        tree: agentlemancer_core::domain::TreeKind::Working,
        folder: GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(1)),
        hidden: false,
        created: GitAnswer::NotAsked,
        head: GitAnswer::NotAsked,
        locked: GitAnswer::NotAsked,
        prunable: GitAnswer::NotAsked,
        listing: ListingProvenance::Resolved,
        location: GitAnswer::NotAsked,
        upstream: GitAnswer::NotAsked,
        facts: ChamberFacts::not_asked(),
        cards: Vec::new(),
        places,
    }
}

fn derived(places: Vec<Place>, cards: Vec<Card>) -> Derived {
    let chamber = feat(places);
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(REPO)),
            title: "tombyard".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            cards: chamber.cards.clone(),
            chambers: vec![chamber],
        }],
        cards,
        hidden_crypts: Vec::new(),
    }
}

/// One frame's inputs, owned so a `UiView` can borrow them.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    fn new(derived: Derived) -> Self {
        Self {
            derived,
            tracking: TrackingState::default(),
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
}

fn rendered(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn feat_id() -> ChamberId {
    ChamberId::new(PathBuf::from(FEAT))
}

/// The UI with the `FEAT` worktree row selected.
fn on_feat() -> UiState {
    let mut ui = UiState::new();
    ui.select(Selection::Chamber(feat_id()));
    ui
}

fn go(choice: GoChoice) -> KeyOutcome {
    KeyOutcome::Act(Intent::GoToChamber {
        chamber: feat_id(),
        choice,
    })
}

#[test]
fn enter_on_a_worktree_row_with_no_place_opens_a_new_tab() {
    let scene = Scene::new(derived(Vec::new(), Vec::new()));
    let mut ui = on_feat();

    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &scene.view()),
        go(GoChoice::NewTab)
    );
    assert_eq!(ui.overlay(), &Overlay::None, "no picker for zero places");
}

#[test]
fn enter_on_a_worktree_row_with_one_place_names_that_pane_parked_or_not() {
    // The UI names the place; `plan` decides activate versus Call (core `go_to_chamber.rs`).
    for parked in [false, true] {
        let mut only = place(7, 1, 3, FEAT);
        only.parked = parked;
        let scene = Scene::new(derived(vec![only], Vec::new()));
        let mut ui = on_feat();

        assert_eq!(
            handle_key(press(KeyCode::Enter), &mut ui, &scene.view()),
            go(GoChoice::Place(PaneId::new(7))),
            "parked: {parked}"
        );
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

#[test]
fn enter_with_two_or_more_places_opens_the_picker_on_the_most_recently_focused_place() {
    let scene = Scene::new(derived(
        vec![
            place(7, 1, 3, FEAT),
            place(8, 1, 3, FEAT),
            place(9, 2, 5, FEAT),
        ],
        Vec::new(),
    ));
    let view = scene.view();
    let mut ui = on_feat();
    ui.note_focus(PaneId::new(9), FocusSeq::new(1));
    ui.note_focus(PaneId::new(8), FocusSeq::new(2));

    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.overlay(),
        &Overlay::GoToPicker {
            chamber: feat_id(),
            selected: GoChoice::Place(PaneId::new(8)),
        },
        "the highest sequence number is preselected, not the first in tab order"
    );

    // `j` walks the places in (window, tab, pane) order, then the two create rows, and stops.
    let mut walked = Vec::new();
    for _ in 0..5 {
        let _ = handle_key(press(KeyCode::Char('j')), &mut ui, &view);
        let Overlay::GoToPicker { selected, .. } = ui.overlay() else {
            panic!("the picker stays open while moving");
        };
        walked.push(*selected);
    }
    assert_eq!(
        walked,
        vec![
            GoChoice::Place(PaneId::new(9)),
            GoChoice::NewTab,
            GoChoice::InPortal,
            GoChoice::InPortal,
            GoChoice::InPortal,
        ]
    );
    let _ = handle_key(press(KeyCode::Char('k')), &mut ui, &view);

    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        go(GoChoice::NewTab),
        "enter sends the highlighted choice, explicitly"
    );
    assert_eq!(ui.overlay(), &Overlay::None, "and closes the picker");

    let _ = handle_key(press(KeyCode::Enter), &mut ui, &view);
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None, "esc closes without sending");
}

#[test]
fn without_any_focus_seen_the_picker_preselects_tab_order_and_its_footer_says_so() {
    let scene = Scene::new(derived(
        vec![place(7, 1, 3, FEAT), place(9, 2, 5, FEAT)],
        Vec::new(),
    ));
    let view = scene.view();
    let mut ui = on_feat();
    // A pane outside this worktree was seen: it ranks none of these places.
    ui.note_focus(PaneId::new(40), FocusSeq::new(3));

    let _ = handle_key(press(KeyCode::Enter), &mut ui, &view);
    assert_eq!(
        ui.overlay(),
        &Overlay::GoToPicker {
            chamber: feat_id(),
            selected: GoChoice::Place(PaneId::new(7)),
        }
    );
    let lines = rendered(40, 20, &view, &ui);
    assert!(
        lines.iter().any(|line| line == GO_PICKER_TAB_ORDER),
        "{}",
        lines.join("\n")
    );

    ui.note_focus(PaneId::new(9), FocusSeq::new(4));
    let lines = rendered(40, 20, &view, &ui);
    assert!(
        !lines.iter().any(|line| line.contains("tab order")),
        "a place seen by either source ends the tab-order claim:\n{}",
        lines.join("\n")
    );
}

#[test]
fn the_picker_groups_places_by_window_and_tab_marks_a_parked_one_and_offers_two_create_rows() {
    let mut parked = place(8, 1, 3, "/w/tombyard-feat/deep/er");
    parked.parked = true;
    parked.card = Some(id("busy"));
    let mut other = place(9, 2, 5, FEAT);
    other.tab_title = Some(InertText::from_untrusted("notes"));
    let scene = Scene::new(derived(
        vec![place(7, 1, 3, FEAT), parked, other],
        vec![card("busy", CardState::Busy, "lanes")],
    ));
    let view = scene.view();
    let mut ui = on_feat();
    ui.note_focus(PaneId::new(7), FocusSeq::new(1));
    let _ = handle_key(press(KeyCode::Enter), &mut ui, &view);

    let lines = rendered(60, 20, &view, &ui);
    let text = lines.join("\n");
    let at = |needle: &str| {
        lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("no line holds {needle:?}:\n{text}"))
    };
    assert!(lines[0].starts_with("go to tombyard-feat"), "{text}");
    let first_group = at("window 1 · tab 3  build");
    assert!(
        lines[at("pane 7  in .")].ends_with("pane 7  in ."),
        "{text}"
    );
    let parked_line = &lines[at("pane 8")];
    assert!(parked_line.contains("in ./deep/er"), "{text}");
    assert!(parked_line.contains("lanes"), "the agent's title: {text}");
    assert!(
        parked_line.ends_with("shadowrealm (parked)"),
        "a parked place says so: {text}"
    );
    let second_group = at("window 2 · tab 5  notes");
    let new_tab = at("new tab here");
    let portal = at("in the Portal");
    assert!(
        first_group < at("pane 7") && at("pane 8") < second_group && second_group < at("pane 9"),
        "{text}"
    );
    assert!(at("pane 9") < new_tab && new_tab < portal, "{text}");
    assert!(
        lines[at("pane 7")].starts_with("> pane 7"),
        "the preselected place is marked: {text}"
    );

    // At the design width the parked mark is reserved first: a long title gives way before it.
    let narrow = rendered(40, 20, &view, &ui);
    assert!(
        narrow
            .iter()
            .any(|line| line.contains("pane 8") && line.ends_with("shadowrealm (parked)")),
        "{}",
        narrow.join("\n")
    );
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

#[test]
fn the_picker_renders_foreign_strings_inert() {
    let mut evil = place(7, 1, 3, "/w/tombyard-feat/\u{1b}[31mred\u{202E}");
    evil.tab_title = Some(InertText::from_untrusted("tab\u{1b}]0;owned\u{7}\u{2066}"));
    let scene = Scene::new(derived(vec![evil, place(8, 1, 3, FEAT)], Vec::new()));
    let view = scene.view();
    let mut ui = on_feat();
    let _ = handle_key(press(KeyCode::Enter), &mut ui, &view);

    let lines = rendered(60, 20, &view, &ui);
    for line in &lines {
        assert!(
            !line
                .chars()
                .any(|ch| ch.is_control() || is_bidi_control(ch)),
            "a foreign byte reached the screen raw: {line:?}"
        );
    }
    assert!(
        lines.iter().any(|line| line.contains("pane 7")),
        "{}",
        lines.join("\n")
    );
}

#[test]
fn a_cards_hostile_title_reaches_the_picker_as_visible_placeholders() {
    // F-2 (slice-6 review): the agent's title is the Harness's bytes. ADR-0026 wants each control
    // and bidi character drawn as a visible placeholder, not silently dropped by the renderer.
    let mut agent = place(7, 1, 3, FEAT);
    agent.card = Some(id("hostile"));
    // An empty title falls back to the folder, which is minted once and never twice.
    let mut nameless = place(8, 1, 3, FEAT);
    nameless.card = Some(id("nameless"));
    let mut untitled = card("nameless", CardState::Idle, "");
    untitled.folder = PathBuf::from("/w/tombyard-feat/dir\u{1b}x");
    let scene = Scene::new(derived(
        vec![agent, nameless],
        vec![
            card(
                "hostile",
                CardState::Busy,
                "agent\u{1b}]0;owned\u{7}\u{202E}END",
            ),
            untitled,
        ],
    ));
    let view = scene.view();
    let mut ui = on_feat();
    let _ = handle_key(press(KeyCode::Enter), &mut ui, &view);

    let lines = rendered(140, 20, &view, &ui);
    let text = lines.join("\n");
    let line = |pane: &str| {
        lines
            .iter()
            .find(|line| line.contains(pane))
            .unwrap_or_else(|| panic!("no line for {pane}:\n{text}"))
    };
    assert!(
        line("pane 7").ends_with("agent<U+001B>]0;owned<U+0007><U+202E>END"),
        "{text}"
    );
    assert!(line("pane 8").ends_with("dir<U+001B>x"), "{text}");
    assert_eq!(
        line("pane 8").matches("<U+").count(),
        1,
        "the folder fallback is encoded exactly once: {text}"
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

#[test]
fn a_click_selects_a_worktree_row_a_second_arms_it_and_a_third_goes_there() {
    // REWRITTEN (Arc 18, C2; was `a_click_selects_a_worktree_row_and_a_second_
    // click_goes_there`): a worktree row clicks like an agent's — the second click arms it, and
    // going there is the third. The claim is kept: a click meant to select never opens a tab.
    let scene = Scene::new(derived(Vec::new(), Vec::new()));
    let view = scene.view();
    let mut ui = UiState::new();
    let lines = rendered(40, 20, &view, &ui);
    let y = lines
        .iter()
        .position(|line| line.contains("tombyard-feat"))
        .and_then(|y| u16::try_from(y).ok())
        .unwrap_or_else(|| panic!("the row is drawn:\n{}", lines.join("\n")));

    assert_eq!(
        handle_mouse(left_click(6, y), &mut ui, &view, 40, 20),
        KeyOutcome::Handled,
        "the first click only selects: a click meant to select never opens a tab"
    );
    assert_eq!(ui.selection(), Some(&Selection::Chamber(feat_id())));
    assert_eq!(
        handle_mouse(left_click(6, y), &mut ui, &view, 40, 20),
        KeyOutcome::Handled,
        "the second click arms it and opens nothing either"
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::chamber),
        Some(&feat_id())
    );
    assert_eq!(
        handle_mouse(left_click(6, y), &mut ui, &view, 40, 20),
        go(GoChoice::NewTab),
        "the third click goes there, as enter would"
    );
    assert!(ui.armed().is_none(), "going there disarms");
}

#[test]
fn a_held_choice_is_sent_as_is_after_its_row_leaves_the_frame() {
    // r5 F-5, UI half: the picker opened on one frame; the next frame no longer draws the
    // worktree. `enter` still sends the user's explicit choice — `plan` refuses it.
    let first = Scene::new(derived(
        vec![place(7, 1, 3, FEAT), place(8, 1, 3, FEAT)],
        Vec::new(),
    ));
    let mut ui = on_feat();
    let _ = handle_key(press(KeyCode::Enter), &mut ui, &first.view());

    let mut gone = derived(Vec::new(), Vec::new());
    gone.crypts.clear();
    let next = Scene::new(gone);
    let view = next.view();
    let lines = rendered(40, 20, &view, &ui);
    assert!(
        lines
            .iter()
            .any(|line| line.contains("not drawn this tick")),
        "{}",
        lines.join("\n")
    );
    assert_eq!(
        handle_key(press(KeyCode::Char('j')), &mut ui, &view),
        KeyOutcome::Ignored,
        "nothing to move over"
    );
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        go(GoChoice::Place(PaneId::new(7)))
    );
}
