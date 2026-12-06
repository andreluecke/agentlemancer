//! Arc 15 slice 5 acceptance: the observed sidebar — the two attention sections
//! above the projects, worktree rows with their git facts (the cells, `✎`, ahead/behind and lines
//! since `ADR-0035`), the info overlay's facts and ages,
//! the header keys, and the Finder's hidden-project rows.
//!
//! Every fixture is built by hand (`Derived`, `Crypt`, `Chamber`) and driven through the crate's
//! public seam: `rows`, `draw` on a `TestBackend`, `handle_key`, `handle_mouse`,
//! `info_lines` and `planned_fact_rows`. No clock is read: every age is measured to an explicit
//! `UiView::now`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    CryptKindTag, HarnessKind, HiddenCrypt, ListingProvenance, ListingState, Location, SessionId,
    Standing, StateReason, TickId, Timestamp, TrackingState, TrackingStateParts,
};
use agentlemancer_core::finder::Enrichment;
use agentlemancer_core::git_facts::{
    ChamberFacts, FolderPresence, GitAnswer, GitFailure, Inapplicable, MergeState, Oid,
    PushedRemote, RefName, RemoteName,
};
use agentlemancer_core::plan::Intent;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::frame_at;
use agentlemancer_ui::{
    CatalogEntry, CatalogView, CockpitFacts, CryptCounts, FinderPick, FinderRequest, Glyphs,
    HIDDEN_MARK, InfoSubject, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, ListingGap, MouseButton,
    MouseEvent, MouseEventKind, Notices, Overlay, RoleName, Row, Section, Selection, StateSince,
    UiState, UiView, draw, handle_key, handle_mouse, info_lines, planned_fact_rows,
    project_info_lines, rows,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

const REPO: &str = "/w/tombyard";
const FEAT: &str = "/w/tombyard-feat";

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

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "git to answer".to_owned(),
        found: found.to_owned(),
        at: at(0),
    }
}

fn oid(hex_digit: char) -> Oid {
    let text: String = std::iter::repeat_n(hex_digit, 40).collect();
    Oid::parse(&text).unwrap_or_else(|| panic!("{text} is a full object id"))
}

/// A worktree row nobody has looked at yet: every fact `NotAsked`, Card-proven.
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

/// A worktree row whose every badge fact is known and says nothing: pushed and in sync,
/// unmerged work, clean, no lines.
fn clean(path: &str) -> Chamber {
    let learned = at(1_000);
    Chamber {
        folder: GitAnswer::known(FolderPresence::Present, learned),
        location: GitAnswer::known(
            Location::Pushed(vec![PushedRemote {
                remote: RemoteName::new("origin".to_owned()),
                tip: oid('a'),
                ahead_behind: GitAnswer::known((0, 0), learned),
            }]),
            learned,
        ),
        facts: ChamberFacts {
            merge: GitAnswer::known(MergeState::Unmerged, learned),
            changed: GitAnswer::known(0, learned),
            untracked: GitAnswer::known(0, learned),
            conflicted: GitAnswer::known(0, learned),
            lines: GitAnswer::known((0, 0), learned),
            last_commit: GitAnswer::NotAsked,
        },
        ..chamber(path, false, &[])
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

fn derived(crypts: Vec<Crypt>, cards: Vec<Card>) -> Derived {
    Derived {
        tick: TickId::new(1),
        crypts,
        cards,
        hidden_crypts: Vec::new(),
    }
}

fn tracking_with_collapsed(collapsed: &[&CryptId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: collapsed.iter().map(|crypt| (*crypt).clone()).collect(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

/// One frame's inputs, owned so a `UiView` can borrow them.
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
    now: Option<ElapsedMillis>,
}

impl Scene {
    fn new(derived: Derived) -> Self {
        Self {
            derived,
            tracking: TrackingState::default(),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
            now: None,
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
            now: self.now,
            cockpit: &CockpitFacts::EMPTY,
        }
    }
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

/// Draws one frame and returns its lines, trailing blanks trimmed.
fn rendered(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let buffer = draw_buffer(width, height, view, ui);
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

fn line_index(lines: &[String], needle: &str) -> usize {
    lines
        .iter()
        .position(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no drawn line holds {needle:?}:\n{}", lines.join("\n")))
}

fn press(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn key(ch: char) -> KeyEvent {
    press(KeyCode::Char(ch))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn chamber_id(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

fn crypt_id(path: &str) -> CryptId {
    CryptId::new(PathBuf::from(path))
}

// ---------------------------------------------------------------------------------------------
// Slice 5: rows and navigation
// ---------------------------------------------------------------------------------------------

/// The estate the row tests share: one repository with its main checkout and one linked
/// worktree, and a second repository with a worktree row no Session lives in.
fn estate_cards() -> Vec<Card> {
    // `derived.cards` order is the tree order the sections fall back on.
    vec![
        card("wait-a", CardState::Waiting, "fix the parser", FEAT),
        card("done-e", CardState::Done, "review notes", FEAT),
        card("done-b", CardState::Done, "write the docs", FEAT),
        card("busy-1", CardState::Busy, "build the lanes", REPO),
        card("dead-c", CardState::Dead, "an old run", FEAT),
        card("wait-d", CardState::Waiting, "answer the review", FEAT),
    ]
}

fn estate() -> Derived {
    derived(
        vec![
            repository(
                REPO,
                "tombyard",
                vec![
                    chamber(REPO, true, &["busy-1"]),
                    chamber(
                        FEAT,
                        false,
                        &["wait-a", "done-e", "done-b", "dead-c", "wait-d"],
                    ),
                ],
            ),
            repository("/w/topo", "topo", vec![chamber("/w/topo", true, &[])]),
        ],
        estate_cards(),
    )
}

/// Two observations: at t=1000 `wait-a` is still Busy; at t=2000 it is Waiting. `wait-d` has
/// been Waiting since t=1000, so it is the older change; `done-e` and `done-b` tie at t=1000.
fn observed_since() -> StateSince {
    let mut since = StateSince::default();
    let mut first = estate_cards();
    first[0].state = CardState::Busy;
    since.observe(&first, at(1_000));
    since.observe(&estate_cards(), at(2_000));
    since
}

#[test]
fn sections_come_first_oldest_change_first_then_each_project_its_worktrees_and_their_cards() {
    // REWRITTEN (Arc 17, R5, R6, R7): a divider follows the sections and a project header
    // carries its attention counts instead of `(N)`. EDITED (Arc 18 slice 3, `ADR-0037` C1): a
    // sectioned Card is no longer listed only in its section — every Card has its agent row
    // under its worktree, in the worktree's own order.
    let mut scene = Scene::new(estate());
    scene.since = observed_since();
    let attention = |session: &str, section| Row::AttentionCard {
        card: id(session),
        section,
    };
    let tree = |session: &str| Row::Card { card: id(session) };

    assert_eq!(
        rows(&scene.view(), agentlemancer_ui::ListChoices::default()),
        vec![
            Row::SectionHeader {
                section: Section::NeedsYou,
                count: 4,
            },
            // Waiting before Done; inside Waiting the older change (t=1000) first.
            attention("wait-d", Section::NeedsYou),
            attention("wait-a", Section::NeedsYou),
            // A tie (both first seen Done at t=1000) keeps the tree order.
            attention("done-e", Section::NeedsYou),
            attention("done-b", Section::NeedsYou),
            Row::SectionHeader {
                section: Section::Working,
                count: 1,
            },
            attention("busy-1", Section::Working),
            Row::Divider,
            Row::CryptHeader {
                group: crypt_id(REPO),
                title: "tombyard".to_owned(),
                collapsed: false,
                hidden: false,
                listing: Some(ListingGap::NotAsked),
                counts: CryptCounts {
                    waiting: 2,
                    done: 2,
                    busy: 1,
                },
            },
            Row::ChamberRow {
                group: crypt_id(REPO),
                chamber: chamber_id(REPO),
            },
            tree("busy-1"),
            Row::ChamberRow {
                group: crypt_id(REPO),
                chamber: chamber_id(FEAT),
            },
            // Every Card is under its worktree in `Chamber::cards` order, its state aside.
            tree("wait-a"),
            tree("done-e"),
            tree("done-b"),
            tree("dead-c"),
            tree("wait-d"),
            Row::CryptHeader {
                group: crypt_id("/w/topo"),
                title: "topo".to_owned(),
                collapsed: false,
                hidden: false,
                listing: Some(ListingGap::NotAsked),
                counts: CryptCounts::default(),
            },
            // A worktree no Session lives in is still a row.
            Row::ChamberRow {
                group: crypt_id("/w/topo"),
                chamber: chamber_id("/w/topo"),
            },
        ]
    );
}

#[test]
fn without_any_observation_a_section_keeps_the_tree_order() {
    // After a restart `StateSince` is empty: every Card ties, and the tree order stands.
    let scene = Scene::new(estate());
    let needs_you: Vec<CardId> = rows(&scene.view(), agentlemancer_ui::ListChoices::default())
        .into_iter()
        .filter_map(|row| match row {
            Row::AttentionCard {
                card,
                section: Section::NeedsYou,
            } => Some(card),
            _ => None,
        })
        .collect();
    assert_eq!(
        needs_you,
        vec![id("wait-a"), id("wait-d"), id("done-e"), id("done-b")]
    );
}

#[test]
fn j_and_k_step_over_section_headers() {
    let mut scene = Scene::new(estate());
    scene.since = observed_since();
    let view = scene.view();
    let mut ui = UiState::new();

    // With nothing selected, the first press lands on the first selectable row — past the
    // NEEDS YOU header.
    assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(id("wait-d"), Section::NeedsYou))
    );

    ui.select(Selection::Attention(id("done-b"), Section::NeedsYou));
    assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(id("busy-1"), Section::Working)),
        "j skips the WORKING header"
    );
    assert_eq!(handle_key(key('k'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(id("done-b"), Section::NeedsYou)),
        "k skips it on the way back"
    );

    ui.select(Selection::Attention(id("wait-d"), Section::NeedsYou));
    assert_eq!(
        handle_key(key('k'), &mut ui, &view),
        KeyOutcome::Ignored,
        "above the first section's first Card there is only its header: an edge"
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(id("wait-d"), Section::NeedsYou))
    );

    // From the last section row, j reaches the project header, then its worktree row.
    ui.select(Selection::Attention(id("busy-1"), Section::Working));
    let _ = handle_key(key('j'), &mut ui, &view);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt_id(REPO))));
    let _ = handle_key(key('j'), &mut ui, &view);
    assert_eq!(ui.selection(), Some(&Selection::Chamber(chamber_id(REPO))));
}

#[test]
fn a_card_selected_in_a_section_stays_selected_there_after_a_re_derive() {
    // REWRITTEN (Arc 17, R6): the drawn half checks the tint follows the shifted section
    // row, not the row that shifted it. EDITED (Arc 18 slice 3, `ADR-0037` C1): the Card also has
    // its agent row now, which names the Card but is not the selection.
    let mut ui = UiState::new();
    ui.select(Selection::Attention(id("wait-a"), Section::NeedsYou));

    // The next tick: a new Card arrives in the same worktree, so the rows shift under the
    // selection.
    let mut next = estate();
    next.cards
        .insert(0, card("new-1", CardState::Waiting, "a newcomer", FEAT));
    next.crypts[0].chambers[1].cards.insert(0, id("new-1"));
    next.crypts[0].cards.insert(0, id("new-1"));
    let scene = Scene::new(next);
    let view = scene.view();

    let all = rows(&view, agentlemancer_ui::ListChoices::default());
    let selected: Vec<&Row> = all
        .iter()
        .filter(|row| {
            ui.selection()
                .is_some_and(|selection| row.is_selected_by(selection))
        })
        .collect();
    assert_eq!(
        selected,
        vec![&Row::AttentionCard {
            card: id("wait-a"),
            section: Section::NeedsYou
        }],
        "the section row is the selected one, not the Card's agent row"
    );

    // Drawn: the selection tint sits on the section row's line, which the newcomer pushed down,
    // not on the newcomer's line now where the Card was drawn last tick.
    let buffer = draw_buffer(40, 40, &view, &ui);
    let lines = rendered(40, 40, &view, &ui);
    let section_y = line_index(&lines, "fix the parser");
    let newcomer_y = line_index(&lines, "a newcomer");
    assert!(newcomer_y < section_y, "{}", lines.join("\n"));
    let drawn: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("fix the parser"))
        .map(|(y, _)| y)
        .collect();
    assert_eq!(
        drawn.len(),
        2,
        "the Card is drawn in its section and under its worktree:\n{}",
        lines.join("\n")
    );
    let tint = ui.design().theme().color(RoleName::SurfaceSelection);
    let bg = |y: usize| {
        let y = u16::try_from(y).unwrap_or(u16::MAX);
        buffer.cell((5, y)).map(|cell| cell.bg)
    };
    assert_eq!(bg(section_y), Some(tint), "{}", lines.join("\n"));
    assert_ne!(bg(newcomer_y), Some(tint), "{}", lines.join("\n"));
    assert_ne!(
        bg(drawn[1]),
        Some(tint),
        "the agent row is not the selected row"
    );
}

// ---------------------------------------------------------------------------------------------
// Mouse and viewport
// ---------------------------------------------------------------------------------------------

#[test]
fn a_click_on_a_worktree_row_selects_it() {
    let scene = Scene::new(derived(
        vec![repository(
            REPO,
            "tombyard",
            vec![chamber(REPO, true, &["idle-1"]), chamber(FEAT, false, &[])],
        )],
        vec![card("idle-1", CardState::Idle, "resting", REPO)],
    ));
    let view = scene.view();
    let mut ui = UiState::new();
    let lines = rendered(40, 20, &view, &ui);
    let y = u16::try_from(line_index(&lines, "tombyard-feat")).unwrap_or(u16::MAX);

    let outcome = handle_mouse(left_click(6, y), &mut ui, &view, 40, 20);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Chamber(chamber_id(FEAT))));
}

