//! Acceptance tests for A4 and D6 (`ADR-0020`): the pure "did burying this Card leave a
//! linked-worktree chamber with no Raised Card in it" decision, and the type-enforced
//! unmintability of a [`WorktreeTarget`] for the main checkout.
//!
//! Direct unit tests over [`agentlemancer_core::plan::chamber_emptied_by_bury`] alone — no
//! `reconcile`, no `TrackingState` — because D4 requires this decision to be a pure function
//! with its own direct tests, and every fact it needs (a buried `CardId`, the tick's remaining
//! `Card`s, and the `chamber_of` map) is cheap to build by hand.

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, ChamberId, HarnessKind, SessionId, StateReason,
    WorktreeTarget,
};
use agentlemancer_core::plan::chamber_emptied_by_bury;

const PROJ: &str = "/w/proj";
const CHAMBER: &str = "/w/proj-fix";

fn card_id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// A minimal Card: no pane, no agent, no badges — only what this module's own decision reads
/// (`id`, `lineage.folded`). Every other field is the honest "nothing observed" default.
fn card(id: &CardId, state: CardState) -> Card {
    Card {
        id: id.clone(),
        state,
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

fn card_with_folded(id: &CardId, folded: Vec<CardId>) -> Card {
    Card {
        lineage: CardLineage {
            superseded: false,
            folded,
        },
        ..card(id, CardState::Dead)
    }
}

fn chamber() -> ChamberId {
    ChamberId::new(PathBuf::from(CHAMBER))
}

#[test]
fn the_last_raised_card_in_a_chamber_being_buried_offers_the_chamber() {
    let buried = card_id("s-last");
    let chamber_of = BTreeMap::from([(buried.clone(), chamber())]);
    let cards = vec![card(&buried, CardState::Idle)];

    assert_eq!(
        chamber_emptied_by_bury(&buried, &cards, &chamber_of),
        Some(chamber()),
        "the only Raised Card in the chamber was the one just buried"
    );
}

#[test]
fn a_dead_row_remaining_in_the_chamber_blocks_the_offer() {
    // D5: Dead Cards count as present — "empty" must not mean "empty except for what you can
    // see".
    let buried = card_id("s-buried");
    let survivor = card_id("s-dead-survivor");
    let chamber_of = BTreeMap::from([(buried.clone(), chamber()), (survivor.clone(), chamber())]);
    let cards = vec![
        card(&buried, CardState::Idle),
        card(&survivor, CardState::Dead),
    ];

    assert_eq!(
        chamber_emptied_by_bury(&buried, &cards, &chamber_of),
        None,
        "a Dead Card is still a Raised Card — the chamber is not empty"
    );
}

#[test]
fn the_main_checkout_emptying_offers_nothing_because_it_has_no_chamber() {
    // D6, D11: the main checkout never carries a chamber identity at all, so this function
    // cannot even be asked the question about it — `None` is the only answer `chamber_of`
    // permits, structurally, not a special case this function decides.
    let buried = card_id("s-main");
    let chamber_of = BTreeMap::new(); // no chamber entry for a main-checkout Card
    let cards = vec![card(&buried, CardState::Idle)];

    assert_eq!(
        chamber_emptied_by_bury(&buried, &cards, &chamber_of),
        None,
        "no chamber identity means no target could ever be minted for it (D6, D11)"
    );
}

#[test]
fn a_bury_with_a_folded_dead_ancestor_behind_it_still_occupies_the_chamber() {
    // D5: a Dead lineage ancestor folded behind the very head being buried has no `Derived`
    // row of its own to be counted by `chamber_of` — it must still block the offer.
    let ancestor = card_id("s-ancestor");
    let head = card_id("s-head");
    let chamber_of = BTreeMap::from([(head.clone(), chamber())]);
    let cards = vec![card_with_folded(&head, vec![ancestor])];

    assert_eq!(
        chamber_emptied_by_bury(&head, &cards, &chamber_of),
        None,
        "the folded ancestor is still tracked and not buried; the chamber is not empty"
    );
}

#[test]
fn a_bury_that_leaves_no_other_chamber_card_and_no_fold_offers_the_chamber() {
    // The positive counterpart of the folded-ancestor case above: a head with an EMPTY fold
    // list still offers, once it is the last Raised Card in its chamber.
    let head = card_id("s-head-no-fold");
    let chamber_of = BTreeMap::from([(head.clone(), chamber())]);
    let cards = vec![card_with_folded(&head, Vec::new())];

    assert_eq!(
        chamber_emptied_by_bury(&head, &cards, &chamber_of),
        Some(chamber()),
        "an empty fold list carries no hidden occupant"
    );
}

#[test]
fn a_buried_catalog_entry_never_blocks_the_offer_because_it_is_not_in_derived_cards() {
    // D5: "already-buried Catalog entries do not block and are not mentioned." This function's
    // only inputs are `Derived::cards` and the tick's `chamber_of` map, and a buried Session is,
    // by `reconcile`'s own contract, never present in `Derived::cards` — so this hazard is
    // structurally excluded by the *type* of what is passed in, not by a runtime branch here.
    // This test pins that fact directly: `chamber_of` names a second Card in the same chamber
    // (standing in for a Session the Catalog still lists but the sidebar does not — a buried
    // one), yet because it is absent from `cards`, the function correctly still offers.
    let buried = card_id("s-last-raised");
    let already_buried = card_id("s-already-buried"); // in chamber_of, but NOT in cards
    let chamber_of = BTreeMap::from([(buried.clone(), chamber()), (already_buried, chamber())]);
    let cards = vec![card(&buried, CardState::Idle)]; // the buried Catalog entry has no row

    assert_eq!(
        chamber_emptied_by_bury(&buried, &cards, &chamber_of),
        Some(chamber()),
        "a Session the chamber_of map still names but Derived::cards does not carry must not \
         block — it reads exactly like an already-buried Catalog entry"
    );
}

#[test]
fn a_raised_card_in_a_collapsed_crypt_still_blocks_the_offer() {
    // D5: "a collapsed Crypt emits no Card rows at all... may not make a chamber look empty."
    // `chamber_emptied_by_bury` takes `Derived::cards` directly — never the sidebar's own row
    // list, which is where collapsing happens (agentlemancer-ui, an entirely different crate this
    // function cannot see into). A Raised survivor in `cards` blocks the offer here exactly the
    // same whether or not its Crypt happens to be collapsed on screen this tick — this test
    // pins the shape (a normal Derived::cards entry) that is D5's collapsed-Crypt case, and
    // documents why collapse cannot be modelled any other way at this pure-function boundary.
    let buried = card_id("s-buried-under-collapse");
    let survivor = card_id("s-survivor-under-collapse");
    let chamber_of = BTreeMap::from([(buried.clone(), chamber()), (survivor.clone(), chamber())]);
    let cards = vec![
        card(&buried, CardState::Idle),
        card(&survivor, CardState::Idle),
    ];

    assert_eq!(
        chamber_emptied_by_bury(&buried, &cards, &chamber_of),
        None,
        "a Raised survivor blocks the offer regardless of whether its Crypt is drawn collapsed \
         this tick — this function has no way to see, or be swayed by, that rendering fact"
    );
}

#[test]
fn a_worktree_target_is_unmintable_for_the_main_checkout_by_construction() {
    // D6: `WorktreeTarget::mint`/`for_test` return `Option<Self>`, `None` exactly when
    // `root == toplevel` — the main checkout's own shape, since its repository root *is* its
    // own toplevel. This is the real enforcement: the only constructor either side of the crate
    // boundary has *refuses*, structurally, forcing every caller (including a coder's future
    // `plan_archive_worktree` implementation) to handle the refusal rather than silently
    // accepting a main-checkout target. A test that only checked two unequal literals differ
    // would prove nothing about this; this one calls the constructor with the exact bad input.
    let main_checkout = PathBuf::from(PROJ);

    assert_eq!(
        WorktreeTarget::for_test(main_checkout.clone(), main_checkout),
        None,
        "root == toplevel is exactly the main checkout's own shape; minting must refuse it"
    );
}

#[test]
fn a_genuine_chamber_still_mints() {
    // The positive counterpart: a toplevel that differs from the repository root — a real
    // linked worktree — mints normally.
    let root = PathBuf::from(PROJ);
    let toplevel = PathBuf::from(CHAMBER);

    let Some(target) = WorktreeTarget::for_test(root.clone(), toplevel.clone()) else {
        panic!("a chamber whose toplevel differs from the repo root must mint")
    };

    assert_eq!(target.root(), root);
    assert_eq!(target.toplevel(), toplevel);
}
