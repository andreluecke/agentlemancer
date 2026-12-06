//! Acceptance tests for the worktree rows (`docs/adr/0031-projects-and-worktrees-observed-from-git.md`,
//! carried over from `docs/adr/0019-chambers.md`'s A3) and A4 (the badge leaves chambered Cards).
//!
//! A worktree row is **observed**, not derived from Cards: `rows()` draws one `Row::ChamberRow`
//! per entry of `Crypt::chambers`, then that worktree's Cards. The hand-built fixtures here give
//! every `Crypt` real `Chamber` rows; the real-reconciliation tests let `reconcile` fill them.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, ListingProvenance, ListingState, SessionId, SessionListing, StateReason, TickId,
    Timestamp, TrackingState, TrackingStateParts, WorktreeBadge,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::{
    ChamberEntry, ChamberFacts, ChamberObservation, CryptObservation, FolderPresence, GitAnswer,
    Inapplicable, Listing,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{HarnessObservation, HarnessReach};
use agentlemancer_core::reconcile::{
    Derived, PortReach, Reconciled, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach,
    reconcile,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::MIN_WIDTH;
use agentlemancer_ui::view::Row;
use agentlemancer_ui::{
    CatalogView, CockpitFacts, Notices, Selection, StateSince, UiState, UiView, chamber_label,
    chamber_of_card, draw, find_chamber, rows,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Cell;

const TICK: u64 = 7;
const PROJ: &str = "/w/proj";
const PROJ_FIX: &str = "/w/proj-fix";
const SAMPLED: ElapsedMillis = ElapsedMillis::new(40);

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn card(id: CardId, title: &str, folder: &str) -> Card {
    Card {
        id,
        state: CardState::Idle,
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

fn worktree(worktree: &str, branch: &str) -> WorktreeBadge {
    WorktreeBadge::from_untrusted(worktree, branch)
}

/// One worktree row of a repository at `path`, titled by the folder's own name, holding `cards`
/// in that order — every git fact not looked at yet.
fn chamber(path: &str, main: bool, cards: &[&CardId]) -> Chamber {
    let id = PathBuf::from(path);
    let title = id
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    Chamber {
        id: ChamberId::new(id),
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
        cards: cards.iter().map(|id| (*id).clone()).collect(),
        places: Vec::new(),
    }
}

/// A plain folder project's one row: no git facts at all.
fn plain_folder_row(path: &str, cards: &[&CardId]) -> Chamber {
    let plain = Inapplicable::PlainFolder;
    Chamber {
        created: GitAnswer::NotApplicable(plain),
        head: GitAnswer::NotApplicable(plain),
        locked: GitAnswer::NotApplicable(plain),
        prunable: GitAnswer::NotApplicable(plain),
        listing: ListingProvenance::PlainFolder,
        location: GitAnswer::NotApplicable(plain),
        upstream: GitAnswer::NotApplicable(plain),
        facts: ChamberFacts::inapplicable(plain),
        ..chamber(path, false, cards)
    }
}

/// A Crypt of `kind` whose `cards` are its rows' Cards, row by row (`Crypt`'s own invariant).
fn crypt(folder: &str, title: &str, kind: CryptKind, chambers: Vec<Chamber>) -> Crypt {
    Crypt {
        id: CryptId::new(PathBuf::from(folder)),
        title: title.to_owned(),
        cards: chambers
            .iter()
            .flat_map(|row| row.cards.iter().cloned())
            .collect(),
        kind,
        hidden: false,
        chambers,
    }
}

fn repository(folder: &str, title: &str, chambers: Vec<Chamber>) -> Crypt {
    crypt(
        folder,
        title,
        CryptKind::Repository {
            base: GitAnswer::NotAsked,
            listing: ListingState::NotAsked,
        },
        chambers,
    )
}

struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
}

impl Scene {
    fn new(crypts: Vec<Crypt>, cards: Vec<Card>) -> Self {
        let group_order = crypts.iter().map(|crypt| crypt.id.clone()).collect();
        Self {
            derived: Derived {
                tick: TickId::new(TICK),
                crypts,
                cards,
                hidden_crypts: Vec::new(),
            },
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::new(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order,
                collapsed: BTreeSet::new(),
                card_order: BTreeMap::new(),
                lineage_expanded: BTreeSet::new(),
                seen: BTreeMap::new(),
                crypts_added: BTreeSet::new(),
                crypts_hidden: BTreeSet::new(),
                folded_chambers: std::collections::BTreeSet::new(),
            }),
            catalog: CatalogView::unloaded(),
            notices: Notices::none(),
            since: StateSince::default(),
        }
    }

    fn expand_lineage(mut self, card: &CardId) -> Self {
        let mut parts = tracking_parts(&self.tracking);
        parts.lineage_expanded.insert(card.clone());
        self.tracking = TrackingState::from_parts(parts);
        self
    }

    fn collapsed(mut self, group_folder: &str) -> Self {
        let mut parts = tracking_parts(&self.tracking);
        parts
            .collapsed
            .insert(CryptId::new(PathBuf::from(group_folder)));
        self.tracking = TrackingState::from_parts(parts);
        self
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

    fn rows(&self) -> Vec<Row> {
        rows(&self.view(), agentlemancer_ui::ListChoices::default())
    }
}

// A tiny helper so `expand_lineage` can round-trip through `TrackingStateParts` without this
// file needing every accessor `TrackingState` has.
fn tracking_parts(tracking: &TrackingState) -> TrackingStateParts {
    TrackingStateParts {
        tracked: tracking.tracked().clone(),
        buried: tracking.buried().clone(),
        adopted: BTreeSet::new(),
        aliases: tracking.aliases().clone(),
        group_order: tracking.group_order().to_vec(),
        collapsed: tracking.collapsed().clone(),
        card_order: tracking.card_order().clone(),
        lineage_expanded: tracking.lineage_expanded().clone(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    }
}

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

/// The first drawn line containing `needle`.
fn line_with<'a>(lines: &'a [String], needle: &str) -> &'a str {
    match lines.iter().find(|line| line.contains(needle)) {
        Some(line) => line,
        None => panic!("no drawn line contains {needle:?}: {lines:?}"),
    }
}

/// How many cells a drawn line is indented by.
fn leading_spaces(line: &str) -> usize {
    line.chars().take_while(|ch| *ch == ' ').count()
}

/// The index of the tree `Row::Card` for `id` (never a section's `AttentionCard`).
fn card_row(all_rows: &[Row], id: &CardId) -> Option<usize> {
    all_rows
        .iter()
        .position(|row| matches!(row, Row::Card { card } if card == id))
}

/// The index of the worktree row for `path`.
fn chamber_row(all_rows: &[Row], path: &str) -> Option<usize> {
    let wanted = ChamberId::new(PathBuf::from(path));
    all_rows
        .iter()
        .position(|row| matches!(row, Row::ChamberRow { chamber, .. } if *chamber == wanted))
}

/// Asserts `id`'s tree Card row comes immediately after the worktree row for `path`.
fn assert_card_directly_under(all_rows: &[Row], id: &CardId, path: &str) {
    let Some(row) = chamber_row(all_rows, path) else {
        panic!("the worktree row for {path} must be drawn: {all_rows:?}")
    };
    assert_eq!(
        card_row(all_rows, id),
        Some(row + 1),
        "{id:?} must sit directly under its worktree row {path}: {all_rows:?}"
    );
}

// ---- F8-3: real reconciliation, not a hand-built `Derived` -----------------------------------------
//
// The tests below the real-reconciliation block build every `Derived` by hand: legitimate for
// pinning `rows()`'s own contract, but it never proves the *pipeline* — `agentlemancer_core::reconcile::
// reconcile`'s own Rule G/Rule T — actually produces the `Derived` these tests assume. The tests
// here drive `reconcile` for real, exactly as the shell does each tick, and only then hand its
// output to `rows()`.

const NOW: i64 = 1_700_000_000_000;

fn listing(id: CardId, folder: &str) -> SessionListing {
    SessionListing {
        id,
        title: "session".to_owned(),
        title_is_derived: false,
        folder: PathBuf::from(folder),
        last_active: Some(Timestamp::new(NOW - 1_000)),
    }
}

/// A snapshot naming every `card` in `programs`, with `repos` describing their folders' git
/// resolutions — the minimum a tick needs for Rule G to place them. Mirrors
/// `crates/agentlemancer-core/tests/chamber.rs`'s own `snapshot` helper; duplicated rather than shared
/// because that helper is private to its own integration-test crate.
fn snapshot(cards: &[(CardId, &str)], repos: Vec<RepoResolution>) -> TickSnapshot {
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
            sessions: cards
                .iter()
                .map(|(id, folder)| listing(id.clone(), folder))
                .collect(),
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

fn chamber_repo(folder: &str, root: &str, worktree: &str, branch: &str) -> RepoResolution {
    RepoResolution {
        folder: PathBuf::from(folder),
        outcome: RepoOutcome::Repository {
            root: PathBuf::from(root),
            toplevel: PathBuf::from(folder),
            worktree: Some(WorktreeBadge::from_untrusted(worktree, branch)),
        },
    }
}

/// The gather's observation of `PROJ`: a fresh `git worktree list` naming `PROJ` and `PROJ_FIX`,
/// with `PROJ_FIX`'s folder observed as `fix_folder`.
fn proj_listed(fix_folder: GitAnswer<FolderPresence>) -> CryptObservation {
    let entry = |at: &str| ChamberEntry {
        path: PathBuf::from(at),
        head: None,
        branch: None,
        bare: false,
        locked: false,
        prunable: false,
    };
    CryptObservation {
        root: CryptId::new(PathBuf::from(PROJ)),
        listing: Listing::Fresh {
            entries: vec![entry(PROJ), entry(PROJ_FIX)],
            sampled: SAMPLED,
        },
        chambers: BTreeMap::from([(
            ChamberId::new(PathBuf::from(PROJ_FIX)),
            ChamberObservation {
                hidden_by_glob: false,
                folder: fix_folder,
                created: GitAnswer::NotAsked,
                facts: ChamberFacts::not_asked(),
            },
        )]),
        base: GitAnswer::NotAsked,
        branches: GitAnswer::NotAsked,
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
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    })
}

fn view_of<'a>(
    reconciled: &'a Reconciled,
    catalog: &'a CatalogView,
    notices: &'a Notices,
    since: &'a StateSince,
) -> UiView<'a> {
    UiView {
        derived: &reconciled.derived,
        tracking: &reconciled.tracking,
        catalog,
        notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since,
        now: None,
        cockpit: &CockpitFacts::EMPTY,
    }
}

fn reconciled(snapshot: &TickSnapshot, tracking: TrackingState) -> Reconciled {
    reconcile(
        snapshot,
        &FoldedEvents::new(),
        tracking,
        &agentlemancer_core::rules::RuleSet::new(Vec::new()),
    )
}

#[test]
fn f8_3_burying_a_chamber_card_through_real_reconciliation_keeps_its_listed_row_without_the_card() {
    let wt1 = claude("wt-1");
    let crypt = CryptId::new(PathBuf::from(PROJ));

    // Before: `wt-1` is tracked, so Rule G places it under its listed worktree's row.
    let mut snapshot = snapshot(
        &[(wt1.clone(), PROJ_FIX)],
        vec![chamber_repo(PROJ_FIX, PROJ, "proj-fix", "fix")],
    );
    snapshot.crypts = vec![proj_listed(GitAnswer::NotAsked)];
    let tracked = tracking_with_order(
        std::slice::from_ref(&wt1),
        &crypt,
        std::slice::from_ref(&wt1),
    );
    let before = reconciled(&snapshot, tracked);
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let since = StateSince::default();
    let before_rows = rows(
        &view_of(&before, &catalog, &notices, &since),
        agentlemancer_ui::ListChoices::default(),
    );
    assert_card_directly_under(&before_rows, &wt1, PROJ_FIX);

    // After: `wt-1` is Buried (not just left untracked) — the same snapshot, but `tracking` now
    // records the Bury the user made. Rule T (core) drops the Card on the strength of that alone;
    // the worktree row is observed from git's listing, so it stays, empty.
    let buried_parts = TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::from([wt1.clone()]),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![crypt.clone()],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(crypt.clone(), vec![wt1.clone()])]),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    };
    let after = reconciled(&snapshot, TrackingState::from_parts(buried_parts));
    let after_rows = rows(
        &view_of(&after, &catalog, &notices, &since),
        agentlemancer_ui::ListChoices::default(),
    );
    assert!(
        chamber_row(&after_rows, PROJ_FIX).is_some(),
        "after Bury: git still lists the worktree, so its row stays — {after_rows:?}"
    );
    assert!(
        !after_rows.iter().any(|row| row.card() == Some(&wt1)),
        "after Bury: the Buried Card is drawn nowhere — {after_rows:?}"
    );
    let Some((_, row)) = find_chamber(&after.derived, &ChamberId::new(PathBuf::from(PROJ_FIX)))
    else {
        panic!(
            "Derived still lists the worktree: {:?}",
            after.derived.crypts
        )
    };
    assert!(
        row.cards.is_empty(),
        "the row stands without the Card: {row:?}"
    );
}

