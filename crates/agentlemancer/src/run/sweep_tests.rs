//! `ADR-0045`: the shell around `R` — the survey and the run — over a scripted
//! runner (no git) and a scripted spawner (a job that cannot start, a job that panics). Every case
//! reaches the settle functions the way production does: a thread answers with a `Wake::Swept`
//! and the shell settles it. Inline under `run` because it drives `Shell`'s private fields.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentlemancer_core::domain::{
    Card, CardId, CardLineage, CardState, Chamber, ChamberId, Crypt, CryptId, CryptKind,
    DetachedHeadFacts, HarnessKind, ListingProvenance, ListingState, SessionId, Standing,
    StateReason, TickId, TrackingState, TrackingStateParts, TreeKind,
};
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchName, ChamberFacts, FolderPresence, GitAnswer, GitFailure,
    MergeState, Oid,
};
use agentlemancer_core::github::PrAnswer;
use agentlemancer_core::plan::SweepPick;
use agentlemancer_core::ports::HarnessReach;
use agentlemancer_core::reconcile::Derived;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_remove::{
    BranchChoice, KeepReason, OwnWork, PhysicalFolder, RemovalFacts, RemovalRefusal, RepoReading,
    WorktreeRemoval,
};
use agentlemancer_ui::{KeyCode, KeyEvent, KeyModifiers, NoticeSeverity, Selection};
use tempfile::TempDir;

use super::Shell;
use super::go_to_worktree_tests::shell;
use crate::poll::Wake;
use crate::removal::{Branch, Worktree};
use crate::sweep::{Seat, Spawner, SweepRunner, SweepWake};

const ROOT: &str = "/w/repo";
const AT: ElapsedMillis = ElapsedMillis::new(0);

fn folder(short: &str) -> PathBuf {
    PathBuf::from(format!("{ROOT}-{short}"))
}

fn oid() -> Oid {
    Oid::parse(&"a".repeat(40)).unwrap_or_else(|| panic!("a full id"))
}

/// What the scripted git says about a worktree Rule Rw would let go, keeping its branch.
fn facts_for(short: &str) -> RemovalFacts {
    let path = folder(short);
    RemovalFacts {
        folder: GitAnswer::known(FolderPresence::Present, AT),
        repo: RepoReading::Repository {
            root: PathBuf::from(ROOT),
            toplevel: path.clone(),
        },
        listed: Ok(vec![PathBuf::from(ROOT), path.clone()]),
        detached_head: Some(DetachedHeadFacts {
            unreferenced_commits: 0,
        }),
        branch: Some(BranchName::new(short.to_owned())),
        tip: Some(oid()),
        base: GitAnswer::known(
            BaseBranch {
                name: BranchName::new("main".to_owned()),
                tip: Oid::parse(&"b".repeat(40)).unwrap_or_else(|| panic!("a full id")),
                source: BaseSource::Main,
            },
            AT,
        ),
        merge: GitAnswer::known(MergeState::Unmerged, AT),
        own_work: GitAnswer::known(OwnWork::Recorded { newest: oid() }, AT),
        pr: PrAnswer::NotAsked,
        panes: Vec::new(),
        uncarded_agents: Vec::new(),
        working_folders: BTreeMap::new(),
        catalogs: Vec::new(),
        physical: BTreeMap::from([(path.clone(), PhysicalFolder::Resolved(path))]),
        creating: None,
        sweeping: None,
    }
}

fn unlisted(short: &str) -> RemovalFacts {
    RemovalFacts {
        listed: Err(GitFailure {
            expected: "the worktree listing".to_owned(),
            found: "scripted failure".to_owned(),
            at: AT,
        }),
        ..facts_for(short)
    }
}

