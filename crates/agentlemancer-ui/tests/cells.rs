//! A worktree's three cells, development · review · merge (`ADR-0035`, Arc 17, R2, R3, R4, R10,
//! Q4, Y14): every case of the cells' rules through [`worktree_cells`], the same facts in
//! words through [`cells_words`], and the drawn worktree row — the cells packed in S and spaced
//! in M, `✎` and its Unknown `?`, `↑a ↓b` and `+x −y` in M only, and the agent-glyph column at
//! its count boundaries — in all three glyph tiers at every cut the operator uses.
//!
//! Each drawing test draws real frames through [`draw`] into a `TestBackend` and reads the cells
//! and their colours back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    HarnessKind, InertText, ListingProvenance, ListingState, Location, PaneId, SessionId,
    StateReason, TickId, Timestamp, TrackingState, TrackingStateParts, TreeKind, VerifiedPane,
};
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchName, ChamberFacts, FolderPresence, GitAnswer, GitFailure,
    Inapplicable, Oid, PushedRemote, RefName, RemoteName, Upstream,
};
use agentlemancer_core::github::{
    AnswerKey, BranchEpochs, CheckCounts, Checks, GhUnknown, GithubFacts, MergeProgress, PrAnswer,
    PrFacts, PrNumber, PrState, PullRequest, ReviewState, RollupState,
};
use agentlemancer_core::preview::{PanePreview, PreviewReading};
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::render::LIST_CAP;
use agentlemancer_ui::{
    AGENT_COLUMN, Badge, CatalogView, Cell, CockpitFacts, Design, Fill, GlyphTier, Glyphs, Health,
    KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Mark, Notices, PerState, RoleName, Selection,
    StateSince, Structure, UiState, UiView, agent_glyph_spans, cell_spans, cells_words, draw,
    find_chamber, handle_key, worktree_cells,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::style::Color;

const PROJ: &str = "/w/proj";
const TIP: &str = "1111111111111111111111111111111111111111";

/// The operator's widths and every cut between the layouts: nine of them (Arc 18; s1-anchor
/// review F-4 — was [40, 79, 80, 92, 119, 120, 187]). With L
/// gone, 104 to 187 draw M's list at its cap, the pane beside it from 105.
const WIDTHS: [u16; 9] = [40, 79, 80, 92, 104, 105, 124, 125, 187];

const TIERS: [GlyphTier; 3] = [GlyphTier::Unicode, GlyphTier::NerdFont, GlyphTier::Ascii];

/// Tall enough for every row of every scene here, with the footer below.
const HEIGHT: u16 = 40;

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

fn oid() -> Oid {
    match Oid::parse(TIP) {
        Some(oid) => oid,
        None => panic!("{TIP} is a full id"),
    }
}

fn path(short: &str) -> String {
    format!("{PROJ}-{short}")
}

fn chamber_id(short: &str) -> ChamberId {
    ChamberId::new(PathBuf::from(path(short)))
}

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "git to answer".to_owned(),
        found: found.to_owned(),
        at: at(1_000),
    }
}

fn pushed(ahead: u32, behind: u32) -> GitAnswer<Location> {
    GitAnswer::known(
        Location::Pushed(vec![PushedRemote {
            remote: RemoteName::new("origin".to_owned()),
            tip: oid(),
            ahead_behind: GitAnswer::known((ahead, behind), at(1_000)),
        }]),
        at(1_000),
    )
}

fn local() -> GitAnswer<Location> {
    GitAnswer::known(Location::LocalOnly { tracks: None }, at(1_000))
}

/// A linked worktree `proj-<short>` on branch `<short>`, listed, its folder present, clean,
/// with no upstream and no committed lines.
fn worktree(short: &str, location: GitAnswer<Location>) -> Chamber {
    Chamber {
        id: chamber_id(short),
        title: format!("proj-{short}"),
        short: short.to_owned(),
        branch: Some(BranchName::new(short.to_owned())),
        main: false,
        tree: TreeKind::Working,
        folder: GitAnswer::known(FolderPresence::Present, at(1_000)),
        hidden: false,
        created: GitAnswer::NotAsked,
        head: GitAnswer::known(Some(oid()), at(1_000)),
        locked: GitAnswer::known(false, at(1_000)),
        prunable: GitAnswer::known(false, at(1_000)),
        listing: ListingProvenance::Fresh { sampled: at(1_000) },
        location,
        upstream: GitAnswer::known(None, at(1_000)),
        facts: ChamberFacts {
            merge: GitAnswer::NotAsked,
            changed: GitAnswer::known(0, at(1_000)),
            untracked: GitAnswer::known(0, at(1_000)),
            conflicted: GitAnswer::known(0, at(1_000)),
            lines: GitAnswer::known((0, 0), at(1_000)),
            last_commit: GitAnswer::NotAsked,
        },
        cards: Vec::new(),
        places: Vec::new(),
    }
}

/// The main checkout `proj` on the base branch `main`: its merged and lines facts read
/// `IsTheBase`, as the fact lane gives them.
fn main_checkout() -> Chamber {
    let mut main = worktree("main", pushed(0, 0));
    main.id = ChamberId::new(PathBuf::from(PROJ));
    "proj".clone_into(&mut main.title);
    main.main = true;
    main.facts.merge = GitAnswer::NotApplicable(Inapplicable::IsTheBase);
    main.facts.lines = GitAnswer::NotApplicable(Inapplicable::IsTheBase);
    main
}

fn pr(number: u64, edit: impl FnOnce(&mut PullRequest)) -> PrAnswer {
    let mut pull = PullRequest {
        number: PrNumber::new(number),
        state: PrState::Open,
        draft: false,
        url: InertText::from_untrusted(&format!("https://github.com/o/proj/pull/{number}")),
        head_oid: Some(oid()),
        checks: Checks::None,
        review: ReviewState::NoneYet,
        merge: MergeProgress::Open,
    };
    edit(&mut pull);
    PrAnswer::Known {
        value: PrFacts::PullRequest(pull),
        learned: at(2_000),
    }
}

fn no_pr() -> PrAnswer {
    PrAnswer::Known {
        value: PrFacts::NoPullRequest,
        learned: at(2_000),
    }
}

fn rollup(state: RollupState, passed: u32, failed: u32, pending: u32, total: u32) -> Checks {
    Checks::Rollup {
        state,
        counts: CheckCounts {
            passed,
            failed,
            pending,
            skipped: 0,
            unrecognized: 0,
            total,
        },
    }
}

fn merged() -> PrState {
    PrState::Merged {
        at: Timestamp::new(1_792_141_200_000),
    }
}

fn card(session: &str, state: CardState) -> Card {
    Card {
        id: CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        },
        state,
        reason: StateReason::SignalsAgree,
        cause: None,
        pane: None,
        agent: None,
        title: session.to_owned(),
        folder: PathBuf::from(PROJ),
        worktree: None,
        shadowrealm: false,
        detached: false,
        contested: None,
        lineage: CardLineage::default(),
    }
}

/// The owned inputs of a frame: one repository `proj` (base `main`), its main checkout first,
/// then `rows`, each with the `gh` answer held for its branch (`None`: not asked yet).
struct Scene {
    derived: Derived,
    tracking: TrackingState,
    catalog: CatalogView,
    notices: Notices,
    since: StateSince,
    cockpit: CockpitFacts,
}

impl Scene {
    fn new(rows: Vec<(Chamber, Option<PrAnswer>)>) -> Self {
        Self::with(rows, Vec::new(), true)
    }