#[test]
fn planned_fact_rows_are_the_worktree_rows_on_screen_or_the_info_overlays_row_alone() {
    let folded = "/w/bbb";
    let tall = "/w/aaa";
    let worktrees: Vec<String> = (1..=12).map(|n| format!("/w/wt-{n:02}")).collect();
    let mut scene = Scene::new(derived(
        vec![
            repository(
                folded,
                "bbb",
                vec![
                    chamber(folded, true, &[]),
                    chamber("/w/bbb-side", false, &[]),
                ],
            ),
            repository(
                tall,
                "aaa",
                worktrees
                    .iter()
                    .map(|path| chamber(path, false, &[]))
                    .collect(),
            ),
        ],
        Vec::new(),
    ));
    scene.tracking = tracking_with_collapsed(&[&crypt_id(folded)]);
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Chamber(chamber_id("/w/wt-03")));

    let lines = rendered(40, 8, &view, &ui);
    let on_screen: Vec<ChamberId> = worktrees
        .iter()
        .filter(|path| {
            let label = path.trim_start_matches("/w/");
            lines.iter().any(|line| line.contains(label))
        })
        .map(|path| chamber_id(path))
        .collect();
    assert!(
        on_screen.len() >= 3 && on_screen.len() < worktrees.len(),
        "the fixture must scroll rows off a short terminal:\n{}",
        lines.join("\n")
    );

    assert_eq!(
        planned_fact_rows(&ui, &frame_at(&view, &ui, 40, 8)),
        on_screen,
        "exactly the worktree rows on screen, top to bottom — none of the collapsed project's"
    );

    // The info overlay replaces the list: its worktree is the one row on screen (slice-5 review
    // F-8 — the list's rows are not drawn behind it, so they are not planned).
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    let lines = rendered(40, 8, &view, &ui);
    assert!(
        !lines.iter().any(|line| line.contains("wt-01")),
        "the overlay owns the surface:\n{}",
        lines.join("\n")
    );
    assert_eq!(
        planned_fact_rows(&ui, &frame_at(&view, &ui, 40, 8)),
        vec![chamber_id("/w/wt-03")],
        "the info overlay's worktree alone"
    );
}

#[test]
fn a_finder_only_frame_plans_no_sidebar_fact_rows() {
    // Slice-5 review F-8: while the Finder owns the surface no worktree badge is drawn, so the
    // fact lane is planned nothing (ADR-0032: "only rows on screen").
    let mut scene = Scene::new(estate());
    scene.since = observed_since();
    let view = scene.view();
    let mut ui = UiState::new();
    assert!(
        !planned_fact_rows(&ui, &frame_at(&view, &ui, 40, 40)).is_empty(),
        "control: the bare list plans its worktree rows"
    );

    assert_eq!(handle_key(key('f'), &mut ui, &view), KeyOutcome::Handled);
    assert!(matches!(ui.overlay(), Overlay::Finder { .. }));
    let lines = rendered(40, 40, &view, &ui);
    for label in ["⌂ main", "tombyard-feat", "topo"] {
        assert!(
            !lines.iter().any(|line| line.contains(label)),
            "no worktree row is drawn under the Finder ({label}):\n{}",
            lines.join("\n")
        );
    }
    assert_eq!(
        planned_fact_rows(&ui, &frame_at(&view, &ui, 40, 40)),
        Vec::<ChamberId>::new()
    );

    // A project's info overlay shows no worktree badge either.
    let _ = handle_key(press(KeyCode::Esc), &mut ui, &view);
    ui.select(Selection::Crypt(crypt_id(REPO)));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        planned_fact_rows(&ui, &frame_at(&view, &ui, 40, 40)),
        Vec::<ChamberId>::new()
    );
}

// ---------------------------------------------------------------------------------------------
// The worktree row's git facts (REWRITTEN for `ADR-0035`, Arc 17, R3: the
// where-badge is replaced by the cells, `✎`, and M's `↑a ↓b` and `+x −y` columns)
// ---------------------------------------------------------------------------------------------

/// One drawn worktree row's columns as text, read back off the frame.
#[derive(Debug)]
struct DrawnRow {
    /// The name column, from `⌂`/`ψ` on, its blanks trimmed.
    name: String,
    /// The cells: 3 in S, 5 in M.
    cells: String,
    /// `✎`'s one cell.
    dirty: String,
    /// M only: `↑a ↓b`, its blanks trimmed.
    track: Option<String>,
    /// M only: `+x −y`, its blanks trimmed.
    lines: Option<String>,
}

/// `row`, the only worktree of `tombyard`, drawn at `width` (S below 80, M from 80).
fn drawn_row(row: Chamber, width: u16) -> DrawnRow {
    let short = row.short.clone();
    let scene = Scene::new(derived(
        vec![repository(REPO, "tombyard", vec![row])],
        Vec::new(),
    ));
    let buffer = draw_buffer(width, 8, &scene.view(), &UiState::new());
    let text = |x: u16, y: u16, len: u16| -> String {
        (x..x + len)
            .map(|column| buffer.cell((column, y)).map_or(" ", Cell::symbol))
            .collect()
    };
    let Some(y) = (0..8).find(|y| text(5, *y, 40).starts_with(&short)) else {
        panic!("no row for {short:?}");
    };
    // Arc 18: every block is measured from the right edge — the glyphs (5), `✎` (3),
    // the cells (3 packed in S, 5 spaced in M), and M's `+x −y` (16) and `↑a ↓b` (10) to their
    // left; the name takes what is left.
    let spaced = width >= 80;
    let cell_len = if spaced { 5 } else { 3 };
    let dirty = width - 8 + 1;
    let cells = width - 8 - cell_len;
    let (lines, track) = (cells.saturating_sub(16), cells.saturating_sub(26));
    let name = if spaced { track } else { cells } - 3;
    DrawnRow {
        name: text(3, y, name).trim_end().to_owned(),
        cells: text(cells, y, cell_len),
        dirty: text(dirty, y, 1),
        track: spaced.then(|| text(track, y, 10).trim_end().to_owned()),
        lines: spaced.then(|| text(lines, y, 16).trim_end().to_owned()),
    }
}