/// How the scripted runner answers.
#[derive(Default)]
struct Script {
    /// Folders whose observation is the failing listing.
    unlisted: Vec<PathBuf>,
    /// Folders whose `git worktree remove` the script refuses (not gone).
    refuse: Vec<PathBuf>,
    /// Stages that panic on a folder: `("observe" | "remove" | "branch", folder)`.
    panic_at: Vec<(&'static str, PathBuf)>,
    /// Every call, in order.
    calls: Mutex<Vec<String>>,
}

impl Script {
    fn log(&self, call: String) {
        if let Ok(mut calls) = self.calls.lock() {
            calls.push(call);
        }
    }
}

impl SweepRunner for Script {
    fn observe(&self, folder: &Path) -> RemovalFacts {
        self.log(format!("observe {}", folder.display()));
        assert!(
            !self
                .panic_at
                .iter()
                .any(|(stage, at)| *stage == "observe" && at == folder),
            "scripted observe panic"
        );
        let short = folder
            .to_string_lossy()
            .rsplit('-')
            .next()
            .unwrap_or_default()
            .to_owned();
        if self.unlisted.iter().any(|at| at == folder) {
            unlisted(&short)
        } else {
            facts_for(&short)
        }
    }

    fn remove(&self, removal: &WorktreeRemoval) -> (Worktree, Option<Branch>) {
        let at = removal.target().toplevel().to_path_buf();
        self.log(format!("remove {}", at.display()));
        assert!(
            !self
                .panic_at
                .iter()
                .any(|(stage, folder)| *stage == "remove" && *folder == at),
            "scripted remove panic"
        );
        if self.refuse.contains(&at) {
            return (
                Worktree::AfterError {
                    said: crate::removal::RemoverSaid::of(
                        &agentlemancer_core::ports::WorktreeRemoveError::CommandFailed {
                            argv: vec!["worktree".to_owned(), "remove".to_owned()],
                            stderr: "fatal: scripted refusal".to_owned(),
                        },
                    ),
                    world: crate::removal::WorktreeWorld {
                        listed: Ok(true),
                        folder: GitAnswer::known(FolderPresence::Present, AT),
                    },
                },
                Some(Branch::None),
            );
        }
        (Worktree::Removed, None)
    }

    fn branch(&self, removal: &WorktreeRemoval) -> Branch {
        let at = removal.target().toplevel().to_path_buf();
        self.log(format!("branch {}", at.display()));
        assert!(
            !self
                .panic_at
                .iter()
                .any(|(stage, folder)| *stage == "branch" && *folder == at),
            "scripted branch panic"
        );
        Branch::Kept {
            branch: BranchName::new("kept".to_owned()),
            why: KeepReason::NotProven,
        }
    }
}

/// Starts every job on a thread of its own, except the numbered ones (1-based, in the order the
/// shell asks): those fail to start, and their closure never runs.
struct Spawns {
    fail: Vec<usize>,
    count: Mutex<usize>,
}

impl Spawner for Spawns {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> std::io::Result<()> {
        let nth = self.count.lock().map_or(0, |mut count| {
            *count += 1;
            *count
        });
        if self.fail.contains(&nth) {
            return Err(std::io::Error::other("scripted: no thread"));
        }
        std::thread::Builder::new().spawn(job).map(|_| ())
    }
}

fn repository() -> Derived {
    let chamber = |path: PathBuf, main: bool, cards: &[&CardId]| Chamber {
        id: ChamberId::new(path.clone()),
        short: if main {
            "main".to_owned()
        } else {
            path.to_string_lossy()
                .rsplit('-')
                .next()
                .unwrap_or_default()
                .to_owned()
        },
        title: path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        branch: None,
        main,
        tree: TreeKind::Working,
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
        cards: cards.iter().map(|card| (*card).clone()).collect(),
        places: Vec::new(),
    };
    let dead = dead_card_id();
    Derived {
        tick: TickId::new(1),
        crypts: vec![Crypt {
            id: CryptId::new(PathBuf::from(ROOT)),
            title: "repo".to_owned(),
            kind: CryptKind::Repository {
                base: GitAnswer::NotAsked,
                listing: ListingState::NotAsked,
            },
            hidden: false,
            chambers: vec![
                chamber(PathBuf::from(ROOT), true, &[]),
                chamber(folder("alpha"), false, &[]),
                chamber(folder("beta"), false, &[&dead]),
                chamber(folder("gamma"), false, &[]),
            ],
            cards: vec![dead.clone()],
        }],
        cards: vec![Card {
            id: dead,
            state: CardState::Dead,
            reason: StateReason::NoLiveProcess,
            cause: None,
            pane: None,
            agent: None,
            title: "the dead agent in beta".to_owned(),
            folder: folder("beta"),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: CardLineage::default(),
        }],
        hidden_crypts: Vec::new(),
    }
}

/// Tracking that has `raised` Raised.
fn tracking_of(raised: &[CardId]) -> TrackingState {
    tracking_with(raised, &[])
}

/// Tracking that has `raised` Raised and `buried` Buried.
fn tracking_with(raised: &[CardId], buried: &[CardId]) -> TrackingState {
    TrackingState::from_parts(TrackingStateParts {
        tracked: raised.iter().cloned().collect(),
        buried: buried.iter().cloned().collect(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: Vec::new(),
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::new(),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    })
}

fn dead_card_id() -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("dead-in-beta".to_owned()),
    }
}

