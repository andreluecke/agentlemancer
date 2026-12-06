//! Acceptance tests for **Chambers** (worktree rows), first written for `docs/adr/0019-chambers.md`
//! and rewritten for `docs/adr/0031-projects-and-worktrees-observed-from-git.md` (Arc 15).
//!
//! A1 (a Card's row and the row order), A5 (a Bury leaves a listed row), A6 (gone-folder
//! fall-out without a listing), R-death (Dead never removes a row), and A7 (Finder untouched) —
//! all exercised end to end through [`reconcile`], the public entry point. The contract is what a
//! caller observes in `Reconciled::derived.crypts[_]`, not how it got there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, ChamberId, CryptId, HarnessKind, SessionId, SessionListing, TickId,
    Timestamp, TrackingState, TrackingStateParts, WorktreeBadge,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::finder::FacetKey;
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
use agentlemancer_core::reconcile::{
    PortReach, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};

const NOW: i64 = 1_700_000_000_000;
const PROJ: &str = "/w/proj";
const PROJ_FIX: &str = "/w/proj-fix";

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn listing(id: CardId, folder: &str) -> SessionListing {
    SessionListing {
        id,
        title: "session".to_owned(),
        title_is_derived: false,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(NOW - 1_000)),
    }
}

fn main_checkout(folder: &str, root: &str) -> RepoResolution {
    RepoResolution {
        folder: PathBuf::from(folder),
        outcome: RepoOutcome::Repository {
            root: PathBuf::from(root),
            toplevel: PathBuf::from(root),
            worktree: None,
        },
    }
}

fn chamber(folder: &str, root: &str, worktree: &str, branch: &str) -> RepoResolution {
    RepoResolution {
        folder: PathBuf::from(folder),
        outcome: RepoOutcome::Repository {
            root: PathBuf::from(root),
            toplevel: PathBuf::from(folder),
            worktree: Some(WorktreeBadge::from_untrusted(worktree, branch)),
        },
    }
}

fn tracking_with_order(tracked: &[CardId], crypt: &CryptId, order: &[CardId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: tracked.iter().cloned().collect(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![crypt.clone()],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(crypt.clone(), order.to_vec())]),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

/// A snapshot naming every `card` in `programs`, with `repos` describing their folders'
/// git resolutions — the minimum a tick needs for Rule G to place them.
fn snapshot(cards: &[(CardId, &str)], repos: Vec<RepoResolution>) -> TickSnapshot {
    let sessions = cards
        .iter()
        .map(|(id, folder)| listing(id.clone(), folder))
        .collect();
    TickSnapshot {
        tick: TickId::new(1),
        now: Timestamp::new(NOW),
        panes: Vec::new(),
        panes_reach: PortReach::Read,
        processes: Vec::new(),
        processes_reach: PortReach::Read,
        tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
        ttyless_processes_reach: agentlemancer_core::tick_schedule::SampleReach::Fresh,
        programs: vec![HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions,
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }],
        repos,
        spawns: Vec::new(),
        home: None,
        lineage: LineageResolution::default(),
        screens: Vec::new(),
        attended: Vec::new(),
        delivery_watermark: None,
        focus: agentlemancer_core::ports::FocusReading::NoClients,
        plain_folders: std::collections::BTreeMap::new(),
        crypts: Vec::new(),
    }
}

/// A repository observation of `PROJ` whose fresh listing names `paths`.
fn listed(paths: &[&str]) -> agentlemancer_core::git_facts::CryptObservation {
    use agentlemancer_core::git_facts::{ChamberEntry, CryptObservation, GitAnswer, Listing};
    CryptObservation {
        root: CryptId::new(PathBuf::from(PROJ)),
        listing: Listing::Fresh {
            entries: paths
                .iter()
                .map(|path| ChamberEntry {
                    path: PathBuf::from(path),
                    head: None,
                    branch: None,
                    bare: false,
                    locked: false,
                    prunable: false,
                })
                .collect(),
            sampled: agentlemancer_core::tick_schedule::ElapsedMillis::new(1),
        },
        chambers: BTreeMap::new(),
        base: GitAnswer::NotAsked,
        branches: GitAnswer::NotAsked,
    }
}

fn crypt_of(reconciled: &agentlemancer_core::reconcile::Reconciled, root: &str) -> Vec<CardId> {
    reconciled
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == CryptId::new(PathBuf::from(root)))
        .map(|crypt| crypt.cards.clone())
        .unwrap_or_default()
}

