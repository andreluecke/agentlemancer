//! `handle_key` as a spec: every binding, every modal flow, and the invariants that keep the UI
//! from deciding policy it has no business deciding.
//!
//! Pure tests — no terminal, no backend, no I/O. The fixture is one `Derived` shaped like a real
//! sidebar (two Crypts, a live Card, a Dead worktree Card, an Idle Card) plus the
//! `TrackingState`, `CatalogView`, `Notices` and `StateSince` the view bundle needs.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    AttributedProcess, Card, CardId, CardState, Chamber, ChamberId, Crypt, CryptId, Fold,
    HarnessKind, ListingProvenance, PaneId, Placement, SessionId, StateReason, TabId, TickId,
    Timestamp, TrackingState, TrackingStateParts, VerifiedPane, WindowId, WorktreeBadge,
};
use agentlemancer_core::git_facts::{ChamberFacts, GitAnswer, Inapplicable};
use agentlemancer_core::plan::{Confirmation, ConfirmationDefault, ConfirmationReason, Intent};
use agentlemancer_core::ports::{PaneObservation, Pid, TtyName};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogEntry, CatalogView, CockpitFacts, CryptCounts, DeadAgents, FinderPick, FlashTone,
    KEY_HELP, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices, Overlay, Row, Section,
    Selection, StateSince, UiState, UiView, handle_key, rows,
};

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

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn shifted(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::SHIFT)
}

fn typed(ch: char) -> KeyEvent {
    key(KeyCode::Char(ch))
}

/// The `Intent` an outcome carries, or a failure naming what came back instead.
fn intent(outcome: &KeyOutcome) -> &Intent {
    match outcome {
        KeyOutcome::Act(intent) => intent,
        other => panic!("expected Act, got {other:?}"),
    }
}

/// A sidebar with two Groups: `proj` (a Busy Card with a this-tick pane, and a Dead worktree
/// Card) and `scratch` (one Idle Card).
///
/// [`Fixture::new`] lists no worktree rows (`Crypt::chambers` empty), so every Card is drawn by
/// `rows`' fallback directly under its header; [`Fixture::with_chambers`] is the same sidebar as
/// `reconcile` observes it, with every Card under its worktree row.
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
    /// holding the live Card and its linked worktree `proj-fix` holding the Dead one, and
    /// `scratch`'s one plain-folder row holding the Idle Card.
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

    /// The same sidebar with the Dead Card folded behind the live one and the fold **open** — the
    /// only shape that produces a [`Row::FoldedCard`] (`ADR-0012`).
    fn with_open_fold() -> Self {
        let mut fixture = Self::new();
        for card in &mut fixture.derived.cards {
            if card.id == claude("s-live") {
                card.lineage.folded = vec![opencode("s-dead")];
            }
            if card.id == opencode("s-dead") {
                card.lineage.superseded = true;
            }
        }
        fixture.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([claude("s-live"), opencode("s-dead"), claude("s-idle")]),
            buried: BTreeSet::from([opencode("s-buried")]),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group_id(PROJ), group_id(SCRATCH)],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: BTreeSet::from([claude("s-live")]),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });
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

fn chamber_id(path: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path))
}

/// A loaded Catalog spanning both programs, including a buried Session (catalog-search.feature).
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

/// A `UiState` with `selection` already set — most tests start from a chosen row.
fn selected(selection: Selection) -> UiState {
    let mut ui = UiState::new();
    ui.select(selection);
    ui
}

/// The Busy `s-live` Card's attention row: its line in the Working section (`ADR-0035`). Since
/// `ADR-0037` it also has its agent row (`Selection::Card`); keys aimed at either act on it.
fn live_row() -> Selection {
    Selection::Attention(claude("s-live"), Section::Working)
}

// ---- rows: what navigation walks -------------------------------------------------------------

#[test]
fn rows_are_headers_and_cards_in_stable_creation_order() {
    // Rewritten for `ADR-0031`: the sections lead the list, and under each
    // project its observed worktree rows (`Crypt::chambers`) each carry their own Cards. The
    // claim stands for the tree: its order is Derived's, and nothing here sorts it by state.
    // Rewritten for `ADR-0035` (Arc 17, R5, R6, R7): a divider follows the sections, and a
    // project header carries its attention counts instead of `(N)`. EDITED (Arc 18 slice 3,
    // `ADR-0037` C1): the Busy Card is no longer listed only in Working — its agent row sits
    // under its worktree too, in Derived's order.
    let fixture = Fixture::with_chambers();

    let rows = rows(&fixture.view(), agentlemancer_ui::ListChoices::default());

    assert_eq!(
        rows,
        vec![
            Row::SectionHeader {
                section: Section::Working,
                count: 1,
            },
            Row::AttentionCard {
                card: claude("s-live"),
                section: Section::Working,
            },
            Row::Divider,
            Row::CryptHeader {
                group: group_id(PROJ),
                title: "proj".to_owned(),
                collapsed: false,
                hidden: false,
                listing: None,
                counts: CryptCounts {
                    waiting: 0,
                    done: 0,
                    busy: 1,
                },
            },
            Row::ChamberRow {
                group: group_id(PROJ),
                chamber: chamber_id(PROJ),
            },
            Row::Card {
                card: claude("s-live")
            },
            Row::ChamberRow {
                group: group_id(PROJ),
                chamber: chamber_id(PROJ_FIX),
            },
            Row::Card {
                card: opencode("s-dead")
            },
            Row::CryptHeader {
                group: group_id(SCRATCH),
                title: "scratch".to_owned(),
                collapsed: false,
                hidden: false,
                listing: None,
                counts: CryptCounts::default(),
            },
            Row::ChamberRow {
                group: group_id(SCRATCH),
                chamber: chamber_id(SCRATCH),
            },
            Row::Card {
                card: claude("s-idle")
            },
        ],
        "the Busy Card leads in Working and keeps its agent row; below the divider, Group, \
         worktree and Card order come from Derived and nothing sorts the tree by state"
    );
}

#[test]
fn a_collapsed_group_contributes_only_its_header() {
    let fixture = Fixture::with_collapsed(&[PROJ]);

    let rows = rows(&fixture.view(), agentlemancer_ui::ListChoices::default());

    assert_eq!(
        rows,
        vec![
            Row::SectionHeader {
                section: Section::Working,
                count: 1,
            },
            Row::AttentionCard {
                card: claude("s-live"),
                section: Section::Working,
            },
            Row::Divider,
            Row::CryptHeader {
                group: group_id(PROJ),
                title: "proj".to_owned(),
                collapsed: true,
                hidden: false,
                listing: None,
                counts: CryptCounts {
                    waiting: 0,
                    done: 0,
                    busy: 1,
                },
            },
            Row::CryptHeader {
                group: group_id(SCRATCH),
                title: "scratch".to_owned(),
                collapsed: false,
                hidden: false,
                listing: None,
                counts: CryptCounts::default(),
            },
            Row::Card {
                card: claude("s-idle")
            },
        ],
        "the header stays — a collapsed Group with no selectable row could never be re-opened; \
         its quiet Cards leave the tree, its header still counts its busy one, and the Working \
         section still answers who is busy"
    );
}

// ---- navigation -------------------------------------------------------------------------------

#[test]
fn the_first_navigation_key_selects_the_first_row() {
    // Rewritten for `ADR-0031`: the sections lead the list, and their
    // header line is passive, so the first *selectable* row is the Working section's Card.
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('j'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(claude("s-live"), Section::Working)),
        "the WORKING header is skipped: it is never a Selection"
    );
}

#[test]
fn j_and_down_both_move_to_the_next_row() {
    // REWRITTEN (Arc 17, R6), EDITED (Arc 18 slice 3, `ADR-0037` C1): every agent has its
    // row under its project, so the first row under `proj`'s header is the Busy Card's agent row.
    let fixture = Fixture::new();

    for code in [KeyCode::Char('j'), KeyCode::Down] {
        let mut ui = selected(Selection::Crypt(group_id(PROJ)));

        let outcome = handle_key(key(code), &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Handled, "{code:?}");
        assert_eq!(
            ui.selection(),
            Some(&Selection::Card(claude("s-live"))),
            "{code:?}: the Group header's first Card"
        );
    }
}

#[test]
fn k_and_up_both_move_to_the_previous_row() {
    // REWRITTEN (Arc 17, R6), EDITED (Arc 18 slice 3, `ADR-0037` C1): the row just below
    // `proj`'s header is now the Busy Card's agent row (was the Dead Card's, when Busy was
    // listed in Working only).
    let fixture = Fixture::new();

    for code in [KeyCode::Char('k'), KeyCode::Up] {
        let mut ui = selected(Selection::Card(claude("s-live")));

        let outcome = handle_key(key(code), &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Handled, "{code:?}");
        assert_eq!(ui.selection(), Some(&Selection::Crypt(group_id(PROJ))));
    }
}

