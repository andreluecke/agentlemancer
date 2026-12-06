//! Arc 15 slice 2 (`ADR-0031`): Rule G — Crypts and Chambers, observed from git.
//!
//! Every test drives the public `reconcile` with a `TickSnapshot` whose `crypts` carry what the
//! gather observed, and reads only `Reconciled::derived` and the tracking it hands back.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{
    CardId, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind, CryptKindTag, HarnessKind,
    ListingProvenance, ListingState, Location, PaneId, SessionId, SessionListing, TabId, TickId,
    Timestamp, TrackingState, TrackingStateParts, TreeKind, WindowId, WorktreeBadge,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchFacts, BranchName, ChamberEntry, ChamberFacts,
    ChamberObservation, CommitSummary, CryptObservation, FolderPresence, GitAnswer, GitFailure,
    Inapplicable, Listing, MergeState, Oid, PushedRemote, RefName, RemoteName, Upstream,
};
use agentlemancer_core::lineage::{LineageCandidate, LineageFacts, LineageResolution, Presence};
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach, PaneObservation, Pid,
    ProcessObservation, SHADOWREALM_WORKSPACE, SessionSignal, SignalSource,
};
use agentlemancer_core::reconcile::{
    PortReach, Reconciled, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{ElapsedMillis, SampleReach};

const NOW: i64 = 1_700_000_000_000;
const PROJ: &str = "/w/proj";
const PROJ_FIX: &str = "/w/proj-fix";
const PROJ_OLD: &str = "/w/proj-old";
const NESTED: &str = "/w/proj/nested";
const SAMPLED: ElapsedMillis = ElapsedMillis::new(40);
const OID: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn oid() -> Oid {
    match Oid::parse(OID) {
        Some(oid) => oid,
        None => panic!("a full id"),
    }
}

fn path(text: &str) -> PathBuf {
    PathBuf::from(text)
}

fn entry(at: &str, branch: Option<&str>) -> ChamberEntry {
    ChamberEntry {
        path: path(at),
        head: Some(oid()),
        branch: branch.map(|name| BranchName::new(name.to_owned())),
        bare: false,
        locked: false,
        prunable: false,
    }
}

fn failure(found: &str) -> GitFailure {
    GitFailure {
        expected: "`git worktree list` to answer".to_owned(),
        found: found.to_owned(),
        at: ElapsedMillis::new(50),
    }
}

fn observed(folder: GitAnswer<FolderPresence>, created: Option<i64>) -> ChamberObservation {
    ChamberObservation {
        hidden_by_glob: false,
        folder,
        created: created.map_or(GitAnswer::NotAsked, |millis| {
            GitAnswer::known(Timestamp::new(millis), SAMPLED)
        }),
        facts: ChamberFacts::not_asked(),
    }
}

/// A repository observation of `PROJ` with `listing` and per-path observations.
fn project(listing: Listing, chambers: Vec<(&str, ChamberObservation)>) -> CryptObservation {
    CryptObservation {
        root: CryptId::new(path(PROJ)),
        listing,
        chambers: chambers
            .into_iter()
            .map(|(at, observation)| (ChamberId::new(path(at)), observation))
            .collect(),
        base: GitAnswer::known(
            BaseBranch {
                name: BranchName::new("main".to_owned()),
                tip: oid(),
                source: BaseSource::Main,
            },
            SAMPLED,
        ),
        branches: GitAnswer::known(BTreeMap::new(), SAMPLED),
    }
}

fn fresh(entries: Vec<ChamberEntry>) -> Listing {
    Listing::Fresh {
        entries,
        sampled: SAMPLED,
    }
}

fn main_checkout(folder: &str) -> RepoResolution {
    RepoResolution {
        folder: path(folder),
        outcome: RepoOutcome::Repository {
            root: path(PROJ),
            toplevel: path(PROJ),
            worktree: None,
        },
    }
}

fn linked(folder: &str, toplevel: &str) -> RepoResolution {
    RepoResolution {
        folder: path(folder),
        outcome: RepoOutcome::Repository {
            root: path(PROJ),
            toplevel: path(toplevel),
            worktree: Some(WorktreeBadge::from_untrusted("wt", "branch")),
        },
    }
}

/// One tick: Sessions with their folders (a pid makes a Session live), resolutions, panes and
/// observations.
#[derive(Default)]
struct World {
    sessions: Vec<(CardId, String, &'static str, Option<u32>)>,
    /// The tty a session's pid runs on, when it has one (Rule V's tty link to a pane).
    ttys: BTreeMap<u32, &'static str>,
    repos: Vec<RepoResolution>,
    crypts: Vec<CryptObservation>,
    panes: Vec<PaneObservation>,
    lineage: LineageResolution,
    home: Option<PathBuf>,
}

impl World {
    fn session(mut self, id: &CardId, title: &str, folder: &'static str, pid: Option<u32>) -> Self {
        self.sessions
            .push((id.clone(), title.to_owned(), folder, pid));
        self
    }

    fn snapshot(&self) -> TickSnapshot {
        let mut observation = HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(NOW),
            reach: HarnessReach::Read,
            sessions: Vec::new(),
            signals: Vec::new(),
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        };
        let mut processes = Vec::new();
        for (id, title, folder, pid) in &self.sessions {
            observation.sessions.push(SessionListing {
                id: id.clone(),
                title: title.clone(),
                title_is_derived: false,
                folder: path(folder),
                last_active: Some(Timestamp::new(NOW - 1_000)),
            });
            if let Some(pid) = pid {
                observation.signals.push(SessionSignal {
                    session: id.session.clone(),
                    source: SignalSource::StatusFile,
                    observed_at: Some(Timestamp::new(NOW - 1_000)),
                    evidence: Evidence::Process {
                        pid: Pid::new(*pid),
                    },
                });
                processes.push(ProcessObservation {
                    pid: Pid::new(*pid),
                    tty: self
                        .ttys
                        .get(pid)
                        .map(|tty| agentlemancer_core::ports::TtyName::new((*tty).to_owned())),
                    command: "claude".to_owned(),
                    args: "claude".to_owned(),
                    harness: Some(HarnessKind::ClaudeCode),
                    forwards_sessions: false,
                    names_session: None,
                });
            }
        }
        TickSnapshot {
            tick: TickId::new(3),
            now: Timestamp::new(NOW),
            panes: self.panes.clone(),
            panes_reach: PortReach::Read,
            processes,
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: vec![observation],
            repos: self.repos.clone(),
            spawns: Vec::new(),
            home: self.home.clone(),
            lineage: self.lineage.clone(),
            screens: Vec::new(),
            attended: Vec::new(),
            focus: agentlemancer_core::ports::FocusReading::NoClients,
            delivery_watermark: None,
            plain_folders: std::collections::BTreeMap::new(),
            crypts: self.crypts.clone(),
        }
    }

    fn run(&self, tracking: TrackingState) -> Reconciled {
        reconcile(
            &self.snapshot(),
            &FoldedEvents::new(),
            tracking,
            &RuleSet::new(Vec::new()),
        )
    }
}

#[derive(Default)]
struct Tracking {
    tracked: Vec<CardId>,
    buried: Vec<CardId>,
    group_order: Vec<CryptId>,
    card_order: BTreeMap<CryptId, Vec<CardId>>,
    added: Vec<CryptId>,
    hidden: Vec<CryptId>,
}

impl Tracking {
    fn build(self) -> TrackingState {
        TrackingState::from_parts(TrackingStateParts {
            tracked: self.tracked.into_iter().collect(),
            buried: self.buried.into_iter().collect(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: self.group_order,
            collapsed: BTreeSet::new(),
            card_order: self.card_order,
            lineage_expanded: BTreeSet::new(),
            seen: BTreeMap::new(),
            crypts_added: self.added.into_iter().collect(),
            crypts_hidden: self.hidden.into_iter().collect(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }
}

fn raised(cards: &[&CardId]) -> TrackingState {
    Tracking {
        tracked: cards.iter().map(|id| (*id).clone()).collect(),
        ..Tracking::default()
    }
    .build()
}

fn crypt<'a>(reconciled: &'a Reconciled, root: &str) -> &'a Crypt {
    match reconciled
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == CryptId::new(path(root)))
    {
        Some(found) => found,
        None => panic!(
            "{root} must be drawn: {:?}",
            reconciled
                .derived
                .crypts
                .iter()
                .map(|crypt| &crypt.id)
                .collect::<Vec<_>>()
        ),
    }
}

fn chamber<'a>(reconciled: &'a Reconciled, root: &str, at: &str) -> &'a Chamber {
    match crypt(reconciled, root)
        .chambers
        .iter()
        .find(|row| row.id == ChamberId::new(path(at)))
    {
        Some(found) => found,
        None => panic!("{at} must be a drawn row of {root}"),
    }
}