// ---- A1: contiguity -----------------------------------------------------------------------------

#[test]
fn a1_a_new_chamber_appends_last_and_the_main_checkout_block_stays_contiguous() {
    // An old file's interleaved `card_order` (`main-1, wt-1, main-2, wt-2`) decides nothing: the
    // main checkout's row comes first and holds its own Cards, then the worktree's row
    // (ADR-0031 "The list").
    let main1 = card("main-1");
    let main2 = card("main-2");
    let wt1 = card("wt-1");
    let wt2 = card("wt-2");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let snapshot = snapshot(
        &[
            (main1.clone(), PROJ),
            (main2.clone(), PROJ),
            (wt1.clone(), PROJ_FIX),
            (wt2.clone(), PROJ_FIX),
        ],
        vec![
            main_checkout(PROJ, PROJ),
            chamber(PROJ_FIX, PROJ, "proj-fix", "fix"),
        ],
    );
    let tracking = tracking_with_order(
        &[main1.clone(), main2.clone(), wt1.clone(), wt2.clone()],
        &crypt,
        &[main1.clone(), wt1.clone(), main2.clone(), wt2.clone()],
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, PROJ),
        vec![main1, main2, wt1, wt2],
        "each Card sits under its own row, the main checkout's first — never interleaved by the \
         stored flat order"
    );
}

#[test]
fn a1_worktrees_with_no_creation_time_order_by_path() {
    let main1 = card("main-1");
    let a1 = card("a-1");
    let a2 = card("a-2");
    let b1 = card("b-1");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let snapshot = snapshot(
        &[
            (main1.clone(), PROJ),
            (a1.clone(), "/w/proj-a"),
            (a2.clone(), "/w/proj-a"),
            (b1.clone(), "/w/proj-b"),
        ],
        vec![
            main_checkout(PROJ, PROJ),
            chamber("/w/proj-a", PROJ, "proj-a", "a"),
            chamber("/w/proj-b", PROJ, "proj-b", "b"),
        ],
    );
    // The stored order interleaves the two worktrees; with no creation time observed, rows order
    // by path (ADR-0031: "a worktree with no creation time is last, ordered by path").
    let tracking = tracking_with_order(
        &[main1.clone(), a1.clone(), a2.clone(), b1.clone()],
        &crypt,
        &[main1.clone(), a1.clone(), b1.clone(), a2.clone()],
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, PROJ),
        vec![main1, a1, a2, b1],
        "`proj-a`'s row (both its Cards) before `proj-b`'s, by path, whatever was stored"
    );
}

// ---- A5 / R-death: appearance, disappearance, and Dead is not a trigger -------------------------

#[test]
fn a5_an_untracked_worktree_card_leaves_its_listed_row_standing_without_it() {
    // ADR-0031: a worktree row is observed, not derived from Cards. Untracking (Bury) removes the
    // Card from the row; the row itself stays while git lists it.
    let main1 = card("main-1");
    let wt1 = card("wt-1");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let mut snapshot = snapshot(
        &[(main1.clone(), PROJ), (wt1.clone(), PROJ_FIX)],
        vec![
            main_checkout(PROJ, PROJ),
            chamber(PROJ_FIX, PROJ, "proj-fix", "fix"),
        ],
    );
    snapshot.crypts = vec![listed(&[PROJ, PROJ_FIX])];
    // Only `main1` is tracked — `wt1` is catalogued this tick but never chosen, so it never
    // enters `tracked_after` and therefore never gets a Card at all.
    let tracking = tracking_with_order(
        std::slice::from_ref(&main1),
        &crypt,
        std::slice::from_ref(&main1),
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, PROJ),
        vec![main1],
        "the untracked worktree Card is not rendered at all"
    );
    let Some(row) = reconciled
        .derived
        .crypts
        .iter()
        .flat_map(|crypt| crypt.chambers.iter())
        .find(|row| row.id == ChamberId::new(PathBuf::from(PROJ_FIX)))
    else {
        panic!(
            "the listed worktree keeps its row: {:?}",
            reconciled.derived.crypts
        );
    };
    assert!(row.cards.is_empty(), "the row stands without the Card");
}

