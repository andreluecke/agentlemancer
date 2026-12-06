//! Arc 16 slice 2 acceptance (R32, R38): the cockpit's action zones are keys.
//!
//! A click on a detail-pane action label is dispatched as the key the label advertises, through
//! the same `handle_key` call with the same state and view — so for every zone `detail_actions`
//! draws, a click and a press give the same outcome and the same resulting `UiState`, and no
//! zone is drawn whose key would be ignored. The words come from the entry's current state.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    AttributedProcess, Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId,
    CryptKind, Fold, HarnessKind, InertText, ListingProvenance, ListingState, PaneId, Place,
    SessionId, StateReason, TabId, TickId, TrackingState, TrackingStateParts, VerifiedPane,
    WindowId,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::plan::{
    Confirmation, ConfirmationDefault, ConfirmationReason, GoChoice, Intent,
};
use agentlemancer_core::ports::Pid;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::render::{FrameLayout, frame_layout};
use agentlemancer_ui::{
    CatalogView, CockpitFacts, InfoSubject, KeyCode, KeyEvent, KeyModifiers, KeyOutcome,
    MouseButton, MouseEvent, MouseEventKind, Notices, Overlay, Row, Section, Selection, StateSince,
    UiState, UiView, handle_key, handle_mouse, handle_mouse_as_drawn,
};
use ratatui::layout::Rect;

const REPO: &str = "/w/agentlemancer";
const FEAT: &str = "/w/agentlemancer-feat";
const BUSY: &str = "/w/agentlemancer-busy";
const PLAIN: &str = "/w/notes";
const HIDDEN: &str = "/w/hidden";
/// A frame whose detail text is 78 cells wide, as Arc 16's 120-column cockpit's was: the capped
/// 92-column list, then the separator and the box (Arc 18 slice 2 — was 161 beside an 80-column
/// list).
const WIDTH: u16 = 173;
/// The narrowest frame that draws the curated detail and its actions (`ADR-0037` "No L"): a
/// 32-column pane, 30 inside its box (Arc 18 slice 2 — was L's narrowest, 120).
const NARROWEST_FACTS: u16 = 125;
const HEIGHT: u16 = 50;

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(session: &str, state: CardState, folder: &str) -> Card {
    Card {
        id: id(session),
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: format!("{session} title"),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn place(pane: u64, cwd: &str) -> Place {
    Place {
        pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
        window: WindowId::new(1),
        tab: TabId::new(pane),
        parked: false,
        tab_title: Some(InertText::from_untrusted("build")),
        cwd: PathBuf::from(cwd),
        card: None,
    }
}

fn chamber(path: &str, main: bool, cards: &[&str], places: Vec<Place>) -> Chamber {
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
        places,
    }
}

fn crypt(path: &str, kind: CryptKind, hidden: bool, chambers: Vec<Chamber>) -> Crypt {
    let cards = chambers
        .iter()
        .flat_map(|chamber| chamber.cards.iter().cloned())
        .collect();
    let title = PathBuf::from(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Crypt {
        id: CryptId::new(PathBuf::from(path)),
        title,
        kind,
        hidden,
        chambers,
        cards,
    }
}

fn repository_kind() -> CryptKind {
    CryptKind::Repository {
        base: GitAnswer::NotAsked,
        listing: ListingState::NotAsked,
    }
}

/// A repository whose main checkout has no place and a living agent whose process is not
/// identified (Slay refuses), a worktree with one place holding a Dead agent and a living head
/// with a Lineage, a worktree with two places holding an agent whose process is identified; a
/// hidden plain-folder project and the `(no folder)` project.
fn estate() -> Derived {
    let mut living = card("living", CardState::Waiting, REPO);
    living.agent = None;
    let mut identified = card("identified", CardState::Busy, BUSY);
    identified.agent = Some(AttributedProcess::for_test(
        Pid::new(4242),
        TickId::new(1),
        HarnessKind::ClaudeCode,
    ));
    let dead = card("dead", CardState::Dead, FEAT);
    let mut head = card("head", CardState::Idle, FEAT);
    head.lineage = CardLineage {
        superseded: false,
        folded: vec![id("ancestor")],
    };
    let ancestor = card("ancestor", CardState::Dead, FEAT);
    let floating = card("floating", CardState::Idle, PLAIN);
    let nowhere = card("nowhere", CardState::Idle, "");
    Derived {
        tick: TickId::new(1),
        crypts: vec![
            crypt(
                REPO,
                repository_kind(),
                false,
                vec![
                    chamber(REPO, true, &["living"], Vec::new()),
                    chamber(
                        FEAT,
                        false,
                        &["dead", "head", "ancestor"],
                        vec![place(12, FEAT)],
                    ),
                    chamber(
                        BUSY,
                        false,
                        &["identified"],
                        vec![place(21, BUSY), place(22, BUSY)],
                    ),
                ],
            ),
            crypt(
                HIDDEN,
                CryptKind::Folder,
                true,
                vec![chamber(HIDDEN, true, &["floating"], Vec::new())],
            ),
            // `(no folder)`: no worktree row, its agent directly under the header.
            Crypt {
                cards: vec![id("nowhere")],
                ..crypt("", CryptKind::NoFolder, false, Vec::new())
            },
        ],
        cards: vec![living, identified, dead, head, ancestor, floating, nowhere],
        hidden_crypts: Vec::new(),
    }
}

struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    fn new() -> Self {
        Self {
            derived: estate(),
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

fn selected(selection: Selection) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(selection);
    ui
}

fn layout(view: &UiView<'_>, ui: &UiState) -> FrameLayout {
    frame_layout(view, ui, Rect::new(0, 0, WIDTH, HEIGHT))
}

/// The Waiting agent `living`'s attention row in Needs you (Arc 17, R6) — since Arc 18
/// (`ADR-0037` C1) a copy of its agent row under its worktree.
fn living_row() -> Selection {
    Selection::Attention(id("living"), Section::NeedsYou)
}

/// The first row `session`'s Card is listed in this tick: its attention row when it needs you or
/// is working (the sections come first), else its quiet row under its worktree.
fn own_row(view: &UiView<'_>, session: &str) -> Selection {
    agentlemancer_ui::rows(view, agentlemancer_ui::ListChoices::default())
        .iter()
        .filter_map(Row::selection)
        .find(|selection| match selection {
            Selection::Attention(card, _) | Selection::Card(card) => *card == id(session),
            _ => false,
        })
        .unwrap_or_else(|| panic!("{session} is listed"))
}

fn click(column: u16, row: u16, button: MouseButton) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(button),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

/// The key an action label's first word names, read from the screen: `enter`, `space` (the
/// Lineage action's key since Arc 18), or one letter.
fn key_of(label: &str) -> KeyEvent {
    match label.split(' ').next() {
        Some("enter") => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        Some("space") => key(' '),
        Some(word) => match word.chars().collect::<Vec<_>>().as_slice() {
            [ch] => key(*ch),
            _ => panic!("{label:?} names no single key"),
        },
        None => panic!("an empty label"),
    }
}

/// The action labels **drawn** in the detail pane at `width` — read off the rendered cells below
/// the facts, never from the layout's own metadata (slice-2 review F-5) — each with the column
/// its first cell is on and its row. EDITED (Arc 17 slice 6): read inside the pane's
/// box, from its left border to its right one, above its bottom border — never the borders.
/// EDITED (Arc 17 slice 6 visual pass): action lines start two cells in (the toy's), so each line
/// is read from that indent, which must be blank.
fn drawn_labels(view: &UiView<'_>, ui: &UiState, width: u16) -> Vec<(String, u16, u16)> {
    const INDENT: u16 = 2;
    let frame = frame_layout(view, ui, Rect::new(0, 0, width, HEIGHT));
    let Some(detail) = &frame.detail else {
        panic!("{width} columns draw the detail pane");
    };
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, HEIGHT))
        .unwrap_or_else(|error| panic!("{error}"));
    terminal
        .draw(|f| agentlemancer_ui::draw(f, view, ui))
        .unwrap_or_else(|error| panic!("{error}"));
    let buffer = terminal.backend().buffer().clone();
    let mut labels = Vec::new();
    for y in detail.facts.y + detail.facts.height..frame.content.height - 1 {
        let cell = |x: u16| {
            buffer
                .cell((x, y))
                .map_or(" ", ratatui::buffer::Cell::symbol)
                .to_owned()
        };
        let start = detail.facts.x + INDENT;
        let line: String = (start..detail.facts.x + detail.facts.width)
            .map(cell)
            .collect();
        let indent: String = (detail.facts.x..start).map(cell).collect();
        let mut column = 0usize;
        for part in line.split("   ") {
            let trimmed = part.trim();
            if !trimmed.is_empty() && part.starts_with(trimmed) {
                assert_eq!(indent.trim(), "", "line {y}: the action indent is blank");
                let x = start + u16::try_from(column).unwrap_or(0);
                labels.push((trimmed.to_owned(), x, y));
            }
            column += part.chars().count() + 3;
        }
    }
    labels.retain(|(label, _, _)| {
        let first = label.split(' ').next().unwrap_or_default();
        first == "enter" || first == "space" || first.chars().count() == 1
    });
    labels
}

/// For `selection`, at the narrowest curated detail ([`NARROWEST_FACTS`]) and at [`WIDTH`]:
/// every action label **drawn on screen**, its key pressed and its cells clicked (left and right)
/// on clones of the same `UiState`; the two must agree, and no drawn label's key may be ignored.
/// The whole roster drawn at the narrowest — wrapped over several rows there — must be exactly
/// the roster drawn at [`WIDTH`], label for label and in order (slice-2 r2 F-5), so every roster
/// the callers assert holds at both widths. Returns the labels as drawn, each with its outcome and
/// resulting state.
fn press_and_click_every_zone(
    scene: &Scene,
    selection: &Selection,
) -> Vec<(String, KeyOutcome, UiState)> {
    let view = scene.view();
    let mut rosters: Vec<Vec<(String, KeyOutcome, UiState)>> = Vec::new();
    for width in [NARROWEST_FACTS, WIDTH] {
        let mut ui = selected(selection.clone());
        ui.set_frame_size(width, HEIGHT);
        let labels = drawn_labels(&view, &ui, width);
        assert!(
            !labels.is_empty(),
            "{selection:?} at {width}: actions are drawn"
        );
        rosters.push(
            labels
                .into_iter()
                .map(|(label, x, y)| {
                    let mut pressed = ui.clone();
                    let by_key = handle_key(key_of(&label), &mut pressed, &view);
                    for button in [MouseButton::Left, MouseButton::Right] {
                        let mut clicked = ui.clone();
                        let column = x + u16::try_from(label.chars().count() / 2).unwrap_or(0);
                        let by_click = handle_mouse(
                            click(column, y, button),
                            &mut clicked,
                            &view,
                            width,
                            HEIGHT,
                        );
                        assert_eq!(
                            by_click, by_key,
                            "{selection:?} {label:?} at {width}: click ≡ key"
                        );
                        assert_eq!(
                            clicked, pressed,
                            "{selection:?} {label:?} at {width}: same state"
                        );
                    }
                    assert_ne!(
                        by_key,
                        KeyOutcome::Ignored,
                        "{selection:?}: {label:?} is drawn at {width}, but its key is ignored"
                    );
                    (label, by_key, pressed)
                })
                .collect(),
        );
    }
    let wide = rosters.pop().unwrap_or_default();
    let narrow = rosters.pop().unwrap_or_default();
    assert_eq!(
        labels(&narrow),
        labels(&wide),
        "{selection:?}: the whole roster is drawn at the narrowest curated detail as at {WIDTH}"
    );
    wide
}

fn outcome_of<'a>(
    zones: &'a [(String, KeyOutcome, UiState)],
    label: &str,
) -> &'a (String, KeyOutcome, UiState) {
    zones
        .iter()
        .find(|(drawn, _, _)| drawn == label)
        .unwrap_or_else(|| {
            panic!(
                "no {label:?} zone among {:?}",
                zones.iter().map(|(drawn, _, _)| drawn).collect::<Vec<_>>()
            )
        })
}