fn rows(reconciled: &Reconciled, root: &str) -> Vec<PathBuf> {
    crypt(reconciled, root)
        .chambers
        .iter()
        .map(|row| row.id.as_path().to_path_buf())
        .collect()
}

fn is_drawn(reconciled: &Reconciled, root: &str) -> bool {
    reconciled
        .derived
        .crypts
        .iter()
        .any(|crypt| crypt.id == CryptId::new(path(root)))
}

fn pane(id: u64, cwd: Option<&str>, workspace: &str) -> PaneObservation {
    PaneObservation {
        pane: PaneId::new(id),
        tab: TabId::new(id),
        window: WindowId::new(1),
        workspace: workspace.to_owned(),
        cwd: cwd.map(path),
        tty: None,
        tab_title: Some("tab".to_owned()),
        is_active: false,
        is_zoomed: false,
        pane_title: None,
    }
}

#[test]
fn a_listed_worktree_with_no_session_is_a_row_and_a_gone_folder_reads_gone() {
    let world = World {
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
                entry(PROJ_OLD, None),
            ]),
            vec![
                (
                    PROJ_FIX,
                    observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(10)),
                ),
                (
                    PROJ_OLD,
                    observed(GitAnswer::known(FolderPresence::Gone, SAMPLED), Some(5)),
                ),
            ],
        )],
        ..World::default()
    };
    let reconciled = world.run(Tracking::default().build());

    assert_eq!(
        rows(&reconciled, PROJ),
        vec![path(PROJ), path(PROJ_FIX), path(PROJ_OLD)],
        "every listed worktree is a row, main first, then newest first"
    );
    let fix = chamber(&reconciled, PROJ, PROJ_FIX);
    assert!(fix.cards.is_empty() && !fix.main);
    assert_eq!(fix.listing, ListingProvenance::Fresh { sampled: SAMPLED });
    assert_eq!(fix.head, GitAnswer::known(Some(oid()), SAMPLED));
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_OLD).folder,
        GitAnswer::known(FolderPresence::Gone, SAMPLED)
    );
    let main = chamber(&reconciled, PROJ, PROJ);
    assert!(main.main);
    assert_eq!(
        main.created,
        GitAnswer::NotApplicable(Inapplicable::MainCheckout)
    );
}

#[test]
fn a_failed_refresh_keeps_the_last_listing_marked_stale_and_never_drops_a_sessionless_row() {
    let first = World {
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
            ]),
            vec![],
        )],
        ..World::default()
    };
    assert_eq!(
        rows(&first.run(Tracking::default().build()), PROJ),
        vec![path(PROJ), path(PROJ_FIX)]
    );
    let failed = failure("exit 128: fatal: injected");
    let then = World {
        crypts: vec![project(
            Listing::Stale {
                last: vec![entry(PROJ, Some("main")), entry(PROJ_FIX, Some("fix"))],
                last_sampled: SAMPLED,
                failed: failed.clone(),
            },
            vec![],
        )],
        ..World::default()
    };
    let reconciled = then.run(Tracking::default().build());
    assert_eq!(rows(&reconciled, PROJ), vec![path(PROJ), path(PROJ_FIX)]);
    let fix = chamber(&reconciled, PROJ, PROJ_FIX);
    assert_eq!(
        fix.listing,
        ListingProvenance::Stale {
            last_sampled: SAMPLED,
            failed: failed.clone()
        }
    );
    assert_eq!(
        fix.locked,
        GitAnswer::known(false, SAMPLED),
        "aged from the original sample"
    );
    assert!(matches!(
        &crypt(&reconciled, PROJ).kind,
        CryptKind::Repository {
            listing: ListingState::Stale { .. },
            ..
        }
    ));
}

#[test]
fn a_card_proven_row_reads_its_listing_facts_unknown_never_false() {
    let wt = card("wt");
    let never = failure("exit 128: fatal: not a git repository");
    let world = World {
        repos: vec![linked(PROJ_FIX, PROJ_FIX)],
        crypts: vec![project(
            Listing::Never {
                failed: never.clone(),
            },
            vec![(
                PROJ_FIX,
                observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(9)),
            )],
        )],
        ..World::default()
    }
    .session(&wt, "fix it", PROJ_FIX, None);
    let reconciled = world.run(raised(&[&wt]));
    let fix = chamber(&reconciled, PROJ, PROJ_FIX);
    assert_eq!(fix.cards, vec![wt.clone()]);
    assert_eq!(fix.listing, ListingProvenance::Resolved);
    for answer in [&fix.locked, &fix.prunable] {
        assert_eq!(
            answer,
            &GitAnswer::Unknown(never.clone()),
            "never false (r7 F-1)"
        );
    }
    assert_eq!(fix.head, GitAnswer::Unknown(never.clone()));
    assert_eq!(
        fix.created,
        GitAnswer::known(Timestamp::new(9), SAMPLED),
        "its own observation"
    );
    assert!(matches!(
        &crypt(&reconciled, PROJ).kind,
        CryptKind::Repository {
            listing: ListingState::Never { .. },
            ..
        }
    ));

    // A retained listing that lacks the row says so.
    let stale = World {
        repos: vec![linked(PROJ_FIX, PROJ_FIX)],
        crypts: vec![project(
            Listing::Stale {
                last: vec![entry(PROJ, Some("main"))],
                last_sampled: SAMPLED,
                failed: failure("timed out after 2000 ms"),
            },
            vec![],
        )],
        ..World::default()
    }
    .session(&wt, "fix it", PROJ_FIX, None);
    let reconciled = stale.run(raised(&[&wt]));
    match &chamber(&reconciled, PROJ, PROJ_FIX).locked {
        GitAnswer::Unknown(failure) => {
            assert_eq!(failure.found, "not in the last successful listing");
        }
        other => panic!("Unknown, got {other:?}"),
    }
}

#[test]
fn a_hidden_nested_worktree_owns_its_panes_and_cards_without_lending_them_to_its_parent() {
    let mut hidden_nested = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(3));
    hidden_nested.hidden_by_glob = true;
    let world = World {
        repos: vec![linked(NESTED, NESTED)],
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(NESTED, Some("nested")),
            ]),
            vec![(NESTED, hidden_nested)],
        )],
        panes: vec![
            pane(1, Some("/w/proj/nested/src"), DEFAULT_WORKSPACE),
            pane(2, Some("/w/proj/src"), DEFAULT_WORKSPACE),
            pane(3, None, DEFAULT_WORKSPACE),
        ],
        ..World::default()
    };

    // Unoccupied: the hidden row is not drawn, and its pane is nobody's place.
    let reconciled = world.run(Tracking::default().build());
    assert_eq!(rows(&reconciled, PROJ), vec![path(PROJ)]);
    let main_places: Vec<PaneId> = chamber(&reconciled, PROJ, PROJ)
        .places
        .iter()
        .map(|place| place.pane.pane())
        .collect();
    assert_eq!(
        main_places,
        vec![PaneId::new(2)],
        "the nested pane is never the parent's place"
    );

    // Occupied by a living Raised Card: drawn, marked hidden, holding its Card and its place.
    let nested_card = card("nested");
    let occupied = world.session(&nested_card, "deep", NESTED, Some(3_131));
    let reconciled = occupied.run(raised(&[&nested_card]));
    let nested = chamber(&reconciled, PROJ, NESTED);
    assert!(nested.hidden);
    assert_eq!(nested.cards, vec![nested_card]);
    assert_eq!(
        nested
            .places
            .iter()
            .map(|place| place.pane.pane())
            .collect::<Vec<_>>(),
        vec![PaneId::new(1)]
    );
}

