//! Arc 17 (`ADR-0035`, Q10, step0-r2 F-5): a worktree's **short name**, computed by `reconcile`'s
//! Rule G from the project's whole listing and its `[worktrees] hide` globs, before visibility.
//!
//! The prefix is shared by every listed worktree folder no hide glob matches, occupied or not,
//! plus the main checkout's folder counted as `<name>-`, cut after its last `-`; the main checkout
//! reads `main`; a name the prefix would empty, or that does not start with it, stays whole.
//! Every test drives the public `reconcile` and reads only the drawn rows.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, ChamberId, CryptId, HarnessKind, SessionId, SessionListing, TickId, Timestamp,
    TrackingState, TrackingStateParts, WorktreeBadge,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::{
    BranchName, ChamberEntry, ChamberFacts, ChamberObservation, CryptObservation, GitAnswer,
    Listing,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    Evidence, FocusReading, HarnessObservation, HarnessReach, Pid, ProcessObservation,
    SessionSignal, SignalSource,
};
use agentlemancer_core::reconcile::{
    PortReach, Reconciled, RepoOutcome, RepoResolution, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{ElapsedMillis, SampleReach};

const NOW: i64 = 1_700_000_000_000;
const SAMPLED: ElapsedMillis = ElapsedMillis::new(40);

/// One repository: its main checkout at `root`, then its linked worktrees, each `(path, hidden by
/// a glob)`; and the live Sessions `(session, folder)` occupying some of them.
struct Project {
    root: &'static str,
    worktrees: Vec<(&'static str, bool)>,
    sessions: Vec<(&'static str, &'static str)>,
    collapsed: bool,
}

impl Project {
    fn new(root: &'static str, worktrees: &[(&'static str, bool)]) -> Self {
        Self {
            root,
            worktrees: worktrees.to_vec(),
            sessions: Vec::new(),
            collapsed: false,
        }
    }

    fn with_agent(mut self, session: &'static str, folder: &'static str) -> Self {
        self.sessions.push((session, folder));
        self
    }

    fn collapsed(mut self) -> Self {
        self.collapsed = true;
        self
    }

    fn card(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    fn snapshot(&self) -> TickSnapshot {
        let entry = |at: &str, branch: &str| ChamberEntry {
            path: PathBuf::from(at),
            head: None,
            branch: Some(BranchName::new(branch.to_owned())),
            bare: false,
            locked: false,
            prunable: false,
        };
        let mut entries = vec![entry(self.root, "main")];
        let mut chambers = BTreeMap::new();
        chambers.insert(ChamberId::new(PathBuf::from(self.root)), observed(false));
        for (index, (at, hidden)) in self.worktrees.iter().enumerate() {
            entries.push(entry(at, &format!("b{index}")));
            chambers.insert(ChamberId::new(PathBuf::from(at)), observed(*hidden));
        }
        let mut sessions = Vec::new();
        let mut signals = Vec::new();
        let mut processes = Vec::new();
        let mut repos = Vec::new();
        for (index, (session, folder)) in self.sessions.iter().enumerate() {
            let pid = Pid::new(5_000 + u32::try_from(index).unwrap_or(0));
            let id = Self::card(session);
            sessions.push(SessionListing {
                id: id.clone(),
                title: (*session).to_owned(),
                title_is_derived: false,
                folder: PathBuf::from(folder),
                last_active: Some(Timestamp::new(NOW - 1_000)),
            });
            signals.push(SessionSignal {
                session: id.session.clone(),
                source: SignalSource::StatusFile,
                observed_at: Some(Timestamp::new(NOW - 1_000)),
                evidence: Evidence::Process { pid },
            });
            processes.push(ProcessObservation {
                pid,
                tty: None,
                command: "claude".to_owned(),
                args: "claude".to_owned(),
                harness: Some(HarnessKind::ClaudeCode),
                forwards_sessions: false,
                names_session: None,
            });
            repos.push(RepoResolution {
                folder: PathBuf::from(folder),
                outcome: RepoOutcome::Repository {
                    root: PathBuf::from(self.root),
                    toplevel: PathBuf::from(folder),
                    worktree: (*folder != self.root)
                        .then(|| WorktreeBadge::from_untrusted("wt", "branch")),
                },
            });
        }
        TickSnapshot {
            tick: TickId::new(3),
            now: Timestamp::new(NOW),
            panes: Vec::new(),
            panes_reach: PortReach::Read,
            processes,
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: vec![HarnessObservation {
                harness: HarnessKind::ClaudeCode,
                at: Timestamp::new(NOW),
                reach: HarnessReach::Read,
                sessions,
                signals,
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
            focus: FocusReading::NoClients,
            delivery_watermark: None,
            plain_folders: BTreeMap::new(),
            crypts: vec![CryptObservation {
                root: CryptId::new(PathBuf::from(self.root)),
                listing: Listing::Fresh {
                    entries,
                    sampled: SAMPLED,
                },
                chambers,
                base: GitAnswer::NotAsked,
                branches: GitAnswer::NotAsked,
            }],
        }
    }

    fn tracking(&self) -> TrackingState {
        let root = CryptId::new(PathBuf::from(self.root));
        TrackingState::from_parts(TrackingStateParts {
            tracked: self
                .sessions
                .iter()
                .map(|(session, _)| Self::card(session))
                .collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![root.clone()],
            collapsed: if self.collapsed {
                BTreeSet::from([root])
            } else {
                BTreeSet::new()
            },
            card_order: BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: BTreeMap::new(),
            crypts_added: BTreeSet::new(),
            crypts_hidden: BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    fn run(&self) -> Reconciled {
        reconcile(
            &self.snapshot(),
            &FoldedEvents::new(),
            self.tracking(),
            &RuleSet::new(Vec::new()),
        )
    }

    /// Every drawn row of this project, `(folder name, short name)`, in drawn order.
    fn shorts(&self) -> Vec<(String, String)> {
        let reconciled = self.run();
        let root = CryptId::new(PathBuf::from(self.root));
        match reconciled
            .derived
            .crypts
            .iter()
            .find(|crypt| crypt.id == root)
        {
            Some(crypt) => crypt
                .chambers
                .iter()
                .map(|row| (row.title.clone(), row.short.clone()))
                .collect(),
            None => panic!("{} must be drawn", self.root),
        }
    }

    /// The short name of the drawn row titled `title`.
    fn short_of(&self, title: &str) -> String {
        match self.shorts().into_iter().find(|(name, _)| name == title) {
            Some((_, short)) => short,
            None => panic!("{title} must be drawn: {:?}", self.shorts()),
        }
    }
}

fn observed(hidden_by_glob: bool) -> ChamberObservation {
    ChamberObservation {
        hidden_by_glob,
        folder: GitAnswer::NotAsked,
        created: GitAnswer::NotAsked,
        facts: ChamberFacts::not_asked(),
    }
}

#[test]
fn the_main_checkout_is_main_and_a_shared_prefix_is_cut() {
    let project = Project::new(
        "/w/agentlemancer",
        &[
            ("/w/agentlemancer-spike-layout", false),
            ("/w/agentlemancer-fix", false),
        ],
    );
    let shorts: BTreeMap<String, String> = project.shorts().into_iter().collect();
    assert_eq!(
        shorts.get("agentlemancer").map(String::as_str),
        Some("main")
    );
    assert_eq!(
        shorts.get("agentlemancer-spike-layout").map(String::as_str),
        Some("spike-layout")
    );
    assert_eq!(
        shorts.get("agentlemancer-fix").map(String::as_str),
        Some("fix")
    );
}

#[test]
fn hidden_run_worktrees_do_not_erase_the_prefix() {
    // topocraft-rs (Q10): three hidden `workspace` run folders would otherwise share nothing with
    // `topocraft-`.
    let project = Project::new(
        "/g/topocraft-rs",
        &[
            ("/g/topocraft-d79", false),
            ("/g/runs/a/workspace", true),
            ("/g/runs/b/workspace", true),
            ("/g/runs/c/workspace", true),
        ],
    );
    assert_eq!(
        project.shorts(),
        vec![
            ("topocraft-rs".to_owned(), "main".to_owned()),
            ("topocraft-d79".to_owned(), "d79".to_owned()),
        ]
    );
}

#[test]
fn a_linked_worktree_sharing_nothing_with_the_main_folder_stays_whole_and_so_do_the_others() {
    let project = Project::new(
        "/w/agentlemancer",
        &[("/w/scratch", false), ("/w/agentlemancer-spike", false)],
    );
    assert_eq!(project.short_of("scratch"), "scratch");
    assert_eq!(
        project.short_of("agentlemancer-spike"),
        "agentlemancer-spike"
    );
    assert_eq!(project.short_of("agentlemancer"), "main");
}

#[test]
fn a_name_equal_to_the_prefix_stays_whole() {
    let project = Project::new("/w/proj", &[("/w/x/proj-", false), ("/w/proj-fix", false)]);
    assert_eq!(project.short_of("proj-"), "proj-");
    assert_eq!(project.short_of("proj-fix"), "fix");
}

#[test]
fn a_shared_prefix_with_multiple_dashes_is_cut_after_its_last_dash() {
    // Saboteur S-9 (Q10; ADR-0035 X4 (5)): the shared prefix `topocraft-rs-` holds two
    // dashes; the name is cut after the last, never the first (`rs-fix`).
    let project = Project::new(
        "/w/topocraft-rs",
        &[
            ("/w/topocraft-rs-fix", false),
            ("/w/topocraft-rs-review", false),
        ],
    );
    assert_eq!(project.short_of("topocraft-rs-fix"), "fix");
    assert_eq!(project.short_of("topocraft-rs-review"), "review");
}

#[test]
fn uuid_named_worktrees_stay_whole() {
    let first = "3f2a9c1e-8b4d-4c2e-9f1a-2b3c4d5e6f70";
    let second = "3f2a9c1e-77aa-4c2e-9f1a-0a0b0c0d0e0f";
    let project = Project::new(
        "/w/proj",
        &[
            ("/w/.wt/3f2a9c1e-8b4d-4c2e-9f1a-2b3c4d5e6f70", false),
            ("/w/.wt/3f2a9c1e-77aa-4c2e-9f1a-0a0b0c0d0e0f", false),
        ],
    );
    assert_eq!(project.short_of(first), first);
    assert_eq!(project.short_of(second), second);
}

#[test]
fn hide_glob_worktrees_that_break_the_prefix_change_no_short_name_occupied_or_not() {
    let base = || {
        Project::new(
            "/w/proj",
            &[
                ("/w/proj-fix", false),
                ("/w/proj-old", false),
                ("/w/tmp/workspace", true),
                ("/w/proj-hidden", true),
            ],
        )
    };
    let unoccupied = base();
    assert_eq!(
        unoccupied.shorts(),
        vec![
            ("proj".to_owned(), "main".to_owned()),
            ("proj-fix".to_owned(), "fix".to_owned()),
            ("proj-old".to_owned(), "old".to_owned()),
        ],
        "hidden rows are not drawn, and the prefix ignores them"
    );

    // An agent arriving in each hidden worktree draws it (V8); every short name stays.
    let occupied = base()
        .with_agent("s-workspace", "/w/tmp/workspace")
        .with_agent("s-hidden", "/w/proj-hidden");
    assert_eq!(occupied.short_of("workspace"), "workspace");
    assert_eq!(occupied.short_of("proj-hidden"), "hidden");
    assert_eq!(occupied.short_of("proj-fix"), "fix");
    assert_eq!(occupied.short_of("proj-old"), "old");
    assert_eq!(occupied.short_of("proj"), "main");
}

#[test]
fn an_agent_in_a_shown_worktree_or_a_collapsed_project_changes_no_short_name() {
    let plain = Project::new("/w/proj", &[("/w/proj-fix", false), ("/w/proj-old", false)]);
    let expected = plain.shorts();
    let occupied = Project::new("/w/proj", &[("/w/proj-fix", false), ("/w/proj-old", false)])
        .with_agent("s1", "/w/proj-fix");
    assert_eq!(occupied.shorts(), expected);
    let collapsed =
        Project::new("/w/proj", &[("/w/proj-fix", false), ("/w/proj-old", false)]).collapsed();
    assert_eq!(collapsed.shorts(), expected);
}

#[test]
fn names_diverging_inside_a_multibyte_character_cut_on_a_character_boundary() {
    // `é` (C3 A9) and `ê` (C3 AA) share their first byte: a byte-counted prefix would end inside
    // the character.
    let project = Project::new("/w/proj", &[("/w/proj-é", false), ("/w/proj-ê", false)]);
    assert_eq!(project.short_of("proj-é"), "é");
    assert_eq!(project.short_of("proj-ê"), "ê");
    let no_main_dash = Project::new("/w/é", &[("/w/éa-x", false), ("/w/êa-y", false)]);
    assert_eq!(no_main_dash.short_of("éa-x"), "éa-x");
    assert_eq!(no_main_dash.short_of("êa-y"), "êa-y");
}

#[test]
fn a_plain_folder_projects_row_is_its_title() {
    let id = Project::card("notes");
    let mut snapshot = Project::new("/w/unused", &[]).snapshot();
    snapshot.crypts.clear();
    snapshot.programs[0].sessions.push(SessionListing {
        id: id.clone(),
        title: "notes".to_owned(),
        title_is_derived: false,
        folder: PathBuf::from("/w/notes"),
        last_active: Some(Timestamp::new(NOW - 1_000)),
    });
    snapshot.repos.push(RepoResolution {
        folder: PathBuf::from("/w/notes"),
        outcome: RepoOutcome::PlainFolder,
    });
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: BTreeSet::from([id]),
        buried: BTreeSet::new(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: std::collections::BTreeSet::new(),
    });
    let reconciled = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking,
        &RuleSet::new(Vec::new()),
    );
    let root = CryptId::new(PathBuf::from("/w/notes"));
    let row = reconciled
        .derived
        .crypts
        .iter()
        .find(|crypt| crypt.id == root)
        .and_then(|crypt| crypt.chambers.first());
    assert_eq!(
        row.map(|row| (row.title.as_str(), row.short.as_str())),
        Some(("notes", "notes"))
    );
}
