//! `handle_mouse` as a spec: clicks and wheel ticks resolved against exactly the layout
//! [`draw`](agentlemancer_ui::draw) would have drawn — never a row index recomputed independently.
//!
//! Pure tests — no terminal, no backend, no I/O. The fixtures mirror `tests/keys.rs`'s (a small
//! two-Crypt sidebar for the everyday cases, plus a six-Card single Crypt scene for the viewport
//! math a small fixture cannot exercise).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    AttributedProcess, Card, CardId, CardState, Chamber, ChamberId, Crypt, CryptId, Fold,
    HarnessKind, ListingProvenance, PaneId, Placement, SessionId, StateReason, TickId, Timestamp,
    TrackingState, TrackingStateParts, VerifiedPane, WorktreeBadge,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer, Inapplicable};
use agentlemancer_core::plan::{
    Command, Intent, OwnPaneFact, PlanFacts, Planned, Refusal, RefusalReason, RepoRoot, plan,
};
use agentlemancer_core::ports::Pid;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::render::overlay_layout;
use agentlemancer_ui::{
    ActionOutcome, CatalogEntry, CatalogView, CockpitFacts, FinderPick, KeyCode, KeyOutcome,
    MouseButton, MouseEvent, MouseEventKind, Notices, Overlay, Section, Selection, StateSince,
    UiState, UiView, draw, handle_key, handle_mouse, handle_mouse_as_drawn,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const PROJ_FIX: &str = "/w/proj-fix";
const SCRATCH: &str = "/w/scratch";
const LIVE_PANE: u64 = 3;
/// The pid `reconcile`'s Rule P attributed to the live Card — what Slay would signal.
const LIVE_PID: u32 = 4321;

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn opencode(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new(session.to_owned()),
    }
}

fn group_id(folder: &str) -> CryptId {
    CryptId::new(PathBuf::from(folder))
}

/// A left-button press at `(column, row)`, the terminal-cell coordinates `MouseEvent` carries.
fn left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: agentlemancer_ui::KeyModifiers::NONE,
    }
}

fn scroll_down(row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::ScrollDown,
        column: 0,
        row,
        modifiers: agentlemancer_ui::KeyModifiers::NONE,
    }
}

fn scroll_up(row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::ScrollUp,
        column: 0,
        row,
        modifiers: agentlemancer_ui::KeyModifiers::NONE,
    }
}

/// The `Intent` an outcome carries, or a failure naming what came back instead.
fn intent(outcome: &KeyOutcome) -> &Intent {
    match outcome {
        KeyOutcome::Act(intent) => intent,
        other => panic!("expected Act, got {other:?}"),
    }
}

