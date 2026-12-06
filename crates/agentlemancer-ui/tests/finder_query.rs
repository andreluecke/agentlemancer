//! **Finder v2a, the query surface** (`ADR-0016`) as a spec: what a typed query selects, what
//! order the survivors come back in, what `enter` does to the row under the cursor, and what the
//! title row says about how much was narrowed.
//!
//! Pure tests — no terminal beyond `TestBackend`, no backend, no I/O, no temp dirs. The fixture is
//! one sidebar-shaped `Derived` against a Catalog that is deliberately wider than it, so every
//! claim below is about a surface that spans both.
//!
//! The core's own module (`agentlemancer_core::finder`) owns parsing, ranking and the enrichment
//! planner; this file owns the seams the user actually touches.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, HarnessKind,
    ListingProvenance, SessionId, Standing, StateReason, TickId, Timestamp, TrackingState,
    TreeKind, WorktreeBadge,
};
use agentlemancer_core::finder::{
    ENRICHMENT_PROBES_PER_TICK, Enrichment, FinderSort, FolderFacts, plan_enrichment,
};
use agentlemancer_core::git_facts::{BranchName, ChamberFacts, GitAnswer};
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_core::plan::{Intent, RepoRoot};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogEntry, CatalogView, CockpitFacts, FinderCard, FinderItem, FinderPick, FinderRequest,
    FinderScope, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, MouseButton, MouseEvent,
    MouseEventKind, Notices, Overlay, RoleName, StateSince, UiState, UiView, draw,
    finder_body_height, finder_count_text, finder_sort_at, finder_sort_text, finder_title_right,
    handle_key, handle_mouse, visible_finder_cards,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const SCRATCH: &str = "/w/scratch";
const GONE: &str = "/w/gone";
/// When the Catalog snapshot was taken. Every age below is measured back from this.
const REFRESHED: i64 = 1_700_000_000_000;

const SECOND: i64 = 1_000;

