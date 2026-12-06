//! Arc 19 slice 3 acceptance, the UI half of `n` (`ADR-0044`; A1, A2, A4, A10): `n` on a header, a
//! worktree row or an agent row of a repository project opens the one-line name field naming the
//! project, `esc` closes it and nothing is asked of the shell; on a plain-folder project, `~`,
//! `(no folder)` or a bare hub it says why and opens nothing; `enter` on an empty name keeps the
//! field open with the refusal's own sentence; the key map names `n`.
//!
//! Every fixture is built by hand and driven through the crate's public seam only — `handle_key`,
//! `draw` on a `TestBackend`, `KEY_HELP`/`key_help` — so the file compiles against today's crate
//! and fails, by what is drawn and what the keys return, until the key exists.

use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, ListingState, SessionId, StateReason, TickId, TrackingState,
    TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KEY_HELP, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices,
    Overlay, Selection, StateSince, UiState, UiView, draw, handle_key, key_help,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const REPO: &str = "/w/agentlemancer";
const FEAT: &str = "/w/agentlemancer-feat";
const PLAIN: &str = "/w/notes";
const HOME: &str = "/home/op";
const HUB: &str = "/w/hub.git";
const HUB_X: &str = "/w/hub-x";

/// M at the list's cap, tall enough that every row of the estate is drawn whole.
const WIDTH: u16 = 92;
const HEIGHT: u16 = 40;