struct Rig {
    _dir: TempDir,
    shell: Shell,
    wakes: Receiver<Wake>,
    _sender: Sender<Wake>,
    script: Arc<Script>,
}

impl Rig {
    fn new(script: Script, fail_spawns: Vec<usize>) -> Self {
        let dir = TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let (mut shell, _mux) = shell(&dir);
        let (sender, wakes) = mpsc::channel();
        shell.wake = Some(sender.clone());
        shell.derived = repository();
        shell.catalogs = HarnessKind::ALL
            .map(|harness| (harness, HarnessReach::Read))
            .to_vec();
        shell.tracking = tracking_of(&[dead_card_id()]);
        shell.ui.set_frame_size(92, 40);
        shell
            .ui
            .select(Selection::Crypt(CryptId::new(PathBuf::from(ROOT))));
        let script = Arc::new(script);
        shell.sweep = Seat::with(
            Arc::clone(&script) as Arc<dyn SweepRunner>,
            Arc::new(Spawns {
                fail: fail_spawns,
                count: Mutex::new(0),
            }),
        );
        Self {
            _dir: dir,
            shell,
            wakes,
            _sender: sender,
            script,
        }
    }

    fn pick(short: &str) -> SweepPick {
        SweepPick {
            folder: folder(short),
            choice: BranchChoice::NotProven {
                branch: BranchName::new(short.to_owned()),
            },
            open_panes: (0, Vec::new()),
            buried: 0,
        }
    }

    /// Settles every answer until the run is over.
    fn pump(&mut self) {
        while self.shell.sweep.run.is_some() {
            match self.wakes.recv_timeout(Duration::from_secs(30)) {
                Ok(Wake::Swept(wake)) => self.shell.settle_sweep(*wake),
                other => panic!("a Wake::Swept arrives while a run is in flight: {other:?}"),
            }
        }
    }

    fn run(&mut self, shorts: &[&str]) {
        let picks = shorts.iter().map(|short| Self::pick(short)).collect();
        self.shell.start_sweep("repo".to_owned(), picks);
    }

    fn report_rows(&self) -> Vec<(String, bool, Vec<String>)> {
        self.shell
            .ui
            .sweep_report()
            .map_or_else(Vec::new, |report| {
                report
                    .rows
                    .iter()
                    .map(|row| (row.name.clone(), row.clean, row.lines.clone()))
                    .collect()
            })
    }

    fn summary(&self) -> String {
        self.shell
            .ui
            .sweep_report()
            .map_or_else(String::new, |report| report.summary.clone())
    }