#[test]
fn f8_3_a_worktree_folder_going_missing_through_real_reconciliation_stays_listed_and_marked_gone() {
    let gone = claude("gone");
    let crypt = CryptId::new(PathBuf::from(PROJ));
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let since = StateSince::default();

    // Before: chambered in `proj`, the folder there.
    let mut before_snapshot = snapshot(
        &[(gone.clone(), PROJ_FIX)],
        vec![chamber_repo(PROJ_FIX, PROJ, "proj-fix", "fix")],
    );
    before_snapshot.crypts = vec![proj_listed(GitAnswer::known(
        FolderPresence::Present,
        SAMPLED,
    ))];
    let tracking = || {
        tracking_with_order(
            std::slice::from_ref(&gone),
            &crypt,
            std::slice::from_ref(&gone),
        )
    };
    let before = reconciled(&before_snapshot, tracking());
    let before_rows = rows(
        &view_of(&before, &catalog, &notices, &since),
        agentlemancer_ui::ListChoices::default(),
    );
    assert_card_directly_under(&before_rows, &gone, PROJ_FIX);

    // After: the folder's own `RepoResolution` reports `FolderGone`, but git's listing still
    // names the worktree: the Card stays under the listed row, and that row is marked gone.
    let mut after_snapshot = snapshot(
        &[(gone.clone(), PROJ_FIX)],
        vec![RepoResolution {
            folder: PathBuf::from(PROJ_FIX),
            outcome: RepoOutcome::FolderGone,
        }],
    );
    after_snapshot.crypts = vec![proj_listed(GitAnswer::known(FolderPresence::Gone, SAMPLED))];
    let after = reconciled(&after_snapshot, tracking());
    let after_rows = rows(
        &view_of(&after, &catalog, &notices, &since),
        agentlemancer_ui::ListChoices::default(),
    );
    assert_card_directly_under(&after_rows, &gone, PROJ_FIX);
    let Some((owner, row)) = find_chamber(&after.derived, &ChamberId::new(PathBuf::from(PROJ_FIX)))
    else {
        panic!(
            "the listed worktree keeps its row: {:?}",
            after.derived.crypts
        )
    };
    assert_eq!(owner.id, crypt, "still under its listed repository");
    assert_eq!(
        row.folder,
        GitAnswer::known(FolderPresence::Gone, SAMPLED),
        "the row says its folder is gone"
    );
    // REWRITTEN (Arc 17, `ADR-0035`): the where-badge is gone; the drawn worktree row
    // keeps `gone` beside its name, reserved before the name.
    let view = view_of(&after, &catalog, &notices, &since);
    let lines = rendered(40, 12, &view, &UiState::new());
    let drawn = line_with(&lines, &row.short);
    assert!(
        drawn.split_whitespace().any(|token| token == "gone"),
        "the worktree row says `gone`: {drawn:?}"
    );
}

