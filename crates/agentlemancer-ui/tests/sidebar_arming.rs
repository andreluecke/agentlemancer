//! A1-A8: deliberate sidebar arming by mouse and key, including its footer clause; A8 is a
//! worktree's arming (Arc 18).
#![expect(
    clippy::expect_used,
    reason = "acceptance fixtures fail immediately when terminal setup or required state is absent"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, HarnessKind,
    InertText, ListingProvenance, PaneId, SessionId, Standing, StateReason, TabId, TickId,
    Timestamp, TrackingState, TrackingStateParts, TreeKind, WindowId,
};
use agentlemancer_core::finder::Enrichment;
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::{Phrase, Words};
use agentlemancer_core::plan::{GoChoice, Intent, Refusal, RefusalReason};
use agentlemancer_core::ports::{PaneObservation, TtyName};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::spell::{SpellContext, SpellFolder, SpellName, SpellbookSnapshot};
use agentlemancer_ui::render::{LIST_CAP, MIN_WIDTH};
use agentlemancer_ui::theme::load::{ThemeChoice, theme};
use agentlemancer_ui::{
    ActionOutcome, ArmedSubject, CatalogEntry, CatalogView, CockpitFacts, Design, GlyphTier,
    Glyphs, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton, MouseEvent, MouseEventKind,
    Notice, NoticeScope, NoticeSeverity, Notices, Overlay, PaneFocus, PerState, RoleName, Section,
    Selection, SpellFooter, SpellbookState, StateSince, Structure, UiState, UiView, draw,
    handle_key, handle_mouse, key_help,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(session: &str, title: &str, state: CardState) -> Card {
    Card {
        id: card_id(session),
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: title.to_owned(),
        folder: PathBuf::from("/w/proj"),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn observed(id: u64, active: bool) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(id),
        window: WindowId::new(1),
        workspace: "default".to_owned(),
        cwd: Some(PathBuf::from("/w/proj")),
        tty: Some(TtyName::new(format!("/dev/ttys{id}"))),
        tab_title: None,
        is_active: active,
        pane_title: None,
        is_zoomed: false,
    }
}

struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    panes: Vec<PaneObservation>,
    since: StateSince,
}

impl Fixture {
    fn new(folded: bool) -> Self {
        let mut live = card("live", "refactor the parser", CardState::Busy);
        let mut dead = card("dead", "docs pass", CardState::Dead);
        if folded {
            live.lineage.folded = vec![dead.id.clone()];
            dead.lineage.superseded = true;
        }
        let other = card("other", "other work", CardState::Idle);
        let crypt = CryptId::new(PathBuf::from("/w/proj"));
        Self {
            derived: Derived {
                tick: TickId::new(7),
                crypts: vec![Crypt {
                    id: crypt.clone(),
                    title: "proj".to_owned(),
                    cards: vec![live.id.clone(), dead.id.clone(), other.id.clone()],
                    kind: agentlemancer_core::domain::CryptKind::Folder,
                    hidden: false,
                    chambers: Vec::new(),
                }],
                cards: vec![live, dead, other],
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::from([card_id("live"), card_id("dead"), card_id("other")]),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![crypt],
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: if folded {
                    BTreeSet::from([card_id("live")])
                } else {
                    BTreeSet::new()
                },
                seen: std::collections::BTreeMap::new(),
                crypts_added: std::collections::BTreeSet::new(),
                crypts_hidden: std::collections::BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: CatalogView {
                entries: [
                    ("live", "refactor the parser"),
                    ("dead", "docs pass"),
                    ("other", "other work"),
                ]
                .into_iter()
                .map(|(session, title)| CatalogEntry {
                    id: card_id(session),
                    title: title.to_owned(),
                    alias: None,
                    folder: PathBuf::from("/w/proj"),
                    last_active: Some(Timestamp::new(1)),
                    standing: Some(Standing::Raised),
                    superseded: session == "dead" && folded,
                })
                .collect(),
                skipped: Vec::new(),
                refreshed_at: Some(Timestamp::new(1)),
                home: None,
                enrichment: Enrichment::new(),
            },
            notices: Notices::none(),
            panes: vec![observed(1, true), observed(2, false)],
            since: StateSince::default(),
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
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    }

    /// The same sidebar with `proj`'s worktree rows observed (`ADR-0031`): its main checkout
    /// `/w/proj` (`⌂ main`) holding all three Cards, and a linked worktree [`FEAT`] holding none
    /// (its row has no arrow), short name `short`. At rest, top down: `WORKING` (0), `live`'s
    /// attention row (1), the divider (2), `proj`'s header (3), `⌂ main` (4), the agent rows of
    /// `live`, `dead` and `other` (5-7), `ψ <short>` (8).
    fn with_worktrees(short: &str) -> Self {
        let mut fixture = Self::new(false);
        let cards: Vec<CardId> = fixture.derived.cards.iter().map(|c| c.id.clone()).collect();
        fixture.derived.crypts[0].chambers = vec![
            chamber(PROJ, "main", true, cards),
            chamber(FEAT, short, false, Vec::new()),
        ];
        fixture
    }
}

/// The project's folder, its main checkout's worktree row.
const PROJ: &str = "/w/proj";
/// The linked worktree of [`Fixture::with_worktrees`].
const FEAT: &str = "/w/proj-feat";

/// One observed worktree row at `path` holding `cards`, no place open in it.
fn chamber(path: &str, short: &str, main: bool, cards: Vec<CardId>) -> Chamber {
    let path = PathBuf::from(path);
    Chamber {
        short: short.to_owned(),
        title: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        id: ChamberId::new(path),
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
        cards,
        places: Vec::new(),
    }
}

fn chamber_id(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

/// The test terminal's height: tall enough that every row of either fixture is on screen.
const HEIGHT: u16 = 16;
/// The unfolded fixture's list at rest, top down, one line per row (`ADR-0035`, `ADR-0037` C1;
/// `ADR-0051`'s gap, both themes): the `WORKING` section header (row 0), the busy Card's attention
/// row (row 1), the gap before the divider (row 2, no hit zone), the divider (row 3), the Crypt
/// header (row 4), then the agent rows `live` (row 5), `dead` (row 6) and `other` (row 7). Once
/// `live` is selected its attention row grows to two lines (rows 1–2; always in S, which both test
/// widths are) and every row below it moves down by one. EDITED (Arc 20 slice 4): every row from
/// the divider down moved down by the gap's one blank line.
const HEADER_ROW: u16 = 4;
const LIVE_TITLE_ROW: u16 = 1;
/// The selected attention row's second line (`   cc · Busy`) — `live`'s state line, drawn only
/// while `live` is selected.
const LIVE_STATE_ROW: u16 = 2;
/// Row 6: `dead`'s quiet row. EDITED (final review sweep): it was row 4 until Arc 18; since
/// `ADR-0037` C1 gave `live` an agent row under the header, row 5 is [`LIVE_AGENT_ROW`] (the
/// gap moved both down by one, Arc 20 slice 4).
const DEAD_ROW: u16 = 6;
/// Row 5: `live`'s agent row under its worktree (`ADR-0037` C1).
const LIVE_AGENT_ROW: u16 = 5;

fn mouse(button: MouseButton, row: u16, ctrl: bool) -> MouseEvent {
    mouse_at(button, 5, row, ctrl)
}

fn mouse_at(button: MouseButton, column: u16, row: u16, ctrl: bool) -> MouseEvent {
    MouseEvent {
        kind: MouseEventKind::Down(button),
        column,
        row,
        modifiers: if ctrl {
            KeyModifiers::CONTROL
        } else {
            KeyModifiers::NONE
        },
    }
}

fn wheel(kind: MouseEventKind, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: 5,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn left(row: u16) -> MouseEvent {
    mouse(MouseButton::Left, row, false)
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn render(fixture: &Fixture, ui: &UiState, width: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, &fixture.view(), ui))
        .expect("draw");
    let area = terminal.backend().buffer().area;
    let mut out = String::new();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            out.push_str(terminal.backend().buffer()[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

fn row_named(fixture: &Fixture, width: u16, text: &str) -> u16 {
    row_named_in(fixture, &UiState::new(), width, text)
}

/// The first row containing `text` as `ui` draws the list — a selected attention row is two
/// lines, so the rows below it sit one lower than at rest.
fn row_named_in(fixture: &Fixture, ui: &UiState, width: u16, text: &str) -> u16 {
    let frame = render(fixture, ui, width);
    frame
        .lines()
        .position(|line| line.contains(text))
        .and_then(|row| u16::try_from(row).ok())
        .unwrap_or_else(|| panic!("no row contains {text:?}:\n{frame}"))
}

/// REWRITTEN (Arc 17, `ADR-0035` Y4; was `assert_first_click_arms`): a first left click
/// on the unselected `row` only selects `wanted` — no Intent, nothing armed — and a second click
/// on the same row, now the selection, arms it with the two touch facts it always took.
fn assert_click_selects_then_second_arms(
    fixture: &Fixture,
    row: u16,
    width: u16,
    words: Words,
    wanted: &str,
) {
    let mut ui = UiState::new();
    ui.set_mode(mode_of(words));
    let outcome = handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT);
    assert_eq!(outcome, KeyOutcome::Handled, "first click emits no Intent");
    assert_eq!(ui.selection(), Some(&Selection::Card(card_id(wanted))));
    assert!(ui.armed().is_none(), "the first click only selects");
    let outcome = handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT);
    assert_eq!(outcome, KeyOutcome::Handled, "second click emits no Intent");
    assert_eq!(ui.selection(), Some(&Selection::Card(card_id(wanted))));
    let armed = ui.armed().expect("second click arms");
    assert_eq!(armed.card(), Some(&card_id(wanted)));
    assert_eq!(
        armed.born_before(),
        &BTreeSet::from([PaneId::new(1), PaneId::new(2)])
    );
    assert_eq!(
        armed.previous(),
        &BTreeMap::from([(PaneId::new(1), true), (PaneId::new(2), false)])
    );
}

/// A left click on `row` arms `live` and selects its attention row (`ADR-0035` Y4): when
/// `live_selected` the list is drawn with `live` already selected, so its attention row has its
/// second line and one click arms; otherwise a first click selects it without arming and the
/// second arms.
fn assert_living_line_arms(row: u16, live_selected: bool) {
    let fixture = Fixture::new(false);
    let attention = Selection::Attention(card_id("live"), Section::Working);
    for width in [40, MIN_WIDTH] {
        for words in [Words::Necromancer, Words::Plain] {
            let mut ui = UiState::new();
            ui.set_mode(mode_of(words));
            if live_selected {
                ui.select(attention.clone());
            } else {
                let outcome = handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT);
                assert_eq!(outcome, KeyOutcome::Handled);
                assert_eq!(ui.selection(), Some(&attention));
                assert!(ui.armed().is_none(), "the first click only selects");
            }
            let outcome = handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT);
            assert_eq!(outcome, KeyOutcome::Handled);
            assert_eq!(ui.selection(), Some(&attention));
            assert_eq!(
                ui.armed().and_then(agentlemancer_ui::Armed::card),
                Some(&card_id("live"))
            );
        }
    }
}

#[test]
fn a1_a_living_cards_title_line_arms_at_both_widths_and_vocabularies() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4): the busy Card was listed only as its
    // one-line attention row under `WORKING` (row 1) — since Arc 18 (`ADR-0037` C1) it also has
    // its agent row under the header; the attention row is the one clicked: a first click
    // selects that row without arming, and a second click on it arms the Card.
    assert_living_line_arms(LIVE_TITLE_ROW, false);
}