/// A sidebar with two Groups: `proj` (a Busy Card with a this-tick pane, and a Dead worktree
/// Card) and `scratch` (one Idle Card) — the same shape `tests/keys.rs` uses.
///
/// The Busy Card puts a `WORKING` section on top (`ADR-0031`) and, since Arc 18 (`ADR-0037` C1),
/// also has its agent row under its project, so at 40×21 [`Fixture::new`] lays out one line per
/// row: row 0 `WORKING 1`, row 1 the live Card's attention row (two lines, rows 1-2, once it is
/// selected — always in S), row 2 the gap before the divider (`ADR-0051`, both themes), row 3
/// the divider, row 4 `proj`'s header, row 5 the live Card's agent row, row 6 the Dead `docs
/// pass` quiet row, row 7 `scratch`'s header, row 8 the Idle Card's quiet row.
/// [`Fixture::new`] lists no worktree rows, so its Cards sit directly under their
/// header; [`Fixture::with_chambers`] adds them.
struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Fixture {
    fn new() -> Self {
        Self::with_collapsed(&[])
    }

    fn with_collapsed(collapsed: &[&str]) -> Self {
        let live = Card {
            id: claude("s-live"),
            state: CardState::Busy,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: Some(VerifiedPane::for_test(
                PaneId::new(LIVE_PANE),
                TickId::new(TICK),
            )),
            agent: Some(AttributedProcess::for_test(
                Pid::new(LIVE_PID),
                TickId::new(TICK),
                HarnessKind::ClaudeCode,
            )),
            title: "refactor the parser".to_owned(),
            folder: PathBuf::from(PROJ),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        };
        let dead = Card {
            id: opencode("s-dead"),
            state: CardState::Dead,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "docs pass".to_owned(),
            folder: PathBuf::from(PROJ_FIX),
            worktree: Some(WorktreeBadge::from_untrusted("proj-fix", "fix")),
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        };
        let idle = Card {
            id: claude("s-idle"),
            state: CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: "tidy up".to_owned(),
            folder: PathBuf::from(SCRATCH),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: agentlemancer_core::domain::CardLineage::default(),
        };

        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: vec![
                    Crypt {
                        id: group_id(PROJ),
                        title: "proj".to_owned(),
                        cards: vec![live.id.clone(), dead.id.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: Vec::new(),
                    },
                    Crypt {
                        id: group_id(SCRATCH),
                        title: "scratch".to_owned(),
                        cards: vec![idle.id.clone()],
                        kind: agentlemancer_core::domain::CryptKind::Folder,
                        hidden: false,
                        chambers: Vec::new(),
                    },
                ],
                cards: vec![live, dead, idle],
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::from([claude("s-live"), opencode("s-dead"), claude("s-idle")]),
                buried: BTreeSet::from([opencode("s-buried")]),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![group_id(PROJ), group_id(SCRATCH)],
                collapsed: collapsed.iter().map(|f| group_id(f)).collect(),
                card_order: BTreeMap::new(),
                lineage_expanded: std::collections::BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: catalog(),
            notices: Notices::none(),
            since: StateSince::default(),
        }
    }

    /// The same sidebar with its worktree rows observed (`ADR-0031`): `proj`'s main checkout
    /// holding the live Card, its linked worktree `proj-fix` holding the Dead one, and
    /// `scratch`'s plain-folder row holding the Idle Card. At 40×21: row 3 `proj`'s header, row 4
    /// its `⌂ main` row, row 5 the live Card's agent row (its attention row is row 1, in
    /// `WORKING`), row 6 the `ψ proj-fix` row, row 7 the Dead Card's quiet row, row 8 `scratch`'s
    /// header, row 9 its `⌂ main` row, row 10 the Idle Card.
    fn with_chambers() -> Self {
        let mut fixture = Self::new();
        for crypt in &mut fixture.derived.crypts {
            crypt.chambers = if crypt.id == group_id(PROJ) {
                vec![
                    chamber(PROJ, true, ListingProvenance::Resolved, claude("s-live")),
                    chamber(
                        PROJ_FIX,
                        false,
                        ListingProvenance::Resolved,
                        opencode("s-dead"),
                    ),
                ]
            } else {
                vec![chamber(
                    SCRATCH,
                    true,
                    ListingProvenance::PlainFolder,
                    claude("s-idle"),
                )]
            };
        }
        fixture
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

/// One observed worktree row at `path` holding `card` — the shape `reconcile` hands the UI.
fn chamber(path: &str, main: bool, listing: ListingProvenance, card: CardId) -> Chamber {
    let facts = match listing {
        ListingProvenance::PlainFolder => ChamberFacts::inapplicable(Inapplicable::PlainFolder),
        ListingProvenance::Fresh { .. }
        | ListingProvenance::Stale { .. }
        | ListingProvenance::Resolved => ChamberFacts::not_asked(),
    };
    let path = PathBuf::from(path);
    Chamber {
        short: if main {
            "main".to_owned()
        } else {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        },
        title: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id: ChamberId::new(path),
        branch: None,
        main,
        tree: agentlemancer_core::domain::TreeKind::Working,
        folder: GitAnswer::NotAsked,
        hidden: false,
        created: GitAnswer::NotAsked,
        head: GitAnswer::NotAsked,
        locked: GitAnswer::NotAsked,
        prunable: GitAnswer::NotAsked,
        listing,
        location: GitAnswer::NotAsked,
        upstream: GitAnswer::NotAsked,
        facts,
        cards: vec![card],
        places: Vec::new(),
    }
}

/// A loaded Catalog spanning both programs, including a buried Session — order `s-live` then
/// `s-buried`, matching `tests/keys.rs`'s fixture exactly so search behaviour cannot drift
/// between the key and mouse suites.
fn catalog() -> CatalogView {
    CatalogView {
        entries: vec![
            CatalogEntry {
                id: claude("s-live"),
                title: "refactor the parser".to_owned(),
                alias: None,
                folder: PathBuf::from(PROJ),
                last_active: Some(Timestamp::new(1_700_000_000_000)),
                standing: Some(agentlemancer_core::domain::Standing::Raised),
                superseded: false,
            },
            CatalogEntry {
                id: opencode("s-buried"),
                title: "spike".to_owned(),
                alias: Some("old spike".to_owned()),
                folder: PathBuf::from(SCRATCH),
                last_active: None,
                standing: Some(agentlemancer_core::domain::Standing::Buried),
                superseded: false,
            },
        ],
        skipped: Vec::new(),
        refreshed_at: Some(Timestamp::new(1_700_000_001_000)),
        home: None,
        enrichment: agentlemancer_core::finder::Enrichment::new(),
    }
}

/// A single Crypt `proj` holding six Idle Cards — taller than any viewport these tests use, so
/// scrolling and the "… n more" leftover line are both reachable.
struct TallScene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl TallScene {
    fn new() -> Self {
        let cards: Vec<Card> = (0..6)
            .map(|index| Card {
                id: claude(&format!("s-{index}")),
                state: CardState::Idle,
                reason: StateReason::SignalsAgree,
                cause: None,
                pane: None,
                agent: None,
                title: format!("card {index}"),
                folder: PathBuf::from(PROJ),
                worktree: None,
                shadowrealm: false,
                detached: false,
                contested: None,
                lineage: agentlemancer_core::domain::CardLineage::default(),
            })
            .collect();
        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: vec![Crypt {
                    id: group_id(PROJ),
                    title: "proj".to_owned(),
                    cards: cards.iter().map(|card| card.id.clone()).collect(),
                    kind: agentlemancer_core::domain::CryptKind::Folder,
                    hidden: false,
                    chambers: Vec::new(),
                }],
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::new(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![group_id(PROJ)],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: std::collections::BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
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
    ui.select(selection);
    ui
}

// ---- list: hit-testing --------------------------------------------------------------------
//
// Arc 7 (ADR-0025, ruling D3): the five tests that pinned "a plain left click on a Card Jumps"
// were deleted here by the operator in the arc's launch commit — a left click then selected and
// ARMED the Card, and `tests/sidebar_arming.rs` is their replacement. Arc 17 (`ADR-0035` Y4):
// a left click on an unselected Card only selects it; a click on the selected Card
// arms it, and a click on the armed Card Jumps. Every other gesture's pin below is unchanged.

#[test]
fn a_click_on_a_headers_arrow_or_the_cell_after_it_selects_and_toggles_it_absolutely() {
    // REWRITTEN (Arc 18, Q4; was `a_click_on_a_group_header_selects_and_toggles_it_
    // absolutely`): the toggle moved to the arrow's zone — the arrow's cell and the cell after
    // it — and keeps its claim there: absolute, and the header is selected. `proj`'s header is
    // row 4, below the `WORKING` section (row 0 its passive header, row 1 the live Card's
    // attention row, row 2 the gap, row 3 the divider — `ADR-0035`, `ADR-0051`).
    let fixture = Fixture::new();
    for column in [0, 1] {
        let mut ui = UiState::new();

        let outcome = handle_mouse(left_click(column, 4), &mut ui, &fixture.view(), 40, 21);

        assert_eq!(
            intent(&outcome),
            &Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
            "column {column}: proj was expanded, so the click asks to collapse it"
        );
        assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
    }
}

#[test]
fn a_click_elsewhere_on_a_header_only_selects_it() {
    // `ADR-0037`: a plain click on a project header elsewhere than its arrow only selects it;
    // `enter` and `space` still toggle it.
    let fixture = Fixture::new();
    for column in [2, 5, 39] {
        let mut ui = UiState::new();

        let outcome = handle_mouse(left_click(column, 4), &mut ui, &fixture.view(), 40, 21);

        assert_eq!(outcome, KeyOutcome::Handled, "column {column}");
        assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
    }
}

#[test]
fn a_click_on_an_already_collapsed_headers_arrow_asks_to_expand_it() {
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let mut ui = UiState::new();
    // rows (`ADR-0035`, one line each): 0 Section(Working)  1 Attention(live)  2 gap  3 Divider
    //       4 Header(proj, collapsed)  5 Header(scratch)  6 Card(idle)

    let outcome = handle_mouse(left_click(0, 4), &mut ui, &fixture.view(), 40, 21);

    assert_eq!(
        intent(&outcome),
        &Intent::SetFold {
            fold: Fold::Crypt(group_id(PROJ)),
            folded: false,
        }
    );
}

#[test]
fn a_collapsed_groups_cards_are_not_hit_at_all() {
    // With `proj` collapsed its quiet Cards contribute no rows, so the row a click on "dead"
    // would have hit (row 5, in the expanded fixture) now belongs to whatever comes next — never
    // a Card the sidebar is not showing (a click must never lie about what it hit).
    // REWRITTEN (Arc 18): a click off the arrow only selects a header now, so the
    // claim is read from the selection.
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let mut ui = UiState::new();

    let outcome = handle_mouse(left_click(5, 5), &mut ui, &fixture.view(), 40, 21);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Crypt(group_id(SCRATCH))),
        "row 5 is now the scratch header, not the proj Card collapsing hid"
    );
}

/// [`Fixture::with_chambers`] with the Dead Card folded behind the live one (closed) — the live
/// Card's agent row draws a Lineage arrow, and `proj-fix`, whose only agent is that folded
/// ancestor, has nothing to draw under it and so no arrow.
fn with_lineage() -> Fixture {
    let mut fixture = Fixture::with_chambers();
    for card in &mut fixture.derived.cards {
        if card.id == claude("s-live") {
            card.lineage.folded = vec![opencode("s-dead")];
        }
        if card.id == opencode("s-dead") {
            card.lineage.superseded = true;
        }
    }
    fixture
}

#[test]
fn a_click_on_a_worktree_rows_arrow_or_the_cell_after_it_folds_it_and_the_rest_selects() {
    // Arc 18, Q4. With the worktree rows observed: 0 WORKING, 1 the live Card's
    // attention row, 2 the gap (`ADR-0051`), 3 the divider, 4 `proj`, 5 `⌂ main`, 6 the live agent
    // row, 7 `ψ proj-fix`, 8 the Dead agent row, 9 `scratch`… The worktree row's arrow is column 1.
    let fixture = Fixture::with_chambers();
    for column in [1, 2] {
        let mut ui = UiState::new();
        let outcome = handle_mouse(left_click(column, 7), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(
            intent(&outcome),
            &Intent::SetFold {
                fold: Fold::Chamber(ChamberId::new(PathBuf::from(PROJ_FIX))),
                folded: true,
            },
            "column {column}"
        );
        assert_eq!(
            ui.selection(),
            Some(&Selection::Chamber(ChamberId::new(PathBuf::from(PROJ_FIX)))),
            "column {column}: the row is selected"
        );
        assert_eq!(ui.armed(), None, "column {column}: never armed");
    }
    for column in [0, 3, 10] {
        let mut ui = UiState::new();
        let outcome = handle_mouse(left_click(column, 7), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(
            outcome,
            KeyOutcome::Handled,
            "column {column}: only selects"
        );
        assert_eq!(
            ui.selection(),
            Some(&Selection::Chamber(ChamberId::new(PathBuf::from(PROJ_FIX))))
        );
    }
}

#[test]
fn a_worktree_with_nothing_under_it_has_no_arrow_to_click() {
    // `proj-fix`'s only agent is folded behind the live Card: no agent row would be drawn under
    // it, so it has no arrow and its arrow's cells only select it.
    let fixture = with_lineage();
    let mut ui = UiState::new();
    let outcome = handle_mouse(left_click(1, 7), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Chamber(ChamberId::new(PathBuf::from(PROJ_FIX))))
    );
}

#[test]
fn a_click_on_an_agent_rows_lineage_arrow_toggles_it_and_never_arms() {
    // The live Card's agent row is row 6; its Lineage arrow is column 3 (R4), the zone
    // columns 3 and 4. Even on the already-selected row a click there folds and never arms.
    let fixture = with_lineage();
    for column in [3, 4] {
        for preselected in [false, true] {
            let mut ui = UiState::new();
            if preselected {
                ui.select(Selection::Card(claude("s-live")));
            }
            let outcome = handle_mouse(left_click(column, 6), &mut ui, &fixture.view(), 40, 21);
            assert_eq!(
                intent(&outcome),
                &Intent::SetFold {
                    fold: Fold::Lineage(claude("s-live")),
                    folded: false,
                },
                "column {column}, preselected {preselected}"
            );
            assert_eq!(ui.selection(), Some(&Selection::Card(claude("s-live"))));
            assert_eq!(ui.armed(), None, "an arrow click never arms");
        }
    }
    let mut ui = UiState::new();
    let outcome = handle_mouse(left_click(8, 6), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "the rest of the row selects, as before"
    );
    assert_eq!(ui.selection(), Some(&Selection::Card(claude("s-live"))));
}

/// Draws `fixture` for `ui` at 40×21 through `render::draw_in`, the shell's drawing seam, and
/// returns the frame it drew with the buffer it drew into — what a click queued behind that
/// frame is resolved against ([`agentlemancer_ui::handle_mouse_as_drawn`]).
fn draw_as_shell(
    fixture: &Fixture,
    ui: &UiState,
) -> (agentlemancer_ui::render::FrameLayout, Buffer) {
    let mut terminal = match Terminal::new(TestBackend::new(40, 21)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    let mut drawn = None;
    if let Err(error) = terminal.draw(|frame| {
        let area = frame.area();
        drawn = Some(agentlemancer_ui::render::draw_in(
            frame,
            area,
            &fixture.view(),
            ui,
        ));
    }) {
        panic!("draw failed: {error}");
    }
    let Some(drawn) = drawn else {
        panic!("draw_in returned no frame");
    };
    (drawn, terminal.backend().buffer().clone())
}

/// The line and column of the fold arrow (`▸`/`▾`) drawn among the first `lead` cells of the
/// line that reads `text` — read off the buffer, where the user sees it.
fn arrow_drawn(buffer: &Buffer, text: &str, lead: u16) -> (u16, u16) {
    for y in 0..buffer.area.height {
        if !line_at(buffer, 40, y).contains(text) {
            continue;
        }
        let arrow = (0..lead).find(|&x| {
            buffer
                .cell((x, y))
                .is_some_and(|cell| matches!(cell.symbol(), "▸" | "▾"))
        });
        if let Some(x) = arrow {
            return (y, x);
        }
    }
    panic!("no fold arrow is drawn on a line reading {text:?}");
}

#[test]
fn a_click_on_a_shaking_agent_rows_visible_arrow_or_the_cell_after_it_folds_and_never_arms() {
    // s4-fold F-1 (Q4): the zone is where the arrow is drawn, a refusal shake
    // included. The live Busy head, selected as its agent row, with its Dead ancestor folded; a
    // shake on frame 0 pushes its row one column right. The frame is drawn through `draw_in` and
    // the click resolved through `handle_mouse_as_drawn`, as the shell does.
    let fixture = with_lineage();
    let live = claude("s-live");
    for shaken in [false, true] {
        for armed in [false, true] {
            let mut drawn_ui = selected(Selection::Card(live.clone()));
            if armed {
                drawn_ui.arm(
                    agentlemancer_ui::ArmedSubject::Card(live.clone()),
                    "refactor the parser",
                    &[],
                );
            }
            if shaken {
                drawn_ui.start_shake(live.clone());
            }
            let (drawn, buffer) = draw_as_shell(&fixture, &drawn_ui);
            let (row, arrow) = arrow_drawn(&buffer, "refactor the parser", 7);
            let case = format!("shaken {shaken}, armed {armed}, arrow drawn at {arrow}");
            assert_eq!(arrow, if shaken { 4 } else { 3 }, "{case}");
            for column in [arrow, arrow + 1] {
                let mut ui = drawn_ui.clone();
                let outcome = handle_mouse_as_drawn(
                    left_click(column, row),
                    &mut ui,
                    &fixture.view(),
                    &drawn,
                    &drawn_ui,
                );
                assert_eq!(
                    outcome,
                    KeyOutcome::Act(Intent::SetFold {
                        fold: Fold::Lineage(live.clone()),
                        folded: false,
                    }),
                    "{case}, column {column}: the visible arrow's zone folds, never a Jump"
                );
                assert_eq!(
                    ui.selection(),
                    Some(&Selection::Card(live.clone())),
                    "{case}, column {column}"
                );
                assert_eq!(ui.armed(), None, "{case}, column {column}: never armed");
            }
            // Off the visible zone — the cell before the arrow (the unshaken arrow's own cell
            // while shaking) and the glyph two cells after it — a click on the selected row keeps
            // its ordinary meaning: it arms the row, or Jumps to the armed one (`ADR-0035` Y4).
            for column in [arrow - 1, arrow + 2] {
                let mut ui = drawn_ui.clone();
                let outcome = handle_mouse_as_drawn(
                    left_click(column, row),
                    &mut ui,
                    &fixture.view(),
                    &drawn,
                    &drawn_ui,
                );
                if armed {
                    assert_eq!(
                        outcome,
                        KeyOutcome::Act(Intent::Jump { card: live.clone() }),
                        "{case}, column {column}"
                    );
                } else {
                    assert_eq!(outcome, KeyOutcome::Handled, "{case}, column {column}");
                    assert!(ui.armed().is_some(), "{case}, column {column}: armed");
                }
            }
        }
    }
}

#[test]
fn a_fold_click_queued_behind_a_frame_is_ignored_once_an_overlay_has_opened() {
    // s4-fold-r2 F-1: a click lands on the frame that was drawn; if `?` opened Help after that
    // frame, the drawn fold arrow is no longer what the user sees, so the queued click is
    // `Ignored` — no fold intent behind the overlay, nothing about the UI changed.
    let fixture = with_lineage();
    let live = claude("s-live");
    let drawn_ui = selected(Selection::Card(live.clone()));
    let (drawn, buffer) = draw_as_shell(&fixture, &drawn_ui);
    let (row, arrow) = arrow_drawn(&buffer, "refactor the parser", 7);
    // Control: on the frame as drawn, the same click folds.
    let mut bare = drawn_ui.clone();
    assert_eq!(
        handle_mouse_as_drawn(
            left_click(arrow, row),
            &mut bare,
            &fixture.view(),
            &drawn,
            &drawn_ui,
        ),
        KeyOutcome::Act(Intent::SetFold {
            fold: Fold::Lineage(live),
            folded: false,
        })
    );
    for column in [arrow, arrow + 1] {
        let mut ui = drawn_ui.clone();
        let opened = handle_key(
            agentlemancer_ui::KeyEvent::new(
                KeyCode::Char('?'),
                agentlemancer_ui::KeyModifiers::NONE,
            ),
            &mut ui,
            &fixture.view(),
        );
        assert_eq!(opened, KeyOutcome::Handled, "`?` opens Help");
        let behind = ui.clone();
        assert_ne!(behind.overlay(), drawn_ui.overlay(), "Help is open");
        let outcome = handle_mouse_as_drawn(
            left_click(column, row),
            &mut ui,
            &fixture.view(),
            &drawn,
            &drawn_ui,
        );
        assert_eq!(
            outcome,
            KeyOutcome::Ignored,
            "column {column}: no fold intent behind Help"
        );
        assert_eq!(
            ui, behind,
            "column {column}: nothing changed, Help still open"
        );
    }
}

#[test]
fn a_click_on_a_shaking_headers_visible_arrow_or_the_cell_after_it_folds_it() {
    // s4-fold F-1 (Q4): a refused `h` shakes `proj`'s header one column right on
    // frame 0, arrow and all; the zone follows the arrow drawn. Drawn through `draw_in`, clicked
    // through `handle_mouse_as_drawn`, initially armed or not.
    let fixture = Fixture::new();
    for shaken in [false, true] {
        for armed in [false, true] {
            let mut drawn_ui = UiState::new();
            if armed {
                drawn_ui.arm(
                    agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
                    "refactor the parser",
                    &[],
                );
            }
            if shaken {
                drawn_ui.start_header_shake(group_id(PROJ));
            }
            let (drawn, buffer) = draw_as_shell(&fixture, &drawn_ui);
            let (row, arrow) = arrow_drawn(&buffer, "proj❯", 3);
            let case = format!("shaken {shaken}, armed {armed}, arrow drawn at {arrow}");
            assert_eq!(arrow, u16::from(shaken), "{case}");
            for column in [arrow, arrow + 1] {
                let mut ui = drawn_ui.clone();
                let outcome = handle_mouse_as_drawn(
                    left_click(column, row),
                    &mut ui,
                    &fixture.view(),
                    &drawn,
                    &drawn_ui,
                );
                assert_eq!(
                    outcome,
                    KeyOutcome::Act(Intent::SetFold {
                        fold: Fold::Crypt(group_id(PROJ)),
                        folded: true,
                    }),
                    "{case}, column {column}"
                );
                assert_eq!(
                    ui.selection(),
                    Some(&Selection::Crypt(group_id(PROJ))),
                    "{case}, column {column}"
                );
                assert_eq!(ui.armed(), None, "{case}, column {column}: never armed");
            }
            if armed {
                continue;
            }
            // Off the visible zone a click on the header only selects it (`ADR-0037`) — the
            // unshaken arrow's own cell included while it shakes.
            let outside = if shaken { vec![0, 3] } else { vec![2] };
            for column in outside {
                let mut ui = drawn_ui.clone();
                let outcome = handle_mouse_as_drawn(
                    left_click(column, row),
                    &mut ui,
                    &fixture.view(),
                    &drawn,
                    &drawn_ui,
                );
                assert_eq!(outcome, KeyOutcome::Handled, "{case}, column {column}");
                assert_eq!(
                    ui.selection(),
                    Some(&Selection::Crypt(group_id(PROJ))),
                    "{case}, column {column}"
                );
            }
        }
    }
}

/// Clicks the fold arrow `fixture` draws on the line reading `text` (among its first `lead`
/// cells), and separately the cell after it, twice against the ONE frame drawn — with `plan`'s
/// `SaveTracking` for the first request adopted in between, as the shell adopts it, and no
/// redraw — and checks both clicks state the same absolute request: `fold` set to `folded`.
fn assert_a_queued_second_click_restates_the_drawn_fold(
    fixture: &mut Fixture,
    text: &str,
    lead: u16,
    fold: &Fold,
    folded: bool,
) {
    let drawn_ui = UiState::new();
    let (drawn, buffer) = draw_as_shell(fixture, &drawn_ui);
    let (row, arrow) = arrow_drawn(&buffer, text, lead);
    let before = fixture.tracking.clone();
    let wanted = KeyOutcome::Act(Intent::SetFold {
        fold: fold.clone(),
        folded,
    });
    for column in [arrow, arrow + 1] {
        let case = format!("{text:?}, column {column}");
        fixture.tracking = before.clone();
        let mut ui = drawn_ui.clone();
        let first = handle_mouse_as_drawn(
            left_click(column, row),
            &mut ui,
            &fixture.view(),
            &drawn,
            &drawn_ui,
        );
        assert_eq!(first, wanted, "{case}: the drawn arrow's request");
        let saved = match plan(
            intent(&first).clone(),
            &fixture.derived,
            &fixture.tracking,
            &no_facts(),
        ) {
            Planned::Do(Command::SaveTracking(saved), rest) if rest.is_empty() => saved,
            other => panic!("{case}: expected one SaveTracking, got {other:?}"),
        };
        assert_eq!(saved.is_folded(fold), folded, "{case}: the fold was saved");
        // Adopted as the shell adopts it; the frame the click lands on is the one drawn before.
        fixture.tracking = saved;
        let second = handle_mouse_as_drawn(
            left_click(column, row),
            &mut ui,
            &fixture.view(),
            &drawn,
            &drawn_ui,
        );
        assert_eq!(
            second, wanted,
            "{case}: the same drawn arrow states the same absolute fold, never its reverse"
        );
        // Already satisfied: Rule F refuses it as unchanged rather than flipping it back.
        match plan(
            intent(&second).clone(),
            &fixture.derived,
            &fixture.tracking,
            &no_facts(),
        ) {
            Planned::Refuse(refusal) => assert_eq!(
                refusal.reason,
                RefusalReason::FoldUnchanged {
                    fold: fold.clone(),
                    folded,
                },
                "{case}"
            ),
            other => panic!("{case}: expected FoldUnchanged, got {other:?}"),
        }
    }
}

/// The facts `plan` reads for an `Intent` that concerns no folder — none, for `SetFold`.
fn no_facts() -> PlanFacts {
    PlanFacts {
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        target: None,
        chamber_of: BTreeMap::new(),
        own_pane: OwnPaneFact::NotInWezterm,
    }
}

// s4-fold-r3 F-1 (`folded` is absolute, computed from the `TrackingState` the UI
// drew): a click queued behind the first one's adopted `SaveTracking`, with no draw between,
// lands on the same drawn arrow and asks for the same fold — Rule F then refuses it as
// unchanged — never the reverse, which would undo the user's fold. One test per fold kind.

#[test]
fn a_second_worktree_arrow_click_queued_against_the_same_frame_restates_its_fold() {
    assert_a_queued_second_click_restates_the_drawn_fold(
        &mut Fixture::with_chambers(),
        "proj-fix",
        3,
        &Fold::Chamber(ChamberId::new(PathBuf::from(PROJ_FIX))),
        true,
    );
}

#[test]
fn a_second_header_arrow_click_queued_against_the_same_frame_restates_its_fold() {
    assert_a_queued_second_click_restates_the_drawn_fold(
        &mut Fixture::with_chambers(),
        "proj❯",
        3,
        &Fold::Crypt(group_id(PROJ)),
        true,
    );
}

#[test]
fn a_second_lineage_arrow_click_queued_against_the_same_frame_restates_its_fold() {
    assert_a_queued_second_click_restates_the_drawn_fold(
        &mut with_lineage(),
        "refactor the parser",
        7,
        &Fold::Lineage(claude("s-live")),
        false,
    );
}

#[test]
fn a_queued_arrow_click_is_ignored_once_its_row_no_longer_draws_that_arrow() {
    // s4-fold-r3 F-1: the queued click asks for what the drawn arrow showed, but only while the
    // row still has that arrow. Drawn as `with_chambers` (`proj-fix` has its Dead agent under
    // it) and clicked once that agent is folded behind the live one (`with_lineage`: nothing
    // under `proj-fix`, so no arrow); and the reverse for the live agent row's Lineage arrow,
    // drawn while it had a folded ancestor and clicked once it has none.
    let cases = [
        (Fixture::with_chambers(), with_lineage(), "proj-fix", 3),
        (
            with_lineage(),
            Fixture::with_chambers(),
            "refactor the parser",
            7,
        ),
    ];
    for (drawn_from, now, text, lead) in cases {
        let drawn_ui = UiState::new();
        let (drawn, buffer) = draw_as_shell(&drawn_from, &drawn_ui);
        let (row, arrow) = arrow_drawn(&buffer, text, lead);
        for column in [arrow, arrow + 1] {
            let mut ui = drawn_ui.clone();
            let outcome = handle_mouse_as_drawn(
                left_click(column, row),
                &mut ui,
                &now.view(),
                &drawn,
                &drawn_ui,
            );
            assert_eq!(
                outcome,
                KeyOutcome::Ignored,
                "{text:?}, column {column}: no arrow to click any more"
            );
            assert_eq!(ui, drawn_ui, "{text:?}, column {column}: nothing changed");
        }
    }
}

#[test]
fn a_click_below_the_last_row_is_ignored() {
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let mut ui = UiState::new();
    // REWRITTEN (Arc 17, `ADR-0035`): rows are one line now, so there are only 7
    // lines of content (the section header, the live Card's attention row, the gap before the
    // divider — Arc 20 slice 4, `ADR-0051` — the divider, 2 headers, the Idle Card's quiet row);
    // row 7, right below the last row, is empty space above the footer, not a row.
    let outcome = handle_mouse(left_click(5, 7), &mut ui, &fixture.view(), 40, 21);

    assert_eq!(outcome, KeyOutcome::Ignored);
    assert_eq!(ui.selection(), None);
}

#[test]
fn a_click_on_the_footer_row_is_ignored() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    // height 21 => content rows are 0..=19, row 20 is the always-drawn footer (badge included).
    let outcome = handle_mouse(left_click(5, 20), &mut ui, &fixture.view(), 40, 21);

    assert_eq!(outcome, KeyOutcome::Ignored);
    assert_eq!(ui.selection(), None);
}

#[test]
fn a_tall_flash_grows_the_ignored_footer_zone_and_shrinks_hittable_rows_to_match() {
    // Fix 2's own contract: the footer wraps rather than staying one line, and the row math the
    // click resolves against must shrink by exactly as much as `draw` shrinks the list viewport
    // by — both go through the same `render::footer_lines` call, so they cannot disagree.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    ui.report(ActionOutcome::Refused(Refusal {
        refused: Intent::Jump {
            card: claude("ba876877-6041-4b2e-9c3a-1234567890ab"),
        },
        reason: RefusalReason::CardIsDead {
            card: claude("ba876877-6041-4b2e-9c3a-1234567890ab"),
            title: String::new(),
        },
    }));
    let footer_height = agentlemancer_ui::render::footer_lines(&fixture.view(), &ui, 40).len();
    assert!(
        (2..=3).contains(&footer_height),
        "test setup: this refusal must actually need more than one line to be worth testing: \
         got {footer_height}"
    );

    // height 21 => with a one-line footer, row 19 used to be well inside the empty space above
    // it and row 20 was the footer. With this taller footer, both rows now belong to it.
    for row in [u16::try_from(21 - footer_height).unwrap_or(0), 20] {
        let mut clicked = ui.clone();
        let outcome = handle_mouse(left_click(5, row), &mut clicked, &fixture.view(), 40, 21);
        assert_eq!(
            outcome,
            KeyOutcome::Ignored,
            "row {row} is inside the {footer_height}-line footer and must name no row"
        );
        assert_eq!(
            clicked.selection(),
            None,
            "row {row}: nothing was selected — the footer is text, not a phantom row"
        );
    }

    // A row that is genuinely still content (the "proj" header, row 4 below the `WORKING`
    // section) must be unaffected by any of this — the shrink only ever removes rows from the
    // bottom.
    let mut still_clickable = ui.clone();
    let outcome = handle_mouse(
        left_click(0, 4),
        &mut still_clickable,
        &fixture.view(),
        40,
        21,
    );
    assert_eq!(
        intent(&outcome),
        &Intent::SetFold {
            fold: Fold::Crypt(group_id(PROJ)),
            folded: true,
        },
        "row 4 is still the proj header (its arrow), unaffected by the taller footer below it"
    );
}

