//! ADR-0022: a Raised Card whose folder is gone says so in the Finder, the same way a buried row
//! already does.
//!
//! **This drives the actual composition seam, not a helper in isolation** (review finding R1 on
//! the first design round: a test of `repo_outcome_exists`/`raised_folder_facts` alone can pass
//! while no Raised Finder row ever receives the fact). Each test below:
//!
//! 1. Builds a `Derived` with one Raised Card and a matching `RepoResolution` for its folder.
//! 2. Calls `agentlemancer_core::finder::raised_folder_facts` — the one function this arc adds — to
//!    get the per-folder facts it produces.
//! 3. Applies every entry through the **real, unmodified** `Enrichment::record` (already-`pub`,
//!    pre-existing API).
//! 4. Calls the **real, unmodified** `CatalogView::finder_cards` and reads the real
//!    `FinderCard::folder_missing` field.
//!
//! Steps 3 and 4 need no fix at all — `finder_cards`'s existing `folder_missing` expression
//! already reads `Enrichment` generically, with no distinction between a Catalog-only row's
//! budgeted probe answer and a Raised row's free one. The only gap this arc closes is step 2:
//! nothing before it ever produced a fact for a Raised row's folder to record.
//!
//! **Correction (`ADR-0022`, run 2):** `raised_folder_facts` is implemented for real in this
//! tree, not a `todo!()` — these tests pass today, proving the marker reaches the Finder through
//! the exact same path a Catalog-only row's marker already does, not through an unmodified copy.
//! What they do **not** prove is that `crates/agentlemancer/src/run.rs`'s own tick loop ever calls
//! this composition at all — every function call here is made directly by the test, in the same
//! order `run.rs` makes it, so deleting `run.rs`'s own wiring leaves every test below green
//! (D7's own finding, raised four times against run 1 and closed by D8/J14, not by this
//! file). `crates/agentlemancer-e2e/tests/finder_gone_folder.rs`'s `j14_…` is what proves the running
//! program, driving the built binary rather than calling `raised_folder_facts` itself; this file
//! stays as the fast, precise regression net for the pure composition (D8.1: necessary, not
//! sufficient).

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, HarnessKind, SessionId, Standing, StateReason, TickId,
    Timestamp,
};
use agentlemancer_core::finder::{Enrichment, FinderSort, raised_folder_facts};
use agentlemancer_core::reconcile::{Derived, RepoOutcome, RepoResolution};
use agentlemancer_ui::{CatalogEntry, CatalogView, FinderRequest};

const REFRESHED: i64 = 1_700_000_000_000;