#[test]
fn a1_a_living_cards_state_line_arms_at_both_widths_and_vocabularies() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4): a living Card has a second (state) line
    // only while its attention row is selected — always in S — so the scene selects it first, and
    // one click on that second line (row 2) arms the selected Card.
    assert_living_line_arms(LIVE_STATE_ROW, true);
}

fn assert_named_card_arms(fixture: &Fixture, title: &str) {
    for width in [40, MIN_WIDTH] {
        let row = row_named(fixture, width, title);
        for words in [Words::Necromancer, Words::Plain] {
            assert_click_selects_then_second_arms(fixture, row, width, words, "dead");
        }
    }
}

#[test]
fn a1_a_dead_card_arms_without_emitting_jump() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4): the first click selects, the second arms.
    assert_named_card_arms(&Fixture::new(false), "docs pass");
}

#[test]
fn a1_a_one_line_folded_ancestor_arms_without_emitting_jump() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4): the first click selects, the second arms.
    assert_named_card_arms(&Fixture::new(true), "docs pass");
}

#[test]
fn a1_a_click_on_an_unselected_card_selects_it_and_leaves_another_arming_alone() {
    // NEW (Arc 17, `ADR-0035` Y4): a click on an agent row that is not the selection
    // selects it and nothing else — the arming on another Card stays, as navigation keeps it.
    let fixture = Fixture::new(false);
    for width in [40, MIN_WIDTH] {
        let mut ui = UiState::new();
        ui.select(Selection::Card(card_id("other")));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        let dead_row = row_named_in(&fixture, &ui, width, "docs pass");
        assert_eq!(
            handle_mouse(left(dead_row), &mut ui, &fixture.view(), width, HEIGHT),
            KeyOutcome::Handled
        );
        assert_eq!(ui.selection(), Some(&Selection::Card(card_id("dead"))));
        assert_eq!(
            ui.armed().and_then(agentlemancer_ui::Armed::card),
            Some(&card_id("live"))
        );
    }
}

#[test]
fn a2_a_click_on_the_armed_card_jumps_and_disarms_while_a_different_card_replaces_the_arming() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4; was `a2_second_click_jumps_and_disarms_
    // while_a_different_card_replaces_the_arming`): `live` is its attention row (row 1); the
    // first click selects it, the second arms it, the third Jumps and disarms. Once selected it
    // is two lines, so `other` is looked up in the frame as drawn now; a click on it only selects
    // (the arming stays on `live`), and the next click replaces the arming.
    let fixture = Fixture::new(false);
    let mut ui = UiState::new();
    assert_eq!(
        handle_mouse(left(LIVE_TITLE_ROW), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none());
    assert_eq!(
        handle_mouse(left(LIVE_TITLE_ROW), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("live"))
    );
    assert_eq!(
        handle_mouse(left(LIVE_TITLE_ROW), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Act(Intent::Jump {
            card: card_id("live")
        })
    );
    assert!(ui.armed().is_none());

    // Still the selection after the Jump, and not armed: one click arms it again.
    assert_eq!(
        handle_mouse(left(LIVE_TITLE_ROW), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("live"))
    );
    // Operator edit (Arc 7 run 3, after the coder's test-wrong u1): the row is looked up by
    // title, as every other test here does — a literal `5` was `dead`'s state line.
    let other_row = row_named_in(&fixture, &ui, 40, "other work");
    assert_eq!(
        handle_mouse(left(other_row), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(ui.selection(), Some(&Selection::Card(card_id("other"))));
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("live")),
        "a click that only selects leaves the arming where it was"
    );
    let other_row = row_named_in(&fixture, &ui, 40, "other work");
    assert_eq!(
        handle_mouse(left(other_row), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("other"))
    );
}

#[test]
fn a2_a_click_on_the_armed_card_jumps_even_when_it_is_not_the_selection() {
    // NEW (Arc 17, `ADR-0035` Y4): "a click on the armed agent Jumps" — the arming,
    // not the selection, decides it, so `ctrl-t` then `j` away and a click back still Jumps.
    let fixture = Fixture::new(false);
    let mut ui = UiState::new();
    ui.select(Selection::Card(card_id("other")));
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("dead")),
        "docs pass",
        &fixture.panes,
    );
    let dead_row = row_named_in(&fixture, &ui, 40, "docs pass");
    assert_eq!(
        handle_mouse(left(dead_row), &mut ui, &fixture.view(), 40, HEIGHT),
        KeyOutcome::Act(Intent::Jump {
            card: card_id("dead")
        })
    );
    assert!(ui.armed().is_none());
    assert_eq!(ui.selection(), Some(&Selection::Card(card_id("dead"))));
}