#[test]
fn the_worktree_row_spells_each_git_answer_variant_apart() {
    // REWRITTEN from `where_badge_spells_each_git_answer_variant_apart`: the claim — each
    // `GitAnswer` variant spelled apart, `?` for Unknown, `…` for not looked at yet, nothing for
    // not applicable, never a value it does not hold — now reads the drawn `✎` and lines columns.
    // The merge-against-base fact is no longer on the row (`ADR-0035`: the merge cell is the
    // PR's), so its tokens went with the badge; `i` keeps it.
    let quiet = drawn_row(clean(FEAT), 92);
    assert_eq!(quiet.dirty, " ", "known and clean says nothing: {quiet:?}");
    assert_eq!(quiet.track.as_deref(), Some(""), "in sync says nothing");
    assert_eq!(quiet.lines.as_deref(), Some(""), "no lines say nothing");

    let mut unknown = clean(FEAT);
    unknown.facts.changed = GitAnswer::Unknown(failure("timed out"));
    unknown.facts.lines = GitAnswer::Unknown(failure("timed out"));
    let drawn = drawn_row(unknown, 92);
    assert_eq!(drawn.dirty, "?", "Unknown is `?`, never a clean blank (R3)");
    assert_eq!(drawn.lines.as_deref(), Some("?"));

    let mut not_asked = clean(FEAT);
    not_asked.facts.untracked = GitAnswer::NotAsked;
    not_asked.facts.lines = GitAnswer::NotAsked;
    let drawn = drawn_row(not_asked, 92);
    assert_eq!(drawn.dirty, "…", "NotAsked is `…`");
    assert_eq!(drawn.lines.as_deref(), Some("…"));

    let mut base = clean(FEAT);
    base.facts.merge = GitAnswer::NotApplicable(Inapplicable::IsTheBase);
    base.facts.lines = GitAnswer::NotApplicable(Inapplicable::IsTheBase);
    let drawn = drawn_row(base, 92);
    assert_eq!(
        drawn.lines.as_deref(),
        Some(""),
        "NotApplicable is nothing at all"
    );
    assert_eq!(
        drawn.cells, "     ",
        "the base's own row draws no cells (R2)"
    );

    let all_unknown = Chamber {
        location: GitAnswer::Unknown(failure("no refs")),
        facts: ChamberFacts {
            merge: GitAnswer::Unknown(failure("a")),
            changed: GitAnswer::Unknown(failure("b")),
            untracked: GitAnswer::Unknown(failure("c")),
            conflicted: GitAnswer::Unknown(failure("d")),
            lines: GitAnswer::Unknown(failure("e")),
            last_commit: GitAnswer::Unknown(failure("f")),
        },
        ..clean(FEAT)
    };
    let drawn = drawn_row(all_unknown, 92);
    assert_eq!(
        (
            drawn.cells.as_str(),
            drawn.dirty.as_str(),
            drawn.lines.as_deref()
        ),
        ("□ □ □", "?", Some("?")),
        "an Unknown location is no data: empty cells, never pushed (R3)"
    );

    let drawn = drawn_row(chamber(FEAT, false, &[]), 92);
    assert_eq!(
        (
            drawn.cells.as_str(),
            drawn.dirty.as_str(),
            drawn.lines.as_deref()
        ),
        ("□ □ □", "…", Some("…")),
        "never looked at: {drawn:?}"
    );

    let plain = Chamber {
        listing: ListingProvenance::PlainFolder,
        location: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        upstream: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        facts: ChamberFacts::inapplicable(Inapplicable::PlainFolder),
        ..clean("/w/notes")
    };
    let drawn = drawn_row(plain, 92);
    assert_eq!(
        (
            drawn.cells.as_str(),
            drawn.dirty.as_str(),
            drawn.lines.as_deref()
        ),
        ("     ", " ", Some("")),
        "a plain folder has no git facts to spell"
    );
}

#[test]
fn the_worktree_row_spells_location_dirt_ahead_behind_and_lines() {
    // REWRITTEN from `where_badge_spells_location_merge_dirt_and_lines`: the location is the
    // development cell (local empty, pushed half), dirt is `✎`, ahead/behind and lines are M's
    // columns and S has neither; `bare` and `gone` stay words beside the name. The
    // merge-against-base tokens (`merged`, `1/2`, `empty`) are removed by the ruling (ADR-0035:
    // "Merged" from the local base was rejected; the merge cell is the PR's).
    let learned = at(1_000);
    let pushed = |ahead, behind| {
        GitAnswer::known(
            Location::Pushed(vec![PushedRemote {
                remote: RemoteName::new("origin".to_owned()),
                tip: oid('b'),
                ahead_behind: GitAnswer::known((ahead, behind), learned),
            }]),
            learned,
        )
    };
    let with = |width: u16, edit: &dyn Fn(&mut Chamber)| {
        let mut chamber = clean(FEAT);
        edit(&mut chamber);
        drawn_row(chamber, width)
    };
    let local = || GitAnswer::known(Location::LocalOnly { tracks: None }, learned);

    assert_eq!(with(40, &|c| c.location = local()).cells, "□□□");
    assert_eq!(with(40, &|c| c.location = pushed(0, 0)).cells, "⬓□□");
    let drawn = with(92, &|c| c.location = pushed(3, 4));
    assert_eq!(
        (drawn.cells.as_str(), drawn.track.as_deref()),
        ("⬓ □ □", Some("↑3 ↓4"))
    );
    assert_eq!(
        with(92, &|c| c.location = pushed(2, 0)).track.as_deref(),
        Some("↑2")
    );
    assert_eq!(
        with(92, &|c| c.location = pushed(0, 5)).track.as_deref(),
        Some("↓5")
    );
    assert_eq!(
        with(92, &|c| c.location = pushed(0, 0)).track.as_deref(),
        Some(""),
        "in sync says nothing"
    );
    for width in [40, 92] {
        assert_eq!(
            with(width, &|c| c.facts.changed = GitAnswer::known(2, learned)).dirty,
            "✎"
        );
        assert_eq!(
            with(width, &|c| c.facts.untracked = GitAnswer::known(1, learned)).dirty,
            "✎"
        );
        let bare = with(width, &|c| {
            c.tree = agentlemancer_core::domain::TreeKind::Bare;
            c.facts = ChamberFacts::inapplicable(Inapplicable::BareRepository);
        });
        assert!(bare.name.ends_with(" bare"), "{bare:?}");
        assert_eq!(bare.cells.trim(), "", "a bare hub has no branch: no cells");
        let gone = with(width, &|c| {
            c.location = local();
            c.folder = GitAnswer::known(FolderPresence::Gone, learned);
        });
        assert!(gone.name.ends_with(" gone"), "{gone:?}");
    }

    let mut lines = clean(FEAT);
    lines.location = local();
    lines.facts.changed = GitAnswer::known(2, learned);
    lines.facts.lines = GitAnswer::known((412, 37), learned);
    let wide = drawn_row(lines.clone(), 92);
    assert_eq!(
        (wide.dirty.as_str(), wide.lines.as_deref()),
        ("✎", Some("+412 \u{2212}37")),
        "lines in M"
    );
    let narrow = drawn_row(lines, 40);
    assert_eq!(narrow.dirty, "✎");
    assert!(narrow.lines.is_none(), "and none in S");
}

/// A worktree row with every count as long as it gets.
fn long_counts(path: &str) -> Chamber {
    let learned = at(1_000);
    let mut chamber = clean(path);
    chamber.location = GitAnswer::known(
        Location::Pushed(vec![PushedRemote {
            remote: RemoteName::new("origin".to_owned()),
            tip: oid('c'),
            ahead_behind: GitAnswer::known((999, 999), learned),
        }]),
        learned,
    );
    chamber.facts.merge = GitAnswer::known(
        MergeState::PartlyLanded {
            landed: 1234,
            of: 5678,
        },
        learned,
    );
    chamber.facts.changed = GitAnswer::known(7, learned);
    chamber.facts.lines = GitAnswer::known((123_456, 654_321), learned);
    chamber
}

#[test]
fn a_worktree_rows_fact_columns_never_outgrow_their_widths() {
    // REWRITTEN from `where_badge_never_takes_more_than_sixteen_cells`: the claim — the facts
    // take a bounded width whatever their values — now holds per column: the longest counts fit
    // `↑a ↓b`'s 10 cells and `+x −y`'s 16, each keeping its last cell blank, and the cells and
    // `✎` keep 3 (S) or 5 (M) and 1, hidden or not. `+123456 −654321` is 15 cells, the whole
    // column, so it draws exact (R25: a token is compacted only when it does not fit).
    for hidden in [false, true] {
        let mut chamber = long_counts(FEAT);
        chamber.hidden = hidden;
        let wide = drawn_row(chamber.clone(), 92);
        assert_eq!(wide.track.as_deref(), Some("↑999 ↓999"), "hidden {hidden}");
        assert_eq!(
            wide.lines.as_deref(),
            Some("+123456 \u{2212}654321"),
            "hidden {hidden}"
        );
        assert_eq!(wide.cells.chars().count(), 5);
        assert_eq!(wide.dirty, "✎");
        let narrow = drawn_row(chamber, 40);
        assert_eq!(narrow.cells.chars().count(), 3);
        assert_eq!(narrow.dirty, "✎");
    }
}

#[test]
fn a_hidden_row_keeps_its_mark_beside_long_counts_at_30_and_40_columns() {
    // step0-r3 F-6: `hidden` is reserved before any fact, at both supported widths, on the
    // worktree row and on a hidden project's header.
    let mut row = long_counts("/w/arc15-worktrees");
    row.hidden = true;
    let mut project = repository(REPO, "tombyard", vec![chamber(REPO, true, &[]), row]);
    project.hidden = true;
    let scene = Scene::new(derived(vec![project], Vec::new()));
    let view = scene.view();
    let ui = UiState::new();

    for width in [30, 40] {
        let lines = rendered(width, 10, &view, &ui);
        let header = line_index(&lines, "tombyard");
        assert!(
            lines[header].contains(HIDDEN_MARK),
            "width {width}: the header says hidden:\n{}",
            lines.join("\n")
        );
        let worktree = line_index(&lines, "arc15");
        assert!(
            lines[worktree].contains(HIDDEN_MARK),
            "width {width}: the worktree row says hidden:\n{}",
            lines.join("\n")
        );
        let main = line_index(&lines, "main");
        assert!(
            !lines[main].contains(HIDDEN_MARK),
            "width {width}: an ordinary row in the same project does not:\n{}",
            lines.join("\n")
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Info overlay
// ---------------------------------------------------------------------------------------------

#[test]
fn i_opens_the_info_overlay_on_a_worktree_row_and_on_a_card_and_esc_closes_it() {
    // REWRITTEN (Arc 17, R6): only a quiet Card had a row under its worktree then, so
    // the tree-row case selects the Dead `dead-c` (a Done Card was listed only in Needs you) —
    // since Arc 18 (`ADR-0037` C1) every Card has its agent row under its worktree; `dead-c` is
    // still the one selected.
    let mut scene = Scene::new(estate());
    scene.since = observed_since();
    let view = scene.view();
    let mut ui = UiState::new();

    ui.select(Selection::Chamber(chamber_id(REPO)));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Chamber(chamber_id(REPO)),
            scroll: 0,
            back: None
        }
    );
    assert_eq!(
        handle_key(press(KeyCode::Esc), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None);

    ui.select(Selection::Card(id("dead-c")));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Chamber(chamber_id(FEAT)),
            scroll: 0,
            back: None
        },
        "a Card opens the worktree that lists it"
    );
    let _ = handle_key(press(KeyCode::Esc), &mut ui, &view);

    ui.select(Selection::Attention(id("busy-1"), Section::Working));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Chamber(chamber_id(REPO)),
            scroll: 0,
            back: None
        },
        "so does the same Card in a section"
    );
}