/// A detail-pane action label as the vocabulary the tests' `UiState` speaks spells it (the test
/// subject is the zone's behaviour; its word comes from the lexicon, never a literal).
fn zone(phrase: Phrase) -> &'static str {
    phrase.display(UiState::new().words())
}

fn labels(zones: &[(String, KeyOutcome, UiState)]) -> Vec<&str> {
    zones.iter().map(|(label, _, _)| label.as_str()).collect()
}

#[test]
fn a_living_agents_zones_are_its_keys() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    let scene = Scene::new();
    let zones = press_and_click_every_zone(&scene, &living_row());
    assert_eq!(
        labels(&zones),
        [
            zone(Phrase::ActionJump),
            zone(Phrase::ActionCall),
            "t new tab",
            "w new window",
            zone(Phrase::ActionSlay),
            zone(Phrase::ActionBury),
            "r rename",
            "I every fact"
        ]
    );
    assert_eq!(
        outcome_of(&zones, zone(Phrase::ActionJump)).1,
        KeyOutcome::Act(Intent::Jump { card: id("living") })
    );
    assert!(matches!(
        outcome_of(&zones, zone(Phrase::ActionCall)).1,
        KeyOutcome::Act(Intent::Call { .. })
    ));
    // Slay refuses this agent (no identified process): the zone still sends what `x` sends, and
    // the refusal is `plan`'s — the same path the key takes.
    assert_eq!(
        outcome_of(&zones, zone(Phrase::ActionSlay)).1,
        KeyOutcome::Act(Intent::Slay {
            card: id("living"),
            confirmed: false
        })
    );
    assert!(matches!(
        outcome_of(&zones, "r rename").2.overlay(),
        Overlay::Rename { card, .. } if *card == id("living")
    ));
    assert_eq!(
        outcome_of(&zones, "I every fact").2.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Card(id("living")),
            scroll: 0,
            back: None
        }
    );
}