fn assert_dead_armed_click_jumps(fixture: &Fixture) {
    for width in [40, MIN_WIDTH] {
        let row = row_named(fixture, width, "docs pass");
        for words in [Words::Necromancer, Words::Plain] {
            let mut ui = UiState::new();
            ui.set_mode(mode_of(words));
            for _select_then_arm in 0..2 {
                assert_eq!(
                    handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT),
                    KeyOutcome::Handled
                );
            }
            assert_eq!(
                ui.armed().and_then(agentlemancer_ui::Armed::card),
                Some(&card_id("dead"))
            );
            assert_eq!(
                handle_mouse(left(row), &mut ui, &fixture.view(), width, HEIGHT),
                KeyOutcome::Act(Intent::Jump {
                    card: card_id("dead")
                })
            );
            assert!(ui.armed().is_none());
        }
    }
}

#[test]
fn a2_a_click_on_an_armed_dead_card_emits_jump_and_disarms() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4; was `a2_a_dead_cards_second_click_emits_jump_
    // and_disarms`): select, arm, then the click on the armed Card Jumps.
    assert_dead_armed_click_jumps(&Fixture::new(false));
}

#[test]
fn a2_a_click_on_an_armed_folded_ancestor_emits_jump_and_disarms() {
    // REWRITTEN (Arc 17, `ADR-0035` Y4; was `a2_a_folded_ancestors_second_click_emits_
    // jump_and_disarms`): select, arm, then the click on the armed Card Jumps.
    assert_dead_armed_click_jumps(&Fixture::new(true));
}

#[test]
fn a2b_navigation_preserves_identity_while_explicit_rearm_and_intents_clear_it() {
    // REWRITTEN (Arc 17, `ADR-0035`): the busy `live` was listed only in `WORKING` —
    // since Arc 18 (`ADR-0037` C1) its agent row sits above `dead`'s, so navigation still moves
    // between the adjacent Card rows `dead` and `other`; the arming that must survive the move is
    // `live`'s, and `live` is selected as its attention row for the card-targeted keys
    // (`Selection::Card` of a busy Card now names its agent row; the attention row is kept).
    let fixture = Fixture::new(false);
    for (event, start, selected) in [
        (EitherInput::Key(key(KeyCode::Char('j'))), "dead", "other"),
        (EitherInput::Key(key(KeyCode::Char('k'))), "other", "dead"),
        (
            EitherInput::Mouse(wheel(MouseEventKind::ScrollDown, DEAD_ROW)),
            "dead",
            "other",
        ),
        (
            EitherInput::Mouse(wheel(MouseEventKind::ScrollUp, DEAD_ROW + 1)),
            "other",
            "dead",
        ),
    ] {
        let mut ui = UiState::new();
        ui.select(Selection::Card(card_id(start)));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        let outcome = match event {
            EitherInput::Key(event) => handle_key(event, &mut ui, &fixture.view()),
            EitherInput::Mouse(event) => handle_mouse(event, &mut ui, &fixture.view(), 40, HEIGHT),
        };
        assert_eq!(outcome, KeyOutcome::Handled);
        assert_eq!(ui.selection(), Some(&Selection::Card(card_id(selected))));
        assert_eq!(
            ui.armed().and_then(agentlemancer_ui::Armed::card),
            Some(&card_id("live"))
        );
        assert!(render(&fixture, &ui, 40).contains("refactor the parser"));
        assert_eq!(
            handle_key(ctrl('t'), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert_eq!(
            ui.armed().and_then(agentlemancer_ui::Armed::card),
            Some(&card_id(selected))
        );
    }

    for (event, expected) in [
        (key(KeyCode::Enter), "jump"),
        (key(KeyCode::Backspace), "call by backspace"),
        (key(KeyCode::Char('c')), "call"),
        (key(KeyCode::Char('b')), "bury"),
        (key(KeyCode::Char('t')), "send"),
        (key(KeyCode::Char('w')), "send to window"),
        (key(KeyCode::Char('x')), "slay"),
        (key(KeyCode::Char('u')), "undo"),
    ] {
        let mut ui = UiState::new();
        ui.select(Selection::Attention(card_id("live"), Section::Working));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("other")),
            "other work",
            &fixture.panes,
        );
        let outcome = handle_key(event, &mut ui, &fixture.view());
        assert!(
            matches!(outcome, KeyOutcome::Act(_)),
            "{expected}: {outcome:?}"
        );
        assert!(
            ui.armed().is_none(),
            "{expected} must not carry a stale arming"
        );
    }

    let mut ignored = UiState::new();
    ignored.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("live")),
        "refactor",
        &fixture.panes,
    );
    assert_eq!(
        handle_key(key(KeyCode::Char('v')), &mut ignored, &fixture.view()),
        KeyOutcome::Ignored
    );
    assert!(ignored.armed().is_some());
}

#[derive(Clone, Copy)]
enum EitherInput {
    Key(KeyEvent),
    Mouse(MouseEvent),
}

#[test]
fn a2b_every_remaining_direct_sidebar_intent_disarms() {
    // REWRITTEN (Arc 17, `ADR-0035`): `live` is selected as its attention row, and
    // in this folded fixture its open fold's row follows it in `WORKING`, so the Crypt header is
    // looked up by name rather than at the unfolded fixture's row 3.
    let fixture = Fixture::new(true);

    // REWRITTEN (Arc 18): `l` is retired; the Lineage fold is `space` on the
    // head's agent row, and an emitted `SetFold` still disarms.
    let mut lineage = UiState::new();
    lineage.select(Selection::Card(card_id("live")));
    lineage.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("other")),
        "other",
        &fixture.panes,
    );
    assert!(matches!(
        handle_key(key(KeyCode::Char(' ')), &mut lineage, &fixture.view()),
        KeyOutcome::Act(Intent::SetFold { .. })
    ));
    assert!(lineage.armed().is_none());

    let mut keyboard_header = UiState::new();
    keyboard_header.select(Selection::Crypt(CryptId::new(PathBuf::from("/w/proj"))));
    keyboard_header.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("other")),
        "other",
        &fixture.panes,
    );
    assert!(matches!(
        handle_key(
            key(KeyCode::Char(' ')),
            &mut keyboard_header,
            &fixture.view()
        ),
        KeyOutcome::Act(Intent::SetFold { .. })
    ));
    assert!(keyboard_header.armed().is_none());

    let mut header = UiState::new();
    header.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("other")),
        "other",
        &fixture.panes,
    );
    let header_row = row_named(&fixture, 40, "proj❯");
    // The header's arrow (column 0) toggles it (Q4).
    assert!(matches!(
        handle_mouse(
            mouse_at(MouseButton::Left, 0, header_row, false),
            &mut header,
            &fixture.view(),
            40,
            HEIGHT
        ),
        KeyOutcome::Act(Intent::SetFold { .. })
    ));
    assert!(header.armed().is_none());
}