// ---- fixture -----------------------------------------------------------------------------------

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

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn card(id: CardId, state: CardState, folder: &str, title: &str) -> Card {
    Card {
        id,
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

fn entry(
    id: CardId,
    title: &str,
    folder: &str,
    age_millis: i64,
    standing: Option<Standing>,
) -> CatalogEntry {
    CatalogEntry {
        id,
        title: title.to_owned(),
        alias: None,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(REFRESHED - age_millis)),
        standing,
        superseded: false,
    }
}

struct Fixture {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Fixture {
    fn new() -> Self {
        let derived = Derived {
            tick: TickId::new(TICK),
            crypts: vec![Crypt {
                id: CryptId::new(PathBuf::from(PROJ)),
                title: "proj".to_owned(),
                cards: vec![claude("s-busy"), claude("s-dead")],
                kind: agentlemancer_core::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            }],
            cards: vec![
                Card {
                    worktree: Some(WorktreeBadge::from_untrusted("proj-fix", "parser-fix")),
                    ..card(claude("s-busy"), CardState::Busy, PROJ, "parser rewrite")
                },
                card(claude("s-dead"), CardState::Dead, PROJ, "docs pass"),
            ],
            hidden_crypts: Vec::new(),
        };
        let entries = vec![
            // Newest.
            entry(
                claude("s-busy"),
                "parser rewrite",
                PROJ,
                SECOND,
                Some(Standing::Raised),
            ),
            entry(
                claude("s-buried"),
                "old parser notes",
                PROJ,
                2 * SECOND,
                Some(Standing::Buried),
            ),
            entry(
                claude("s-dead"),
                "docs pass",
                PROJ,
                3 * SECOND,
                Some(Standing::Raised),
            ),
            // Never chosen either way, and in a folder nothing else is in.
            entry(
                opencode("s-loose"),
                "scratch parser",
                SCRATCH,
                4 * SECOND,
                None,
            ),
            // Oldest, and its folder is the one a probe will report missing.
            entry(opencode("s-gone"), "vanished work", GONE, 5 * SECOND, None),
        ];
        let catalog = CatalogView {
            entries,
            skipped: Vec::new(),
            refreshed_at: Some(Timestamp::new(REFRESHED)),
            home: None,
            enrichment: Enrichment::new(),
        };
        Self {
            derived,
            tracking: TrackingState::default(),
            catalog,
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

    fn cards(&self, query: &str, sort: FinderSort) -> Vec<FinderCard> {
        self.catalog.finder_cards(
            &FinderRequest {
                query,
                scope: None,
                sort,
            },
            &self.derived,
        )
    }

    /// The Finder's rows as the overlay draws them: the Session rows, then the hidden-project
    /// rows — of which this fixture has none.
    fn items(&self, query: &str, sort: FinderSort) -> Vec<FinderItem> {
        self.catalog.finder_items(
            &FinderRequest {
                query,
                scope: None,
                sort,
            },
            &self.derived,
        )
    }
}

#[test]
fn a_worktree_badge_and_finder_row_carry_the_same_inert_branch_text() {
    let mut fixture = Fixture::new();
    let badge = WorktreeBadge::from_untrusted("proj-fix", "parser\u{202e}fix");
    fixture.derived.cards[0].worktree = Some(badge.clone());

    assert!(
        !badge.label().contains('\u{202e}'),
        "the displayed badge must not carry a bidi-format character: {:?}",
        badge.label()
    );

    // R2: the Finder works on the scrubbed presentation value, never on the raw one. The branch
    // is a *scoring and attribution* field, not one of the four free-text haystacks
    // `CatalogView::matches` has always promised (title, alias, folder, placeholder), so the row
    // is reached by its title and the branch text is read off the result. Asserting that a branch
    // query *filters* would assert a capability the Finder has never had — which is what the
    // first version of this test did, and why it failed (Arc 9, operator-corrected).
    let cards = fixture.cards("parser", FinderSort::Match);
    let row = cards
        .iter()
        .find(|card| card.id.session.as_str() == "s-busy")
        .unwrap_or_else(|| panic!("the busy Card's own title contains `parser`"));
    assert_eq!(
        row.branch.as_deref(),
        Some(badge.branch.as_str()),
        "the Finder row must carry the same inert branch text the badge displays"
    );
    assert!(
        !row.branch
            .as_deref()
            .is_some_and(|branch| branch.contains('\u{202e}')),
        "no bidi-format character may reach the Finder: {:?}",
        row.branch
    );
}

#[test]
fn a_listed_branch_reaches_the_finder_as_the_same_inert_text_a_badge_would() {
    // Seen live on 2026-10-16: the Finder's branch is the worktree row's when one lists it (a main
    // checkout has no badge), and R2 holds for it as for the badge — the scrubbed presentation
    // value, never the raw bytes, so a branch ranks by what the table shows (review desk-fixes
    // F-1: the raw listing text scored 0 where the badge's identical display scored 120).
    let mut fixture = Fixture::new();
    fixture.derived.cards[0].worktree = None;
    fixture.derived.crypts[0].chambers = vec![Chamber {
        id: ChamberId::new(PathBuf::from(PROJ)),
        short: "main".to_owned(),
        title: "proj".to_owned(),
        branch: Some(BranchName::new("parser\u{202e}fix".to_owned())),
        main: true,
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
        cards: vec![claude("s-busy")],
        places: Vec::new(),
    }];
    let badge = WorktreeBadge::from_untrusted("proj", "parser\u{202e}fix");

    let cards = fixture.cards("parser", FinderSort::Match);
    let row = cards
        .iter()
        .find(|card| card.id.session.as_str() == "s-busy")
        .unwrap_or_else(|| panic!("the busy Card's own title contains `parser`"));
    assert_eq!(
        row.branch.as_deref(),
        Some(badge.branch.as_str()),
        "the listed branch carries the text a badge of the same branch displays"
    );
}

fn sessions(cards: &[FinderCard]) -> Vec<&str> {
    cards.iter().map(|card| card.id.session.as_str()).collect()
}

/// The Session row `item` is. The fixture hides no project, so a hidden-project row here is a
/// fixture bug, not a case to skip.
fn session_row(item: &FinderItem) -> &FinderCard {
    match item {
        FinderItem::Session(card) => card,
        FinderItem::Crypt(crypt) => panic!("the fixture hides no project, yet drew {crypt:?}"),
    }
}

fn open_finder(fixture: &Fixture) -> UiState {
    let mut ui = UiState::new();
    let outcome = handle_key(typed('f'), &mut ui, &fixture.view());
    assert_eq!(outcome, KeyOutcome::Handled, "`f` opens the Finder");
    ui
}

fn finder_state(ui: &UiState) -> (String, Option<CardId>) {
    match ui.overlay() {
        Overlay::Finder {
            query, selected, ..
        } => (
            query.clone(),
            selected.as_ref().map(|pick| match pick {
                FinderPick::Session(id) => id.clone(),
                FinderPick::Crypt(crypt) => {
                    panic!("the fixture hides no project, yet the Finder picked {crypt:?}")
                }
            }),
        ),
        other => panic!("the Finder is not open: {other:?}"),
    }
}

fn type_query(ui: &mut UiState, view: &UiView<'_>, text: &str) {
    for ch in text.chars() {
        let _ = handle_key(typed(ch), ui, view);
    }
}

/// Draws one frame and returns its lines, trailing blanks trimmed.
fn rendered(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Vec<String> {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            let line: String = (0..width)
                .map(|x| buffer.cell((x, y)).map_or(" ", Cell::symbol))
                .collect();
            line.trim_end().to_owned()
        })
        .collect()
}

/// The row a drawn frame's first matching line sits on, as a `u16` the buffer can be indexed by.
fn row_of(frame: &[String], what: &str, matching: impl Fn(&str) -> bool) -> u16 {
    for (index, line) in frame.iter().enumerate() {
        if matching(line) {
            return u16::try_from(index)
                .unwrap_or_else(|_| panic!("a frame taller than u16::MAX rows"));
        }
    }
    panic!("no line in the frame is {what}: {frame:?}");
}

/// The foreground colours of one drawn row, cell by cell.
fn row_colors(
    width: u16,
    height: u16,
    row: u16,
    view: &UiView<'_>,
    ui: &UiState,
) -> Vec<ratatui::style::Color> {
    let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    let buffer = terminal.backend().buffer();
    (0..width)
        .map(|x| {
            buffer
                .cell((x, row))
                .map_or(ratatui::style::Color::Reset, |cell| cell.fg)
        })
        .collect()
}

// ---- order -------------------------------------------------------------------------------------

#[test]
fn an_empty_query_is_pinned_newest_first() {
    // There is nothing to be relevant to, so relevance cannot decide anything and recency does.
    let fixture = Fixture::new();
    assert_eq!(
        sessions(&fixture.cards("", FinderSort::Match)),
        vec!["s-busy", "s-buried", "s-dead", "s-loose", "s-gone"]
    );
}

#[test]
fn with_no_free_text_the_two_orders_agree() {
    // Which is exactly why the toggle is not offered: it would be a control that changes nothing.
    let fixture = Fixture::new();
    assert_eq!(
        sessions(&fixture.cards("st:", FinderSort::Match)),
        sessions(&fixture.cards("st:", FinderSort::Age))
    );
}

#[test]
fn free_text_reranks_and_the_age_toggle_undoes_it() {
    // `parser rewrite` is a title *prefix* hit (400); `old parser notes` is a word-start (300);
    // `scratch parser` is a word-start too but older. Age order puts them back in Catalog time.
    let fixture = Fixture::new();
    assert_eq!(
        sessions(&fixture.cards("parser", FinderSort::Match)),
        vec!["s-busy", "s-buried", "s-loose"]
    );
    assert_eq!(
        sessions(&fixture.cards("parser", FinderSort::Age)),
        vec!["s-busy", "s-buried", "s-loose"],
        "same here, because the fixture's ages already agree — the next test separates them"
    );
}

#[test]
fn the_age_toggle_drops_the_score_entirely() {
    let fixture = Fixture::new();
    // "docs" hits `docs pass` (a prefix, 400) and nothing else; "pass" hits it too. A query that
    // scores the *older* row best is what separates the two orders.
    let matched = fixture.cards("s", FinderSort::Match);
    let aged = fixture.cards("s", FinderSort::Age);
    let by_match = sessions(&matched);
    let by_age = sessions(&aged);
    assert_ne!(
        by_match, by_age,
        "a query every row answers differently must order differently under the two sorts"
    );
    assert_eq!(
        by_age.first(),
        Some(&"s-busy"),
        "age order is newest first, whatever anything scored"
    );
}

// ---- selection follows identity ------------------------------------------------------------------

#[test]
fn selection_follows_identity_across_a_rerank() {
    // The successor to the retired order invariant: the selection is a `CardId`, so a rerank moves
    // the row and the selection moves with it. It does **not** stay on row number 2.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());

    // Walk down to `s-dead`, third in the empty-query order.
    let _ = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());
    let _ = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());
    let (_query, selected) = finder_state(&ui);
    assert_eq!(
        selected.as_ref().map(|id| id.session.as_str()),
        Some("s-dead")
    );

    // Now narrow to something `s-dead` still answers. It is now the *only* row, so its row number
    // changed; its identity did not.
    type_query(&mut ui, &fixture.view(), "docs");
    let (query, selected) = finder_state(&ui);
    assert_eq!(query, "docs");
    assert_eq!(
        selected.as_ref().map(|id| id.session.as_str()),
        Some("s-dead"),
        "the selection followed the Session, not the row number"
    );
}

#[test]
fn a_selection_that_stops_matching_re_anchors_to_the_top_match() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let _ = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());
    assert_eq!(
        finder_state(&ui).1.map(|id| id.session.as_str().to_owned()),
        Some("s-buried".to_owned())
    );

    type_query(&mut ui, &fixture.view(), "docs");
    assert_eq!(
        finder_state(&ui).1.map(|id| id.session.as_str().to_owned()),
        Some("s-dead".to_owned()),
        "the previous selection is gone, so the top match takes it — never a stale row number"
    );
}