#[test]
fn an_agent_whose_process_is_identified_and_one_with_a_lineage_keep_click_equal_to_key() {
    // REWRITTEN (Arc 17, R6): the Busy agent is selected as its Working row.
    // REWRITTEN (Arc 18, step0-r2 F-4): the Lineage action rides on `space` from
    // the head's agent row — the one row `space` folds it from — and the click ≡ key claim is
    // kept there; an attention row of a head draws no Lineage action at all.
    let scene = Scene::new();
    let identified = press_and_click_every_zone(
        &scene,
        &Selection::Attention(id("identified"), Section::Working),
    );
    assert_eq!(
        outcome_of(&identified, zone(Phrase::ActionSlay)).1,
        KeyOutcome::Act(Intent::Slay {
            card: id("identified"),
            confirmed: false
        })
    );
    assert!(
        !labels(&identified).contains(&zone(Phrase::ActionLineage)),
        "no Lineage, no space lineage"
    );

    let head = press_and_click_every_zone(&scene, &Selection::Card(id("head")));
    assert_eq!(
        outcome_of(&head, zone(Phrase::ActionLineage)).1,
        KeyOutcome::Act(Intent::SetFold {
            fold: Fold::Lineage(id("head")),
            folded: false,
        })
    );

    let mut waiting = Scene::new();
    for card in &mut waiting.derived.cards {
        if card.id == id("head") {
            card.state = CardState::Waiting;
        }
    }
    let attention = press_and_click_every_zone(
        &waiting,
        &Selection::Attention(id("head"), Section::NeedsYou),
    );
    assert!(
        !labels(&attention).contains(&zone(Phrase::ActionLineage)),
        "R5, R6: the attention row has no fold, so no Lineage action: {:?}",
        labels(&attention)
    );
    let agent_row = press_and_click_every_zone(&waiting, &Selection::Card(id("head")));
    assert!(
        labels(&agent_row).contains(&zone(Phrase::ActionLineage)),
        "the same head's agent row offers it: {:?}",
        labels(&agent_row)
    );
}

#[test]
fn a_dead_agent_offers_resurrect_on_c_and_no_slay() {
    let scene = Scene::new();
    let zones = press_and_click_every_zone(&scene, &Selection::Card(id("dead")));
    assert_eq!(
        labels(&zones),
        [
            zone(Phrase::ActionResurrect),
            "t new tab",
            "w new window",
            zone(Phrase::ActionBury),
            "r rename",
            "I every fact"
        ]
    );
    // The word is what the key does on that row (R38).
    assert!(matches!(
        outcome_of(&zones, zone(Phrase::ActionResurrect)).1,
        KeyOutcome::Act(Intent::Resurrect {
            confirmed: false,
            ..
        })
    ));
    assert!(matches!(
        outcome_of(&zones, "t new tab").1,
        KeyOutcome::Act(Intent::Resurrect { .. })
    ));
}

#[test]
fn a_worktrees_enter_zone_names_where_it_goes_by_its_places() {
    let scene = Scene::new();
    let none = press_and_click_every_zone(&scene, &Selection::Chamber(ChamberId::new(REPO.into())));
    assert_eq!(
        labels(&none),
        [
            "enter new tab here",
            "i info",
            zone(Phrase::ActionSummonHere),
            zone(Phrase::ActionFinderHere)
        ]
    );
    assert_eq!(
        outcome_of(&none, "enter new tab here").1,
        KeyOutcome::Act(Intent::GoToChamber {
            chamber: ChamberId::new(REPO.into()),
            choice: GoChoice::NewTab
        })
    );
    assert_eq!(
        outcome_of(&none, "i info").2.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Chamber(ChamberId::new(REPO.into())),
            scroll: 0,
            back: None
        }
    );
    assert!(matches!(
        outcome_of(&none, zone(Phrase::ActionSummonHere)).2.overlay(),
        Overlay::Summon { folder, .. } if folder == &PathBuf::from(REPO)
    ));
    assert!(matches!(
        outcome_of(&none, zone(Phrase::ActionFinderHere)).2.overlay(),
        Overlay::Finder { scope: Some(scope), .. } if scope.crypt == CryptId::new(REPO.into())
    ));

    let one = press_and_click_every_zone(&scene, &Selection::Chamber(ChamberId::new(FEAT.into())));
    assert_eq!(
        outcome_of(&one, "enter go to its pane").1,
        KeyOutcome::Act(Intent::GoToChamber {
            chamber: ChamberId::new(FEAT.into()),
            choice: GoChoice::Place(PaneId::new(12))
        })
    );

    let two = press_and_click_every_zone(&scene, &Selection::Chamber(ChamberId::new(BUSY.into())));
    assert!(matches!(
        outcome_of(&two, "enter pick a place").2.overlay(),
        Overlay::GoToPicker { chamber, .. } if *chamber == ChamberId::new(BUSY.into())
    ));
}

#[test]
fn a_projects_zones_follow_its_state_and_hide_is_offered_only_where_it_can_happen() {
    let scene = Scene::new();
    let open = press_and_click_every_zone(&scene, &Selection::Crypt(CryptId::new(REPO.into())));
    assert_eq!(
        labels(&open),
        [
            "enter collapse",
            "h hide (u undoes)",
            "i info",
            zone(Phrase::ActionSummonHere),
            zone(Phrase::ActionFinderHere)
        ]
    );
    assert_eq!(
        outcome_of(&open, "enter collapse").1,
        KeyOutcome::Act(Intent::SetFold {
            fold: Fold::Crypt(CryptId::new(REPO.into())),
            folded: true
        })
    );
    assert_eq!(
        outcome_of(&open, "h hide (u undoes)").1,
        KeyOutcome::Act(Intent::HideCrypt {
            crypt: CryptId::new(REPO.into())
        })
    );
    assert_eq!(
        outcome_of(&open, "i info").2.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Crypt(CryptId::new(REPO.into())),
            scroll: 0,
            back: None
        }
    );

    let hidden = press_and_click_every_zone(&scene, &Selection::Crypt(CryptId::new(HIDDEN.into())));
    assert!(
        !labels(&hidden).iter().any(|label| label.starts_with("h ")),
        "a hidden project is not offered h: {:?}",
        labels(&hidden)
    );
    let nowhere = press_and_click_every_zone(&scene, &Selection::Crypt(CryptId::new("".into())));
    assert!(
        !labels(&nowhere).iter().any(|label| label.starts_with("h ")),
        "(no folder) is not offered h: {:?}",
        labels(&nowhere)
    );

    // Collapsed, the same header offers expand.
    let mut collapsed = Scene::new();
    collapsed.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: [CryptId::new(REPO.into())].into_iter().collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let folded =
        press_and_click_every_zone(&collapsed, &Selection::Crypt(CryptId::new(REPO.into())));
    assert_eq!(
        outcome_of(&folded, "enter expand").1,
        KeyOutcome::Act(Intent::SetFold {
            fold: Fold::Crypt(CryptId::new(REPO.into())),
            folded: false
        })
    );
}