fn info_scene(chamber: Chamber, now: u64) -> Scene {
    let mut scene = Scene::new(derived(
        vec![repository(REPO, "tombyard", vec![chamber])],
        Vec::new(),
    ));
    scene.now = Some(at(now));
    scene
}

fn info_line(lines: &[String], label: &str) -> String {
    let prefix = format!("{label}: ");
    lines
        .iter()
        .find(|line| line.starts_with(&prefix))
        .cloned()
        .unwrap_or_else(|| panic!("no {label:?} line in:\n{}", lines.join("\n")))
}

/// The listing facts a fresh or stale listing names, learned at t=9000 from a listing sampled
/// at t=4000 — so an age from the sample (6s at t=10000) and an age from `learned` (1s) differ.
fn listed(listing: ListingProvenance) -> Chamber {
    let learned = at(9_000);
    Chamber {
        head: GitAnswer::known(Some(oid('d')), learned),
        locked: GitAnswer::known(true, learned),
        prunable: GitAnswer::known(false, learned),
        listing,
        ..chamber(FEAT, false, &[])
    }
}

#[test]
fn info_shows_head_locked_and_prunable_under_a_fresh_and_a_stale_listing() {
    // step0-r3 F-5, r6 F-4: the listing facts are aged from the listing's own sample.
    let fresh = info_scene(
        listed(ListingProvenance::Fresh { sampled: at(4_000) }),
        10_000,
    );
    let stale = info_scene(
        listed(ListingProvenance::Stale {
            last_sampled: at(4_000),
            failed: failure("fatal: unable to read worktrees"),
        }),
        10_000,
    );
    let head = format!("HEAD: {} · 6s ago", "d".repeat(12));

    for (name, scene) in [("fresh", &fresh), ("stale", &stale)] {
        let lines = info_lines(&scene.view(), Glyphs::default(), &chamber_id(FEAT));
        assert_eq!(info_line(&lines, "HEAD"), head, "{name}");
        assert_eq!(
            info_line(&lines, "locked"),
            "locked: yes · 6s ago",
            "{name}"
        );
        assert_eq!(
            info_line(&lines, "prunable"),
            "prunable: no · 6s ago",
            "{name}"
        );
    }

    let fresh_lines = info_lines(&fresh.view(), Glyphs::default(), &chamber_id(FEAT));
    assert_eq!(
        info_line(&fresh_lines, "listing"),
        "listing: fresh · listed 6s ago"
    );
    let stale_lines = info_lines(&stale.view(), Glyphs::default(), &chamber_id(FEAT));
    assert_eq!(
        info_line(&stale_lines, "listing"),
        "listing: stale · last listed 6s ago · refresh Unknown — fatal: unable to read worktrees"
    );
}

#[test]
fn info_states_why_a_fact_does_not_apply() {
    // step0-r6 F-3.
    let main = Chamber {
        created: GitAnswer::NotApplicable(Inapplicable::MainCheckout),
        ..chamber(REPO, true, &[])
    };
    let bare = Chamber {
        tree: agentlemancer_core::domain::TreeKind::Bare,
        facts: ChamberFacts::inapplicable(Inapplicable::BareRepository),
        ..chamber("/w/hub.git", false, &[])
    };
    let the_base = Chamber {
        facts: ChamberFacts {
            merge: GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            lines: GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            ..ChamberFacts::not_asked()
        },
        ..chamber("/w/tombyard-base", false, &[])
    };
    let mut scene = Scene::new(derived(
        vec![repository(REPO, "tombyard", vec![main, bare, the_base])],
        Vec::new(),
    ));
    let plain_folder = Chamber {
        listing: ListingProvenance::PlainFolder,
        location: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        upstream: GitAnswer::NotApplicable(Inapplicable::PlainFolder),
        facts: ChamberFacts::inapplicable(Inapplicable::PlainFolder),
        ..chamber("/w/notes", true, &[])
    };
    scene.derived.crypts.push(Crypt {
        id: crypt_id("/w/notes"),
        title: "notes".to_owned(),
        kind: CryptKind::Folder,
        hidden: false,
        chambers: vec![plain_folder],
        cards: Vec::new(),
    });
    let view = scene.view();

    let main_lines = info_lines(&view, Glyphs::default(), &chamber_id(REPO));
    assert_eq!(
        info_line(&main_lines, "created"),
        "created: main checkout: no creation time"
    );

    let bare_lines = info_lines(&view, Glyphs::default(), &chamber_id("/w/hub.git"));
    for label in ["changed", "lines"] {
        assert_eq!(
            info_line(&bare_lines, label),
            format!("{label}: bare repository: no working tree")
        );
    }

    let plain_lines = info_lines(&view, Glyphs::default(), &chamber_id("/w/notes"));
    for label in [
        "merged",
        "changed",
        "untracked",
        "conflicted",
        "lines",
        "location",
    ] {
        assert_eq!(
            info_line(&plain_lines, label),
            format!("{label}: no git facts: plain folder")
        );
    }

    let the_base_lines = info_lines(&view, Glyphs::default(), &chamber_id("/w/tombyard-base"));
    assert_eq!(
        info_line(&the_base_lines, "merged"),
        "merged: this is the base"
    );
    assert_eq!(
        info_line(&the_base_lines, "lines"),
        "lines: this is the base"
    );
}

#[test]
fn info_says_not_looked_at_yet_and_unknown_with_its_reason() {
    let row = Chamber {
        facts: ChamberFacts {
            changed: GitAnswer::Unknown(failure("a clean filter is configured")),
            ..ChamberFacts::not_asked()
        },
        ..chamber(FEAT, false, &[])
    };
    let scene = info_scene(row, 10_000);
    let lines = info_lines(&scene.view(), Glyphs::default(), &chamber_id(FEAT));
    assert_eq!(
        info_line(&lines, "untracked"),
        "untracked: not looked at yet"
    );
    assert_eq!(info_line(&lines, "folder"), "folder: not looked at yet");
    assert_eq!(
        info_line(&lines, "changed"),
        "changed: Unknown — a clean filter is configured"
    );
}

#[test]
fn a_card_proven_rows_listing_facts_read_unknown_never_false_or_none() {
    // step0-r7 F-1: no listing names the row, so HEAD, locked and prunable are not facts it has.
    let missing = || failure("not in the last successful listing");
    let row = Chamber {
        head: GitAnswer::Unknown(missing()),
        locked: GitAnswer::Unknown(missing()),
        prunable: GitAnswer::Unknown(missing()),
        listing: ListingProvenance::Resolved,
        ..chamber(FEAT, false, &[])
    };
    let scene = info_scene(row, 10_000);
    let lines = info_lines(&scene.view(), Glyphs::default(), &chamber_id(FEAT));
    for label in ["HEAD", "locked", "prunable"] {
        assert_eq!(
            info_line(&lines, label),
            format!("{label}: Unknown — not in the last successful listing")
        );
    }
    assert!(info_line(&lines, "listing").starts_with("listing: Card-proven"));
}