#[test]
fn r_death_a_dead_chamber_card_keeps_its_chamber() {
    // R-death (A5): Dead is a Card state, not a removal trigger. A Card this tick's Catalog
    // still names, tracked, but reporting no liveness evidence at all renders Dead — and stays
    // exactly where its chamber places it.
    let wt1 = card("wt-1");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let snapshot = snapshot(
        &[(wt1.clone(), PROJ_FIX)],
        vec![chamber(PROJ_FIX, PROJ, "proj-fix", "fix")],
    );
    let tracking = tracking_with_order(
        std::slice::from_ref(&wt1),
        &crypt,
        std::slice::from_ref(&wt1),
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(crypt_of(&reconciled, PROJ), vec![wt1.clone()]);
    let Some(rendered) = reconciled
        .derived
        .cards
        .iter()
        .find(|found| found.id == wt1)
    else {
        panic!(
            "the Dead Card must still render: {:?}",
            reconciled.derived.cards
        )
    };
    assert_eq!(
        rendered.state,
        CardState::Dead,
        "no liveness evidence at all is Dead"
    );
    assert!(
        rendered.worktree.is_some(),
        "Dead never strips the worktree badge, and therefore never strips the chamber it implies"
    );
}

// ---- A6: gone-folder fall-out when no listing names the worktree ---------------------------------

#[test]
fn a6_a_folder_gone_worktree_card_with_no_listed_row_gets_its_own_crypt() {
    // `RepoOutcome::FolderGone` (a deleted worktree) and no listing naming a prefix of its
    // folder: the Card falls back to its own folder, badge-less, in a Crypt of its own
    // (ADR-0031 "Where an agent's row goes"). With a listing it stays under the listed row
    // instead (`crypts_and_chambers.rs`).
    let gone = card("gone");
    let crypt = CryptId::new(PathBuf::from("/w/proj-gone"));

    let snapshot = snapshot(
        &[(gone.clone(), "/w/proj-gone")],
        vec![RepoResolution {
            folder: PathBuf::from("/w/proj-gone"),
            outcome: RepoOutcome::FolderGone,
        }],
    );
    let tracking = tracking_with_order(
        std::slice::from_ref(&gone),
        &crypt,
        std::slice::from_ref(&gone),
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, "/w/proj-gone"),
        vec![gone.clone()],
        "a gone-folder worktree Card gets its own Crypt, keyed by its own (gone) folder"
    );
    let Some(rendered) = reconciled
        .derived
        .cards
        .iter()
        .find(|found| found.id == gone)
    else {
        panic!("the Card must still render: {:?}", reconciled.derived.cards)
    };
    assert!(
        rendered.worktree.is_none(),
        "a gone folder is not a worktree any more — the badge, and with it the chamber, is gone"
    );
}

// ---- A7: the Finder is untouched ------------------------------------------------------------------

#[test]
fn a7_the_facet_registry_gained_no_chamber_key() {
    // Regression: worktree names are already findable via the folder haystack (A7), so this arc
    // adds no `chamber:` facet. One-line break to prove this can fail: add a sixth `FacetKey`
    // variant (e.g. `Chamber`) and bump `ALL`'s length to 6 — this assertion then fails on the
    // length, and a `FacetKey::ALL.iter().any(|k| k.key() == "chamber")` check would fail too.
    assert_eq!(
        FacetKey::ALL.len(),
        5,
        "the registry is still exactly five keys"
    );
    assert!(
        FacetKey::ALL.iter().all(|key| key.key() != "chamber"),
        "no key spelled `chamber` exists in the registry"
    );
}

// ---- A1: a new Card in an existing block, a genuinely new block, and a returning chamber (C3) ----

#[test]
fn a1_a_new_card_joins_its_worktrees_row_wherever_card_order_puts_it() {
    let main1 = card("main-1");
    let main2 = card("main-2");
    let wt1 = card("wt-1");
    let wt2 = card("wt-2");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let snapshot = snapshot(
        &[
            (main1.clone(), PROJ),
            (main2.clone(), PROJ),
            (wt1.clone(), PROJ_FIX),
            (wt2.clone(), PROJ_FIX),
        ],
        vec![
            main_checkout(PROJ, PROJ),
            chamber(PROJ_FIX, PROJ, "proj-fix", "fix"),
        ],
    );
    // The stored order interleaves the worktree between two main-checkout Cards and lacks `wt-2`
    // altogether. Neither matters: every Card sits under the row its folder resolves to.
    let tracking = tracking_with_order(
        &[main1.clone(), main2.clone(), wt1.clone(), wt2.clone()],
        &crypt,
        &[main1.clone(), wt1.clone(), main2.clone()],
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, PROJ),
        vec![main1, main2, wt1, wt2],
        "a new Card sits under its worktree's row beside its row-mate"
    );
}