#[test]
fn a_click_elsewhere_in_the_detail_pane_does_nothing_and_the_list_column_draws_no_strip() {
    // REWRITTEN (Arc 17, R8): the list's `b x` strip is gone, so the end of a quiet
    // row is that row like any other cell of it, never a Bury; the detail-pane claim stands.
    // The capped list (`ADR-0037` "No L"; was L's 80 at this width): the separator is the column
    // right of it.
    const LIST: u16 = 92;
    let scene = Scene::new();
    let view = scene.view();
    let ui = selected(living_row());
    let frame = layout(&view, &ui);
    assert_eq!(frame.layout.list().width, LIST);
    let Some(detail) = &frame.detail else {
        panic!("{WIDTH} columns draw the detail pane");
    };
    for (column, row) in [
        (detail.heading.x, detail.heading.y),
        (detail.facts.x + 1, detail.facts.y),
        (WIDTH - 1, detail.actions.y),
        (LIST, detail.actions.y),
    ] {
        let mut clicked = ui.clone();
        assert_eq!(
            handle_mouse(
                click(column, row, MouseButton::Left),
                &mut clicked,
                &view,
                WIDTH,
                HEIGHT
            ),
            KeyOutcome::Ignored,
            "({column}, {row})"
        );
        assert_eq!(clicked, ui);
    }

    // No row of the list ends in an action strip: the Dead agent's quiet row is drawn whole,
    // and a click at the cells the strip took does what a click anywhere on that row does.
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(WIDTH, HEIGHT))
        .unwrap_or_else(|error| panic!("{error}"));
    terminal
        .draw(|f| agentlemancer_ui::draw(f, &view, &ui))
        .unwrap_or_else(|error| panic!("{error}"));
    let buffer = terminal.backend().buffer().clone();
    let list_line = |y: u16| -> String {
        (0..LIST)
            .map(|x| {
                buffer
                    .cell((x, y))
                    .map_or(" ", ratatui::buffer::Cell::symbol)
            })
            .collect()
    };
    for y in 0..HEIGHT {
        assert!(
            !list_line(y).ends_with("b x"),
            "line {y}: {:?}",
            list_line(y)
        );
    }
    let dead_row = (0..HEIGHT)
        .find(|y| list_line(*y).contains("dead title"))
        .unwrap_or_else(|| panic!("the Dead agent's quiet row is drawn in the list"));
    let at_end = |column: u16| {
        let mut clicked = ui.clone();
        let outcome = handle_mouse(
            click(column, dead_row, MouseButton::Left),
            &mut clicked,
            &view,
            WIDTH,
            HEIGHT,
        );
        (outcome, clicked)
    };
    let (by_end, end_state) = at_end(LIST - 3);
    assert_ne!(by_end, KeyOutcome::Act(Intent::Bury { card: id("dead") }));
    assert_eq!((by_end, end_state), at_end(6), "the row's end is the row");
}