#[test]
fn a_query_that_matches_nothing_leaves_no_selection_rather_than_a_wrong_one() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "zzz");
    assert_eq!(finder_state(&ui).1, None);
}

// ---- state-dependent enter -----------------------------------------------------------------------

#[test]
fn enter_on_a_raised_row_jumps_and_closes() {
    // It has a Card, so it has a place to go. `ADR-0005`'s "enter is Jump and only Jump" is scoped
    // to the sidebar; here the two surfaces genuinely differ, and this is the half that agrees.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Jump {
            card: claude("s-busy")
        })
    );
    assert_eq!(*ui.overlay(), Overlay::None, "a Jump leaves the Finder");
}

#[test]
fn enter_on_an_unraised_row_raises_stays_open_and_keeps_the_selection() {
    // Repeatable: Raise several in a row, `esc` is the way out. And the selection stays on the row
    // that just earned its badge — moving off it would hide the only feedback the key produced.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "vanished");
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Raise {
            session: opencode("s-gone")
        })
    );
    let (query, selected) = finder_state(&ui);
    assert_eq!(
        query, "vanished",
        "the Finder is still open, still filtered"
    );
    assert_eq!(
        selected.as_ref().map(|id| id.session.as_str()),
        Some("s-gone"),
        "and still pointing at the Session the keystroke changed"
    );
}

#[test]
fn enter_on_a_buried_row_raises_it_rather_than_jumping() {
    // A buried Session has no Card, whatever its badge says; Raise is what brings it back.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "notes");
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Raise {
            session: claude("s-buried")
        })
    );
    assert!(matches!(ui.overlay(), Overlay::Finder { .. }));
}

#[test]
fn a_just_buried_row_raises_even_while_this_ticks_derived_still_holds_its_card() {
    // The one-tick window wave 31 closed for the *state*, closed here for the *verb*: between a
    // Bury landing in `TrackingState` and the next `reconcile` dropping the Card, `derived` still
    // names that Session. A row drawn `Unknown · buried` whose key line offered `enter jump`, and
    // whose `enter` then Jumped into the pane the user had just put away, was that window wearing
    // a different hat.
    let mut fixture = Fixture::new();
    // `s-busy` is Raised *and* has a Card. Bury it in the Catalog only — exactly what the tick
    // after the Bury looks like.
    for entry in &mut fixture.catalog.entries {
        if entry.id == claude("s-busy") {
            entry.standing = Some(Standing::Buried);
        }
    }
    assert!(
        fixture
            .derived
            .cards
            .iter()
            .any(|c| c.id == claude("s-busy")),
        "the fixture's whole point: `derived` has not caught up yet"
    );

    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "rewrite");
    assert_eq!(
        finder_state(&ui).1.map(|id| id.session.as_str().to_owned()),
        Some("s-busy".to_owned())
    );

    // The row says `buried`, so the key line must say Raise...
    let frame = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(
        frame.contains(Term::BuriedBadge.display(ui.words())),
        "{frame}"
    );
    assert!(
        frame.contains(Phrase::FinderKeys.display(ui.words())),
        "the key line must not offer a Jump into a pane the user just put away:\n{frame}"
    );

    // ...and `enter` must agree with the label it drew.
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());
    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Raise {
            session: claude("s-busy")
        }),
        "a Session the user has put away is not Raised, whatever `derived` still holds"
    );
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "and a Raise stays open"
    );
}