#[test]
fn a2b_mouse_intents_disarm_on_attention_and_quiet_rows() {
    // REWRITTEN (Arc 17, R8, `ADR-0035`; was `a2b_mouse_intents_disarm_including_the_
    // action_strip`): the `b x` strip is gone, so the mouse Intents left on a Card row are the
    // Call gestures — on the busy Card's attention row and its agent row (Call) and on the dead
    // Card's quiet row (a right click Resurrects). Every one of them must still disarm. EDITED
    // (final review sweep): `DEAD_ROW` names `dead` again (it had drifted onto `live`'s agent row
    // in Arc 18 slice 3), the agent row is its own case, and the dead row's right click must be
    // a Resurrect, not merely some Intent.
    let fixture = Fixture::new(false);
    let cases = [
        (mouse(MouseButton::Right, DEAD_ROW, false), Some("dead")),
        (mouse(MouseButton::Left, DEAD_ROW, true), None),
        (mouse(MouseButton::Right, LIVE_AGENT_ROW, false), None),
        (mouse(MouseButton::Left, LIVE_AGENT_ROW, true), None),
        (mouse(MouseButton::Right, LIVE_TITLE_ROW, false), None),
        (mouse(MouseButton::Left, LIVE_TITLE_ROW, true), None),
    ];
    for (event, resurrects) in cases {
        let mut ui = UiState::new();
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("other")),
            "other",
            &fixture.panes,
        );
        let outcome = handle_mouse(event, &mut ui, &fixture.view(), 40, HEIGHT);
        if let Some(title) = resurrects {
            assert!(
                matches!(
                    &outcome,
                    KeyOutcome::Act(Intent::Resurrect { card, .. }) if *card == card_id(title)
                ),
                "a right click on the dead Card's row resurrects it: {outcome:?}"
            );
        } else {
            assert!(
                matches!(
                    outcome,
                    KeyOutcome::Act(Intent::Call { .. } | Intent::Resurrect { .. })
                ),
                "{event:?}: {outcome:?}"
            );
        }
        assert!(
            ui.armed().is_none(),
            "emitted mouse Intent must disarm: {event:?}"
        );
    }
}

#[test]
fn a3_ctrl_t_arms_only_a_selected_card_and_key_help_names_both_surfaces() {
    let fixture = Fixture::new(false);
    let mut ui = UiState::new();
    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Ignored
    );
    ui.select(Selection::Crypt(CryptId::new(PathBuf::from("/w/proj"))));
    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Ignored
    );
    ui.select(Selection::Card(card_id("dead")));
    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("dead"))
    );

    // EDITED (Arc 17, `ADR-0035` Y4): the `click` row reads the three clicks — select,
    // arm (pick), act as enter — in the verbs of the existing `Term::Armed` pair.
    // EDITED (Arc 18 slice 4): the row first names the arrow's click, which folds.
    for (words, click, target) in [
        (
            Words::Necromancer,
            "on an arrow: fold; else select; again: arm; again: as enter",
            "cast it at a pane",
        ),
        (
            Words::Plain,
            "on an arrow: fold; else select; again: pick; again: as enter",
            "send it to a pane",
        ),
    ] {
        let rows = key_help(words);
        assert_eq!(
            rows.iter()
                .find(|row| row.keys == "click")
                .map(|row| row.effect),
            Some(click)
        );
        assert_eq!(
            rows.iter()
                .find(|row| row.keys == "ctrl+t")
                .map(|row| row.effect),
            Some(target)
        );
        // The arming keys work on both surfaces, so neither of their rows (nor any second row for
        // the same key) carries the Finder-only prefix. `ctrl+u` is a Finder-only key since Arc 15
        // (unhide a project), so its own row rightly does.
        assert!(
            !rows.iter().any(|row| matches!(row.keys, "click" | "ctrl+t")
                && (row.effect.contains("in the Finder") || row.effect.contains("in the search")))
        );
    }
}

#[test]
fn a4_escape_disarms_before_touching_a_flash() {
    let fixture = Fixture::new(false);
    let mut ui = UiState::new();
    ui.set_spell_footer(SpellFooter::Running(SpellName::from_file_name(
        "still-running".as_ref(),
        Words::Necromancer,
    )));
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("live")),
        "refactor",
        &fixture.panes,
    );
    ui.report(ActionOutcome::Refused(Refusal {
        refused: Intent::Jump {
            card: card_id("dead"),
        },
        reason: RefusalReason::CardIsDead {
            card: card_id("dead"),
            title: "docs".to_owned(),
        },
    }));
    let flash = ui.flash().cloned();
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none());
    assert_eq!(ui.flash(), flash.as_ref());
    assert!(
        matches!(ui.spell_footer(), SpellFooter::Running(name) if name.as_str() == "still-running"),
        "disarming must not cancel or rewrite the running Spell projection"
    );
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert!(ui.flash().is_none());
}

#[test]
fn a5_overlays_disarm_and_call_gestures_and_headers_keep_their_meaning() {
    // REWRITTEN (Arc 17, `ADR-0035`): the busy `live` is selected as its attention row
    // (then `Selection::Card` of a busy Card named no row, so `r` would not open Rename; since
    // Arc 18, `ADR-0037` C1, it names its agent row); its row and the header's are the one-line
    // rows 1 and 3.
    let fixture = Fixture::new(false);
    for code in [
        KeyCode::Char('f'),
        KeyCode::Char('F'),
        KeyCode::Char('r'),
        KeyCode::Char('p'),
        KeyCode::Char('s'),
        KeyCode::Char('!'),
        KeyCode::Char('?'),
    ] {
        let mut ui = UiState::new();
        ui.select(Selection::Attention(card_id("live"), Section::Working));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor",
            &fixture.panes,
        );
        let _ = handle_key(key(code), &mut ui, &fixture.view());
        assert!(ui.armed().is_none(), "opening {code:?} disarms");
    }
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("live")),
        "refactor",
        &fixture.panes,
    );
    ui.open_spellbook(SpellbookState::from_snapshot(
        SpellbookSnapshot::Absent {
            folder: SpellFolder::from_untrusted(PathBuf::from("/spells").as_path()),
        },
        SpellContext::default(),
        None,
    ));
    assert!(ui.armed().is_none(), "opening the Spellbook disarms");
    for event in [
        mouse(MouseButton::Right, LIVE_TITLE_ROW, false),
        mouse(MouseButton::Left, LIVE_TITLE_ROW, true),
    ] {
        let mut ui = UiState::new();
        assert!(matches!(
            handle_mouse(event, &mut ui, &fixture.view(), 40, HEIGHT),
            KeyOutcome::Act(Intent::Call { .. })
        ));
        assert!(ui.armed().is_none());
    }
    let mut ui = UiState::new();
    assert!(matches!(
        handle_mouse(
            mouse_at(MouseButton::Left, 0, HEADER_ROW, false),
            &mut ui,
            &fixture.view(),
            40,
            HEIGHT
        ),
        KeyOutcome::Act(Intent::SetFold { .. })
    ));
    assert!(ui.armed().is_none());
}