#[test]
fn a_glob_hidden_row_stays_while_a_buried_agent_lives_and_goes_when_it_dies() {
    let wt = card("wt");
    let mut hidden = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(4));
    hidden.hidden_by_glob = true;
    let base = World {
        repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
            ]),
            vec![(PROJ_FIX, hidden)],
        )],
        ..World::default()
    };

    let raised_live = base.session(&wt, "agent", PROJ_FIX, Some(4_242));
    let reconciled = raised_live.run(raised(&[&wt]));
    let row = chamber(&reconciled, PROJ, PROJ_FIX);
    assert!(
        row.hidden && row.cards == vec![wt.clone()],
        "Raised: drawn, marked hidden"
    );

    // Buried while it still runs: the row stays, marked, with no Card.
    let buried = Tracking {
        buried: vec![wt.clone()],
        ..Tracking::default()
    }
    .build();
    let reconciled = raised_live.run(buried.clone());
    let row = chamber(&reconciled, PROJ, PROJ_FIX);
    assert!(
        row.hidden && row.cards.is_empty(),
        "Buried while live: the row, no Card"
    );
    assert!(reconciled.derived.cards.iter().all(|shown| shown.id != wt));

    // It dies: the row goes on that tick.
    let dead = World {
        repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
        crypts: raised_live.crypts.clone(),
        ..World::default()
    }
    .session(&wt, "agent", PROJ_FIX, None);
    assert_eq!(rows(&dead.run(buried), PROJ), vec![path(PROJ)]);
}

#[test]
fn a_glob_hidden_row_no_listing_names_is_proven_raised_then_buried_live_until_death() {
    // r8 F-1 and r9 F-2: the first listing failed (and, separately, a retained listing lacks the
    // row), so only the Session's own resolution proves the row, through Raised, Buried while
    // live, and death.
    let wt = card("wt");
    let folder_seen = ElapsedMillis::new(71);
    let facts_seen = ElapsedMillis::new(72);
    let mut hidden = ChamberObservation {
        hidden_by_glob: true,
        folder: GitAnswer::known(FolderPresence::Present, folder_seen),
        created: GitAnswer::known(Timestamp::new(4), ElapsedMillis::new(73)),
        facts: ChamberFacts::not_asked(),
    };
    hidden.facts.merge =
        GitAnswer::known(MergeState::PartlyLanded { landed: 1, of: 2 }, facts_seen);
    hidden.facts.changed = GitAnswer::known(3, facts_seen);
    let never = failure("exit 128: fatal: injected");
    let retained = Listing::Stale {
        last: vec![entry(PROJ, Some("main"))],
        last_sampled: SAMPLED,
        failed: failure("timed out after 2000 ms"),
    };
    for listing in [
        Listing::Never {
            failed: never.clone(),
        },
        retained,
    ] {
        let estate = |pid: Option<u32>| {
            World {
                repos: vec![linked(PROJ_FIX, PROJ_FIX)],
                crypts: vec![project(listing.clone(), vec![(PROJ_FIX, hidden.clone())])],
                ..World::default()
            }
            .session(&wt, "agent", PROJ_FIX, pid)
        };
        let buried = || {
            Tracking {
                buried: vec![wt.clone()],
                ..Tracking::default()
            }
            .build()
        };

        let own_observations = |row: &Chamber| {
            assert_eq!(row.folder, hidden.folder, "the folder with its own instant");
            assert_eq!(
                row.created, hidden.created,
                "the creation time with its own instant"
            );
            assert_eq!(row.facts, hidden.facts, "the facts with their own instant");
            for listing_fact in [&row.locked, &row.prunable] {
                assert!(
                    matches!(listing_fact, GitAnswer::Unknown(_)),
                    "never false: {listing_fact:?}"
                );
            }
            assert!(matches!(row.head, GitAnswer::Unknown(_)));
            assert_eq!(
                row.listing,
                ListingProvenance::Resolved,
                "no listing entry is fabricated"
            );
        };

        let reconciled = estate(Some(4_243)).run(raised(&[&wt]));
        let row = chamber(&reconciled, PROJ, PROJ_FIX);
        assert!(
            row.hidden && row.cards == vec![wt.clone()],
            "Raised: drawn, marked hidden"
        );
        own_observations(row);

        let reconciled = estate(Some(4_243)).run(buried());
        let row = chamber(&reconciled, PROJ, PROJ_FIX);
        assert!(
            row.hidden && row.cards.is_empty(),
            "Buried while live: the row, no Card"
        );
        own_observations(row);
        assert!(reconciled.derived.cards.iter().all(|shown| shown.id != wt));

        let reconciled = estate(None).run(buried());
        assert!(
            crypt(&reconciled, PROJ)
                .chambers
                .iter()
                .all(|row| row.id != ChamberId::new(path(PROJ_FIX))),
            "dead: the row goes, and no Card came back"
        );
    }

    // Control: the same row without the glob is drawn unmarked, so the mark comes from the
    // path's own hide result, never from the missing listing.
    let mut unmarked = hidden.clone();
    unmarked.hidden_by_glob = false;
    let control = World {
        repos: vec![linked(PROJ_FIX, PROJ_FIX)],
        crypts: vec![project(
            Listing::Never { failed: never },
            vec![(PROJ_FIX, unmarked)],
        )],
        ..World::default()
    }
    .session(&wt, "agent", PROJ_FIX, Some(4_243));
    assert!(!chamber(&control.run(raised(&[&wt])), PROJ, PROJ_FIX).hidden);
}

#[test]
fn a_hidden_project_is_drawn_only_while_occupied_and_always_listed_for_the_finder() {
    let scratch = card("scratch");
    let hidden_root = CryptId::new(path("/w/scratch"));
    let world = World {
        repos: vec![RepoResolution {
            folder: path("/w/scratch"),
            outcome: RepoOutcome::PlainFolder,
        }],
        ..World::default()
    }
    .session(&scratch, "notes", "/w/scratch", Some(5_151));

    // Raised and hidden: drawn, marked (R2).
    let tracking = Tracking {
        tracked: vec![scratch.clone()],
        hidden: vec![hidden_root.clone()],
        ..Tracking::default()
    }
    .build();
    let reconciled = world.run(tracking);
    assert!(crypt(&reconciled, "/w/scratch").hidden);
    assert!(chamber(&reconciled, "/w/scratch", "/w/scratch").hidden);
    assert_eq!(
        reconciled.derived.hidden_crypts.len(),
        1,
        "a V8-drawn hidden project is a Finder row too"
    );

    // Buried while live: still drawn by V8 although nothing else makes a plain folder known.
    let buried = Tracking {
        buried: vec![scratch.clone()],
        hidden: vec![hidden_root.clone()],
        ..Tracking::default()
    }
    .build();
    let reconciled = world.run(buried.clone());
    assert!(crypt(&reconciled, "/w/scratch").hidden);

    // Dead: not drawn, and still a Finder row with its kind.
    let dead = World {
        repos: world.repos.clone(),
        ..World::default()
    }
    .session(&scratch, "notes", "/w/scratch", None);
    let reconciled = dead.run(buried);
    assert!(!is_drawn(&reconciled, "/w/scratch"));
    assert_eq!(reconciled.derived.hidden_crypts.len(), 1);
    let finder_row = &reconciled.derived.hidden_crypts[0];
    assert_eq!(finder_row.id, hidden_root);
    assert_eq!(finder_row.title, "scratch");
    assert_eq!(finder_row.kind, Some(CryptKindTag::Folder));

    // A hidden identity nothing resolved this tick is still listed, kind unknown.
    let reconciled = World::default().run(
        Tracking {
            hidden: vec![CryptId::new(path("/w/forgotten"))],
            ..Tracking::default()
        }
        .build(),
    );
    assert_eq!(reconciled.derived.hidden_crypts.len(), 1);
    assert_eq!(reconciled.derived.hidden_crypts[0].kind, None);

    // Occupied by a Session whose folder did not resolve: drawn as its own folder, but its kind
    // is still not known — occupancy is not evidence of a kind.
    let unresolved = CryptId::new(path("/w/unresolved"));
    let occupant = card("occupant");
    let world = World {
        repos: vec![RepoResolution {
            folder: path("/w/unresolved"),
            outcome: RepoOutcome::Unresolved {
                expected: "an answer".to_owned(),
                found: "timed out".to_owned(),
            },
        }],
        ..World::default()
    }
    .session(&occupant, "occupant", "/w/unresolved", Some(5_252));
    for tracking in [
        Tracking {
            tracked: vec![occupant.clone()],
            hidden: vec![unresolved.clone()],
            ..Tracking::default()
        },
        Tracking {
            hidden: vec![unresolved.clone()],
            ..Tracking::default()
        },
    ] {
        let reconciled = world.run(tracking.build());
        assert_eq!(reconciled.derived.hidden_crypts[0].kind, None);
    }
}