#[test]
fn f8_3_a_gone_worktree_folder_no_listing_names_falls_back_to_its_own_folder_project() {
    let gone = claude("gone");
    let gone_crypt = CryptId::new(PathBuf::from(PROJ_FIX));
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let since = StateSince::default();

    // No listing names a prefix of the folder (A6, unchanged): the Card falls back to its own
    // folder, badge-less, in a project of its own with its own folder's row.
    let snapshot = snapshot(
        &[(gone.clone(), PROJ_FIX)],
        vec![RepoResolution {
            folder: PathBuf::from(PROJ_FIX),
            outcome: RepoOutcome::FolderGone,
        }],
    );
    let after = reconciled(
        &snapshot,
        tracking_with_order(
            std::slice::from_ref(&gone),
            &gone_crypt,
            std::slice::from_ref(&gone),
        ),
    );
    let after_rows = rows(
        &view_of(&after, &catalog, &notices, &since),
        agentlemancer_ui::ListChoices::default(),
    );
    assert_card_directly_under(&after_rows, &gone, PROJ_FIX);
    let Some((owner, row)) = chamber_of_card(&after.derived, &gone) else {
        panic!("the Card sits under a row: {:?}", after.derived.crypts)
    };
    assert_eq!(
        owner.id, gone_crypt,
        "a project of its own, keyed by its folder"
    );
    assert_eq!(row.id, ChamberId::new(PathBuf::from(PROJ_FIX)));
    assert!(
        !after
            .derived
            .crypts
            .iter()
            .any(|crypt| crypt.id == CryptId::new(PathBuf::from(PROJ))),
        "nothing places it under `proj` any more: {:?}",
        after.derived.crypts
    );
    let Some(rendered_card) = after.derived.cards.iter().find(|found| found.id == gone) else {
        panic!("the Card must still render: {:?}", after.derived.cards)
    };
    assert!(
        rendered_card.worktree.is_none(),
        "a gone folder no listing names is not a worktree any more"
    );
}

