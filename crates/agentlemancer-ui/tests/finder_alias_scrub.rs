//! ADR-0022: a local alias carrying a raw `ESC` never reaches a buried Finder row's drawn title
//! unscrubbed either.
//!
//! R2's own ruling: this is a *second* boundary from the Raised-Card one
//! (`crates/agentlemancer-core/tests/raised_card_alias_scrub.rs`) — `CatalogView::from_catalog` reads the same
//! raw `TrackingState::aliases()` map independently, for every Catalog entry whether or not it
//! has a Card, so "A4 must prove both a Raised Card and a buried Finder row" is two boundaries,
//! not one fixed twice.
//!
//! **Drives the real `from_catalog` boundary, not a fixture that skips past it.** The first
//! design round's version of this test built a `CatalogEntry` with the hostile alias already
//! sitting in `CatalogEntry.alias`, bypassing `from_catalog` entirely — ADR-0022 names
//! `from_catalog` as exactly where this scrub must land (D4: scrub where the title *enters*, not
//! where it is drawn), so a test that never calls `from_catalog` would stay red forever even
//! after the real fix landed there (review finding R3 on the first design round). This version
//! builds a raw `Catalog`/`TrackingState` — the actual persisted shapes — and calls
//! `CatalogView::from_catalog` itself.
//!
//! This entry is deliberately **buried and Card-less**: the row the Finder is uniquely for, and
//! the row wave 31/`ADR-0016` already worked hard to keep honest about state — the one thing left
//! unscrubbed here is its drawn text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, Catalog, HarnessKind, SessionId, SessionListing, Timestamp, TrackingState,
    TrackingStateParts, scrub_title_text,
};
use agentlemancer_core::finder::FinderSort;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_ui::{CatalogView, FinderRequest};

const REFRESHED: i64 = 1_700_000_000_000;
const HOSTILE_ALIAS: &str = "renamed\u{1b}]0;pwned\u{07} pane";

fn buried_id() -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new("s-buried".to_owned()),
    }
}

#[test]
fn a_buried_finder_rows_alias_reaches_the_drawn_title_scrubbed() {
    let id = buried_id();

    let catalog_snapshot = Catalog {
        sessions: vec![SessionListing {
            id: id.clone(),
            title: "native title".to_owned(),
            title_is_derived: false,
            folder: PathBuf::from("/w/proj"),
            last_active: Some(Timestamp::new(REFRESHED)),
        }],
        skipped: Vec::new(),
    };

    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::from([id.clone()]),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(id.clone(), HOSTILE_ALIAS.to_owned())]),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    // The real boundary ADR-0022 names: `from_catalog` is where the raw persisted alias must be
    // scrubbed before it becomes a `CatalogEntry`, not a fixture that hands one in pre-hostile.
    let catalog = CatalogView::from_catalog(
        &catalog_snapshot,
        &tracking,
        &LineageResolution::default(),
        None,
        Timestamp::new(REFRESHED),
    );

    let derived = Derived {
        tick: agentlemancer_core::domain::TickId::new(1),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    };

    let rows = catalog.finder_cards(
        &FinderRequest {
            query: "",
            scope: None,
            sort: FinderSort::Match,
        },
        &derived,
    );

    let row = rows
        .iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("the buried entry must still draw a Finder row"));

    // The exact scrubbed value, not merely "no control characters survived" (review finding R3
    // on the first design round: a bool-shaped check also passes if the title were dropped or
    // replaced with unrelated safe text).
    let Some(expected) = scrub_title_text(HOSTILE_ALIAS) else {
        panic!("the hostile alias must scrub to non-empty text, or this fixture proves nothing");
    };
    assert_eq!(
        row.title, expected,
        "a buried Finder row's drawn title must equal `scrub_title_text`'s own answer for the \
         raw alias, not merely contain no control characters"
    );
}

/// The griller's own R5 ruling, this boundary's half: an alias that scrubs to nothing (here, one
/// made entirely of control bytes — no printable payload at all, unlike an OSC *sequence* whose
/// digits and text are ordinary printable characters once its `ESC`/`BEL` bytes are gone) must be
/// **absent for display** — `CatalogEntry::alias` becomes `None`, not `Some(String::new())` — so
/// [`CatalogEntry::display_title`]'s existing fallback chain (native title, then folder, then
/// [`agentlemancer_ui::theme::UNTITLED`]) runs exactly as it already does for a Session with no alias
/// at all, rather than a caller having to special-case "alias present but empty" a second time.
#[test]
fn a_buried_finder_rows_alias_that_scrubs_to_nothing_yields_to_the_scrubbed_native_title() {
    let id = buried_id();
    // Pure Unicode control category (`char::is_control`): `ESC`, `BEL`, backspace, form feed —
    // no printable payload for `scrub_title_text` to leave standing.
    let all_control_alias = "\u{1b}\u{07}\u{1b}\u{9d}\u{08}\u{0c}";
    assert_eq!(
        scrub_title_text(all_control_alias),
        None,
        "this fixture's alias must scrub to nothing, or it is not testing the case it claims to"
    );

    let catalog_snapshot = Catalog {
        sessions: vec![SessionListing {
            id: id.clone(),
            title: "native title".to_owned(),
            title_is_derived: false,
            folder: PathBuf::from("/w/proj"),
            last_active: Some(Timestamp::new(REFRESHED)),
        }],
        skipped: Vec::new(),
    };

    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::from([id.clone()]),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::from([(id.clone(), all_control_alias.to_owned())]),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });

    let catalog = CatalogView::from_catalog(
        &catalog_snapshot,
        &tracking,
        &LineageResolution::default(),
        None,
        Timestamp::new(REFRESHED),
    );

    let entry = catalog
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .unwrap_or_else(|| panic!("the buried entry must still be present in the Catalog"));
    assert_eq!(
        entry.alias, None,
        "an alias that scrubs to nothing must read back as no alias at all, never as \
         `Some(String::new())` — the empty-alias case is reserved for a user's own deliberate \
         choice, not a hostile string with no printable text"
    );

    let derived = Derived {
        tick: agentlemancer_core::domain::TickId::new(1),
        crypts: Vec::new(),
        cards: Vec::new(),
        hidden_crypts: Vec::new(),
    };
    let rows = catalog.finder_cards(
        &FinderRequest {
            query: "",
            scope: None,
            sort: FinderSort::Match,
        },
        &derived,
    );
    let row = rows
        .iter()
        .find(|row| row.id == id)
        .unwrap_or_else(|| panic!("the buried entry must still draw a Finder row"));
    assert_eq!(
        row.title, "native title",
        "a buried Finder row whose alias scrubs to nothing must draw the folder's own (scrubbed) \
         native title, never an empty title"
    );

    // Read, never write: the exact bytes a user wrote survive in `TrackingState`, whatever this
    // boundary chooses to display.
    assert_eq!(
        tracking.aliases().get(&id),
        Some(&all_control_alias.to_owned()),
        "this rule governs what is displayed, never what is persisted"
    );
}