#[test]
fn a5_finder_open_disarms_sidebar_but_finder_rebuild_preserves_its_own_arming() {
    let fixture = Fixture::new(false);
    let mut ui = UiState::new();
    ui.select(Selection::Card(card_id("live")));
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("live")),
        "refactor",
        &fixture.panes,
    );
    assert_eq!(
        handle_key(key(KeyCode::Char('f')), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none(), "None to Finder clears sidebar arming");

    assert_eq!(
        handle_key(ctrl('t'), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    let finder_armed = ui
        .armed()
        .and_then(agentlemancer_ui::Armed::card)
        .expect("Finder selection arms")
        .clone();
    assert_eq!(
        handle_key(key(KeyCode::Char('r')), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&finder_armed),
        "Finder to Finder query rebuild preserves its own arming"
    );
}

#[test]
fn a5_non_left_and_non_card_gestures_never_arm() {
    let fixture = Fixture::new(false);
    for event in [
        mouse(MouseButton::Middle, LIVE_TITLE_ROW, false),
        mouse(MouseButton::Right, HEADER_ROW, false),
        mouse(MouseButton::Left, HEADER_ROW, true),
    ] {
        let mut ui = UiState::new();
        let _ = handle_mouse(event, &mut ui, &fixture.view(), 40, HEIGHT);
        assert!(ui.armed().is_none(), "gesture must not arm: {event:?}");
    }
}

#[test]
fn a6_footer_uses_existing_vocabulary_scrubs_titles_and_obeys_remedy_priority() {
    let fixture = Fixture::new(false);
    for (words, label) in [(Words::Necromancer, "armed"), (Words::Plain, "picked")] {
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        ui.set_spell_footer(SpellFooter::Running(SpellName::from_file_name(
            "background".as_ref(),
            words,
        )));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "hostile\u{001b}]0;owned\u{0007} title",
            &fixture.panes,
        );
        let wide = render(&fixture, &ui, 40);
        let narrow = render(&fixture, &ui, MIN_WIDTH);
        assert!(
            wide.contains(label) && wide.contains("hostile]0;owned title"),
            "{wide}"
        );
        assert!(
            !wide.contains("background"),
            "arming outranks Spell status: {wide}"
        );
        assert!(narrow.contains(label), "{narrow}");
        assert!(
            narrow.contains("hostile"),
            "compact footer keeps the title: {narrow}"
        );
        assert!(!wide.contains('\u{001b}') && !wide.contains('\u{0007}'));

        ui.report(ActionOutcome::Refused(Refusal {
            refused: Intent::Jump {
                card: card_id("dead"),
            },
            reason: RefusalReason::CardIsDead {
                card: card_id("dead"),
                title: "docs".to_owned(),
            },
        }));
        let remedy = render(&fixture, &ui, 40);
        if words == Words::Plain {
            assert!(
                !remedy.contains(label),
                "a remedy outranks arming: {remedy}"
            );
        } else {
            // Immersive stacks the clauses (ADR-0054): the refusal takes its own line and
            // the armed clause is still said above it.
            assert!(
                remedy.contains(label) && remedy.contains("cannot Jump to"),
                "the stack keeps both: {remedy}"
            );
        }
        ui.dismiss_flash();
        ui.disarm();
        let disarmed = render(&fixture, &ui, 40);
        assert!(!disarmed.contains(label), "disarmed footer: {disarmed}");
    }
}

#[test]
fn a6_footer_full_and_compact_forms_are_exact_in_both_vocabularies() {
    let fixture = Fixture::new(false);
    for (words, full, compact) in [
        (
            Words::Necromancer,
            "armed refactor the parser",
            "armed refactor the parser",
        ),
        (
            Words::Plain,
            "picked refactor the parser",
            "picked refactor the parser",
        ),
    ] {
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        assert_eq!(
            agentlemancer_ui::render::footer_lines(&fixture.view(), &ui, 40).join(" "),
            full
        );
        assert_eq!(
            agentlemancer_ui::render::footer_lines(&fixture.view(), &ui, MIN_WIDTH).join(" "),
            compact
        );
    }
}

/// The refusal every flash below is: a Jump onto the Dead `dead`.
fn dead_refusal() -> ActionOutcome {
    ActionOutcome::Refused(Refusal {
        refused: Intent::Jump {
            card: card_id("dead"),
        },
        reason: RefusalReason::CardIsDead {
            card: card_id("dead"),
            title: "docs".to_owned(),
        },
    })
}

fn footer(fixture: &Fixture, ui: &UiState) -> String {
    agentlemancer_ui::render::footer_lines(&fixture.view(), ui, 40).join(" ")
}

#[test]
fn a6_the_footer_says_armed_beside_a_notice_badge_and_above_spell_status() {
    // Arc 17 follow-up: the operator had `!5` in the footer, and a notice used to take the armed
    // clause's place — a double click armed an agent nobody could see was armed, and it cast
    // itself into the next pane that got focus. The armed clause is the message whenever a Card
    // is armed; the notice badge stays in front of it.
    let mut fixture = Fixture::new(false);
    fixture.notices.push(Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "wezterm cli unreadable".to_owned(),
        detail: "expected a pane listing, found: timed out after 500ms".to_owned(),
    });
    // Plain keeps Arc 17's one slot (the badge in front of the armed clause); immersive stacks the
    // clauses in a fixed order (ADR-0054): the notice's line, then the armed clause's,
    // each its own line — the armed clause is still never hidden by the notice.
    for (words, expected) in [
        (
            Words::Necromancer,
            "! wezterm cli unreadable armed refactor the parser",
        ),
        (Words::Plain, "! picked refactor the parser"),
    ] {
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        ui.set_spell_footer(SpellFooter::Running(SpellName::from_file_name(
            "background".as_ref(),
            words,
        )));
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        assert_eq!(footer(&fixture, &ui), expected, "{words:?}");
    }
}

#[test]
fn a6_arming_clears_a_stale_flash_and_a_later_one_lasts_until_the_next_key_or_click() {
    let fixture = Fixture::new(false);
    for (words, label) in [(Words::Necromancer, "armed"), (Words::Plain, "picked")] {
        let armed = format!("{label} refactor the parser");
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        ui.report(dead_refusal());
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        assert!(ui.flash().is_none(), "arming clears a stale flash");
        assert_eq!(footer(&fixture, &ui), armed);

        // A refusal raised after the arming is news: it shows until the next key...
        ui.report(dead_refusal());
        assert_ne!(footer(&fixture, &ui), armed, "the new refusal shows");
        assert_eq!(
            handle_key(key(KeyCode::Char('j')), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_some(), "navigation keeps the arming");
        assert_eq!(
            footer(&fixture, &ui),
            armed,
            "the key brings the armed clause back"
        );

        // ...or the next click — a click that only selects, so the arming stays.
        ui.report(dead_refusal());
        let other = row_named_in(&fixture, &ui, 40, "other work");
        assert_eq!(
            handle_mouse(left(other), &mut ui, &fixture.view(), 40, HEIGHT),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_some(), "selecting keeps the arming");
        assert_eq!(footer(&fixture, &ui), armed, "the click brings it back");

        // A button's release is the second half of the click that may have raised the flash, and
        // a wheel tick is no click at all: neither retires it.
        ui.report(dead_refusal());
        let release = MouseEvent {
            kind: MouseEventKind::Up(MouseButton::Left),
            column: 5,
            row: other,
            modifiers: KeyModifiers::NONE,
        };
        let _ = handle_mouse(release, &mut ui, &fixture.view(), 40, HEIGHT);
        let _ = handle_mouse(
            wheel(MouseEventKind::ScrollDown, other),
            &mut ui,
            &fixture.view(),
            40,
            HEIGHT,
        );
        assert!(
            ui.flash().is_some(),
            "a release and a wheel tick are not a click"
        );

        // `esc` still disarms before it touches the flash (A4): the flash stays.
        assert_eq!(
            handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_none());
        assert!(ui.flash().is_some(), "esc disarmed and left the flash");
    }
}

#[test]
fn a2c_a_right_click_on_the_armed_row_disarms_and_leaves_it_selected() {
    // Arc 17 follow-up: a double click on an unselected agent ends armed, and right click on the
    // armed row is the mouse's way back — no Call, nothing emitted. Every other row's right
    // click and ctrl+left are unchanged.
    let fixture = Fixture::new(false);
    let attention = Selection::Attention(card_id("live"), Section::Working);
    for width in [40, MIN_WIDTH] {
        for row in [LIVE_TITLE_ROW, LIVE_STATE_ROW] {
            let mut ui = UiState::new();
            ui.select(attention.clone());
            ui.arm(
                agentlemancer_ui::ArmedSubject::Card(card_id("live")),
                "refactor the parser",
                &fixture.panes,
            );
            assert_eq!(
                handle_mouse(
                    mouse(MouseButton::Right, row, false),
                    &mut ui,
                    &fixture.view(),
                    width,
                    HEIGHT
                ),
                KeyOutcome::Handled,
                "row {row} at {width}"
            );
            assert!(ui.armed().is_none(), "row {row} at {width}: disarmed");
            assert_eq!(ui.selection(), Some(&attention), "row {row} at {width}");
        }

        // The armed row need not be the selection: the right click selects it and disarms.
        let mut ui = UiState::new();
        ui.select(attention.clone());
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("other")),
            "other work",
            &fixture.panes,
        );
        let other = row_named_in(&fixture, &ui, width, "other work");
        assert_eq!(
            handle_mouse(
                mouse(MouseButton::Right, other, false),
                &mut ui,
                &fixture.view(),
                width,
                HEIGHT
            ),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_none());
        assert_eq!(ui.selection(), Some(&Selection::Card(card_id("other"))));

        // ctrl+left on the armed row is still the Call it always was, and disarms with it.
        let mut ui = UiState::new();
        ui.select(attention.clone());
        ui.arm(
            agentlemancer_ui::ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        assert!(matches!(
            handle_mouse(
                mouse(MouseButton::Left, LIVE_TITLE_ROW, true),
                &mut ui,
                &fixture.view(),
                width,
                HEIGHT
            ),
            KeyOutcome::Act(Intent::Call { .. })
        ));
        assert!(ui.armed().is_none());
    }

    // The key map says it, in each vocabulary's own word for taking an arming off.
    for (words, effect) in [
        (Words::Necromancer, "unarm, keep it selected"),
        (Words::Plain, "unpick, keep it selected"),
    ] {
        assert_eq!(
            key_help(words)
                .iter()
                .find(|row| row.keys == "right-click armed")
                .map(|row| row.effect),
            Some(effect)
        );
    }
}