#[test]
fn capital_i_opens_the_agent_itself_and_on_any_other_row_does_what_i_does() {
    // REWRITTEN (Arc 17, R6): the Waiting agent is selected as its Needs you row.
    let scene = Scene::new();
    let view = scene.view();
    for width in [40, WIDTH] {
        let mut ui = UiState::new();
        ui.set_frame_size(width, HEIGHT);
        ui.select(living_row());
        assert_eq!(handle_key(key('I'), &mut ui, &view), KeyOutcome::Handled);
        assert_eq!(
            ui.overlay(),
            &Overlay::Info {
                subject: InfoSubject::Card(id("living")),
                scroll: 0,
                back: None
            },
            "{width} columns"
        );
        for selection in [
            Selection::Chamber(ChamberId::new(FEAT.into())),
            Selection::Crypt(CryptId::new(REPO.into())),
        ] {
            let mut by_capital = UiState::new();
            by_capital.set_frame_size(width, HEIGHT);
            by_capital.select(selection.clone());
            let mut by_small = by_capital.clone();
            assert_eq!(
                handle_key(key('I'), &mut by_capital, &view),
                handle_key(key('i'), &mut by_small, &view)
            );
            assert_eq!(by_capital, by_small, "{selection:?} at {width}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Slice 7: the full-screen Finder's actions, its every-fact overlay and its guidance (R31, R33,
// R38, Q4 (a))
// ---------------------------------------------------------------------------------------------

use agentlemancer_core::domain::{Catalog, HiddenCrypt, SessionListing, Timestamp};
use agentlemancer_core::finder::FinderSort;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_ui::render::{DetailLayout, FullFactsRoute, info_scroll_limit};
use agentlemancer_ui::{FinderPick, FinderReturn, TargetMode};

const REFRESHED: i64 = 1_700_000_000_000;
const FINDER: (u16, u16) = (100, 40);

/// A folder three hundred characters long, one unbroken word.
fn long_folder() -> String {
    let mut folder = "/w/loose/".to_owned();
    while folder.len() < 299 {
        folder.push_str("deeper-");
    }
    folder.truncate(299);
    folder.push('Z');
    folder
}

fn long_hidden_path() -> String {
    let mut path = "/w/stowed/".to_owned();
    while path.len() < 199 {
        path.push_str("tucked-");
    }
    path.truncate(199);
    path.push('Q');
    path
}

/// The estate with a Catalog: `living` (Waiting, 1m), `dead` (2m) and `floating` (Idle, in the
/// hidden project, 3m) Raised; `loose`, Catalog-only, in a 300-character folder (4m); and a
/// persisted hidden project with a 200-character path that no agent sits in.
fn finder_scene() -> Scene {
    let tracked: BTreeSet<CardId> = ["living", "dead", "floating"]
        .iter()
        .map(|session| id(session))
        .collect();
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked,
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let listing = |session: &str, folder: &str, minutes: i64| SessionListing {
        id: id(session),
        title: format!("{session} title"),
        title_is_derived: false,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(REFRESHED - minutes * 60_000)),
    };
    let catalog = Catalog {
        sessions: vec![
            listing("living", REPO, 1),
            listing("dead", FEAT, 2),
            listing("floating", PLAIN, 3),
            listing("loose", &long_folder(), 4),
        ],
        skipped: Vec::new(),
    };
    let mut derived = estate();
    derived.hidden_crypts.push(HiddenCrypt {
        id: CryptId::new(PathBuf::from(long_hidden_path())),
        title: "stowed".to_owned(),
        kind: None,
    });
    Scene {
        catalog: CatalogView::from_catalog(
            &catalog,
            &tracking,
            &LineageResolution::default(),
            None,
            Timestamp::new(REFRESHED),
        ),
        tracking,
        derived,
        notices: Notices::none(),
        since: StateSince::default(),
    }
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn session_pick(session: &str) -> FinderPick {
    FinderPick::Session(id(session))
}

fn hidden_pick() -> FinderPick {
    FinderPick::Crypt(CryptId::new(PathBuf::from(long_hidden_path())))
}

fn finder_selection(ui: &UiState) -> Option<FinderPick> {
    match ui.overlay() {
        Overlay::Finder { selected, .. } => selected.clone(),
        other => panic!("the Finder is open, not {other:?}"),
    }
}

/// The Finder opened by `f` in a `width` × `height` frame, `↓` until `pick` is selected.
fn finder_on(view: &UiView<'_>, pick: &FinderPick, width: u16, height: u16) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(width, height);
    assert_eq!(handle_key(key('f'), &mut ui, view), KeyOutcome::Handled);
    for _ in 0..10 {
        if finder_selection(&ui).as_ref() == Some(pick) {
            return ui;
        }
        let _ = handle_key(press(KeyCode::Down), &mut ui, view);
    }
    panic!("{pick:?} is a Finder row");
}

fn finder_detail(view: &UiView<'_>, ui: &UiState, width: u16, height: u16) -> DetailLayout {
    frame_layout(view, ui, Rect::new(0, 0, width, height))
        .finder
        .and_then(|wide| wide.detail)
        .unwrap_or_else(|| panic!("the full-screen Finder draws a detail pane"))
}

fn screen_line(view: &UiView<'_>, ui: &UiState, (width, height): (u16, u16), y: u16) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .unwrap_or_else(|error| panic!("{error}"));
    terminal
        .draw(|f| agentlemancer_ui::draw(f, view, ui))
        .unwrap_or_else(|error| panic!("{error}"));
    let buffer = terminal.backend().buffer().clone();
    (0..width)
        .map(|x| {
            buffer
                .cell((x, y))
                .map_or(" ", ratatui::buffer::Cell::symbol)
        })
        .collect()
}

/// For the Finder in `ui`, every clickable label of its detail pane: drawn where its zone is,
/// never a bare letter, and a click on it equal to a press of its key on a clone of the same
/// state. Returns each label with the outcome and the resulting state.
fn finder_zones(view: &UiView<'_>, ui: &UiState) -> Vec<(String, KeyOutcome, UiState)> {
    let (width, height) = FINDER;
    let detail = finder_detail(view, ui, width, height);
    detail
        .action_zones
        .iter()
        .map(|zone| {
            let line = screen_line(view, ui, FINDER, zone.area.y);
            let drawn: String = line
                .chars()
                .skip(usize::from(zone.area.x))
                .take(usize::from(zone.area.width))
                .collect();
            assert_eq!(drawn, zone.label, "the label is drawn in its zone");
            let first = zone.label.split(' ').next().unwrap_or_default();
            assert!(
                first.chars().count() > 1,
                "{:?}: no bare letter is offered while the Finder is open",
                zone.label
            );
            let mut pressed = ui.clone();
            let by_key = handle_key(zone.key.0, &mut pressed, view);
            for button in [MouseButton::Left, MouseButton::Right] {
                let mut clicked = ui.clone();
                let by_click = handle_mouse(
                    click(zone.area.x + zone.area.width / 2, zone.area.y, button),
                    &mut clicked,
                    view,
                    width,
                    height,
                );
                assert_eq!(by_click, by_key, "{:?}: click ≡ key", zone.label);
                assert_eq!(clicked, pressed, "{:?}: same state", zone.label);
            }
            assert_ne!(
                by_key,
                KeyOutcome::Ignored,
                "{:?} is drawn but ignored",
                zone.label
            );
            (zone.label.clone(), by_key, pressed)
        })
        .collect()
}

fn every_fact_of(pick: &FinderPick, query: &str, sort: FinderSort) -> Overlay {
    Overlay::Info {
        subject: InfoSubject::Finder(pick.clone()),
        scroll: 0,
        back: Some(FinderReturn {
            query: query.to_owned(),
            selected: Some(pick.clone()),
            scope: None,
            sort,
        }),
    }
}

#[test]
fn every_finder_label_is_a_finder_key_and_does_what_it_says() {
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = FINDER;
    let (jump, cast, raise, unarm) = (
        zone(Phrase::ActionJump),
        zone(Phrase::FinderActionCast),
        zone(Phrase::FinderActionRaise),
        zone(Phrase::FinderActionUnarm),
    );

    // A Raised Session.
    let ui = finder_on(&view, &session_pick("living"), width, height);
    let zones = finder_zones(&view, &ui);
    assert_eq!(labels(&zones), [jump, cast, "ctrl-o every fact"]);
    assert_eq!(
        outcome_of(&zones, jump).1,
        KeyOutcome::Act(Intent::Jump { card: id("living") })
    );
    assert_eq!(
        outcome_of(&zones, cast)
            .2
            .armed()
            .and_then(agentlemancer_ui::Armed::card),
        Some(&id("living")),
        "ctrl-t arms"
    );
    assert_eq!(
        outcome_of(&zones, "ctrl-o every fact").2.overlay(),
        &every_fact_of(&session_pick("living"), "", FinderSort::Match)
    );

    // A Raised Session whose project is hidden: `ctrl-u` unhides it.
    let ui = finder_on(&view, &session_pick("floating"), width, height);
    let zones = finder_zones(&view, &ui);
    assert_eq!(
        labels(&zones),
        [jump, cast, "ctrl-u unhide", "ctrl-o every fact"]
    );
    assert_eq!(
        outcome_of(&zones, "ctrl-u unhide").1,
        KeyOutcome::Act(Intent::UnhideCrypt {
            crypt: CryptId::new(HIDDEN.into())
        })
    );

    // A Catalog-only Session: `enter` raises it, and the Finder stays open on it.
    let ui = finder_on(&view, &session_pick("loose"), width, height);
    let zones = finder_zones(&view, &ui);
    assert_eq!(labels(&zones), [raise, cast, "ctrl-o every fact"]);
    assert_eq!(
        outcome_of(&zones, raise).1,
        KeyOutcome::Act(Intent::Raise {
            session: id("loose")
        })
    );

    // A hidden-project row.
    let ui = finder_on(&view, &hidden_pick(), width, height);
    let zones = finder_zones(&view, &ui);
    assert_eq!(labels(&zones), ["ctrl-u unhide", "ctrl-o every fact"]);
    assert_eq!(
        outcome_of(&zones, "ctrl-u unhide").1,
        KeyOutcome::Act(Intent::UnhideCrypt {
            crypt: CryptId::new(PathBuf::from(long_hidden_path()))
        })
    );

    // Armed: the armed key line's own keys.
    let mut armed = finder_on(&view, &session_pick("living"), width, height);
    assert_eq!(
        handle_key(ctrl('t'), &mut armed, &view),
        KeyOutcome::Handled
    );
    let zones = finder_zones(&view, &armed);
    assert_eq!(labels(&zones), ["enter pick a pane", unarm]);
    assert!(matches!(
        outcome_of(&zones, "enter pick a pane")
            .2
            .armed()
            .map(agentlemancer_ui::Armed::mode),
        Some(TargetMode::Picker { .. })
    ));
    assert_eq!(outcome_of(&zones, unarm).2.armed(), None);
    assert!(matches!(
        outcome_of(&zones, unarm).2.overlay(),
        Overlay::Finder { .. }
    ));

    // The pane picker covers the rows: no detail pane, so no zone at all.
    let mut picking = armed.clone();
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut picking, &view),
        KeyOutcome::Handled
    );
    let frame = frame_layout(&view, &picking, Rect::new(0, 0, width, height));
    assert!(frame.finder.is_some_and(|wide| wide.detail.is_none()));

    // A letter is query text, never an action.
    let mut typed = finder_on(&view, &session_pick("living"), width, height);
    let _ = handle_key(key('c'), &mut typed, &view);
    assert!(
        matches!(typed.overlay(), Overlay::Finder { query, .. } if query == "c"),
        "{:?}",
        typed.overlay()
    );
}

#[test]
fn ctrl_o_and_a_click_open_every_fact_of_a_catalog_only_row_and_esc_returns_exactly() {
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = (100, 12);
    let mut ui = UiState::new();
    ui.set_frame_size(width, height);
    let _ = handle_key(key('f'), &mut ui, &view);
    for ch in "loose".chars() {
        let _ = handle_key(key(ch), &mut ui, &view);
    }
    // The sort, too, is restored: newest-first, toggled away from the default.
    assert_eq!(handle_key(ctrl('s'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.finder_sort(), FinderSort::Age);
    assert_eq!(finder_selection(&ui), Some(session_pick("loose")));
    let finder = ui.clone();

    // The pane counts what it could not show, and names ctrl-o and the click.
    let detail = finder_detail(&view, &ui, width, height);
    let Some(overflow) = detail.overflow else {
        panic!("a 300-character folder is not fully shown: {detail:#?}");
    };
    assert_eq!(overflow.route, FullFactsRoute::FinderRow);
    let folder_row = detail
        .fact_lines
        .iter()
        .position(|line| line.text().starts_with("folder: "))
        .unwrap_or_else(|| panic!("the folder line is drawn: {detail:#?}"));
    let folder_y = detail.facts.y + u16::try_from(folder_row).unwrap_or(0);
    let folder_drawn = screen_line(&view, &ui, (width, height), folder_y);
    assert!(
        folder_drawn.trim_end().ends_with('…') && !folder_drawn.contains('Z'),
        "the folder line is drawn clipped: {folder_drawn:?}"
    );
    let overflow_y = detail.facts.y + detail.facts.height - 1;
    let said = screen_line(&view, &ui, (width, height), overflow_y);
    assert!(
        said.contains(&format!("{} more — ctrl-o or click here", overflow.count())),
        "{said:?}"
    );

    // ctrl-o opens every fact, holding this exact Finder; the query is not touched.
    let expected = every_fact_of(&session_pick("loose"), "loose", FinderSort::Age);
    let mut by_key = finder.clone();
    assert_eq!(
        handle_key(ctrl('o'), &mut by_key, &view),
        KeyOutcome::Handled
    );
    assert_eq!(by_key.overlay(), &expected);
    // The click on the overflow line, and on the heading, each do the same.
    for (column, row) in [
        (detail.facts.x + 2, overflow_y),
        (detail.heading.x + 1, detail.heading.y),
    ] {
        let mut by_click = finder.clone();
        assert_eq!(
            handle_mouse(
                click(column, row, MouseButton::Left),
                &mut by_click,
                &view,
                width,
                height
            ),
            KeyOutcome::Handled
        );
        assert_eq!(by_click, by_key, "({column}, {row})");
    }

    let scrolled = every_fact_scrolls_and_reclamps(&view, &by_key, (width, height));

    // `esc` returns to exactly that Finder: query, selection, scope and sort.
    let mut back = scrolled.clone();
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut back, &view),
        KeyOutcome::Handled
    );
    assert_eq!(back.overlay(), finder.overlay());
    assert_eq!(
        back.finder_sort(),
        FinderSort::Age,
        "a return, not a new open"
    );
    assert_eq!(back.armed(), None);
}

/// The every-fact overlay `by_key` opened on `loose`: its wrapped lines, scrolled through with
/// `j`, hold the whole folder and every Finder field; `k` steps back; a resize re-clamps the
/// scroll. Returns the overlay scrolled one line short of its end.
fn every_fact_scrolls_and_reclamps(
    view: &UiView<'_>,
    by_key: &UiState,
    (width, height): (u16, u16),
) -> UiState {
    let by_key = by_key.clone();
    // The overlay wraps every line: the whole folder and every Finder field are there.
    let subject = InfoSubject::Finder(session_pick("loose"));
    let frame = frame_layout(view, &by_key, Rect::new(0, 0, width, height));
    let limit = info_scroll_limit(view, &by_key, &subject, &frame);
    assert!(limit > 0, "a 12-row frame scrolls");
    let mut shown = Vec::new();
    let mut scrolled = by_key.clone();
    for step in 0..=limit {
        let body: Vec<String> = (2..height - 3)
            .map(|y| {
                screen_line(view, &scrolled, (width, height), y)
                    .trim_end()
                    .to_owned()
            })
            .collect();
        shown.extend(body);
        if step < limit {
            assert_eq!(
                handle_key(key('j'), &mut scrolled, view),
                KeyOutcome::Handled,
                "j scrolls"
            );
        }
    }
    let joined: String = shown.concat();
    assert!(
        joined.contains(&long_folder()),
        "the whole folder: {shown:#?}"
    );
    for field in [
        "title: loose title",
        "standing: none",
        "state: Unknown",
        "harness: claude-code · session loose",
        "project: ",
        "repository: ?",
        "branch: ?",
        "hidden project: no",
        "badges: none",
        "age: 4m",
    ] {
        assert!(joined.contains(field), "{field}: {shown:#?}");
    }
    assert_eq!(
        handle_key(key('j'), &mut scrolled, view),
        KeyOutcome::Ignored,
        "the last screenful is the end"
    );
    assert_eq!(
        handle_key(key('k'), &mut scrolled, view),
        KeyOutcome::Handled
    );
    assert!(matches!(scrolled.overlay(), Overlay::Info { scroll, .. } if *scroll == limit - 1));

    // A resize re-clamps the scroll: a taller frame's smaller limit, stepped back from.
    let mut grown = scrolled.clone();
    let _ = handle_key(key('j'), &mut grown, view);
    grown.set_frame_size(width, 16);
    let taller = frame_layout(view, &grown, Rect::new(0, 0, width, 16));
    let smaller = info_scroll_limit(view, &grown, &subject, &taller);
    assert!(smaller < limit, "{smaller} < {limit}");
    let _ = handle_key(key('k'), &mut grown, view);
    assert!(
        matches!(
            grown.overlay(),
            Overlay::Info { scroll, .. } if *scroll == smaller.saturating_sub(1)
        ),
        "{:?}",
        grown.overlay()
    );

    scrolled
}

#[test]
fn a_hidden_projects_row_and_a_scoped_finder_return_exactly_too() {
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = FINDER;
    let ui = finder_on(&view, &hidden_pick(), width, height);
    let detail = finder_detail(&view, &ui, width, height);
    assert!(
        detail
            .overflow
            .is_some_and(|overflow| overflow.clipped_lines == 1),
        "the 200-character path is drawn clipped: {detail:#?}"
    );
    let mut opened = ui.clone();
    assert_eq!(
        handle_key(ctrl('o'), &mut opened, &view),
        KeyOutcome::Handled
    );
    let text: String = (0..height)
        .map(|y| screen_line(&view, &opened, FINDER, y).trim_end().to_owned())
        .collect();
    assert!(text.contains(&long_hidden_path()), "{text}");
    for field in ["title: stowed", "kind: ?", "hidden: yes"] {
        assert!(text.contains(field), "{field}: {text}");
    }
    let mut back = opened.clone();
    let _ = handle_key(press(KeyCode::Esc), &mut back, &view);
    assert_eq!(back.overlay(), ui.overlay());

    // A Finder scoped from the list keeps its scope through the return.
    let mut scoped = selected(Selection::Crypt(CryptId::new(REPO.into())));
    scoped.set_frame_size(width, height);
    assert_eq!(
        handle_key(key('F'), &mut scoped, &view),
        KeyOutcome::Handled
    );
    assert!(matches!(
        scoped.overlay(),
        Overlay::Finder { scope: Some(_), .. }
    ));
    let mut opened = scoped.clone();
    assert_eq!(
        handle_key(ctrl('o'), &mut opened, &view),
        KeyOutcome::Handled
    );
    let _ = handle_key(press(KeyCode::Esc), &mut opened, &view);
    assert_eq!(opened.overlay(), scoped.overlay());
}

#[test]
fn ctrl_o_is_ignored_while_armed_and_in_the_pane_picker_and_never_types() {
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = FINDER;
    let mut armed = finder_on(&view, &session_pick("living"), width, height);
    assert_eq!(
        handle_key(ctrl('t'), &mut armed, &view),
        KeyOutcome::Handled
    );
    let before = armed.clone();
    assert_eq!(
        handle_key(ctrl('o'), &mut armed, &view),
        KeyOutcome::Ignored
    );
    assert_eq!(armed, before, "query and mode unchanged while armed");

    let mut picking = armed.clone();
    let _ = handle_key(press(KeyCode::Enter), &mut picking, &view);
    assert!(matches!(
        picking.armed().map(agentlemancer_ui::Armed::mode),
        Some(TargetMode::Picker { .. })
    ));
    let before = picking.clone();
    assert_eq!(
        handle_key(ctrl('o'), &mut picking, &view),
        KeyOutcome::Ignored
    );
    assert_eq!(picking, before, "query and mode unchanged in the picker");

    let mut plain = finder_on(&view, &session_pick("living"), width, height);
    let _ = handle_key(ctrl('o'), &mut plain, &view);
    let Overlay::Info {
        back: Some(FinderReturn { query, .. }),
        ..
    } = plain.overlay()
    else {
        panic!("ctrl-o opened every fact: {:?}", plain.overlay());
    };
    assert_eq!(query, "", "`o` never reaches the query");
}

/// The note as drawn on screen, and the single letters it names.
fn note_letters(view: &UiView<'_>, ui: &UiState) -> (String, Vec<char>) {
    let detail = finder_detail(view, ui, FINDER.0, FINDER.1);
    let note: String = detail
        .note
        .iter()
        .map(|(at, _)| {
            screen_line(view, ui, FINDER, at.y)
                .chars()
                .skip(usize::from(at.x))
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join(" ");
    let letters = note
        .trim_start_matches("on its row in the list:")
        .split('·')
        .filter_map(|part| {
            let first = part.split_whitespace().next()?;
            let mut chars = first.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) => Some(ch),
                _ => None,
            }
        })
        .collect();
    (note, letters)
}

#[test]
fn the_finders_note_names_what_the_list_offers_on_the_entrys_own_row_from_its_state() {
    // REWRITTEN (Arc 17, R6): each entry's own list row is the row its Card is listed
    // in — the Waiting agent's Needs you row, the Dead agent's quiet row.
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = FINDER;

    // Raised Dead: resurrect, never slay.
    let ui = finder_on(&view, &session_pick("dead"), width, height);
    let (note, letters) = note_letters(&view, &ui);
    assert!(note.starts_with("on its row in the list:"), "{note}");
    assert!(note.contains(zone(Phrase::ActionResurrect)), "{note}");
    assert!(!letters.contains(&'x'), "{note}");

    // Raised living: call and slay.
    let ui = finder_on(&view, &session_pick("living"), width, height);
    let (living, living_letters) = note_letters(&view, &ui);
    assert!(living.contains(zone(Phrase::ActionCall)), "{living}");
    assert!(living.contains(zone(Phrase::ActionSlay)), "{living}");

    // Catalog-only: no letters — what `c` would do is not known yet.
    let ui = finder_on(&view, &session_pick("loose"), width, height);
    let (loose, loose_letters) = note_letters(&view, &ui);
    assert_eq!(loose, Phrase::FinderNoteUnraised.display(ui.words()));
    assert!(loose_letters.is_empty(), "{loose}");

    // Every printed letter is what its key does on that entry's own list row.
    for (session, letters) in [("dead", &letters), ("living", &living_letters)] {
        assert!(!letters.is_empty(), "{session}");
        for letter in letters {
            let mut list = selected(own_row(&view, session));
            list.set_frame_size(width, height);
            let outcome = handle_key(key(*letter), &mut list, &view);
            assert_ne!(outcome, KeyOutcome::Ignored, "{session}: {letter}");
            if *letter == 'c' {
                let resurrects = matches!(outcome, KeyOutcome::Act(Intent::Resurrect { .. }));
                assert_eq!(resurrects, session == "dead", "{session}: c → {outcome:?}");
            }
        }
    }

    // The note is not a control: a click on it does nothing.
    let ui = finder_on(&view, &session_pick("living"), width, height);
    let detail = finder_detail(&view, &ui, width, height);
    let Some((at, _)) = detail.note.first() else {
        panic!("the note is drawn");
    };
    let mut clicked = ui.clone();
    assert_eq!(
        handle_mouse(
            click(at.x + 3, at.y, MouseButton::Left),
            &mut clicked,
            &view,
            width,
            height
        ),
        KeyOutcome::Ignored
    );
    assert_eq!(clicked, ui);
}

#[test]
fn a_rows_marker_keeps_its_cells_on_the_table_line_and_the_badge_gives_way_first() {
    let scene = finder_scene();
    let view = scene.view();
    let ui = finder_on(&view, &session_pick("living"), FINDER.0, FINDER.1);
    let frame = frame_layout(&view, &ui, Rect::new(0, 0, FINDER.0, FINDER.1));
    let Some(wide) = &frame.finder else {
        panic!("the full-screen Finder");
    };
    let Some((_, y)) = wide
        .rows
        .iter()
        .find(|(pick, _)| *pick == session_pick("floating"))
    else {
        panic!("the floating row is drawn");
    };
    let line = screen_line(&view, &ui, FINDER, *y);
    let table: String = line.chars().take(usize::from(wide.table.width)).collect();
    // "floating title · hidden · raised" does not fit the 21-cell title: the badge goes, the
    // project's `hidden` stays on the row, and the title's tail is cut for it.
    assert!(table.starts_with("floating ti… · hidden "), "{table:?}");
    assert!(!table.contains("raised"), "{table:?}");
}

/// Arc 17 final F-1: a click queued behind input no frame has shown is hit-tested against the
/// frame drawn ([`handle_mouse_as_drawn`]). On a drawn action label it is that label's key while
/// the pane the state now draws describes the same subject and still offers the key — exactly
/// what a press does — and nothing once the subject has changed.
#[test]
fn a_queued_click_on_a_drawn_action_label_is_its_key_only_while_the_pane_describes_the_same_subject()
 {
    let scene = Scene::new();
    let view = scene.view();
    let ui = selected(living_row());
    let drawn = layout(&view, &ui);
    let Some(zone) = drawn
        .detail
        .as_ref()
        .and_then(|detail| detail.action_zones.first())
    else {
        panic!("living's pane draws actions: {drawn:#?}");
    };
    let at = click(
        zone.area.x + zone.area.width / 2,
        zone.area.y,
        MouseButton::Left,
    );

    let mut clicked = ui.clone();
    let mut pressed = ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(at, &mut clicked, &view, &drawn, &ui),
        handle_key(zone.key.0, &mut pressed, &view),
        "the same subject: the label's key"
    );
    assert_eq!(clicked, pressed);

    // An earlier input of the batch moved the selection: the label drawn was living's.
    let moved = selected(own_row(&view, "identified"));
    let mut clicked = moved.clone();
    assert_eq!(
        handle_mouse_as_drawn(at, &mut clicked, &view, &drawn, &ui),
        KeyOutcome::Ignored
    );
    assert_eq!(clicked, moved, "nothing changed");
}

/// Arc 17 final F-1: a queued click on a drawn list row acts on the row with that identity in the
/// current list, and does nothing when no current row has it — never on whatever row now sits on
/// the clicked line.
#[test]
fn a_queued_click_on_a_drawn_row_whose_identity_is_gone_does_nothing() {
    let before = Scene::new();
    let ui = selected(living_row());
    let drawn = layout(&before.view(), &ui);
    let Some(placed) = drawn
        .list
        .placed
        .iter()
        .find(|placed| placed.row.card() == Some(&id("nowhere")))
    else {
        panic!("nowhere's row is drawn: {drawn:#?}");
    };
    let at = click(2, placed.y, MouseButton::Right);

    // Drawn and current agree: the right click Calls `nowhere`, as the current geometry would.
    let mut clicked = ui.clone();
    assert!(
        matches!(
            handle_mouse_as_drawn(at, &mut clicked, &before.view(), &drawn, &ui),
            KeyOutcome::Act(Intent::Call { ref card, .. }) if *card == id("nowhere")
        ),
        "{clicked:?}"
    );

    // `nowhere` is gone from the list the state now draws.
    let mut after = Scene::new();
    after
        .derived
        .crypts
        .retain(|crypt| !crypt.cards.contains(&id("nowhere")));
    after.derived.cards.retain(|card| card.id != id("nowhere"));
    let mut clicked = ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(at, &mut clicked, &after.view(), &drawn, &ui),
        KeyOutcome::Ignored
    );
    assert_eq!(clicked, ui, "nothing changed");
}