#[test]
fn navigation_stops_at_the_ends_rather_than_wrapping() {
    // Rewritten for `ADR-0031`: the top selectable row is now the Working
    // section's Card, and above it sits only the passive section header.
    let fixture = Fixture::new();
    let top_row = Selection::Attention(claude("s-live"), Section::Working);
    let mut top = selected(top_row.clone());
    let mut bottom = selected(Selection::Card(claude("s-idle")));

    let up = handle_key(typed('k'), &mut top, &fixture.view());
    let down = handle_key(typed('j'), &mut bottom, &fixture.view());

    assert_eq!(top.selection(), Some(&top_row));
    assert_eq!(bottom.selection(), Some(&Selection::Card(claude("s-idle"))));
    assert_eq!(
        (up, down),
        (KeyOutcome::Ignored, KeyOutcome::Ignored),
        "at an end the key did nothing, and says so rather than silently repainting"
    );
}

#[test]
fn navigation_skips_the_cards_of_a_collapsed_group() {
    // chambers.feature: collapsing hides a Crypt's Cards. Skipping falls out of the row list —
    // there is no separate "is it visible" test anywhere in the handler.
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let mut ui = selected(Selection::Crypt(group_id(PROJ)));

    let outcome = handle_key(typed('j'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Crypt(group_id(SCRATCH))),
        "the collapsed Group's two Cards are not rows, so the next row is the next header"
    );
}

#[test]
fn a_selection_that_no_longer_exists_re_anchors_to_the_first_row() {
    // Rewritten for `ADR-0031`: the first row is the Working section's Card.
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-vanished")));

    let outcome = handle_key(typed('j'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.selection(),
        Some(&Selection::Attention(claude("s-live"), Section::Working)),
        "a Card that left the sidebar loses the selection visibly; it never slides onto a \
         neighbour, which would act on the wrong Session"
    );
}

// ---- one fold: `space` and the arrows (`ADR-0037`, Arc 18, R6) ---------------------------------

/// `fixture` with `folded` as its folded worktrees and every other choice unchanged.
fn folding(mut fixture: Fixture, folded: &[&str]) -> Fixture {
    let t = &fixture.tracking;
    fixture.tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: t.tracked(),
        buried: t.buried(),
        adopted: t.adopted(),
        aliases: t.aliases().clone(),
        group_order: t.group_order().to_vec(),
        collapsed: t.collapsed().clone(),
        card_order: t.card_order().clone(),
        lineage_expanded: t.lineage_expanded().clone(),
        seen: t.seen_marks().clone(),
        crypts_added: t.crypts_added().clone(),
        crypts_hidden: t.crypts_hidden().clone(),
        folded_chambers: folded.iter().map(|path| chamber_id(path)).collect(),
    });
    fixture
}

/// The sidebar with the Dead Card folded behind the live one, the fold **closed** — the live
/// Card's agent row draws a Lineage arrow and no ancestor row.
fn with_closed_fold() -> Fixture {
    let mut fixture = Fixture::new();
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

fn fold_intent(fold: Fold, folded: bool) -> Intent {
    Intent::SetFold { fold, folded }
}

#[test]
fn space_on_a_header_asks_to_collapse_that_group() {
    // REWRITTEN (Arc 18): the claim — absolute, never a toggle — is kept on
    // `SetFold`, which replaces `SetCryptCollapsed`.
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Crypt(group_id(PROJ)));

    let outcome = handle_key(key(KeyCode::Char(' ')), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Crypt(group_id(PROJ)), true),
        "absolute, not a toggle: the target is computed from the TrackingState this frame \
         rendered, so plan's FoldUnchanged is unreachable from a keystroke"
    );
}

#[test]
fn space_on_a_collapsed_header_asks_to_expand_it() {
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let mut ui = selected(Selection::Crypt(group_id(PROJ)));

    let outcome = handle_key(key(KeyCode::Char(' ')), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Crypt(group_id(PROJ)), false)
    );
}

#[test]
fn enter_on_a_header_toggles_it_too() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Crypt(group_id(SCRATCH)));

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Crypt(group_id(SCRATCH)), true)
    );
}

#[test]
fn space_on_a_worktree_row_folds_it_and_on_a_folded_one_opens_it() {
    let open = Fixture::with_chambers();
    let mut ui = selected(Selection::Chamber(chamber_id(PROJ_FIX)));
    let outcome = handle_key(typed(' '), &mut ui, &open.view());
    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Chamber(chamber_id(PROJ_FIX)), true)
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Chamber(chamber_id(PROJ_FIX))),
        "the row folds its own fold and stays selected"
    );

    let folded = folding(Fixture::with_chambers(), &[PROJ_FIX]);
    let mut ui = selected(Selection::Chamber(chamber_id(PROJ_FIX)));
    let outcome = handle_key(typed(' '), &mut ui, &folded.view());
    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Chamber(chamber_id(PROJ_FIX)), false)
    );
}

#[test]
fn space_on_an_agent_row_with_ancestors_opens_its_lineage_and_closes_it_again() {
    // The claim `l` pinned (`tests/render.rs`' absolute expand and close requests) is kept on
    // `space` from the head's agent row (Arc 18).
    let closed = with_closed_fold();
    let mut ui = selected(Selection::Card(claude("s-live")));
    let outcome = handle_key(typed(' '), &mut ui, &closed.view());
    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Lineage(claude("s-live")), false)
    );

    let open = Fixture::with_open_fold();
    let mut ui = selected(Selection::Card(claude("s-live")));
    let outcome = handle_key(typed(' '), &mut ui, &open.view());
    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Lineage(claude("s-live")), true)
    );
}

#[test]
fn space_on_a_folded_ancestor_folds_its_heads_lineage_and_selects_the_heads_agent_row() {
    let fixture = Fixture::with_open_fold();
    let mut ui = selected(Selection::Card(opencode("s-dead")));

    let outcome = handle_key(typed(' '), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &fold_intent(Fold::Lineage(claude("s-live")), true),
        "design R6: the ancestor's row has no fold of its own; its head's is the one it sits in"
    );
    assert_eq!(
        ui.selection(),
        Some(&Selection::Card(claude("s-live"))),
        "the ancestor's row is about to go, so the selection moves to the head's agent row"
    );
}

#[test]
fn space_on_a_row_without_a_fold_flashes_nothing_to_fold_and_emits_nothing() {
    // R6: never a silent no-op, never a different row's fold.
    let closed = with_closed_fold();
    let plain = Fixture::with_chambers();
    // s4-fold-r4 F-1 (intent: "A worktree with no agents … `space` says there is nothing to
    // fold"): `proj-fix` with no Card at all, distinct from its Dead agent hidden by `.`.
    let mut empty = Fixture::with_chambers();
    for crypt in &mut empty.derived.crypts {
        for chamber in &mut crypt.chambers {
            if chamber.id == chamber_id(PROJ_FIX) {
                chamber.cards.clear();
            }
        }
    }
    let cases: [(&str, &Fixture, Selection, DeadAgents); 4] = [
        (
            "an attention row, even of a head with ancestors (R5)",
            &closed,
            live_row(),
            DeadAgents::Shown,
        ),
        (
            "an agent row with no ancestors",
            &plain,
            Selection::Card(opencode("s-dead")),
            DeadAgents::Shown,
        ),
        (
            "a worktree whose only agent is Dead while `.` hides it",
            &plain,
            Selection::Chamber(chamber_id(PROJ_FIX)),
            DeadAgents::Hidden,
        ),
        (
            "a worktree with no agents at all",
            &empty,
            Selection::Chamber(chamber_id(PROJ_FIX)),
            DeadAgents::Shown,
        ),
    ];
    for (what, fixture, selection, dead) in cases {
        let mut ui = selected(selection.clone());
        ui.set_dead_agents(dead);

        let outcome = handle_key(typed(' '), &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Handled, "{what}: nothing is emitted");
        assert_eq!(ui.selection(), Some(&selection), "{what}: nothing moves");
        let flash = ui.flash().map(|flash| flash.text.full.clone());
        assert_eq!(
            flash.as_deref(),
            Some(agentlemancer_core::lexicon::Phrase::NothingToFold.display(ui.words())),
            "{what}: the flash says so"
        );
    }
}

#[test]
fn l_is_bound_to_nothing_any_more() {
    // `ADR-0037` retires `l`: `space` folds the selected row's own fold, a Lineage included.
    for fixture in [with_closed_fold(), Fixture::with_open_fold()] {
        for selection in [Selection::Card(claude("s-live")), live_row()] {
            let mut ui = selected(selection.clone());
            assert_eq!(
                handle_key(typed('l'), &mut ui, &fixture.view()),
                KeyOutcome::Ignored,
                "{selection:?}"
            );
            assert_eq!(ui.flash(), None);
        }
    }
}

// ---- the action keys --------------------------------------------------------------------------

#[test]
fn enter_on_a_live_card_jumps_to_it() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row, the
    // Idle one as its quiet tree row; both are live and both Jump. Since Arc 18 (`ADR-0037` C1)
    // the Busy Card also has its agent row; the test keeps its Working row.
    // actions.feature: "Jump focuses the card's pane". Whether it *can* be jumped to is plan's
    // decision — the UI emits the Intent for every non-Dead state just the same, and renders any
    // refusal `plan` comes back with.
    let fixture = Fixture::new();

    for (card, selection) in [
        (claude("s-live"), live_row()),
        (claude("s-idle"), Selection::Card(claude("s-idle"))),
    ] {
        let mut ui = selected(selection);

        let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

        assert_eq!(intent(&outcome), &Intent::Jump { card });
    }
}

