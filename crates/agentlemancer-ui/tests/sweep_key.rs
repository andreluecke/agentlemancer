//! Arc 19 slice 4 acceptance, the UI half of `R` (`ADR-0045`; A1, A2, A5, A11): `R` on a repository
//! project's header puts that project's worktree rows into sweep in the list itself — a box before
//! each linked worktree while its facts are read (`[?]`), none on the main checkout — and `esc`
//! leaves it; `R` on any other row, a plain folder, `~` or `(no folder)` says why and asks nothing
//! of the shell; the key map names `R`.
//!
//! Every fixture is built by hand and driven through the crate's public seam only — `handle_key`,
//! `draw` on a `TestBackend`, `KEY_HELP`/`key_help` — so the file compiles against today's crate
//! and fails, by what is drawn and what the keys return, until the key exists.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, ListingState, SessionId, StateReason, TickId, TrackingState,
    TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::plan::{Confirmation, ConfirmationDefault, ConfirmationReason, Intent};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KEY_HELP, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notice,
    NoticeScope, NoticeSeverity, Notices, Overlay, Selection, StateSince, UiState, UiView, draw,
    handle_key, key_help,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const REPO: &str = "/w/agentlemancer";
const FEAT: &str = "/w/agentlemancer-feat";
const SPIKE: &str = "/w/agentlemancer-spike";
const PLAIN: &str = "/w/notes";
const HOME: &str = "/home/op";

/// M at the list's cap, tall enough that every row of the estate is drawn whole.
const WIDTH: u16 = 92;
const HEIGHT: u16 = 40;

/// The flashes F1–F4.
const NEEDS_HEADER: Phrase = Phrase::SweepNeedsHeader;
const IN_PLAIN_FOLDER: Phrase = Phrase::SweepInPlainFolder;
const IN_HOME: Phrase = Phrase::SweepInHome;
const IN_NO_FOLDER: Phrase = Phrase::SweepInNoFolder;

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

/// A repository with its main checkout (one quiet agent) and two linked worktrees; a plain
/// folder; `~`; `(no folder)` with one agent directly under its header.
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
                    chamber(SPIKE, false, TreeKind::Working, &[]),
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

/// The frame as one line, every run of whitespace one space: a sentence the footer wraps reads
/// whole.
fn flat(view: &UiView<'_>, ui: &UiState) -> String {
    rendered(WIDTH, HEIGHT, view, ui)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The drawn line of the worktree row labelled `label` (`ψ agentlemancer-feat`, `⌂ main`), whatever
/// its box column holds.
fn row_of<'a>(screen: &'a [String], label: &str) -> Option<&'a str> {
    screen.iter().map(String::as_str).find(|line| {
        line.find(label).is_some_and(|at| {
            let after = &line[at + label.len()..];
            after.is_empty() || after.starts_with(' ')
        })
    })
}

/// Whether `line` opens with a sweep box (`[x]`, `[ ]`, `[?]`).
fn has_box(line: &str) -> bool {
    let line = line.trim_start();
    ["[x] ", "[ ] ", "[?] "]
        .iter()
        .any(|mark| line.starts_with(mark))
}

fn typed(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

fn shifted(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::SHIFT)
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
fn a1_r_on_a_repository_header_puts_its_worktree_rows_into_sweep_with_boxes_reading() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    let before = rendered(WIDTH, HEIGHT, &view, &ui);
    assert!(
        !before.iter().any(|line| has_box(line)),
        "control: no box before R:\n{}",
        before.join("\n")
    );

    // Typed as a terminal sends it: `R` carries SHIFT; the binding is a plain character.
    for key in [typed('R'), shifted('R')] {
        let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
        let outcome = handle_key(key, &mut ui, &view);
        assert!(
            !matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Act(_)),
            "R on a repository header enters sweep and asks the shell to read, deciding nothing \
             yet: {outcome:?}"
        );
    }

    let outcome = handle_key(typed('R'), &mut ui, &view);
    assert!(
        !matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Act(_)),
        "{outcome:?}"
    );
    assert_eq!(
        ui.overlay(),
        &Overlay::None,
        "sweep is in the list itself, never an overlay (L24)"
    );
    let screen = rendered(WIDTH, HEIGHT, &view, &ui);
    let text = screen.join("\n");
    for label in ["ψ agentlemancer-feat", "ψ agentlemancer-spike"] {
        let Some(row) = row_of(&screen, label) else {
            panic!("the row {label} is drawn:\n{text}");
        };
        assert!(
            row.trim_start().starts_with(&format!("[?] {label}")),
            "a linked worktree whose facts are being read has the reading box before it: \
             {row:?}\n{text}"
        );
    }
    let Some(main) = row_of(&screen, "⌂ main") else {
        panic!("the main checkout's row is drawn:\n{text}");
    };
    assert!(
        !has_box(main) && !main.contains('['),
        "the main checkout has no box (L24): {main:?}"
    );
}