    fn calls(&self) -> Vec<String> {
        self.script
            .calls
            .lock()
            .map_or_else(|_| Vec::new(), |calls| calls.clone())
    }

    fn generation(&self) -> u64 {
        self.shell
            .runtime
            .as_ref()
            .map_or(0, |runtime| runtime.schedule.generation().as_u64())
    }
}

#[test]
fn rows_go_one_at_a_time_in_order_and_the_gate_holds_until_the_last_is_settled() {
    let mut rig = Rig::new(Script::default(), Vec::new());
    let before = rig.generation();
    rig.run(&["alpha", "gamma"]);
    assert_eq!(rig.shell.sweep.running_project(), Some("repo"));
    assert_eq!(
        rig.shell.removal_facts(&folder("beta")).sweeping,
        Some("repo".to_owned()),
        "d's facts say a sweep is running: gate 5″ refuses"
    );
    rig.pump();
    assert_eq!(
        rig.shell.sweep.running_project(),
        None,
        "finish releases the gate"
    );
    assert_eq!(
        rig.calls(),
        [
            format!("observe {}", folder("alpha").display()),
            format!("remove {}", folder("alpha").display()),
            format!("branch {}", folder("alpha").display()),
            format!("observe {}", folder("gamma").display()),
            format!("remove {}", folder("gamma").display()),
            format!("branch {}", folder("gamma").display()),
        ],
        "each row is observed, removed and branched before the next starts"
    );
    assert_eq!(
        rig.generation(),
        before + 2,
        "each removal advanced the action generation"
    );
    let rows = rig.report_rows();
    assert_eq!(
        rows.iter().map(|row| row.0.as_str()).collect::<Vec<_>>(),
        ["repo-alpha", "repo-gamma"]
    );
    assert!(rig.shell.ui.flash().is_some_and(|flash| {
        flash
            .text
            .full
            .starts_with("swept repo: 2 of 2 worktrees removed")
    }));
    assert!(rig.shell.removal_facts(&folder("beta")).sweeping.is_none());
}

#[test]
fn a_row_rule_rw_refuses_at_its_turn_is_reported_and_the_rest_still_go() {
    let script = Script {
        unlisted: vec![folder("alpha")],
        ..Script::default()
    };
    let mut rig = Rig::new(script, Vec::new());
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let calls = rig.calls();
    assert!(
        !calls
            .iter()
            .any(|call| call == &format!("remove {}", folder("alpha").display()))
    );
    assert!(calls.contains(&format!("remove {}", folder("gamma").display())));
    let rows = rig.report_rows();
    assert_eq!(rows.len(), 2);
    assert!(
        !rows[0].1
            && rows[0]
                .2
                .iter()
                .any(|line| line.contains("could not list the worktrees")),
        "{rows:?}"
    );
    assert!(rows[1].0.ends_with("gamma"));
    let notices = &rig.shell.action_failures;
    assert_eq!(notices.len(), 1);
    assert_eq!(notices[0].severity, NoticeSeverity::Degraded);
    assert!(notices[0].detail.contains("last sweep"));
}

#[test]
fn a_removal_git_refuses_is_read_back_and_the_next_row_goes() {
    let script = Script {
        refuse: vec![folder("alpha")],
        ..Script::default()
    };
    let mut rig = Rig::new(script, Vec::new());
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].1, "git's refusal is not clean: {rows:?}");
    assert!(
        rows[0]
            .2
            .iter()
            .any(|line| line.contains("scripted refusal")),
        "git's own words are kept: {rows:?}"
    );
    assert!(
        rig.calls()
            .contains(&format!("remove {}", folder("gamma").display())),
        "the refused first row does not stop the sweep"
    );
}