#[test]
fn a_stale_listing_keeps_its_sample_age_while_folder_presence_carries_its_own() {
    // step0-r6 F-3/F-4, r7 F-2: frame one lists at t=1000 and reads the folder Present at
    // t=1000; frame two's listing refresh fails (the t=1000 listing stands, stale) and a later
    // metadata read at t=9000 finds the folder gone. At t=10000 the listing facts are 9s old and
    // the folder's answer 1s old.
    let sampled = at(1_000);
    let listed_at = |listing| Chamber {
        head: GitAnswer::known(Some(oid('e')), sampled),
        locked: GitAnswer::known(false, sampled),
        prunable: GitAnswer::known(false, sampled),
        listing,
        ..chamber(FEAT, false, &[])
    };

    let first = info_scene(
        Chamber {
            folder: GitAnswer::known(FolderPresence::Present, sampled),
            ..listed_at(ListingProvenance::Fresh { sampled })
        },
        1_000,
    );
    let first_lines = info_lines(&first.view(), Glyphs::default(), &chamber_id(FEAT));
    assert_eq!(info_line(&first_lines, "locked"), "locked: no · 0s ago");
    assert_eq!(
        info_line(&first_lines, "folder"),
        "folder: present · 0s ago"
    );

    let second = info_scene(
        Chamber {
            folder: GitAnswer::known(FolderPresence::Gone, at(9_000)),
            ..listed_at(ListingProvenance::Stale {
                last_sampled: sampled,
                failed: failure("git worktree list timed out"),
            })
        },
        10_000,
    );
    let lines = info_lines(&second.view(), Glyphs::default(), &chamber_id(FEAT));
    assert_eq!(
        info_line(&lines, "HEAD"),
        format!("HEAD: {} · 9s ago", "e".repeat(12))
    );
    assert_eq!(info_line(&lines, "locked"), "locked: no · 9s ago");
    assert_eq!(info_line(&lines, "prunable"), "prunable: no · 9s ago");
    assert_eq!(info_line(&lines, "folder"), "folder: gone · 1s ago");
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

#[test]
fn info_renders_foreign_strings_inert() {
    let path = "/w/evil\u{1b}[31mred";
    let row = Chamber {
        branch: Some(agentlemancer_core::git_facts::BranchName::new(
            "main\u{202e}txt.exe".to_owned(),
        )),
        facts: ChamberFacts {
            changed: GitAnswer::Unknown(failure("fatal: bad\u{7} object\r\nforged")),
            ..ChamberFacts::not_asked()
        },
        ..chamber(path, false, &[])
    };
    let mut project = repository(REPO, "tombyard\u{1b}]0;title\u{7}", vec![row]);
    project.chambers[0].title = "evil\u{1b}[31mred".to_owned();
    let scene = Scene::new(derived(vec![project], Vec::new()));
    let lines = info_lines(&scene.view(), Glyphs::default(), &chamber_id(path));

    for line in &lines {
        assert!(
            !line
                .chars()
                .any(|ch| ch.is_control() || is_bidi_control(ch)),
            "{line:?} carries a raw control or bidi character"
        );
    }
    assert!(info_line(&lines, "path").contains("<U+001B>"));
    assert!(info_line(&lines, "branch").contains("<U+202E>"));
    assert!(info_line(&lines, "changed").contains("<U+0007>"));
}

// ---------------------------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------------------------

#[test]
fn h_hides_a_project_from_its_header_and_does_nothing_anywhere_else() {
    let scene = Scene::new(estate());
    let view = scene.view();
    let mut ui = UiState::new();

    ui.select(Selection::Crypt(crypt_id("/w/topo")));
    assert_eq!(
        handle_key(key('h'), &mut ui, &view),
        KeyOutcome::Act(Intent::HideCrypt {
            crypt: crypt_id("/w/topo")
        })
    );

    for selection in [
        Selection::Chamber(chamber_id(FEAT)),
        Selection::Card(id("dead-c")),
        Selection::Attention(id("wait-a"), Section::NeedsYou),
    ] {
        ui.select(selection.clone());
        assert_eq!(
            handle_key(key('h'), &mut ui, &view),
            KeyOutcome::Ignored,
            "{selection:?}"
        );
    }
}

#[test]
fn a_never_listed_project_says_unknown_on_its_header_and_i_on_the_header_says_why() {
    // Slice-5 review F-3, ADR-0031: "When the list has never succeeded, the project header says
    // so (Unknown, never 'no worktrees')". No Card and no worktree row: the header is the only
    // place to say it, and `i` on it is the only place to read why.
    let project = |listing: ListingState, hidden: bool| {
        let mut crypt = repository(REPO, "tombyard", Vec::new());
        crypt.kind = CryptKind::Repository {
            base: GitAnswer::NotAsked,
            listing,
        };
        crypt.hidden = hidden;
        let mut scene = Scene::new(derived(vec![crypt], Vec::new()));
        scene.now = Some(at(10_000));
        scene
    };
    let never = || ListingState::Never {
        failed: failure("worktree-list timeout\u{1b}[2J"),
    };
    let fresh = || ListingState::Fresh { sampled: at(4_000) };

    for width in [30, 40] {
        for hidden in [false, true] {
            let header_of = |scene: &Scene| {
                let lines = rendered(width, 12, &scene.view(), &UiState::new());
                lines[line_index(&lines, "tombyard")].clone()
            };
            let unknown = header_of(&project(never(), hidden));
            let not_asked = header_of(&project(ListingState::NotAsked, hidden));
            let listed = header_of(&project(fresh(), hidden));
            let context = format!("width {width}, hidden {hidden}");
            assert!(unknown.contains("❯ ?"), "{context}: {unknown:?}");
            assert!(not_asked.contains("❯ …"), "{context}: {not_asked:?}");
            assert!(
                !listed.contains('?') && !listed.contains('…'),
                "{context}: a successful listing reads ordinary: {listed:?}"
            );
            assert_ne!(unknown, listed, "{context}");
            assert_eq!(
                unknown.contains(HIDDEN_MARK),
                hidden,
                "{context}: the hidden mark is kept beside the listing mark: {unknown:?}"
            );
        }
    }

    // `i` on the header opens the project's own facts; the failure is minted inert.
    let scene = project(never(), false);
    let view = scene.view();
    let mut ui = UiState::new();
    ui.set_frame_size(40, 12);
    assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt_id(REPO))));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Info {
            subject: InfoSubject::Crypt(crypt_id(REPO)),
            scroll: 0,
            back: None
        }
    );
    let lines = rendered(40, 12, &view, &ui);
    let text = normalized(&lines);
    assert!(
        text.contains(
            "listing: Unknown — no listing has succeeded yet: worktree-list timeout<U+001B>[2J"
        ),
        "{}",
        lines.join("\n")
    );
    assert!(!text.contains('\u{1b}'), "{}", lines.join("\n"));
    assert_eq!(
        project_info_lines(
            &project(fresh(), false).view(),
            Glyphs::default(),
            &crypt_id(REPO)
        )[2],
        "listing: fresh · listed 6s ago"
    );
    assert_eq!(
        project_info_lines(
            &project(ListingState::NotAsked, false).view(),
            Glyphs::default(),
            &crypt_id(REPO)
        )[2],
        "listing: not looked at yet"
    );
}

/// Every drawn line joined into one run of words — a word-wrapped overlay read back as the text
/// it wraps.
fn normalized(lines: &[String]) -> String {
    lines
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Finder: hidden-project rows
// ---------------------------------------------------------------------------------------------

const SECRET: &str = "/w/secret";
const ARCHIVED: &str = "/srv/cold/archived";
const LOST: &str = "/w/lost-folder";

fn entry(session: &str, title: &str, folder: &str, standing: Option<Standing>) -> CatalogEntry {
    CatalogEntry {
        id: id(session),
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(1_700_000_000_000)),
        standing,
        superseded: false,
    }
}

/// A Raised Card in a hidden (V8-drawn) project, a Catalog-only Session inside a hidden
/// project nothing draws, an ordinary Catalog-only Session, and three persisted hidden
/// identities.
fn finder_scene() -> Scene {
    let mut secret = repository(SECRET, "secret", vec![chamber(SECRET, true, &["raised"])]);
    secret.hidden = true;
    let mut scene = Scene::new(Derived {
        hidden_crypts: vec![
            HiddenCrypt {
                id: crypt_id(SECRET),
                title: "secret".to_owned(),
                kind: Some(CryptKindTag::Repository),
            },
            HiddenCrypt {
                id: crypt_id(ARCHIVED),
                title: "archived".to_owned(),
                kind: Some(CryptKindTag::Repository),
            },
            HiddenCrypt {
                id: crypt_id(LOST),
                title: "lost-folder".to_owned(),
                kind: None,
            },
        ],
        ..derived(
            vec![secret],
            vec![card("raised", CardState::Idle, "raised in secret", SECRET)],
        )
    });
    scene.catalog = CatalogView {
        entries: vec![
            entry("raised", "raised in secret", SECRET, Some(Standing::Raised)),
            entry(
                "cold",
                "cold storage session",
                "/srv/cold/archived/sub",
                None,
            ),
            entry("plain", "ordinary session", "/w/elsewhere", None),
        ],
        skipped: Vec::new(),
        refreshed_at: Some(Timestamp::new(1_700_000_000_000)),
        home: None,
        enrichment: Enrichment::new(),
    };
    scene
}

fn crypt_rows(scene: &Scene, query: &str) -> Vec<CryptId> {
    scene
        .catalog
        .finder_crypts(
            &FinderRequest {
                query,
                scope: None,
                sort: agentlemancer_core::finder::FinderSort::Match,
            },
            &scene.derived,
        )
        .into_iter()
        .map(|row| row.id)
        .collect()
}

#[test]
fn the_finder_lists_hidden_projects_below_sessions_matched_by_title_and_path() {
    let scene = finder_scene();
    let items = scene.catalog.finder_items(
        &FinderRequest {
            query: "",
            scope: None,
            sort: agentlemancer_core::finder::FinderSort::Match,
        },
        &scene.derived,
    );
    let picks: Vec<FinderPick> = items
        .iter()
        .map(agentlemancer_ui::FinderItem::pick)
        .collect();
    let first_crypt = picks
        .iter()
        .position(|pick| matches!(pick, FinderPick::Crypt(_)))
        .unwrap_or_else(|| panic!("hidden-project rows are listed: {picks:?}"));
    assert_eq!(
        first_crypt, 3,
        "the three Session rows come first: {picks:?}"
    );
    assert_eq!(
        picks[first_crypt..].to_vec(),
        vec![
            FinderPick::Crypt(crypt_id(SECRET)),
            FinderPick::Crypt(crypt_id(ARCHIVED)),
            FinderPick::Crypt(crypt_id(LOST)),
        ]
    );

    assert_eq!(
        crypt_rows(&scene, "archived"),
        vec![crypt_id(ARCHIVED)],
        "by title"
    );
    assert_eq!(
        crypt_rows(&scene, "cold"),
        vec![crypt_id(ARCHIVED)],
        "by a word only its path holds"
    );
    assert_eq!(crypt_rows(&scene, "nothing-like-it"), Vec::<CryptId>::new());
    assert_eq!(
        crypt_rows(&scene, "st:idle"),
        Vec::<CryptId>::new(),
        "a facet asks about Sessions; a project row has nothing to answer it with"
    );
    assert_eq!(
        crypt_rows(&scene, "secret st:idle"),
        Vec::<CryptId>::new(),
        "even beside a matching word"
    );
}

#[test]
fn down_walks_the_session_rows_then_the_hidden_project_rows() {
    let scene = finder_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    assert_eq!(handle_key(key('f'), &mut ui, &view), KeyOutcome::Handled);

    let selected = |ui: &UiState| match ui.overlay() {
        Overlay::Finder { selected, .. } => selected.clone(),
        other => panic!("the Finder is open, got {other:?}"),
    };
    let mut walked: Vec<FinderPick> = selected(&ui).into_iter().collect();
    while handle_key(press(KeyCode::Down), &mut ui, &view) == KeyOutcome::Handled {
        walked.extend(selected(&ui));
        assert!(
            walked.len() <= 6,
            "the walk ends at the last row: {walked:?}"
        );
    }

    assert_eq!(walked.len(), 6, "{walked:?}");
    assert!(
        walked[..3]
            .iter()
            .all(|pick| matches!(pick, FinderPick::Session(_))),
        "{walked:?}"
    );
    assert_eq!(
        walked[3..].to_vec(),
        vec![
            FinderPick::Crypt(crypt_id(SECRET)),
            FinderPick::Crypt(crypt_id(ARCHIVED)),
            FinderPick::Crypt(crypt_id(LOST)),
        ]
    );
}