#[test]
fn a2_esc_leaves_the_sweep_and_the_list_draws_no_box() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = selected(Selection::Crypt(CryptId::new(PathBuf::from(REPO))));
    let _ = handle_key(typed('R'), &mut ui, &view);
    let swept = rendered(WIDTH, HEIGHT, &view, &ui);
    assert!(
        swept.iter().any(|line| has_box(line)),
        "control: R drew the boxes:\n{}",
        swept.join("\n")
    );

    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled,
        "esc leaves the sweep and asks nothing of the shell: nothing can have been written"
    );
    let after = rendered(WIDTH, HEIGHT, &view, &ui);
    assert!(
        !after.iter().any(|line| has_box(line)),
        "no box after esc:\n{}",
        after.join("\n")
    );
    assert!(
        row_of(&after, "ψ agentlemancer-feat").is_some(),
        "the list is the list again:\n{}",
        after.join("\n")
    );
}

#[test]
fn a5_r_off_a_repository_header_says_why_and_does_nothing() {
    let scene = Scene::new();
    let view = scene.view();
    for (selection, why) in [
        (
            Selection::Chamber(ChamberId::new(PathBuf::from(FEAT))),
            NEEDS_HEADER,
        ),
        (
            Selection::Chamber(ChamberId::new(PathBuf::from(REPO))),
            NEEDS_HEADER,
        ),
        (Selection::Card(id("resting")), NEEDS_HEADER),
        (
            Selection::Crypt(CryptId::new(PathBuf::from(PLAIN))),
            IN_PLAIN_FOLDER,
        ),
        (Selection::Crypt(CryptId::new(PathBuf::from(HOME))), IN_HOME),
        (Selection::Crypt(CryptId::new(PathBuf::new())), IN_NO_FOLDER),
    ] {
        let mut ui = selected(selection.clone());
        let why = why.display(ui.words());
        assert!(
            !flat(&view, &ui).contains(why),
            "control: the words are not on screen before R on {selection:?}"
        );
        assert_eq!(
            handle_key(typed('R'), &mut ui, &view),
            KeyOutcome::Handled,
            "R on {selection:?} is handled — it says why — and asks nothing of the shell"
        );
        assert_eq!(
            ui.overlay(),
            &Overlay::None,
            "nothing opens on {selection:?}"
        );
        let screen = flat(&view, &ui);
        assert!(
            screen.contains(why),
            "R on {selection:?} says {why:?}: {screen}"
        );
        let lines = rendered(WIDTH, HEIGHT, &view, &ui);
        assert!(
            !lines.iter().any(|line| has_box(line)),
            "R on {selection:?} draws no box:\n{}",
            lines.join("\n")
        );
    }

    // Nothing selected: what the key does, and where to press it.
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    assert_eq!(handle_key(typed('R'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
    let screen = flat(&view, &ui);
    assert!(
        screen.contains(NEEDS_HEADER.display(ui.words())),
        "{screen}"
    );
}

#[test]
fn a11_the_key_map_names_r_in_both_vocabularies() {
    for (words, table) in [
        (Words::Necromancer, KEY_HELP),
        (Words::Plain, key_help(Words::Plain)),
    ] {
        assert!(
            table
                .iter()
                .any(|entry| entry.keys == "R" && entry.effect.contains("sweep its worktrees")),
            "the {words:?} key map names R: {table:?}"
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
            line.starts_with("R ") && line.contains("sweep its worktrees")
        }),
        "the ? overlay draws R's line:\n{}",
        help.join("\n")
    );
}

/// The repository's header folded (`collapsed`), nothing else chosen.
fn folded_repository() -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(REPO))],
        collapsed: [CryptId::new(PathBuf::from(REPO))].into_iter().collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    })
}