#[test]
fn enter_on_a_dead_card_jumps_too_and_lets_plan_refuse() {
    // RE-PINNED for ADR-0005's reversal, which the user asked for explicitly: `enter` used to
    // Resurrect a Dead Card. One gesture is now one sentence — "I go to the agent" — so `enter`
    // emits Jump whatever the state is, and `plan` answers `CardIsDead`, whose remedy names
    // Resurrect. The come-here gesture is what starts it here now.
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(opencode("s-dead")));

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Jump {
            card: opencode("s-dead"),
        },
        "the UI must not pre-judge: a second opinion that disagrees with plan is a lie on screen"
    );
}

#[test]
fn enter_on_a_folded_ancestor_emits_the_very_same_jump() {
    // QA, wave 31: `enter` on a folded Dead ancestor looked like a no-op. It was never the
    // dispatch — a `Row::FoldedCard` *is* a Card row (`Row::card` answers for it) and this key
    // emits the identical `Intent::Jump` for it, which `plan` refuses with the identical
    // `CardIsDead`. What was missing was the shake that says so on a row the renderer drew
    // without one (pinned in `tests/render.rs`). Pinned here so the dispatch cannot become the
    // silence it was mistaken for.
    let fixture = Fixture::with_open_fold();
    let all_rows = rows(&fixture.view(), agentlemancer_ui::ListChoices::default());
    assert!(
        all_rows.contains(&Row::FoldedCard {
            card: opencode("s-dead"),
            head: claude("s-live"),
        }),
        "{all_rows:?}: the ancestor must be on screen as a folded row for this to mean anything"
    );
    let mut ui = selected(Selection::Card(opencode("s-dead")));

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Jump {
            card: opencode("s-dead"),
        },
        "the same Intent an ordinary Card row emits — one gesture, one sentence, fold or no fold"
    );
}

#[test]
fn backspace_brings_a_dead_card_back_and_a_living_one_here() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    // The come-here gesture, in its `backspace` spelling: the state decides the verb, the key
    // decides only where it lands (ADR-0004, ADR-0005).
    let fixture = Fixture::new();

    let mut dead = selected(Selection::Card(opencode("s-dead")));
    assert_eq!(
        intent(&handle_key(
            key(KeyCode::Backspace),
            &mut dead,
            &fixture.view()
        )),
        &Intent::Resurrect {
            card: opencode("s-dead"),
            placement: Placement::SplitRight,
            confirmed: false,
        }
    );

    let mut live = selected(live_row());
    assert_eq!(
        intent(&handle_key(
            key(KeyCode::Backspace),
            &mut live,
            &fixture.view()
        )),
        &Intent::Call {
            card: claude("s-live"),
            placement: Placement::SplitRight,
        }
    );
}

#[test]
fn backspace_and_c_are_the_same_gesture() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row; as a
    // `Selection::Card` both keys were Ignored then, and the comparison would have proved
    // nothing. Since Arc 18 (`ADR-0037` C1) that names its agent row; the test keeps its Working
    // row.
    // Two spellings, one sentence: whichever the user reaches for, the Intent is identical.
    let fixture = Fixture::new();

    for selection in [live_row(), Selection::Card(opencode("s-dead"))] {
        let mut with_backspace = selected(selection.clone());
        let mut with_c = selected(selection.clone());

        let a = handle_key(
            key(KeyCode::Backspace),
            &mut with_backspace,
            &fixture.view(),
        );
        let b = handle_key(typed('c'), &mut with_c, &fixture.view());

        assert!(matches!(a, KeyOutcome::Act(_)), "{selection:?}: {a:?}");
        assert_eq!(a, b, "{selection:?}");
    }
}

#[test]
fn shift_r_on_a_card_row_says_why_and_opens_nothing() {
    // RE-PINNED (Arc 19 slice 4, L20/L24, ADR-0045): `R` was deliberately unbound after ADR-0005
    // moved rename to `r`; it is now sweep's key. Off a repository project's header it is Handled
    // with a flash (`tests/sweep_key.rs` a5 pins the words) and opens no overlay; on a header it
    // enters sweep (a1 there). It still never renames.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());

    let outcome = handle_key(shifted(KeyCode::Char('R')), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn b_buries_and_never_pre_confirms() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    let fixture = Fixture::new();

    for (card, selection) in [
        (claude("s-live"), live_row()),
        (opencode("s-dead"), Selection::Card(opencode("s-dead"))),
    ] {
        let mut ui = selected(selection);

        let outcome = handle_key(typed('b'), &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &Intent::Bury { card },
            "b always emits a direct Bury — it never asks (ADR-0020, D1)"
        );
    }
}

#[test]
fn action_keys_on_a_group_header_are_ignored() {
    let fixture = Fixture::new();

    // `R` is not here: it is sweep's key and answers on a header (Arc 19 slice 4, ADR-0045).
    for ch in ['r', 'b', 'c', 't', 'w', 'x'] {
        let mut ui = selected(Selection::Crypt(group_id(PROJ)));

        let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

        assert_eq!(
            outcome,
            KeyOutcome::Ignored,
            "{ch}: a Group is not a Card and has no Session to act on"
        );
    }
}

#[test]
fn unbound_keys_are_ignored_and_change_nothing() {
    // REWRITTEN (Arc 17, R6): the live Card is selected as its Working row (then the only
    // row it had; since Arc 18, `ADR-0037` C1, it also has its agent row), so the keys are
    // Ignored for being unbound rather than for naming no row.
    let fixture = Fixture::new();
    let before = selected(live_row());

    for event in [
        // `v` and `%`: still bound to nothing. (`x` used to sit here and is now Slay —
        // ADR-0004; `z` used to, and is now zoom — ADR-0033; `9` used to, and is now a Spell
        // key initiation — ADR-0058.)
        typed('v'),
        typed('%'),
        KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
        key(KeyCode::F(5)),
    ] {
        let mut ui = before.clone();

        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Ignored, "{event:?}");
        assert_eq!(
            ui, before,
            "{event:?}: an unbound key leaves the UI untouched"
        );
    }
}

#[test]
fn q_and_ctrl_c_quit() {
    let fixture = Fixture::new();

    for event in [
        typed('q'),
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
    ] {
        let mut ui = selected(Selection::Card(claude("s-live")));

        assert_eq!(
            handle_key(event, &mut ui, &fixture.view()),
            KeyOutcome::Quit
        );
    }
}

#[test]
fn esc_dismisses_the_flash_and_is_ignored_when_there_is_none() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));
    ui.report(agentlemancer_ui::ActionOutcome::Done {
        summary: agentlemancer_ui::FooterMessage::same("jumped".to_owned()),
    });

    let dismissed = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    let again = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());

    assert_eq!(dismissed, KeyOutcome::Handled);
    assert_eq!(ui.flash(), None);
    assert_eq!(again, KeyOutcome::Ignored);
}

// ---- rename: a text-input modal ---------------------------------------------------------------

#[test]
fn r_opens_the_rename_overlay_with_an_empty_input_and_the_cards_title_as_read_only_context() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    // FIX: the rename field used to pre-fill with the current title and typing appended to it —
    // a user who could not see the whole (truncated) title on the card would type a replacement
    // and end up saving the old title with their new text stuck on the end. `input` now starts
    // empty; `current` carries the title so it can still be shown, but never edited.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());

    let outcome = handle_key(typed('r'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Rename {
            card: claude("s-live"),
            current: "refactor the parser".to_owned(),
            input: String::new(),
        },
        "current is Card::title (core's alias-over-native), input starts blank"
    );
}

#[test]
fn typing_into_the_rename_field_never_triggers_an_action_key() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    // The whole point of modality: 'b' is a letter here, not Bury.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());
    let _open = handle_key(typed('r'), &mut ui, &fixture.view());

    let mut outcomes = Vec::new();
    for ch in ['b', 'q', 'j'] {
        outcomes.push(handle_key(typed(ch), &mut ui, &fixture.view()));
    }

    assert_eq!(outcomes, vec![KeyOutcome::Handled; 3]);
    assert_eq!(
        ui.overlay(),
        &Overlay::Rename {
            card: claude("s-live"),
            current: "refactor the parser".to_owned(),
            input: "bqj".to_owned(),
        },
        "three letters were appended verbatim to the (empty-started) input; current is untouched"
    );
}

#[test]
fn enter_submits_the_rename_verbatim_and_closes_the_overlay() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());
    let _open = handle_key(typed('r'), &mut ui, &fixture.view());
    for ch in "fix wezterm".chars() {
        let _typed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Rename {
            card: claude("s-live"),
            alias: "fix wezterm".to_owned(),
        },
        "no trimming, no normalisation, and no leftover of the old title — plan records \
         exactly what the user typed into the (empty-started) field"
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn a_blank_alias_is_submitted_and_refused_by_plan_not_by_the_ui() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    // The field starts empty, so a blank submission needs no backspacing at all now — `enter`
    // straight after `r` is already the blank case.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());
    let _open = handle_key(typed('r'), &mut ui, &fixture.view());

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Rename {
            card: claude("s-live"),
            alias: String::new(),
        },
        "RefusalReason::BlankAlias is plan's rule; duplicating it here would let the two drift"
    );
}