#[test]
fn a_dead_agent_holds_no_hidden_project_or_glob_hidden_worktree() {
    // Observed 2026-10-21: `h` on a project whose only agent is a Raised Dead Card left it drawn.
    // Only a living agent holds a hidden row (ADR-0031 V8, amended 2026-10-21); the Dead Card
    // leaves the list with it and the project stays a Finder row.
    let scratch = card("scratch");
    let hidden_root = CryptId::new(path("/w/scratch"));
    let estate = |pid: Option<u32>| {
        World {
            repos: vec![RepoResolution {
                folder: path("/w/scratch"),
                outcome: RepoOutcome::PlainFolder,
            }],
            ..World::default()
        }
        .session(&scratch, "notes", "/w/scratch", pid)
    };
    let hidden_raised = || {
        Tracking {
            tracked: vec![scratch.clone()],
            hidden: vec![hidden_root.clone()],
            ..Tracking::default()
        }
        .build()
    };

    let reconciled = estate(None).run(hidden_raised());
    assert!(
        !is_drawn(&reconciled, "/w/scratch"),
        "a Dead Card holds no hidden project"
    );
    assert!(
        reconciled
            .derived
            .cards
            .iter()
            .all(|shown| shown.id != scratch)
    );
    assert_eq!(
        reconciled.derived.hidden_crypts.len(),
        1,
        "still a Finder row"
    );
    assert_eq!(reconciled.derived.hidden_crypts[0].id, hidden_root);

    // Control: the same Card alive holds it, drawn and marked.
    let reconciled = estate(Some(5_353)).run(hidden_raised());
    assert!(crypt(&reconciled, "/w/scratch").hidden);

    // A glob-hidden worktree of a visible project: its Dead Card holds no row either, and the
    // main checkout stays.
    let wt = card("wt");
    let mut hidden = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(4));
    hidden.hidden_by_glob = true;
    let world = |pid: Option<u32>| {
        World {
            repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
            crypts: vec![project(
                fresh(vec![
                    entry(PROJ, Some("main")),
                    entry(PROJ_FIX, Some("fix")),
                ]),
                vec![(PROJ_FIX, hidden.clone())],
            )],
            ..World::default()
        }
        .session(&wt, "agent", PROJ_FIX, pid)
    };
    let reconciled = world(None).run(raised(&[&wt]));
    assert_eq!(rows(&reconciled, PROJ), vec![path(PROJ)]);
    assert!(reconciled.derived.cards.iter().all(|shown| shown.id != wt));
    let reconciled = world(Some(4_444)).run(raised(&[&wt]));
    assert!(
        chamber(&reconciled, PROJ, PROJ_FIX).hidden,
        "control: alive, it holds the row"
    );
}

#[test]
fn a_hidden_dead_card_leaves_derived_cards_but_stays_tracked() {
    // Arc 20 slice 6 (ADR-0054, D12): the mascot's party is the *tracked* set, because
    // `Derived.cards` is what the list draws and the two suppressions above remove a tracked Dead
    // Card from it. The tracked identity is what stays: the same two worlds, the Card in
    // `tracking.tracked()` and in no `Derived` Card.
    let scratch = card("scratch");
    let hidden_root = CryptId::new(path("/w/scratch"));
    let reconciled = World {
        repos: vec![RepoResolution {
            folder: path("/w/scratch"),
            outcome: RepoOutcome::PlainFolder,
        }],
        ..World::default()
    }
    .session(&scratch, "notes", "/w/scratch", None)
    .run(
        Tracking {
            tracked: vec![scratch.clone()],
            hidden: vec![hidden_root],
            ..Tracking::default()
        }
        .build(),
    );
    assert!(
        reconciled
            .derived
            .cards
            .iter()
            .all(|shown| shown.id != scratch),
        "hidden project: no derived Card"
    );
    assert!(
        reconciled.tracking.tracked().contains(&scratch),
        "hidden project: still tracked"
    );

    let wt = card("wt");
    let mut hidden = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(4));
    hidden.hidden_by_glob = true;
    let reconciled = World {
        repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
            ]),
            vec![(PROJ_FIX, hidden)],
        )],
        ..World::default()
    }
    .session(&wt, "agent", PROJ_FIX, None)
    .run(raised(&[&wt]));
    assert!(
        reconciled.derived.cards.iter().all(|shown| shown.id != wt),
        "glob-hidden worktree: no derived Card"
    );
    assert!(
        reconciled.tracking.tracked().contains(&wt),
        "glob-hidden worktree: still tracked"
    );
}

#[test]
fn an_added_project_is_known_without_a_card_and_a_sticky_repository_needs_only_its_observation() {
    let added = World::default().run(
        Tracking {
            added: vec![CryptId::new(path("/w/notes"))],
            ..Tracking::default()
        }
        .build(),
    );
    assert_eq!(crypt(&added, "/w/notes").kind, CryptKind::Folder);
    assert_eq!(rows(&added, "/w/notes"), vec![path("/w/notes")]);
    assert_eq!(
        chamber(&added, "/w/notes", "/w/notes").facts,
        ChamberFacts::inapplicable(Inapplicable::PlainFolder)
    );

    let sticky = World {
        crypts: vec![project(fresh(vec![entry(PROJ, Some("main"))]), vec![])],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert!(matches!(
        crypt(&sticky, PROJ).kind,
        CryptKind::Repository { .. }
    ));
}

#[test]
fn the_list_order_is_a_function_of_observations_never_of_old_permutations() {
    let a = card("a");
    let b = card("b");
    let c = card("c");
    let world = World {
        repos: vec![
            main_checkout(PROJ),
            linked(PROJ_FIX, PROJ_FIX),
            linked(PROJ_OLD, PROJ_OLD),
            RepoResolution {
                folder: path("/w/aaa"),
                outcome: RepoOutcome::PlainFolder,
            },
        ],
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
                entry(PROJ_OLD, None),
            ]),
            vec![
                (PROJ_FIX, observed(GitAnswer::NotAsked, Some(100))),
                (PROJ_OLD, observed(GitAnswer::NotAsked, Some(200))),
            ],
        )],
        ..World::default()
    }
    .session(&a, "Zed", PROJ, None)
    .session(&b, "alpha", PROJ, None)
    .session(&c, "scratch", "/w/aaa", None);

    let proj = CryptId::new(path(PROJ));
    let aaa = CryptId::new(path("/w/aaa"));
    let one = Tracking {
        tracked: vec![a.clone(), b.clone(), c.clone()],
        group_order: vec![aaa.clone(), proj.clone()],
        card_order: BTreeMap::from([(proj.clone(), vec![a.clone(), b.clone()])]),
        ..Tracking::default()
    }
    .build();
    let two = Tracking {
        tracked: vec![a.clone(), b.clone(), c.clone()],
        group_order: vec![proj.clone(), aaa.clone()],
        card_order: BTreeMap::from([(proj.clone(), vec![b.clone(), a.clone()])]),
        ..Tracking::default()
    }
    .build();
    let first = world.run(one);
    let second = world.run(two);
    assert_eq!(
        first.derived, second.derived,
        "identical lists from different permutations"
    );

    let order: Vec<&CryptId> = first.derived.crypts.iter().map(|crypt| &crypt.id).collect();
    assert_eq!(order, vec![&proj, &aaa], "git project before plain folder");
    assert_eq!(
        rows(&first, PROJ),
        vec![path(PROJ), path(PROJ_OLD), path(PROJ_FIX)],
        "main first, then newest creation time first"
    );
    assert_eq!(
        chamber(&first, PROJ, PROJ).cards,
        vec![b, a],
        "alpha before Zed"
    );
    assert_eq!(
        first.tracking.group_order(),
        &[aaa, proj],
        "never reordered"
    );
}

#[test]
fn a_dead_ancestor_in_another_worktree_keeps_its_own_row() {
    let head = card("head");
    let same = card("same");
    let elsewhere = card("elsewhere");
    let continues = |successor: &CardId, predecessor: &CardId| LineageFacts {
        id: successor.clone(),
        candidates: vec![LineageCandidate {
            predecessor: predecessor.clone(),
            first_uuid: Presence::Present,
            last_uuid: Presence::Absent,
        }],
        rooted_here: false,
    };
    let rooted = LineageFacts {
        id: elsewhere.clone(),
        candidates: Vec::new(),
        rooted_here: false,
    };
    let lineage = agentlemancer_core::lineage::resolve(&[
        continues(&head, &same),
        continues(&same, &elsewhere),
        rooted,
    ]);
    let world = World {
        repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
        lineage,
        ..World::default()
    }
    .session(&head, "head", PROJ, Some(6_161))
    .session(&same, "same", PROJ, None)
    .session(&elsewhere, "elsewhere", PROJ_FIX, None);
    let reconciled = world.run(raised(&[&head, &same, &elsewhere]));
    let Some(shown) = reconciled
        .derived
        .cards
        .iter()
        .find(|shown| shown.id == head)
    else {
        panic!("the head renders");
    };
    assert_eq!(
        shown.lineage.folded,
        vec![same],
        "only the same worktree's Dead ancestor folds"
    );
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_FIX).cards,
        vec![elsewhere.clone()]
    );
    assert!(
        reconciled
            .derived
            .cards
            .iter()
            .any(|shown| shown.id == elsewhere && shown.state == CardState::Dead)
    );
}