#[test]
fn an_out_of_bounds_click_is_ignored() {
    let fixture = Fixture::new();

    for (width, height, column, row) in [
        (40, 21, 40, 5),
        (40, 21, 5, 21),
        (0, 21, 0, 0),
        (40, 0, 0, 0),
    ] {
        let mut ui = UiState::new();
        let outcome = handle_mouse(
            left_click(column, row),
            &mut ui,
            &fixture.view(),
            width,
            height,
        );
        assert_eq!(
            outcome,
            KeyOutcome::Ignored,
            "width {width} height {height} column {column} row {row}"
        );
    }
}

#[test]
fn a_click_on_the_more_indicator_line_is_ignored() {
    // A viewport too short to show the selected header's next row and the rows after it draws
    // "… n more" instead — that line names no row and must not be clickable.
    let scene = TallScene::new();
    let mut ui = selected(Selection::Crypt(group_id(PROJ)));
    // height 3 => content height 2: the header (1 line) fits, and because rows follow it the
    // viewport keeps its last line for the count (`ADR-0035`), so row 1 (content-relative) is
    // the "… 6 more" line rather than card 0.
    let outcome = handle_mouse(left_click(5, 1), &mut ui, &scene.view(), 40, 3);

    assert_eq!(outcome, KeyOutcome::Ignored);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
}