#[test]
fn a_just_buried_row_carries_no_card_derived_badge_while_its_card_lingers() {
    // The badge half of the same one-tick window. Six of the eight badge values are facts about a
    // Card (`BadgeFacet::only_on_raised_rows`), so a Session the user has just put away must stop
    // matching them the moment it is buried — not one tick later, when `reconcile` gets around to
    // dropping the Card. `buried` is the one it *must* still match, because that is the fact.
    let mut fixture = Fixture::new();
    for entry in &mut fixture.catalog.entries {
        if entry.id == claude("s-busy") {
            entry.standing = Some(Standing::Buried);
        }
    }
    assert!(
        fixture
            .derived
            .cards
            .iter()
            .any(|c| c.id == claude("s-busy")),
        "the fixture's whole point: `derived` has not caught up yet"
    );

    // `s-busy` is the fixture's worktree Card, so `b:worktree` is exactly the claim at risk.
    for facet in [
        "b:worktree",
        "b:raised",
        "b:shadowrealm",
        "b:contested",
        "b:lineage",
    ] {
        assert!(
            !sessions(&fixture.cards(facet, FinderSort::Match)).contains(&"s-busy"),
            "`{facet}` must not match a Session the user has put away"
        );
    }
    assert!(
        sessions(&fixture.cards("b:buried", FinderSort::Match)).contains(&"s-busy"),
        "and the one badge it does carry is the one that is true"
    );
}

#[test]
fn the_key_line_names_the_verb_enter_would_actually_perform() {
    // A Finder that always said "raise" would offer to Raise a Session that already has a Card.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let raised = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(
        raised.contains(Phrase::FinderKeysRaised.display(ui.words())),
        "the top row is Raised:\n{raised}"
    );

    type_query(&mut ui, &fixture.view(), "vanished");
    let unraised = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(
        unraised.contains(Phrase::FinderKeys.display(ui.words())),
        "this one has no Card:\n{unraised}"
    );
}

// ---- the sort toggle ------------------------------------------------------------------------------

#[test]
fn the_sort_is_match_by_default() {
    assert_eq!(UiState::new().finder_sort(), FinderSort::Match);
}

#[test]
fn the_sort_resets_to_match_on_every_open() {
    // A sticky sort is invisible state.
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "parser");
    let _ = handle_key(ctrl('s'), &mut ui, &fixture.view());
    assert_eq!(ui.finder_sort(), FinderSort::Age);

    let _ = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    let _ = handle_key(typed('f'), &mut ui, &fixture.view());
    assert_eq!(
        ui.finder_sort(),
        FinderSort::Match,
        "a fresh Finder starts at match, whatever the last one ended on"
    );
}

#[test]
fn ctrl_s_flips_the_sort_and_flips_it_back() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "parser");
    let _ = handle_key(ctrl('s'), &mut ui, &fixture.view());
    assert_eq!(ui.finder_sort(), FinderSort::Age);
    let _ = handle_key(ctrl('s'), &mut ui, &fixture.view());
    assert_eq!(ui.finder_sort(), FinderSort::Match);
}

#[test]
fn ctrl_s_keeps_the_finder_open_and_the_selection_by_identity() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "parser");
    let before = finder_state(&ui).1;
    let _ = handle_key(ctrl('s'), &mut ui, &fixture.view());
    let (query, after) = finder_state(&ui);
    assert_eq!(query, "parser");
    assert_eq!(before, after);
}

#[test]
fn ctrl_s_with_no_free_text_says_why_and_changes_nothing() {
    // A key that silently does nothing is how a user learns to distrust the screen (wave 23).
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let outcome = handle_key(ctrl('s'), &mut ui, &fixture.view());
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.finder_sort(), FinderSort::Match);
    let flash = ui
        .flash()
        .unwrap_or_else(|| panic!("a refusal was reported"));
    assert!(
        flash.text.full.contains("nothing to rank"),
        "said: {}",
        flash.text.full
    );
}

#[test]
fn a_facet_only_query_still_counts_as_no_free_text_for_the_toggle() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "st:dead");
    let _ = handle_key(ctrl('s'), &mut ui, &fixture.view());
    assert_eq!(
        ui.finder_sort(),
        FinderSort::Match,
        "facets narrow; they do not make anything relevant"
    );
}

// ---- the title row --------------------------------------------------------------------------------

#[test]
fn the_count_is_n_shown_of_m_in_scope_before_filters() {
    let fixture = Fixture::new();
    assert_eq!(finder_count_text(3, 5), "3 of 5");
    assert_eq!(
        fixture.catalog.scope_total(None),
        5,
        "the whole Catalog, before any query"
    );
    let scope = FinderScope {
        crypt: CryptId::new(PathBuf::from(PROJ)),
        title: "proj".to_owned(),
    };
    assert_eq!(
        fixture.catalog.scope_total(Some(&scope)),
        3,
        "a scope narrows the denominator; a query never does"
    );
}

#[test]
fn the_title_row_draws_the_count() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let frame = rendered(40, 12, &fixture.view(), &ui);
    assert!(frame[0].contains("5 of 5"), "title row was: {:?}", frame[0]);
}

