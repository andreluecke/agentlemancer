//! Arc 19 slice 3 acceptance, the UI half of `s` on a worktree row (`ADR-0044`; A7, rulings L2 and
//! L7): the Summon
//! picker's `enter` on a worktree row decides by go-to-worktree's rule — no place or one place
//! decides at once, two or more open the place picker over the places that are not parked; `t`
//! and `w` keep their meaning. What the landing then does — the new tab and its title, the split
//! beside the one or the chosen place, never beside a parked one — is pinned black-box by J43
//! (`crates/agentlemancer-e2e/tests/create_journey.rs`), never by this file's reading of an action's
//! shape (D3); this file pins which keys open what, what the picker draws, and that
//! its keys move, act and close, through the crate's public seam only.

use std::path::PathBuf;

use agentlemancer_core::domain::{
    Chamber, ChamberId, Crypt, CryptId, CryptKind, HarnessKind, InertText, ListingProvenance,
    ListingState, PaneId, Place, Placement, TabId, TickId, TrackingState, TreeKind, VerifiedPane,
    WindowId,
};
use agentlemancer_core::git_facts::{ChamberFacts, FolderPresence, GitAnswer};
use agentlemancer_core::plan::Intent;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices, Overlay,
    Selection, StateSince, UiState, UiView, draw, handle_key,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const REPO: &str = "/w/agentlemancer";
const ALPHA: &str = "/w/agentlemancer-alpha";
const BETA: &str = "/w/agentlemancer-beta";
const GAMMA: &str = "/w/agentlemancer-gamma";
const DELTA: &str = "/w/agentlemancer-delta";

const WIDTH: u16 = 92;
const HEIGHT: u16 = 30;

fn place(pane: u64, window: u64, tab: u64, cwd: &str, parked: bool) -> Place {
    Place {
        pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
        window: WindowId::new(window),
        tab: TabId::new(tab),
        parked,
        tab_title: Some(InertText::from_untrusted("build")),
        cwd: PathBuf::from(cwd),
        card: None,
    }
}

/// A linked worktree row whose folder is known present, holding `places`.
fn worktree(path: &str, places: Vec<Place>) -> Chamber {
    let title = PathBuf::from(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Chamber {
        id: ChamberId::new(PathBuf::from(path)),
        short: title.trim_start_matches("agentlemancer-").to_owned(),
        title,
        branch: None,
        main: path == REPO,
        tree: TreeKind::Working,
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

/// `alpha` has no place; `beta` one; `gamma` two that are not parked (its folder and a
/// subfolder) and one parked in the Shadowrealm; `delta` one not parked and one parked.
fn estate() -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(REPO)),
            title: "agentlemancer".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers: vec![
                worktree(REPO, Vec::new()),
                worktree(ALPHA, Vec::new()),
                worktree(BETA, vec![place(11, 1, 2, BETA, false)]),
                worktree(
                    GAMMA,
                    vec![
                        place(21, 1, 3, GAMMA, false),
                        place(22, 1, 3, &format!("{GAMMA}/sub"), false),
                        place(23, 9, 9, GAMMA, true),
                    ],
                ),
                worktree(
                    DELTA,
                    vec![place(24, 1, 4, DELTA, false), place(25, 9, 9, DELTA, true)],
                ),
            ],
            cards: Vec::new(),
        }],
        cards: Vec::new(),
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

fn rendered(view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let mut terminal = match Terminal::new(TestBackend::new(WIDTH, HEIGHT)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer().clone();
    (0..HEIGHT)
        .map(|y| {
            let line: String = (0..WIDTH)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

fn typed(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// `s` on the worktree row at `path`: the Summon picker opens at its folder.
fn summon_on(path: &str, view: &UiView<'_>) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(Selection::Chamber(ChamberId::new(PathBuf::from(path))));
    assert_eq!(handle_key(typed('s'), &mut ui, view), KeyOutcome::Handled);
    assert!(
        matches!(ui.overlay(), Overlay::Summon { folder, .. } if folder.as_path() == std::path::Path::new(path)),
        "control: s opens Summon at {path}: {:?}",
        ui.overlay()
    );
    ui
}

#[test]
fn a7_no_place_one_place_or_one_beside_a_parked_one_decide_at_once_without_the_place_picker() {
    // The picker's boundary (L7, `landing::summon_landing`): fewer than two places that are not
    // parked is no choice, so `enter` acts and leaves nothing open — a parked place is never a
    // landing, so delta's one other place decides at once too. Where it lands is J43's.
    let scene = Scene::new();
    let view = scene.view();
    for path in [ALPHA, BETA, DELTA, REPO] {
        let mut ui = summon_on(path, &view);
        let outcome = handle_key(press(KeyCode::Enter), &mut ui, &view);
        assert!(
            matches!(outcome, KeyOutcome::Act(_)),
            "enter on {path}'s Summon acts at once: {outcome:?}"
        );
        assert_eq!(
            ui.overlay(),
            &Overlay::None,
            "no place picker and nothing left open for {path}"
        );
    }
}

#[test]
fn a7_two_places_open_the_place_picker_without_the_parked_one_and_enter_lands_the_choice() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = summon_on(GAMMA, &view);
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled,
        "two places: the choice is the operator's"
    );
    assert!(
        !matches!(ui.overlay(), Overlay::None | Overlay::Summon { .. }),
        "the place picker is open: {:?}",
        ui.overlay()
    );
    let screen = rendered(&view, &ui).join("\n");
    let title = format!(
        "{} agentlemancer-gamma",
        agentlemancer_core::lexicon::Phrase::LandingPickerTitle.display(ui.words())
    );
    assert!(
        screen.contains(&title),
        "the picker names the worktree:\n{screen}"
    );
    assert!(
        screen.contains("> pane 21  in .") && screen.contains("pane 22  in ./sub"),
        "both places listed, the first in tab order highlighted (no focus seen):\n{screen}"
    );
    assert!(
        !screen.contains("pane 23"),
        "a parked place is never offered:\n{screen}"
    );
    assert!(
        !screen.contains("new tab here") && !screen.contains("in the Portal"),
        "the place picker offers places only — t is the new tab:\n{screen}"
    );

    assert_eq!(handle_key(typed('j'), &mut ui, &view), KeyOutcome::Handled);
    let moved = rendered(&view, &ui).join("\n");
    assert!(
        moved.contains("> pane 22  in ./sub"),
        "j moves to the second place:\n{moved}"
    );
    assert_eq!(
        handle_key(typed('j'), &mut ui, &view),
        KeyOutcome::Ignored,
        "no further choice: the parked place is not one"
    );

    let outcome = handle_key(press(KeyCode::Enter), &mut ui, &view);
    assert!(
        matches!(outcome, KeyOutcome::Act(_)),
        "enter in the place picker acts (the chosen place's split is J43's): {outcome:?}"
    );
    assert_eq!(ui.overlay(), &Overlay::None);

    // `esc` in the place picker closes it and asks nothing.
    let mut ui = summon_on(GAMMA, &view);
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn a7_t_and_w_keep_their_meaning_on_a_worktree_row() {
    let scene = Scene::new();
    let view = scene.view();
    for (key, placement) in [('t', Placement::NewTab), ('w', Placement::NewWindow)] {
        let mut ui = summon_on(GAMMA, &view);
        assert_eq!(
            handle_key(typed(key), &mut ui, &view),
            KeyOutcome::Act(Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from(GAMMA),
                placement,
            }),
            "{key} in the Summon picker"
        );
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}