/// A left click at `row` of a `height`-tall [`TallScene`] whose selection is `from` — each
/// probe starts from a fresh selection so it resolves against the viewport that selection
/// scrolls to.
fn click_scrolled(scene: &TallScene, from: &str, row: u16, height: u16) -> (KeyOutcome, UiState) {
    let mut ui = selected(Selection::Card(claude(from)));
    let outcome = handle_mouse(left_click(5, row), &mut ui, &scene.view(), 40, height);
    (outcome, ui)
}

/// The click selected exactly `session` and armed nothing (`ADR-0035` Y4: a left click on an
/// unselected Card only selects it).
fn assert_selected_only(clicked: &(KeyOutcome, UiState), session: &str, why: &str) {
    let (outcome, ui) = clicked;
    assert_eq!(outcome, &KeyOutcome::Handled, "{why}");
    assert!(ui.armed().is_none(), "{why}");
    assert_eq!(
        ui.selection(),
        Some(&Selection::Card(claude(session))),
        "{why}"
    );
}

/// The click armed and selected exactly `session` (`ADR-0035` Y4: a left click on the selected
/// Card arms it rather than Jumps).
fn assert_armed(clicked: &(KeyOutcome, UiState), session: &str, why: &str) {
    let (outcome, ui) = clicked;
    assert_eq!(outcome, &KeyOutcome::Handled, "{why}");
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&claude(session)),
        "{why}"
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Card(claude(session))),
        "{why}"
    );
}