#[test]
fn the_sort_indicator_is_drawn_only_when_there_is_free_text() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    let empty = rendered(40, 12, &fixture.view(), &ui);
    assert!(
        !empty[0].contains(finder_sort_text(FinderSort::Match, ui.words())),
        "no dead toggle offering a choice that is not there: {:?}",
        empty[0]
    );

    type_query(&mut ui, &fixture.view(), "parser");
    let typed_in = rendered(40, 12, &fixture.view(), &ui);
    assert!(
        typed_in[0].contains(finder_sort_text(FinderSort::Match, ui.words())),
        "title row was: {:?}",
        typed_in[0]
    );
}

#[test]
fn the_title_row_layout_drops_the_sort_before_the_count_and_the_count_before_find() {
    // `find` and `✕` are never crowded out; the sort indicator gives way first.
    let wide =
        finder_title_right(40, "3 of 5", Some("match")).unwrap_or_else(|| panic!("fits at 40"));
    assert!(wide.sort.is_some());

    let narrow = finder_title_right(18, "300 of 4000", Some("match"))
        .unwrap_or_else(|| panic!("count still fits"));
    assert!(
        narrow.sort.is_none(),
        "the indicator gave way before the count did"
    );

    assert_eq!(
        finder_title_right(10, "300 of 4000", Some("match")),
        None,
        "and the count gives way rather than crowd `find` off its own row"
    );
}

#[test]
fn the_sort_indicator_is_clickable_exactly_where_it_is_drawn() {
    let right = finder_title_right(40, "3 of 5", Some("match")).unwrap_or_else(|| panic!("fits"));
    let (start, width) = right.sort.unwrap_or_else(|| panic!("drawn"));
    assert!(finder_sort_at(40, "3 of 5", Some("match"), start));
    assert!(finder_sort_at(
        40,
        "3 of 5",
        Some("match"),
        start + width - 1
    ));
    assert!(!finder_sort_at(40, "3 of 5", Some("match"), start - 1));
    assert!(!finder_sort_at(40, "3 of 5", Some("match"), start + width));
    assert!(
        !finder_sort_at(40, "3 of 5", None, start),
        "a control that is not on screen cannot be clicked"
    );
}

#[test]
fn a_click_on_the_sort_indicator_flips_the_sort() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "parser");

    let shown = fixture.cards("parser", ui.finder_sort()).len();
    let count = finder_count_text(shown, fixture.catalog.scope_total(None));
    let sort = finder_sort_text(ui.finder_sort(), ui.words());
    let (start, _width) = finder_title_right(40, &count, Some(sort))
        .unwrap_or_else(|| panic!("fits"))
        .sort
        .unwrap_or_else(|| panic!("drawn"));

    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: start,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let outcome = handle_mouse(click, &mut ui, &fixture.view(), 40, 12);
    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.finder_sort(),
        FinderSort::Age,
        "a click and `ctrl-s` are one gesture with two spellings"
    );
}

#[test]
fn the_sort_word_reads_in_both_vocabularies() {
    for words in Words::ALL {
        assert!(
            !finder_sort_text(FinderSort::Match, words).is_empty(),
            "expected a non-empty result"
        );
        assert!(
            !finder_sort_text(FinderSort::Age, words).is_empty(),
            "expected a non-empty result"
        );
    }
}

// ---- state facets, honestly --------------------------------------------------------------------

#[test]
fn state_unknown_finds_a_buried_session_and_state_dead_does_not() {
    // A buried Session's state is `Unknown` structurally: that IS its honest state, and the facet
    // never claims knowledge agentlemancer does not have.
    let fixture = Fixture::new();
    assert!(
        sessions(&fixture.cards("st:unknown", FinderSort::Match)).contains(&"s-buried"),
        "buried is Unknown, and `st:unknown` is how you find it"
    );
    assert!(
        !sessions(&fixture.cards("st:dead", FinderSort::Match)).contains(&"s-buried"),
        "guessing Dead would be the cardinal lie in the one place a user hunts lost agents"
    );
    assert_eq!(
        sessions(&fixture.cards("st:dead", FinderSort::Match)),
        vec!["s-dead"],
        "only a Raised Dead Session is Dead"
    );
}

#[test]
fn the_badge_facet_matches_only_rows_that_honestly_carry_the_badge() {
    let fixture = Fixture::new();
    assert_eq!(
        sessions(&fixture.cards("b:worktree", FinderSort::Match)),
        vec!["s-busy"]
    );
    assert_eq!(
        sessions(&fixture.cards("b:buried", FinderSort::Match)),
        vec!["s-buried"]
    );
    assert!(
        sessions(&fixture.cards("b:shadowrealm", FinderSort::Match)).is_empty(),
        "no row in the fixture is parked, and no Catalog-only row may claim to be"
    );
}

#[test]
fn the_crypt_facet_spans_the_whole_catalog_not_just_what_is_on_screen() {
    // `scratch` has no Crypt in the sidebar at all — no Card lives there — and its Session is
    // still found by `c:scratch`, because a Crypt title is a pure function of a folder.
    let fixture = Fixture::new();
    assert!(
        !fixture
            .derived
            .crypts
            .iter()
            .any(|crypt| crypt.title == "scratch"),
        "the fixture has no scratch Crypt on screen"
    );
    assert_eq!(
        sessions(&fixture.cards("c:scratch", FinderSort::Match)),
        vec!["s-loose"]
    );
}

#[test]
fn an_unknown_key_narrows_as_free_text_and_never_errors() {
    let fixture = Fixture::new();
    assert!(
        fixture
            .cards("nonsense:value", FinderSort::Match)
            .is_empty(),
        "it is a word, and no row holds it"
    );
    assert_eq!(
        sessions(&fixture.cards("", FinderSort::Match)).len(),
        5,
        "and nothing was refused along the way"
    );
}

// ---- the gone-folder marker ----------------------------------------------------------------------