// ---- A3: every worktree, always (P1) --------------------------------------------------------------

#[test]
fn a3_a_single_card_worktree_still_draws_its_own_row() {
    let wt1 = claude("wt-1");
    let mut card1 = card(wt1.clone(), "docs pass", PROJ_FIX);
    card1.worktree = Some(worktree("proj-fix", "fix"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&wt1])],
        )],
        vec![card1],
    );

    let rows = scene.rows();

    assert_card_directly_under(&rows, &wt1, PROJ_FIX);
}

#[test]
fn a3_the_worktree_row_names_its_observed_folder_never_a_branch_from_its_cards_badges() {
    // Separate per-folder probes can race (module doc, G3): one Card observes `fix`, another
    // observes `main` for the very same worktree this same tick. The row names the worktree from
    // its own observation, so neither racing badge can leak into it.
    let a = claude("wt-a");
    let b = claude("wt-b");
    let mut card_a = card(a.clone(), "a", PROJ_FIX);
    card_a.worktree = Some(worktree("proj-fix", "fix"));
    let mut card_b = card(b.clone(), "b", PROJ_FIX);
    card_b.worktree = Some(worktree("proj-fix", "main"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&a, &b])],
        )],
        vec![card_a, card_b],
    );

    let Some((crypt, row)) = find_chamber(&scene.derived, &ChamberId::new(PathBuf::from(PROJ_FIX)))
    else {
        panic!("the worktree must be listed: {:?}", scene.derived.crypts)
    };
    assert_eq!(chamber_label(crypt, row), "proj-fix");

    let lines = rendered(40, 10, &scene.view(), &UiState::new());
    let drawn = line_with(&lines, "proj-fix");
    assert!(
        !drawn.contains("main") && !drawn.contains("fix/") && !drawn.contains("· fix"),
        "the row never shows an arbitrarily chosen branch: {drawn:?}"
    );
}

