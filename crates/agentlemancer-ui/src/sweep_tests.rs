//! `ADR-0045`'s sweep through the UI: the boxes a survey settles, the keys and clicks that toggle
//! them, the one question `enter` asks over the checked rows only, and the confirmation's scroll
//! at the widths a hundred-row question overflows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Chamber, ChamberId, Crypt, CryptId, CryptKind, ListingProvenance, ListingState, TickId,
    TrackingState, TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{BranchName, ChamberFacts, GitAnswer, Oid};
use agentlemancer_core::plan::{
    Confirmation, ConfirmationDefault, ConfirmationReason, Intent, SweepAnswer,
};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::sweep::{SweepCandidate, SweepVerdict};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_remove::{
    BranchChoice, BranchVerdict, MergeEvidence, NotProvenWhy, RemoveAnswer,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

use crate::{
    CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton,
    MouseEvent, MouseEventKind, Notices, Overlay, Selection, StateSince, UiState, UiView, draw,
    handle_key, handle_mouse,
};

const REPO: &str = "/w/repo";
const WIDTH: u16 = 92;
const HEIGHT: u16 = 24;
const AT: ElapsedMillis = ElapsedMillis::new(0);

fn chamber(path: &str, main: bool) -> Chamber {
    let name = PathBuf::from(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut facts = ChamberFacts::not_asked();
    facts.changed = GitAnswer::known(0, AT);
    facts.untracked = GitAnswer::known(0, AT);
    facts.conflicted = GitAnswer::known(0, AT);
    Chamber {
        id: ChamberId::new(PathBuf::from(path)),
        short: if main {
            "main".to_owned()
        } else {
            name.clone()
        },
        title: name,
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
        facts,
        cards: Vec::new(),
        places: Vec::new(),
    }
}

fn derived() -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(REPO)),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers: vec![
                chamber(REPO, true),
                chamber("/w/repo-shipped", false),
                chamber("/w/repo-wip", false),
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
            derived: derived(),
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

fn screen(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("a draw: {error}");
    }
    let buffer = terminal.backend().buffer().clone();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn tip() -> Oid {
    Oid::parse(&"a".repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

fn proven(branch: &str) -> SweepVerdict {
    SweepVerdict::Candidate(SweepCandidate {
        choice: BranchChoice::Checked {
            branch: BranchName::new(branch.to_owned()),
            tip: tip(),
        },
        verdict: Some(BranchVerdict::Proven {
            branch: BranchName::new(branch.to_owned()),
            tip: tip(),
            evidence: MergeEvidence::Landed {
                base: BranchName::new("main".to_owned()),
            },
            base: None,
        }),
        open_panes: (1, vec!["tab 3".to_owned()]),
        buried: 2,
    })
}

fn unproven(branch: &str) -> SweepVerdict {
    SweepVerdict::Candidate(SweepCandidate {
        choice: BranchChoice::NotProven {
            branch: BranchName::new(branch.to_owned()),
        },
        verdict: Some(BranchVerdict::NotProven {
            branch: BranchName::new(branch.to_owned()),
            tip: Some(tip()),
            why: NotProvenWhy::NoOwnCommits,
            pr: None,
        }),
        open_panes: (0, Vec::new()),
        buried: 0,
    })
}

fn crypt() -> CryptId {
    CryptId::new(PathBuf::from(REPO))
}

fn id(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

/// The list in sweep with both worktrees surveyed: `shipped` proven, `wip` not.
fn surveyed() -> (Scene, UiState) {
    let scene = Scene::new();
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(Selection::Crypt(crypt()));
    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT),
        &mut ui,
        &scene.view(),
    );
    let KeyOutcome::SurveySweep {
        crypt: swept,
        folders,
    } = outcome
    else {
        panic!("R on a repository header surveys: {outcome:?}");
    };
    assert_eq!(swept, crypt());
    assert_eq!(
        folders,
        vec![
            PathBuf::from("/w/repo-shipped"),
            PathBuf::from("/w/repo-wip")
        ],
        "the main checkout is never read for a box"
    );
    assert!(ui.settle_sweep_row(&crypt(), &id("/w/repo-shipped"), proven("shipped")));
    assert!(ui.settle_sweep_row(&crypt(), &id("/w/repo-wip"), unproven("wip")));
    (scene, ui)
}

fn row_with<'a>(screen: &'a [String], label: &str) -> &'a str {
    screen
        .iter()
        .map(String::as_str)
        .find(|line| line.contains(label))
        .unwrap_or_else(|| panic!("{label} is drawn:\n{}", screen.join("\n")))
}

#[test]
fn a_survey_checks_only_what_it_proved_and_a_stranger_settles_nothing() {
    let (scene, ui) = surveyed();
    let lines = screen(WIDTH, HEIGHT, &scene.view(), &ui);
    assert!(
        row_with(&lines, "ψ repo-shipped")
            .trim_start()
            .starts_with("[x] ψ")
    );
    assert!(
        row_with(&lines, "ψ repo-wip")
            .trim_start()
            .starts_with("[ ] ψ")
    );
    let mut ui = ui;
    assert!(
        !ui.settle_sweep_row(
            &CryptId::new(PathBuf::from("/w/other")),
            &id("/w/repo-wip"),
            proven("x")
        ),
        "a verdict for a project the list is not sweeping changes nothing"
    );
    assert!(
        !ui.settle_sweep_row(&crypt(), &id("/w/appeared-later"), proven("x")),
        "nor one for a row R did not list"
    );
}

#[test]
fn space_and_a_click_toggle_and_enter_asks_over_the_checked_rows_only() {
    let (scene, mut ui) = surveyed();
    let view = scene.view();
    // `enter` over the survey's pre-check: only `shipped` goes, its panes and Buried counts carried.
    let KeyOutcome::Act(Intent::Sweep {
        crypt: swept,
        picks,
        answer,
    }) = handle_key(key(KeyCode::Enter), &mut ui, &view)
    else {
        panic!("enter asks the question");
    };
    assert_eq!((swept, answer), (crypt(), SweepAnswer::Ask));
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].folder, PathBuf::from("/w/repo-shipped"));
    assert_eq!(picks[0].open_panes, (1, vec!["tab 3".to_owned()]));
    assert_eq!(picks[0].buried, 2);

    // `space` on shipped unchecks it; on wip checks it; the rows go in the list's order.
    ui.select(Selection::Chamber(id("/w/repo-shipped")));
    assert_eq!(
        handle_key(key(KeyCode::Char(' ')), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled,
        "nothing is checked: the UI refuses an empty question itself"
    );
    // A click on wip's row selects it and checks its box.
    let lines = screen(WIDTH, HEIGHT, &view, &ui);
    let wip_row = lines
        .iter()
        .position(|line| line.contains("ψ repo-wip"))
        .unwrap_or_else(|| panic!("wip is drawn"));
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 8,
        row: u16::try_from(wip_row).unwrap_or(0),
        modifiers: KeyModifiers::NONE,
    };
    let _ = handle_mouse(click, &mut ui, &view, WIDTH, HEIGHT);
    let lines = screen(WIDTH, HEIGHT, &view, &ui);
    assert!(
        row_with(&lines, "ψ repo-wip")
            .trim_start()
            .starts_with("[x] ψ")
    );
    assert!(
        row_with(&lines, "ψ repo-shipped")
            .trim_start()
            .starts_with("[ ] ψ")
    );
    let KeyOutcome::Act(Intent::Sweep { picks, .. }) =
        handle_key(key(KeyCode::Enter), &mut ui, &view)
    else {
        panic!("enter asks again");
    };
    assert_eq!(
        picks
            .iter()
            .map(|pick| pick.folder.clone())
            .collect::<Vec<_>>(),
        vec![PathBuf::from("/w/repo-wip")]
    );
    assert_eq!(
        picks[0].choice,
        BranchChoice::NotProven {
            branch: BranchName::new("wip".to_owned())
        }
    );
}