fn with_gone_folder_probed(fixture: &mut Fixture) {
    fixture.catalog.enrichment.record(
        PathBuf::from(GONE),
        FolderFacts {
            exists: false,
            repo_root: RepoRoot::Unknown,
        },
    );
    fixture.catalog.enrichment.publish();
}

#[test]
fn a_probed_missing_folder_wears_the_marker_in_both_vocabularies() {
    let mut fixture = Fixture::new();
    with_gone_folder_probed(&mut fixture);

    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "vanished");
    ui.set_mode(agentlemancer_ui::ThemeMode::Immersive);
    let necromancer = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(
        necromancer.contains("no crypt"),
        "necromancer marker missing:\n{necromancer}"
    );

    ui.set_mode(agentlemancer_ui::ThemeMode::Plain);
    let plain = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(
        plain.contains("no folder"),
        "plain marker missing:\n{plain}"
    );
    assert!(
        !plain.contains("no crypt"),
        "and the necromancer word is gone with it:\n{plain}"
    );
}

#[test]
fn an_unprobed_folder_wears_no_marker_at_all() {
    // "Not probed" and "there" are two different facts, and both draw nothing. A marker is a
    // claim, and an unanswered probe is not evidence for it.
    let fixture = Fixture::new();
    let card = fixture
        .cards("vanished", FinderSort::Match)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("one row"));
    assert!(!card.folder_missing);

    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "vanished");
    let frame = rendered(40, 12, &fixture.view(), &ui).join("\n");
    assert!(!frame.contains("no crypt"), "{frame}");
}

#[test]
fn a_probe_that_found_the_folder_wears_no_marker_either() {
    let mut fixture = Fixture::new();
    fixture.catalog.enrichment.record(
        PathBuf::from(GONE),
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::NotARepository,
        },
    );
    fixture.catalog.enrichment.publish();
    let card = fixture
        .cards("vanished", FinderSort::Match)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("one row"));
    assert!(!card.folder_missing);
}

#[test]
fn the_marker_is_never_a_facet() {
    // Filtering the whole Catalog by it would mean statting every row, and a facet that matched
    // only what happened to be on screen would lie. `no` and `crypt` are free words here.
    let mut fixture = Fixture::new();
    with_gone_folder_probed(&mut fixture);
    assert!(
        fixture.cards("b:gone", FinderSort::Match).is_empty(),
        "there is no such badge"
    );
    assert!(
        fixture.cards("gone:yes", FinderSort::Match).is_empty(),
        "and no such key — it reads as a word, and matches nothing"
    );
}

// ---- the enrichment seam ---------------------------------------------------------------------------

#[test]
fn a_probe_that_lands_between_keystrokes_does_not_reorder_until_the_next_keystroke() {
    // `ADR-0016`'s whole seam. `repo` carries an 80-weight rank row, so learning it can change the
    // order — and it must not do so under a caret that has not moved.
    let mut fixture = Fixture::new();
    let query = "scratch";
    let before = sessions(&fixture.cards(query, FinderSort::Match))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<String>>();

    // A tick records what it probed. Nothing is published.
    fixture.catalog.enrichment.record(
        PathBuf::from(SCRATCH),
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::Root(PathBuf::from("/w/scratch")),
        },
    );
    let during = sessions(&fixture.cards(query, FinderSort::Match))
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<String>>();
    assert_eq!(before, during, "nothing moved while the user was reading");
    assert!(
        fixture
            .catalog
            .enrichment
            .published()
            .facts(Path::new(SCRATCH))
            .is_none(),
        "ranking cannot see it yet"
    );

    // A **query-mutating** keystroke publishes, and only then does the new fact reach ranking.
    fixture.catalog.enrichment.publish();
    assert!(
        fixture
            .catalog
            .enrichment
            .published()
            .facts(Path::new(SCRATCH))
            .is_some()
    );
}

#[test]
fn a_row_tells_the_truth_about_itself_before_the_next_keystroke() {
    // The other half of the split: *order* is what the caret points into, and what a row says
    // about itself is news. An unpublished marker is still drawn.
    let mut fixture = Fixture::new();
    fixture.catalog.enrichment.record(
        PathBuf::from(GONE),
        FolderFacts {
            exists: false,
            repo_root: RepoRoot::Unknown,
        },
    );
    let card = fixture
        .cards("vanished", FinderSort::Match)
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("one row"));
    assert!(
        card.folder_missing,
        "the marker does not wait for a keystroke; the ordering does"
    );
}

#[test]
fn only_the_rows_actually_drawn_are_worth_a_probe() {
    let fixture = Fixture::new();
    let items = fixture.items("", FinderSort::Match);
    assert_eq!(items.len(), 5);
    // A body five rows tall holds the query line plus exactly two whole cards.
    let visible = visible_finder_cards(&items, None, 5);
    assert_eq!(
        sessions(
            &visible
                .iter()
                .map(|item| session_row(item).clone())
                .collect::<Vec<_>>()
        ),
        vec!["s-busy", "s-buried"]
    );
}

#[test]
fn the_probe_plan_caps_defers_and_never_re_asks() {
    let fixture = Fixture::new();
    let items = fixture.items("", FinderSort::Match);
    let visible: Vec<PathBuf> = visible_finder_cards(&items, None, 99)
        .into_iter()
        .map(|item| session_row(item).folder.clone())
        .collect();
    // Five rows, three distinct folders.
    let mut enrichment = Enrichment::new();
    let plan = plan_enrichment(&visible, &enrichment, ENRICHMENT_PROBES_PER_TICK);
    assert_eq!(
        plan.probe,
        vec![
            PathBuf::from(PROJ),
            PathBuf::from(SCRATCH),
            PathBuf::from(GONE)
        ],
        "one probe per distinct folder, in screen order"
    );

    enrichment.record(
        PathBuf::from(PROJ),
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::NotARepository,
        },
    );
    let second = plan_enrichment(&visible, &enrichment, ENRICHMENT_PROBES_PER_TICK);
    assert!(
        !second.probe.contains(&PathBuf::from(PROJ)),
        "a folder is paid for once per opening of the Finder"
    );
}