// ---- A3: indent (P2) --------------------------------------------------------------------------------

#[test]
fn a3_a_card_indents_under_its_worktree_row_at_the_design_width_and_at_min_width() {
    let mut wt1 = card(claude("wt-1"), "docs pass", PROJ_FIX);
    wt1.worktree = Some(worktree("proj-fix", "fix"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&wt1.id])],
        )],
        vec![wt1.clone()],
    );
    let mut ui = UiState::new();
    ui.select(Selection::Card(wt1.id));

    for width in [40, MIN_WIDTH] {
        let lines = rendered(width, 8, &scene.view(), &ui);
        let worktree_line = line_with(&lines, "proj-fix");
        let title_line = line_with(&lines, "docs pass");
        // A tree Card is indented past its worktree row's own glyph — five cells
        // since Arc 18 R4 (the Lineage arrow's column sits inside the indent).
        // EDITED (Arc 18 slice 4, R4): the indent is five cells, was four.
        assert_eq!(
            leading_spaces(title_line),
            5,
            "width {width}: the title line indents five cells — {title_line:?}"
        );
        assert!(
            leading_spaces(worktree_line) < leading_spaces(title_line),
            "width {width}: the worktree row's glyph sits left of its Card — {worktree_line:?} \
             over {title_line:?}"
        );
    }
}

// ---- A4: the badge leaves chambered Cards, the domain data stays -----------------------------------

#[test]
fn a4_the_worktree_badge_never_appears_on_the_card_but_the_domain_field_survives() {
    let mut wt1 = card(claude("wt-1"), "docs pass", PROJ_FIX);
    wt1.worktree = Some(worktree("proj-fix", "fix"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&wt1.id])],
        )],
        vec![wt1.clone()],
    );
    let ui = UiState::new();

    let lines = rendered(60, 5, &scene.view(), &ui);
    assert!(
        !lines.iter().any(|line| line.contains("proj-fix/fix")),
        "the `worktree/branch` badge must never reach the sidebar's own drawing: {lines:?}"
    );
    let Some(rendered_card) = scene.derived.cards.iter().find(|found| found.id == wt1.id) else {
        panic!("the Card must exist: {:?}", scene.derived.cards)
    };
    assert!(
        rendered_card.worktree.is_some(),
        "A4: `Card::worktree` stays set — only the sidebar's own drawing stops using it"
    );
}