#[test]
fn esc_cancels_a_rename_without_emitting_anything() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row, so `r`
    // really opens the rename this test cancels; since Arc 18 (`ADR-0037` C1) it also has its
    // agent row, and the test keeps its Working row.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());
    let opened = handle_key(typed('r'), &mut ui, &fixture.view());
    assert_eq!(opened, KeyOutcome::Handled, "the rename must actually open");
    assert_ne!(
        ui.overlay(),
        &Overlay::None,
        "the rename must actually open"
    );

    let outcome = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
}

// ---- Summon -----------------------------------------------------------------------------------

#[test]
fn s_opens_summon_for_the_selected_rows_group_folder() {
    // v1: the folder is the Crypt's own root — no folder picker (see Overlay::Summon).
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(opencode("s-dead")));

    let outcome = handle_key(typed('s'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    // Field-tolerant (Arc 19 slice 3, `ADR-0044`: the overlay gains `landing`).
    assert!(
        matches!(
            ui.overlay(),
            Overlay::Summon {
                folder,
                harness: HarnessKind::ClaudeCode,
                ..
            } if folder.as_path() == std::path::Path::new(PROJ)
        ),
        "the worktree Card's *Group* is proj, so that is where a fresh Session starts: {:?}",
        ui.overlay()
    );
}

#[test]
fn summon_picks_a_program_and_emits_the_intent() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Crypt(group_id(SCRATCH)));
    let _open = handle_key(typed('s'), &mut ui, &fixture.view());

    let _picked = handle_key(typed('j'), &mut ui, &fixture.view());
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Summon {
            harness: HarnessKind::Opencode,
            folder: PathBuf::from(SCRATCH),
            placement: Placement::SplitRight,
        }
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn summon_with_nothing_selected_says_so_instead_of_guessing_a_folder() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('s'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::None,
        "no Group selected means no chosen folder; inventing one would be the guess CONTEXT.md \
         forbids"
    );
    assert_eq!(
        ui.flash().map(|flash| flash.tone),
        Some(FlashTone::Unavailable),
        "nothing ran and no port was touched, so this is not a Failed: the key must say why it \
         could not even start"
    );
}

// ---- Catalog search ---------------------------------------------------------------------------

#[test]
fn f_opens_search_over_the_whole_catalog_with_the_first_match_selected() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));

    let outcome = handle_key(typed('f'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(claude("s-live"))),
            scope: None,
        },
        "an empty query matches everything, so search opens showing the whole Catalog"
    );
}

#[test]
fn typing_narrows_the_search_and_re_anchors_the_selection() {
    // catalog-search.feature: matches titles, aliases, and paths — here the alias "old spike"
    // of a *buried* Session, which the sidebar does not show at all.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());

    for ch in ['o', 'l', 'd'] {
        let _narrowed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: "old".to_owned(),
            selected: Some(FinderPick::Session(opencode("s-buried"))),
            scope: None,
        },
        "the previously selected entry stopped matching, so the selection moved to a match — \
         never to something that is not on screen"
    );
}

#[test]
fn enter_in_search_raises_the_selected_session() {
    // actions.feature: "Raise a buried Session again".
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());
    for ch in ['s', 'p', 'i'] {
        let _narrowed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(
        intent(&outcome),
        &Intent::Raise {
            session: opencode("s-buried")
        }
    );
    // Updated for `ADR-0016` (Finder v2a, user-confirmed): the `Intent` above is the whole of
    // what actions.feature asks for and has not moved. The overlay no longer closes — `enter` on
    // an unraised row Raises and stays open so several can be Raised in a row.
    assert!(
        matches!(ui.overlay(), Overlay::Finder { .. }),
        "the Finder stays open after a Raise, found {:?}",
        ui.overlay()
    );
}

#[test]
fn enter_in_the_finder_with_no_match_emits_nothing_and_says_why() {
    // The `Intent` half of this is the original assertion and has not moved: nothing is emitted
    // and the overlay is left exactly as it was. What changed in wave 23 is the *outcome* —
    // `Ignored` made this a dead key with no feedback at all, which the QA adversary found and
    // which `nothing_to_raise` now answers. The wording itself is pinned in `tests/finder.rs`;
    // what belongs here is that no `Intent` escapes a Finder with nothing selected.
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());
    for ch in ['z', 'z', 'z'] {
        let _narrowed = handle_key(typed(ch), &mut ui, &fixture.view());
    }

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert!(
        ui.flash().is_some(),
        "a key that does nothing must say so — never silence"
    );
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: "zzz".to_owned(),
            selected: None,
            scope: None,
        },
        "the overlay stays open with no selection — 'nothing matched' is the answer, not a \
         closed overlay that looks like something happened"
    );
}

#[test]
fn arrows_move_between_matches_while_letters_type() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());

    let _moved = handle_key(key(KeyCode::Down), &mut ui, &fixture.view());

    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: Some(FinderPick::Session(opencode("s-buried"))),
            scope: None,
        },
        "j would have typed a 'j'; the arrows are what navigate inside a text field"
    );
}

#[test]
fn search_over_an_unloaded_catalog_selects_nothing() {
    let mut fixture = Fixture::new();
    fixture.catalog = CatalogView::unloaded();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('f'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::Finder {
            query: String::new(),
            selected: None,
            scope: None,
        },
        "'not loaded' is not 'no results'; the renderer says which, and nothing is selectable"
    );
}

#[test]
fn esc_closes_search() {
    let fixture = Fixture::new();
    let mut ui = UiState::new();
    let _open = handle_key(typed('f'), &mut ui, &fixture.view());

    let outcome = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
}

// ---- the confirmation modal ---------------------------------------------------------------------

/// The Confirmation `core::plan` hands back for Slaying a live Card.
///
/// Retargeted from a `BuryLive` fixture (`ADR-0020`, R-tests item 5): Bury no longer asks
/// (D1), so this suite's coverage of the confirm *dialog itself* — confirming, declining,
/// swallowing other keys — now exercises the one live-Card confirmation this codebase still
/// has, `SlayLive`, unchanged.
fn slay_confirmation() -> Confirmation {
    Confirmation {
        on_confirm: Intent::Slay {
            card: claude("s-live"),
            confirmed: true,
        },
        reason: ConfirmationReason::SlayLive {
            card: claude("s-live"),
            state: CardState::Busy,
            process: AttributedProcess::for_test(
                Pid::new(LIVE_PID),
                TickId::new(TICK),
                HarnessKind::ClaudeCode,
            ),
            title: String::new(),
        },
        default: ConfirmationDefault::Yes,
    }
}

#[test]
fn confirming_re_emits_the_exact_intent_plan_asked_about() {
    // actions.feature: "Burying a live card requires confirmation" → "When the user confirms".
    let fixture = Fixture::new();

    for code in [KeyCode::Char('y'), KeyCode::Enter] {
        let mut ui = selected(Selection::Card(claude("s-live")));
        ui.arm_confirmation(slay_confirmation());

        let outcome = handle_key(key(code), &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &slay_confirmation().on_confirm,
            "{code:?}: the Intent is handed back verbatim — the UI never synthesises confirmed: \
             true, so the confirmed path cannot drift from the path that asked"
        );
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

#[test]
fn declining_a_confirmation_emits_nothing_and_closes_it() {
    let fixture = Fixture::new();

    for code in [KeyCode::Char('n'), KeyCode::Esc] {
        let mut ui = selected(Selection::Card(claude("s-live")));
        ui.arm_confirmation(slay_confirmation());

        let outcome = handle_key(key(code), &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Handled, "{code:?}");
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

#[test]
fn a_confirmation_swallows_every_other_key() {
    let fixture = Fixture::new();

    for event in [typed('r'), typed('b'), typed('j'), typed('f'), typed('q')] {
        let mut ui = selected(Selection::Card(claude("s-live")));
        ui.arm_confirmation(slay_confirmation());

        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Ignored, "{event:?}");
        assert_eq!(
            ui.overlay(),
            &Overlay::Confirm(slay_confirmation()),
            "{event:?}: the question stays until it is answered"
        );
    }
}

#[test]
fn ctrl_c_quits_even_from_inside_a_modal() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));
    ui.arm_confirmation(slay_confirmation());

    let outcome = handle_key(
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        &mut ui,
        &fixture.view(),
    );

    assert_eq!(
        outcome,
        KeyOutcome::Quit,
        "the one universal binding: a modal must never be able to trap the user"
    );
}