#[test]
fn a1_a_new_worktree_takes_its_place_by_path_not_by_first_appearance() {
    let main1 = card("main-1");
    let main2 = card("main-2");
    let wt1 = card("wt-1");
    let wt3 = card("wt-3");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    let snapshot = snapshot(
        &[
            (main1.clone(), PROJ),
            (main2.clone(), PROJ),
            (wt1.clone(), PROJ_FIX),
            (wt3.clone(), "/w/proj-experimental"),
        ],
        vec![
            main_checkout(PROJ, PROJ),
            chamber(PROJ_FIX, PROJ, "proj-fix", "fix"),
            chamber("/w/proj-experimental", PROJ, "proj-experimental", "exp"),
        ],
    );
    // `wt-3`'s worktree was never seen before. With no creation times observed it orders by
    // path, so `proj-experimental` precedes `proj-fix`, whatever was seen first.
    let tracking = tracking_with_order(
        &[main1.clone(), main2.clone(), wt1.clone(), wt3.clone()],
        &crypt,
        &[main1.clone(), wt1.clone(), main2.clone()],
    );

    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&reconciled, PROJ),
        vec![main1, main2, wt3, wt1],
        "the main checkout first, then the worktrees by path"
    );
}

#[test]
fn a1_a_returning_worktree_renders_exactly_where_its_observations_put_it() {
    let main1 = card("main-1");
    let main2 = card("main-2");
    let wt1 = card("wt-1");
    let wt2 = card("wt-2");
    let crypt = CryptId::new(PathBuf::from(PROJ));
    let all_sessions = [
        (main1.clone(), PROJ),
        (main2.clone(), PROJ),
        (wt1.clone(), PROJ_FIX),
        (wt2.clone(), PROJ_FIX),
    ];
    let repos = vec![
        main_checkout(PROJ, PROJ),
        chamber(PROJ_FIX, PROJ, "proj-fix", "fix"),
    ];

    // Tick 1: the chamber's position (`main-1, wt-1, main-2, wt-2`) is already established in
    // the persisted order — as if from earlier activity — but `wt-1`/`wt-2` are not tracked this
    // tick (they are still catalogued: `all_sessions` names them, only `tracked` excludes them).
    let tick1_tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([main1.clone(), main2.clone()]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![crypt.clone()],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(
            crypt.clone(),
            vec![main1.clone(), wt1.clone(), main2.clone(), wt2.clone()],
        )]),
        lineage_expanded: BTreeSet::new(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let tick1 = reconcile(
        &snapshot(&all_sessions, repos.clone()),
        &FoldedEvents::new(),
        tick1_tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );
    assert_eq!(
        crypt_of(&tick1, PROJ),
        vec![main1.clone(), main2.clone()],
        "tick 1: the untracked worktree Cards render nothing"
    );

    // Tick 2: `wt-1`/`wt-2` return — tracked again, using tick 1's own output tracking as input,
    // exactly as the shell persists and reuses it.
    let mut tick2_tracked = tick1.tracking.tracked().clone();
    tick2_tracked.insert(wt1.clone());
    tick2_tracked.insert(wt2.clone());
    let tick2_tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: tick2_tracked,
        buried: tick1.tracking.buried().clone(),
        adopted: BTreeSet::new(),
        aliases: tick1.tracking.aliases().clone(),
        group_order: tick1.tracking.group_order().to_vec(),
        collapsed: tick1.tracking.collapsed().clone(),
        card_order: tick1.tracking.card_order().clone(),
        lineage_expanded: tick1.tracking.lineage_expanded().clone(),
        seen: std::collections::BTreeMap::new(),
        crypts_added: std::collections::BTreeSet::new(),
        crypts_hidden: std::collections::BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let tick2 = reconcile(
        &snapshot(&all_sessions, repos),
        &FoldedEvents::new(),
        tick2_tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    );

    assert_eq!(
        crypt_of(&tick2, PROJ),
        vec![main1, main2, wt1, wt2],
        "tick 2: the order is a function of this tick's observations alone"
    );
}