    fn with(rows: Vec<(Chamber, Option<PrAnswer>)>, cards: Vec<Card>, lookups: bool) -> Self {
        let crypt = CryptId::new(PathBuf::from(PROJ));
        let mut chambers = vec![main_checkout()];
        chambers.extend(rows.iter().map(|(chamber, _)| chamber.clone()));
        let derived = Derived {
            tick: TickId::new(7),
            crypts: vec![Crypt {
                id: crypt.clone(),
                title: "proj".to_owned(),
                kind: CryptKind::Repository {
                    base: GitAnswer::known(
                        BaseBranch {
                            name: BranchName::new("main".to_owned()),
                            tip: oid(),
                            source: BaseSource::Main,
                        },
                        at(1_000),
                    ),
                    listing: ListingState::Fresh { sampled: at(1_000) },
                },
                hidden: false,
                chambers,
                cards: cards.iter().map(|card| card.id.clone()).collect(),
            }],
            cards,
            hidden_crypts: Vec::new(),
        };
        let mut epochs = BranchEpochs::new();
        epochs.observe(&derived);
        let mut github = GithubFacts {
            pull_requests: lookups,
            ..GithubFacts::NONE
        };
        for (chamber, answer) in rows {
            if let (Some(answer), Some(branch)) = (answer, chamber.branch.clone()) {
                let epoch = epochs.map()[&chamber.id];
                let key = AnswerKey {
                    crypt: crypt.clone(),
                    chamber: chamber.id.clone(),
                    branch,
                };
                github.answers.insert(key, (answer, epoch));
            }
        }
        Self {
            derived,
            tracking: TrackingState::from_parts(TrackingStateParts {
                tracked: BTreeSet::new(),
                buried: BTreeSet::new(),
                adopted: BTreeSet::new(),
                aliases: BTreeMap::new(),
                group_order: vec![crypt],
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
            cockpit: CockpitFacts {
                github: Some(github),
                epochs: Some(epochs),
                ..CockpitFacts::EMPTY
            },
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
            now: Some(at(3_000)),
            cockpit: &self.cockpit,
        }
    }

    fn found(&self, id: &ChamberId) -> (&Crypt, &Chamber) {
        match find_chamber(&self.derived, id) {
            Some(found) => found,
            None => panic!("test setup: no worktree {id:?}"),
        }
    }

    fn cells(&self, short: &str) -> Option<[Cell; 3]> {
        let (crypt, chamber) = self.found(&chamber_id(short));
        worktree_cells(&self.view(), crypt, chamber)
    }

    fn words(&self, short: &str) -> String {
        let (crypt, chamber) = self.found(&chamber_id(short));
        cells_words(&self.view(), Glyphs::default(), crypt, chamber)
    }
}

const fn cell(fill: Fill, health: Health) -> Cell {
    Cell { fill, health }
}

const NONE: Cell = cell(Fill::Empty, Health::NoData);

/// The cells of one worktree `short` at `location` answered `answer`.
fn cells_for(
    short: &str,
    location: GitAnswer<Location>,
    answer: Option<PrAnswer>,
) -> Option<[Cell; 3]> {
    Scene::new(vec![(worktree(short, location), answer)]).cells(short)
}

// ---------------------------------------------------------------------------------------------
// The cells' rules, case by case
// ---------------------------------------------------------------------------------------------

#[test]
fn without_a_pr_development_is_git_alone_and_review_and_merge_are_empty_grey() {
    let half_grey = cell(Fill::Half, Health::NoData);
    assert_eq!(
        cells_for("never", local(), Some(no_pr())),
        Some([NONE; 3]),
        "no PR, never pushed"
    );
    assert_eq!(
        cells_for("pushed", pushed(0, 0), Some(no_pr())),
        Some([half_grey, NONE, NONE]),
        "no PR, pushed"
    );
    let mut gone = worktree(
        "gone",
        GitAnswer::known(
            Location::LocalOnly {
                tracks: Some(RefName::new("refs/remotes/origin/gone".to_owned())),
            },
            at(1_000),
        ),
    );
    gone.upstream = GitAnswer::known(
        Some(Upstream {
            name: RefName::new("refs/remotes/origin/gone".to_owned()),
            gone: true,
        }),
        at(1_000),
    );
    assert_eq!(
        Scene::new(vec![(gone.clone(), Some(no_pr()))]).cells("gone"),
        Some([half_grey, NONE, NONE]),
        "local only with a [gone] upstream reads as pushed (Y7)"
    );
    gone.upstream = GitAnswer::known(
        Some(Upstream {
            name: RefName::new("refs/remotes/origin/gone".to_owned()),
            gone: false,
        }),
        at(1_000),
    );
    assert_eq!(
        Scene::new(vec![(gone, Some(no_pr()))]).cells("gone"),
        Some([NONE; 3]),
        "an upstream alone is never pushed"
    );
}

#[test]
fn gh_off_unknown_or_not_asked_read_as_no_pr() {
    let half_grey = cell(Fill::Half, Health::NoData);
    let off = Scene::with(
        vec![(worktree("off", pushed(0, 0)), Some(pr(3, |_| {})))],
        Vec::new(),
        false,
    );
    assert_eq!(off.cells("off"), Some([half_grey, NONE, NONE]), "gh off");
    // An open PR exists, but the answer is Unknown: nothing about it is drawn.
    assert_eq!(
        cells_for(
            "unknown",
            pushed(0, 0),
            Some(PrAnswer::Unknown(GhUnknown::NotLoggedIn))
        ),
        Some([half_grey, NONE, NONE]),
        "gh Unknown with an open PR draws the no-PR cells"
    );
    assert_eq!(
        cells_for("unasked", local(), None),
        Some([NONE; 3]),
        "not asked yet"
    );
}

#[test]
fn a_draft_is_half_and_a_ready_pr_full_coloured_by_ci() {
    let checks = [
        (rollup(RollupState::Success, 5, 0, 0, 5), Health::Fine),
        (rollup(RollupState::Pending, 3, 0, 2, 5), Health::Pending),
        (rollup(RollupState::Expected, 0, 0, 1, 1), Health::Pending),
        (rollup(RollupState::Failure, 3, 2, 0, 5), Health::Failing),
        (rollup(RollupState::Error, 4, 1, 0, 5), Health::Failing),
        (
            rollup(RollupState::Unrecognized, 0, 0, 0, 1),
            Health::NoData,
        ),
        (Checks::None, Health::NoData),
        (Checks::NotRead, Health::NoData),
    ];
    for (checks, health) in checks {
        for (draft, fill) in [(true, Fill::Half), (false, Fill::Full)] {
            let answer = pr(7, |pull| {
                pull.draft = draft;
                pull.checks = checks;
            });
            assert_eq!(
                cells_for("pr", pushed(0, 0), Some(answer)),
                Some([cell(fill, health), NONE, NONE]),
                "draft {draft}, {checks:?}"
            );
        }
    }
    // The operator's named case: a draft with red CI.
    let red_draft = pr(8, |pull| {
        pull.draft = true;
        pull.checks = rollup(RollupState::Failure, 1, 1, 0, 2);
    });
    assert_eq!(
        cells_for("red", local(), Some(red_draft)),
        Some([cell(Fill::Half, Health::Failing), NONE, NONE]),
        "a PR's development cell does not ask git"
    );
}

#[test]
fn the_review_cell_reads_the_ruled_review_state() {
    for (review, expected) in [
        (ReviewState::NoneYet, NONE),
        (
            ReviewState::ChangesRequested,
            cell(Fill::Half, Health::Failing),
        ),
        (ReviewState::ThreadsOpen, cell(Fill::Half, Health::Pending)),
        (ReviewState::Approved, cell(Fill::Full, Health::Fine)),
        (
            ReviewState::NotFullyRead {
                threads: Some(140),
                reviewers: None,
            },
            NONE,
        ),
    ] {
        let answer = pr(9, |pull| pull.review = review);
        let Some([_, drawn, _]) = cells_for("review", pushed(0, 0), Some(answer)) else {
            panic!("{review:?}: the row has cells");
        };
        assert_eq!(drawn, expected, "{review:?}");
    }
}

#[test]
fn the_merge_cell_reads_the_progress_and_merged_and_closed_take_every_cell() {
    for (merge, expected) in [
        (MergeProgress::Open, NONE),
        (MergeProgress::Queued, cell(Fill::Half, Health::Pending)),
        (MergeProgress::AutoMerge, cell(Fill::Half, Health::Pending)),
        (
            MergeProgress::QueueFailed,
            cell(Fill::Half, Health::Failing),
        ),
        (
            MergeProgress::Conflicting,
            cell(Fill::Half, Health::Failing),
        ),
    ] {
        let answer = pr(10, |pull| pull.merge = merge);
        let Some([_, _, drawn]) = cells_for("merge", pushed(0, 0), Some(answer)) else {
            panic!("{merge:?}: the row has cells");
        };
        assert_eq!(drawn, expected, "{merge:?}");
    }

    // The queue failing after approval.
    let failing = pr(11, |pull| {
        pull.checks = rollup(RollupState::Success, 5, 0, 0, 5);
        pull.review = ReviewState::Approved;
        pull.merge = MergeProgress::QueueFailed;
    });
    assert_eq!(
        cells_for("queue", pushed(0, 0), Some(failing)),
        Some([
            cell(Fill::Full, Health::Fine),
            cell(Fill::Full, Health::Fine),
            cell(Fill::Half, Health::Failing),
        ])
    );

    // Merged: every cell full and green, whatever the review said.
    let done = pr(4, |pull| {
        pull.state = merged();
        pull.review = ReviewState::ChangesRequested;
        pull.checks = rollup(RollupState::Failure, 0, 1, 0, 1);
    });
    assert_eq!(
        cells_for("merged", local(), Some(done)),
        Some([cell(Fill::Full, Health::Fine); 3])
    );

    // Closed after review: development full grey, review empty grey, merge full red.
    let closed = pr(5, |pull| {
        pull.state = PrState::Closed;
        pull.review = ReviewState::Approved;
    });
    assert_eq!(
        cells_for("closed", pushed(0, 0), Some(closed)),
        Some([
            cell(Fill::Full, Health::NoData),
            NONE,
            cell(Fill::Full, Health::Failing),
        ])
    );
}

#[test]
fn the_base_branch_a_detached_head_a_bare_hub_and_a_plain_folder_draw_blank_cells() {
    // R2: the base branch's own row — the main checkout on `main` — and a linked worktree whose
    // branch is the base (its facts say IsTheBase too) draw no cells.
    let mut on_base = worktree("onbase", pushed(0, 0));
    on_base.branch = Some(BranchName::new("main".to_owned()));
    let mut base_facts = worktree("basefacts", pushed(0, 0));
    base_facts.facts.lines = GitAnswer::NotApplicable(Inapplicable::IsTheBase);
    let mut detached = worktree("detached", GitAnswer::known(Location::Detached, at(1_000)));
    detached.branch = None;
    let mut bare = worktree(
        "bare",
        GitAnswer::NotApplicable(Inapplicable::BareRepository),
    );
    bare.branch = None;
    bare.tree = TreeKind::Bare;
    let scene = Scene::new(vec![
        (on_base, Some(no_pr())),
        (base_facts, Some(pr(1, |_| {}))),
        (detached, None),
        (bare, None),
    ]);
    let view = scene.view();
    let (crypt, main) = scene.found(&ChamberId::new(PathBuf::from(PROJ)));
    assert_eq!(
        worktree_cells(&view, crypt, main),
        None,
        "the main checkout on the base"
    );
    for short in ["onbase", "basefacts", "detached", "bare"] {
        assert_eq!(scene.cells(short), None, "{short}");
    }

    // A main checkout on another branch gets cells like any worktree.
    let mut scene = Scene::new(Vec::new());
    scene.derived.crypts[0].chambers[0].branch = Some(BranchName::new("topic".to_owned()));
    scene.derived.crypts[0].chambers[0].facts.merge = GitAnswer::NotAsked;
    scene.derived.crypts[0].chambers[0].facts.lines = GitAnswer::known((1, 0), at(1_000));
    let view = scene.view();
    let (crypt, main) = scene.found(&ChamberId::new(PathBuf::from(PROJ)));
    assert_eq!(
        worktree_cells(&view, crypt, main),
        Some([cell(Fill::Half, Health::NoData), NONE, NONE])
    );
}

#[test]
fn a_git_location_the_lane_could_not_establish_is_no_data() {
    // R3: development empty and grey, never half.
    assert_eq!(
        cells_for(
            "lost",
            GitAnswer::Unknown(failure("no refs")),
            Some(no_pr())
        ),
        Some([NONE; 3])
    );
    let mut branchless = worktree("branchless", GitAnswer::Unknown(failure("no refs")));
    branchless.branch = None;
    assert_eq!(
        Scene::new(vec![(branchless, None)]).cells("branchless"),
        Some([NONE; 3]),
        "a row whose branch is Unknown is not detached: it keeps its (grey) cells"
    );
}

// ---------------------------------------------------------------------------------------------
// The same cells in words (Q9 (a))
// ---------------------------------------------------------------------------------------------

#[test]
fn the_cells_in_words_count_checks_and_name_no_check() {
    let failing = pr(57, |pull| {
        pull.checks = rollup(RollupState::Failure, 3, 2, 0, 5);
        pull.review = ReviewState::ChangesRequested;
    });
    let scene = Scene::new(vec![
        (worktree("failing", pushed(0, 0)), Some(failing)),
        (
            worktree("draft", pushed(0, 0)),
            Some(pr(6, |pull| {
                pull.draft = true;
                pull.checks = rollup(RollupState::Pending, 1, 0, 2, 3);
                pull.review = ReviewState::NotFullyRead {
                    threads: Some(140),
                    reviewers: None,
                };
                pull.merge = MergeProgress::Queued;
            })),
        ),
        (
            worktree("merged", pushed(0, 0)),
            Some(pr(4, |pull| pull.state = merged())),
        ),
        (
            worktree("closed", pushed(0, 0)),
            Some(pr(5, |pull| pull.state = PrState::Closed)),
        ),
        (worktree("local", local()), Some(no_pr())),
        (worktree("pushed", pushed(0, 0)), Some(no_pr())),
        (
            worktree("unknown", pushed(0, 0)),
            Some(PrAnswer::Unknown(GhUnknown::NotLoggedIn)),
        ),
        (worktree("lost", GitAnswer::Unknown(failure("x"))), None),
    ]);
    assert_eq!(
        scene.words("failing"),
        "PR #57 · CI failing: 2 of 5 checks · changes requested · not merged"
    );
    assert_eq!(
        scene.words("draft"),
        "PR #6 draft · CI pending: 2 of 3 checks · review: not fully read (140 threads) · in the \
         merge queue"
    );
    assert_eq!(scene.words("merged"), "PR #4 merged");
    assert_eq!(scene.words("closed"), "PR #5 closed, not merged");
    assert_eq!(scene.words("local"), "local only — not pushed, no PR");
    assert_eq!(scene.words("pushed"), "pushed · no PR");
    assert_eq!(
        scene.words("unknown"),
        "pushed · no PR known — gh is not logged in"
    );
    assert_eq!(
        scene.words("lost"),
        "not known whether pushed · no PR read yet"
    );
    let (crypt, main) = scene.found(&ChamberId::new(PathBuf::from(PROJ)));
    assert_eq!(
        cells_words(&scene.view(), Glyphs::default(), crypt, main),
        "the base branch itself: no cells"
    );
}

#[test]
fn every_review_and_merge_state_reads_its_own_words() {
    // Every review state, an open, ready PR with no checks and nothing else varied: the words
    // are written out here, never taken from a formatter, so a wrong word cannot agree with itself.
    for (review, words) in [
        (
            ReviewState::NoneYet,
            "PR #9 · no checks · no review yet · not merged",
        ),
        (
            ReviewState::ChangesRequested,
            "PR #9 · no checks · changes requested · not merged",
        ),
        (
            ReviewState::ThreadsOpen,
            "PR #9 · no checks · review threads open · not merged",
        ),
        (
            ReviewState::Approved,
            "PR #9 · no checks · approved · not merged",
        ),
        (
            ReviewState::NotFullyRead {
                threads: None,
                reviewers: None,
            },
            "PR #9 · no checks · review: not fully read · not merged",
        ),
        (
            ReviewState::NotFullyRead {
                threads: Some(140),
                reviewers: None,
            },
            "PR #9 · no checks · review: not fully read (140 threads) · not merged",
        ),
        (
            ReviewState::NotFullyRead {
                threads: None,
                reviewers: Some(101),
            },
            "PR #9 · no checks · review: not fully read (101 reviewers) · not merged",
        ),
        (
            ReviewState::NotFullyRead {
                threads: Some(140),
                reviewers: Some(101),
            },
            "PR #9 · no checks · review: not fully read (140 threads, 101 reviewers) · not merged",
        ),
    ] {
        let answer = pr(9, |pull| pull.review = review);
        let scene = Scene::new(vec![(worktree("review", pushed(0, 0)), Some(answer))]);
        assert_eq!(scene.words("review"), words, "{review:?}");
    }

    // Every merge state, an open PR's progress and a merged or closed PR's state, the review
    // approved throughout: a merged or closed PR says its state alone.
    let open = |merge| {
        pr(10, move |pull| {
            pull.review = ReviewState::Approved;
            pull.merge = merge;
        })
    };
    let ended = |number, state| {
        pr(number, move |pull| {
            pull.review = ReviewState::Approved;
            pull.state = state;
        })
    };
    for (answer, words) in [
        (
            open(MergeProgress::Open),
            "PR #10 · no checks · approved · not merged",
        ),
        (
            open(MergeProgress::Queued),
            "PR #10 · no checks · approved · in the merge queue",
        ),
        (
            open(MergeProgress::QueueFailed),
            "PR #10 · no checks · approved · merge queue failed",
        ),
        (
            open(MergeProgress::AutoMerge),
            "PR #10 · no checks · approved · auto-merge on",
        ),
        (
            open(MergeProgress::Conflicting),
            "PR #10 · no checks · approved · auto-merge on, conflicting",
        ),
        (ended(4, merged()), "PR #4 merged"),
        (ended(5, PrState::Closed), "PR #5 closed, not merged"),
    ] {
        let scene = Scene::new(vec![(worktree("merge", pushed(0, 0)), Some(answer))]);
        assert_eq!(scene.words("merge"), words);
    }
}

// ---------------------------------------------------------------------------------------------
// The drawn worktree row
// ---------------------------------------------------------------------------------------------

fn ui_in(tier: GlyphTier) -> UiState {
    UiState::with_design(design(tier))
}

fn design(tier: GlyphTier) -> Design {
    Design::new(
        agentlemancer_ui::theme::load::built_in(),
        Glyphs::new(tier, PerState::Distinct),
    )
}

fn frame(width: u16, view: &UiView<'_>, ui: &UiState) -> Buffer {
    let mut terminal = match Terminal::new(TestBackend::new(width, HEIGHT)) {
        Ok(terminal) => terminal,
        Err(error) => panic!("could not build a test terminal: {error}"),
    };
    if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
        panic!("draw failed: {error}");
    }
    terminal.backend().buffer().clone()
}

fn line(buffer: &Buffer, y: u16, width: u16) -> String {
    (0..width)
        .map(|x| buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()))
        .collect()
}