/// The field's title for the repository `agentlemancer` as `ui`'s vocabulary spells it
/// (`Phrase::NewWorktreeTitle`).
fn field_title(ui: &UiState) -> String {
    format!(
        "{} agentlemancer",
        Phrase::NewWorktreeTitle.display(ui.words())
    )
}

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(session: &str, title: &str, folder: &str) -> Card {
    Card {
        id: id(session),
        state: CardState::Idle,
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

/// A row nobody has looked at yet, its short name its folder's name (`main` for the main
/// checkout).
fn chamber(path: &str, main: bool, tree: TreeKind, cards: &[&str]) -> Chamber {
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
        tree,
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

fn crypt(path: &str, title: &str, kind: CryptKind, chambers: Vec<Chamber>) -> Crypt {
    let cards = chambers
        .iter()
        .flat_map(|chamber| chamber.cards.iter().cloned())
        .collect();
    Crypt {
        id: CryptId::new(PathBuf::from(path)),
        title: title.to_owned(),
        kind,
        hidden: false,
        chambers,
        cards,
    }
}

fn repository() -> CryptKind {
    CryptKind::Repository {
        base: GitAnswer::NotAsked,
        listing: ListingState::NotAsked,
    }
}

/// A repository with its main checkout (one quiet agent) and a linked worktree; a plain folder;
/// `~`; `(no folder)` with one agent directly under its header; and a bare hub with its own bare
/// row and one linked worktree.
fn estate() -> Derived {
    let mut plain_row = chamber(PLAIN, true, TreeKind::Working, &[]);
    plain_row.listing = ListingProvenance::PlainFolder;
    let mut home_row = chamber(HOME, true, TreeKind::Working, &[]);
    home_row.listing = ListingProvenance::PlainFolder;
    Derived {
        tick: TickId::new(1),
        crypts: vec![
            crypt(
                REPO,
                "agentlemancer",
                repository(),
                vec![
                    chamber(REPO, true, TreeKind::Working, &["resting"]),
                    chamber(FEAT, false, TreeKind::Working, &[]),
                ],
            ),
            crypt(
                HUB,
                "hub",
                repository(),
                vec![
                    chamber(HUB, false, TreeKind::Bare, &[]),
                    chamber(HUB_X, false, TreeKind::Working, &[]),
                ],
            ),
            crypt(PLAIN, "notes", CryptKind::Folder, vec![plain_row]),
            crypt(HOME, "~", CryptKind::Home, vec![home_row]),
            Crypt {
                cards: vec![id("nowhere")],
                ..crypt("", "", CryptKind::NoFolder, Vec::new())
            },
        ],
        cards: vec![
            card("resting", "resting in the main checkout", REPO),
            card("nowhere", "an agent with no folder", ""),
        ],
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

/// The frame as one line, every run of whitespace one space: a sentence the overlay wraps reads
/// whole.
fn flat(view: &UiView<'_>, ui: &UiState) -> String {
    rendered(WIDTH, HEIGHT, view, ui)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn typed(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// A UI sized to the frame, with `selection` selected.
fn selected(selection: Selection) -> UiState {
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(selection);
    ui
}

#[test]
fn a1_n_opens_the_name_field_naming_the_project_from_its_header_worktree_and_agent_rows() {
    let scene = Scene::new();
    let view = scene.view();
    for selection in [
        Selection::Crypt(CryptId::new(PathBuf::from(REPO))),
        Selection::Chamber(ChamberId::new(PathBuf::from(REPO))),
        Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
        Selection::Card(id("resting")),
    ] {
        let mut ui = selected(selection.clone());
        assert!(
            !flat(&view, &ui).contains(&field_title(&ui)),
            "control: no field before n on {selection:?}"
        );

        assert_eq!(
            handle_key(typed('n'), &mut ui, &view),
            KeyOutcome::Handled,
            "n only opens the field on {selection:?}"
        );
        assert_ne!(ui.overlay(), &Overlay::None, "n on {selection:?}");
        let opened = flat(&view, &ui);
        assert!(
            opened.contains(&field_title(&ui)),
            "the field names the project on {selection:?}: {opened}"
        );

        // The field takes the typed name, and asks nothing of the shell while it does.
        for ch in "fix-1".chars() {
            assert_eq!(handle_key(typed(ch), &mut ui, &view), KeyOutcome::Handled);
        }
        let typing = flat(&view, &ui);
        assert!(
            typing.contains("> fix-1"),
            "the typed name is drawn in the field on {selection:?}: {typing}"
        );

        // `esc` closes it; nothing was asked of the shell, so nothing can have been written.
        assert_eq!(
            handle_key(press(KeyCode::Esc), &mut ui, &view),
            KeyOutcome::Handled
        );
        assert_eq!(ui.overlay(), &Overlay::None, "esc closes the field");
        assert!(
            !flat(&view, &ui).contains(&field_title(&ui)),
            "the field is gone after esc on {selection:?}"
        );
    }
}

#[test]
fn a2_n_on_a_project_that_is_no_repository_says_why_and_opens_nothing() {
    let scene = Scene::new();
    let view = scene.view();
    let plain = Phrase::CreateInPlainFolder;
    let home = Phrase::CreateInHome;
    let nowhere = Phrase::CreateInNoFolder;
    let bare = Phrase::CreateInBareHub;
    for (selection, why) in [
        (Selection::Crypt(CryptId::new(PathBuf::from(PLAIN))), plain),
        (
            Selection::Chamber(ChamberId::new(PathBuf::from(PLAIN))),
            plain,
        ),
        (Selection::Crypt(CryptId::new(PathBuf::from(HOME))), home),
        (Selection::Crypt(CryptId::new(PathBuf::new())), nowhere),
        (Selection::Card(id("nowhere")), nowhere),
        (Selection::Crypt(CryptId::new(PathBuf::from(HUB))), bare),
        (Selection::Chamber(ChamberId::new(PathBuf::from(HUB))), bare),
        (
            Selection::Chamber(ChamberId::new(PathBuf::from(HUB_X))),
            bare,
        ),
    ] {
        let mut ui = selected(selection.clone());
        assert_eq!(
            handle_key(typed('n'), &mut ui, &view),
            KeyOutcome::Handled,
            "n on {selection:?} is handled — it says why — and asks nothing of the shell"
        );
        assert_eq!(ui.overlay(), &Overlay::None, "no field on {selection:?}");
        let screen = flat(&view, &ui);
        let why = why.display(ui.words());
        assert!(
            screen.contains(why),
            "n on {selection:?} says {why:?}: {screen}"
        );
    }

    // Nothing selected: what the key does, and where to press it.
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
    let screen = flat(&view, &ui);
    assert!(
        screen.contains(Phrase::CreateNeedsProject.display(ui.words())),
        "{screen}"
    );
}

#[test]
fn a4_enter_on_an_empty_name_keeps_the_field_open_with_the_refusals_own_sentence() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
    assert_ne!(ui.overlay(), &Overlay::None, "n opens the field");

    // `CreateRefusal::EmptyName`'s sentence (`ADR-0042` W1), decided before anything is asked.
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled,
        "an empty name asks nothing of the shell"
    );
    let screen = flat(&view, &ui);
    assert!(
        screen.contains(&field_title(&ui)),
        "the field stays open: {screen}"
    );
    assert!(
        screen.contains(
            "the branch name is empty — name the branch the worktree is for; nothing was created"
        ),
        "the field shows why: {screen}"
    );
}

#[test]
fn a10_the_key_map_names_n_in_both_vocabularies_and_the_help_overlay_draws_it() {
    for (words, table) in [
        (Words::Necromancer, KEY_HELP),
        (Words::Plain, key_help(Words::Plain)),
    ] {
        assert!(
            table
                .iter()
                .any(|entry| entry.keys == "n"
                    && entry.effect.contains("a new worktree from a name")),
            "the {words:?} key map names n: {table:?}"
        );
    }
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, 80);
    assert_eq!(handle_key(typed('?'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::Help, "control: ? opens the key map");
    let help = rendered(WIDTH, 80, &view, &ui);
    assert!(
        help.iter().any(|line| {
            let line = line.trim_start();
            line.starts_with("n ") && line.contains("a new worktree from a name")
        }),
        "the ? overlay draws n's line:\n{}",
        help.join("\n")
    );
}

#[test]
fn backspace_removes_one_character_of_the_name_not_the_whole_name() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
    for ch in "fix-2".chars() {
        assert_eq!(handle_key(typed(ch), &mut ui, &view), KeyOutcome::Handled);
    }
    assert_eq!(
        handle_key(press(KeyCode::Backspace), &mut ui, &view),
        KeyOutcome::Handled
    );
    let after = flat(&view, &ui);
    assert!(
        after.contains("> fix-") && !after.contains("> fix-2"),
        "one character went: {after}"
    );
    assert_eq!(handle_key(typed('1'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::CreateWorktree {
            crypt: CryptId::new(PathBuf::from(REPO)),
            name: "fix-1".to_owned(),
        },
        "what is submitted is what was left after one Backspace"
    );
}

#[test]
fn a_creating_field_freezes_the_submitted_name_and_only_esc_acts() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
    for ch in "fix-1".chars() {
        assert_eq!(handle_key(typed(ch), &mut ui, &view), KeyOutcome::Handled);
    }
    assert!(matches!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::CreateWorktree { .. }
    ));
    let creating = ui.overlay().clone();
    assert_ne!(creating, Overlay::None, "the field waits");

    for key in [typed('x'), press(KeyCode::Backspace), press(KeyCode::Enter)] {
        assert_eq!(
            handle_key(key, &mut ui, &view),
            KeyOutcome::Ignored,
            "{key:?} while creating"
        );
        assert_eq!(ui.overlay(), &creating, "{key:?} left the field as it was");
    }
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None, "esc still closes it");
}

#[test]
fn a_typed_bidi_control_is_drawn_inert_and_never_dropped_or_raw() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
    for ch in "fix\u{202e}txt".chars() {
        assert_eq!(handle_key(typed(ch), &mut ui, &view), KeyOutcome::Handled);
    }
    let screen = rendered(WIDTH, HEIGHT, &view, &ui).join("\n");
    assert!(
        !screen.contains('\u{202e}'),
        "the raw control never reaches the screen: {screen:?}"
    );
    let flat = flat(&view, &ui);
    assert!(
        !flat.contains("> fixtxt"),
        "the control is shown, not silently dropped: {flat}"
    );
    assert!(flat.contains("> fix<U+202E>txt"), "{flat}");
}