#[test]
fn ctrl_c_quits_from_every_overlay() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row, so the
    // live Card is selected there for `r` to open the Rename overlay at all; since Arc 18
    // (`ADR-0037` C1) it also has its agent row, and the test keeps its Working row.
    // NIT 19: `ctrl_c_quits_even_from_inside_a_modal` above only covers `Overlay::Confirm`. The
    // universal binding's whole point — a modal must never be able to trap the user — is only as
    // true as its weakest overlay, so every one of them is swept here rather than trusted by
    // analogy.
    let openers: [(&str, KeyEvent); 6] = [
        ("Search", typed('f')),
        ("Rename", typed('r')),
        ("Summon", typed('s')),
        ("Notices", typed('!')),
        ("Help", typed('?')),
        ("PortalPicker", typed('p')),
    ];

    for (name, opener) in openers {
        let fixture = Fixture::new();
        let mut ui = selected(live_row());
        let opened = handle_key(opener, &mut ui, &fixture.view());
        assert_eq!(opened, KeyOutcome::Handled, "{name} must actually open");
        assert_ne!(ui.overlay(), &Overlay::None, "{name} must actually open");

        let outcome = handle_key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &mut ui,
            &fixture.view(),
        );

        assert_eq!(outcome, KeyOutcome::Quit, "ctrl+c must quit from {name}");
    }
}

// ---- notices ------------------------------------------------------------------------------------

#[test]
fn bang_opens_and_esc_closes_the_notices_list() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));

    let opened = handle_key(typed('!'), &mut ui, &fixture.view());
    assert_eq!(opened, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::Notices);

    let closed = handle_key(key(KeyCode::Esc), &mut ui, &fixture.view());
    assert_eq!(closed, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
}

// ---- the invariants ------------------------------------------------------------------------------

#[test]
fn no_card_action_key_ever_names_a_card_that_is_not_on_screen() {
    // Blast Radius: the user may only act on what the sidebar shows. `plan` would refuse a
    // stranger as UnknownCard, but emitting one at all means the UI acted on a memory. Every
    // card-targeted binding is swept here, because a gate that covers all but one key is how
    // that bug gets in.
    //
    // The Working section lists `s-live` even while its Crypt is collapsed, but as its own row
    // (`Selection::Attention`): a `Selection::Card` names the tree row, so what is "on screen"
    // for it is the tree's Card rows, exactly as before the sections existed.
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let on_screen: Vec<CardId> = rows(&fixture.view(), agentlemancer_ui::ListChoices::default())
        .iter()
        .filter_map(|row| match row.selection() {
            Some(Selection::Card(card)) => Some(card),
            Some(Selection::Crypt(_) | Selection::Chamber(_) | Selection::Attention(..)) | None => {
                None
            }
        })
        .collect();
    let keys = [
        typed('r'),
        typed('b'),
        shifted(KeyCode::Char('R')),
        key(KeyCode::Enter),
        shifted(KeyCode::Up),
        shifted(KeyCode::Down),
        typed('s'),
        key(KeyCode::Char(' ')),
    ];

    for row_card in [claude("s-live"), opencode("s-dead"), claude("s-idle")] {
        for event in keys {
            let mut ui = selected(Selection::Card(row_card.clone()));

            let outcome = handle_key(event, &mut ui, &fixture.view());

            let named = match &outcome {
                KeyOutcome::Act(
                    Intent::Resurrect { card, .. }
                    | Intent::Bury { card, .. }
                    | Intent::Jump { card }
                    | Intent::Rename { card, .. },
                ) => Some(card.clone()),
                _ => None,
            };
            if let Some(card) = named {
                assert!(
                    on_screen.contains(&card),
                    "{event:?} emitted an Intent for {card:?}, which the collapsed Group hides"
                );
            }
            if let Overlay::Rename { card, .. } = ui.overlay() {
                assert!(
                    on_screen.contains(card),
                    "{event:?} opened rename on {card:?}, which the collapsed Group hides"
                );
            }
        }
    }
}

// ---- modifiers -------------------------------------------------------------------------------

#[test]
fn arrow_keys_require_bare_modifiers_and_shift_arrows_move_nothing() {
    // REWRITTEN (Arc 17, R6): the live Card is selected as its Working row (then the only
    // row it had; since Arc 18, `ADR-0037` C1, it also has its agent row), so a chord is Ignored
    // for its modifiers rather than for naming no row.
    // A chord agentlemancer does not define must do nothing at all — never the nearest thing it does
    // define. ctrl+↓ is not navigation, and shift+↓ — once a manual move, now unbound
    // (`ADR-0031`) — emits no Intent at all.
    let fixture = Fixture::new();
    let before = selected(live_row());

    for modifiers in [
        KeyModifiers::SHIFT,
        KeyModifiers::CONTROL,
        KeyModifiers::ALT,
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
        KeyModifiers::ALT | KeyModifiers::SHIFT,
    ] {
        for code in [KeyCode::Down, KeyCode::Up, KeyCode::Enter, KeyCode::Esc] {
            let mut ui = before.clone();

            let outcome = handle_key(KeyEvent::new(code, modifiers), &mut ui, &fixture.view());

            assert_eq!(outcome, KeyOutcome::Ignored, "{modifiers:?} {code:?}");
            assert_eq!(ui, before, "{modifiers:?} {code:?}: nothing may change");
        }
    }
}

#[test]
fn capital_y_confirms_as_well_as_y() {
    // Shift is not a different answer: a user still holding shift from `R` must not have their
    // confirmation silently swallowed.
    let fixture = Fixture::new();

    for event in [
        shifted(KeyCode::Char('Y')),
        typed('y'),
        shifted(KeyCode::Char('N')),
        typed('n'),
    ] {
        let mut ui = selected(Selection::Card(claude("s-live")));
        ui.arm_confirmation(slay_confirmation());

        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(
            ui.overlay(),
            &Overlay::None,
            "{event:?}: the question was answered either way"
        );
        assert_ne!(
            outcome,
            KeyOutcome::Ignored,
            "{event:?}: a case-shifted answer is still an answer"
        );
    }
}

#[test]
fn handle_key_is_the_only_thing_that_moves_the_selection() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row; as a
    // `Selection::Card` `enter` emitted nothing then, and the claim would have been vacuous. Since
    // Arc 18 (`ADR-0037` C1) that names its agent row; the test keeps its Working row.
    // The view is borrowed immutably, so a key cannot edit Derived or TrackingState — this test
    // pins the other half: a key that emits an Intent leaves the selection where it was, so the
    // user's next key acts on the same Card they were looking at.
    let fixture = Fixture::new();
    let mut ui = selected(live_row());

    let jump = handle_key(key(KeyCode::Enter), &mut ui, &fixture.view());

    assert!(matches!(jump, KeyOutcome::Act(_)), "{jump:?}");
    assert_eq!(ui.selection(), Some(&live_row()));
}

// ---- the arrival keys and Slay (ADR-0004) -----------------------------------------------------

#[test]
fn c_t_and_w_call_a_living_card_to_the_placement_their_key_names() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row, the
    // Idle one as its quiet tree row. Since Arc 18 (`ADR-0037` C1) the Busy Card also has its
    // agent row; the test keeps its Working row.
    // The state decides the action, the key decides where it lands. `s-live` is Busy and
    // `s-idle` is Idle; both are living, so both are Called.
    let fixture = Fixture::new();

    for (ch, placement) in [
        ('c', Placement::SplitRight),
        ('t', Placement::NewTab),
        ('w', Placement::NewWindow),
    ] {
        for (card, selection) in [
            (claude("s-live"), live_row()),
            (claude("s-idle"), Selection::Card(claude("s-idle"))),
        ] {
            let mut ui = selected(selection);

            let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

            assert_eq!(
                intent(&outcome),
                &Intent::Call {
                    card: card.clone(),
                    placement,
                },
                "{ch} on a living Card is a Call to {placement:?}"
            );
        }
    }
}

#[test]
fn c_t_and_w_resurrect_a_dead_card_to_the_same_placement() {
    // Same key, same place, different verb — because a Dead Card has no pane to bring, and
    // Resurrect starts it exactly where the user asked (`plan`'s Rule P remedy, honoured here so
    // the user never has to press a second key).
    let fixture = Fixture::new();

    for (ch, placement) in [
        ('c', Placement::SplitRight),
        ('t', Placement::NewTab),
        ('w', Placement::NewWindow),
    ] {
        let mut ui = selected(Selection::Card(opencode("s-dead")));

        let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &Intent::Resurrect {
                card: opencode("s-dead"),
                placement,
                confirmed: false,
            },
            "{ch} on a Dead Card resurrects it at {placement:?}"
        );
    }
}

#[test]
fn both_come_here_spellings_use_the_default_placement() {
    // The un-modified come-here keys land at the *default arrival* — the right edge under
    // `append-right`, the Portal under `portal` — and the UI names that one
    // `DEFAULT_PLACEMENT` for every path (ADR-0004, ADR-0005: which of the two it becomes is the
    // shell's reading of config.toml, never the UI's).
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(opencode("s-dead")));

    for event in [key(KeyCode::Backspace), typed('c')] {
        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &Intent::Resurrect {
                card: opencode("s-dead"),
                placement: Placement::SplitRight,
                confirmed: false,
            },
            "{event:?}"
        );
    }
}