#[test]
fn enter_waits_for_a_row_still_read_and_a_row_without_a_box_says_why() {
    let scene = Scene::new();
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_mode(crate::ThemeMode::Immersive);
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(Selection::Crypt(crypt()));
    let _ = handle_key(key(KeyCode::Char('R')), &mut ui, &view);
    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Handled
    );
    let text = screen(WIDTH, HEIGHT, &view, &ui).join(" ");
    assert!(text.contains("still reading the worktrees"), "{text}");

    // The main checkout's box is not there: `space` says so, in full.
    ui.select(Selection::Chamber(id(REPO)));
    assert_eq!(
        handle_key(key(KeyCode::Char(' ')), &mut ui, &view),
        KeyOutcome::Handled
    );
    let text = screen(WIDTH, HEIGHT, &view, &ui).join(" ");
    assert!(
        text.contains("the main checkout is never removed"),
        "{text}"
    );

    // Any key the sweep does not bind says what it binds, and nothing else changes.
    assert_eq!(
        handle_key(key(KeyCode::Char('d')), &mut ui, &view),
        KeyOutcome::Handled
    );
    let text = screen(WIDTH, HEIGHT, &view, &ui).join(" ");
    assert!(
        text.contains("space checks · enter deletes · esc leaves"),
        "{text}"
    );
    assert!(ui.sweep().is_some());
}