#[test]
fn a2b_r_on_a_folded_header_shows_its_rows_for_the_sweep_and_esc_folds_it_again() {
    // L20: `R` on a project header sweeps it; a folded repository header is still that header.
    // The rows are drawn for the sweep only: no
    // fold intent is emitted at any key, and `esc` restores the fold the tracking holds.
    let mut scene = Scene::new();
    scene.tracking = folded_repository();
    let view = scene.view();
    let header = Selection::Crypt(CryptId::new(PathBuf::from(REPO)));
    let mut ui = selected(header.clone());
    let folded = rendered(WIDTH, HEIGHT, &view, &ui);
    assert!(
        row_of(&folded, "ψ agentlemancer-feat").is_none(),
        "control: the folded header draws none of its worktree rows:\n{}",
        folded.join("\n")
    );

    let outcome = handle_key(typed('R'), &mut ui, &view);
    assert!(
        !matches!(outcome, KeyOutcome::Ignored | KeyOutcome::Act(_)),
        "R on a folded repository header enters sweep, it neither refuses nor folds: {outcome:?}"
    );
    let screen = rendered(WIDTH, HEIGHT, &view, &ui);
    let text = screen.join("\n");
    for label in ["ψ agentlemancer-feat", "ψ agentlemancer-spike"] {
        let Some(row) = row_of(&screen, label) else {
            panic!("the folded project's row {label} is drawn for the sweep:\n{text}");
        };
        assert!(
            row.trim_start().starts_with(&format!("[?] {label}")),
            "{label} has its reading box: {row:?}\n{text}"
        );
    }
    assert!(
        !flat(&view, &ui).contains("open it with space"),
        "R says nothing of a fold: {text}"
    );

    // The revealed rows are reachable: what is drawn is what `j` walks.
    let moved = handle_key(typed('j'), &mut ui, &view);
    assert!(!matches!(moved, KeyOutcome::Act(_)), "{moved:?}");
    assert!(
        matches!(
            ui.selection(),
            Some(Selection::Chamber(_) | Selection::Card(_))
        ),
        "j walks onto a revealed row: {:?}",
        ui.selection()
    );

    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled,
        "esc leaves the sweep and asks nothing of the shell: no fold was written"
    );
    let after = rendered(WIDTH, HEIGHT, &view, &ui);
    assert!(
        row_of(&after, "ψ agentlemancer-feat").is_none() && !after.iter().any(|line| has_box(line)),
        "the project is folded again and draws no box:\n{}",
        after.join("\n")
    );
    assert_eq!(
        ui.selection(),
        Some(&header),
        "a selected row the restored fold hides moves to the project's header"
    );
}

/// A confirmation whose question lists `panes` open panes, one tab label each (`pane-000` …).
fn long_confirmation(panes: usize) -> Confirmation {
    Confirmation {
        on_confirm: Intent::RemoveWorktree {
            folder: PathBuf::from(FEAT),
            facts: None,
            answer: agentlemancer_core::worktree_remove::RemoveAnswer::Ask,
        },
        reason: ConfirmationReason::RemoveWorktree {
            worktree: "agentlemancer-feat".to_owned(),
            branch: None,
            open_panes: (panes, (0..panes).map(|n| format!("pane-{n:03}")).collect()),
            buried: 0,
        },
        default: ConfirmationDefault::No,
    }
}