#[test]
fn hit_testing_follows_the_scrolled_viewport_not_the_full_row_list() {
    // REWRITTEN (Arc 17, `ADR-0035`): rows are one line with no blank separator, and
    // the viewport keeps its last line for "… n more" whenever rows follow it. A click must
    // resolve against what is actually on screen, not against row 0 of the unscrolled list.
    // EDITED (Arc 17, `ADR-0035` Y4): a click on another Card only selects it; a click
    // on the Card that is already the selection arms it — either answer names the Card drawn there.
    let scene = TallScene::new();

    // height 5 => content height 4. Selecting card 3 scrolls (`first_visible_row`) to card 1
    // (row 0), card 2 (row 1), card 3 (row 2), with rows still below, so row 3 is the reserved
    // "… 2 more" line.
    assert_selected_only(
        &click_scrolled(&scene, "s-3", 0, 5),
        "s-1",
        "row 0 of the viewport is card 1, not the Group header",
    );
    assert_armed(
        &click_scrolled(&scene, "s-3", 2, 5),
        "s-3",
        "row 2 is card 3",
    );
    let (count_line, ui) = click_scrolled(&scene, "s-3", 3, 5);
    assert_eq!(
        count_line,
        KeyOutcome::Ignored,
        "row 3 is the reserved count line, not card 4 behind it"
    );
    assert_eq!(ui.selection(), Some(&Selection::Card(claude("s-3"))));

    // height 6 => content height 5. Selecting the last Card scrolls to cards 1-5: no row
    // follows the viewport, so the last row may use the last line.
    assert_selected_only(
        &click_scrolled(&scene, "s-5", 0, 6),
        "s-1",
        "row 0 of the viewport is card 1, not card 0 or the Group header",
    );
    assert_armed(
        &click_scrolled(&scene, "s-5", 4, 6),
        "s-5",
        "the viewport's last line is card 5",
    );
}