#[test]
fn the_body_height_the_shell_probes_against_is_the_body_the_renderer_drew() {
    // Equality with what was actually drawn, not a plausible-looking number: the footer's height
    // depends on its own wrapped text, so a body derived from the terminal height alone is one to
    // three rows out — one or two whole Finder cards, measured as two planned against one drawn.
    let fixture = Fixture::new();
    let items = fixture.items("", FinderSort::Match);

    let agrees_at = |ui: &UiState, height: u16, footer_rows: usize| {
        let frame = rendered(40, height, &fixture.view(), ui);
        assert_eq!(
            agentlemancer_ui::render::footer_lines(&fixture.view(), ui, 40).len(),
            footer_rows,
            "the fixture is not producing the footer this arm is about: {frame:#?}"
        );
        let joined = frame.join("\n");
        let claimed = finder_body_height(&fixture.view(), ui, 40, height);
        let planned = visible_finder_cards(&items, None, claimed);
        // Every row the shell would probe is a row the frame actually drew...
        for item in &planned {
            let card = session_row(item);
            assert!(
                joined.contains(card.title.as_str()),
                "height {height}: `{}` was planned for probing but is not on screen:\n{joined}",
                card.title
            );
        }
        // ...and the first row it would *not* probe is one the frame did not draw, so the two
        // agree at the boundary rather than merely overlapping.
        if let Some(beyond) = items.get(planned.len()).map(session_row) {
            assert!(
                !joined.contains(beyond.title.as_str()),
                "height {height}: `{}` is drawn but outside the planned body:\n{joined}",
                beyond.title
            );
        }
    };

    // One-line footer.
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    for height in [8u16, 9, 12, 20] {
        agrees_at(&ui, height, 1);
    }
    assert_eq!(finder_body_height(&fixture.view(), &ui, 40, 0), 0);
    assert_eq!(finder_body_height(&fixture.view(), &ui, 0, 12), 0);

    // **A multi-line footer**, which is the whole point of taking `view`/`ui`/`width` rather than
    // a height. Without this arm the test passes against a `height - 1` that is right only by
    // accident: `footer_lines` is 1 for a Finder nobody has refused anything in. `ctrl-s` with no
    // free text is a long refusal, and the footer wraps to hold it.
    let _refused = handle_key(ctrl('s'), &mut ui, &fixture.view());
    let wrapped = agentlemancer_ui::render::footer_lines(&fixture.view(), &ui, 40).len();
    assert!(
        wrapped > 1,
        "this arm needs a footer taller than one row, got {wrapped}"
    );
    for height in [8u16, 9, 12, 20] {
        agrees_at(&ui, height, wrapped);
    }
}

#[test]
fn a_row_with_a_card_is_never_worth_a_probe() {
    // Enrichment is for **Catalog-only** rows (`ADR-0016`, v2a): a tracked row's branch,
    // repository and Crypt already come free from `reconcile`, so probing its folder buys nothing
    // and spends a budget the rows that need it are waiting for. QA caught the other half of this
    // live — a Raised row wearing `no crypt`.
    let fixture = Fixture::new();
    let catalog_only = |query: &str| -> Vec<PathBuf> {
        let items = fixture.items(query, FinderSort::Match);
        visible_finder_cards(&items, None, 99)
            .into_iter()
            .map(session_row)
            .filter(|card| !fixture.derived.cards.iter().any(|have| have.id == card.id))
            .map(|card| card.folder.clone())
            .collect()
    };

    // A Finder showing nothing but Raised rows plans nothing at all — the whole budget stays with
    // the rows that have no other source.
    assert_eq!(catalog_only("docs"), Vec::<PathBuf>::new());
    let plan = plan_enrichment(
        &catalog_only("docs"),
        &Enrichment::new(),
        ENRICHMENT_PROBES_PER_TICK,
    );
    assert!(plan.probe.is_empty(), "a Card is not a Catalog-only row");
    assert!(plan.declined.is_empty(), "and there was nothing to decline");

    // `/w/proj` is still probed on an unfiltered Finder — but for the *buried* row that lives
    // there, never for the two Cards that share its folder.
    let unfiltered = catalog_only("");
    assert!(unfiltered.contains(&PathBuf::from(PROJ)));
    assert!(unfiltered.contains(&PathBuf::from(SCRATCH)));
    assert!(unfiltered.contains(&PathBuf::from(GONE)));
    assert_eq!(
        unfiltered.len(),
        3,
        "three Catalog-only rows, three folders"
    );
}

#[test]
fn only_a_query_mutating_key_publishes_enrichment() {
    // `ADR-0016`'s seam, as the shell applies it: a probe answered while the user was reading may
    // not move the row they are stepping onto. Navigation is exactly when the caret is being
    // aimed, so it does not publish; retyping the query is a user who has already given that row
    // up, so it does.
    for typed_key in [typed('a'), typed('Z'), typed(':'), key(KeyCode::Backspace)] {
        assert!(
            agentlemancer_ui::mutates_finder_query(typed_key),
            "{typed_key:?} edits the query"
        );
    }
    for other in [
        key(KeyCode::Down),
        key(KeyCode::Up),
        key(KeyCode::Enter),
        key(KeyCode::Esc),
        ctrl('s'),
        KeyEvent::new(KeyCode::F(1), KeyModifiers::NONE),
    ] {
        assert!(
            !agentlemancer_ui::mutates_finder_query(other),
            "{other:?} must not publish"
        );
    }
}