fn cells_at(buffer: &Buffer, x: u16, y: u16, len: u16) -> String {
    (x..x + len)
        .map(|column| buffer.cell((column, y)).map_or(" ", |cell| cell.symbol()))
        .collect()
}

fn fg(buffer: &Buffer, x: u16, y: u16) -> Color {
    buffer.cell((x, y)).map_or(Color::Reset, |cell| cell.fg)
}

fn bg(buffer: &Buffer, x: u16, y: u16) -> Color {
    buffer.cell((x, y)).map_or(Color::Reset, |cell| cell.bg)
}

/// The line the worktree row of `short` is drawn on: its glyph and name right after the 3-cell
/// lead (an attention row's worktree column names it too, further right).
fn row_of(buffer: &Buffer, width: u16, tier: GlyphTier, short: &str) -> u16 {
    let wanted = format!("{} {short} ", tier.structure(Structure::ChamberLinked));
    let len = u16::try_from(wanted.chars().count()).unwrap_or(u16::MAX);
    match (0..HEIGHT).find(|y| cells_at(buffer, 3, *y, len) == wanted) {
        Some(y) => y,
        None => panic!(
            "no row {wanted:?}:\n{}",
            (0..HEIGHT)
                .map(|y| line(buffer, y, width))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    }
}

/// Where a worktree row's columns start at frame `width` (Arc 18): every block measured
/// from the list's right edge ([`list_width`]) — the glyphs (5), `✎` (3), the cells (3 packed in
/// S, 5 spaced in M), and M's `+x −y` (16) and `↑a ↓b` (10) to their left; the name takes what is
/// left.
struct Columns {
    cells: u16,
    spaced: bool,
    dirty: u16,
    track: Option<u16>,
    lines: Option<u16>,
    glyphs: u16,
}

fn columns(width: u16) -> Columns {
    let list = list_width(width);
    let spaced = width >= 80;
    let cells = list - 8 - if spaced { 5 } else { 3 };
    Columns {
        cells,
        spaced,
        dirty: list - 7,
        track: spaced.then(|| cells - 26),
        lines: spaced.then(|| cells - 16),
        glyphs: list - 5,
    }
}

/// One worktree of every fill: a ready PR with green CI (full), changes requested (half), open
/// (empty) — `■⬓□` / `#=-`.
fn mixed() -> (Chamber, Option<PrAnswer>) {
    (
        worktree("mixed", pushed(0, 0)),
        Some(pr(12, |pull| {
            pull.checks = rollup(RollupState::Success, 2, 0, 0, 2);
            pull.review = ReviewState::ChangesRequested;
        })),
    )
}

#[test]
fn the_cells_draw_packed_in_s_and_spaced_in_m_and_l_in_every_tier_at_every_cut() {
    let scene = Scene::new(vec![mixed()]);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let theme = ui.design().theme();
        let [full, half, empty] = [
            Structure::CellFull,
            Structure::CellHalf,
            Structure::CellEmpty,
        ]
        .map(|part| tier.structure(part));
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let y = row_of(&buffer, width, tier, "mixed");
            let at = columns(width);
            let (expected, xs) = if at.spaced {
                (
                    format!("{full} {half} {empty}"),
                    [at.cells, at.cells + 2, at.cells + 4],
                )
            } else {
                (
                    format!("{full}{half}{empty}"),
                    [at.cells, at.cells + 1, at.cells + 2],
                )
            };
            let len = if at.spaced { 5 } else { 3 };
            assert_eq!(
                cells_at(&buffer, at.cells, y, len),
                expected,
                "{context}: {:?}",
                line(&buffer, y, width)
            );
            assert_eq!(
                fg(&buffer, xs[0], y),
                theme.color(RoleName::StateIdle),
                "{context}"
            );
            assert_eq!(
                fg(&buffer, xs[1], y),
                theme.color(RoleName::RoleDanger),
                "{context}"
            );
            assert_eq!(
                fg(&buffer, xs[2], y),
                theme.color(RoleName::SurfaceRule),
                "{context}"
            );
        }
    }
}

/// One worktree whose every cell is pending (yellow): a draft with CI running, review threads
/// open, in the merge queue — `⬓⬓⬓` / `===`.
fn pending() -> (Chamber, Option<PrAnswer>) {
    (
        worktree("pending", pushed(0, 0)),
        Some(pr(13, |pull| {
            pull.draft = true;
            pull.checks = rollup(RollupState::Pending, 1, 0, 2, 3);
            pull.review = ReviewState::ThreadsOpen;
            pull.merge = MergeProgress::Queued;
        })),
    )
}

#[test]
fn pending_development_review_and_merge_cells_draw_in_state_busy_in_every_tier_at_every_cut() {
    // s456 F-2: the rendered colour of each pending cell, read off the buffer and compared with
    // the theme's own `state.busy` — never through `health_color`, so a remapped Pending fails.
    let scene = Scene::new(vec![pending()]);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let busy = ui.design().theme().color(RoleName::StateBusy);
        let half = tier.structure(Structure::CellHalf);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let y = row_of(&buffer, width, tier, "pending");
            let at = columns(width);
            let (expected, xs) = if at.spaced {
                (
                    format!("{half} {half} {half}"),
                    [at.cells, at.cells + 2, at.cells + 4],
                )
            } else {
                (
                    format!("{half}{half}{half}"),
                    [at.cells, at.cells + 1, at.cells + 2],
                )
            };
            let len = if at.spaced { 5 } else { 3 };
            assert_eq!(cells_at(&buffer, at.cells, y, len), expected, "{context}");
            for (cell, x) in ["development", "review", "merge"].into_iter().zip(xs) {
                assert_eq!(
                    fg(&buffer, x, y),
                    busy,
                    "{context}: the {cell} cell is pending"
                );
            }
        }
    }
}

#[test]
fn a_count_column_draws_exact_when_the_token_fits_compact_when_not_and_cuts_with_the_tiers_mark() {
    // s456 F-1, ruling R25 as amended: a column draws its exact token whenever the whole token
    // fits (`↑a ↓b` 9 cells, `+x −y` 15); a token that does not fit draws each count of 1 000 or
    // more as `Nk` (floor), 1 000 000 or more as `NM`; a compact token that still does not fit
    // ends with the tier's truncation mark. Never a silently shortened number.
    let row = |short: &str, track: (u32, u32), lines: (u32, u32)| {
        let mut chamber = worktree(short, pushed(track.0, track.1));
        chamber.facts.lines = GitAnswer::known(lines, at(1_000));
        (chamber, Some(no_pr()))
    };
    let scene = Scene::new(vec![
        // The widest exact tokens that fit (9 and 15 cells), and one cell more.
        row("fits", (1_234, 56), (1_234_567, 12_345)),
        row("over", (1_234, 567), (1_234_567, 123_456)),
        // topocraft-rs's `nested`, exact as the toy draws it.
        row("nested", (1, 0), (60_513, 1_437)),
        row("thousands", (1_234, 5_678), (1_234, 5_678)),
        row(
            "millions",
            (12_345_678, 98_765_432),
            (12_345_678, 98_765_432),
        ),
        row("edge", (999, 1_000), (999, 1_000)),
        row("huge", (u32::MAX, u32::MAX), (u32::MAX, u32::MAX)),
    ]);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let (up, down, minus) = (
            tier.mark(Mark::Ahead),
            tier.mark(Mark::Behind),
            tier.mark(Mark::Minus),
        );
        let cut = tier.structure(Structure::Truncate);
        for width in [80, 92, 187] {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let at = columns(width);
            let (Some(track), Some(lines)) = (at.track, at.lines) else {
                panic!("{context}: M draws both columns");
            };
            let read = |short: &str| {
                let y = row_of(&buffer, width, tier, short);
                (
                    cells_at(&buffer, track, y, 10),
                    cells_at(&buffer, lines, y, 16),
                )
            };
            assert_eq!(
                read("fits"),
                (
                    format!("{up}1234 {down}56 "),
                    format!("+1234567 {minus}12345 ")
                ),
                "{context}: the widest exact token that fits stays exact"
            );
            assert_eq!(
                read("over"),
                (
                    format!("{up}1k {down}567  "),
                    format!("+1M {minus}123k       ")
                ),
                "{context}: one cell more compacts, each count of 1 000 or more alone"
            );
            assert_eq!(
                read("nested").1,
                format!("+60513 {minus}1437    "),
                "{context}"
            );
            assert_eq!(
                read("thousands"),
                (
                    format!("{up}1k {down}5k   "),
                    format!("+1234 {minus}5678     ")
                ),
                "{context}"
            );
            assert_eq!(
                read("millions"),
                (
                    format!("{up}12M {down}98M "),
                    format!("+12M {minus}98M       ")
                ),
                "{context}"
            );
            assert_eq!(
                read("edge"),
                (
                    format!("{up}999 {down}1k  "),
                    format!("+999 {minus}1000      ")
                ),
                "{context}: `↑999 ↓1000` is 10 cells, so it compacts; 999 stays exact"
            );
            assert_eq!(
                read("huge"),
                (
                    format!("{up}4294M {down}{cut} "),
                    format!("+4294M {minus}4294M   ")
                ),
                "{context}: a compact token that still overflows ends with the tier's mark"
            );
        }
    }
}