// ---- list: wheel ----------------------------------------------------------------------------

#[test]
fn the_wheel_moves_the_selection_like_j_and_k() {
    // REWRITTEN (Arc 17, `ADR-0035`), EDITED (Arc 18 slice 3, `ADR-0037` C1): the row
    // below `proj`'s header is the Busy Card's agent row (was the Dead Card's quiet row, when
    // Busy was listed in `WORKING` only).
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Crypt(group_id(PROJ)));

    let down = handle_mouse(scroll_down(3), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(down, KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Card(claude("s-live"))));

    let up = handle_mouse(scroll_up(3), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(up, KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
}

#[test]
fn the_wheel_clamps_at_either_end_rather_than_wrapping() {
    // Rewritten for `ADR-0031`: the top selectable row is the `WORKING`
    // section's Card; only the passive section header sits above it.
    let fixture = Fixture::new();

    let top_row = Selection::Attention(claude("s-live"), Section::Working);
    let mut at_top = selected(top_row.clone());
    let up = handle_mouse(scroll_up(0), &mut at_top, &fixture.view(), 40, 21);
    assert_eq!(up, KeyOutcome::Ignored);
    assert_eq!(at_top.selection(), Some(&top_row));

    let mut at_bottom = selected(Selection::Card(claude("s-idle")));
    let down = handle_mouse(scroll_down(0), &mut at_bottom, &fixture.view(), 40, 21);
    assert_eq!(down, KeyOutcome::Ignored);
    assert_eq!(
        at_bottom.selection(),
        Some(&Selection::Card(claude("s-idle")))
    );
}

// ---- Catalog search overlay ------------------------------------------------------------------

/// Opens search the same way a keystroke would (`f`), so these tests exercise the same overlay
/// state `tests/keys.rs` does rather than one built by reaching into `UiState` directly.
fn opened_finder(fixture: &Fixture) -> UiState {
    let mut ui = UiState::new();
    let outcome = handle_key(
        agentlemancer_ui::KeyEvent::new(KeyCode::Char('f'), agentlemancer_ui::KeyModifiers::NONE),
        &mut ui,
        &fixture.view(),
    );
    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "test setup: 'f' must open search"
    );
    ui
}

#[test]
fn the_wheel_moves_the_catalog_selection() {
    let fixture = Fixture::new();
    let mut ui = opened_finder(&fixture);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude("s-live"))),
            scope: None,
        }
    );

    let down = handle_mouse(scroll_down(0), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(down, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(opencode("s-buried"))),
            scope: None,
        }
    );

    // Clamped, not wrapped, at the last match.
    let past_the_end = handle_mouse(scroll_down(0), &mut ui, &fixture.view(), 40, 21);
    assert_eq!(past_the_end, KeyOutcome::Ignored);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(opencode("s-buried"))),
            scope: None,
        }
    );
}

#[test]
fn a_click_on_a_catalog_row_selects_that_match() {
    let fixture = Fixture::new();
    let mut ui = opened_finder(&fixture);

    // The same body layout `draw_finder` draws into, so this test cannot drift from the real
    // one even if the overlay's chrome table changes. Each Finder card is two lines
    // (`crate::render::finder_rows`), so match `index` starts at body-relative offset
    // `1 + 2 * index` — offset `0` is always the query line.
    let content_height = 10_u16;
    let (body, _keys_row) = overlay_layout(Rect::new(0, 0, 40, content_height));
    let match_row = |index: u16| body.y + 1 + 2 * index;

    let outcome = handle_mouse(
        left_click(5, match_row(1)),
        &mut ui,
        &fixture.view(),
        40,
        content_height + 1,
    );

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(opencode("s-buried"))),
            scope: None,
        }
    );
}

#[test]
fn a_click_on_the_query_line_or_past_the_matches_is_ignored() {
    let fixture = Fixture::new();
    let content_height = 10_u16;
    let (body, _keys_row) = overlay_layout(Rect::new(0, 0, 40, content_height));
    let match_row = |index: u16| body.y + 1 + 2 * index;

    // `match_row(0)` is the query line's own row is `body.y` itself; `match_row(2)` is one past
    // the last of the two matches (`s-live`, `s-buried`) — no third card to land on.
    for row in [body.y, match_row(2)] {
        let mut ui = opened_finder(&fixture);
        let outcome = handle_mouse(
            left_click(5, row),
            &mut ui,
            &fixture.view(),
            40,
            content_height + 1,
        );

        assert_eq!(outcome, KeyOutcome::Ignored, "row {row}");
        assert_eq!(
            ui.overlay(),
            &Overlay::Finder {
                query: String::new(),
                selected: Some(FinderPick::Session(claude("s-live"))),
                scope: None,
            },
            "row {row}: the selection must not move on an ignored click"
        );
    }
}

#[test]
fn clicking_the_finders_close_button_closes_it_scoped_and_unscoped_at_cols_30_and_40() {
    // The ✕ at the top-right of the Finder's own title line (`draw_finder_title`) is the mouse's
    // own path to what a bare `esc` already does — routed in `click_finder` before any card
    // hit-testing, from the exact column `finder_close_at` would resolve to (pinned directly
    // against `draw_finder_title` in `tests/render.rs`; this pins the end-to-end `handle_mouse`
    // routing instead). Checked at both --cols 30 (`MIN_WIDTH`) and 40, scoped and unscoped — the
    // button must work identically either way, never a dead zone and never a ghost target.
    for width in [30_u16, 40] {
        for scoped in [false, true] {
            let fixture = Fixture::new();
            let mut ui = UiState::new();
            let key = if scoped {
                ui.select(Selection::Crypt(group_id(PROJ)));
                KeyCode::Char('F')
            } else {
                KeyCode::Char('f')
            };
            let opened = handle_key(
                agentlemancer_ui::KeyEvent::new(key, agentlemancer_ui::KeyModifiers::NONE),
                &mut ui,
                &fixture.view(),
            );
            assert_eq!(opened, KeyOutcome::Handled, "scoped={scoped} width={width}");

            let mut terminal = match Terminal::new(TestBackend::new(width, 21)) {
                Ok(terminal) => terminal,
                Err(error) => panic!("could not build a test terminal: {error}"),
            };
            if let Err(error) = terminal.draw(|frame| draw(frame, &fixture.view(), &ui)) {
                panic!("draw failed: {error}");
            }
            let buffer = terminal.backend().buffer();
            let Some(column) = (0..width).find(|&column| {
                buffer
                    .cell((column, 0))
                    .is_some_and(|cell| cell.symbol() == "✕")
            }) else {
                panic!("scoped={scoped} width={width}: the ✕ must be drawn on the title line");
            };

            // One column to the left of the button: the title line's own chrome, not a target.
            let mut untouched = ui.clone();
            let missed = handle_mouse(
                left_click(column - 1, 0),
                &mut untouched,
                &fixture.view(),
                width,
                21,
            );
            assert_eq!(
                missed,
                KeyOutcome::Ignored,
                "scoped={scoped} width={width}: one column left of the button must not close it"
            );
            assert!(
                matches!(untouched.overlay(), Overlay::Finder { .. }),
                "scoped={scoped} width={width}: an ignored click must leave the Finder open"
            );

            let outcome = handle_mouse(left_click(column, 0), &mut ui, &fixture.view(), width, 21);
            assert_eq!(
                outcome,
                KeyOutcome::Handled,
                "scoped={scoped} width={width}"
            );
            assert_eq!(
                ui.overlay(),
                &Overlay::None,
                "scoped={scoped} width={width}: the close button must close the Finder outright"
            );
        }
    }
}