#[test]
fn a_probe_plus_a_navigation_key_leaves_the_order_alone_until_a_character_is_typed() {
    // The composite the shell wires in one line, driven end to end: record a fact that *would*
    // rerank, press `↓`, assert nothing moved; then type, and assert it did.
    let mut fixture = Fixture::new();
    let query = "scratch";
    let order = |fixture: &Fixture| -> Vec<String> {
        sessions(&fixture.cards(query, FinderSort::Match))
            .into_iter()
            .map(str::to_owned)
            .collect()
    };
    let before = order(&fixture);
    fixture.catalog.enrichment.record(
        PathBuf::from(SCRATCH),
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::Root(PathBuf::from("/w/scratch")),
        },
    );

    // The shell's own gate, applied to a navigation key.
    let down = key(KeyCode::Down);
    if agentlemancer_ui::mutates_finder_query(down) {
        fixture.catalog.enrichment.publish();
    }
    assert_eq!(order(&fixture), before, "`↓` published nothing");
    assert!(
        fixture
            .catalog
            .enrichment
            .published()
            .facts(Path::new(SCRATCH))
            .is_none()
    );

    let letter = typed('h');
    if agentlemancer_ui::mutates_finder_query(letter) {
        fixture.catalog.enrichment.publish();
    }
    assert!(
        fixture
            .catalog
            .enrichment
            .published()
            .facts(Path::new(SCRATCH))
            .is_some(),
        "a typed character is what makes a probe's answer count"
    );
}

// ---- colours --------------------------------------------------------------------------------------

#[test]
fn the_query_line_draws_its_syntax_through_the_design_roles() {
    // `[finder.syntax]`, as Wave A role names — never a literal colour (`ADR-0014`).
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "-st:dead x");

    let theme = ui.design().theme();
    let frame = rendered(40, 12, &fixture.view(), &ui);
    let query_row = row_of(&frame, "the query line", |line| line.starts_with("> "));
    let colors = row_colors(40, 12, query_row, &fixture.view(), &ui);

    // "> -st:dead x": the `-` is dim, `st:` is role.facet, `dead` is that state's own colour.
    assert_eq!(colors[2], theme.color(RoleName::TextDim), "the negation");
    assert_eq!(colors[3], theme.color(RoleName::RoleFacet), "the facet key");
    assert_eq!(
        colors[6],
        theme.state_color(CardState::Dead),
        "the filter and its results agree by construction"
    );
}

#[test]
fn a_highlight_never_paints_over_the_age_tag() {
    // `paint_title_matches` clamps to the **title's** own cells, not the card's: the age tag sits
    // in the columns beyond, and `role.match` over `1s` would claim the query matched a number
    // nobody typed.
    let mut fixture = Fixture::new();
    // At 40 cells the age tag takes two and its separating blank one, so the title gets 37. A hit
    // starting at byte 37 is therefore *just* past the title's last cell: painted against the
    // card's width it lands on the age tag, and against the title's width it is dropped, which is
    // what the doc promises for a span inside truncated text.
    let long = format!("{}zzzz", "a".repeat(37));
    for entry in &mut fixture.catalog.entries {
        if entry.id == claude("s-busy") {
            entry.title.clone_from(&long);
        }
    }
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "zzzz");

    let theme = ui.design().theme();
    let frame = rendered(40, 12, &fixture.view(), &ui);
    let title_row = row_of(&frame, "the matched title", |line| line.starts_with('a'));
    let colors = row_colors(40, 12, title_row, &fixture.view(), &ui);
    // **Columns, not byte offsets.** The truncated title ends in `…`, which is three bytes and one
    // cell, so `str::rfind` would name a column two past where the age actually is — and an
    // assertion that starts past the end of the row is an assertion about nothing. This test
    // passed that way once, over a row it had never looked at.
    let cells: Vec<char> = frame[usize::from(title_row)].chars().collect();
    assert!(
        cells.ends_with(&['1', 's']),
        "the age tag is the last thing on the row: {frame:?}"
    );
    let age = cells.len() - 2;
    for (column, color) in colors.iter().enumerate().skip(age) {
        assert_ne!(
            *color,
            theme.color(RoleName::RoleMatch),
            "column {column} is the age tag, not the title: {frame:?}"
        );
    }
    // The positive half — a hit that *is* drawn is highlighted — is
    // `a_title_hit_is_painted_in_role_match`; this test owns the boundary and nothing else.
}

#[test]
fn an_impossible_value_on_a_registered_key_is_drawn_in_danger() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "st:zebra");

    let theme = ui.design().theme();
    let frame = rendered(40, 12, &fixture.view(), &ui);
    let query_row = row_of(&frame, "the query line", |line| line.starts_with("> "));
    let colors = row_colors(40, 12, query_row, &fixture.view(), &ui);
    // "> st:zebra" — the value starts at column 5.
    assert_eq!(colors[5], theme.color(RoleName::RoleDanger));
}

#[test]
fn a_title_hit_is_painted_in_role_match() {
    let fixture = Fixture::new();
    let mut ui = open_finder(&fixture);
    agentlemancer_ui::reanchor_finder(&mut ui, &fixture.view());
    type_query(&mut ui, &fixture.view(), "docs");

    let theme = ui.design().theme();
    let frame = rendered(40, 12, &fixture.view(), &ui);
    let title_row = row_of(&frame, "the one match", |line| line.contains("docs pass"));
    let colors = row_colors(40, 12, title_row, &fixture.view(), &ui);
    assert_eq!(
        colors[0],
        theme.color(RoleName::RoleMatch),
        "the hit is highlighted where it actually is"
    );
    assert_ne!(
        colors[5],
        theme.color(RoleName::RoleMatch),
        "and only there — `pass` was not typed"
    );
}