/// final-r2 F-1: a queued click on a drawn confirmation answers it while that same confirmation
/// is open — exactly as an unqueued click does — and does nothing once another has replaced it.
#[test]
fn a_queued_click_on_a_confirmation_answers_only_the_confirmation_drawn() {
    let scene = Scene::new();
    let view = scene.view();
    let confirmation = |session: &str| Confirmation {
        on_confirm: Intent::Resurrect {
            card: id(session),
            placement: agentlemancer_core::domain::Placement::SplitRight,
            confirmed: true,
        },
        reason: ConfirmationReason::ResurrectSuperseded {
            card: id(session),
            title: format!("{session} title"),
        },
        default: ConfirmationDefault::Yes,
    };
    let mut drawn_ui = selected(living_row());
    drawn_ui.arm_confirmation(confirmation("dead"));
    let drawn = layout(&view, &drawn_ui);
    let Some((yes, no)) = agentlemancer_ui::render::confirm_key_zones(
        drawn.content,
        ConfirmationDefault::Yes,
        drawn_ui.words(),
    ) else {
        panic!("the dialog draws its answers: {drawn:#?}");
    };
    for zone in [yes, no] {
        let at = click(zone.x, zone.y, MouseButton::Left);
        let mut queued = drawn_ui.clone();
        let mut unqueued = drawn_ui.clone();
        assert_eq!(
            handle_mouse_as_drawn(at, &mut queued, &view, &drawn, &drawn_ui),
            handle_mouse(at, &mut unqueued, &view, WIDTH, HEIGHT),
            "{zone:?}"
        );
        assert_eq!(queued, unqueued);
        assert_eq!(queued.overlay(), &Overlay::None);

        let mut replaced = selected(living_row());
        replaced.arm_confirmation(confirmation("ancestor"));
        let before = replaced.clone();
        assert_eq!(
            handle_mouse_as_drawn(at, &mut replaced, &view, &drawn, &drawn_ui),
            KeyOutcome::Ignored,
            "{zone:?}"
        );
        assert_eq!(replaced, before, "the other dialog is left as it is");
    }
}