/// Opens the Finder and steps `↓` until `pick` is selected.
fn finder_selecting(view: &UiView<'_>, pick: &FinderPick) -> UiState {
    let mut ui = UiState::new();
    let _ = handle_key(key('f'), &mut ui, view);
    for _ in 0..10 {
        if matches!(ui.overlay(), Overlay::Finder { selected: Some(selected), .. } if selected == pick)
        {
            return ui;
        }
        let _ = handle_key(press(KeyCode::Down), &mut ui, view);
    }
    panic!("{pick:?} is never selected");
}

#[test]
fn ctrl_u_unhides_a_hidden_project_row_or_a_session_row_whose_project_is_hidden() {
    let scene = finder_scene();
    let view = scene.view();
    let unhide = |crypt: &str| {
        KeyOutcome::Act(Intent::UnhideCrypt {
            crypt: crypt_id(crypt),
        })
    };

    let mut ui = finder_selecting(&view, &FinderPick::Crypt(crypt_id(LOST)));
    assert_eq!(handle_key(ctrl('u'), &mut ui, &view), unhide(LOST));

    let mut ui = finder_selecting(&view, &FinderPick::Session(id("raised")));
    assert_eq!(
        handle_key(ctrl('u'), &mut ui, &view),
        unhide(SECRET),
        "a Raised Card drawn in a hidden project"
    );

    let mut ui = finder_selecting(&view, &FinderPick::Session(id("cold")));
    assert_eq!(
        handle_key(ctrl('u'), &mut ui, &view),
        unhide(ARCHIVED),
        "a Catalog-only Session whose folder lies in a hidden project"
    );

    let mut ui = finder_selecting(&view, &FinderPick::Session(id("plain")));
    let outcome = handle_key(ctrl('u'), &mut ui, &view);
    assert!(
        !matches!(outcome, KeyOutcome::Act(_)),
        "an ordinary Session row plans nothing, got {outcome:?}"
    );
}

#[test]
fn enter_on_a_hidden_project_row_is_ignored() {
    let scene = finder_scene();
    let view = scene.view();
    let mut ui = finder_selecting(&view, &FinderPick::Crypt(crypt_id(ARCHIVED)));
    assert_eq!(
        handle_key(press(KeyCode::Enter), &mut ui, &view),
        KeyOutcome::Ignored
    );
}