/// One frame of `fixture` as `ui` draws it, `width` × [`HEIGHT`].
fn buffer(fixture: &Fixture, ui: &UiState, width: u16) -> Buffer {
    let mut terminal = Terminal::new(TestBackend::new(width, HEIGHT)).expect("test terminal");
    terminal
        .draw(|frame| draw(frame, &fixture.view(), ui))
        .expect("draw");
    terminal.backend().buffer().clone()
}

#[test]
fn a7_an_armed_folded_ancestor_draws_on_the_armed_tint_behind_its_mark() {
    let fixture = Fixture::new(true);
    let mut ui = UiState::new();
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(card_id("dead")),
        "docs pass",
        &fixture.panes,
    );
    let tint = ui.design().theme().color(RoleName::SurfaceArmed);
    let mark = ui.design().glyphs().structure(Structure::Armed);
    for width in [40, MIN_WIDTH] {
        let frame = buffer(&fixture, &ui, width);
        let y = row_named_in(&fixture, &ui, width, "docs pass");
        for x in [0, width / 2, width - 1] {
            assert_eq!(
                frame.cell((x, y)).map(|cell| cell.bg),
                Some(tint),
                "cell {x} at {width}"
            );
        }
        assert_eq!(
            frame.cell((0, y)).map(ratatui::buffer::Cell::symbol),
            Some(mark)
        );
    }
}

#[test]
fn a7_the_armed_card_draws_on_the_armed_tint_in_the_finder_too() {
    // The Finder arms with `ctrl-t`; its banner names the armed Session, and its card wears the
    // armed tint in place of the selection tint — in the narrow Finder and the full-screen table.
    let fixture = Fixture::new(false);
    for width in [40, 140] {
        let mut ui = UiState::new();
        ui.set_frame_size(width, HEIGHT);
        let _ = handle_key(key(KeyCode::Char('f')), &mut ui, &fixture.view());
        let _ = handle_key(ctrl('t'), &mut ui, &fixture.view());
        let title = ui.armed().expect("ctrl-t arms").title().to_owned();
        let tint = ui.design().theme().color(RoleName::SurfaceArmed);
        let frame = buffer(&fixture, &ui, width);
        let lines: Vec<String> = (0..HEIGHT)
            .map(|y| {
                (0..width)
                    .map(|x| frame.cell((x, y)).map_or(" ", |cell| cell.symbol()))
                    .collect()
            })
            .collect();
        let tinted = lines.iter().enumerate().any(|(y, line)| {
            line.find(&title).is_some_and(|at| {
                let x = u16::try_from(line[..at].chars().count()).unwrap_or(u16::MAX);
                let y = u16::try_from(y).unwrap_or(u16::MAX);
                frame.cell((x, y)).map(|cell| cell.bg) == Some(tint)
            })
        });
        assert!(
            tinted,
            "at {width}, the armed card is tinted:\n{}",
            lines.join("\n")
        );
    }
}

// ---- A8: a worktree's arming (Arc 18, `ADR-0037`, Q9 (b), R9-R11) -----------------------------

/// The worktree row of [`Fixture::with_worktrees`] whose label is `label`, as `ui` draws it.
fn worktree_row(fixture: &Fixture, ui: &UiState, width: u16, label: &str) -> u16 {
    row_named_in(fixture, ui, width, label)
}

/// A plain left click on the worktree row labelled `label`, wherever `ui` draws it now.
fn click_worktree(fixture: &Fixture, ui: &mut UiState, width: u16, label: &str) -> KeyOutcome {
    let row = worktree_row(fixture, ui, width, label);
    handle_mouse(left(row), ui, &fixture.view(), width, HEIGHT)
}

/// Arms `ψ feat` with its clicks — a first to select it when it is not the selection, then the
/// one that arms it — asserting each.
fn arm_feat_by_clicks(fixture: &Fixture, ui: &mut UiState, width: u16) {
    if ui.selection() != Some(&Selection::Chamber(chamber_id(FEAT))) {
        assert_eq!(
            click_worktree(fixture, ui, width, "ψ feat"),
            KeyOutcome::Handled
        );
    }
    assert_eq!(
        click_worktree(fixture, ui, width, "ψ feat"),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::chamber),
        Some(&chamber_id(FEAT)),
        "at {width}: the click on the selected worktree arms it"
    );
}

#[test]
fn a8_a_worktree_rows_first_click_selects_the_second_arms_and_the_third_goes_there() {
    // REPLACES the worktree half of `go_to_worktree.rs`' second-click test (Arc 18,
    // C2): a worktree row clicks like an agent's — select, arm, go — and a click meant to select
    // never opens a tab.
    let fixture = Fixture::with_worktrees("feat");
    let feat = chamber_id(FEAT);
    for width in [40, MIN_WIDTH, 92] {
        let mut ui = UiState::new();
        assert_eq!(
            click_worktree(&fixture, &mut ui, width, "ψ feat"),
            KeyOutcome::Handled,
            "at {width}: the first click emits nothing"
        );
        assert_eq!(ui.selection(), Some(&Selection::Chamber(feat.clone())));
        assert!(
            ui.armed().is_none(),
            "at {width}: the first click only selects"
        );

        assert_eq!(
            click_worktree(&fixture, &mut ui, width, "ψ feat"),
            KeyOutcome::Handled,
            "at {width}: the second click emits nothing"
        );
        let armed = ui.armed().expect("the second click arms the worktree");
        assert_eq!(armed.chamber(), Some(&feat));
        assert_eq!(armed.card(), None, "a worktree is armed, not a Card");
        assert!(
            ui.take_armings().is_empty(),
            "a worktree's arming points at no Card: no reach"
        );

        assert_eq!(
            click_worktree(&fixture, &mut ui, width, "ψ feat"),
            KeyOutcome::Act(Intent::GoToChamber {
                chamber: feat.clone(),
                choice: GoChoice::NewTab,
            }),
            "at {width}: the third click goes there, as enter would"
        );
        assert!(ui.armed().is_none(), "at {width}: going there disarms");
        assert_eq!(ui.selection(), Some(&Selection::Chamber(feat.clone())));
    }
}