fn id(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn raised_card(session: &str, folder: &str) -> Card {
    Card {
        id: id(session),
        state: CardState::Idle,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: "a raised session".to_owned(),
        folder: PathBuf::from(folder),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

/// A `Derived`/`CatalogView`/`FinderRequest` fixture for exactly one Raised Card, so each test
/// below is free to assert on the single row it built.
struct Fixture {
    derived: Derived,
    catalog: CatalogView,
}

impl Fixture {
    fn one_raised_card(session: &str, folder: &str) -> Self {
        let card = raised_card(session, folder);
        let derived = Derived {
            tick: TickId::new(1),
            crypts: Vec::new(),
            cards: vec![card],
            hidden_crypts: Vec::new(),
        };
        let catalog = CatalogView {
            entries: vec![CatalogEntry {
                id: id(session),
                title: "a raised session".to_owned(),
                alias: None,
                folder: PathBuf::from(folder),
                last_active: Some(Timestamp::new(REFRESHED)),
                standing: Some(Standing::Raised),
                superseded: false,
            }],
            skipped: Vec::new(),
            refreshed_at: Some(Timestamp::new(REFRESHED)),
            home: None,
            enrichment: Enrichment::new(),
        };
        Self { derived, catalog }
    }

    /// Runs the real seam this arc adds: `raised_folder_facts` over this fixture's own Card and
    /// `repos`, applied through the real `Enrichment::record` — **mirroring `run.rs`'s own
    /// wiring exactly**, `forget`-ing every Raised Card's folder first (design review round 3's
    /// R10: a folder answered this tick must never keep a stale answer from an earlier call to
    /// this same method).
    fn apply_raised_folder_facts(&mut self, repos: &[RepoResolution]) {
        for card in &self.derived.cards {
            self.catalog.enrichment.forget(&card.folder);
        }
        let facts: BTreeMap<PathBuf, agentlemancer_core::finder::FolderFacts> =
            raised_folder_facts(&self.derived.cards, repos);
        for (folder, folder_facts) in facts {
            self.catalog.enrichment.record(folder, folder_facts);
        }
    }

    fn folder_missing(&self, session: &str) -> bool {
        let rows = self.catalog.finder_cards(
            &FinderRequest {
                query: "",
                scope: None,
                sort: FinderSort::Match,
            },
            &self.derived,
        );
        rows.iter()
            .find(|row| row.id == id(session))
            .unwrap_or_else(|| panic!("the fixture's own Card must draw exactly one Finder row"))
            .folder_missing
    }
}

#[test]
fn a_raised_cards_gone_folder_earns_the_finder_marker() {
    let mut fixture = Fixture::one_raised_card("s1", "/w/gone");
    let repos = vec![RepoResolution {
        folder: PathBuf::from("/w/gone"),
        outcome: RepoOutcome::FolderGone,
    }];

    fixture.apply_raised_folder_facts(&repos);

    assert!(
        fixture.folder_missing("s1"),
        "a Raised Card on a folder RepoOutcome::FolderGone resolved this tick must draw the \
         Finder's gone-folder marker, exactly as a buried row on the same gone folder already does"
    );
}

#[test]
fn a_raised_cards_existing_folder_never_earns_the_marker() {
    let mut fixture = Fixture::one_raised_card("s2", "/w/proj");
    let repos = vec![RepoResolution {
        folder: PathBuf::from("/w/proj"),
        outcome: RepoOutcome::Repository {
            root: PathBuf::from("/w/proj"),
            toplevel: PathBuf::from("/w/proj"),
            worktree: None,
        },
    }];

    fixture.apply_raised_folder_facts(&repos);

    assert!(
        !fixture.folder_missing("s2"),
        "a folder RepoOutcome::Repository resolved this tick must never draw the gone-folder \
         marker"
    );
}

#[test]
fn a_raised_cards_unanswerable_folder_never_earns_the_marker_either() {
    // D2: "an unprobed folder is not a missing one." A `git` probe that could not answer must
    // never be strengthened into the Finder's gone-folder claim.
    let mut fixture = Fixture::one_raised_card("s3", "/w/flaky");
    let repos = vec![RepoResolution {
        folder: PathBuf::from("/w/flaky"),
        outcome: RepoOutcome::Unresolved {
            expected: "git rev-parse --show-toplevel to succeed or say plainly it is not a \
                       repository"
                .to_owned(),
            found: "git timed out".to_owned(),
        },
    }];

    fixture.apply_raised_folder_facts(&repos);

    assert!(
        !fixture.folder_missing("s3"),
        "a folder RepoOutcome::Unresolved this tick must never draw the gone-folder marker — an \
         unprobed folder is not a missing one"
    );
}

#[test]
fn a_gone_folder_that_regresses_to_unanswerable_the_next_tick_loses_the_marker() {
    // Design review round 3's R10: `Enrichment` is not rebuilt every tick (only when the search
    // overlay opens), and `raised_folder_facts` produces no entry at all for an unanswerable
    // folder — so a caller that only ever calls `record` and never withdraws a stale answer
    // would keep tick N's "gone" marker showing forever, even once tick N+1 can no longer
    // confirm it. This drives the *same* `Fixture` through two ticks in sequence: first a real
    // `FolderGone` answer (the marker must appear), then an `Unresolved` one for the identical
    // folder (the marker must disappear the same tick, not linger from the first call).
    let mut fixture = Fixture::one_raised_card("s4", "/w/flaky-then-gone");

    let gone = vec![RepoResolution {
        folder: PathBuf::from("/w/flaky-then-gone"),
        outcome: RepoOutcome::FolderGone,
    }];
    fixture.apply_raised_folder_facts(&gone);
    assert!(
        fixture.folder_missing("s4"),
        "the first tick's real FolderGone answer must draw the marker"
    );

    let unresolved = vec![RepoResolution {
        folder: PathBuf::from("/w/flaky-then-gone"),
        outcome: RepoOutcome::Unresolved {
            expected: "git rev-parse --show-toplevel to succeed or say plainly it is not a \
                       repository"
                .to_owned(),
            found: "git timed out".to_owned(),
        },
    }];
    fixture.apply_raised_folder_facts(&unresolved);
    assert!(
        !fixture.folder_missing("s4"),
        "a folder that regresses to Unresolved on the very next tick must lose the marker \
         immediately, not keep showing the previous tick's now-stale gone-folder answer"
    );
}