#[test]
fn the_bury_lands_in_the_tracking_of_the_moment_and_on_disk() {
    let mut rig = Rig::new(Script::default(), Vec::new());
    // The cockpit changed its tracking after the Yes: that Raise must survive the Bury.
    let other = CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new("raised-meanwhile".to_owned()),
    };
    rig.run(&["beta"]);
    rig.shell.tracking = tracking_of(&[dead_card_id(), other.clone()]);
    rig.pump();
    assert!(
        rig.shell.tracking.is_buried(&dead_card_id()),
        "the Dead Card is Buried"
    );
    assert_eq!(
        rig.shell.tracking.standing(&other),
        Some(Standing::Raised),
        "a change made meanwhile is kept"
    );
    let on_disk = rig
        .shell
        .store
        .load()
        .unwrap_or_else(|error| panic!("state.json: {error:?}"));
    assert!(on_disk.is_buried(&dead_card_id()), "the Bury is on disk");
    assert!(rig.shell.undo.is_none(), "a removal leaves nothing for u");
}

#[test]
fn a_raise_landing_between_the_survey_of_the_row_and_its_removal_survives_the_bury() {
    let mut rig = Rig::new(Script::default(), Vec::new());
    let other = CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new("raised-between".to_owned()),
    };
    rig.run(&["beta"]);
    // The row's fresh facts are settled and Rule Rw has planned the removal on this tracking;
    // only then does the cockpit Raise another Card. The Bury must land in the tracking of the
    // moment of the Bury, not in the one the removal was planned on.
    match rig.wakes.recv_timeout(Duration::from_secs(30)) {
        Ok(Wake::Swept(wake)) => rig.shell.settle_sweep(*wake),
        other => panic!("the row's observation arrives: {other:?}"),
    }
    rig.shell.tracking = tracking_of(&[dead_card_id(), other.clone()]);
    rig.pump();
    assert!(rig.shell.tracking.is_buried(&dead_card_id()));
    assert_eq!(
        rig.shell.tracking.standing(&other),
        Some(Standing::Raised),
        "a Raise made after the plan is kept in memory"
    );
    let on_disk = rig
        .shell
        .store
        .load()
        .unwrap_or_else(|error| panic!("state.json: {error:?}"));
    assert!(on_disk.is_buried(&dead_card_id()));
    assert_eq!(
        on_disk.standing(&other),
        Some(Standing::Raised),
        "and on disk"
    );
}

#[test]
fn the_sweeps_yes_clears_an_earned_undo_and_u_is_then_ineffective() {
    use agentlemancer_core::plan::{Intent, UndoCandidate};
    let older = CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new("buried-before".to_owned()),
    };
    // A removal reaches the write; and a run whose every row Rule Rw refuses at its turn.
    for script in [
        Script::default(),
        Script {
            unlisted: vec![folder("beta")],
            ..Script::default()
        },
    ] {
        let mut rig = Rig::new(script, Vec::new());
        rig.shell.tracking = tracking_with(&[dead_card_id()], std::slice::from_ref(&older));
        rig.shell.undo = Some(UndoCandidate::Bury {
            card: older.clone(),
            previous: Standing::Raised,
            set_to: Standing::Buried,
        });
        assert_eq!(rig.shell.tracking.standing(&older), Some(Standing::Buried));

        rig.run(&["beta"]);
        assert!(rig.shell.undo.is_none(), "the sweep's Yes clears the slot");
        rig.pump();
        assert!(rig.shell.undo.is_none(), "and the run leaves nothing for u");

        rig.shell.act(Intent::Undo { candidate: None });
        assert_eq!(
            rig.shell.tracking.standing(&older),
            Some(Standing::Buried),
            "u restores nothing after a sweep"
        );
    }
}

