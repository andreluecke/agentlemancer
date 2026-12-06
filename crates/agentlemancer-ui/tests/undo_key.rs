//! Acceptance test for A2's UI seam (`ADR-0020`, D3): `u` emits `Intent::Undo` — selection-
//! independent, and always with `candidate: None`, since this layer has no access to the
//! shell's own undo slot (`Shell::act`'s own `enrich` step attaches the real value).

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Crypt, CryptId, HarnessKind, SessionId, StateReason,
    TickId, TrackingState, TrackingStateParts,
};
use agentlemancer_core::plan::Intent;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices, Selection,
    StateSince, UiState, UiView, handle_key,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

const PROJ: &str = "/w/proj";

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: &CardId) -> Card {
    Card {
        id: id.clone(),
        state: CardState::Idle,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: String::new(),
        folder: PathBuf::from(PROJ),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

fn view(cards: Vec<Card>, tracking: &TrackingState, catalog: &CatalogView) -> Derived {
    let ids: Vec<_> = cards.iter().map(|c| c.id.clone()).collect();
    let _ = tracking;
    let _ = catalog;
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(PROJ)),
            title: "proj".to_owned(),
            cards: ids,
            kind: agentlemancer_core::domain::CryptKind::Folder,
            hidden: false,
            chambers: Vec::new(),
        }],
        cards,
        hidden_crypts: Vec::new(),
    }
}

fn key(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

#[test]
fn u_emits_undo_with_no_candidate_when_a_card_is_selected() {
    let id = card_id("s-1");
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([id.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let catalog = CatalogView::unloaded();
    let derived = view(vec![card(&id)], &tracking, &catalog);
    let notices = Notices::none();
    let mut ui = UiState::new();
    ui.select(Selection::Card(id));

    let outcome = handle_key(
        key('u'),
        &mut ui,
        &UiView {
            derived: &derived,
            tracking: &tracking,
            catalog: &catalog,
            notices: &notices,
            panes: &[],
            own_pane: None,
            occupants: &[],
            since: &StateSince::default(),
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        },
    );

    assert_eq!(
        outcome,
        KeyOutcome::Act(Intent::Undo { candidate: None }),
        "u always emits candidate: None — Shell::act's own enrich attaches the real value"
    );
}

#[test]
fn u_emits_undo_even_with_nothing_selected() {
    // D3: undo restores whatever the shell last buried, not whatever row happens to be selected
    // — an empty sidebar must not swallow the keystroke.
    let tracking = TrackingState::default();
    let catalog = CatalogView::unloaded();
    let derived = view(Vec::new(), &tracking, &catalog);
    let notices = Notices::none();
    let mut ui = UiState::new();

    let outcome = handle_key(
        key('u'),
        &mut ui,
        &UiView {
            derived: &derived,
            tracking: &tracking,
            catalog: &catalog,
            notices: &notices,
            panes: &[],
            own_pane: None,
            occupants: &[],
            since: &StateSince::default(),
            now: None,
            cockpit: &CockpitFacts::EMPTY,
        },
    );

    assert_eq!(outcome, KeyOutcome::Act(Intent::Undo { candidate: None }));
}