#[test]
fn only_linked_worktrees_are_offered_to_the_archive() {
    let main_card = card("main");
    let wt = card("wt");
    let world = World {
        repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
        ..World::default()
    }
    .session(&main_card, "main", PROJ, None)
    .session(&wt, "wt", PROJ_FIX, None);
    let reconciled = world.run(raised(&[&main_card, &wt]));
    assert_eq!(
        reconciled.derived.linked_chamber_of(),
        BTreeMap::from([(wt, ChamberId::new(path(PROJ_FIX)))]),
        "the main checkout is a row now, and never in the archive's map"
    );
}

#[test]
fn a_gone_worktree_card_stays_under_its_listed_row() {
    let gone = card("gone");
    let world = World {
        repos: vec![RepoResolution {
            folder: path("/w/proj-old/src"),
            outcome: RepoOutcome::FolderGone,
        }],
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_OLD, Some("old")),
            ]),
            vec![(
                PROJ_OLD,
                observed(GitAnswer::known(FolderPresence::Gone, SAMPLED), None),
            )],
        )],
        ..World::default()
    }
    .session(&gone, "gone", "/w/proj-old/src", None);
    let reconciled = world.run(raised(&[&gone]));
    let row = chamber(&reconciled, PROJ, PROJ_OLD);
    assert_eq!(row.cards, vec![gone]);
    assert_eq!(row.folder, GitAnswer::known(FolderPresence::Gone, SAMPLED));
}

#[test]
fn facts_reach_the_row_as_observed_and_an_unknown_base_stays_unknown() {
    let mut merged = observed(GitAnswer::NotAsked, None);
    merged.facts.merge = GitAnswer::known(MergeState::Merged, SAMPLED);
    let mut empty = observed(GitAnswer::NotAsked, None);
    empty.facts.merge = GitAnswer::known(MergeState::Empty, SAMPLED);
    let mut observation = project(
        fresh(vec![
            entry(PROJ, None),
            entry(PROJ_FIX, Some("fix")),
            entry(PROJ_OLD, Some("old")),
        ]),
        vec![(PROJ_FIX, merged), (PROJ_OLD, empty)],
    );
    let no_base = GitFailure {
        expected: "a base branch".to_owned(),
        found: "none of them exists".to_owned(),
        at: SAMPLED,
    };
    observation.base = GitAnswer::Unknown(no_base.clone());
    let reconciled = World {
        crypts: vec![observation],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_FIX).facts.merge,
        GitAnswer::known(MergeState::Merged, SAMPLED)
    );
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_OLD).facts.merge,
        GitAnswer::known(MergeState::Empty, SAMPLED)
    );
    assert_eq!(
        crypt(&reconciled, PROJ).kind,
        CryptKind::Repository {
            base: GitAnswer::Unknown(no_base),
            listing: ListingState::Fresh { sampled: SAMPLED },
        }
    );
}

#[test]
fn a_parked_pane_is_a_parked_place_and_a_pane_without_a_card_names_none() {
    let world = World {
        crypts: vec![project(fresh(vec![entry(PROJ, Some("main"))]), vec![])],
        panes: vec![
            pane(7, Some(PROJ), SHADOWREALM_WORKSPACE),
            pane(8, Some("/w/proj/deep/er"), DEFAULT_WORKSPACE),
        ],
        ..World::default()
    };
    let reconciled = world.run(Tracking::default().build());
    let places = &chamber(&reconciled, PROJ, PROJ).places;
    assert_eq!(places.len(), 2);
    assert!(places[0].parked && !places[1].parked);
    assert_eq!(places[1].cwd, Path::new("/w/proj/deep/er"));
    assert!(places.iter().all(|place| place.card.is_none()));
}

#[test]
fn a_place_names_the_card_whose_verified_pane_it_is() {
    let agent = card("agent");
    let mut own = pane(9, Some(PROJ), DEFAULT_WORKSPACE);
    own.tty = Some(agentlemancer_core::ports::TtyName::new(
        "ttys009".to_owned(),
    ));
    let world = World {
        repos: vec![main_checkout(PROJ)],
        crypts: vec![project(fresh(vec![entry(PROJ, Some("main"))]), vec![])],
        panes: vec![own, pane(10, Some(PROJ), DEFAULT_WORKSPACE)],
        ttys: BTreeMap::from([(7_777, "ttys009")]),
        ..World::default()
    }
    .session(&agent, "agent", PROJ, Some(7_777));
    let reconciled = world.run(raised(&[&agent]));
    let places: Vec<(PaneId, Option<CardId>)> = chamber(&reconciled, PROJ, PROJ)
        .places
        .iter()
        .map(|place| (place.pane.pane(), place.card.clone()))
        .collect();
    assert_eq!(
        places,
        vec![(PaneId::new(9), Some(agent)), (PaneId::new(10), None)],
        "the agent's own pane names its Card; the other pane names none"
    );
}

#[test]
fn two_disagreeing_observations_of_one_root_support_no_claim_in_either_order() {
    let mut hidden = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), None);
    hidden.hidden_by_glob = true;
    let shown = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), None);
    let listing = || {
        fresh(vec![
            entry(PROJ, Some("main")),
            entry(PROJ_FIX, Some("fix")),
        ])
    };
    let one = project(listing(), vec![(PROJ_FIX, hidden)]);
    let other = project(listing(), vec![(PROJ_FIX, shown)]);
    let run = |crypts: Vec<CryptObservation>| {
        World {
            crypts,
            ..World::default()
        }
        .run(Tracking::default().build())
    };
    let forward = run(vec![one.clone(), other.clone()]);
    let backward = run(vec![other, one.clone()]);
    assert_eq!(
        forward.derived, backward.derived,
        "order of delivery changes nothing"
    );
    assert_eq!(
        crypt(&forward, PROJ).kind,
        CryptKind::Repository {
            base: GitAnswer::NotAsked,
            listing: ListingState::NotAsked,
        },
        "the contradiction reads as not observed, while the project stays known"
    );
    // The same observation twice is one observation.
    let twice = run(vec![one.clone(), one]);
    assert_eq!(
        rows(&twice, PROJ),
        vec![path(PROJ)],
        "the hidden, unoccupied row is not drawn"
    );
}

#[test]
fn a_bare_hubs_own_row_has_no_working_tree_facts_and_is_never_offered_to_the_archive() {
    const HUB: &str = "/w/hub.git";
    const LINKED: &str = "/w/hub-work";
    let worker = card("worker");
    // Whatever the gather left there, a bare row's working-tree facts are structural.
    let hub_row = observed(GitAnswer::known(FolderPresence::Present, SAMPLED), None);
    let observation = CryptObservation {
        root: CryptId::new(path(HUB)),
        listing: fresh(vec![
            ChamberEntry {
                path: path(HUB),
                head: None,
                branch: None,
                bare: true,
                locked: false,
                prunable: false,
            },
            entry(LINKED, Some("work")),
        ]),
        chambers: BTreeMap::from([(ChamberId::new(path(HUB)), hub_row)]),
        base: GitAnswer::NotAsked,
        branches: GitAnswer::NotAsked,
    };
    let world = World {
        repos: vec![RepoResolution {
            folder: path(LINKED),
            outcome: RepoOutcome::Repository {
                root: path(HUB),
                toplevel: path(LINKED),
                worktree: Some(WorktreeBadge::from_untrusted("hub-work", "work")),
            },
        }],
        crypts: vec![observation],
        ..World::default()
    }
    .session(&worker, "worker", LINKED, None);
    let reconciled = world.run(raised(&[&worker]));
    assert_eq!(
        rows(&reconciled, HUB),
        vec![path(HUB), path(LINKED)],
        "the bare row first"
    );
    let hub = chamber(&reconciled, HUB, HUB);
    assert!(hub.tree == TreeKind::Bare && !hub.main);
    assert_eq!(
        hub.facts,
        ChamberFacts::inapplicable(Inapplicable::BareRepository)
    );
    assert_eq!(
        hub.location,
        GitAnswer::NotApplicable(Inapplicable::BareRepository)
    );
    assert_eq!(
        hub.upstream,
        GitAnswer::NotApplicable(Inapplicable::BareRepository)
    );
    assert_eq!(
        reconciled.derived.linked_chamber_of(),
        BTreeMap::from([(worker, ChamberId::new(path(LINKED)))]),
        "only the linked checkout; never the bare row"
    );

    let notes = card("notes");
    let plain = World {
        repos: vec![RepoResolution {
            folder: path("/w/notes"),
            outcome: RepoOutcome::PlainFolder,
        }],
        ..World::default()
    }
    .session(&notes, "notes", "/w/notes", None);
    assert!(
        plain
            .run(raised(&[&notes]))
            .derived
            .linked_chamber_of()
            .is_empty(),
        "a plain folder's row is never offered either"
    );
}