/// The frame at `width` × 24 as one line, every run of whitespace one space.
fn short_flat(width: u16, view: &UiView<'_>, ui: &UiState) -> String {
    rendered(width, 24, view, ui)
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Presses `code` until the overlay stops moving (`Ignored`), at most `LIMIT` times; how many
/// presses moved it.
fn press_until_ignored(code: KeyCode, ui: &mut UiState, view: &UiView<'_>) -> usize {
    const LIMIT: usize = 600;
    let mut moved = 0;
    while moved < LIMIT && handle_key(press(code), ui, view) != KeyOutcome::Ignored {
        moved += 1;
    }
    moved
}

#[test]
fn a3b_a_long_confirmation_scrolls_to_its_last_line_at_every_width() {
    // The sweep's question may name a hundred rows: evidence in a confirmation is readable to its
    // last character. Measured today: no key moves a confirmation. Stood in by the
    // confirmation `d` already asks, with 400 open panes (enough to overflow the 24-line body at every width — the whole
    // one-line question wraps to about 14 lines at 92 and 187 columns), which draws through the same overlay.
    const PANES: usize = 400;
    let scene = Scene::new();
    let view = scene.view();
    for width in [40_u16, 92, 187] {
        let mut ui = UiState::new();
        ui.set_frame_size(width, 24);
        ui.arm_confirmation(long_confirmation(PANES));
        let top = short_flat(width, &view, &ui);
        assert!(
            top.contains("pane-000") && !top.contains("pane-399"),
            "control at {width} columns: the first pane is drawn, the last is not: {top}"
        );

        for code in [KeyCode::PageDown, KeyCode::Down] {
            let mut ui = UiState::new();
            ui.set_frame_size(width, 24);
            ui.arm_confirmation(long_confirmation(PANES));
            let moved = press_until_ignored(code, &mut ui, &view);
            assert!(
                moved > 0,
                "{code:?} scrolls the confirmation at {width} columns"
            );
            let bottom = short_flat(width, &view, &ui);
            assert!(
                bottom.contains("pane-399"),
                "{code:?} reaches the last open pane at {width} columns: {bottom}"
            );
        }

        let mut ui = UiState::new();
        ui.set_frame_size(width, 24);
        ui.arm_confirmation(long_confirmation(PANES));
        assert_eq!(
            handle_key(press(KeyCode::End), &mut ui, &view),
            KeyOutcome::Handled,
            "End scrolls to the end at {width} columns"
        );
        assert!(short_flat(width, &view, &ui).contains("pane-399"));
        assert_eq!(
            handle_key(press(KeyCode::Home), &mut ui, &view),
            KeyOutcome::Handled
        );
        let back = short_flat(width, &view, &ui);
        assert!(
            back.contains("pane-000") && !back.contains("pane-399"),
            "Home comes back to the first line: {back}"
        );

        // The answers work at any scroll position: the question is not dismissed by scrolling.
        let _ = handle_key(press(KeyCode::End), &mut ui, &view);
        match handle_key(typed('y'), &mut ui, &view) {
            KeyOutcome::Act(intent) => assert_eq!(intent, long_confirmation(PANES).on_confirm),
            other => panic!("y answers Yes at the end of the question: {other:?}"),
        }
        let mut ui = UiState::new();
        ui.set_frame_size(width, 24);
        ui.arm_confirmation(long_confirmation(PANES));
        let _ = handle_key(press(KeyCode::End), &mut ui, &view);
        assert_eq!(handle_key(typed('n'), &mut ui, &view), KeyOutcome::Handled);
        assert_eq!(ui.overlay(), &Overlay::None, "n closes it from the end");
    }
}

#[test]
fn a4b_the_notices_overlay_scrolls_to_its_last_notice_at_every_width() {
    // The sweep's per-row report lives in the notices list; every notice's detail is "never
    // truncated" there (`notice.rs`), so the list must scroll. Measured today:
    // 100 notices at 24 lines show the first and never the last, and no key moves them.
    let mut scene = Scene::new();
    for n in 0..100 {
        scene.notices.push(Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Action,
            summary: format!("notice {n:03}"),
            detail: format!("what happened to worktree-{n:03}"),
        });
    }
    let view = scene.view();
    for width in [40_u16, 92, 187] {
        for code in [KeyCode::PageDown, KeyCode::Down, KeyCode::End] {
            let mut ui = UiState::new();
            ui.set_frame_size(width, 24);
            assert_eq!(handle_key(typed('!'), &mut ui, &view), KeyOutcome::Handled);
            assert_eq!(ui.overlay(), &Overlay::Notices, "control: ! opens the list");
            let top = short_flat(width, &view, &ui);
            assert!(
                top.contains("worktree-000") && !top.contains("worktree-099"),
                "control at {width} columns: the first notice is drawn, the last is not: {top}"
            );
            let moved = press_until_ignored(code, &mut ui, &view);
            assert!(moved > 0, "{code:?} scrolls the notices at {width} columns");
            let bottom = short_flat(width, &view, &ui);
            assert!(
                bottom.contains("worktree-099"),
                "{code:?} reaches the last notice at {width} columns: {bottom}"
            );
            assert_eq!(
                handle_key(press(KeyCode::Esc), &mut ui, &view),
                KeyOutcome::Handled
            );
            assert_eq!(ui.overlay(), &Overlay::None, "esc closes it from the end");
        }
    }
}