/// final-r2 F-1: in the full-screen Finder a queued click on a drawn detail-pane label is its key
/// while the pane describes the same row, and a queued click on a row selects it, from wherever
/// the selection moved, while the query still lists it.
#[test]
fn a_queued_click_in_the_full_screen_finder_acts_only_on_what_is_still_there() {
    let scene = finder_scene();
    let view = scene.view();
    let (width, height) = FINDER;
    let drawn_ui = finder_on(&view, &session_pick("living"), width, height);
    let drawn = frame_layout(&view, &drawn_ui, Rect::new(0, 0, width, height));
    let detail = finder_detail(&view, &drawn_ui, width, height);
    let Some(zone) = detail.action_zones.first() else {
        panic!("living's Finder pane offers actions: {detail:#?}");
    };
    let label = click(zone.area.x, zone.area.y, MouseButton::Left);

    // The same row described: exactly what an unqueued click does.
    let mut queued = drawn_ui.clone();
    let mut unqueued = drawn_ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(label, &mut queued, &view, &drawn, &drawn_ui),
        handle_mouse(label, &mut unqueued, &view, width, height)
    );
    assert_eq!(queued, unqueued);

    // Another row described now: the label drawn was living's.
    let mut moved = finder_on(&view, &session_pick("dead"), width, height);
    let before = moved.clone();
    assert_eq!(
        handle_mouse_as_drawn(label, &mut moved, &view, &drawn, &drawn_ui),
        KeyOutcome::Ignored
    );
    assert_eq!(moved, before);

    // A row still listed is selected by identity, from wherever the selection moved.
    let Some(wide) = &drawn.finder else {
        panic!("the full-screen Finder");
    };
    let Some((_, y)) = wide
        .rows
        .iter()
        .find(|(pick, _)| *pick == session_pick("floating"))
    else {
        panic!("floating's row is drawn");
    };
    let row = click(wide.table.x + 2, *y, MouseButton::Left);
    let mut moved = finder_on(&view, &session_pick("dead"), width, height);
    assert_eq!(
        handle_mouse_as_drawn(row, &mut moved, &view, &drawn, &drawn_ui),
        KeyOutcome::Handled
    );
    assert!(
        matches!(moved.overlay(), Overlay::Finder { selected: Some(pick), .. } if *pick == session_pick("floating")),
        "{:?}",
        moved.overlay()
    );
}