#[test]
fn a8_a_right_click_on_the_armed_worktree_disarms_it_and_keeps_it_selected() {
    let fixture = Fixture::with_worktrees("feat");
    let feat = Selection::Chamber(chamber_id(FEAT));
    for width in [40, 92] {
        let mut ui = UiState::new();
        arm_feat_by_clicks(&fixture, &mut ui, width);
        let row = worktree_row(&fixture, &ui, width, "ψ feat");
        let right = mouse(MouseButton::Right, row, false);
        assert_eq!(
            handle_mouse(right, &mut ui, &fixture.view(), width, HEIGHT),
            KeyOutcome::Handled,
            "at {width}"
        );
        assert!(ui.armed().is_none(), "at {width}: the right click disarms");
        assert_eq!(
            ui.selection(),
            Some(&feat),
            "at {width}: and keeps it selected"
        );

        // Any other right click or ctrl+left on a worktree row does nothing.
        assert_eq!(
            handle_mouse(right, &mut ui, &fixture.view(), width, HEIGHT),
            KeyOutcome::Ignored,
            "at {width}: a right click on a worktree that is not armed"
        );
        assert!(ui.armed().is_none());
        let ctrl_left = mouse(MouseButton::Left, row, true);
        assert_eq!(
            handle_mouse(ctrl_left, &mut ui, &fixture.view(), width, HEIGHT),
            KeyOutcome::Ignored,
            "at {width}: ctrl+left on a worktree row"
        );
        assert!(ui.armed().is_none(), "at {width}: ctrl+left never arms");
        arm_feat_by_clicks(&fixture, &mut ui, width);
        assert_eq!(
            handle_mouse(ctrl_left, &mut ui, &fixture.view(), width, HEIGHT),
            KeyOutcome::Ignored
        );
        assert!(
            ui.armed().is_some(),
            "at {width}: ctrl+left on the armed worktree leaves it armed"
        );
    }
}

#[test]
fn a8_a_click_on_another_row_ends_a_worktrees_arming_and_does_what_it_does_there() {
    // Q9 (b): a worktree's arming has no pane to wait for, so a click on any other row a click
    // selects ends it, and that click still does what it does there.
    let fixture = Fixture::with_worktrees("feat");
    let width = 40;

    let mut ui = UiState::new();
    arm_feat_by_clicks(&fixture, &mut ui, width);
    assert_eq!(
        click_worktree(&fixture, &mut ui, width, "⌂ main"),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none(), "another worktree row disarms");
    assert_eq!(ui.selection(), Some(&Selection::Chamber(chamber_id(PROJ))));

    arm_feat_by_clicks(&fixture, &mut ui, width);
    let header = row_named_in(&fixture, &ui, width, "proj❯");
    assert_eq!(
        handle_mouse(left(header), &mut ui, &fixture.view(), width, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none(), "a project header disarms");
    assert_eq!(
        ui.selection(),
        Some(&Selection::Crypt(CryptId::new(PathBuf::from(PROJ))))
    );

    arm_feat_by_clicks(&fixture, &mut ui, width);
    let other = row_named_in(&fixture, &ui, width, "other work");
    assert_eq!(
        handle_mouse(left(other), &mut ui, &fixture.view(), width, HEIGHT),
        KeyOutcome::Handled
    );
    assert!(
        ui.armed().is_none(),
        "an agent row's selecting click disarms and arms nothing"
    );
    assert_eq!(ui.selection(), Some(&Selection::Card(card_id("other"))));

    // On the selected agent's row the click arms that agent in the worktree's place.
    ui.arm(
        ArmedSubject::Chamber(chamber_id(FEAT)),
        "ψ feat",
        &fixture.panes,
    );
    assert_eq!(
        handle_mouse(left(other), &mut ui, &fixture.view(), width, HEIGHT),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("other")),
        "the second click on an agent arms it, replacing the worktree"
    );

    // A section header is passive ink: a click there changes nothing, the arming included.
    let mut ui = UiState::new();
    arm_feat_by_clicks(&fixture, &mut ui, width);
    assert_eq!(
        handle_mouse(left(0), &mut ui, &fixture.view(), width, HEIGHT),
        KeyOutcome::Ignored
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::chamber),
        Some(&chamber_id(FEAT))
    );

    // The converse (`ADR-0035` Y4): an armed Card survives a click that only selects a worktree
    // row, and the second click there arms the worktree in its place.
    let mut ui = UiState::new();
    ui.arm(
        ArmedSubject::Card(card_id("live")),
        "refactor the parser",
        &fixture.panes,
    );
    assert_eq!(
        click_worktree(&fixture, &mut ui, width, "ψ feat"),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::card),
        Some(&card_id("live")),
        "a click that only selects leaves an armed Card armed"
    );
    assert_eq!(
        click_worktree(&fixture, &mut ui, width, "ψ feat"),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.armed().and_then(agentlemancer_ui::Armed::chamber),
        Some(&chamber_id(FEAT)),
        "one arming at a time: the worktree replaces the Card"
    );
}