// ---- overlays that bind no mouse -------------------------------------------------------------

/// Which key opens which of the three overlays this crate cannot reach with a click (Rename
/// needs a Card selected first; Summon needs a Crypt).
#[derive(Debug, Clone, Copy)]
enum OpenVia {
    Rename,
    Summon,
    Notices,
    PortalPicker,
}

fn open_overlay_via(fixture: &Fixture, via: OpenVia) -> UiState {
    let mut ui = match via {
        // Arc 17 (`ADR-0035`) made the Busy Card selectable only as its attention row; since
        // Arc 18 (`ADR-0037` C1) it has its agent row too, and Rename opens from either.
        OpenVia::Rename => selected(Selection::Attention(claude("s-live"), Section::Working)),
        OpenVia::Summon => selected(Selection::Crypt(group_id(PROJ))),
        OpenVia::Notices | OpenVia::PortalPicker => UiState::new(),
    };
    let key = match via {
        OpenVia::Rename => agentlemancer_ui::KeyEvent::new(
            KeyCode::Char('r'),
            agentlemancer_ui::KeyModifiers::NONE,
        ),
        OpenVia::Summon => agentlemancer_ui::KeyEvent::new(
            KeyCode::Char('s'),
            agentlemancer_ui::KeyModifiers::NONE,
        ),
        OpenVia::Notices => agentlemancer_ui::KeyEvent::new(
            KeyCode::Char('!'),
            agentlemancer_ui::KeyModifiers::NONE,
        ),
        OpenVia::PortalPicker => agentlemancer_ui::KeyEvent::new(
            KeyCode::Char('p'),
            agentlemancer_ui::KeyModifiers::NONE,
        ),
    };
    let outcome = handle_key(key, &mut ui, &fixture.view());
    assert_eq!(
        outcome,
        KeyOutcome::Handled,
        "test setup: {via:?} must open"
    );
    ui
}

#[test]
fn the_rename_summon_portal_picker_and_notices_overlays_bind_no_mouse() {
    // REWRITTEN (Arc 17, `ADR-0035`): Rename opens from the Busy Card's attention-row
    // selection — then `Selection::Card` of a Busy Card named no row, so `r` would never open;
    // since Arc 18 (`ADR-0037` C1) it names the Card's agent row, and the attention row is kept.
    let fixture = Fixture::new();

    for via in [
        OpenVia::Rename,
        OpenVia::Summon,
        OpenVia::Notices,
        OpenVia::PortalPicker,
    ] {
        let mut ui = open_overlay_via(&fixture, via);

        let click_outcome = handle_mouse(left_click(5, 4), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(click_outcome, KeyOutcome::Ignored, "{via:?} click");

        let wheel_outcome = handle_mouse(scroll_down(3), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(wheel_outcome, KeyOutcome::Ignored, "{via:?} wheel");
    }
}

// ---- the Call gestures (ADR-0004) ---------------------------------------------------------------

/// A right-button press at `(column, row)`.
fn right_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Right),
        column,
        row,
        modifiers: agentlemancer_ui::KeyModifiers::NONE,
    }
}

/// A left-button press with ctrl held — the gesture macOS sometimes synthesises into a right
/// click before any harness sees it, and sometimes does not.
fn ctrl_left_click(column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: agentlemancer_ui::KeyModifiers::CONTROL,
    }
}

#[test]
fn a_right_click_and_a_ctrl_left_click_both_call_a_living_card() {
    // REWRITTEN (Arc 17, `ADR-0035`): the Busy Card was listed only in `WORKING`, so
    // its one row was the attention row at row 1 (row 0 `WORKING 1`) — since Arc 18 (`ADR-0037`
    // C1) it also has its agent row under `proj` (row 4); the gesture is still made on the
    // attention row and selects it as that attention row. Both spellings are bound deliberately:
    // binding only one would make Call work on some machines and silently do nothing on others.
    for event in [right_click(5, 1), ctrl_left_click(5, 1)] {
        let fixture = Fixture::new();
        let mut ui = UiState::new();

        let outcome = handle_mouse(event, &mut ui, &fixture.view(), 40, 21);

        assert_eq!(
            outcome,
            KeyOutcome::Act(Intent::Call {
                card: claude("s-live"),
                placement: Placement::SplitRight,
            }),
            "{event:?}"
        );
        assert_eq!(
            ui.selection(),
            Some(&Selection::Attention(claude("s-live"), Section::Working)),
            "{event:?}: the gesture selects what it acts on, exactly as a left click does"
        );
    }
}

#[test]
fn a_right_click_on_a_dead_card_resurrects_it_here() {
    // REWRITTEN (Arc 17, `ADR-0035`): the Dead Card's quiet row is one line under its
    // observed `proj-fix` worktree row. EDITED (Arc 18 slice 3, `ADR-0037` C1): the Busy Card's
    // agent row now sits under `proj`'s main checkout, so `proj-fix` is row 6 and the Dead Card
    // row 7; EDITED (Arc 20 slice 4): the gap before the divider moves them to rows 7 and 8. Same
    // key, same place, different verb — the `c` rule, reached by mouse.
    for event in [right_click(5, 8), ctrl_left_click(5, 8)] {
        let fixture = Fixture::with_chambers();
        let mut ui = UiState::new();

        let outcome = handle_mouse(event, &mut ui, &fixture.view(), 40, 21);

        assert_eq!(
            outcome,
            KeyOutcome::Act(Intent::Resurrect {
                card: opencode("s-dead"),
                placement: Placement::SplitRight,
                confirmed: false,
            }),
            "{event:?}"
        );
    }
}

#[test]
fn a_right_click_on_the_armed_card_disarms_it_where_a_ctrl_left_click_still_calls() {
    // Arc 17 follow-up: right click on the **armed** row is the way back from an arming — it
    // disarms, leaves the row selected and emits nothing. ctrl+left on that same row is still
    // the Call (both lines of the grown row, rows 1-2), and a right click on any other row is too
    // (`a_right_click_and_a_ctrl_left_click_both_call_a_living_card`).
    let fixture = Fixture::new();
    let attention = Selection::Attention(claude("s-live"), Section::Working);
    for row in [1, 2] {
        let mut ui = selected(attention.clone());
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
            "refactor the parser",
            &[],
        );
        let outcome = handle_mouse(right_click(5, row), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(outcome, KeyOutcome::Handled, "row {row}");
        assert!(ui.armed().is_none(), "row {row}: disarmed");
        assert_eq!(
            ui.selection(),
            Some(&attention),
            "row {row}: still selected"
        );

        let mut ui = selected(attention.clone());
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
            "refactor the parser",
            &[],
        );
        let outcome = handle_mouse(ctrl_left_click(5, row), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(
            outcome,
            KeyOutcome::Act(Intent::Call {
                card: claude("s-live"),
                placement: Placement::SplitRight,
            }),
            "row {row}"
        );
    }
}