#[test]
fn the_confirmation_over_a_sweep_returns_to_it() {
    let (scene, mut ui) = surveyed();
    let view = scene.view();
    let KeyOutcome::Act(intent) = handle_key(key(KeyCode::Enter), &mut ui, &view) else {
        panic!("enter asks");
    };
    ui.arm_confirmation(Confirmation {
        on_confirm: intent,
        reason: ConfirmationReason::Sweep {
            project: "repo".to_owned(),
            picks: Vec::new(),
        },
        default: ConfirmationDefault::No,
    });
    assert!(matches!(ui.overlay(), Overlay::Confirm(_)));
    assert_eq!(
        handle_key(
            KeyEvent::new(KeyCode::Char('n'), KeyModifiers::NONE),
            &mut ui,
            &view
        ),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None);
    assert!(ui.sweep().is_some(), "No leaves the boxes as they were");
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert!(ui.sweep().is_none());
}

fn long_question(panes: usize) -> Confirmation {
    Confirmation {
        on_confirm: Intent::RemoveWorktree {
            folder: PathBuf::from("/w/repo-wip"),
            facts: None,
            answer: RemoveAnswer::Ask,
        },
        reason: ConfirmationReason::RemoveWorktree {
            worktree: "repo-wip".to_owned(),
            branch: None,
            open_panes: (panes, (0..panes).map(|n| format!("pane-{n:03}")).collect()),
            buried: 0,
        },
        default: ConfirmationDefault::No,
    }
}

#[test]
fn a_question_longer_than_its_body_scrolls_to_its_last_line_at_every_width() {
    let scene = Scene::new();
    let view = scene.view();
    for width in [40_u16, 92, 187] {
        let mut ui = UiState::new();
        ui.set_frame_size(width, HEIGHT);
        ui.arm_confirmation(long_question(400));
        let flat = |ui: &UiState| {
            screen(width, HEIGHT, &view, ui)
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert!(flat(&ui).contains("pane-000") && !flat(&ui).contains("pane-399"));
        let mut moved = 0;
        while handle_key(key(KeyCode::PageDown), &mut ui, &view) != KeyOutcome::Ignored {
            moved += 1;
            assert!(moved < 1000, "PageDown reaches the end");
        }
        assert!(moved > 0);
        let bottom = flat(&ui);
        assert!(bottom.contains("pane-399"), "{width} columns: {bottom}");
        if width >= WIDTH {
            assert!(
                bottom.contains("j/k scroll"),
                "the key line says it scrolls"
            );
        }
        assert_eq!(
            handle_key(key(KeyCode::Home), &mut ui, &view),
            KeyOutcome::Handled
        );
        assert!(flat(&ui).contains("pane-000"));
        // Answering works at any scroll position, and a closed overlay forgets its scroll.
        let _ = handle_key(key(KeyCode::End), &mut ui, &view);
        assert!(matches!(
            handle_key(
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                &mut ui,
                &view
            ),
            KeyOutcome::Act(_)
        ));
        assert_eq!(ui.overlay_scroll(), 0);
    }
}

#[test]
fn a_folded_project_is_drawn_open_for_the_sweep_only_and_is_folded_again_after() {
    let mut scene = Scene::new();
    scene.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![crypt()],
        collapsed: BTreeSet::from([crypt()]),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    });
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(WIDTH, HEIGHT);
    ui.select(Selection::Crypt(crypt()));
    assert!(
        !ui.list_rows(&view)
            .iter()
            .any(|row| matches!(row, crate::Row::ChamberRow { .. }))
    );
    let _ = handle_key(key(KeyCode::Char('R')), &mut ui, &view);
    assert_eq!(ui.open_crypt(), Some(&crypt()));
    assert_eq!(
        ui.list_rows(&view)
            .iter()
            .filter(|row| matches!(row, crate::Row::ChamberRow { .. }))
            .count(),
        3
    );
    ui.select(Selection::Chamber(id("/w/repo-wip")));
    ui.leave_sweep();
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt())));
    assert_eq!(ui.open_crypt(), None);
    assert!(
        !ui.list_rows(&view)
            .iter()
            .any(|row| matches!(row, crate::Row::ChamberRow { .. }))
    );
}