#[test]
fn a8_esc_an_overlay_and_an_emitted_action_end_a_worktrees_arming_and_navigation_keeps_it() {
    let fixture = Fixture::with_worktrees("feat");
    let feat = Selection::Chamber(chamber_id(FEAT));

    let mut ui = UiState::new();
    arm_feat_by_clicks(&fixture, &mut ui, 40);
    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert!(ui.armed().is_none(), "esc disarms");
    assert_eq!(ui.selection(), Some(&feat), "and keeps the selection");

    arm_feat_by_clicks(&fixture, &mut ui, 40);
    for step in ['k', 'j'] {
        assert_eq!(
            handle_key(key(KeyCode::Char(step)), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_some(), "`{step}` keeps the arming");
    }
    assert_eq!(
        handle_key(key(KeyCode::Enter), &mut ui, &fixture.view()),
        KeyOutcome::Act(Intent::GoToChamber {
            chamber: chamber_id(FEAT),
            choice: GoChoice::NewTab,
        }),
        "enter on the armed worktree goes there"
    );
    assert!(
        ui.armed().is_none(),
        "an emitted action from the bare sidebar disarms"
    );

    arm_feat_by_clicks(&fixture, &mut ui, 40);
    let _ = handle_key(key(KeyCode::Char('?')), &mut ui, &fixture.view());
    assert_eq!(ui.overlay(), &Overlay::Help);
    assert!(ui.armed().is_none(), "an overlay opening disarms");
}

#[test]
fn a8_ctrl_t_on_a_worktree_row_arms_nothing_and_says_why() {
    // R11: `ctrl-t` means "cast it at a pane", and a worktree is never Cast.
    let fixture = Fixture::with_worktrees("feat");
    for words in [Words::Necromancer, Words::Plain] {
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        ui.select(Selection::Chamber(chamber_id(FEAT)));
        assert_eq!(
            handle_key(ctrl('t'), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert!(ui.armed().is_none(), "{words:?}: ctrl-t arms no worktree");
        assert_eq!(
            ui.flash().map(|flash| flash.text.full.as_str()),
            Some(Phrase::WorktreeNotCastable.display(words)),
            "{words:?}: the flash says why"
        );

        // An arming already there is left as it was.
        ui.arm(
            ArmedSubject::Card(card_id("live")),
            "refactor the parser",
            &fixture.panes,
        );
        assert_eq!(
            handle_key(ctrl('t'), &mut ui, &fixture.view()),
            KeyOutcome::Handled
        );
        assert_eq!(
            ui.armed().and_then(agentlemancer_ui::Armed::card),
            Some(&card_id("live")),
            "{words:?}"
        );
    }
    assert_ne!(
        Phrase::WorktreeNotCastable.display(Words::Necromancer),
        Phrase::WorktreeNotCastable.display(Words::Plain)
    );
}

#[test]
fn a8_a_click_on_a_selected_worktrees_arrow_folds_it_and_never_arms() {
    // Slice 4's fold zone keeps its meaning on a selected worktree row: the arrow is a fold.
    let fixture = Fixture::with_worktrees("feat");
    let mut ui = UiState::new();
    ui.select(Selection::Chamber(chamber_id(PROJ)));
    let row = worktree_row(&fixture, &ui, 40, "⌂ main");
    assert!(matches!(
        handle_mouse(
            mouse_at(MouseButton::Left, 1, row, false),
            &mut ui,
            &fixture.view(),
            40,
            HEIGHT
        ),
        KeyOutcome::Act(Intent::SetFold { .. })
    ));
    assert!(ui.armed().is_none(), "the arrow folds, never arms");
}

/// Every width the acceptance contract names (Arc 18 intent, "every tier at 40, 79, 80, 92, 104,
/// 105, 124, 125 and 187"): S, M, the list's cap, and the revealed pane's short form and facts.
const CONTRACT_WIDTHS: [u16; 9] = [40, 79, 80, 92, 104, 105, 124, 125, 187];

/// Draws `ui` at `width` and asserts the armed `ψ feat` row is washed in the theme's
/// `surface.armed_chamber` across the whole list and opens with the tier's armed-worktree mark in
/// `state.idle`; `⌂ main` wears neither; and the `other work` agent row wears `selection_tint`
/// across the list when `other_selected`, and not otherwise.
fn assert_armed_worktree_frame(
    fixture: &Fixture,
    ui: &UiState,
    width: u16,
    (selection_tint, other_selected): (ratatui::style::Color, bool),
    context: &str,
) {
    let theme = ui.design().theme();
    let tier = ui.design().glyphs().tier();
    let tint = theme.color(RoleName::SurfaceArmedChamber);
    let frame = buffer(fixture, ui, width);
    let list = width.min(LIST_CAP);
    let symbol = |x: u16, y: u16| frame.cell((x, y)).map(ratatui::buffer::Cell::symbol);
    let bg = |x: u16, y: u16| frame.cell((x, y)).map(|cell| cell.bg);
    let row_of = |glyph: &str, name: &str| {
        (0..HEIGHT)
            .find(|&y| symbol(3, y) == Some(glyph) && symbol(5, y) == Some(name))
            .unwrap_or_else(|| panic!("{context}: no {glyph} row"))
    };
    let y = row_of(tier.structure(Structure::ChamberLinked), "f");
    for x in 0..list {
        assert_eq!(bg(x, y), Some(tint), "{context}: cell {x} of the armed row");
    }
    assert_eq!(
        symbol(0, y),
        Some(tier.structure(Structure::ArmedChamber)),
        "{context}: the mark at column 0"
    );
    assert_eq!(
        frame.cell((0, y)).map(|cell| cell.fg),
        Some(theme.color(RoleName::StateIdle)),
        "{context}: the mark in state.idle"
    );
    let main = row_of(tier.structure(Structure::ChamberMain), "m");
    assert_ne!(
        bg(5, main),
        Some(tint),
        "{context}: only the armed worktree is washed"
    );
    assert_ne!(
        symbol(0, main),
        Some(tier.structure(Structure::ArmedChamber)),
        "{context}: only the armed worktree is marked"
    );
    let other = (0..HEIGHT)
        .find(|&y| {
            (0..list)
                .map(|x| symbol(x, y).unwrap_or(" "))
                .collect::<String>()
                .contains("other work")
        })
        .unwrap_or_else(|| panic!("{context}: no `other work` agent row"));
    for x in 0..list {
        if other_selected {
            assert_eq!(
                bg(x, other),
                Some(selection_tint),
                "{context}: cell {x} of the selected agent row"
            );
        } else {
            assert_ne!(
                bg(x, other),
                Some(selection_tint),
                "{context}: cell {x} of an unselected agent row"
            );
        }
    }
}

#[test]
fn a8_the_armed_worktree_row_is_washed_in_its_own_tint_behind_its_mark_in_every_tier_and_theme() {
    // R9, R10: the whole armed worktree row in `surface.armed_chamber` — over the selection
    // tint, focused or not — and the tier's mark at column 0 in `state.idle`.
    // EXTENDED (review s5-arm F-2): every contract width, both `PaneFocus` values, and the arming
    // after `k` (and `k k j`) moved the selection to another row — the armed row keeps its tint
    // and mark, and the selected row keeps the selection tint of the pane's focus (navigation
    // leaves an arming).
    let fixture = Fixture::with_worktrees("feat");
    let feat = chamber_id(FEAT);
    for choice in ThemeChoice::ALL {
        let loaded = theme(choice).expect("a shipped theme loads");
        for tier in GlyphTier::ALL {
            let glyphs = Glyphs::new(tier, PerState::default());
            for (focus, selection_tint) in [
                (PaneFocus::Focused, RoleName::SurfaceSelection),
                (PaneFocus::Unfocused, RoleName::SurfaceSelectionIdle),
            ] {
                let selection_tint = loaded.color(selection_tint);
                // No navigation (the armed row is the selection), `k` (the agent row above), and
                // `k k j` (up past it, then back down onto it).
                for keys in [&[][..], &['k'][..], &['k', 'k', 'j'][..]] {
                    let navigated = !keys.is_empty();
                    for width in CONTRACT_WIDTHS {
                        let mut ui = UiState::with_design(Design::new(loaded.clone(), glyphs));
                        ui.set_focus(focus);
                        ui.set_frame_size(width, HEIGHT);
                        ui.select(Selection::Chamber(feat.clone()));
                        let label = format!("{} feat", tier.structure(Structure::ChamberLinked));
                        ui.arm(ArmedSubject::Chamber(feat.clone()), &label, &fixture.panes);
                        let context = format!("{choice:?} {tier:?} {focus:?} at {width} {keys:?}");
                        for step in keys {
                            assert_eq!(
                                handle_key(key(KeyCode::Char(*step)), &mut ui, &fixture.view()),
                                KeyOutcome::Handled,
                                "{context}"
                            );
                        }
                        if navigated {
                            assert_eq!(
                                ui.selection(),
                                Some(&Selection::Card(card_id("other"))),
                                "{context}: the selection is on the agent row above"
                            );
                            assert_eq!(
                                ui.armed().and_then(agentlemancer_ui::Armed::chamber),
                                Some(&feat),
                                "{context}: navigation keeps the arming"
                            );
                        }
                        assert_armed_worktree_frame(
                            &fixture,
                            &ui,
                            width,
                            (selection_tint, navigated),
                            &context,
                        );
                    }
                }
            }
        }
    }
    for (tier, mark) in [
        (GlyphTier::Unicode, "⇨"),
        (GlyphTier::NerdFont, "⇨"),
        (GlyphTier::Ascii, "$"),
    ] {
        assert_eq!(tier.structure(Structure::ArmedChamber), mark, "{tier:?}");
    }
}

#[test]
fn a8_the_footer_names_the_armed_worktree_by_its_inert_short_name_or_its_project() {
    // The short name is cut from another program's bytes: it reaches the footer minted inert.
    let hostile = "f\u{1b}t";
    let fixture = Fixture::with_worktrees(hostile);
    let inert = InertText::from_untrusted(hostile).as_str().to_owned();
    assert_ne!(
        inert, hostile,
        "the fixture's short name has a byte to neutralise"
    );
    let linked = format!("ψ {inert}");
    for (words, label) in [(Words::Necromancer, "armed"), (Words::Plain, "picked")] {
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        for _select_then_arm in 0..2 {
            let _ = click_worktree(&fixture, &mut ui, 40, &linked);
        }
        assert_eq!(
            footer(&fixture, &ui),
            format!("{label} {linked}"),
            "{words:?}"
        );
        assert!(!footer(&fixture, &ui).contains('\u{1b}'));

        // The project's own folder is named by its project.
        let mut ui = UiState::new();
        ui.set_mode(mode_of(words));
        for _select_then_arm in 0..2 {
            let _ = click_worktree(&fixture, &mut ui, 40, "⌂ main");
        }
        assert_eq!(
            footer(&fixture, &ui),
            format!("{label} ⌂ proj"),
            "{words:?}"
        );
    }
}

/// The theme mode that speaks `words` (ADR-0051: the mode chooses the words). EDITED (Arc 20
/// slice 4): every `set_words(words)` here became `set_mode(mode_of(words))`.
fn mode_of(words: Words) -> agentlemancer_ui::ThemeMode {
    match words {
        Words::Plain => agentlemancer_ui::ThemeMode::Plain,
        Words::Necromancer => agentlemancer_ui::ThemeMode::Immersive,
    }
}