#[test]
fn x_slays_and_never_pre_confirms() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row — since
    // Arc 18 (`ADR-0037` C1) it also has its agent row; the test keeps its Working row.
    // Exactly `b`'s rule: `confirmed: true` is only ever a Confirmation being handed back, never
    // a keystroke. The UI does not know, and must not decide, that Slay needs asking.
    let fixture = Fixture::new();

    for (card, selection) in [
        (claude("s-live"), live_row()),
        (claude("s-idle"), Selection::Card(claude("s-idle"))),
        (opencode("s-dead"), Selection::Card(opencode("s-dead"))),
    ] {
        let mut ui = selected(selection);

        let outcome = handle_key(typed('x'), &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &Intent::Slay {
                card,
                confirmed: false,
            },
            "even a Dead Card emits the Intent; `plan` answers NothingToSlay"
        );
    }
}

#[test]
fn the_arrival_keys_never_name_a_card_that_is_not_on_screen() {
    // REWRITTEN (Arc 17, R6): the Busy Card never sits in the tree any more, so a
    // `Selection::Card` of it is refused whether or not its Crypt is collapsed; the collapsed
    // Crypt's quiet Dead Card is the one this gate actually hides.
    // The same on-screen gate every card-targeted key passes through: a selection left pointing
    // into a Crypt the user then collapsed must not be acted on (Blast Radius).
    let fixture = Fixture::with_collapsed(&[PROJ]);
    let hidden = opencode("s-dead");

    for ch in ['c', 't', 'w', 'x'] {
        let mut ui = selected(Selection::Card(hidden.clone()));

        let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

        assert_eq!(
            outcome,
            KeyOutcome::Ignored,
            "{ch}: a Card hidden by a collapsed Group is not something to act on"
        );
    }
}

// ---- the help overlay ---------------------------------------------------------------------------