#[test]
fn a_sessionless_project_can_be_collapsed_without_any_card_history() {
    use agentlemancer_core::plan::{Intent, PlanFacts, Planned, RepoRoot, plan};
    let facts = PlanFacts {
        folder: PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        target: None,
        chamber_of: BTreeMap::new(),
        own_pane: agentlemancer_core::plan::OwnPaneFact::NotInWezterm,
    };
    for (world, tracking) in [
        (
            World {
                crypts: vec![project(fresh(vec![entry(PROJ, Some("main"))]), vec![])],
                ..World::default()
            },
            Tracking::default().build(),
        ),
        (
            World::default(),
            Tracking {
                added: vec![CryptId::new(path(PROJ))],
                ..Tracking::default()
            }
            .build(),
        ),
    ] {
        let reconciled = world.run(tracking);
        assert!(
            reconciled.tracking.group_order().is_empty(),
            "no Card history is fabricated"
        );
        let planned = plan(
            Intent::SetFold {
                fold: agentlemancer_core::domain::Fold::Crypt(CryptId::new(path(PROJ))),
                folded: true,
            },
            &reconciled.derived,
            &reconciled.tracking,
            &facts,
        );
        assert!(matches!(planned, Planned::Do(..)), "{planned:?}");
    }
}

fn branch_facts(upstream: Option<&str>, pushed: Vec<PushedRemote>) -> BranchFacts {
    BranchFacts {
        tip: oid(),
        upstream: upstream.map(|name| RefName::new(name.to_owned())),
        upstream_gone: false,
        pushed,
        in_base: GitAnswer::NotAsked,
    }
}

/// A branch whose configured upstream git reports `[gone]`.
fn gone_upstream(upstream: &str, pushed: Vec<PushedRemote>) -> BranchFacts {
    BranchFacts {
        upstream_gone: true,
        ..branch_facts(Some(upstream), pushed)
    }
}

const PROJ_PRUNED: &str = "/w/proj-pruned";
const PROJ_DETACHED: &str = "/w/proj-detached";
const PROJ_STRAY: &str = "/w/proj-stray";

fn backup_remote() -> PushedRemote {
    PushedRemote {
        remote: RemoteName::new("backup".to_owned()),
        tip: oid(),
        ahead_behind: GitAnswer::NotAsked,
    }
}

/// One project whose rows cover every upstream case: none, tracking, gone
/// while pushed elsewhere, gone after a single-remote prune, detached HEAD,
/// and a branch the refs did not sample.
fn crypt_of_every_upstream_case() -> CryptObservation {
    let mut observation = project(
        fresh(vec![
            entry(PROJ, Some("main")),
            entry(PROJ_FIX, Some("fix")),
            entry(PROJ_OLD, Some("old")),
            entry(PROJ_PRUNED, Some("pruned")),
            entry(PROJ_DETACHED, None),
            entry(PROJ_STRAY, Some("stray")),
        ]),
        vec![],
    );
    observation.branches = GitAnswer::known(
        BTreeMap::from([
            (
                BranchName::new("main".to_owned()),
                branch_facts(None, vec![]),
            ),
            (
                BranchName::new("fix".to_owned()),
                branch_facts(Some("refs/remotes/origin/fix"), vec![]),
            ),
            (
                BranchName::new("old".to_owned()),
                gone_upstream("refs/remotes/origin/old", vec![backup_remote()]),
            ),
            (
                BranchName::new("pruned".to_owned()),
                gone_upstream("refs/remotes/origin/pruned", vec![]),
            ),
        ]),
        SAMPLED,
    );
    observation
}

#[test]
fn the_upstream_and_whether_it_is_gone_are_read_apart_from_the_location() {
    let reconciled = World {
        crypts: vec![crypt_of_every_upstream_case()],
        ..World::default()
    }
    .run(Tracking::default().build());
    let row = |at: &str| chamber(&reconciled, PROJ, at);
    let upstream = |name: &str, gone: bool| {
        GitAnswer::known(
            Some(Upstream {
                name: RefName::new(name.to_owned()),
                gone,
            }),
            SAMPLED,
        )
    };
    assert_eq!(row(PROJ).upstream, GitAnswer::known(None, SAMPLED));
    assert_eq!(
        row(PROJ_FIX).upstream,
        upstream("refs/remotes/origin/fix", false),
        "no prune: nothing says gone"
    );
    assert_eq!(
        (
            row(PROJ_PRUNED).location.clone(),
            row(PROJ_PRUNED).upstream.clone()
        ),
        (
            GitAnswer::known(
                Location::LocalOnly {
                    tracks: Some(RefName::new("refs/remotes/origin/pruned".to_owned()))
                },
                SAMPLED
            ),
            upstream("refs/remotes/origin/pruned", true)
        ),
        "the single-remote prune: local-only, its upstream gone"
    );
    assert_eq!(
        (
            row(PROJ_OLD).location.clone(),
            row(PROJ_OLD).upstream.clone()
        ),
        (
            GitAnswer::known(Location::Pushed(vec![backup_remote()]), SAMPLED),
            upstream("refs/remotes/origin/old", true)
        ),
        "pushed to backup while the configured origin upstream is gone"
    );
    assert_eq!(
        row(PROJ_DETACHED).upstream,
        GitAnswer::known(None, SAMPLED),
        "a detached HEAD has no upstream"
    );
    assert!(
        matches!(row(PROJ_STRAY).upstream, GitAnswer::Unknown(_)),
        "a branch the refs did not sample: {:?}",
        row(PROJ_STRAY).upstream
    );
}

#[test]
fn failed_refs_leave_the_upstream_unknown_with_the_failure_never_absent() {
    let refs_failed = failure("timed out after 2000 ms");
    let mut observation = crypt_of_every_upstream_case();
    observation.branches = GitAnswer::Unknown(refs_failed.clone());
    let reconciled = World {
        crypts: vec![observation],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_FIX).upstream,
        GitAnswer::Unknown(refs_failed),
        "failed refs: Unknown with the failure, never `no upstream`"
    );
}

#[test]
fn a_plain_folder_has_no_upstream_to_read() {
    let notes = card("notes");
    let plain = World {
        repos: vec![RepoResolution {
            folder: path("/w/notes"),
            outcome: RepoOutcome::PlainFolder,
        }],
        ..World::default()
    }
    .session(&notes, "notes", "/w/notes", None)
    .run(raised(&[&notes]));
    assert_eq!(
        chamber(&plain, "/w/notes", "/w/notes").upstream,
        GitAnswer::NotApplicable(Inapplicable::PlainFolder)
    );
}

#[test]
fn the_last_commit_reaches_the_row_only_while_it_was_read_for_the_listed_head() {
    const OTHER: &str = "93932dde3da6d4780ab5c2f11fae6023ad1aefe8";
    let summary = |at: &str| CommitSummary {
        oid: Oid::parse(at).unwrap_or_else(|| panic!("a full id")),
        subject: "fix the thing".to_owned(),
        at: Timestamp::new(NOW),
    };
    let mut current = observed(GitAnswer::NotAsked, None);
    current.facts.last_commit = GitAnswer::known(summary(OID), SAMPLED);
    let mut moved = observed(GitAnswer::NotAsked, None);
    moved.facts.last_commit = GitAnswer::known(summary(OTHER), SAMPLED);
    let mut unborn = observed(GitAnswer::NotAsked, None);
    unborn.facts.last_commit = GitAnswer::NotApplicable(Inapplicable::Unborn);
    let reconciled = World {
        crypts: vec![project(
            fresh(vec![
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
                entry(PROJ_OLD, Some("old")),
            ]),
            vec![(PROJ, current), (PROJ_FIX, moved), (PROJ_OLD, unborn)],
        )],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ).facts.last_commit,
        GitAnswer::known(summary(OID), SAMPLED)
    );
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_FIX).facts.last_commit,
        GitAnswer::NotAsked,
        "a summary of another commit than the listed HEAD is not this row's"
    );
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_OLD).facts.last_commit,
        GitAnswer::NotApplicable(Inapplicable::Unborn)
    );
}