#[test]
fn ascii_tells_every_stage_apart_by_fill_alone_and_dirty_is_no_other_list_glyph() {
    let ascii = GlyphTier::Ascii;
    let fills = [
        Structure::CellEmpty,
        Structure::CellHalf,
        Structure::CellFull,
    ]
    .map(|part| ascii.structure(part));
    assert_eq!(fills, ["-", "=", "#"]);
    let dirty = ascii.structure(Structure::Dirty);
    assert_eq!(dirty, "%");
    let states = [
        CardState::Dead,
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
        CardState::Done,
    ];
    for tier in TIERS {
        let dirty = tier.structure(Structure::Dirty);
        let fills = [
            Structure::CellEmpty,
            Structure::CellHalf,
            Structure::CellFull,
        ]
        .map(|part| tier.structure(part));
        assert!(
            fills[0] != fills[1] && fills[1] != fills[2] && fills[0] != fills[2],
            "{}: {fills:?}",
            tier.key()
        );
        assert!(!fills.contains(&dirty), "{}", tier.key());
        for state in states {
            assert_ne!(tier.state(state), dirty, "{}: {state:?}", tier.key());
        }
        for badge in Badge::ALL {
            assert_ne!(tier.badge(badge), dirty, "{}: {badge:?}", tier.key());
        }
        for part in Structure::ALL {
            if part != Structure::Dirty {
                assert_ne!(tier.structure(part), dirty, "{}: {part:?}", tier.key());
            }
        }
    }

    // Drawn: the three stages of one row in ascii, with colour ignored.
    let scene = Scene::new(vec![mixed()]);
    let buffer = frame(40, &scene.view(), &ui_in(ascii));
    let y = row_of(&buffer, 40, ascii, "mixed");
    assert_eq!(cells_at(&buffer, columns(40).cells, y, 3), "#=-");
}

#[test]
fn a_blank_celled_row_draws_the_cells_width_in_blanks() {
    for spaced in [false, true] {
        let spans = cell_spans(None, spaced, &design(GlyphTier::Unicode));
        let text: String = spans.iter().map(|span| span.content.as_ref()).collect();
        assert_eq!(text, if spaced { "     " } else { "   " });
    }
    let scene = Scene::new(Vec::new());
    let buffer = frame(40, &scene.view(), &ui_in(GlyphTier::Unicode));
    let wanted = format!(
        "{} main",
        GlyphTier::Unicode.structure(Structure::ChamberMain)
    );
    let Some(y) = (0..HEIGHT).find(|y| line(&buffer, *y, 40).contains(&wanted)) else {
        panic!("no main checkout row");
    };
    assert_eq!(
        cells_at(&buffer, columns(40).cells, y, 3),
        "   ",
        "R2: the base's own row"
    );
}

#[test]
fn dirty_is_a_pencil_in_busy_unknown_a_dim_question_mark_and_clean_blank() {
    let mut dirty = worktree("dirty", local());
    dirty.facts.untracked = GitAnswer::known(2, at(1_000));
    let mut conflicted = worktree("conflict", local());
    conflicted.facts.conflicted = GitAnswer::known(1, at(1_000));
    let mut unknown = worktree("unsure", local());
    unknown.facts.changed = GitAnswer::Unknown(failure("a clean filter is configured"));
    let scene = Scene::new(vec![
        (dirty, Some(no_pr())),
        (conflicted, Some(no_pr())),
        (unknown, Some(no_pr())),
        (worktree("clean", local()), Some(no_pr())),
    ]);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let theme = ui.design().theme();
        let pencil = tier.structure(Structure::Dirty);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let x = columns(width).dirty;
            for short in ["dirty", "conflict"] {
                let y = row_of(&buffer, width, tier, short);
                assert_eq!(
                    cells_at(&buffer, x - 1, y, 3),
                    format!(" {pencil} "),
                    "{context}"
                );
                assert_eq!(
                    fg(&buffer, x, y),
                    theme.color(RoleName::StateBusy),
                    "{context}"
                );
            }
            let y = row_of(&buffer, width, tier, "unsure");
            assert_eq!(cells_at(&buffer, x - 1, y, 3), " ? ", "{context}: R3");
            assert_eq!(
                fg(&buffer, x, y),
                theme.color(RoleName::TextDim),
                "{context}"
            );
            let y = row_of(&buffer, width, tier, "clean");
            assert_eq!(cells_at(&buffer, x - 1, y, 3), "   ", "{context}");
        }
    }
}

#[test]
fn ahead_behind_and_lines_are_drawn_in_m_and_l_only_in_their_colours() {
    let mut busy = worktree("busy", pushed(82, 17));
    busy.facts.lines = GitAnswer::known((2210, 1904), at(1_000));
    let mut ahead = worktree("ahead", pushed(3, 0));
    ahead.facts.lines = GitAnswer::Unknown(failure("diff failed"));
    let scene = Scene::new(vec![(busy, Some(no_pr())), (ahead, Some(no_pr()))]);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let theme = ui.design().theme();
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let (up, down, minus) = (
                tier.mark(Mark::Ahead),
                tier.mark(Mark::Behind),
                tier.mark(Mark::Minus),
            );
            let buffer = frame(width, &view, &ui);
            let y = row_of(&buffer, width, tier, "busy");
            let row = line(&buffer, y, width);
            let at = columns(width);
            match (at.track, at.lines) {
                (Some(track), Some(lines)) => {
                    assert_eq!(
                        cells_at(&buffer, track, y, 10),
                        format!("{up}82 {down}17   "),
                        "{context}"
                    );
                    assert_eq!(fg(&buffer, track, y), theme.color(RoleName::RoleFacet));
                    assert_eq!(
                        fg(&buffer, track + 4, y),
                        theme.color(RoleName::StateWaiting)
                    );
                    assert_eq!(
                        cells_at(&buffer, lines, y, 16),
                        format!("+2210 {minus}1904     "),
                        "{context}"
                    );
                    assert_eq!(fg(&buffer, lines, y), theme.color(RoleName::StateIdle));
                    assert_eq!(fg(&buffer, lines + 6, y), theme.color(RoleName::RoleDanger));
                    let y = row_of(&buffer, width, tier, "ahead");
                    assert_eq!(
                        cells_at(&buffer, track, y, 3),
                        format!("{up}3 "),
                        "{context}"
                    );
                    assert_eq!(
                        cells_at(&buffer, lines, y, 2),
                        "? ",
                        "{context}: lines Unknown"
                    );
                }
                (None | Some(_), None) | (None, Some(_)) => {
                    assert!(
                        !row.contains(up) && !row.contains("+2210"),
                        "{context}: S has no ↑↓ or lines: {row:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_no_data_cell_on_a_selected_row_is_surface_rule_on_the_selection_tint() {
    let scene = Scene::new(vec![(worktree("plain", local()), Some(no_pr()))]);
    let view = scene.view();
    let mut ui = ui_in(GlyphTier::Unicode);
    ui.select(Selection::Chamber(chamber_id("plain")));
    let theme = ui.design().theme().clone();
    for width in [40, 92] {
        let buffer = frame(width, &view, &ui);
        let y = row_of(&buffer, width, GlyphTier::Unicode, "plain");
        let x = columns(width).cells;
        assert_eq!(fg(&buffer, x, y), theme.color(RoleName::SurfaceRule));
        assert_eq!(bg(&buffer, x, y), theme.color(RoleName::SurfaceSelection));
    }
}

// ---------------------------------------------------------------------------------------------
// The agent-glyph column (R4)
// ---------------------------------------------------------------------------------------------

fn column_text(states: &[CardState], tier: GlyphTier) -> String {
    agent_glyph_spans(states, &design(tier))
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn the_glyph_column_keeps_five_cells_with_an_exact_or_floor_count() {
    for tier in TIERS {
        let busy = tier.state(CardState::Busy);
        let g = |n: usize| busy.repeat(n);
        for (agents, expected) in [
            (5, g(5)),
            (6, format!("{}+3", g(3))),
            (12, format!("{}+9", g(3))),
            (13, format!("{}+11", g(2))),
            (101, format!("{}+99", g(2))),
            (102, format!("{}+101", g(1))),
            (1_000, format!("{}+999", g(1))),
            (1_001, format!("{}+1k+", g(1))),
        ] {
            let text = column_text(&vec![CardState::Busy; agents], tier);
            assert_eq!(text, expected, "{} with {agents} agents", tier.key());
            assert!(
                text.chars().count() <= usize::from(AGENT_COLUMN),
                "{}: {text:?}",
                tier.key()
            );
        }
    }
}

#[test]
fn the_glyph_column_puts_the_most_urgent_first_in_state_colours() {
    let states = [
        CardState::Dead,
        CardState::Idle,
        CardState::Unknown,
        CardState::Busy,
        CardState::Done,
        CardState::Waiting,
    ];
    for tier in TIERS {
        let design = design(tier);
        let spans = agent_glyph_spans(&states, &design);
        let order = [CardState::Waiting, CardState::Done, CardState::Busy];
        for (span, state) in spans.iter().zip(order) {
            assert_eq!(span.content.as_ref(), tier.state(state), "{}", tier.key());
            assert_eq!(span.style.fg, Some(design.theme().state_color(state)));
        }
        assert_eq!(spans.len(), 4, "three glyphs and the count");
        assert_eq!(spans[3].content.as_ref(), "+3");
        assert_eq!(
            spans[3].style.fg,
            Some(design.theme().color(RoleName::TextDim))
        );
        let five: Vec<String> = agent_glyph_spans(&states[..5], &design)
            .iter()
            .map(|span| span.content.to_string())
            .collect();
        assert_eq!(
            five,
            [
                CardState::Done,
                CardState::Busy,
                CardState::Unknown,
                CardState::Idle,
                CardState::Dead,
            ]
            .map(|state| tier.state(state).to_owned())
        );
    }
}

#[test]
fn an_open_worktree_row_leaves_its_five_cell_glyph_block_blank() {
    // REWRITTEN (Arc 18 slice 3, `ADR-0037` "Glyphs on a worktree row") from
    // `a_worktree_row_draws_its_agents_glyph_column_in_five_cells`: an open worktree shows its
    // agents as rows, so its row draws no glyph, however many agents it holds. The column's
    // content — five cells, the most urgent first, an exact or floor count — is pinned on
    // `agent_glyph_spans` by the two tests above, and drawn on a folded row by
    // `a_folded_worktree_row_draws_its_agents_glyphs_in_the_block_and_moves_no_other_block`.
    let states = [
        CardState::Idle,
        CardState::Waiting,
        CardState::Busy,
        CardState::Dead,
        CardState::Done,
        CardState::Unknown,
    ];
    let cards: Vec<Card> = states
        .iter()
        .enumerate()
        .map(|(at, state)| card(&format!("agent-{at}"), *state))
        .collect();
    let mut many = worktree("many", local());
    many.cards = cards.iter().map(|card| card.id.clone()).collect();
    let mut five = worktree("five", local());
    five.cards = many.cards[..5].to_vec();
    let scene = Scene::with(
        vec![(many, Some(no_pr())), (five, Some(no_pr()))],
        cards,
        true,
    );
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let buffer = frame(width, &view, &ui);
            let x = columns(width).glyphs;
            for short in ["many", "five"] {
                let y = row_of(&buffer, width, tier, short);
                assert_eq!(
                    cells_at(&buffer, x, y, AGENT_COLUMN),
                    " ".repeat(usize::from(AGENT_COLUMN)),
                    "{context}: {short}"
                );
            }
        }
    }
}

/// [`Scene`]'s tracking with the worktrees `shorts` folded (`folded_chambers`, R7).
fn folding(shorts: &[&str]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::new(),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![CryptId::new(PathBuf::from(PROJ))],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: shorts.iter().map(|short| chamber_id(short)).collect(),
    })
}