// ---- A3: FoldedCard exclusion ------------------------------------------------------------------------

#[test]
fn a3_a_folded_ancestor_draws_no_worktree_row_of_its_own_and_follows_its_heads() {
    // The head (`wt-head`) and its folded ancestor (`wt-dead`, Dead, Superseded) are both listed
    // under the same worktree — per `CardLineage::folded`'s own contract the ancestor is in the
    // SAME Crypt, a Card this tick names too, just hidden behind the fold. The ancestor draws no
    // row of its own: it appears only behind its head, under the head's worktree row.
    let dead = claude("wt-dead");
    let head = claude("wt-head");
    let mut dead_card = card(dead.clone(), "old work", PROJ_FIX);
    dead_card.state = CardState::Dead;
    dead_card.worktree = Some(worktree("proj-fix", "fix"));
    let mut head_card = card(head.clone(), "new work", PROJ_FIX);
    head_card.worktree = Some(worktree("proj-fix", "fix"));
    head_card.lineage = CardLineage {
        superseded: false,
        folded: vec![dead.clone()],
    };

    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&head, &dead])],
        )],
        vec![head_card, dead_card],
    )
    .expand_lineage(&head);
    let all_rows = scene.rows();

    let worktree_rows = all_rows
        .iter()
        .filter(|row| matches!(row, Row::ChamberRow { .. }))
        .count();
    assert_eq!(
        worktree_rows, 1,
        "exactly one worktree row — the folded ancestor draws no row of its own: {all_rows:?}"
    );
    assert_card_directly_under(&all_rows, &head, PROJ_FIX);
    assert!(
        card_row(&all_rows, &dead).is_none(),
        "the ancestor never takes a tree Card row of its own: {all_rows:?}"
    );
    let Some(head_index) = card_row(&all_rows, &head) else {
        panic!("the head must be drawn: {all_rows:?}")
    };
    assert!(
        matches!(
            all_rows.get(head_index + 1),
            Some(Row::FoldedCard { card, head: h }) if *card == dead && *h == head
        ),
        "the fold is open, so the ancestor follows its head as a `Row::FoldedCard`: {all_rows:?}"
    );
}

// ---- A3: a collapsed Crypt draws only its own header (C3) -----------------------------------------

#[test]
fn a3_a_collapsed_crypt_with_a_chamber_draws_only_its_own_header() {
    let mut wt1 = card(claude("wt-1"), "docs pass", PROJ_FIX);
    wt1.worktree = Some(worktree("proj-fix", "fix"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&wt1.id])],
        )],
        vec![wt1],
    )
    .collapsed(PROJ);

    let all_rows = scene.rows();

    assert_eq!(
        all_rows.len(),
        1,
        "a collapsed Crypt draws only its own header — no chamber header, no Card row: \
         {all_rows:?}"
    );
    assert!(matches!(
        all_rows[0],
        Row::CryptHeader {
            collapsed: true,
            ..
        }
    ));
}

// ---- A3: appearance/disappearance transitions, before and after (C3) ------------------------------

#[test]
fn a3_burying_the_last_worktree_card_keeps_its_row_without_the_card() {
    let main1 = claude("main-1");
    let wt1 = claude("wt-1");
    let mut wt1_card = card(wt1.clone(), "docs pass", PROJ_FIX);
    wt1_card.worktree = Some(worktree("proj-fix", "fix"));
    let main1_card = card(main1.clone(), "at home", PROJ);

    // Before: the worktree Card is tracked, so its row lists it.
    let before = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![
                chamber(PROJ, true, &[&main1]),
                chamber(PROJ_FIX, false, &[&wt1]),
            ],
        )],
        vec![main1_card.clone(), wt1_card],
    );
    let before_rows = before.rows();
    assert_card_directly_under(&before_rows, &wt1, PROJ_FIX);

    // After: `wt-1` buried — `Derived` no longer names the Card, but still lists the worktree
    // (git still lists it), so its row stays, with nothing under it.
    let after = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![
                chamber(PROJ, true, &[&main1]),
                chamber(PROJ_FIX, false, &[]),
            ],
        )],
        vec![main1_card],
    );
    let after_rows = after.rows();
    let Some(row) = chamber_row(&after_rows, PROJ_FIX) else {
        panic!("after Bury: the worktree row stays — {after_rows:?}")
    };
    assert!(
        !after_rows.iter().any(|drawn| drawn.card() == Some(&wt1)),
        "after Bury: the Buried Card is drawn nowhere — {after_rows:?}"
    );
    assert!(
        after_rows
            .get(row + 1)
            .is_none_or(|next| next.card().is_none()),
        "after Bury: nothing is drawn under the emptied worktree row — {after_rows:?}"
    );
    assert_card_directly_under(&after_rows, &main1, PROJ);
}