#[test]
fn location_reads_local_only_tracking_pushed_detached_or_unknown_from_the_sampled_refs() {
    const DETACHED: &str = "/w/proj-detached";
    const STRAY: &str = "/w/proj-stray";
    let pushed = PushedRemote {
        remote: RemoteName::new("origin".to_owned()),
        tip: oid(),
        ahead_behind: GitAnswer::known((2, 1), SAMPLED),
    };
    let mut observation = project(
        fresh(vec![
            entry(PROJ, Some("main")),
            entry(PROJ_FIX, Some("fix")),
            entry(PROJ_OLD, Some("old")),
            entry(DETACHED, None),
            entry(STRAY, Some("stray")),
        ]),
        vec![],
    );
    observation.branches = GitAnswer::known(
        BTreeMap::from([
            (
                BranchName::new("main".to_owned()),
                branch_facts(None, vec![]),
            ),
            (
                BranchName::new("fix".to_owned()),
                branch_facts(Some("refs/remotes/origin/main"), vec![]),
            ),
            (
                BranchName::new("old".to_owned()),
                branch_facts(Some("refs/remotes/origin/old"), vec![pushed.clone()]),
            ),
        ]),
        SAMPLED,
    );
    let reconciled = World {
        crypts: vec![observation.clone()],
        ..World::default()
    }
    .run(Tracking::default().build());
    let location = |at: &str| chamber(&reconciled, PROJ, at).location.clone();
    assert_eq!(
        location(PROJ),
        GitAnswer::known(Location::LocalOnly { tracks: None }, SAMPLED)
    );
    assert_eq!(
        location(PROJ_FIX),
        GitAnswer::known(
            Location::LocalOnly {
                tracks: Some(RefName::new("refs/remotes/origin/main".to_owned()))
            },
            SAMPLED
        ),
        "tracking origin/main is local-only, never pushed"
    );
    assert_eq!(
        location(PROJ_OLD),
        GitAnswer::known(Location::Pushed(vec![pushed]), SAMPLED)
    );
    assert_eq!(
        location(DETACHED),
        GitAnswer::known(Location::Detached, SAMPLED)
    );
    assert!(
        matches!(location(STRAY), GitAnswer::Unknown(_)),
        "a branch the refs did not sample"
    );

    let refs_failed = GitFailure {
        expected: "`git for-each-ref` to answer".to_owned(),
        found: "timed out after 2000 ms".to_owned(),
        at: SAMPLED,
    };
    observation.branches = GitAnswer::Unknown(refs_failed.clone());
    let reconciled = World {
        crypts: vec![observation],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert_eq!(
        chamber(&reconciled, PROJ, PROJ_FIX).location,
        GitAnswer::Unknown(refs_failed),
        "failed refs: Unknown with the failure, for every row"
    );
}

#[test]
fn rows_without_a_creation_time_sit_last_and_move_when_it_is_learned() {
    const NEW: &str = "/w/proj-new";
    let unsupported = GitFailure {
        expected: "the admin directory's birth time".to_owned(),
        found: "creation time is not available on this platform".to_owned(),
        at: SAMPLED,
    };
    let tick = |fix: GitAnswer<Timestamp>, old: GitAnswer<Timestamp>| {
        let row = |created: GitAnswer<Timestamp>| ChamberObservation {
            created,
            ..observed(GitAnswer::NotAsked, None)
        };
        World {
            crypts: vec![project(
                fresh(vec![
                    entry(PROJ, Some("main")),
                    entry(PROJ_FIX, Some("fix")),
                    entry(PROJ_OLD, Some("old")),
                    entry(NEW, Some("new")),
                ]),
                vec![
                    (PROJ_FIX, row(fix)),
                    (PROJ_OLD, row(old)),
                    (NEW, row(GitAnswer::known(Timestamp::new(50), SAMPLED))),
                ],
            )],
            ..World::default()
        }
        .run(Tracking::default().build())
    };
    let first = tick(GitAnswer::NotAsked, GitAnswer::Unknown(unsupported.clone()));
    assert_eq!(
        rows(&first, PROJ),
        vec![path(PROJ), path(NEW), path(PROJ_FIX), path(PROJ_OLD)],
        "known first; NotAsked and Unknown last, by path"
    );
    assert_eq!(
        chamber(&first, PROJ, PROJ_OLD).created,
        GitAnswer::Unknown(unsupported.clone()),
        "the unsupported reason reaches the row"
    );
    let learned = tick(
        GitAnswer::known(Timestamp::new(90), ElapsedMillis::new(60)),
        GitAnswer::Unknown(unsupported),
    );
    assert_eq!(
        rows(&learned, PROJ),
        vec![path(PROJ), path(PROJ_FIX), path(NEW), path(PROJ_OLD)],
        "learned newest: it moves ahead, the unknown one stays last"
    );
    assert_eq!(
        chamber(&learned, PROJ, PROJ_FIX).created,
        GitAnswer::known(Timestamp::new(90), ElapsedMillis::new(60)),
        "with its own learned instant"
    );

    // A later tick whose listing refresh failed, carrying the creation time the gather retained:
    // the order and the age are unchanged (the retention itself is the gather's, slice 3).
    let row = |created: GitAnswer<Timestamp>| ChamberObservation {
        created,
        ..observed(GitAnswer::NotAsked, None)
    };
    let retained = World {
        crypts: vec![project(
            Listing::Stale {
                last: vec![
                    entry(PROJ, Some("main")),
                    entry(PROJ_FIX, Some("fix")),
                    entry(PROJ_OLD, Some("old")),
                    entry(NEW, Some("new")),
                ],
                last_sampled: SAMPLED,
                failed: failure("timed out after 2000 ms"),
            },
            vec![
                (
                    PROJ_FIX,
                    row(GitAnswer::known(Timestamp::new(90), ElapsedMillis::new(60))),
                ),
                (
                    PROJ_OLD,
                    row(GitAnswer::Unknown(GitFailure {
                        expected: "the admin directory's birth time".to_owned(),
                        found: "creation time is not available on this platform".to_owned(),
                        at: SAMPLED,
                    })),
                ),
                (NEW, row(GitAnswer::known(Timestamp::new(50), SAMPLED))),
            ],
        )],
        ..World::default()
    }
    .run(Tracking::default().build());
    assert_eq!(
        rows(&retained, PROJ),
        rows(&learned, PROJ),
        "the same newest-first order"
    );
    assert_eq!(
        chamber(&retained, PROJ, PROJ_FIX).created,
        GitAnswer::known(Timestamp::new(90), ElapsedMillis::new(60)),
        "the original age, never restamped"
    );
}

#[test]
fn a_listing_is_one_set_however_its_entries_are_ordered_or_repeated() {
    let stale = |entries: Vec<ChamberEntry>| Listing::Stale {
        last: entries,
        last_sampled: SAMPLED,
        failed: failure("timed out after 2000 ms"),
    };
    let forward = || vec![entry(PROJ, Some("main")), entry(PROJ_FIX, Some("fix"))];
    let backward = || vec![entry(PROJ_FIX, Some("fix")), entry(PROJ, Some("main"))];
    for wrap in [fresh as fn(Vec<ChamberEntry>) -> Listing, stale] {
        let run = |crypts: Vec<CryptObservation>| {
            World {
                crypts,
                ..World::default()
            }
            .run(Tracking::default().build())
        };
        let one = run(vec![project(wrap(forward()), vec![])]);
        let reordered = run(vec![
            project(wrap(forward()), vec![]),
            project(wrap(backward()), vec![]),
        ]);
        let repeated = run(vec![project(
            wrap(vec![
                entry(PROJ_FIX, Some("fix")),
                entry(PROJ, Some("main")),
                entry(PROJ_FIX, Some("fix")),
            ]),
            vec![],
        )]);
        assert_eq!(rows(&one, PROJ), vec![path(PROJ), path(PROJ_FIX)]);
        assert_eq!(
            one.derived, reordered.derived,
            "a reordered equivalent observation agrees"
        );
        assert_eq!(
            one.derived, repeated.derived,
            "an identical repeated entry is one entry"
        );
    }
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "Both deliveries and both orders, each asserted whole."
)]
fn a_listing_that_names_one_path_twice_differently_disputes_only_that_rows_listing_facts() {
    let mut locked = entry(PROJ_FIX, Some("fix"));
    locked.locked = true;
    let unlocked = entry(PROJ_FIX, Some("fix"));
    let stale = |entries: Vec<ChamberEntry>| Listing::Stale {
        last: entries,
        last_sampled: SAMPLED,
        failed: failure("timed out after 2000 ms"),
    };
    // The retained listing's provenance the row and the header must keep, per delivery.
    let provenance = [
        (
            fresh as fn(Vec<ChamberEntry>) -> Listing,
            ListingProvenance::Fresh { sampled: SAMPLED },
            ListingState::Fresh { sampled: SAMPLED },
        ),
        (
            stale,
            ListingProvenance::Stale {
                last_sampled: SAMPLED,
                failed: failure("timed out after 2000 ms"),
            },
            ListingState::Stale {
                last_sampled: SAMPLED,
                failed: failure("timed out after 2000 ms"),
            },
        ),
    ];
    for (wrap, row_listing, header_listing) in provenance {
        let label = format!("{row_listing:?}");
        let run = |entries: Vec<ChamberEntry>| {
            let mut observation = project(
                wrap(entries),
                vec![(
                    PROJ_FIX,
                    observed(GitAnswer::known(FolderPresence::Present, SAMPLED), Some(8)),
                )],
            );
            observation.branches = GitAnswer::known(
                BTreeMap::from([(
                    BranchName::new("fix".to_owned()),
                    branch_facts(None, vec![]),
                )]),
                SAMPLED,
            );
            World {
                crypts: vec![observation],
                ..World::default()
            }
            .run(Tracking::default().build())
        };
        let forward = run(vec![
            entry(PROJ, Some("main")),
            locked.clone(),
            unlocked.clone(),
        ]);
        let backward = run(vec![
            unlocked.clone(),
            entry(PROJ, Some("main")),
            locked.clone(),
        ]);
        assert_eq!(
            forward.derived, backward.derived,
            "{label}: the order of the two entries changes nothing"
        );
        let row = chamber(&forward, PROJ, PROJ_FIX);
        for disputed in [&row.locked, &row.prunable] {
            match disputed {
                GitAnswer::Unknown(failure) => {
                    assert_eq!(
                        failure.found, "the listing names it twice, differently",
                        "{label}"
                    );
                    assert_eq!(failure.at, SAMPLED, "{label}: the listing's own instant");
                }
                other => panic!("{label}: a disputed listing fact is Unknown, got {other:?}"),
            }
        }
        assert!(matches!(row.head, GitAnswer::Unknown(_)), "{label}");
        assert_eq!(
            row.tree,
            TreeKind::Working,
            "{label}: both entries say it is not bare"
        );
        assert_eq!(
            row.created,
            GitAnswer::known(Timestamp::new(8), SAMPLED),
            "{label}: the row's own observations are not disputed"
        );
        assert_eq!(
            row.folder,
            GitAnswer::known(FolderPresence::Present, SAMPLED),
            "{label}"
        );
        assert_eq!(
            row.listing, row_listing,
            "{label}: the retained sample and failure stand"
        );
        assert_eq!(
            crypt(&forward, PROJ).kind,
            CryptKind::Repository {
                base: project(fresh(Vec::new()), vec![]).base,
                listing: header_listing,
            },
            "{label}"
        );
        let main = chamber(&forward, PROJ, PROJ);
        assert_eq!(
            main.locked,
            GitAnswer::known(false, SAMPLED),
            "{label}: an uncontested row keeps its listing facts"
        );
        assert_eq!(main.head, GitAnswer::known(Some(oid()), SAMPLED), "{label}");
    }
}