/// final-r3 F-1: in the narrow Finder a queued click names the Session the frame drew on that
/// line ([`FrameLayout::finder_cards`]), never whatever the Catalog would rank there now: it
/// selects that Session, from wherever the selection moved, while the Finder still lists it —
/// and does nothing once it does not.
#[test]
fn a_queued_click_on_a_narrow_finder_row_names_the_session_drawn_on_that_line() {
    let scene = finder_scene();
    let view = scene.view();
    let size = (40, 40);
    let drawn_ui = finder_on(&view, &session_pick("living"), size.0, size.1);
    let drawn = frame_layout(&view, &drawn_ui, Rect::new(0, 0, size.0, size.1));
    let Some((_, y)) = drawn
        .finder_cards
        .iter()
        .find(|(pick, _)| *pick == session_pick("dead"))
    else {
        panic!("dead's row is drawn: {:?}", drawn.finder_cards);
    };
    assert!(
        screen_line(&view, &drawn_ui, size, *y).contains("dead title"),
        "the frame draws dead's row on line {y}"
    );
    // Its second line names it too.
    let at = click(2, *y + 1, MouseButton::Left);

    let mut moved = finder_on(&view, &session_pick("floating"), size.0, size.1);
    assert_eq!(
        handle_mouse_as_drawn(at, &mut moved, &view, &drawn, &drawn_ui),
        KeyOutcome::Handled
    );
    assert_eq!(finder_selection(&moved), Some(session_pick("dead")));

    // The Catalog lists nothing now: the row drawn is gone.
    let mut gone = finder_scene();
    gone.catalog = CatalogView::unloaded();
    let mut now = drawn_ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(at, &mut now, &gone.view(), &drawn, &drawn_ui),
        KeyOutcome::Ignored
    );
    assert_eq!(now, drawn_ui, "nothing changed");
}