#[test]
fn a_job_that_cannot_start_is_handled_by_its_stage_and_the_sweep_goes_on() {
    // Spawn 1 is alpha's observe: it cannot start.
    let mut rig = Rig::new(Script::default(), vec![1]);
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert_eq!(rows.len(), 2);
    assert!(
        rows[0].2[0].starts_with("could not start reading repo-alpha (scripted: no thread)")
            && rows[0].2[0].contains("agentlemancer wrote nothing for it"),
        "{rows:?}"
    );
    assert!(
        !rig.calls().iter().any(|call| call.contains("alpha")),
        "no git ran for alpha"
    );
    assert!(
        rig.calls()
            .contains(&format!("remove {}", folder("gamma").display()))
    );

    // Spawns 1 and 2 are alpha's observe and remove: the remove job cannot start, no git ran, and
    // the attempt is closed as not gone (one generation step).
    let mut rig = Rig::new(Script::default(), vec![2]);
    let before = rig.generation();
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert!(
        rows[0].2[0].starts_with("could not start the removal of repo-alpha")
            && rows[0].2[0].contains("agentlemancer ran no git for it"),
        "{rows:?}"
    );
    assert!(
        !rig.calls()
            .contains(&format!("remove {}", folder("alpha").display()))
    );
    assert_eq!(
        rig.generation(),
        before + 2,
        "the closed attempt and gamma's removal"
    );
    assert!(
        rig.calls()
            .contains(&format!("branch {}", folder("gamma").display()))
    );
}