#[test]
fn a_card_in_a_row_whose_entries_dispute_bare_is_never_offered_to_the_archive_in_either_order() {
    let worker = card("worker");
    let bare = ChamberEntry {
        path: path(PROJ_FIX),
        head: None,
        branch: None,
        bare: true,
        locked: false,
        prunable: false,
    };
    let working = entry(PROJ_FIX, Some("fix"));
    let locked = |mut entry: ChamberEntry| {
        entry.locked = true;
        entry
    };
    let run = |entries: Vec<ChamberEntry>| {
        World {
            repos: vec![main_checkout(PROJ), linked(PROJ_FIX, PROJ_FIX)],
            crypts: vec![project(fresh(entries), vec![])],
            ..World::default()
        }
        .session(&worker, "worker", PROJ_FIX, None)
        .run(raised(&[&worker]))
    };
    let main = || entry(PROJ, Some("main"));
    for (order, entries) in [
        ("bare first", vec![main(), bare.clone(), working.clone()]),
        ("working first", vec![working.clone(), main(), bare.clone()]),
    ] {
        let reconciled = run(entries);
        let row = chamber(&reconciled, PROJ, PROJ_FIX);
        assert_eq!(
            row.cards,
            vec![worker.clone()],
            "{order}: the row holds its Card"
        );
        match &row.tree {
            TreeKind::Disputed(failure) => assert_eq!(
                failure.found, "the listing names it twice, differently",
                "{order}"
            ),
            other => panic!("{order}: disputed, never read as either, got {other:?}"),
        }
        assert!(!row.main, "{order}");
        assert!(
            matches!(row.locked, GitAnswer::Unknown(_)),
            "{order}: its listing facts are disputed too"
        );
        assert!(
            reconciled.derived.linked_chamber_of().is_empty(),
            "{order}: disputed bare evidence is no linked evidence"
        );
    }

    // Controls in the same world: entries that agree on bare decide it, however else they
    // differ, and a single non-bare entry is linked evidence.
    let linked_map = BTreeMap::from([(worker.clone(), ChamberId::new(path(PROJ_FIX)))]);
    let agreeing = run(vec![main(), working.clone(), locked(working.clone())]);
    assert_eq!(chamber(&agreeing, PROJ, PROJ_FIX).tree, TreeKind::Working);
    assert_eq!(agreeing.derived.linked_chamber_of(), linked_map);
    let all_bare = run(vec![main(), bare.clone(), locked(bare.clone())]);
    assert_eq!(chamber(&all_bare, PROJ, PROJ_FIX).tree, TreeKind::Bare);
    assert!(all_bare.derived.linked_chamber_of().is_empty());
    let single = run(vec![main(), working]);
    assert_eq!(single.derived.linked_chamber_of(), linked_map);
}

#[test]
fn a_card_in_a_bare_hubs_own_row_is_never_offered_to_the_archive() {
    const HUB: &str = "/w/hub.git";
    const LINKED: &str = "/w/hub-work";
    let in_hub = card("in-hub");
    let worker = card("worker");
    let observation = CryptObservation {
        root: CryptId::new(path(HUB)),
        listing: fresh(vec![
            ChamberEntry {
                path: path(HUB),
                head: None,
                branch: None,
                bare: true,
                locked: false,
                prunable: false,
            },
            entry(LINKED, Some("work")),
        ]),
        chambers: BTreeMap::new(),
        base: GitAnswer::NotAsked,
        branches: GitAnswer::NotAsked,
    };
    let world = World {
        repos: vec![
            RepoResolution {
                folder: path(HUB),
                outcome: RepoOutcome::PlainFolder,
            },
            RepoResolution {
                folder: path(LINKED),
                outcome: RepoOutcome::Repository {
                    root: path(HUB),
                    toplevel: path(LINKED),
                    worktree: Some(WorktreeBadge::from_untrusted("hub-work", "work")),
                },
            },
        ],
        crypts: vec![observation],
        ..World::default()
    }
    .session(&in_hub, "in hub", HUB, None)
    .session(&worker, "worker", LINKED, None);
    let reconciled = world.run(raised(&[&in_hub, &worker]));
    assert_eq!(
        chamber(&reconciled, HUB, HUB).cards,
        vec![in_hub],
        "the bare row holds its Card"
    );
    assert_eq!(
        chamber(&reconciled, HUB, LINKED).cards,
        vec![worker.clone()]
    );
    assert_eq!(
        reconciled.derived.linked_chamber_of(),
        BTreeMap::from([(worker, ChamberId::new(path(LINKED)))]),
        "the occupied bare row is never in the archive's map"
    );
}