#[test]
fn the_drawn_finder_marks_hidden_project_rows_and_sessions_of_hidden_projects() {
    let scene = finder_scene();
    let view = scene.view();
    let mut ui = UiState::new();
    let _ = handle_key(key('f'), &mut ui, &view);
    let lines = rendered(40, 30, &view, &ui);
    let all = lines.join("\n");

    for (title, kind, path) in [
        ("archived", "git", ARCHIVED),
        ("lost-folder", "?", LOST),
        ("secret", "git", SECRET),
    ] {
        let title_y = lines
            .iter()
            .position(|line| line.trim_start().starts_with(title) && line.ends_with(HIDDEN_MARK))
            .unwrap_or_else(|| panic!("{title} is drawn with `hidden`:\n{all}"));
        let second = &lines[title_y + 1];
        assert!(
            second.contains(kind) && second.contains(path),
            "{title}'s second line names its kind and path:\n{all}"
        );
    }

    for (title, hidden) in [
        ("raised in secret", true),
        ("cold storage session", true),
        ("ordinary session", false),
    ] {
        let y = line_index(&lines, title);
        assert_eq!(
            lines[y + 1].contains(HIDDEN_MARK),
            hidden,
            "{title}'s row and `hidden`:\n{all}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Round 8: a Card-proven, glob-hidden row
// ---------------------------------------------------------------------------------------------

#[test]
fn a_card_proven_hidden_row_is_marked_and_shows_its_own_observations() {
    let failed = || failure("fatal: git worktree list failed");
    let observed = |hidden| Chamber {
        hidden,
        folder: GitAnswer::known(FolderPresence::Present, at(7_000)),
        created: GitAnswer::known(Timestamp::new(1_700_000_000_000), at(6_000)),
        head: GitAnswer::Unknown(failed()),
        locked: GitAnswer::Unknown(failed()),
        prunable: GitAnswer::Unknown(failed()),
        listing: ListingProvenance::Resolved,
        location: GitAnswer::known(Location::LocalOnly { tracks: None }, at(8_000)),
        facts: ChamberFacts {
            merge: GitAnswer::known(MergeState::Unmerged, at(8_000)),
            changed: GitAnswer::known(0, at(8_000)),
            untracked: GitAnswer::known(0, at(8_000)),
            conflicted: GitAnswer::known(0, at(8_000)),
            lines: GitAnswer::known((3, 1), at(8_000)),
            last_commit: GitAnswer::NotAsked,
        },
        ..chamber("/w/tombyard-scratch", false, &["agent"])
    };
    let scene_with = |hidden| {
        let mut scene = Scene::new(derived(
            vec![repository(
                REPO,
                "tombyard",
                vec![chamber(REPO, true, &[]), observed(hidden)],
            )],
            vec![card(
                "agent",
                CardState::Idle,
                "glob-hidden agent",
                "/w/tombyard-scratch",
            )],
        ));
        scene.now = Some(at(10_000));
        scene
    };
    let ui = UiState::new();

    let hidden = scene_with(true);
    let lines = rendered(40, 12, &hidden.view(), &ui);
    let row = line_index(&lines, "tombyard-scratch");
    assert!(lines[row].contains(HIDDEN_MARK), "{}", lines.join("\n"));

    let facts = info_lines(
        &hidden.view(),
        Glyphs::default(),
        &chamber_id("/w/tombyard-scratch"),
    );
    assert_eq!(info_line(&facts, "folder"), "folder: present · 3s ago");
    assert!(
        info_line(&facts, "created").ends_with(" · 4s ago"),
        "{}",
        facts.join("\n")
    );
    assert_eq!(
        info_line(&facts, "location"),
        "location: local only · 2s ago"
    );
    assert_eq!(info_line(&facts, "lines"), "lines: +3 −1 · 2s ago");
    for label in ["HEAD", "locked", "prunable"] {
        assert_eq!(
            info_line(&facts, label),
            format!("{label}: Unknown — fatal: git worktree list failed")
        );
    }

    let control = scene_with(false);
    let lines = rendered(40, 12, &control.view(), &ui);
    let row = line_index(&lines, "tombyard-scratch");
    assert!(
        !lines[row].contains(HIDDEN_MARK),
        "the mark comes from the row's own hide result:\n{}",
        lines.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// StateSince
// ---------------------------------------------------------------------------------------------

#[test]
fn state_since_keeps_the_first_instant_resets_on_a_change_and_forgets_a_vanished_card() {
    let a = |state| card("a", state, "a", FEAT);
    let b = |state| card("b", state, "b", FEAT);
    let mut since = StateSince::default();
    assert_eq!(since.since(&id("a")), None, "nothing observed yet");

    since.observe(&[a(CardState::Waiting), b(CardState::Busy)], at(1_000));
    since.observe(&[a(CardState::Waiting), b(CardState::Busy)], at(2_000));
    assert_eq!(
        since.since(&id("a")),
        Some(at(1_000)),
        "unchanged keeps the first"
    );
    assert_eq!(since.since(&id("b")), Some(at(1_000)));

    since.observe(&[a(CardState::Waiting), b(CardState::Waiting)], at(3_000));
    assert_eq!(since.since(&id("a")), Some(at(1_000)));
    assert_eq!(since.since(&id("b")), Some(at(3_000)), "a change resets");

    since.observe(&[b(CardState::Waiting)], at(4_000));
    assert_eq!(since.since(&id("a")), None, "a vanished Card is forgotten");
    assert_eq!(since.since(&id("b")), Some(at(3_000)));

    since.observe(&[a(CardState::Waiting), b(CardState::Waiting)], at(5_000));
    assert_eq!(
        since.since(&id("a")),
        Some(at(5_000)),
        "its return is a new observation"
    );
}

// ---------------------------------------------------------------------------------------------
// Slice-5 review: the viewport gate (F-1)
// ---------------------------------------------------------------------------------------------

/// One Waiting Card in the main checkout: the header count takes a line and the NEEDS YOU section
/// lists the Card — its attention row, beside its agent row under `⌂ main` (`ADR-0037` C1; Arc 17
/// R6 made the section its only row).
fn one_waiting() -> Scene {
    Scene::new(derived(
        vec![repository(
            REPO,
            "tombyard",
            vec![chamber(REPO, true, &["agent"])],
        )],
        vec![card("agent", CardState::Waiting, "fix the parser", REPO)],
    ))
}

/// Every key that acts on the selected row — destructive, arriving, arming, renaming, folding,
/// opening its facts — leaves `ui` as it was and emits nothing.
fn assert_no_key_acts(ui: &UiState, view: &UiView<'_>, what: &str) {
    let keys = [
        key('b'),
        key('x'),
        key('r'),
        press(KeyCode::Enter),
        key('c'),
        key('t'),
        key('w'),
        press(KeyCode::Backspace),
        key('l'),
        key('i'),
        key(' '),
        ctrl('t'),
    ];
    for event in keys {
        let mut probe = ui.clone();
        assert_eq!(
            handle_key(event, &mut probe, view),
            KeyOutcome::Ignored,
            "{what}: {event:?}"
        );
        assert_eq!(probe.overlay(), &Overlay::None, "{what}: {event:?}");
        assert!(probe.armed().is_none(), "{what}: {event:?}");
    }
}

#[test]
fn a_selected_card_the_viewport_cannot_draw_whole_accepts_no_action() {
    let scene = one_waiting();
    let view = scene.view();

    // A 40x3 pane: the count line, one list line, the footer. Navigation still lands on the
    // section's Card, but its two lines do not fit: the list draws `… n more` instead.
    let mut ui = UiState::new();
    ui.set_frame_size(40, 3);
    assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(id("agent"), Section::NeedsYou))
    );
    let lines = rendered(40, 3, &view, &ui);
    assert!(
        !lines.iter().any(|line| line.contains("fix the parser")) && lines[1].contains("more"),
        "the selected Card is not on screen:\n{}",
        lines.join("\n")
    );
    assert_no_key_acts(&ui, &view, "Attention selection in a 40x3 pane");

    // REWRITTEN (s3-rows F-3): a Waiting Card has no tree row (Arc 17, R6), so the tree
    // case is a real quiet row, in its own test:
    // `a_selected_quiet_row_the_viewport_does_not_draw_accepts_no_action`.

    // Control, then a shrink: in a tall pane the Card is drawn and `b` buries it; once the
    // terminal shrinks to 40x3 the same selection accepts nothing.
    let mut ui = UiState::new();
    ui.set_frame_size(40, 20);
    ui.select(Selection::Attention(id("agent"), Section::NeedsYou));
    assert!(
        rendered(40, 20, &view, &ui)
            .iter()
            .any(|line| line.contains("fix the parser"))
    );
    let mut probe = ui.clone();
    assert_eq!(
        handle_key(key('b'), &mut probe, &view),
        KeyOutcome::Act(Intent::Bury { card: id("agent") })
    );
    let mut probe = ui.clone();
    assert_eq!(
        handle_key(ctrl('t'), &mut probe, &view),
        KeyOutcome::Handled
    );
    assert!(probe.armed().is_some(), "control: an on-screen Card arms");

    ui.set_frame_size(40, 3);
    assert_no_key_acts(&ui, &view, "after the terminal shrank to 40x3");

    // Navigation recovers: `j` moves onto the project header, which fits and is drawn.
    assert_eq!(handle_key(key('j'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt_id(REPO))));
    assert!(
        rendered(40, 3, &view, &ui)
            .iter()
            .any(|line| line.contains("tombyard"))
    );
    // And once the pane grows back, the Card acts again.
    ui.set_frame_size(40, 20);
    assert_eq!(handle_key(key('k'), &mut ui, &view), KeyOutcome::Handled);
    assert_eq!(
        handle_key(key('b'), &mut ui, &view),
        KeyOutcome::Act(Intent::Bury { card: id("agent") })
    );
}

/// s3-rows F-3: a quiet row — an Idle Card beside a Waiting one in the main checkout — acts while
/// drawn; once the viewport no longer draws it, the same selection accepts none of its actions.
#[test]
fn a_selected_quiet_row_the_viewport_does_not_draw_accepts_no_action() {
    let quiet = Scene::new(derived(
        vec![repository(
            REPO,
            "tombyard",
            vec![chamber(REPO, true, &["agent", "resting"])],
        )],
        vec![
            card("agent", CardState::Waiting, "fix the parser", REPO),
            card("resting", CardState::Idle, "resting here", REPO),
        ],
    ));
    let quiet_view = quiet.view();
    let mut ui = UiState::new();
    ui.set_frame_size(40, 20);
    ui.select(Selection::Card(id("resting")));
    assert!(
        rendered(40, 20, &quiet_view, &ui)
            .iter()
            .any(|line| line.contains("resting here")),
        "control: the quiet row is drawn"
    );
    for (event, outcome) in [
        (
            key('b'),
            KeyOutcome::Act(Intent::Bury {
                card: id("resting"),
            }),
        ),
        (
            press(KeyCode::Enter),
            KeyOutcome::Act(Intent::Jump {
                card: id("resting"),
            }),
        ),
        (ctrl('t'), KeyOutcome::Handled),
    ] {
        let mut probe = ui.clone();
        assert_eq!(
            handle_key(event, &mut probe, &quiet_view),
            outcome,
            "control: {event:?} on the drawn quiet row"
        );
    }
    let mut probe = ui.clone();
    let _ = handle_key(ctrl('t'), &mut probe, &quiet_view);
    assert!(probe.armed().is_some(), "control: the drawn quiet row arms");
    let mut probe = ui.clone();
    let _ = handle_key(key('i'), &mut probe, &quiet_view);
    assert!(
        matches!(probe.overlay(), Overlay::Info { .. }),
        "control: i opens the drawn quiet row's facts: {:?}",
        probe.overlay()
    );
    for height in [2, 1] {
        ui.set_frame_size(40, height);
        assert!(
            !rendered(40, height, &quiet_view, &ui)
                .iter()
                .any(|line| line.contains("resting here")),
            "the quiet row is not drawn at 40x{height}"
        );
        assert_no_key_acts(&ui, &quiet_view, &format!("quiet row at 40x{height}"));
    }
}

/// slice5-r2 F-2: a selected project header the list no longer draws accepts neither `enter` nor
/// `space`; drawn, both collapse it; once the pane grows back, the same keys act again.
#[test]
fn a_selected_header_the_viewport_does_not_draw_accepts_neither_enter_nor_space() {
    let scene = one_waiting();
    let view = scene.view();
    let collapse = KeyOutcome::Act(Intent::SetFold {
        fold: agentlemancer_core::domain::Fold::Crypt(crypt_id(REPO)),
        folded: true,
    });
    let mut ui = UiState::new();
    ui.set_frame_size(40, 20);
    ui.select(Selection::Crypt(crypt_id(REPO)));
    assert!(
        rendered(40, 20, &view, &ui)
            .iter()
            .any(|line| line.contains("tombyard")),
        "control: the header is drawn"
    );
    for code in [KeyCode::Enter, KeyCode::Char(' ')] {
        let mut probe = ui.clone();
        assert_eq!(
            handle_key(KeyEvent::new(code, KeyModifiers::NONE), &mut probe, &view),
            collapse,
            "control: {code:?} on a drawn header"
        );
    }

    for height in [2, 1] {
        ui.set_frame_size(40, height);
        let lines = rendered(40, height, &view, &ui);
        assert!(
            !lines.iter().any(|line| line.contains("tombyard")),
            "the header is not drawn at 40x{height}:\n{}",
            lines.join("\n")
        );
        for code in [KeyCode::Enter, KeyCode::Char(' ')] {
            let mut probe = ui.clone();
            assert_eq!(
                handle_key(KeyEvent::new(code, KeyModifiers::NONE), &mut probe, &view),
                KeyOutcome::Ignored,
                "{code:?} at 40x{height}"
            );
        }
    }

    ui.set_frame_size(40, 20);
    assert_eq!(
        handle_key(
            KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            &mut ui,
            &view
        ),
        collapse,
        "drawn again, the header acts again"
    );
}

/// slice5-r3 F-1: `s` and the Spellbook's shared context (its Summon folder and selected Card)
/// read a selection only while the list draws its row whole — for a header, a worktree row, a tree
/// Card and a section Card alike — and read it again once the pane grows back.
#[test]
fn summon_and_the_spellbook_context_ignore_a_selection_the_list_does_not_draw() {
    // REWRITTEN (Arc 17, R6): a Waiting Card has no tree row any more, so the tree-Card
    // case selects a quiet Idle Card added beside it in the main checkout.
    let scene = Scene::new(derived(
        vec![repository(
            REPO,
            "tombyard",
            vec![chamber(REPO, true, &["agent", "resting"])],
        )],
        vec![
            card("agent", CardState::Waiting, "fix the parser", REPO),
            card("resting", CardState::Idle, "resting here", REPO),
        ],
    ));
    let view = scene.view();
    let folder = PathBuf::from(REPO);
    for selection in [
        Selection::Crypt(crypt_id(REPO)),
        Selection::Chamber(chamber_id(REPO)),
        Selection::Card(id("resting")),
        Selection::Attention(id("agent"), Section::NeedsYou),
    ] {
        let card = selection.card().cloned();
        let mut ui = UiState::new();
        ui.set_frame_size(40, 20);
        ui.select(selection.clone());
        assert_eq!(
            agentlemancer_ui::summon_folder_for_selection(&ui, &view),
            Some(folder.clone()),
            "control: {selection:?} drawn"
        );
        assert_eq!(agentlemancer_ui::selected_card_on_screen(&ui, &view), card);
        let mut probe = ui.clone();
        assert_eq!(handle_key(key('s'), &mut probe, &view), KeyOutcome::Handled);
        assert!(
            matches!(probe.overlay(), Overlay::Summon { folder: at, .. } if *at == folder),
            "control: s on a drawn {selection:?}: {:?}",
            probe.overlay()
        );

        for height in [2, 1] {
            ui.set_frame_size(40, height);
            assert!(
                !rendered(40, height, &view, &ui).iter().any(|line| {
                    line.contains("tombyard")
                        || line.contains("fix the parser")
                        || line.contains("resting here")
                }),
                "{selection:?} is not drawn at 40x{height}"
            );
            assert_eq!(
                agentlemancer_ui::summon_folder_for_selection(&ui, &view),
                None,
                "{selection:?} at 40x{height}"
            );
            assert_eq!(agentlemancer_ui::selected_card_on_screen(&ui, &view), None);
            let mut probe = ui.clone();
            let _ = handle_key(key('s'), &mut probe, &view);
            assert!(
                !matches!(probe.overlay(), Overlay::Summon { .. }),
                "s on an undrawn {selection:?} at 40x{height}: {:?}",
                probe.overlay()
            );
        }

        ui.set_frame_size(40, 20);
        assert_eq!(
            agentlemancer_ui::summon_folder_for_selection(&ui, &view),
            Some(folder.clone()),
            "drawn again: {selection:?}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Slice-5 review: a project's title is foreign text (F-2)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_project_title_with_control_and_bidi_characters_is_drawn_inert_at_30_and_40_columns() {
    // REWRITTEN (Arc 17, R7, R8): the header's `f` strip is gone, so its last cell is the
    // header like the rest of it (a click selects, never opens a Finder); `F` alone opens the
    // scoped Finder, which names the project as the header spells it.
    // ADR-0026: controls and bidi characters become visible, inert placeholders, never dropped.
    // Each title is short enough that its inert spelling fits whole beside `hidden` and the
    // listing mark at 30 columns, so the placeholder itself is what the buffer is checked for.
    let scene_with = |raw: &str, hidden: bool| {
        let mut crypt = repository("/w/p", raw, vec![chamber("/w/p", true, &[])]);
        crypt.hidden = hidden;
        Scene::new(derived(vec![crypt], Vec::new()))
    };

    for (raw, inert) in [("p\u{202E}x", "p<U+202E>x"), ("p\u{1b}x", "p<U+001B>x")] {
        for width in [30, 40] {
            for hidden in [false, true] {
                let scene = scene_with(raw, hidden);
                let view = scene.view();
                let lines = rendered(width, 8, &view, &UiState::new());
                let context = format!("width {width}, hidden {hidden}:\n{}", lines.join("\n"));
                let header = line_index(&lines, inert);
                assert!(
                    !lines
                        .iter()
                        .any(|line| line.contains('\u{202E}') || line.contains('\u{1b}')),
                    "{context}"
                );
                assert_eq!(lines[header].contains(HIDDEN_MARK), hidden, "{context}");
            }
        }
    }

    let spelled = "p<U+202E>x";
    let scene = scene_with("p\u{202E}x", false);
    let view = scene.view();
    assert!(
        matches!(&rows(&view, agentlemancer_ui::ListChoices::default())[0], Row::CryptHeader { title, .. } if title == spelled),
        "the row carries the inert spelling every layout measures"
    );

    // The header's last cell is no strip: a click there selects the header and opens nothing.
    let lines = rendered(40, 8, &view, &UiState::new());
    let y = line_index(&lines, spelled);
    assert!(!lines[y].ends_with(" f"), "{}", lines.join("\n"));
    let column = u16::try_from(lines[y].chars().count() - 1).unwrap_or(u16::MAX);
    let row = u16::try_from(y).unwrap_or(u16::MAX);
    let mut ui = UiState::new();
    let _ = handle_mouse(left_click(column, row), &mut ui, &view, 40, 8);
    assert_eq!(ui.overlay(), &Overlay::None);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(crypt_id("/w/p"))));
    // The Finder scope `F` opens names the project the way its header did.
    let scope_title = |ui: &UiState| match ui.overlay() {
        Overlay::Finder {
            scope: Some(scope), ..
        } => scope.title.clone(),
        other => panic!("expected a scoped Finder, got {other:?}"),
    };
    let mut ui = UiState::new();
    ui.select(Selection::Crypt(crypt_id("/w/p")));
    let _ = handle_key(key('F'), &mut ui, &view);
    assert_eq!(scope_title(&ui), spelled);
}

// ---------------------------------------------------------------------------------------------
// Slice-5 review: the info overlay drawn and scrolled (F-4)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_fact_longer_than_the_info_body_is_drawn_to_its_last_character_by_keys_and_wheel() {
    let long = format!("{}TAIL_SENTINEL \u{202E}end", "diagnostic ".repeat(100));
    let mut row = chamber(FEAT, false, &[]);
    row.facts.changed = GitAnswer::Unknown(failure(&long));
    let scene = info_scene(row, 10_000);
    let view = scene.view();
    let wheel = |kind| MouseEvent {
        kind,
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    };
    let scroll_of = |ui: &UiState| match ui.overlay() {
        Overlay::Info { scroll, .. } => *scroll,
        other => panic!("the info overlay must be open, got {other:?}"),
    };

    for width in [30, 40] {
        let height = 10;
        let mut ui = UiState::new();
        ui.set_frame_size(width, height);
        ui.select(Selection::Chamber(chamber_id(FEAT)));
        assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
        let first = rendered(width, height, &view, &ui);
        assert!(
            first.iter().any(|line| line.starts_with("path: ")),
            "{}",
            first.join("\n")
        );

        // `j` down to the end, one display line at a time.
        let mut frames = vec![first];
        let mut steps = 0;
        while handle_key(key('j'), &mut ui, &view) == KeyOutcome::Handled {
            steps += 1;
            assert_eq!(scroll_of(&ui), steps, "width {width}: one line per press");
            frames.push(rendered(width, height, &view, &ui));
            assert!(steps < 1_000, "width {width}: j never stopped");
        }
        let limit = scroll_of(&ui);
        assert!(
            limit > 20,
            "width {width}: the long fact must overflow the body"
        );
        let seen = |needle: &str| frames.iter().any(|f| f.iter().any(|l| l.contains(needle)));
        assert!(
            seen("TAIL_SENTINEL") && seen("<U+202E>end"),
            "width {width}: the long fact's last characters are drawn"
        );
        assert!(
            !frames
                .iter()
                .any(|f| f.iter().any(|l| l.contains('\u{202E}'))),
            "width {width}: nothing raw reaches the buffer"
        );
        // EDITED (Arc 17 slice 6): `i` now ends with the cells' words, then `hidden:`,
        // `places:` and `agents:` after `base:`; the worktree's last fact is `agents: none`.
        let last = frames.last().map(Vec::as_slice).unwrap_or_default();
        assert!(
            last.iter().any(|line| line.starts_with("agents: none")),
            "width {width}: the last screenful ends with the last fact:\n{}",
            last.join("\n")
        );
        assert_eq!(
            handle_mouse(
                wheel(MouseEventKind::ScrollDown),
                &mut ui,
                &view,
                width,
                height
            ),
            KeyOutcome::Ignored,
            "width {width}: the wheel stops at the end too"
        );

        // The wheel back up to the top.
        while handle_mouse(
            wheel(MouseEventKind::ScrollUp),
            &mut ui,
            &view,
            width,
            height,
        ) == KeyOutcome::Handled
        {
            assert!(scroll_of(&ui) < limit);
        }
        assert_eq!(scroll_of(&ui), 0, "width {width}");
        assert!(
            rendered(width, height, &view, &ui)
                .iter()
                .any(|line| line.starts_with("path: "))
        );

        // The wheel down a few lines, then `k` back to the top, where it stops.
        for expected in 1..=3 {
            let _ = handle_mouse(
                wheel(MouseEventKind::ScrollDown),
                &mut ui,
                &view,
                width,
                height,
            );
            assert_eq!(scroll_of(&ui), expected, "width {width}");
        }
        for _ in 0..3 {
            assert_eq!(handle_key(key('k'), &mut ui, &view), KeyOutcome::Handled);
        }
        assert_eq!(handle_key(key('k'), &mut ui, &view), KeyOutcome::Ignored);
        assert_eq!(scroll_of(&ui), 0, "width {width}");
    }
}

// ---------------------------------------------------------------------------------------------
// Slice-5 review: every remote-location answer in the overlay (F-5), each count's own age (F-7)
// ---------------------------------------------------------------------------------------------

fn origin(ahead_behind: GitAnswer<(u32, u32)>) -> PushedRemote {
    PushedRemote {
        remote: RemoteName::new("origin".to_owned()),
        tip: oid('a'),
        ahead_behind,
    }
}

/// The overlay's `location:` line for a worktree whose location is `location`, at t=10000.
fn location_line(location: GitAnswer<Location>) -> String {
    let scene = info_scene(
        Chamber {
            location,
            ..chamber(FEAT, false, &[])
        },
        10_000,
    );
    info_line(
        &info_lines(&scene.view(), Glyphs::default(), &chamber_id(FEAT)),
        "location",
    )
}

#[test]
fn the_info_overlay_spells_every_remote_location_answer_with_foreign_names_inert() {
    let outer = at(9_000);
    let pushed = |remotes: Vec<PushedRemote>| GitAnswer::known(Location::Pushed(remotes), outer);
    let fetch = ", as of the last fetch · 1s ago";
    let cases = [
        (
            pushed(vec![origin(GitAnswer::known((0, 0), outer))]),
            format!("location: pushed to origin ahead 0, behind 0 · counted 1s ago{fetch}"),
        ),
        (
            pushed(vec![origin(GitAnswer::known((3, 4), outer))]),
            format!("location: pushed to origin ahead 3, behind 4 · counted 1s ago{fetch}"),
        ),
        (
            pushed(vec![origin(GitAnswer::Unknown(failure(
                "fatal: \u{1b}[2Jno merge base",
            )))]),
            format!(
                "location: pushed to origin ahead/behind Unknown — fatal: <U+001B>[2Jno merge \
                 base{fetch}"
            ),
        ),
        (
            pushed(vec![origin(GitAnswer::NotAsked)]),
            format!("location: pushed to origin ahead/behind not looked at yet{fetch}"),
        ),
        (
            pushed(vec![origin(GitAnswer::NotApplicable(
                Inapplicable::IsTheBase,
            ))]),
            format!("location: pushed to origin this is the base{fetch}"),
        ),
        (
            pushed(vec![
                PushedRemote {
                    remote: RemoteName::new("up\u{202E}stream".to_owned()),
                    ..origin(GitAnswer::known((1, 0), outer))
                },
                origin(GitAnswer::NotAsked),
            ]),
            format!(
                "location: pushed to up<U+202E>stream ahead 1, behind 0 · counted 1s ago; origin \
                 ahead/behind not looked at yet{fetch}"
            ),
        ),
        (
            GitAnswer::known(
                Location::LocalOnly {
                    tracks: Some(RefName::new("origin/\u{1b}main".to_owned())),
                },
                outer,
            ),
            "location: local only, tracks origin/<U+001B>main · 1s ago".to_owned(),
        ),
        (
            GitAnswer::known(Location::LocalOnly { tracks: None }, outer),
            "location: local only · 1s ago".to_owned(),
        ),
        (
            GitAnswer::known(Location::Detached, outer),
            "location: detached HEAD · 1s ago".to_owned(),
        ),
        (
            GitAnswer::Unknown(failure("refs \u{202E}gone")),
            "location: Unknown — refs <U+202E>gone".to_owned(),
        ),
        (
            GitAnswer::NotAsked,
            "location: not looked at yet".to_owned(),
        ),
    ];
    for (location, expected) in cases {
        assert_eq!(location_line(location), expected);
    }

    // The drawn overlay carries the same words, not only the formatter.
    let scene = info_scene(
        Chamber {
            location: pushed(vec![origin(GitAnswer::Unknown(failure(
                "fatal: \u{1b}[2Jno merge base",
            )))]),
            ..chamber(FEAT, false, &[])
        },
        10_000,
    );
    let view = scene.view();
    let mut ui = UiState::new();
    ui.select(Selection::Chamber(chamber_id(FEAT)));
    assert_eq!(handle_key(key('i'), &mut ui, &view), KeyOutcome::Handled);
    let lines = rendered(40, 40, &view, &ui);
    assert!(
        normalized(&lines).contains(&format!(
            "location: pushed to origin ahead/behind Unknown — fatal: <U+001B>[2Jno merge \
             base{fetch}"
        )),
        "{}",
        lines.join("\n")
    );
}

#[test]
fn remote_counts_are_aged_from_their_own_answer_not_the_locations() {
    // Slice-5 review F-7: the refs sample (the location) was learned at t=9000, the counts in
    // the fact lane at t=1000; at t=10000 they are 1s and 9s old.
    let location = GitAnswer::known(
        Location::Pushed(vec![origin(GitAnswer::known((3, 4), at(1_000)))]),
        at(9_000),
    );
    assert_eq!(
        location_line(location),
        "location: pushed to origin ahead 3, behind 4 · counted 9s ago, as of the last fetch · \
         1s ago"
    );
}