#[test]
fn question_mark_opens_the_key_map_and_esc_closes_it() {
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));

    assert_eq!(
        handle_key(typed('?'), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::Help);

    assert_eq!(
        handle_key(key(KeyCode::Esc), &mut ui, &fixture.view()),
        KeyOutcome::Handled
    );
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn the_help_overlay_takes_every_key_like_any_other_overlay() {
    // An open overlay is modal: typing `x` into the key map must not Slay anything, and only
    // `ctrl+c` is universal.
    let fixture = Fixture::new();

    for event in [typed('x'), typed('c'), typed('b'), typed('q'), typed('j')] {
        let mut ui = selected(Selection::Card(claude("s-live")));
        let _opened = handle_key(typed('?'), &mut ui, &fixture.view());

        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(outcome, KeyOutcome::Ignored, "{event:?}");
        assert_eq!(ui.overlay(), &Overlay::Help, "{event:?}: still open");
    }

    let mut ui = selected(Selection::Card(claude("s-live")));
    let _opened = handle_key(typed('?'), &mut ui, &fixture.view());
    assert_eq!(
        handle_key(
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
            &mut ui,
            &fixture.view()
        ),
        KeyOutcome::Quit,
        "the one universal binding: a modal must never trap the user"
    );
}

#[test]
fn every_key_the_help_lists_is_really_bound() {
    // REWRITTEN (Arc 17, R6, R7): a Busy Card was listed only in Working then, so the Card
    // that sits under an observed worktree row is the quiet Dead one under `proj-fix` — since
    // Arc 18 (`ADR-0037` C1) the Busy Card has its agent row under its worktree too; the keys are
    // still pressed on the Dead one.
    // The anti-drift check: `KEY_HELP` is what the `?` overlay renders and what the module's own
    // doc table is written from, so a line here that does nothing would be the UI lying about
    // itself. Only the single-character list bindings can be exercised this way; the rest name
    // keys (`enter`, `esc`) or gestures (`click`) that have their own tests.
    //
    // A key is exercised on the row its entry is for (`ADR-0031`, R4): `h` hides a project, so it
    // is pressed on a Crypt header; every other key on a Card that sits under an observed
    // worktree row, which is what `i` opens its facts for.
    let fixture = Fixture::with_chambers();

    for entry in KEY_HELP {
        let mut chars = entry.keys.chars();
        let (Some(ch), None) = (chars.next(), chars.next()) else {
            continue;
        };
        let mut ui = selected(match ch {
            'h' => Selection::Crypt(group_id(PROJ)),
            _ => Selection::Card(opencode("s-dead")),
        });

        let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

        assert_ne!(
            outcome,
            KeyOutcome::Ignored,
            "{ch:?} is listed in the key map as {:?} but is bound to nothing",
            entry.effect
        );
    }
}

/// Whether some [`KEY_HELP`] entry names `ch` as one of the plain, unmodified keys it lists.
///
/// `KEY_HELP.keys` packs more than one key into a single entry ("j / k", "shift+F") and
/// spells one key as a word rather than its literal character ("space" for `' '`), so this splits
/// on the delimiters those entries actually use — never on every non-alphanumeric character,
/// which would also eat single-punctuation entries like "!" and "?" themselves. An entry that is
/// a range of digits ("0-9", Arc 22 slice 3's Spell keys) lists every digit
/// between its ends.
fn key_help_lists_char(ch: char) -> bool {
    let spelling = if ch == ' ' {
        "space".to_owned()
    } else {
        ch.to_string()
    };
    KEY_HELP.iter().any(|entry| {
        let mut ends = entry.keys.chars();
        if let (Some(low), Some('-'), Some(high), None) =
            (ends.next(), ends.next(), ends.next(), ends.next())
            && low.is_ascii_digit()
            && high.is_ascii_digit()
        {
            return (low..=high).contains(&ch);
        }
        entry
            .keys
            .split([' ', '/', '+', '-'])
            .any(|token| token == spelling)
    })
}

#[test]
fn every_bound_single_char_key_is_in_key_help() {
    // FIX9, the reverse of `every_key_the_help_lists_is_really_bound`: every plain,
    // unmodified-character key the list handler actually binds must be discoverable in
    // `KEY_HELP`, so a future binding added to `handle_key` without a line here cannot go
    // undiscoverable — a user pressing `?` must see the whole map, never the map minus whatever
    // the last change forgot to document.
    //
    // Swept over every kind of selection (`ADR-0031`): `h` is bound only on a project header and
    // `i` only on a worktree or Card row, so a sweep from one row alone would miss a binding
    // that exists only on another.
    let fixture = Fixture::with_chambers();
    let selections = [
        Selection::Card(claude("s-live")),
        Selection::Attention(claude("s-live"), Section::Working),
        Selection::Crypt(group_id(PROJ)),
        Selection::Chamber(chamber_id(PROJ_FIX)),
    ];

    for selection in selections {
        for code in 0x20u8..=0x7e {
            let ch = char::from(code);
            let mut ui = selected(selection.clone());

            let outcome = handle_key(typed(ch), &mut ui, &fixture.view());

            if outcome == KeyOutcome::Ignored {
                continue;
            }
            assert!(
                key_help_lists_char(ch),
                "{ch:?} is bound on {selection:?} ({outcome:?}) but KEY_HELP does not list it"
            );
        }
    }
}

#[test]
fn the_key_map_uses_the_vocabulary_and_none_of_the_words_context_avoids() {
    // CONTEXT.md's "Avoid" lists apply to what the user reads. The verbs are the reason this test
    // exists here as well as in `core::plan`: the key map is the first place a user meets Call
    // and Slay, and it must name them, not paraphrase them.
    //
    // "banish" joined the list in 2026-08 (ADR-0005) from the other direction than usual: it did
    // not leave the vocabulary, it *changed meaning*. It now names sending a living pane to the
    // Shadowrealm, so the key map may never use it for the kill sense — that action is Slay, and
    // the map must say Slay. The Shadowrealm's own Avoid list (limbo, parking, hidden) is here
    // for the same reason; "crypt" left it 2026-08-12 (CONTEXT.md) — it is now the Crypt
    // facility's own name, and the key map says "Crypt" for real starting this change.
    const AVOIDED: [&str; 44] = [
        "tool",
        "assistant",
        "conversation",
        "chat",
        "instance",
        "entry",
        "item",
        "tile",
        "graveyard",
        "history",
        "archive",
        "section",
        "plugin",
        "stale",
        "degraded",
        "spawn",
        "launch",
        "start",
        "revive",
        "restart",
        "resume",
        "kill",
        "terminate",
        "goto",
        // Brought up to `core::plan`'s coverage (FIX4): Call's Avoid list (fetch, grab, attach)
        // and Slay's (stop, alongside kill/terminate above), plus the rest of Bury's, Jump's,
        // and Rename's Avoid lists that this list had not yet caught up to.
        "fetch",
        "grab",
        "attach",
        "stop",
        "delete",
        "dismiss",
        "remove",
        "focus",
        "activate",
        "retitle",
        "relabel",
        // Slay's Avoid list now names Banish, which means something else entirely (CONTEXT.md).
        "banish",
        // Shadowrealm's Avoid list (CONTEXT.md).
        "limbo",
        "parking",
        "hidden",
        // Banish's own Avoid list: the pane is sent somewhere, not stashed away.
        "stash",
        // The Portal's own Avoid list (CONTEXT.md, 2026-08-09): the place arrivals land is named
        // once, and "slot" — its own former name — is no longer one of its words.
        "slot",
        // Raised's own Avoid list, retired in full 2026-08-10 (CONTEXT.md's "Raise" entry):
        // "track" is retired as the verb — `enter` in the Finder is Raise now, not Track — and
        // "tracked" goes with it. What survives is the *record*'s own spelling (`TrackingState`,
        // `tracked()`, state.json's `tracked` key), which this key-map text never spells at all.
        "track",
        "tracked",
        // The Finder's own Avoid list: the screen is the Finder; "search" is what its query field
        // does.
        "search",
    ];

    let listed: Vec<String> = KEY_HELP
        .iter()
        .map(|entry| format!("{} {}", entry.keys, entry.effect))
        .collect();

    for text in &listed {
        // No carve-out any more. The place arrivals land is the **Portal** (CONTEXT.md), a word
        // that collides with nothing on any Avoid list, so the sweep below runs against the raw
        // text. The exemption this loop used to carry existed only because the old name for that
        // place contained the banned verb "focus"; the 2026-08-09 rename removed the collision
        // rather than the rule, and both "focus" and "slot" are plainly banned again.
        let words: Vec<String> = text
            .to_lowercase()
            .split(|c: char| !c.is_ascii_alphabetic())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect();
        for avoided in AVOIDED {
            assert!(
                !words.iter().any(|word| word == avoided),
                "{text:?} uses the avoided word {avoided:?}"
            );
        }
    }

    let whole = listed.join("\n");
    for named in [
        "Jump",
        "Resurrect",
        "Call",
        "Slay",
        "Bury",
        "Rename",
        "Summon",
    ] {
        assert!(
            whole.contains(named),
            "the key map must name {named} by its own word: {whole}"
        );
    }
}

// ---- the Portal picker (ADR-0005) ---------------------------------------------------------

/// Three panes as a tick would report them: one with everything, one with no cwd, one with no
/// tty — the three shapes the picker has to render honestly.
fn observed_panes() -> Vec<PaneObservation> {
    vec![
        PaneObservation {
            is_active: false,
            pane: PaneId::new(3),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(PROJ)),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
        PaneObservation {
            is_active: false,
            pane: PaneId::new(5),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: Some(TtyName::new("ttys005".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
        PaneObservation {
            is_active: false,
            pane: PaneId::new(9),
            tab: TabId::new(2),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from(SCRATCH)),
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        },
    ]
}

/// The fixture's view, but with this tick's panes attached — what the picker reads.
macro_rules! view_with_panes {
    ($fixture:expr, $panes:expr) => {
        UiView {
            derived: &$fixture.derived,
            tracking: &$fixture.tracking,
            catalog: &$fixture.catalog,
            notices: &$fixture.notices,
            panes: $panes,
            own_pane: None,
            occupants: &[],
            since: &$fixture.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    };
    ($fixture:expr, $panes:expr, own_pane: $own_pane:expr) => {
        UiView {
            derived: &$fixture.derived,
            tracking: &$fixture.tracking,
            catalog: &$fixture.catalog,
            notices: &$fixture.notices,
            panes: $panes,
            own_pane: $own_pane,
            occupants: &[],
            since: &$fixture.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    };
    ($fixture:expr, $panes:expr, occupants: $occupants:expr) => {
        UiView {
            derived: &$fixture.derived,
            tracking: &$fixture.tracking,
            catalog: &$fixture.catalog,
            notices: &$fixture.notices,
            panes: $panes,
            own_pane: None,
            occupants: $occupants,
            since: &$fixture.since,
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        }
    };
}

#[test]
fn p_opens_the_portal_picker_with_the_first_pane_highlighted() {
    let fixture = Fixture::new();
    let panes = observed_panes();
    let view = view_with_panes!(fixture, &panes);
    let mut ui = UiState::new();

    let outcome = handle_key(typed('p'), &mut ui, &view);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::PortalPicker {
            selected: Some(PaneId::new(3)),
        }
    );
}

#[test]
fn the_portal_picker_excludes_agentlemancers_own_pane_from_its_candidates() {
    // FIX 5: agentlemancer's own pane must never be offered as the Portal — designating it would make
    // the next arrival split the sidebar and banish agentlemancer itself. Pane 3 is first in
    // `observed_panes` and would otherwise be the default highlight (see the test above).
    let fixture = Fixture::new();
    let panes = observed_panes();
    let view = view_with_panes!(fixture, &panes, own_pane: Some(PaneId::new(3)));
    let mut ui = UiState::new();

    let outcome = handle_key(typed('p'), &mut ui, &view);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::PortalPicker {
            selected: Some(PaneId::new(5)),
        },
        "the first *pickable* pane is highlighted, never agentlemancer's own"
    );

    // Walking the list never lands on it either.
    for _ in 0..3 {
        let _ = handle_key(typed('j'), &mut ui, &view);
        assert_ne!(
            ui.overlay(),
            &Overlay::PortalPicker {
                selected: Some(PaneId::new(3)),
            }
        );
    }
}

#[test]
fn the_portal_picker_excludes_panes_parked_in_the_shadowrealm_from_its_candidates() {
    // A pane in the Shadowrealm workspace is a window the user is not looking at; offering it as
    // the *next* arrivals' destination would hand the picker a pane nobody can currently see.
    let fixture = Fixture::new();
    let mut panes = observed_panes();
    panes[2].workspace = agentlemancer_core::ports::SHADOWREALM_WORKSPACE.to_owned();
    let view = view_with_panes!(fixture, &panes);
    let mut ui = UiState::new();

    let outcome = handle_key(typed('p'), &mut ui, &view);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(
        ui.overlay(),
        &Overlay::PortalPicker {
            selected: Some(PaneId::new(3)),
        },
        "the highlight still lands on the first pane not in the Shadowrealm's tab"
    );

    // Walking the list never lands on the parked pane either.
    for _ in 0..3 {
        let _ = handle_key(typed('j'), &mut ui, &view);
        assert_ne!(
            ui.overlay(),
            &Overlay::PortalPicker {
                selected: Some(PaneId::new(9)),
            }
        );
    }
}

#[test]
fn designating_agentlemancers_own_pane_through_a_stale_selection_is_refused() {
    // Defense in depth: `selected` names pane 3 (picked while `own_pane` still read `None`);
    // `enter` is then pressed against a view where `own_pane` has become `Some(3)`. `enter` must
    // not hand it out as a designation just because it was highlighted a frame ago.
    let fixture = Fixture::new();
    let panes = observed_panes();
    let opened = view_with_panes!(fixture, &panes, own_pane: None);
    let mut ui = UiState::new();
    let _ = handle_key(typed('p'), &mut ui, &opened);
    assert_eq!(
        ui.overlay(),
        &Overlay::PortalPicker {
            selected: Some(PaneId::new(3)),
        },
        "sanity: pane 3 really is highlighted before `own_pane` changes"
    );

    let now = view_with_panes!(fixture, &panes, own_pane: Some(PaneId::new(3)));
    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &now);

    assert_eq!(
        outcome,
        KeyOutcome::Ignored,
        "agentlemancer's own pane must never be designated, even from a stale selection"
    );
}

#[test]
fn the_portal_picker_walks_the_panes_and_stops_at_both_ends() {
    let fixture = Fixture::new();
    let panes = observed_panes();
    let view = view_with_panes!(fixture, &panes);
    let mut ui = UiState::new();
    let _open = handle_key(typed('p'), &mut ui, &view);

    for expected in [PaneId::new(5), PaneId::new(9)] {
        assert_eq!(handle_key(typed('j'), &mut ui, &view), KeyOutcome::Handled);
        assert_eq!(
            ui.overlay(),
            &Overlay::PortalPicker {
                selected: Some(expected),
            }
        );
    }
    assert_eq!(
        handle_key(typed('j'), &mut ui, &view),
        KeyOutcome::Ignored,
        "the list does not wrap: a picker that wraps makes the last pane unselectable by feel"
    );
    assert_eq!(
        handle_key(key(KeyCode::Up), &mut ui, &view),
        KeyOutcome::Handled
    );
    assert_eq!(
        ui.overlay(),
        &Overlay::PortalPicker {
            selected: Some(PaneId::new(5)),
        }
    );
}

#[test]
fn enter_in_the_portal_picker_designates_the_pane_and_closes() {
    // Not an `Intent`: the Portal is a pane, usually with no Session at all, and what it
    // changes is a shell-owned sidecar rather than anything `core::plan` decides.
    let fixture = Fixture::new();
    let panes = observed_panes();
    let view = view_with_panes!(fixture, &panes);
    let mut ui = UiState::new();
    let _open = handle_key(typed('p'), &mut ui, &view);
    let _down = handle_key(typed('j'), &mut ui, &view);

    let outcome = handle_key(key(KeyCode::Enter), &mut ui, &view);

    assert_eq!(outcome, KeyOutcome::DesignatePortal(PaneId::new(5)));
    assert_eq!(ui.overlay(), &Overlay::None);
}

#[test]
fn the_portal_picker_never_designates_a_pane_this_tick_no_longer_shows() {
    // The overlay holds an id, and the world moves under it: a pane that closed between opening
    // the picker and pressing enter must not be designated, exactly as no card-targeted key acts
    // on a Card that has left the screen.
    let fixture = Fixture::new();
    let panes = observed_panes();
    let mut ui = UiState::new();
    let _open = handle_key(typed('p'), &mut ui, &view_with_panes!(fixture, &panes));

    let gone: Vec<PaneObservation> = panes.into_iter().skip(1).collect();
    let outcome = handle_key(
        key(KeyCode::Enter),
        &mut ui,
        &view_with_panes!(fixture, &gone),
    );

    assert_eq!(outcome, KeyOutcome::Ignored);
}

#[test]
fn the_portal_picker_opens_even_when_no_pane_was_observed() {
    // Opening and saying "none" beats a key that appears to do nothing: an empty list usually
    // means the mux could not be read, and the notices say so.
    let fixture = Fixture::new();
    let mut ui = UiState::new();

    let outcome = handle_key(typed('p'), &mut ui, &view_with_panes!(fixture, &[]));

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::PortalPicker { selected: None });
    assert_eq!(
        handle_key(
            key(KeyCode::Enter),
            &mut ui,
            &view_with_panes!(fixture, &[])
        ),
        KeyOutcome::Ignored,
        "there is nothing to designate"
    );
}

#[test]
fn esc_closes_the_portal_picker_without_designating_anything() {
    let fixture = Fixture::new();
    let panes = observed_panes();
    let view = view_with_panes!(fixture, &panes);
    let mut ui = UiState::new();
    let _open = handle_key(typed('p'), &mut ui, &view);

    let outcome = handle_key(key(KeyCode::Esc), &mut ui, &view);

    assert_eq!(outcome, KeyOutcome::Handled);
    assert_eq!(ui.overlay(), &Overlay::None);
}

// ---- Summon's commit keys (ADR-0005) ----------------------------------------------------------

#[test]
fn the_summon_commit_key_chooses_the_placement() {
    // `enter`, `t`, `w` — the same three the list's own gestures offer, so a Summon is not the
    // one arrival that cannot be aimed. Safe as bare letters only because this overlay has no
    // text field (see the module docs).
    let fixture = Fixture::new();

    for (event, placement) in [
        (key(KeyCode::Enter), Placement::SplitRight),
        (typed('t'), Placement::NewTab),
        (typed('w'), Placement::NewWindow),
    ] {
        let mut ui = selected(Selection::Crypt(group_id(PROJ)));
        let _open = handle_key(typed('s'), &mut ui, &fixture.view());

        let outcome = handle_key(event, &mut ui, &fixture.view());

        assert_eq!(
            intent(&outcome),
            &Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from(PROJ),
                placement,
            },
            "{event:?}"
        );
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

// ---- the refusal shake (ADR-0005) -------------------------------------------------------------

#[test]
fn a_shake_runs_its_bounded_course_and_then_ends() {
    // The effect is bounded by construction: the shell counts beats, the state counts frames,
    // and nothing here can leave a Card jittering forever.
    //
    // NIT 16: the loop bound is the literal 4 (`ADR-0005`'s "four frames about 50 ms apart"),
    // never `agentlemancer_ui::SHAKE_FRAMES` itself — deriving the expectation from the same constant
    // the implementation reads would make this test pass even if `SHAKE_FRAMES` drifted away
    // from the spec, checked separately just below.
    assert_eq!(
        agentlemancer_ui::SHAKE_FRAMES,
        4,
        "ADR-0005 specifies four frames; a change here is a design change, not a refactor"
    );
    let mut ui = UiState::new();
    ui.start_shake(claude("s-live"));

    for expected in 1..4 {
        ui.advance_shake(1);
        assert_eq!(ui.shake().map(|shake| shake.frame), Some(expected));
    }
    ui.advance_shake(1);
    assert_eq!(ui.shake(), None, "it ends of its own accord");
}

#[test]
fn coalesced_beats_end_a_shake_early_rather_than_letting_it_run_long() {
    // ADR-0005: a missed frame ends the animation. The shell coalesces the wakes it was too busy
    // to draw, so a slow tick must shorten the effect, never extend it.
    let mut ui = UiState::new();
    ui.start_shake(claude("s-live"));

    ui.advance_shake(agentlemancer_ui::SHAKE_FRAMES);

    assert_eq!(ui.shake(), None);
}

#[test]
fn beats_arriving_after_a_shake_has_ended_do_nothing_at_all() {
    // The whole reason the timer can be fired and forgotten.
    let mut ui = UiState::new();
    ui.advance_shake(3);
    assert_eq!(ui.shake(), None);

    ui.start_shake(claude("s-live"));
    ui.advance_shake(u8::MAX);
    assert_eq!(ui.shake(), None, "saturation ends it rather than wrapping");
}

#[test]
fn a_shake_follows_the_card_that_was_refused_not_the_selection() {
    let mut ui = UiState::new();
    ui.select(Selection::Card(claude("s-live")));
    ui.start_shake(opencode("s-dead"));

    ui.select(Selection::Card(claude("s-idle")));

    assert_eq!(
        ui.shake().and_then(|shake| shake.card().cloned()),
        Some(opencode("s-dead"))
    );
}

// ---- `z`: zoom agentlemancer's own pane (`ADR-0033`, R1) ----------------------------------------

#[test]
fn z_on_the_sidebar_asks_to_zoom_whatever_is_selected() {
    // The direction is not the key's to choose: `Intent::Zoom` carries nothing, and `plan` reads
    // this tick's `is_zoomed` (R1). Nothing selected, a Card, a header: the same Intent, and the
    // selection is left where it was.
    let fixture = Fixture::new();
    for start in [
        UiState::new(),
        selected(Selection::Card(claude("s-live"))),
        selected(Selection::Crypt(group_id(PROJ))),
    ] {
        let mut ui = start.clone();
        let outcome = handle_key(typed('z'), &mut ui, &fixture.view());
        assert_eq!(outcome, KeyOutcome::Act(Intent::Zoom));
        assert_eq!(ui.selection(), start.selection());
        assert_eq!(ui.overlay(), &Overlay::None);
    }
}

#[test]
fn a_modified_z_is_not_zoom() {
    // A `Char` binding ignores shift only; `ctrl+z` and `alt+z` are chords nothing defines.
    let fixture = Fixture::new();
    for modifiers in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        let mut ui = UiState::new();
        assert_eq!(
            handle_key(
                KeyEvent::new(KeyCode::Char('z'), modifiers),
                &mut ui,
                &fixture.view()
            ),
            KeyOutcome::Ignored,
            "{modifiers:?}"
        );
    }
}

#[test]
fn z_inside_an_overlay_with_a_text_field_is_text_never_zoom() {
    // REWRITTEN (Arc 17, R6): the Busy Card was selectable only as its Working row, so the
    // live Card is selected there for `r` to open the rename field at all; since Arc 18
    // (`ADR-0037` C1) it also has its agent row, and the test keeps its Working row.
    // An open overlay takes every key (module doc, "Overlays"): `z` is a letter in the Finder's
    // query and in the rename field.
    let fixture = Fixture::new();

    let mut finder = UiState::new();
    let _open = handle_key(typed('f'), &mut finder, &fixture.view());
    let outcome = handle_key(typed('z'), &mut finder, &fixture.view());
    assert!(!matches!(outcome, KeyOutcome::Act(_)), "{outcome:?}");
    assert!(
        matches!(finder.overlay(), Overlay::Finder { query, .. } if query == "z"),
        "{:?}",
        finder.overlay()
    );

    let mut rename = selected(live_row());
    let _open = handle_key(typed('r'), &mut rename, &fixture.view());
    let outcome = handle_key(typed('z'), &mut rename, &fixture.view());
    assert!(!matches!(outcome, KeyOutcome::Act(_)), "{outcome:?}");
    assert!(
        matches!(rename.overlay(), Overlay::Rename { input, .. } if input == "z"),
        "{:?}",
        rename.overlay()
    );
}

#[test]
fn z_while_a_card_is_armed_zooms_and_disarms_like_every_sidebar_intent() {
    // D2's structural rule, unchanged: a bare-sidebar key that emits an `Intent` disarms first,
    // so no stale arming rides behind the zoom.
    let fixture = Fixture::new();
    let mut ui = selected(Selection::Card(claude("s-live")));
    ui.arm(
        agentlemancer_ui::ArmedSubject::Card(claude("s-live")),
        "refactor the parser",
        &[],
    );

    let outcome = handle_key(typed('z'), &mut ui, &fixture.view());

    assert_eq!(outcome, KeyOutcome::Act(Intent::Zoom));
    assert!(ui.armed().is_none());
}

#[test]
fn the_key_map_teaches_z_in_both_vocabularies() {
    for words in [
        agentlemancer_core::lexicon::Words::Necromancer,
        agentlemancer_core::lexicon::Words::Plain,
    ] {
        let entry = agentlemancer_ui::key_help(words)
            .iter()
            .find(|entry| entry.keys == "z")
            .unwrap_or_else(|| panic!("{words:?}: `z` is not in the key map"));
        assert!(entry.effect.contains("zoom"), "{:?}", entry.effect);
        assert!(entry.effect.chars().count() <= 38, "{:?}", entry.effect);
    }
}