#[test]
fn a3_a_gone_worktree_folder_still_listed_draws_its_row_marked_gone_else_its_own_folder_project() {
    // Listed: the row stays under its repository, its Card under it, and the drawn worktree row
    // says `gone` at both supported widths (beside its name since `ADR-0035`'s cells).
    let wt1 = claude("wt-1");
    let mut listed_card = card(wt1.clone(), "docs pass", PROJ_FIX);
    listed_card.worktree = Some(worktree("proj-fix", "fix"));
    let mut gone_row = chamber(PROJ_FIX, false, &[&wt1]);
    gone_row.folder = GitAnswer::known(FolderPresence::Gone, SAMPLED);
    let listed = Scene::new(
        vec![repository(PROJ, "proj", vec![gone_row])],
        vec![listed_card],
    );
    let listed_rows = listed.rows();
    assert_card_directly_under(&listed_rows, &wt1, PROJ_FIX);
    for width in [40, MIN_WIDTH] {
        let lines = rendered(width, 8, &listed.view(), &UiState::new());
        let drawn = line_with(&lines, "proj-fix");
        assert!(
            drawn.split_whitespace().any(|token| token == "gone"),
            "width {width}: the worktree row is marked gone — {drawn:?}"
        );
    }

    // Unlisted (A6, unchanged): a `FolderGone` outcome no listing names carries no badge at all —
    // Rule G files the Card under its own folder's project, worktree `None`, under that
    // project's one row.
    let mut fallen = card(wt1.clone(), "docs pass", PROJ_FIX);
    fallen.worktree = None;
    let unlisted = Scene::new(
        vec![crypt(
            PROJ_FIX,
            "proj-fix",
            CryptKind::Folder,
            vec![plain_folder_row(PROJ_FIX, &[&wt1])],
        )],
        vec![fallen],
    );
    let unlisted_rows = unlisted.rows();
    assert_card_directly_under(&unlisted_rows, &wt1, PROJ_FIX);
    let Some(row) = chamber_row(&unlisted_rows, PROJ_FIX) else {
        panic!("its own folder's row must be drawn: {unlisted_rows:?}")
    };
    assert!(
        matches!(
            &unlisted_rows[row],
            Row::ChamberRow { group, .. } if *group == CryptId::new(PathBuf::from(PROJ_FIX))
        ),
        "the row belongs to the Card's own folder project: {unlisted_rows:?}"
    );
}

// ---- C1: two worktrees sharing a basename are two rows, never one --------------------------------