#[test]
fn a_branch_job_that_cannot_start_after_the_removal_and_the_bury_reports_the_branch_unknown() {
    // Spawns: beta's observe (1), remove (2), branch (3, fails); gamma's observe (4) goes on.
    let mut rig = Rig::new(Script::default(), vec![3]);
    rig.run(&["beta", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert_eq!(rows.len(), 2);
    let text = rows[0].2.join("\n");
    assert!(!rows[0].1, "never clean: {text}");
    assert!(
        text.contains("removed"),
        "the worktree is reported removed: {text}"
    );
    assert!(
        text.contains(
            "the branch step could not be started (scripted: no thread); git branch -D never ran"
        ),
        "{text}"
    );
    assert!(
        rig.shell.tracking.is_buried(&dead_card_id()),
        "the Bury was made before the branch"
    );
    assert!(
        !rig.calls()
            .iter()
            .any(|call| call.starts_with("branch") && call.contains("beta"))
    );
    assert!(
        rig.calls()
            .contains(&format!("remove {}", folder("gamma").display())),
        "the next row still goes"
    );
    assert!(rig.shell.sweep.run.is_none());
}

#[test]
fn a_job_that_ends_without_an_answer_says_what_is_known_at_each_stage() {
    // observe panics: nothing was written.
    let mut rig = Rig::new(
        Script {
            panic_at: vec![("observe", folder("alpha"))],
            ..Script::default()
        },
        Vec::new(),
    );
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert!(
        rows[0].2[0].contains(
            "reading repo-alpha ended without an answer — agentlemancer wrote nothing for it"
        ),
        "{rows:?}"
    );
    assert!(
        rig.calls()
            .contains(&format!("remove {}", folder("gamma").display()))
    );

    // remove panics: whether it was removed is not known; nothing is claimed.
    let mut rig = Rig::new(
        Script {
            panic_at: vec![("remove", folder("alpha"))],
            ..Script::default()
        },
        Vec::new(),
    );
    rig.run(&["alpha", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    assert!(
        rows[0].2[0].contains("the removal of repo-alpha ended without an answer — whether it was removed is not known"),
        "{rows:?}"
    );
    assert!(!rows[0].1);
    assert_eq!(
        rig.summary(),
        "swept repo: 1 of 2 worktrees removed, 1 not known to be removed — ! for details",
        "a removal with no answer is counted neither removed nor erased"
    );

    // branch panics: the removal and the Bury are said, the branch is unknown.
    let mut rig = Rig::new(
        Script {
            panic_at: vec![("branch", folder("beta"))],
            ..Script::default()
        },
        Vec::new(),
    );
    rig.run(&["beta", "gamma"]);
    rig.pump();
    let rows = rig.report_rows();
    let text = rows[0].2.join("\n");
    assert!(text.contains("removed"), "{text}");
    assert!(
        text.contains(
            "the branch step ended without an answer — whether branch beta was deleted is not known"
        ),
        "{text}"
    );
    assert_eq!(
        rig.summary(),
        "swept repo: 2 of 2 worktrees removed — ! for details",
        "a lost branch step does not erase the known removals"
    );
    assert_eq!(rows.len(), 2);
    assert!(!rows[0].1 && rows[1].1, "{rows:?}");
    assert_eq!(
        rig.shell.sweep.running_project(),
        None,
        "a lost job cannot hold the gate"
    );
}

#[test]
fn an_answer_of_an_older_run_or_survey_is_dropped() {
    let mut rig = Rig::new(Script::default(), Vec::new());
    rig.run(&["alpha"]);
    let current = rig.shell.sweep.run.as_ref().map(|run| run.id);
    assert!(current.is_some());
    // A wake carrying another identity settles nothing.
    let stale = rig.shell.sweep.fresh();
    rig.shell.settle_sweep(SweepWake::Removed {
        id: stale,
        worktree: Worktree::Removed,
        not_gone: None,
    });
    rig.shell.settle_sweep(SweepWake::Lost {
        id: stale,
        stage: crate::sweep::Stage::Remove,
    });
    assert_eq!(
        rig.shell.sweep.run.as_ref().map(|run| run.rows.len()),
        Some(0)
    );
    rig.pump();
    assert_eq!(rig.report_rows().len(), 1);
}

#[test]
fn the_survey_settles_a_box_per_row_and_a_creation_or_a_run_in_flight_leaves_sweep() {
    let script = Script {
        unlisted: vec![folder("gamma")],
        ..Script::default()
    };
    let mut rig = Rig::new(script, Vec::new());
    let _ = rig
        .shell
        .on_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT));
    assert!(rig.shell.ui.sweep().is_some(), "R put the list in sweep");
    for _ in 0..3 {
        match rig.wakes.recv_timeout(Duration::from_secs(30)) {
            Ok(Wake::Swept(wake)) => rig.shell.settle_sweep(*wake),
            other => panic!("a surveyed row arrives: {other:?}"),
        }
    }
    let Some(sweep) = rig.shell.ui.sweep() else {
        panic!("still in sweep");
    };
    let verdicts: Vec<_> = sweep
        .rows
        .iter()
        .map(|(row, entry)| {
            (
                row.as_path().to_path_buf(),
                entry.verdict.is_some(),
                entry.checked,
            )
        })
        .collect();
    assert_eq!(
        verdicts.len(),
        4,
        "every worktree row is listed, the main checkout included"
    );
    assert!(
        verdicts
            .iter()
            .filter(|row| row.0 != Path::new(ROOT))
            .all(|row| row.1 && !row.2)
    );
    assert!(
        verdicts
            .iter()
            .any(|row| row.0 == Path::new(ROOT) && !row.1),
        "the main checkout is never surveyed"
    );
    let refusal = sweep
        .rows
        .get(&ChamberId::new(folder("gamma")))
        .and_then(|entry| entry.verdict.clone());
    assert!(matches!(
        refusal,
        Some(agentlemancer_core::sweep::SweepVerdict::Refused(
            RemovalRefusal::ListingUnread { .. }
        ))
    ));

    // A run in flight: `R` says so and leaves sweep.
    rig.run(&["alpha"]);
    rig.shell
        .ui
        .select(Selection::Crypt(CryptId::new(PathBuf::from(ROOT))));
    let _ = rig
        .shell
        .on_key(KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT));
    assert!(rig.shell.ui.sweep().is_none());
    assert!(
        rig.shell
            .ui
            .flash()
            .is_some_and(|flash| flash.text.full.contains("a sweep is running already"))
    );
    rig.pump();
}