#[test]
fn a_folded_worktree_row_draws_its_agents_glyphs_in_the_block_and_moves_no_other_block() {
    // A folded worktree draws every agent's glyph in its last five cells — the
    // most urgent first, a floor count past five — while its agent rows are folded away; `✎`,
    // the cells and M's columns keep their cells, and so does the name. Every tier, every width.
    let states = [
        CardState::Idle,
        CardState::Waiting,
        CardState::Busy,
        CardState::Dead,
        CardState::Done,
        CardState::Unknown,
    ];
    let cards: Vec<Card> = states
        .iter()
        .enumerate()
        .map(|(at, state)| card(&format!("agent-{at}"), *state))
        .collect();
    let mut many = worktree("many", pushed(3, 1));
    many.facts.lines = GitAnswer::known((12, 4), at(1_000));
    many.facts.changed = GitAnswer::known(1, at(1_000));
    many.cards = cards.iter().map(|card| card.id.clone()).collect();
    let mut five = worktree("five", local());
    five.cards = many.cards[..5].to_vec();
    let mut scene = Scene::with(
        vec![(many, Some(no_pr())), (five, Some(no_pr()))],
        cards,
        true,
    );
    let open = Scene::with(Vec::new(), Vec::new(), true);
    let open_tracking = open.tracking;
    for tier in TIERS {
        let ui = ui_in(tier);
        for width in WIDTHS {
            let context = format!("{} at {width}", tier.key());
            let list = list_width(width);
            let x = columns(width).glyphs;
            scene.tracking = open_tracking.clone();
            let opened = frame(width, &scene.view(), &ui);
            scene.tracking = folding(&["many", "five"]);
            let folded = frame(width, &scene.view(), &ui);
            for (short, drawn) in [("many", &states[..]), ("five", &states[..5])] {
                let (yo, yf) = (
                    row_of(&opened, width, tier, short),
                    row_of(&folded, width, tier, short),
                );
                assert_eq!(
                    cells_at(&folded, x, yf, AGENT_COLUMN),
                    column_text(drawn, tier),
                    "{context}: {short}'s glyphs, against the edge"
                );
                assert_eq!(
                    fg(&folded, x, yf),
                    agentlemancer_ui::theme::load::built_in().state_color(CardState::Waiting),
                    "{context}: {short}: the Waiting glyph first, in its colour"
                );
                assert_eq!(
                    cells_at(&opened, 2, yo, x - 2),
                    cells_at(&folded, 2, yf, x - 2),
                    "{context}: {short}'s name and other blocks stay"
                );
                assert_eq!(
                    (cells_at(&opened, 1, yo, 1), cells_at(&folded, 1, yf, 1)),
                    (
                        tier.structure(Structure::FoldOpen).to_owned(),
                        tier.structure(Structure::FoldClosed).to_owned()
                    ),
                    "{context}: {short}'s arrow"
                );
                assert_eq!(x + AGENT_COLUMN, list, "{context}: the block is the last");
            }
            let agent_row = |buffer: &Buffer, title: &str| {
                (0..HEIGHT).any(|y| {
                    line(buffer, y, list).contains(title) && cells_at(buffer, 0, y, 3) == "   "
                })
            };
            for card in 0..states.len() {
                let title = format!("agent-{card}");
                assert!(agent_row(&opened, &title), "{context}: {title}'s agent row");
                assert!(
                    !agent_row(&folded, &title),
                    "{context}: {title}'s agent row is folded away"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The ascii tier is 7-bit on screen (visual pass on slice 5)
// ---------------------------------------------------------------------------------------------

/// Every line of `buffer` holding a character outside 7-bit ASCII. The only exemption is R20's
/// truncation mark `…` inside the list column (`x < list`): the list's `render::truncate` reads
/// the default tier only, ruled backlog. Everywhere else — the detail pane, `i` — the selected
/// tier's own mark (ascii `~`) must be drawn.
fn non_ascii_lines(buffer: &Buffer, width: u16, list: u16) -> Vec<String> {
    (0..HEIGHT)
        .filter(|y| {
            (0..width).any(|x| {
                let symbol = buffer.cell((x, *y)).map_or(" ", |cell| cell.symbol());
                let listed_cut = x < list && symbol == "…";
                !symbol.is_ascii() && !listed_cut
            })
        })
        .map(|y| line(buffer, y, width))
        .collect()
}

/// The list column's width at frame `width`: the whole frame up to the list's cap, 92
/// (`ADR-0037` "No L"; EDITED Arc 18 slice 2: was `l_list_width` from 120).
fn list_width(width: u16) -> u16 {
    width.min(LIST_CAP)
}

#[test]
fn an_ascii_frame_draws_no_character_outside_seven_bit_in_the_list_the_detail_or_i() {
    let mut busy = worktree("busy", pushed(4, 2));
    busy.facts.lines = GitAnswer::known((120, 37), at(1_000));
    busy.facts.changed = GitAnswer::known(1, at(1_000));
    let agent = Card {
        pane: Some(VerifiedPane::for_test(PaneId::new(7), TickId::new(7))),
        // s456 F-3: an ASCII title longer than any detail pane, so the box's title is cut.
        title: format!("CLIPPED-{}", "x".repeat(60)),
        ..card("agent", CardState::Idle)
    };
    let agent_id = agent.id.clone();
    busy.cards = vec![agent.id.clone()];
    let answer = pr(57, |pull| {
        pull.checks = rollup(RollupState::Failure, 3, 2, 0, 5);
        pull.review = ReviewState::ChangesRequested;
    });
    let mut scene = Scene::with(
        vec![
            (busy, Some(answer)),
            (worktree("local", local()), Some(no_pr())),
        ],
        vec![agent],
        true,
    );
    // The agent's pane was read just now, within the accepted tick: L draws its preview.
    scene.cockpit.accepted_at = Some(at(2_900));
    scene.cockpit.preview = Some(PreviewReading::Read(PanePreview {
        card: agent_id.clone(),
        pane: PaneId::new(7),
        read_at: at(2_500),
        rows: vec![InertText::from_untrusted("$ cargo test")],
    }));
    let view = scene.view();
    let mut found = Vec::new();
    // EDITED (Arc 18 slice 2, ADR-0037 "No L"): 105 and 124 draw the pane's short form, 132 the
    // curated detail at the 37 inner cells L had at 120 (was [92, 120, 187]).
    for width in [92, 105, 124, 132, 187] {
        let mut ui = ui_in(GlyphTier::Ascii);
        ui.select(Selection::Chamber(chamber_id("busy")));
        let list = frame(width, &view, &ui);
        found.extend(
            non_ascii_lines(&list, width, list_width(width))
                .into_iter()
                .map(|text| format!("{width}, list and detail: {text}")),
        );
        let outcome = handle_key(
            KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
            &mut ui,
            &view,
        );
        assert_eq!(outcome, KeyOutcome::Handled, "`i` opens the overlay");
        let info = frame(width, &view, &ui);
        found.extend(
            non_ascii_lines(&info, width, 0)
                .into_iter()
                .map(|text| format!("{width}, i: {text}")),
        );
    }
    // An agent selected beside the pane: its short form (105, 124), then its curated detail with
    // the preview's rule and header. At 132 the detail pane's text is 37 cells: the long title on
    // the border and the 38-cell rule are both cut.
    for width in [105, 124, 132, 187] {
        let mut ui = ui_in(GlyphTier::Ascii);
        ui.select(Selection::Card(agent_id.clone()));
        let agent_frame = frame(width, &view, &ui);
        let drawn: Vec<String> = (0..HEIGHT).map(|y| line(&agent_frame, y, width)).collect();
        assert_eq!(
            drawn.iter().any(|text| text.contains("Preview - pane 7")),
            width >= 125,
            "test setup: the agent's preview is drawn at {width} only in the facts form:\n{}",
            drawn.join("\n")
        );
        if width == 132 {
            let detail = |needle: &str| {
                drawn
                    .iter()
                    .find(|text| text.contains(needle))
                    .map(|text| text.chars().skip(usize::from(list_width(width))).collect())
                    .unwrap_or_default()
            };
            let title: String = detail("CLIPPED-");
            assert!(
                title.trim_end().ends_with("~+"),
                "the boxed title is cut with the ascii mark before the corner: {title:?}"
            );
            let rule: String = detail("Preview - pane 7");
            assert!(
                rule.trim_end().ends_with("~|"),
                "the preview rule is cut with the ascii mark before the border: {rule:?}"
            );
        }
        found.extend(
            non_ascii_lines(&agent_frame, width, list_width(width))
                .into_iter()
                .map(|text| format!("{width}, agent and preview: {text}")),
        );
    }
    assert!(
        found.is_empty(),
        "non-ASCII in the ascii tier:\n{}",
        found.join("\n")
    );
}

// ---------------------------------------------------------------------------------------------
// The anchoring rule (Arc 18, R2): every block against the right edge
// ---------------------------------------------------------------------------------------------

/// One worktree `short` with every block drawn when `facts` is set — ahead 3 and behind 1,
/// `+12 −4` — else in sync with no lines; always a changed file, one Busy agent and the mixed
/// PR's cells.
fn every_block(short: &str, facts: bool) -> Scene {
    let mut row = worktree(short, pushed(if facts { 3 } else { 0 }, u32::from(facts)));
    if facts {
        row.facts.lines = GitAnswer::known((12, 4), at(1_000));
    }
    row.facts.changed = GitAnswer::known(1, at(1_000));
    let agent = card("agent", CardState::Busy);
    row.cards = vec![agent.id.clone()];
    let (_, answer) = mixed();
    Scene::with(vec![(row, answer)], vec![agent], true)
}

/// The cells `short`'s worktree row draws, as text, packed or `spaced`.
fn cells_text(scene: &Scene, short: &str, spaced: bool, tier: GlyphTier) -> String {
    cell_spans(scene.cells(short), spaced, &design(tier))
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

#[test]
fn a_worktree_rows_blocks_keep_their_distance_from_the_right_edge_in_every_tier() {
    // The glyph block is the last 5 cells (blank on an open worktree —
    // EDITED Arc 18 slice 3: was Busy's glyph), `✎` the 3 before them, the cells the 3 (S) or
    // 5 (M) before those; M adds `+x −y` (16) and `↑a ↓b` (10) to their left. The name, at the
    // lead, takes the rest.
    let scene = every_block("blocks", true);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let (up, down, minus) = (
            tier.mark(Mark::Ahead),
            tier.mark(Mark::Behind),
            tier.mark(Mark::Minus),
        );
        let pencil = tier.structure(Structure::Dirty);
        let linked = tier.structure(Structure::ChamberLinked);
        for width in WIDTHS {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width} (list {list})", tier.key());
            let y = row_of(&buffer, width, tier, "blocks");
            let edge = |distance: u16, len: u16| cells_at(&buffer, list - distance, y, len);
            assert_eq!(
                cells_at(&buffer, 3, y, 9),
                format!("{linked} blocks "),
                "{context}"
            );
            assert_eq!(edge(5, 5), "     ", "{context}: the glyph block, open");
            assert_eq!(edge(8, 3), format!(" {pencil} "), "{context}: `✎`");
            if width < 80 {
                assert_eq!(
                    edge(11, 3),
                    cells_text(&scene, "blocks", false, tier),
                    "{context}: the cells, packed"
                );
            } else {
                assert_eq!(
                    edge(13, 5),
                    cells_text(&scene, "blocks", true, tier),
                    "{context}: the cells, spaced"
                );
                assert_eq!(
                    edge(29, 16),
                    format!("{:<16}", format!("+12 {minus}4")),
                    "{context}: `+x −y`"
                );
                assert_eq!(
                    edge(39, 10),
                    format!("{:<10}", format!("{up}3 {down}1")),
                    "{context}: `↑a ↓b`"
                );
            }
            if tier == GlyphTier::Ascii {
                assert!(
                    line(&buffer, y, list).is_ascii(),
                    "{context}: 7-bit: {:?}",
                    line(&buffer, y, list)
                );
            }
        }
    }
}

#[test]
fn from_79_to_80_a_worktree_row_moves_only_its_cells_left_edge() {
    // Q3: at the cut only the cells' spacing moves (3 packed → 5 spaced); `✎` and the
    // glyphs keep their distance from the edge and the lead its place. This worktree is in sync
    // with no lines, so M's added columns are blank.
    let scene = every_block("cut", false);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let (s, m) = (frame(79, &view, &ui), frame(80, &view, &ui));
        let (ys, ym) = (row_of(&s, 79, tier, "cut"), row_of(&m, 80, tier, "cut"));
        let context = format!(
            "{}:\n{:?}\n{:?}",
            tier.key(),
            line(&s, ys, 79),
            line(&m, ym, 80)
        );
        assert_eq!(
            cells_at(&s, 0, ys, 10),
            cells_at(&m, 0, ym, 10),
            "{context}"
        );
        let moved: Vec<u16> = (1..=60)
            .filter(|distance| {
                cells_at(&s, 79 - distance, ys, 1) != cells_at(&m, 80 - distance, ym, 1)
            })
            .collect();
        assert!(
            !moved.is_empty() && moved.iter().all(|distance| (9..=13).contains(distance)),
            "{context}: only the cells' cells differ, at {moved:?} from the edge"
        );
    }
}

#[test]
fn a_long_worktree_name_is_cut_only_where_the_blocks_begin_at_80_and_whole_at_92() {
    // s1-anchor review F-3 (Arc 18, R2: the name has no cap; it takes what the right-anchored
    // blocks leave). Two worktrees whose short names, longer than the old 28-cell cap, differ only
    // in their tails: at 80 each is cut with the tier's truncation mark in the name column's last
    // drawn cell, one blank before the blocks; at 92 each is drawn whole, its distinguishing tail
    // included. The blocks keep their distance from the right edge at both.
    let shorts = [
        "flow-layout-anchoring-and-reveal-sweep-a1",
        "flow-layout-anchoring-and-reveal-sweep-b2",
    ];
    let rows = shorts.map(|short| {
        let mut row = worktree(short, pushed(3, 1));
        row.facts.lines = GitAnswer::known((12, 4), at(1_000));
        row.facts.changed = GitAnswer::known(1, at(1_000));
        let (_, answer) = mixed();
        (row, answer)
    });
    let scene = Scene::with(rows.into(), Vec::new(), true);
    let view = scene.view();
    for tier in TIERS {
        let ui = ui_in(tier);
        let linked = tier.structure(Structure::ChamberLinked);
        let mark = tier.structure(Structure::Truncate);
        let (up, down, minus) = (
            tier.mark(Mark::Ahead),
            tier.mark(Mark::Behind),
            tier.mark(Mark::Minus),
        );
        let pencil = tier.structure(Structure::Dirty);
        for width in [80_u16, 92] {
            let buffer = frame(width, &view, &ui);
            let list = list_width(width);
            let context = format!("{} at {width}", tier.key());
            let lead = format!("{linked} flow-layout");
            let ys: Vec<u16> = (0..HEIGHT)
                .filter(|y| cells_at(&buffer, 3, *y, 13) == lead)
                .collect();
            assert_eq!(ys.len(), 2, "{context}: both rows are drawn");
            // The first block, `↑a ↓b`, begins 39 cells from the edge; the name column ends one
            // blank before it.
            let blocks = list - 39;
            for (short, y) in shorts.iter().zip(&ys) {
                let name = format!("{linked} {short}");
                let drawn = cells_at(&buffer, 3, *y, blocks - 3);
                if width == 80 {
                    let kept: String = name.chars().take(usize::from(blocks - 3 - 2)).collect();
                    assert_eq!(
                        drawn,
                        format!("{kept}{mark} "),
                        "{context}: {short} cut with the mark, then the column's blank"
                    );
                    assert!(
                        name.chars().count() > 28 + 2,
                        "test setup: longer than the old cap"
                    );
                } else {
                    assert_eq!(
                        drawn.trim_end(),
                        name,
                        "{context}: whole, its distinguishing tail included"
                    );
                }
                let edge = |distance: u16, len: u16| cells_at(&buffer, list - distance, *y, len);
                assert_eq!(
                    edge(39, 10),
                    format!("{:<10}", format!("{up}3 {down}1")),
                    "{context}: `↑a ↓b`"
                );
                assert_eq!(
                    edge(29, 16),
                    format!("{:<16}", format!("+12 {minus}4")),
                    "{context}: `+x −y`"
                );
                assert_eq!(
                    edge(13, 5),
                    cells_text(&scene, short, true, tier),
                    "{context}: the cells, spaced"
                );
                assert_eq!(edge(8, 3), format!(" {pencil} "), "{context}: `✎`");
            }
        }
    }
}

#[test]
fn a_resize_sweep_moves_no_worktree_row_block_but_the_cells_at_80() {
    // Slice 1's boundary sweep: 62 to 138 columns, every block read from the list's
    // right edge stays where it is within S and within M; only the name's width follows.
    let scene = every_block("sweep", true);
    let view = scene.view();
    let tier = GlyphTier::Unicode;
    let ui = ui_in(tier);
    for width in 62..=138 {
        let buffer = frame(width, &view, &ui);
        let list = list_width(width);
        let context = format!("at {width} (list {list})");
        let y = row_of(&buffer, width, tier, "sweep");
        let edge = |distance: u16, len: u16| cells_at(&buffer, list - distance, y, len);
        // EDITED (Arc 18 slice 3): the glyph block is blank on an open worktree.
        assert_eq!(edge(8, 8), " ✎      ", "{context}: `✎` and the glyph block");
        if width < 80 {
            assert_eq!(
                edge(11, 3),
                cells_text(&scene, "sweep", false, tier),
                "{context}"
            );
        } else {
            assert_eq!(
                edge(13, 5),
                cells_text(&scene, "sweep", true, tier),
                "{context}"
            );
            assert_eq!(edge(29, 6), "+12 −4", "{context}");
            assert_eq!(edge(39, 5), "↑3 ↓1", "{context}");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Arc 21 slice 1, #7 (W7.1–W7.3): a proven-merged
// worktree's lines slot reads `merged` — the row from 80 columns and the worktree detail — while
// `i` keeps the raw `+x −y`.
// ---------------------------------------------------------------------------------------------

mod merged_reads_merged {
    use super::*;
    use agentlemancer_core::git_facts::MergeState;

    /// A commit that is not the listed `HEAD` of any row here.
    const OTHER: &str = "2222222222222222222222222222222222222222";

    fn other() -> Oid {
        match Oid::parse(OTHER) {
            Some(oid) => oid,
            None => panic!("{OTHER} is a full id"),
        }
    }

    /// One worktree `short` whose merge fact is `merge` and whose branch changed `lines`.
    fn row(short: &str, merge: GitAnswer<MergeState>, lines: (u32, u32)) -> Chamber {
        let mut chamber = worktree(short, pushed(0, 0));
        chamber.facts.merge = merge;
        chamber.facts.lines = GitAnswer::known(lines, at(1_000));
        chamber
    }

    fn known(state: MergeState) -> GitAnswer<MergeState> {
        GitAnswer::known(state, at(1_000))
    }

    fn merged_pr_at(head: Oid) -> PrAnswer {
        pr(41, |pull| {
            pull.state = merged();
            pull.head_oid = Some(head);
        })
    }

    /// Every merge state × PR answer of W7.2, each with its own counts, and whether it is
    /// proven merged.
    fn matrix() -> Vec<(Chamber, Option<PrAnswer>, bool)> {
        vec![
            // Proven by git: a squash merge (Landed) and a true merge (Merged).
            (
                row("landed", known(MergeState::Landed { files: 2 }), (12, 4)),
                Some(no_pr()),
                true,
            ),
            (row("truly", known(MergeState::Merged), (7, 1)), None, true),
            // Proven by GitHub alone: merged with its head at the sampled tip, git still Unmerged.
            (
                row("prtip", known(MergeState::Unmerged), (5, 2)),
                Some(merged_pr_at(oid())),
                true,
            ),
            // Never proven: a PR merged at another head, open, draft, closed unmerged.
            (
                row("wronghead", known(MergeState::Unmerged), (3, 1)),
                Some(merged_pr_at(other())),
                false,
            ),
            (
                row("open", known(MergeState::Unmerged), (4, 3)),
                Some(pr(42, |_| {})),
                false,
            ),
            (
                row("draft", known(MergeState::Unmerged), (6, 5)),
                Some(pr(43, |pull| pull.draft = true)),
                false,
            ),
            (
                row("closed", known(MergeState::Unmerged), (8, 2)),
                Some(pr(44, |pull| pull.state = PrState::Closed)),
                false,
            ),
            // Never proven by git: partly landed, unmerged, unknown, not asked.
            (
                row(
                    "partly",
                    known(MergeState::PartlyLanded { landed: 1, of: 3 }),
                    (9, 9),
                ),
                Some(no_pr()),
                false,
            ),
            (
                row("pending", known(MergeState::Unmerged), (11, 1)),
                Some(no_pr()),
                false,
            ),
            (
                row(
                    "unknown",
                    GitAnswer::Unknown(failure("merge-base failed")),
                    (13, 3),
                ),
                Some(no_pr()),
                false,
            ),
            (row("unasked", GitAnswer::NotAsked, (14, 6)), None, false),
        ]
    }

    fn scene() -> Scene {
        Scene::new(
            matrix()
                .into_iter()
                .map(|(chamber, answer, _)| (chamber, answer))
                .collect(),
        )
    }

    /// `+a −r` padded to the 16-cell lines column, in `tier`'s minus.
    fn counts(tier: GlyphTier, (added, removed): (u32, u32)) -> String {
        format!(
            "{:<16}",
            format!("+{added} {}{removed}", tier.mark(Mark::Minus))
        )
    }

    #[test]
    fn w7_1_w7_2_the_lines_column_reads_merged_only_for_a_proven_merge_in_every_tier_and_cut() {
        let scene = scene();
        let view = scene.view();
        let cases = matrix();
        for tier in TIERS {
            let ui = ui_in(tier);
            let theme = ui.design().theme();
            for width in WIDTHS {
                let buffer = frame(width, &view, &ui);
                let at = columns(width);
                for (chamber, _, proven) in &cases {
                    let context = format!("{} at {width}, {}", tier.key(), chamber.short);
                    let y = row_of(&buffer, width, tier, &chamber.short);
                    let drawn = line(&buffer, y, width);
                    let GitAnswer::Known { value: lines, .. } = chamber.facts.lines else {
                        panic!("test setup: {context} has lines");
                    };
                    match at.lines {
                        Some(column) => {
                            let slot = cells_at(&buffer, column, y, 16);
                            if *proven {
                                assert_eq!(slot, format!("{:<16}", "merged"), "{context}");
                                assert_eq!(
                                    fg(&buffer, column, y),
                                    theme.color(RoleName::StateIdle),
                                    "{context}: the `+` count's role"
                                );
                            } else {
                                assert_eq!(slot, counts(tier, lines), "{context}");
                            }
                            // The blocks around the slot are where they were (R2): a clean row's
                            // dirty block against the right edge.
                            assert_eq!(
                                cells_at(&buffer, at.dirty, y, 3),
                                "   ",
                                "{context}: a clean row's dirty block"
                            );
                        }
                        None => {
                            assert!(
                                !drawn.contains("merged")
                                    && !drawn.contains(&format!("+{}", lines.0)),
                                "{context}: S has no lines word: {drawn:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn w7_2_a_moved_tip_drops_a_pr_only_proof_at_once_and_a_git_proof_needs_no_pr() {
        // The listed `HEAD` moved past the PR's head (work added after the merge): the PR proves
        // nothing about this tip and the count comes back. A git proof stands beside a PR merged
        // at another head.
        let mut moved = row("moved", known(MergeState::Unmerged), (5, 2));
        moved.head = GitAnswer::known(Some(other()), at(1_000));
        let landed = row("gitproof", known(MergeState::Landed { files: 1 }), (2, 0));
        let scene = Scene::new(vec![
            (moved, Some(merged_pr_at(oid()))),
            (landed, Some(merged_pr_at(other()))),
        ]);
        let view = scene.view();
        let tier = GlyphTier::Unicode;
        let ui = ui_in(tier);
        for width in [80, 92, 187] {
            let buffer = frame(width, &view, &ui);
            let Some(column) = columns(width).lines else {
                panic!("M at {width}");
            };
            let y = row_of(&buffer, width, tier, "moved");
            assert_eq!(
                cells_at(&buffer, column, y, 16),
                counts(tier, (5, 2)),
                "{width}"
            );
            let y = row_of(&buffer, width, tier, "gitproof");
            assert_eq!(
                cells_at(&buffer, column, y, 16),
                format!("{:<16}", "merged"),
                "{width}"
            );
        }
    }

    /// Whether `text` (a detail pane line, its border cut off) is the `lines` fact's row.
    fn is_lines_row(text: &str) -> bool {
        text.trim_start_matches(|c: char| c.is_whitespace() || c == '│' || c == '|')
            .starts_with("lines")
    }

    #[test]
    fn w7_1_the_worktree_detail_reads_merged_and_i_keeps_the_raw_count() {
        let scene = scene();
        let view = scene.view();
        for (chamber, _, proven) in matrix() {
            let GitAnswer::Known {
                value: (added, removed),
                ..
            } = chamber.facts.lines
            else {
                panic!("test setup: lines");
            };
            // `i`: the shipped raw label and its count, in every case.
            let info = agentlemancer_ui::render::info_lines(&view, Glyphs::default(), &chamber.id);
            let raw = format!("lines: +{added} −{removed}");
            assert!(
                info.iter().any(|text| text.starts_with(&raw)),
                "{}: `i` keeps {raw:?}:\n{}",
                chamber.short,
                info.join("\n")
            );
            assert!(
                !info
                    .iter()
                    .any(|text| text.starts_with("lines") && text.contains("merged")),
                "{}: `i`'s lines line stays raw",
                chamber.short
            );
            // The detail pane, the short form from 105 and the curated detail from 125.
            for width in [125, 187] {
                let mut ui = ui_in(GlyphTier::Unicode);
                ui.select(Selection::Chamber(chamber.id.clone()));
                let buffer = frame(width, &view, &ui);
                let list = usize::from(list_width(width));
                let pane: Vec<String> = (0..HEIGHT)
                    .map(|y| line(&buffer, y, width).chars().skip(list).collect())
                    .collect();
                let Some(lines_row) = pane.iter().find(|text| is_lines_row(text)) else {
                    panic!(
                        "{} at {width}: a lines row:\n{}",
                        chamber.short,
                        pane.join("\n")
                    );
                };
                let count = format!("+{added}");
                if proven {
                    assert!(
                        lines_row.contains("merged") && !lines_row.contains(&count),
                        "{} at {width}: {lines_row:?}",
                        chamber.short
                    );
                } else {
                    assert!(
                        lines_row.contains(&count) && !lines_row.contains("merged"),
                        "{} at {width}: {lines_row:?}",
                        chamber.short
                    );
                }
            }
        }
    }

    #[test]
    fn w7_3_merged_is_seven_bit_in_ascii_and_the_same_word_in_every_tier() {
        let scene = scene();
        let view = scene.view();
        for width in [80, 92, 187] {
            let ui = ui_in(GlyphTier::Ascii);
            let buffer = frame(width, &view, &ui);
            let y = row_of(&buffer, width, GlyphTier::Ascii, "landed");
            assert!(
                line(&buffer, y, width).contains("merged"),
                "ascii at {width}"
            );
            assert!(
                non_ascii_lines(&buffer, width, list_width(width)).is_empty(),
                "ascii at {width}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Arc 21 slice 1, #7 — the boundaries W7.2 and W7.3 name and `merged_reads_merged` does not walk
// (design critic round 2, D7): every merge state × every PR answer × every sampled-tip answer, each
// lines answer, a proof the lane kept for hours, and the slot in both presentations, every tier,
// with and without colour, at the M cuts and at short heights. The expectations come from the
// oracle `proven` below — #7's rule written out from the facts, never the production helper.
// ---------------------------------------------------------------------------------------------

mod merged_boundaries {
    use super::*;
    use agentlemancer_core::git_facts::MergeState;
    use agentlemancer_core::github::PrInapplicable;
    use agentlemancer_ui::ThemeMode;

    const OTHER: &str = "2222222222222222222222222222222222222222";

    fn other() -> Oid {
        match Oid::parse(OTHER) {
            Some(oid) => oid,
            None => panic!("{OTHER} is a full id"),
        }
    }

    fn known(state: MergeState) -> GitAnswer<MergeState> {
        GitAnswer::known(state, at(1_000))
    }

    /// One probe row's inputs: its merge fact, the `gh` answer held for its branch (and whether
    /// `[github] pull_requests` is on), the listed `HEAD` the pull request is compared with, and its
    /// lines fact.
    #[derive(Clone)]
    struct Case {
        merge: GitAnswer<MergeState>,
        pr: Option<PrAnswer>,
        lookups: bool,
        tip: GitAnswer<Option<Oid>>,
        lines: GitAnswer<(u32, u32)>,
    }

    impl Case {
        fn new(merge: GitAnswer<MergeState>, pr: Option<PrAnswer>) -> Self {
            Self {
                merge,
                pr,
                lookups: true,
                tip: GitAnswer::known(Some(oid()), at(1_000)),
                lines: GitAnswer::known((12, 4), at(1_000)),
            }
        }

        fn chamber(&self, short: &str) -> Chamber {
            let mut chamber = worktree(short, pushed(0, 0));
            chamber.facts.merge = self.merge.clone();
            chamber.facts.lines = self.lines.clone();
            chamber.head = self.tip.clone();
            chamber
        }

        fn scene(&self) -> Scene {
            Scene::with(
                vec![(self.chamber("probe"), self.pr.clone())],
                Vec::new(),
                self.lookups,
            )
        }

        /// The same row with nothing that could prove a merge: today's drawing of its lines.
        fn baseline(&self) -> Self {
            Self {
                merge: GitAnswer::NotAsked,
                pr: None,
                ..self.clone()
            }
        }
    }

    /// #7 written out from the facts: git's `Merged` or `Landed`, or a matched PR that is
    /// merged with its head equal to the sampled tip — nothing else, and nothing when `gh` is off.
    fn proven(case: &Case) -> bool {
        let git = matches!(
            case.merge,
            GitAnswer::Known {
                value: MergeState::Merged | MergeState::Landed { .. },
                ..
            }
        );
        let pull_request = case.lookups
            && match &case.pr {
                Some(PrAnswer::Known {
                    value: PrFacts::PullRequest(pull),
                    ..
                }) => match (&pull.state, &pull.head_oid, &case.tip) {
                    (
                        PrState::Merged { .. },
                        Some(head),
                        GitAnswer::Known {
                            value: Some(tip), ..
                        },
                    ) => head == tip,
                    _ => false,
                },
                _ => false,
            };
        git || pull_request
    }

    fn merges() -> Vec<GitAnswer<MergeState>> {
        vec![
            known(MergeState::Merged),
            known(MergeState::Landed { files: 0 }),
            known(MergeState::Landed { files: 3 }),
            known(MergeState::PartlyLanded { landed: 1, of: 3 }),
            known(MergeState::Unmerged),
            known(MergeState::Empty),
            GitAnswer::Unknown(failure("merge-base failed")),
            GitAnswer::NotAsked,
            GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            GitAnswer::NotApplicable(Inapplicable::Unborn),
        ]
    }

    /// The `gh` answers: (name, answer held, `[github] pull_requests`).
    fn pull_requests() -> Vec<(&'static str, Option<PrAnswer>, bool)> {
        let merged_at = |head: Option<Oid>| {
            pr(41, |pull| {
                pull.state = merged();
                pull.head_oid = head;
            })
        };
        vec![
            ("not asked yet", None, true),
            ("explicit not asked", Some(PrAnswer::NotAsked), true),
            ("gh off", Some(merged_at(Some(oid()))), false),
            (
                "gh unknown",
                Some(PrAnswer::Unknown(GhUnknown::NotLoggedIn)),
                true,
            ),
            (
                "no branch to ask about",
                Some(PrAnswer::NotApplicable(PrInapplicable::Detached)),
                true,
            ),
            ("no pull request", Some(no_pr()), true),
            ("open", Some(pr(42, |_| {})), true),
            ("draft", Some(pr(43, |pull| pull.draft = true)), true),
            (
                "closed unmerged",
                Some(pr(44, |pull| pull.state = PrState::Closed)),
                true,
            ),
            ("merged at the tip", Some(merged_at(Some(oid()))), true),
            ("merged, head unread", Some(merged_at(None)), true),
            (
                "merged at another head",
                Some(merged_at(Some(other()))),
                true,
            ),
        ]
    }

    /// The listed `HEAD`'s answers: known, unborn-looking, unknown, not asked.
    fn tips() -> Vec<GitAnswer<Option<Oid>>> {
        vec![
            GitAnswer::known(Some(oid()), at(1_000)),
            GitAnswer::known(None, at(1_000)),
            GitAnswer::Unknown(failure("rev-parse failed")),
            GitAnswer::NotAsked,
        ]
    }

    fn lines_answers() -> Vec<GitAnswer<(u32, u32)>> {
        vec![
            GitAnswer::known((0, 0), at(1_000)),
            GitAnswer::known((12, 4), at(1_000)),
            GitAnswer::Unknown(failure("diff failed")),
            GitAnswer::NotAsked,
            GitAnswer::NotApplicable(Inapplicable::IsTheBase),
        ]
    }

    fn frame_in(width: u16, height: u16, view: &UiView<'_>, ui: &UiState) -> Buffer {
        let mut terminal = match Terminal::new(TestBackend::new(width, height)) {
            Ok(terminal) => terminal,
            Err(error) => panic!("could not build a test terminal: {error}"),
        };
        if let Err(error) = terminal.draw(|frame| draw(frame, view, ui)) {
            panic!("draw failed: {error}");
        }
        terminal.backend().buffer().clone()
    }

    /// The line of `short`'s worktree row within `height` lines.
    fn row_in(buffer: &Buffer, width: u16, height: u16, tier: GlyphTier, short: &str) -> u16 {
        let wanted = format!("{} {short} ", tier.structure(Structure::ChamberLinked));
        let len = u16::try_from(wanted.chars().count()).unwrap_or(u16::MAX);
        match (0..height).find(|y| cells_at(buffer, 3, *y, len) == wanted) {
            Some(y) => y,
            None => panic!(
                "no row {wanted:?} in {height} lines:\n{}",
                (0..height)
                    .map(|y| line(buffer, y, width))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        }
    }

    /// `+a −r` padded to the 16-cell lines column.
    fn counts(tier: GlyphTier, (added, removed): (u32, u32)) -> String {
        format!(
            "{:<16}",
            format!("+{added} {}{removed}", tier.mark(Mark::Minus))
        )
    }

    /// The probe row's blocks at 92 columns: the lines slot and the blocks beside it.
    fn blocks(case: &Case, width: u16, height: u16, ui: &UiState) -> [String; 4] {
        let tier = ui.design().glyphs().tier();
        let scene = case.scene();
        let view = scene.view();
        let buffer = frame_in(width, height, &view, ui);
        let y = row_in(&buffer, width, height, tier, "probe");
        let at = columns(width);
        let Some(lines) = at.lines else {
            panic!("M draws a lines column at {width}");
        };
        let Some(track) = at.track else {
            panic!("M draws a track column at {width}");
        };
        [
            cells_at(&buffer, lines, y, 16),
            cells_at(&buffer, track, y, 10),
            cells_at(&buffer, at.dirty, y, 3),
            cells_at(&buffer, at.glyphs, y, 5),
        ]
    }

    #[test]
    fn w7_2_every_merge_state_pr_answer_and_sampled_tip_reads_merged_only_when_proven() {
        let ui = ui_in(GlyphTier::Unicode);
        let mut seen = (0_u32, 0_u32);
        for merge in merges() {
            for (name, answer, lookups) in pull_requests() {
                for tip in tips() {
                    let case = Case {
                        lookups,
                        tip,
                        ..Case::new(merge.clone(), answer.clone())
                    };
                    let context = format!("{merge:?} · {name} · {:?}", case.tip);
                    let drawn = blocks(&case, 92, 40, &ui);
                    let baseline = blocks(&case.baseline(), 92, 40, &ui);
                    if proven(&case) {
                        seen.0 += 1;
                        assert_eq!(drawn[0], format!("{:<16}", "merged"), "{context}");
                    } else {
                        seen.1 += 1;
                        assert_eq!(
                            drawn[0], baseline[0],
                            "{context}: an unproven row keeps today's slot"
                        );
                        assert!(!drawn[0].contains("merged"), "{context}");
                    }
                    // The blocks beside the slot never move or clip (R2, the right-anchored rule).
                    assert_eq!(drawn[1..], baseline[1..], "{context}");
                }
            }
        }
        assert!(
            seen.0 >= 40 && seen.1 >= 300 && seen.0 + seen.1 == 480,
            "the matrix is not vacuous: {seen:?}"
        );
    }

    #[test]
    fn w7_2_w7_3_a_proven_row_says_merged_whatever_its_lines_and_an_unproven_keeps_every_lines_answer()
     {
        let proofs = [
            Case::new(known(MergeState::Merged), Some(no_pr())),
            Case::new(known(MergeState::Landed { files: 2 }), None),
            Case::new(
                known(MergeState::Unmerged),
                Some(pr(41, |pull| {
                    pull.state = merged();
                    pull.head_oid = Some(oid());
                })),
            ),
        ];
        let unproven = [
            Case::new(known(MergeState::Unmerged), Some(no_pr())),
            Case::new(known(MergeState::Empty), None),
            Case::new(GitAnswer::NotAsked, None),
            Case::new(known(MergeState::PartlyLanded { landed: 1, of: 3 }), None),
        ];
        for tier in TIERS {
            let ui = ui_in(tier);
            for width in WIDTHS {
                for lines in lines_answers() {
                    for (cases, merged_word) in [(&proofs[..], true), (&unproven[..], false)] {
                        for case in cases {
                            let case = Case {
                                lines: lines.clone(),
                                ..case.clone()
                            };
                            let context = format!(
                                "{} at {width}: {:?} with lines {:?}",
                                tier.key(),
                                case.merge,
                                case.lines
                            );
                            if width < 80 {
                                // S has no lines column and no `merged` word.
                                let scene = case.scene();
                                let view = scene.view();
                                let buffer = frame(width, &view, &ui);
                                let y = row_of(&buffer, width, tier, "probe");
                                assert!(!line(&buffer, y, width).contains("merged"), "{context}");
                                continue;
                            }
                            let drawn = blocks(&case, width, HEIGHT, &ui);
                            if merged_word {
                                assert_eq!(drawn[0], format!("{:<16}", "merged"), "{context}");
                            } else {
                                let baseline = blocks(&case.baseline(), width, HEIGHT, &ui);
                                assert_eq!(drawn, baseline, "{context}");
                            }
                        }
                    }
                }
            }
        }
        // The raw count is still the slot's word for an unproven row that has one.
        let ui = ui_in(GlyphTier::Unicode);
        let case = Case::new(known(MergeState::Unmerged), Some(no_pr()));
        assert_eq!(
            blocks(&case, 92, 40, &ui)[0],
            counts(GlyphTier::Unicode, (12, 4))
        );
    }

    /// The slot in `mode`, `tier`, with or without colour, at `width` × `height`: a landed row and
    /// an unmerged one drawn together.
    #[test]
    fn w7_3_the_slot_reads_merged_in_both_presentations_every_tier_without_colour_and_at_short_heights()
     {
        let landed = Case::new(known(MergeState::Landed { files: 2 }), Some(no_pr()));
        let wip = Case {
            lines: GitAnswer::known((7, 3), at(1_000)),
            ..Case::new(known(MergeState::Unmerged), Some(no_pr()))
        };
        let scene = Scene::new(vec![
            (landed.chamber("landed"), Some(no_pr())),
            (wip.chamber("wip"), Some(no_pr())),
        ]);
        let view = scene.view();
        for mode in [ThemeMode::Plain, ThemeMode::Immersive] {
            for tier in TIERS {
                for monochrome in [false, true] {
                    let mut ui = ui_in(tier);
                    ui.set_mode(mode);
                    ui.set_monochrome(monochrome);
                    let theme = ui.design().theme();
                    for height in [40_u16, 16, 10] {
                        for width in [80_u16, 92, 104] {
                            let context = format!(
                                "{mode:?} {} mono {monochrome} {width}x{height}",
                                tier.key()
                            );
                            let buffer = frame_in(width, height, &view, &ui);
                            let at = columns(width);
                            let Some(column) = at.lines else {
                                panic!("M at {width}");
                            };
                            let y = row_in(&buffer, width, height, tier, "landed");
                            assert_eq!(
                                cells_at(&buffer, column, y, 16),
                                format!("{:<16}", "merged"),
                                "{context}"
                            );
                            if !monochrome {
                                assert_eq!(
                                    fg(&buffer, column, y),
                                    theme.color(RoleName::StateIdle),
                                    "{context}: the `+` count's role"
                                );
                            }
                            let y = row_in(&buffer, width, height, tier, "wip");
                            assert_eq!(
                                cells_at(&buffer, column, y, 16),
                                counts(tier, (7, 3)),
                                "{context}"
                            );
                            if tier == GlyphTier::Ascii {
                                assert!(
                                    non_ascii_lines(&buffer, width, list_width(width)).is_empty(),
                                    "{context}: 7-bit"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// Whether `text` (a detail pane line, its border cut off) is the `lines` fact's row.
    fn is_lines_row(text: &str) -> bool {
        text.trim_start_matches(|c: char| c.is_whitespace() || c == '│' || c == '|')
            .starts_with("lines")
    }

    /// The detail pane's `lines` row for the selected worktree, in `mode`.
    fn detail_lines_row(view: &UiView<'_>, ui: &mut UiState, id: &ChamberId, width: u16) -> String {
        ui.select(Selection::Chamber(id.clone()));
        let buffer = frame(width, view, ui);
        let list = usize::from(list_width(width));
        let pane: Vec<String> = (0..HEIGHT)
            .map(|y| line(&buffer, y, width).chars().skip(list).collect())
            .collect();
        match pane.iter().find(|text| is_lines_row(text)) {
            Some(row) => row.clone(),
            None => panic!("a lines row at {width}:\n{}", pane.join("\n")),
        }
    }

    #[test]
    fn w7_1_w7_3_the_worktree_detail_reads_merged_in_both_presentations_tiers_and_without_colour() {
        let landed = Case::new(known(MergeState::Merged), None);
        let scene = Scene::new(vec![
            (landed.chamber("landed"), None),
            (
                Case::new(known(MergeState::Unmerged), None).chamber("wip"),
                None,
            ),
        ]);
        let view = scene.view();
        for mode in [ThemeMode::Plain, ThemeMode::Immersive] {
            for tier in TIERS {
                for monochrome in [false, true] {
                    for width in [125_u16, 187] {
                        let mut ui = ui_in(tier);
                        ui.set_mode(mode);
                        ui.set_monochrome(monochrome);
                        let context =
                            format!("{mode:?} {} mono {monochrome} at {width}", tier.key());
                        let row = detail_lines_row(&view, &mut ui, &chamber_id("landed"), width);
                        assert!(
                            row.contains("merged") && !row.contains("+12"),
                            "{context}: {row:?}"
                        );
                        let row = detail_lines_row(&view, &mut ui, &chamber_id("wip"), width);
                        assert!(
                            row.contains("+12") && !row.contains("merged"),
                            "{context}: {row:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn w7_2_a_proof_kept_for_hours_reads_merged_with_no_age_and_a_count_keeps_none() {
        // Existing kept-answer behaviour (ADR-0035's bugfix-2 addendum): the lines slot never draws
        // an age, whatever the answer's learned time; `merged` follows it, in the row and the detail.
        let landed = Case::new(known(MergeState::Landed { files: 2 }), Some(no_pr()));
        let wip = Case {
            lines: GitAnswer::known((5, 2), at(1_000)),
            ..Case::new(known(MergeState::Unmerged), Some(no_pr()))
        };
        let scene = Scene::new(vec![
            (landed.chamber("landed"), Some(no_pr())),
            (wip.chamber("wip"), Some(no_pr())),
        ]);
        let stale = UiView {
            now: Some(at(10_000_000)),
            ..scene.view()
        };
        let tier = GlyphTier::Unicode;
        for width in [92_u16, 187] {
            let mut ui = ui_in(tier);
            let buffer = frame(width, &stale, &ui);
            let Some(column) = columns(width).lines else {
                panic!("M at {width}");
            };
            let y = row_of(&buffer, width, tier, "landed");
            assert_eq!(
                cells_at(&buffer, column, y, 16),
                format!("{:<16}", "merged"),
                "{width}: no age beside merged"
            );
            let y = row_of(&buffer, width, tier, "wip");
            assert_eq!(
                cells_at(&buffer, column, y, 16),
                counts(tier, (5, 2)),
                "{width}: a count keeps no age either"
            );
            if width >= 125 {
                let row = detail_lines_row(&stale, &mut ui, &chamber_id("landed"), width);
                assert!(
                    row.contains("merged") && !row.contains(" ago"),
                    "{width}: {row:?}"
                );
                let row = detail_lines_row(&stale, &mut ui, &chamber_id("wip"), width);
                assert!(
                    row.contains("+5") && !row.contains(" ago"),
                    "{width}: {row:?}"
                );
            }
        }
    }
}