#[test]
fn a_right_click_on_a_group_header_does_nothing_rather_than_the_nearest_other_thing() {
    // A left click on a header toggles it; the Call gesture must not, because a header names no
    // Card and quietly doing something else is how a user learns to distrust their own mouse.
    // Row 4 is `proj`'s header, below the `WORKING` section, the gap and the divider.
    for event in [right_click(5, 4), ctrl_left_click(5, 4)] {
        let fixture = Fixture::new();
        let mut ui = UiState::new();
        let before = ui.clone();

        let outcome = handle_mouse(event, &mut ui, &fixture.view(), 40, 21);

        assert_eq!(outcome, KeyOutcome::Ignored, "{event:?}");
        assert_eq!(ui, before, "{event:?}: nothing was selected or toggled");
    }
}

// ---- where the strips were (`ADR-0035`, R8) ---------------------------------------------------
//
// Arc 17 removed the `b x` action strip and the Crypt header's `f` strip: no click buries,
// slays or opens a scoped Finder any more — those are their keys (`b`, `x`, `F`) and the detail
// pane's clickable actions. At 40×21 [`Fixture::new`] lays out as: row 0 `WORKING 1`, row 1
// the live Card's attention row, row 2 the gap before the divider (`ADR-0051`), row 3 the divider,
// row 4 `proj`'s header, row 5 the live Card's agent row (Arc 18 slice 3, `ADR-0037`), row 6 the
// Dead Card's quiet row, row 7 `scratch`'s header, row 8 the Idle Card's quiet row.

/// One row's cell symbols, blank-trimmed at the end — `tests/render.rs`'s own `rendered` helper,
/// but at the single-row granularity these tests need against a buffer they already drew.
fn line_at(buffer: &Buffer, width: u16, row: u16) -> String {
    (0..width)
        .map(|x| buffer.cell((x, row)).map_or(" ", Cell::symbol))
        .collect::<String>()
        .trim_end()
        .to_owned()
}

#[test]
fn clicking_the_strips_columns_on_the_title_line_does_not_bury_or_slay() {
    // REWRITTEN (Arc 17, R8): there is no strip on any line now. A click at the columns the
    // strip's `b` and `x` took — on the Dead Card's quiet row (row 6; EDITED Arc 18 slice 3: was
    // row 4, before the live Card's agent row above it; Arc 20 slice 4: the gap moved it down
    // one), with either button — is
    // an ordinary click on the row: a left click selects it (`ADR-0035` Y4: a first
    // click on an unselected Card only selects), a right click Resurrects here; never a Bury or a
    // Slay.
    let fixture = Fixture::new();
    for column in [37_u16, 39] {
        let mut ui = UiState::new();
        let outcome = handle_mouse(left_click(column, 6), &mut ui, &fixture.view(), 40, 21);
        assert_eq!(outcome, KeyOutcome::Handled, "column {column}");
        assert_eq!(
            ui.selection(),
            Some(&Selection::Card(opencode("s-dead"))),
            "column {column}"
        );
        assert!(ui.armed().is_none(), "column {column}");
        let mut ui = UiState::new();
        let outcome = handle_mouse(right_click(column, 6), &mut ui, &fixture.view(), 40, 21);
        assert!(
            !matches!(
                outcome,
                KeyOutcome::Act(Intent::Bury { .. } | Intent::Slay { .. })
            ),
            "column {column}: {outcome:?}"
        );
    }
}

#[test]
fn a_click_on_the_end_of_a_group_header_only_selects_it_and_never_opens_the_finder() {
    // REWRITTEN (Arc 17, R8; was `a_click_on_the_group_headers_f_strip_opens_the_finder_
    // scoped_to_it`): the header draws no `f` any more, so its last column is plain header —
    // never a scoped Finder (that is `shift+F`). REWRITTEN (Arc 18): off its arrow a
    // header click only selects it.
    let fixture = Fixture::new();
    let (width, height) = (40_u16, 21_u16);
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    let ui = UiState::new();
    if let Err(error) = terminal.draw(|frame| draw(frame, &fixture.view(), &ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    let row = 4_u16; // `proj`'s own header row, below the `WORKING` section, the gap and the divider
    let header = line_at(buffer, width, row);
    assert!(header.contains("proj"), "{header:?}");
    assert!(!header.ends_with(" f"), "no `f` strip is drawn: {header:?}");

    let mut ui = UiState::new();
    let outcome = handle_mouse(
        left_click(width - 1, row),
        &mut ui,
        &fixture.view(),
        width,
        height,
    );
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
    assert_eq!(
        ui.overlay(),
        &Overlay::None,
        "the header's last column must not open the Finder"
    );
}

/// A scene the Finder can search: `count` Catalog entries, all in `PROJ`, none Raised or Buried
/// — the sidebar itself is empty, because these tests are about the Finder's own scroll, not
/// about anything `Derived` carries.
struct FinderScene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl FinderScene {
    fn new(count: usize) -> Self {
        let entries: Vec<CatalogEntry> = (0..count)
            .map(|index| CatalogEntry {
                id: claude(&format!("s-{index}")),
                title: format!("card {index}"),
                alias: None,
                folder: PathBuf::from(PROJ),
                last_active: Some(Timestamp::new(1_700_000_000_000)),
                standing: None,
                superseded: false,
            })
            .collect();
        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts: Vec::new(),
                cards: Vec::new(),
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::new(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: Vec::new(),
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: std::collections::BTreeSet::new(),
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: CatalogView {
                entries,
                skipped: Vec::new(),
                refreshed_at: Some(Timestamp::new(1_700_000_000_000)),
                home: None,
                enrichment: agentlemancer_core::finder::Enrichment::new(),
            },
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

#[test]
fn a_click_on_a_scrolled_finder_card_selects_exactly_the_card_the_screen_shows() {
    // The regression this wave fixes: the click's Finder rows (now the frame's own
    // `finder_cards`) must scroll from the *same* `selected`
    // `draw_finder` scrolled from, or a click could land on a row the screen shows something else
    // at. Six cards, `↓` five times to select the last one (scrolling the viewport down), then a
    // click on whichever card is now on screen must select that card and no other.
    let scene = FinderScene::new(6);
    let view = scene.view();
    let mut ui = UiState::new();
    let opened = handle_key(
        agentlemancer_ui::KeyEvent::new(KeyCode::Char('f'), agentlemancer_ui::KeyModifiers::NONE),
        &mut ui,
        &view,
    );
    assert_eq!(opened, KeyOutcome::Handled);
    for _ in 0..5 {
        let stepped = handle_key(
            agentlemancer_ui::KeyEvent::new(KeyCode::Down, agentlemancer_ui::KeyModifiers::NONE),
            &mut ui,
            &view,
        );
        assert_eq!(stepped, KeyOutcome::Handled);
    }
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude("s-5"))),
            scope: None,
        },
        "test setup: the last card must be selected before the click"
    );

    // Tall enough to hold the query line plus two whole two-line cards (body height 5), so the
    // scrolled viewport shows the selected card *and* a neighbour to click instead.
    let (width, height) = (40_u16, 10_u16);
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, &view, &ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();

    // Find every visible card's own row by its title line, and click the one that is not
    // already selected — a click that merely re-selected the card `↓` already picked would not
    // prove the scroll and the click agree.
    let mut clicked = None;
    for row in 0..height {
        let line = line_at(buffer, width, row);
        // Line 1 is the title followed by the right-aligned age (e.g. "card 3           0s"), so
        // only the first whitespace-delimited token after "card " is the index.
        if let Some(rest) = line.strip_prefix("card ")
            && let Some(digits) = rest.split_whitespace().next()
            && let Ok(index) = digits.parse::<usize>()
            && index != 5
        {
            clicked = Some((row, index));
        }
    }
    let Some((row, index)) = clicked else {
        panic!("no other card is visible alongside the selected one to click instead");
    };

    let outcome = handle_mouse(left_click(5, row), &mut ui, &view, width, height);
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude(&format!("s-{index}")))),
            scope: None,
        },
        "the click must select exactly the card the screen showed at that row, {index}"
    );
}