#[test]
fn two_worktrees_sharing_a_basename_draw_as_two_separate_rows() {
    // Two *different* worktrees, both named `fix` (under different parents, therefore different
    // paths): identity is the path, never the display basename (R-identity/G7) — one row per
    // worktree, never a merge — and the drawn labels carry the parent that tells them apart.
    const TEAM_A_FIX: &str = "/w/team-a/fix";
    const TEAM_B_FIX: &str = "/w/team-b/fix";
    let a1 = claude("a-1");
    let b1 = claude("b-1");
    let mut a1_card = card(a1.clone(), "a work", TEAM_A_FIX);
    a1_card.worktree = Some(worktree("fix", "main"));
    let mut b1_card = card(b1.clone(), "b work", TEAM_B_FIX);
    b1_card.worktree = Some(worktree("fix", "main"));

    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![
                chamber(TEAM_A_FIX, false, &[&a1]),
                chamber(TEAM_B_FIX, false, &[&b1]),
            ],
        )],
        vec![a1_card, b1_card],
    );
    let all_rows = scene.rows();

    let worktree_rows: Vec<&ChamberId> = all_rows
        .iter()
        .filter_map(|row| match row {
            Row::ChamberRow { chamber, .. } => Some(chamber),
            Row::SectionHeader { .. }
            | Row::AttentionCard { .. }
            | Row::Divider
            | Row::CryptHeader { .. }
            | Row::Card { .. }
            | Row::FoldedCard { .. } => None,
        })
        .collect();
    assert_eq!(
        worktree_rows.len(),
        2,
        "one row per true worktree, even though both draw identical labels: {all_rows:?}"
    );
    assert_ne!(
        worktree_rows[0], worktree_rows[1],
        "two identities, never one"
    );
    let labels: Vec<String> = worktree_rows
        .iter()
        .filter_map(|id| find_chamber(&scene.derived, id))
        .map(|(crypt, row)| chamber_label(crypt, row))
        .collect();
    assert_eq!(
        labels,
        vec!["team-a/fix".to_owned(), "team-b/fix".to_owned()]
    );
    // Each Card immediately under its own row — if the two worktrees had merged into one block,
    // b-1 would be immediately preceded by a-1's own `Row::Card`, not by a second worktree row.
    assert_card_directly_under(&all_rows, &a1, TEAM_A_FIX);
    assert_card_directly_under(&all_rows, &b1, TEAM_B_FIX);
}

/// A label grows only as far as it must: the shortest tail of its path no same-named sibling
/// ends with — one parent where one tells them apart, two where the parents clash too — while a
/// name nobody shares, and the main checkout, keep their short labels. The shape topocraft's run
/// worktrees take: dozens of `workspace` folders under per-run parents.
#[test]
fn same_named_worktrees_grow_the_shortest_distinguishing_tail_and_draw_it() {
    const RUN_1: &str = "/runs/agm/0dab0062/workspace";
    const RUN_2: &str = "/runs/agm/5c4d9309/workspace";
    const OTHER_RUN_1: &str = "/runs/topo/0dab0062/workspace";
    const SOLO: &str = "/w/proj-solo";
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![
                chamber(PROJ, true, &[]),
                chamber(RUN_1, false, &[]),
                chamber(RUN_2, false, &[]),
                chamber(OTHER_RUN_1, false, &[]),
                chamber(SOLO, false, &[]),
            ],
        )],
        Vec::new(),
    );
    let label = |path: &str| {
        let Some((crypt, row)) = find_chamber(&scene.derived, &ChamberId::new(PathBuf::from(path)))
        else {
            panic!("{path} must be listed: {:?}", scene.derived.crypts)
        };
        chamber_label(crypt, row)
    };

    assert_eq!(label(PROJ), "main");
    assert_eq!(label(SOLO), "proj-solo");
    assert_eq!(label(RUN_2), "5c4d9309/workspace");
    assert_eq!(label(RUN_1), "agm/0dab0062/workspace");
    assert_eq!(label(OTHER_RUN_1), "topo/0dab0062/workspace");

    let lines = rendered(60, 20, &scene.view(), &UiState::new());
    for drawn in ["5c4d9309/workspace", "agm/0dab0062/workspace"] {
        let _ = line_with(&lines, drawn);
    }
}

// ---- shake composes with the indent (A2/A3) --------------------------------------------------------

#[test]
fn a2_a_shaking_tree_card_still_indents_its_baseline() {
    let mut wt1 = card(claude("wt-1"), "docs pass", PROJ_FIX);
    wt1.worktree = Some(worktree("proj-fix", "fix"));
    let scene = Scene::new(
        vec![repository(
            PROJ,
            "proj",
            vec![chamber(PROJ_FIX, false, &[&wt1.id])],
        )],
        vec![wt1.clone()],
    );
    let mut ui = UiState::new();
    ui.select(Selection::Card(wt1.id.clone()));
    let still = rendered(40, 8, &scene.view(), &ui);
    ui.start_shake(wt1.id);
    let shaken = rendered(40, 8, &scene.view(), &ui);

    let still_title = line_with(&still, "docs pass");
    let shaken_title = line_with(&shaken, "docs pass");
    // EDITED (Arc 18 slice 4, R4): the agent row's indent is five cells, was four.
    assert_eq!(
        leading_spaces(still_title),
        5,
        "the baseline is the tree Card's five-cell indent: {still_title:?}"
    );
    assert_eq!(
        leading_spaces(shaken_title),
        6,
        "the indent plus the shake's own one-cell nudge on frame 0: {shaken_title:?}"
    );
}
