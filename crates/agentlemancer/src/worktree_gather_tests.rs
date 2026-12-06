//! Arc 15 slice 3 (`ADR-0032` "Two lanes in the gather worker"): the worktree lanes as the gather
//! runs them — discovery of sticky and added projects, the refs lane's retained topology, which
//! rows get filesystem reads and git calls, and the fact lane's bound and cache.
//!
//! Real `git` in a temp directory for the repositories; the mux, the process table and the
//! harness are fakes. Every git child — the test's own, the resolver's and the probe's — gets a
//! cleared environment bound to the temp directory. Controlled runners and metadata readers
//! record what was asked; none sleeps: a lane deadline is measured on the runner's own clock,
//! which moves only by what its calls consume.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::{
    CardId, Chamber, ChamberId, Crypt, CryptId, HarnessKind, ListingProvenance, SessionId,
    SessionListing, TickId, Timestamp, TrackingState, TrackingStateParts,
};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::git_facts::{FolderPresence, GitAnswer, GitFailure, Inapplicable, Listing};
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
use agentlemancer_core::ports::{Evidence, Pid, ProcessObservation, SessionSignal, SignalSource};
use agentlemancer_core::reconcile::{Derived, RepoOutcome, TickSnapshot, reconcile};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{
    DISCOVERY_INTERVAL_MILLIS, ElapsedMillis, SuccessfulCadence,
};
use agentlemancer_system::repo_cache::RepoCache;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_lanes::{
    FACT_ROWS_PER_GATHER, FsMetadata, WorktreeLaneState, WorktreeMetadata,
};
use agentlemancer_system::worktree_probe::{
    CALL_TIMEOUT, CallOutcome, ChildEnv, GitCall, GitCallKind, GitRunner, ProcessGitRunner,
    WorktreeProbe,
};

use crate::gather::{
    GatherCadences, Ports, WorktreeRequest, gather_measured, observe_worktrees,
    tracked_project_paths,
};
use crate::hide::HideSet;
use crate::test_doubles::StubAdapter;

const NOW: Timestamp = Timestamp::new(1_700_000_000_000);

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// A temp directory with a private home; every git the test itself runs is isolated to it.
struct Sandbox {
    _dir: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let dir = ok(tempfile::tempdir(), "temp dir");
        let root = ok(dir.path().canonicalize(), "canonical temp dir");
        let home = root.join("home");
        ok(std::fs::create_dir_all(&home), "home");
        Self {
            _dir: dir,
            root,
            home,
        }
    }

    /// `HOME`, every `XDG_*` base directory and `PI_CODING_AGENT_DIR` bound inside the sandbox,
    /// global and system git config neutralised ([`Self::config_guards`]), plus `PATH` to find
    /// `git`: the whole environment of every fixture git child.
    fn env(&self) -> Vec<(OsString, OsString)> {
        let bound = |name: &str, under: &str| (OsString::from(name), self.home.join(under).into());
        let mut env = vec![
            (OsString::from("HOME"), self.home.clone().into_os_string()),
            bound("XDG_CONFIG_HOME", ".config"),
            bound("XDG_DATA_HOME", ".local/share"),
            bound("XDG_STATE_HOME", ".local/state"),
            bound("XDG_CACHE_HOME", ".cache"),
            bound("XDG_RUNTIME_DIR", ".run"),
            bound("PI_CODING_AGENT_DIR", ".pi"),
        ];
        env.extend(self.config_guards());
        if let Some(path) = std::env::var_os("PATH") {
            env.push((OsString::from("PATH"), path));
        }
        env
    }

    /// No system config, and a global config that does not exist (`ADR-0032` "Testing the prime
    /// directive"): a fixture child reads neither the installation's nor the operator's.
    fn config_guards(&self) -> [(OsString, OsString); 2] {
        [
            (OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")),
            (
                OsString::from("GIT_CONFIG_GLOBAL"),
                self.home.join("absent").into_os_string(),
            ),
        ]
    }

    /// The fixture's repository resolver: its git children get [`Self::env`] and nothing else.
    fn repo_probe(&self) -> RepoProbe {
        RepoProbe::with_env(self.env())
    }

    /// The fact probe's child environment: production's allowlist and guards over
    /// [`Self::env`], which would drop the config guards, so the fixture sets them again.
    fn child_env(&self) -> ChildEnv {
        ChildEnv::from_parent(self.env()).with_fixture_vars(self.config_guards())
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let output = self.run_git(cwd, args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// What `git <args>` printed, trimmed.
    fn git_output(&self, cwd: &Path, args: &[&str]) -> String {
        let output = self.run_git(cwd, args);
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    fn run_git(&self, cwd: &Path, args: &[&str]) -> std::process::Output {
        ok(
            Command::new("git")
                .env_clear()
                .envs(self.env())
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@x.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "init.defaultBranch=main",
                ])
                .args(args)
                .current_dir(cwd)
                .output(),
            "git",
        )
    }

    /// A repository at `repo` with one commit and a linked worktree per name, beside it.
    fn repository(&self, name: &str, worktrees: &[&str]) -> PathBuf {
        let repo = self.root.join(name);
        self.git(&self.root, &["init", "--quiet", name]);
        ok(std::fs::write(repo.join("a.txt"), "a\n"), "file");
        self.git(&repo, &["add", "a.txt"]);
        self.git(&repo, &["commit", "--quiet", "-m", "a"]);
        for worktree in worktrees {
            let path = self.root.join(worktree);
            self.git(
                &repo,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "-b",
                    worktree,
                    &path.to_string_lossy(),
                ],
            );
        }
        repo
    }
}

/// What a controlled runner and metadata reader recorded, and what they were told to answer.
#[derive(Clone, Default)]
struct Record {
    calls: Arc<Mutex<Vec<(GitCallKind, PathBuf, Duration)>>>,
    reads: Arc<Mutex<Vec<PathBuf>>>,
    created_reads: Arc<Mutex<Vec<PathBuf>>>,
    fail: Arc<Mutex<Option<GitCallKind>>>,
    answers: Arc<Mutex<BTreeMap<GitCallKind, CallOutcome>>>,
    /// A controlled creation time per path; `None` answers that it cannot be read.
    created: Arc<Mutex<BTreeMap<PathBuf, Option<Timestamp>>>>,
    /// The controlled lane clock, once started: it moves only by what calls consume.
    clock: Arc<Mutex<Option<Instant>>>,
    /// What one call in a directory consumes of the controlled clock (others consume nothing).
    costs: Arc<Mutex<BTreeMap<PathBuf, Duration>>>,
    /// What one call of a kind in a directory consumes, ahead of the directory's own cost.
    kind_costs: Arc<Mutex<BTreeMap<(PathBuf, GitCallKind), Duration>>>,
}

impl Record {
    fn calls(&self) -> Vec<(GitCallKind, PathBuf, Duration)> {
        self.calls
            .lock()
            .map(|calls| calls.clone())
            .unwrap_or_default()
    }

    fn fact_calls_in(&self, path: &Path) -> usize {
        self.calls()
            .iter()
            .filter(|(kind, dir, _)| dir == path && !not_per_row(*kind))
            .count()
    }

    /// Every git call in `path`, whatever its lane.
    fn calls_in(&self, path: &Path) -> usize {
        self.calls()
            .iter()
            .filter(|(_, dir, _)| dir == path)
            .count()
    }

    /// How many refs-lane calls (`worktree list`, `for-each-ref`, the shallow check) ran.
    fn refs_calls(&self) -> usize {
        self.calls()
            .iter()
            .filter(|(kind, _, _)| {
                matches!(
                    kind,
                    GitCallKind::WorktreeList | GitCallKind::ForEachRef | GitCallKind::IsShallow
                )
            })
            .count()
    }

    fn reads(&self) -> BTreeSet<PathBuf> {
        self.reads
            .lock()
            .map(|reads| reads.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn created_reads(&self) -> BTreeSet<PathBuf> {
        self.created_reads
            .lock()
            .map(|reads| reads.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn clear(&self) {
        if let Ok(mut calls) = self.calls.lock() {
            calls.clear();
        }
        if let Ok(mut reads) = self.reads.lock() {
            reads.clear();
        }
        if let Ok(mut reads) = self.created_reads.lock() {
            reads.clear();
        }
    }

    fn fail(&self, kind: Option<GitCallKind>) {
        if let Ok(mut fail) = self.fail.lock() {
            *fail = kind;
        }
    }

    /// Answers every `kind` call with `outcome` (or, with `None`, runs it again).
    fn answer(&self, kind: GitCallKind, outcome: Option<CallOutcome>) {
        if let Ok(mut answers) = self.answers.lock() {
            match outcome {
                Some(outcome) => answers.insert(kind, outcome),
                None => answers.remove(&kind),
            };
        }
    }

    /// The creation time the metadata reader reports for `path` from now on.
    fn create(&self, path: &Path, at: Timestamp) {
        if let Ok(mut created) = self.created.lock() {
            created.insert(path.to_path_buf(), Some(at));
        }
    }

    /// From now on the metadata reader cannot read `path`'s creation time.
    fn fail_created(&self, path: &Path) {
        if let Ok(mut created) = self.created.lock() {
            created.insert(path.to_path_buf(), None);
        }
    }

    /// Starts the controlled clock; from now on the lane deadline is read from it.
    fn start_clock(&self) {
        if let Ok(mut clock) = self.clock.lock() {
            *clock = Some(Instant::now());
        }
    }

    fn cost(&self, dir: &Path, each: Duration) {
        if let Ok(mut costs) = self.costs.lock() {
            costs.insert(dir.to_path_buf(), each);
        }
    }

    /// What one `kind` call in `dir` consumes of the controlled clock from now on, before the
    /// directory's own cost (`ZERO` makes that kind free).
    fn cost_of(&self, dir: &Path, kind: GitCallKind, each: Duration) {
        if let Ok(mut costs) = self.kind_costs.lock() {
            costs.insert((dir.to_path_buf(), kind), each);
        }
    }

    /// How many `kind` calls ran in `path`.
    fn fact_calls_of(&self, path: &Path, kind: GitCallKind) -> usize {
        self.calls()
            .iter()
            .filter(|(called, dir, _)| dir == path && *called == kind)
            .count()
    }

    /// The fact-lane call kinds that ran in `path`, in order.
    fn fact_kinds_in(&self, path: &Path) -> Vec<GitCallKind> {
        self.calls()
            .iter()
            .filter(|(kind, dir, _)| dir == path && !not_per_row(*kind))
            .map(|(kind, _, _)| *kind)
            .collect()
    }

    /// Spends up to `timeout` of the controlled clock on one `kind` call in `dir`; whether the
    /// call ran out of its allowance. Without a controlled clock nothing is spent.
    fn spend(&self, dir: &Path, kind: GitCallKind, timeout: Duration) -> bool {
        let by_kind = self
            .kind_costs
            .lock()
            .ok()
            .and_then(|costs| costs.get(&(dir.to_path_buf(), kind)).copied());
        let cost = by_kind
            .or_else(|| {
                self.costs
                    .lock()
                    .ok()
                    .and_then(|costs| costs.get(dir).copied())
            })
            .unwrap_or_default();
        let Ok(mut clock) = self.clock.lock() else {
            return false;
        };
        let Some(now) = clock.as_mut() else {
            return false;
        };
        *now += cost.min(timeout);
        cost >= timeout
    }
}

/// Calls made once per project or per probe, never for one row.
fn not_per_row(kind: GitCallKind) -> bool {
    matches!(
        kind,
        GitCallKind::WorktreeList
            | GitCallKind::ForEachRef
            | GitCallKind::IsShallow
            | GitCallKind::IsBareHub
            | GitCallKind::Version
    )
}

struct RecordingRunner {
    inner: ProcessGitRunner,
    record: Record,
}

impl GitRunner for RecordingRunner {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        let dir = call.argv().get(1).map(PathBuf::from).unwrap_or_default();
        if let Ok(mut calls) = self.record.calls.lock() {
            calls.push((call.kind(), dir.clone(), timeout));
        }
        let fail = self.record.fail.lock().ok().and_then(|fail| *fail);
        if fail == Some(call.kind()) {
            return CallOutcome::Exited {
                code: Some(128),
                stdout: Vec::new(),
                stderr: b"fatal: injected".to_vec(),
            };
        }
        if let Some(answer) = self
            .record
            .answers
            .lock()
            .ok()
            .and_then(|answers| answers.get(&call.kind()).cloned())
        {
            return answer;
        }
        if self.record.spend(&dir, call.kind(), timeout) {
            return CallOutcome::TimedOut;
        }
        // Under the controlled clock the allowance is what the test asserts; the real git it
        // forwards to gets the ordinary bound, so a loaded machine cannot change an answer.
        let controlled = self.record.clock.lock().is_ok_and(|clock| clock.is_some());
        self.inner
            .run(call, if controlled { CALL_TIMEOUT } else { timeout })
    }

    fn now(&self) -> Instant {
        self.record
            .clock
            .lock()
            .ok()
            .and_then(|clock| *clock)
            .unwrap_or_else(Instant::now)
    }
}

struct RecordingMetadata(Record);

impl WorktreeMetadata for RecordingMetadata {
    fn folder(&self, path: &Path, at: ElapsedMillis) -> GitAnswer<FolderPresence> {
        if let Ok(mut reads) = self.0.reads.lock() {
            reads.push(path.to_path_buf());
        }
        FsMetadata.folder(path, at)
    }

    fn created(&self, path: &Path, main: bool, at: ElapsedMillis) -> GitAnswer<Timestamp> {
        if let Ok(mut reads) = self.0.created_reads.lock() {
            reads.push(path.to_path_buf());
        }
        let controlled = self
            .0
            .created
            .lock()
            .ok()
            .and_then(|created| created.get(path).copied());
        match controlled {
            Some(Some(value)) if !main => GitAnswer::known(value, at),
            Some(None) if !main => GitAnswer::Unknown(GitFailure {
                expected: "the admin directory's birth time".to_owned(),
                found: "unreadable in this test".to_owned(),
                at,
            }),
            Some(_) | None => FsMetadata.created(path, main, at),
        }
    }
}

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

/// One Session in `folder`; `pid` makes it live.
fn session(id: &CardId, folder: &Path) -> SessionListing {
    SessionListing {
        id: id.clone(),
        title: "agent".to_owned(),
        title_is_derived: false,
        folder: folder.to_path_buf(),
        last_active: Some(Timestamp::new(NOW.as_millis() - 1_000)),
    }
}

fn ports(sandbox: &Sandbox, record: &Record, sessions: &[(CardId, PathBuf, Option<u32>)]) -> Ports {
    let processes = FakeProcessTable::new();
    processes.set_without_tty(
        sessions
            .iter()
            .filter_map(|(_, _, pid)| *pid)
            .map(|pid| ProcessObservation {
                pid: Pid::new(pid),
                tty: None,
                command: "claude".to_owned(),
                args: "claude".to_owned(),
                harness: None,
                forwards_sessions: false,
                names_session: None,
            })
            .collect(),
    );
    let adapter = StubAdapter::new(HarnessKind::ClaudeCode)
        .with_sessions(
            sessions
                .iter()
                .map(|(id, folder, _)| session(id, folder))
                .collect(),
        )
        .with_signals(
            sessions
                .iter()
                .filter_map(|(id, _, pid)| {
                    pid.map(|pid| SessionSignal {
                        session: id.session.clone(),
                        source: SignalSource::StatusFile,
                        observed_at: Some(Timestamp::new(NOW.as_millis() - 1_000)),
                        evidence: Evidence::Process { pid: Pid::new(pid) },
                    })
                })
                .collect(),
        );
    Ports {
        mux: Box::new(FakeMux::new()),
        processes: Box::new(processes),
        adapters: vec![Box::new(adapter)],
        repos: sandbox.repo_probe(),
        fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
            "/nonexistent",
        )),
        omp_agent_dir: None,
        worktrees: WorktreeProbe::new(
            Box::new(RecordingRunner {
                inner: ProcessGitRunner::on_path(),
                record: record.clone(),
            }),
            sandbox.child_env(),
        ),
        worktree_metadata: Box::new(RecordingMetadata(record.clone())),
    }
}

#[derive(Default)]
struct Tracked {
    raised: Vec<CardId>,
    buried: Vec<CardId>,
    sticky: Vec<PathBuf>,
    added: Vec<PathBuf>,
    hidden: Vec<PathBuf>,
}

impl Tracked {
    fn build(&self) -> TrackingState {
        let ids = |paths: &[PathBuf]| -> BTreeSet<CryptId> {
            paths
                .iter()
                .map(|path| CryptId::new(path.clone()))
                .collect()
        };
        TrackingState::from_parts(TrackingStateParts {
            tracked: self.raised.iter().cloned().collect(),
            buried: self.buried.iter().cloned().collect(),
            adopted: BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: self
                .sticky
                .iter()
                .map(|path| CryptId::new(path.clone()))
                .collect(),
            collapsed: BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: ids(&self.added),
            crypts_hidden: ids(&self.hidden),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }
}

/// One worker gather's worktree part, then the UI's reconcile over its snapshot.
struct Gather<'a> {
    ports: &'a Ports,
    lanes: &'a mut WorktreeLaneState,
    repo_cache: &'a mut RepoCache,
    tracking: &'a TrackingState,
    hide: &'a HideSet,
    planned: &'a [ChamberId],
    elapsed: u64,
    fact_lane: Duration,
}

/// A fact-lane deadline that never binds in these tests: they assert which rows are asked, not
/// how fast a loaded machine spawns git. The deadline itself is tested on its own.
const UNHURRIED: Duration = Duration::from_secs(60);

impl Gather<'_> {
    fn run(self) -> (TickSnapshot, Derived, crate::gather::WorktreeCosts) {
        let mut discovery = SuccessfulCadence::new(DISCOVERY_INTERVAL_MILLIS);
        let elapsed = ElapsedMillis::new(self.elapsed);
        let generation = self.repo_cache.generation();
        let mut cadences = GatherCadences {
            elapsed,
            discovery: &mut discovery,
            repos: self.repo_cache,
        };
        let extra = tracked_project_paths(self.tracking);
        let mut measured = gather_measured(
            self.ports,
            &mut cadences,
            TickId::new(1),
            NOW,
            &extra,
            &[],
            None,
            None,
            None,
        );
        let folded = FoldedEvents::new();
        let rules = RuleSet::new(Vec::new());
        let costs = observe_worktrees(
            self.ports,
            self.lanes,
            generation,
            elapsed,
            &mut measured.snapshot,
            &WorktreeRequest {
                tracking: self.tracking,
                folded: &folded,
                rules: &rules,
                hide: self.hide,
                planned: self.planned,
                fact_lane: self.fact_lane,
            },
        );
        let (snapshot, _) = measured.finish();
        let derived = reconcile(&snapshot, &folded, self.tracking.clone(), &rules).derived;
        (snapshot, derived, costs)
    }
}

fn crypt<'a>(derived: &'a Derived, root: &Path) -> Option<&'a Crypt> {
    derived
        .crypts
        .iter()
        .find(|crypt| crypt.id.as_path() == root)
}

fn rows(derived: &Derived, root: &Path) -> Vec<PathBuf> {
    crypt(derived, root)
        .map(|crypt| {
            crypt
                .chambers
                .iter()
                .map(|row| row.id.as_path().to_path_buf())
                .collect()
        })
        .unwrap_or_default()
}

fn row<'a>(derived: &'a Derived, root: &Path, at: &Path) -> &'a Chamber {
    match crypt(derived, root)
        .and_then(|crypt| crypt.chambers.iter().find(|row| row.id.as_path() == at))
    {
        Some(found) => found,
        None => panic!("{} must be a drawn row of {}", at.display(), root.display()),
    }
}

fn hide(patterns: &[&str]) -> HideSet {
    let patterns: Vec<String> = patterns
        .iter()
        .map(|pattern| (*pattern).to_owned())
        .collect();
    ok(HideSet::compile(&patterns, None), "hide patterns")
}

#[test]
fn a_repository_only_group_order_names_lists_every_worktree_across_a_fresh_worker() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let notes = sandbox.root.join("notes");
    ok(std::fs::create_dir(&notes), "notes");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = Tracked {
        sticky: vec![repo.clone(), notes.clone()],
        ..Tracked::default()
    }
    .build();
    for _restart in 0..2 {
        let mut lanes = WorktreeLaneState::default();
        let mut repo_cache = RepoCache::new(sandbox.repo_probe());
        let (_, derived, _) = Gather {
            ports: &ports,
            lanes: &mut lanes,
            repo_cache: &mut repo_cache,
            tracking: &tracking,
            hide: &HideSet::empty(),
            planned: &[],
            elapsed: 0,
            fact_lane: UNHURRIED,
        }
        .run();
        assert_eq!(
            rows(&derived, &repo).into_iter().collect::<BTreeSet<_>>(),
            BTreeSet::from([
                repo.clone(),
                sandbox.root.join("wt-a"),
                sandbox.root.join("wt-b")
            ]),
            "no Raised Card, no add: group_order's membership alone keeps it"
        );
        assert!(
            crypt(&derived, &notes).is_none(),
            "a plain-folder member is not a project"
        );
    }
}

#[test]
fn a_bare_hub_is_a_project_from_group_order_or_an_add_and_its_own_row_has_no_working_tree() {
    let sandbox = Sandbox::new();
    let seed = sandbox.repository("seed", &[]);
    let hub = sandbox.root.join("hub.git");
    sandbox.git(
        &sandbox.root,
        &[
            "clone",
            "--quiet",
            "--bare",
            &seed.to_string_lossy(),
            "hub.git",
        ],
    );
    let work = sandbox.root.join("hub-work");
    sandbox.git(
        &hub,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "work",
            &work.to_string_lossy(),
        ],
    );
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    for tracking in [
        Tracked {
            sticky: vec![hub.clone()],
            ..Tracked::default()
        },
        Tracked {
            added: vec![hub.clone()],
            ..Tracked::default()
        },
    ] {
        let tracking = tracking.build();
        let planned = [ChamberId::new(hub.clone()), ChamberId::new(work.clone())];
        let (_, derived, _) = Gather {
            ports: &ports,
            lanes: &mut WorktreeLaneState::default(),
            repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
            tracking: &tracking,
            hide: &HideSet::empty(),
            planned: &planned,
            elapsed: 0,
            fact_lane: UNHURRIED,
        }
        .run();
        assert_eq!(rows(&derived, &hub), vec![hub.clone(), work.clone()]);
        let hub_row = row(&derived, &hub, &hub);
        assert_eq!(hub_row.tree, agentlemancer_core::domain::TreeKind::Bare);
        assert_eq!(
            hub_row.facts.changed,
            GitAnswer::NotApplicable(Inapplicable::BareRepository)
        );
        assert!(
            matches!(
                row(&derived, &hub, &work).facts.untracked,
                GitAnswer::Known { .. }
            ),
            "the linked checkout is asked"
        );
    }
}

#[test]
fn a_hidden_unoccupied_row_gets_no_read_and_no_git_call_until_an_agent_occupies_it() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-hidden"]);
    let hidden_row = sandbox.root.join("wt-hidden");
    let record = Record::default();
    let hide = hide(&["**/*-hidden"]);
    let planned: Vec<ChamberId> = [repo.clone(), sandbox.root.join("wt-a"), hidden_row.clone()]
        .into_iter()
        .map(ChamberId::new)
        .collect();
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();

    let unoccupied = ports(&sandbox, &record, &[]);
    let (_, derived, _) = Gather {
        ports: &unoccupied,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &hide,
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert_eq!(
        rows(&derived, &repo),
        vec![repo.clone(), sandbox.root.join("wt-a")]
    );
    assert!(
        !record.reads().contains(&hidden_row),
        "no filesystem read: {:?}",
        record.reads()
    );
    assert!(
        !record.created_reads().contains(&hidden_row),
        "no creation-time read: {:?}",
        record.created_reads()
    );
    assert_eq!(
        record.fact_calls_in(&hidden_row),
        0,
        "no git call, though planned"
    );
    assert!(
        record.fact_calls_in(&sandbox.root.join("wt-a")) > 0,
        "control: wt-a is asked"
    );

    // A living Raised agent in it: drawn, marked, and read in the same gather.
    record.clear();
    let agent = card("agent");
    let occupied = ports(
        &sandbox,
        &record,
        &[(agent.clone(), hidden_row.clone(), Some(4_343))],
    );
    let tracking = Tracked {
        raised: vec![agent],
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let (_, derived, _) = Gather {
        ports: &occupied,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &hide,
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    let drawn = row(&derived, &repo, &hidden_row);
    assert!(drawn.hidden);
    assert_eq!(
        drawn.folder,
        GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(0))
    );
    assert!(
        record.reads().contains(&hidden_row),
        "read in the gather that draws it"
    );
}

#[test]
fn a_hidden_projects_unoccupied_siblings_and_a_row_whose_occupant_left_get_nothing() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let wt_a = sandbox.root.join("wt-a");
    let wt_b = sandbox.root.join("wt-b");
    let record = Record::default();
    let planned: Vec<ChamberId> = [repo.clone(), wt_a.clone(), wt_b.clone()]
        .into_iter()
        .map(ChamberId::new)
        .collect();
    let agent = card("agent");

    // A hidden project drawn by V8 for its one row a living agent occupies.
    let ports_a = ports(
        &sandbox,
        &record,
        &[(agent.clone(), wt_a.clone(), Some(4_344))],
    );
    let tracking = Tracked {
        raised: vec![agent.clone()],
        hidden: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let (_, derived, _) = Gather {
        ports: &ports_a,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert_eq!(rows(&derived, &repo), vec![wt_a.clone()]);
    assert_eq!(
        record.reads(),
        BTreeSet::from([wt_a.clone()]),
        "only the occupied row is read"
    );
    assert_eq!(
        record.created_reads(),
        BTreeSet::from([wt_a.clone()]),
        "only the occupied row's creation time is read"
    );
    assert_eq!(record.fact_calls_in(&wt_b), 0);
    assert_eq!(record.fact_calls_in(&repo), 0);

    // The occupant is Buried and gone: the last frame planned wt-a, this gather draws nothing.
    record.clear();
    let gone = ports(&sandbox, &record, &[(agent.clone(), wt_a.clone(), None)]);
    let tracking = Tracked {
        buried: vec![agent],
        hidden: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let (_, derived, _) = Gather {
        ports: &gone,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert!(crypt(&derived, &repo).is_none());
    assert!(
        record.reads().is_empty(),
        "no read for a row no longer drawn"
    );
    assert!(
        record.created_reads().is_empty(),
        "no creation-time read for a row no longer drawn"
    );
    assert_eq!(
        record.fact_calls_in(&wt_a),
        0,
        "no git call for a row no longer drawn"
    );
}

#[test]
fn a_live_buried_agent_proves_its_hidden_row_after_a_failed_first_listing_until_it_dies() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-hidden"]);
    let hidden_row = sandbox.root.join("wt-hidden");
    let record = Record::default();
    record.fail(Some(GitCallKind::WorktreeList));
    let agent = card("agent");
    let hide = hide(&["**/*-hidden"]);
    let tracking = Tracked {
        buried: vec![agent.clone()],
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();

    let live = ports(
        &sandbox,
        &record,
        &[(agent.clone(), hidden_row.clone(), Some(4_242))],
    );
    let (_, derived, _) = Gather {
        ports: &live,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &hide,
        planned: &[],
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    let drawn = row(&derived, &repo, &hidden_row);
    assert!(
        drawn.hidden && drawn.cards.is_empty(),
        "drawn, marked, no Card"
    );
    assert_eq!(drawn.listing, ListingProvenance::Resolved);
    assert_eq!(
        drawn.folder,
        GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(0))
    );
    assert!(matches!(drawn.locked, GitAnswer::Unknown(_)));

    record.clear();
    let dead = ports(&sandbox, &record, &[(agent, hidden_row.clone(), None)]);
    let (_, derived, _) = Gather {
        ports: &dead,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &hide,
        planned: &[],
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert!(rows(&derived, &repo).iter().all(|path| *path != hidden_row));
    assert!(!record.reads().contains(&hidden_row));
    assert!(!record.created_reads().contains(&hidden_row));
}

#[test]
fn the_retained_listing_survives_a_failed_refresh_an_unrelated_add_and_an_invalidation() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let other = sandbox.repository("other", &[]);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let mut lanes = WorktreeLaneState::default();
    let mut repo_cache = RepoCache::new(sandbox.repo_probe());
    let run = |tracking: &TrackingState,
               elapsed: u64,
               lanes: &mut WorktreeLaneState,
               repo_cache: &mut RepoCache| {
        Gather {
            ports: &ports,
            lanes,
            repo_cache,
            tracking,
            hide: &HideSet::empty(),
            planned: &[],
            elapsed,
            fact_lane: UNHURRIED,
        }
        .run()
    };
    let only = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let (snapshot, _, _) = run(&only, 0, &mut lanes, &mut repo_cache);
    let first = snapshot
        .crypts
        .iter()
        .find(|crypt| crypt.root.as_path() == repo)
        .map(|crypt| crypt.listing.clone());
    assert!(matches!(first, Some(Listing::Fresh { .. })));

    let stale_rows = |snapshot: &TickSnapshot| match snapshot
        .crypts
        .iter()
        .find(|crypt| crypt.root.as_path() == repo)
        .map(|crypt| &crypt.listing)
    {
        Some(Listing::Stale {
            last, last_sampled, ..
        }) => {
            assert_eq!(
                *last_sampled,
                ElapsedMillis::new(0),
                "its own instant, never restamped"
            );
            last.iter()
                .map(|entry| entry.path.clone())
                .collect::<Vec<_>>()
        }
        other => panic!("a stale listing, got {other:?}"),
    };

    record.fail(Some(GitCallKind::WorktreeList));
    // A failed refresh once the freshness window passed.
    let (snapshot, derived, _) = run(&only, 6_000, &mut lanes, &mut repo_cache);
    assert_eq!(
        stale_rows(&snapshot),
        vec![repo.clone(), sandbox.root.join("wt-a")]
    );
    assert_eq!(
        rows(&derived, &repo),
        vec![repo.clone(), sandbox.root.join("wt-a")]
    );

    // An unrelated project added changes nothing about this one.
    let both = Tracked {
        sticky: vec![repo.clone()],
        added: vec![other.clone()],
        ..Tracked::default()
    }
    .build();
    let (snapshot, _, _) = run(&both, 12_000, &mut lanes, &mut repo_cache);
    assert_eq!(
        stale_rows(&snapshot),
        vec![repo.clone(), sandbox.root.join("wt-a")]
    );

    // An invalidation (a worktree removal attempt) clears the caches, never the retained listing.
    repo_cache
        .invalidator()
        .invalidate_after_worktree_remove_attempt();
    let (snapshot, _, _) = run(&both, 13_000, &mut lanes, &mut repo_cache);
    assert_eq!(
        stale_rows(&snapshot),
        vec![repo.clone(), sandbox.root.join("wt-a")]
    );
}

#[test]
fn a_sticky_repository_whose_resolution_fails_keeps_its_retained_resolution() {
    use std::os::unix::fs::PermissionsExt as _;
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &[]);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let mut lanes = WorktreeLaneState::default();
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let run = |lanes: &mut WorktreeLaneState| {
        Gather {
            ports: &ports,
            lanes,
            repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
            tracking: &tracking,
            hide: &HideSet::empty(),
            planned: &[],
            elapsed: 0,
            fact_lane: UNHURRIED,
        }
        .run()
    };
    let (_, derived, _) = run(&mut lanes);
    assert!(crypt(&derived, &repo).is_some());

    // git cannot read the repository now: its resolution fails, and the project stays known.
    let git_dir = repo.join(".git");
    ok(
        std::fs::set_permissions(&git_dir, std::fs::Permissions::from_mode(0o000)),
        "lock .git",
    );
    let (snapshot, derived, _) = run(&mut lanes);
    ok(
        std::fs::set_permissions(&git_dir, std::fs::Permissions::from_mode(0o755)),
        "unlock .git",
    );
    let resolution = snapshot
        .repos
        .iter()
        .find(|resolution| resolution.folder == repo)
        .map(|resolution| resolution.outcome.clone());
    assert!(
        !matches!(
            resolution,
            Some(agentlemancer_core::reconcile::RepoOutcome::Repository { .. })
        ),
        "the control: this gather's own resolution did fail ({resolution:?})"
    );
    assert!(
        crypt(&derived, &repo).is_some(),
        "the retained resolution keeps it known"
    );
}

#[test]
fn the_fact_lane_asks_at_most_four_planned_drawn_rows_in_plan_order() {
    let sandbox = Sandbox::new();
    let names = ["w1", "w2", "w3", "w4", "w5"];
    let repo = sandbox.repository("repo", &names);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let mut planned = vec![ChamberId::new(repo.clone())];
    planned.extend(
        names
            .iter()
            .map(|name| ChamberId::new(sandbox.root.join(name))),
    );
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let (_, derived, costs) = Gather {
        ports: &ports,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert_eq!(costs.fact_rows_probed, FACT_ROWS_PER_GATHER);
    let asked: Vec<bool> = planned
        .iter()
        .map(|id| {
            !matches!(
                row(&derived, &repo, id.as_path()).facts.untracked,
                GitAnswer::NotAsked
            )
        })
        .collect();
    assert_eq!(
        asked,
        vec![true, true, true, true, false, false],
        "the first four planned rows; the rest stay not asked"
    );
}

#[test]
fn a_drawn_row_the_ui_did_not_plan_gets_no_git_call() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let planned = [ChamberId::new(wt_a.clone())];
    let (_, derived, _) = Gather {
        ports: &ports,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &planned,
        elapsed: 0,
        fact_lane: UNHURRIED,
    }
    .run();
    assert_eq!(rows(&derived, &repo).len(), 3, "all three rows are drawn");
    assert!(record.fact_calls_in(&wt_a) > 0);
    assert_eq!(record.fact_calls_in(&sandbox.root.join("wt-b")), 0);
    assert_eq!(record.fact_calls_in(&repo), 0);
    assert_eq!(
        row(&derived, &repo, &sandbox.root.join("wt-b"))
            .facts
            .untracked,
        GitAnswer::NotAsked
    );
}

#[test]
fn every_fact_call_gets_at_most_what_is_left_of_the_lane_deadline() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let planned: Vec<ChamberId> = [
        repo.clone(),
        sandbox.root.join("wt-a"),
        sandbox.root.join("wt-b"),
    ]
    .into_iter()
    .map(ChamberId::new)
    .collect();
    let lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    let (_, derived, costs) = Gather {
        ports: &ports,
        lanes: &mut WorktreeLaneState::default(),
        repo_cache: &mut RepoCache::new(sandbox.repo_probe()),
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &planned,
        elapsed: 0,
        fact_lane: lane,
    }
    .run();
    for (kind, _, timeout) in record.calls() {
        let refs_lane = matches!(
            kind,
            GitCallKind::WorktreeList | GitCallKind::ForEachRef | GitCallKind::IsShallow
        );
        if refs_lane {
            assert_eq!(timeout, CALL_TIMEOUT, "the refs lane gets the full bound");
        } else {
            assert!(timeout <= lane, "{kind:?} was given {timeout:?}");
        }
    }
    // However far it got, a row is either answered or still not asked; never invented.
    let answered = planned
        .iter()
        .filter(|id| {
            !matches!(
                row(&derived, &repo, id.as_path()).facts.untracked,
                GitAnswer::NotAsked
            )
        })
        .count();
    assert!(answered <= costs.fact_rows_probed);
}

#[test]
fn a_cached_answer_is_served_within_its_ttl_and_a_failed_refresh_turns_it_unknown() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    ok(std::fs::write(wt_a.join("new.txt"), "x\n"), "untracked");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let planned = vec![ChamberId::new(wt_a.clone())];
    let tracking = Tracked {
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let mut lanes = WorktreeLaneState::default();
    let mut repo_cache = RepoCache::new(sandbox.repo_probe());
    let run = |elapsed: u64, lanes: &mut WorktreeLaneState, repo_cache: &mut RepoCache| {
        Gather {
            ports: &ports,
            lanes,
            repo_cache,
            tracking: &tracking,
            hide: &HideSet::empty(),
            planned: &planned,
            elapsed,
            fact_lane: UNHURRIED,
        }
        .run()
    };
    let (_, derived, _) = run(0, &mut lanes, &mut repo_cache);
    assert_eq!(
        row(&derived, &repo, &wt_a).facts.untracked,
        GitAnswer::known(1, ElapsedMillis::new(0))
    );

    record.clear();
    let (_, derived, _) = run(9_000, &mut lanes, &mut repo_cache);
    assert_eq!(
        record.fact_calls_in(&wt_a),
        0,
        "within the TTL: no git call"
    );
    assert_eq!(
        row(&derived, &repo, &wt_a).facts.untracked,
        GitAnswer::known(1, ElapsedMillis::new(0)),
        "the cached answer with its original age"
    );

    record.fail(Some(GitCallKind::Status));
    let (_, derived, _) = run(10_500, &mut lanes, &mut repo_cache);
    assert!(
        matches!(
            row(&derived, &repo, &wt_a).facts.untracked,
            GitAnswer::Unknown(_)
        ),
        "past the TTL a failed refresh is Unknown, never the old Known"
    );
}

/// One accepted worker's lane state and resolver cache, carried from gather to gather.
struct Worker<'a> {
    sandbox: &'a Sandbox,
    lanes: WorktreeLaneState,
    repo_cache: RepoCache,
    hide: HideSet,
    planned: Vec<ChamberId>,
    fact_lane: Duration,
}

impl<'a> Worker<'a> {
    fn new(sandbox: &'a Sandbox, planned: &[&Path]) -> Self {
        Self {
            sandbox,
            lanes: WorktreeLaneState::default(),
            repo_cache: RepoCache::new(sandbox.repo_probe()),
            hide: HideSet::empty(),
            planned: planned
                .iter()
                .map(|path| ChamberId::new(path.to_path_buf()))
                .collect(),
            fact_lane: UNHURRIED,
        }
    }

    /// One gather over the carried state, its envelope accepted.
    fn gather(
        &mut self,
        ports: &Ports,
        tracking: &TrackingState,
        elapsed: u64,
    ) -> (TickSnapshot, Derived, crate::gather::WorktreeCosts) {
        Gather {
            ports,
            lanes: &mut self.lanes,
            repo_cache: &mut self.repo_cache,
            tracking,
            hide: &self.hide,
            planned: &self.planned,
            elapsed,
            fact_lane: self.fact_lane,
        }
        .run()
    }

    /// The same, with this gather's own resolutions rather than any the resolver cached.
    fn gather_resolving(
        &mut self,
        ports: &Ports,
        tracking: &TrackingState,
        elapsed: u64,
    ) -> (TickSnapshot, Derived, crate::gather::WorktreeCosts) {
        self.repo_cache = RepoCache::new(self.sandbox.repo_probe());
        self.gather(ports, tracking, elapsed)
    }
}

fn sticky(paths: &[&Path]) -> TrackingState {
    Tracked {
        sticky: paths.iter().map(|path| path.to_path_buf()).collect(),
        ..Tracked::default()
    }
    .build()
}

fn listing_of<'a>(snapshot: &'a TickSnapshot, root: &Path) -> Option<&'a Listing> {
    snapshot
        .crypts
        .iter()
        .find(|crypt| crypt.root.as_path() == root)
        .map(|crypt| &crypt.listing)
}

fn resolution_of(snapshot: &TickSnapshot, folder: &Path) -> Option<RepoOutcome> {
    snapshot
        .repos
        .iter()
        .find(|resolution| resolution.folder == folder)
        .map(|resolution| resolution.outcome.clone())
}

/// The stale listing's entry paths, asserting it kept its own sample instant.
fn stale_paths(listing: Option<&Listing>, sampled: u64, what: &str) -> Vec<PathBuf> {
    match listing {
        Some(Listing::Stale {
            last, last_sampled, ..
        }) => {
            assert_eq!(*last_sampled, ElapsedMillis::new(sampled), "{what}");
            last.iter().map(|entry| entry.path.clone()).collect()
        }
        other => panic!("{what}: a stale listing, got {other:?}"),
    }
}

fn unknown<T: std::fmt::Debug>(answer: &GitAnswer<T>, what: &str) -> GitFailure {
    match answer {
        GitAnswer::Unknown(failure) => failure.clone(),
        other => panic!("{what}: Unknown, got {other:?}"),
    }
}

fn rename(from: &Path, to: &Path) {
    ok(std::fs::rename(from, to), "rename");
}

fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    ok(
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)),
        "chmod",
    );
}

fn answered(stdout: &str) -> CallOutcome {
    CallOutcome::Exited {
        code: Some(0),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    }
}

fn refused() -> CallOutcome {
    CallOutcome::Exited {
        code: Some(128),
        stdout: Vec::new(),
        stderr: b"fatal: injected".to_vec(),
    }
}

// --- slice-3 review F-1: graph answers follow the current shallow check -----------------------

#[test]
fn a_cached_graph_answer_is_never_served_once_the_shallow_check_is_not_known_false() {
    for (turn, shallow) in [
        ("false→true", answered("true\n")),
        ("false→Unknown", refused()),
    ] {
        let sandbox = Sandbox::new();
        let repo = sandbox.repository("repo", &["wt-a"]);
        let wt_a = sandbox.root.join("wt-a");
        let record = Record::default();
        let ports = ports(&sandbox, &record, &[]);
        let tracking = sticky(&[&repo]);
        let mut worker = Worker::new(&sandbox, &[&wt_a]);

        let (_, derived, _) = worker.gather(&ports, &tracking, 0);
        let facts = &row(&derived, &repo, &wt_a).facts;
        assert!(
            matches!(facts.merge, GitAnswer::Known { .. })
                && matches!(facts.lines, GitAnswer::Known { .. }),
            "{turn}: complete history answers the graph: {facts:?}"
        );

        // The tips stay where they were; only the shallow answer of the refreshed refs changes,
        // inside the fact cache's TTL.
        record.answer(GitCallKind::IsShallow, Some(shallow));
        let (snapshot, derived, _) = worker.gather(&ports, &tracking, 6_000);
        assert!(
            snapshot
                .crypts
                .iter()
                .any(|crypt| crypt.root.as_path() == repo),
            "{turn}: the project is observed"
        );
        let facts = &row(&derived, &repo, &wt_a).facts;
        for (what, failure) in [
            ("merge", unknown(&facts.merge, "merge")),
            ("lines", unknown(&facts.lines, "lines")),
        ] {
            assert_eq!(
                failure.at,
                ElapsedMillis::new(6_000),
                "{turn} {what}: this gather's reason, never the cached Known"
            );
            if turn == "false→true" {
                assert_eq!(failure.found, "shallow clone: history incomplete", "{what}");
            } else {
                assert_eq!(
                    failure.expected, "whether the repository is shallow",
                    "{what}"
                );
            }
        }
    }
}

// --- F-2: a cached report is keyed by the branch and the base, not only by tips ---------------

#[test]
fn a_branch_switch_at_the_same_commit_is_asked_again_within_the_ttl() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &[]);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&repo]);

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert_eq!(
        row(&derived, &repo, &repo).facts.merge,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase)
    );

    sandbox.git(&repo, &["switch", "--quiet", "-c", "feature"]);
    let (_, derived, _) = worker.gather(&ports, &tracking, 6_000);
    let switched = row(&derived, &repo, &repo).facts.clone();
    let (_, fresh, _) = Worker::new(&sandbox, &[&repo]).gather(&ports, &tracking, 6_000);
    let fresh = row(&fresh, &repo, &repo).facts.clone();
    assert_ne!(
        switched.merge,
        GitAnswer::NotApplicable(Inapplicable::IsTheBase),
        "feature is not the base, though it sits on the same commit"
    );
    assert_eq!(
        (switched.merge, switched.lines),
        (fresh.merge, fresh.lines),
        "the carried lane answers what a fresh lane answers"
    );
}

#[test]
fn a_new_base_at_the_same_commits_is_asked_again_within_the_ttl() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    // origin holds both branches at the one commit; origin/HEAD names main.
    sandbox.git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    sandbox.git(&repo, &["update-ref", "refs/remotes/origin/wt-a", "HEAD"]);
    let point_origin_head = |at: &str| {
        sandbox.git(
            &repo,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                &format!("refs/remotes/origin/{at}"),
            ],
        );
    };
    point_origin_head("main");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert!(
        matches!(
            row(&derived, &repo, &wt_a).facts.merge,
            GitAnswer::Known { .. }
        ),
        "measured against main"
    );

    // The base becomes wt-a itself; no tip moves, no remote changes.
    point_origin_head("wt-a");
    let (_, derived, _) = worker.gather(&ports, &tracking, 6_000);
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(
        (facts.merge.clone(), facts.lines.clone()),
        (
            GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            GitAnswer::NotApplicable(Inapplicable::IsTheBase)
        )
    );
}

// --- F-3: a Raised-only discovery retains the root that acceptance makes sticky ---------------

#[test]
fn a_raised_only_discovery_keeps_its_sessionless_rows_through_a_failed_resolution_once_accepted() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let agent = card("agent");
    let raised_ports = ports(&sandbox, &record, &[(agent.clone(), repo.clone(), None)]);
    let first = Tracked {
        raised: vec![agent],
        ..Tracked::default()
    }
    .build();
    assert!(first.group_order().is_empty(), "never seen before");
    let mut worker = Worker::new(&sandbox, &[]);

    let (snapshot, derived, _) = worker.gather(&raised_ports, &first, 0);
    assert_eq!(rows(&derived, &repo), vec![repo.clone(), wt_a.clone()]);
    // Accepting the gather: the UI's reconcile appends the root to group_order.
    let accepted = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        first.clone(),
        &RuleSet::new(Vec::new()),
    )
    .tracking;
    assert!(
        accepted
            .group_order()
            .iter()
            .any(|crypt| crypt.as_path() == repo),
        "acceptance makes the root sticky"
    );

    // The agent is gone and git cannot read the repository.
    let quiet = ports(&sandbox, &record, &[]);
    let git_dir = repo.join(".git");
    set_mode(&git_dir, 0o000);
    let (snapshot, derived, _) = worker.gather_resolving(&quiet, &accepted, 6_000);
    set_mode(&git_dir, 0o755);
    assert!(
        !matches!(
            resolution_of(&snapshot, &repo),
            Some(RepoOutcome::Repository { .. })
        ),
        "the control: this gather's own resolution failed"
    );
    assert_eq!(
        rows(&derived, &repo),
        vec![repo.clone(), wt_a.clone()],
        "the sessionless listed row stays"
    );
    assert_eq!(
        stale_paths(listing_of(&snapshot, &repo), 0, "stale, with its own age"),
        vec![repo.clone(), wt_a]
    );
}

// --- F-4: FolderGone removes a project only when no Raised Card, add or hide names it ---------

#[test]
fn an_added_or_hidden_project_whose_folder_is_gone_keeps_its_last_listing() {
    for case in ["added", "hidden"] {
        let sandbox = Sandbox::new();
        let repo = sandbox.repository("repo", &["wt-a"]);
        let wt_a = sandbox.root.join("wt-a");
        let record = Record::default();
        let ports = ports(&sandbox, &record, &[]);
        let tracking = match case {
            "added" => Tracked {
                added: vec![repo.clone()],
                ..Tracked::default()
            },
            _ => Tracked {
                sticky: vec![repo.clone()],
                hidden: vec![repo.clone()],
                ..Tracked::default()
            },
        }
        .build();
        let mut worker = Worker::new(&sandbox, &[]);
        let (snapshot, _, _) = worker.gather_resolving(&ports, &tracking, 0);
        assert!(
            matches!(listing_of(&snapshot, &repo), Some(Listing::Fresh { .. })),
            "{case}"
        );

        let away = sandbox.root.join("repo-away");
        rename(&repo, &away);
        let (snapshot, _, _) = worker.gather_resolving(&ports, &tracking, 6_000);
        rename(&away, &repo);
        assert_eq!(
            resolution_of(&snapshot, &repo),
            Some(RepoOutcome::FolderGone),
            "{case}: the control: the folder is affirmatively gone"
        );
        assert_eq!(
            stale_paths(listing_of(&snapshot, &repo), 0, case),
            vec![repo.clone(), wt_a.clone()],
            "{case}: the {case} project keeps its last successful listing"
        );
    }
}

#[test]
fn a_sticky_project_nothing_names_leaves_when_its_folder_is_gone() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[]);
    let (snapshot, _, _) = worker.gather_resolving(&ports, &tracking, 0);
    assert!(matches!(
        listing_of(&snapshot, &repo),
        Some(Listing::Fresh { .. })
    ));

    let away = sandbox.root.join("repo-away");
    rename(&repo, &away);
    let (snapshot, _, _) = worker.gather_resolving(&ports, &tracking, 6_000);
    rename(&away, &repo);
    assert_eq!(listing_of(&snapshot, &repo), None, "no longer known");

    // Back on disk with a failing listing: nothing was retained, so it reads "never".
    record.fail(Some(GitCallKind::WorktreeList));
    let (snapshot, _, _) = worker.gather_resolving(&ports, &tracking, 12_000);
    assert!(
        matches!(listing_of(&snapshot, &repo), Some(Listing::Never { .. })),
        "{:?}",
        listing_of(&snapshot, &repo)
    );
}

// --- F-5: a worktree's creation time lives as long as the worktree, not its path --------------

#[test]
fn a_worktree_removed_and_recreated_at_its_path_reads_its_new_creation_time() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[]);
    record.create(&wt_a, Timestamp::new(100));
    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0))
    );

    sandbox.git(&repo, &["worktree", "remove", &wt_a.to_string_lossy()]);
    let (_, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(
        rows(&derived, &repo),
        vec![repo.clone()],
        "a successful listing without it"
    );

    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            &wt_a.to_string_lossy(),
            "wt-a",
        ],
    );
    record.create(&wt_a, Timestamp::new(200));
    let (_, derived, _) = worker.gather(&ports, &tracking, 12_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(200), ElapsedMillis::new(12_000)),
        "a new worktree at the old path is a new creation"
    );
}

#[test]
fn a_project_dropped_and_found_again_reads_its_worktrees_creation_times_afresh() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[]);
    record.create(&wt_a, Timestamp::new(100));
    let (_, derived, _) = worker.gather_resolving(&ports, &tracking, 0);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0))
    );

    let away = sandbox.root.join("repo-away");
    rename(&repo, &away);
    let (_, derived, _) = worker.gather_resolving(&ports, &tracking, 6_000);
    rename(&away, &repo);
    assert!(
        crypt(&derived, &repo).is_none(),
        "dropped: its folder was gone"
    );

    record.create(&wt_a, Timestamp::new(200));
    let (_, derived, _) = worker.gather_resolving(&ports, &tracking, 12_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(200), ElapsedMillis::new(12_000))
    );
}

#[test]
fn a_dropped_projects_per_fact_answers_and_back_offs_are_retired_with_it() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    own_commit(&sandbox, &wt_a);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    worker.fact_lane = Duration::from_millis(100);
    record.start_clock();
    record.cost_of(&wt_a, GitCallKind::LogRaw, Duration::from_secs(60));
    // 0: the merge is cut after status; 1000: backed off; 2000: the rest answered.
    for elapsed in [0, 1_000, 2_000] {
        let _ = worker.gather_resolving(&ports, &tracking, elapsed);
    }
    record.clear();
    let _ = worker.gather_resolving(&ports, &tracking, 3_000);
    assert_eq!(
        record.fact_calls_in(&wt_a),
        0,
        "the control: everything is held"
    );

    let away = sandbox.root.join("repo-away");
    rename(&repo, &away);
    let (_, derived, _) = worker.gather_resolving(&ports, &tracking, 4_000);
    rename(&away, &repo);
    assert!(
        crypt(&derived, &repo).is_none(),
        "dropped: its folder was gone"
    );

    // Found again inside every answer's TTL, at the same HEAD and tips: nothing kept from before
    // the drop is served, the backed-off merge included.
    record.clear();
    let (_, derived, _) = worker.gather_resolving(&ports, &tracking, 5_000);
    for kind in [
        GitCallKind::Status,
        GitCallKind::IsAncestor,
        GitCallKind::LogRaw,
    ] {
        assert_eq!(
            record.fact_calls_of(&wt_a, kind),
            1,
            "{kind:?}: {:?}",
            record.fact_kinds_in(&wt_a)
        );
    }
    assert_eq!(
        learned(&row(&derived, &repo, &wt_a).facts.untracked, "untracked"),
        5_000
    );
}

#[test]
fn a_learned_creation_time_survives_a_failed_listing_and_is_not_read_again() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[]);
    record.create(&wt_a, Timestamp::new(100));
    let _ = worker.gather(&ports, &tracking, 0);

    record.fail(Some(GitCallKind::WorktreeList));
    record.create(&wt_a, Timestamp::new(200));
    record.clear();
    let (snapshot, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(
        stale_paths(listing_of(&snapshot, &repo), 0, "stale"),
        vec![repo.clone(), wt_a.clone()]
    );
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0)),
        "kept, with its own age"
    );
    assert!(!record.created_reads().contains(&wt_a), "not read again");
}

// --- slice3-r2 F-2, F-3, F-6: a row's state lives exactly as long as its observation ----------

/// The listed paths of a fresh listing and its sample instant.
fn fresh_paths(listing: Option<&Listing>, what: &str) -> (Vec<PathBuf>, u64) {
    match listing {
        Some(Listing::Fresh { entries, sampled }) => (
            entries.iter().map(|entry| entry.path.clone()).collect(),
            sampled.as_u64(),
        ),
        other => panic!("{what}: a fresh listing, got {other:?}"),
    }
}

#[test]
fn a_row_a_successful_listing_omits_keeps_its_creation_time_while_an_agent_proves_it() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let agent = card("agent");
    let tracked = |raised: bool| {
        let agent = vec![agent.clone()];
        Tracked {
            raised: if raised { agent.clone() } else { Vec::new() },
            buried: if raised { Vec::new() } else { agent },
            sticky: vec![repo.clone()],
            ..Tracked::default()
        }
        .build()
    };
    let mut worker = Worker::new(&sandbox, &[]);
    record.create(&wt_a, Timestamp::new(100));
    let raised = ports(&sandbox, &record, &[(agent.clone(), wt_a.clone(), None)]);
    let (_, derived, _) = worker.gather(&raised, &tracked(true), 0);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0))
    );

    // From here every listing succeeds without wt-a, and its creation time cannot be read.
    let head = sandbox.git_output(&repo, &["rev-parse", "HEAD"]);
    record.answer(
        GitCallKind::WorktreeList,
        Some(answered(&format!(
            "worktree {}\0HEAD {head}\0branch refs/heads/main\0\0",
            repo.display()
        ))),
    );
    record.fail_created(&wt_a);
    let live = ports(
        &sandbox,
        &record,
        &[(agent.clone(), wt_a.clone(), Some(4_242))],
    );
    for (phase, ports, tracking, elapsed) in [
        ("Raised", &raised, tracked(true), 6_000),
        ("Buried while live", &live, tracked(false), 12_000),
    ] {
        record.clear();
        let (snapshot, derived, _) = worker.gather_resolving(ports, &tracking, elapsed);
        let (listed, sampled) = fresh_paths(listing_of(&snapshot, &repo), phase);
        assert_eq!(
            (listed, sampled),
            (vec![repo.clone()], elapsed),
            "{phase}: a successful listing omits it"
        );
        assert!(
            matches!(
                resolution_of(&snapshot, &wt_a),
                Some(RepoOutcome::Repository { toplevel, .. }) if toplevel == wt_a
            ),
            "{phase}: this gather's own resolution proves it"
        );
        let drawn = row(&derived, &repo, &wt_a);
        assert_eq!(drawn.listing, ListingProvenance::Resolved, "{phase}");
        assert_eq!(
            drawn.created,
            GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0)),
            "{phase}: a continuously proven row keeps its birth and its age"
        );
        assert!(
            !record.created_reads().contains(&wt_a),
            "{phase}: not read again"
        );
    }
}

/// A worktree only its Card's resolution ever proved — the project's first listing failed
/// (`cached` false), or the cached listing predates it (`cached` true) — is removed; once a
/// successful listing and no proof name it, it has ended, and a worktree made at its path later
/// is a new one with its own creation time.
fn a_card_proven_row_ends_with_its_observation(cached: bool) {
    let label = if cached {
        "cached listing"
    } else {
        "failed first listing"
    };
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &[]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let agent = card("agent");
    let with_agent = Tracked {
        raised: vec![agent.clone()],
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let without = sticky(&[&repo]);
    let quiet = ports(&sandbox, &record, &[]);
    let mut worker = Worker::new(&sandbox, &[]);
    let start = if cached {
        let (snapshot, _, _) = worker.gather(&quiet, &without, 0);
        assert_eq!(
            fresh_paths(listing_of(&snapshot, &repo), label),
            (vec![repo.clone()], 0)
        );
        1_000
    } else {
        record.fail(Some(GitCallKind::WorktreeList));
        0
    };
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "wt-a",
            &wt_a.to_string_lossy(),
        ],
    );
    record.create(&wt_a, Timestamp::new(100));
    let raised = ports(&sandbox, &record, &[(agent.clone(), wt_a.clone(), None)]);
    let (snapshot, derived, _) = worker.gather(&raised, &with_agent, start);
    if cached {
        assert_eq!(
            fresh_paths(listing_of(&snapshot, &repo), label),
            (vec![repo.clone()], 0),
            "{label}: the cached listing lacks it"
        );
    } else {
        assert!(
            matches!(listing_of(&snapshot, &repo), Some(Listing::Never { .. })),
            "{label}"
        );
    }
    let drawn = row(&derived, &repo, &wt_a);
    assert_eq!(drawn.listing, ListingProvenance::Resolved, "{label}");
    assert_eq!(
        drawn.created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(start)),
        "{label}"
    );

    record.fail(None);
    sandbox.git(&repo, &["worktree", "remove", &wt_a.to_string_lossy()]);
    let (snapshot, derived, _) = worker.gather(&quiet, &without, 6_000);
    assert_eq!(
        fresh_paths(listing_of(&snapshot, &repo), label),
        (vec![repo.clone()], 6_000),
        "{label}: a successful listing without it"
    );
    assert_eq!(rows(&derived, &repo), vec![repo.clone()], "{label}");

    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            &wt_a.to_string_lossy(),
            "wt-a",
        ],
    );
    record.create(&wt_a, Timestamp::new(200));
    let (_, derived, _) = worker.gather(&quiet, &without, 12_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(200), ElapsedMillis::new(12_000)),
        "{label}: a new worktree at the old path is a new creation"
    );
}

#[test]
fn a_card_proven_row_after_a_failed_first_listing_is_new_when_recreated_after_its_end() {
    a_card_proven_row_ends_with_its_observation(false);
}

#[test]
fn a_card_proven_row_missing_from_the_cached_listing_is_new_when_recreated_after_its_end() {
    a_card_proven_row_ends_with_its_observation(true);
}

/// How the resolver fails on a Card's folder for one gather.
#[derive(Debug, Clone, Copy)]
enum FailedResolution {
    /// It cannot run git at all: `Unresolved`.
    NoGit,
    /// git refuses a malformed global configuration with exit 128, which for an intact linked
    /// worktree's `.git` pointer reads `WorktreeLinkBroken`.
    RefusedConfig,
}

impl FailedResolution {
    /// A resolver that fails this way, built over the sandbox's own environment.
    fn resolver(self, sandbox: &Sandbox) -> RepoProbe {
        match self {
            Self::NoGit => RepoProbe::with_env(vec![(
                OsString::from("PATH"),
                sandbox.root.join("no-git-here").into_os_string(),
            )]),
            Self::RefusedConfig => {
                let malformed = sandbox.home.join("malformed.gitconfig");
                ok(
                    std::fs::write(&malformed, "[unterminated\n"),
                    "malformed config",
                );
                RepoProbe::with_env(
                    sandbox
                        .env()
                        .into_iter()
                        .map(|(name, value)| {
                            if name == "GIT_CONFIG_GLOBAL" {
                                (name, malformed.clone().into_os_string())
                            } else {
                                (name, value)
                            }
                        })
                        .collect(),
                )
            }
        }
    }
}

/// Which successful listing the gather whose resolution fails is served.
#[derive(Debug, Clone, Copy)]
enum ListingDuringFailure {
    /// The listing cached at 0, before the worktree was seen.
    CachedBefore,
    /// A new listing, sampled after the worktree was seen, that omits it (answered through the
    /// controlled runner): only the failed resolution keeps the row's end unobserved.
    OmittingAfter,
}

/// A Card-proven worktree learns birth 100 at 1000; for one gather its Card's resolution fails
/// (`failure`) while the served listing lacks it (`listing`); when its Card resolves again the
/// creation time is the one learned at 1000, whatever the metadata reader says now.
fn a_card_proven_row_keeps_its_creation_time_through_a_failed_resolution(
    failure: FailedResolution,
    listing: ListingDuringFailure,
) {
    let label = format!("{failure:?}, {listing:?}");
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &[]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let agent = card("agent");
    let with_agent = Tracked {
        raised: vec![agent.clone()],
        sticky: vec![repo.clone()],
        ..Tracked::default()
    }
    .build();
    let mut worker = Worker::new(&sandbox, &[]);
    let _ = worker.gather(&ports(&sandbox, &record, &[]), &sticky(&[&repo]), 0);
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "wt-a",
            &wt_a.to_string_lossy(),
        ],
    );
    record.create(&wt_a, Timestamp::new(100));
    let raised = ports(&sandbox, &record, &[(agent, wt_a.clone(), None)]);
    let (_, derived, _) = worker.gather(&raised, &with_agent, 1_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(1_000)),
        "{label}"
    );

    let (failed_at, sampled) = match listing {
        ListingDuringFailure::CachedBefore => (2_000, 0),
        ListingDuringFailure::OmittingAfter => {
            let head = sandbox.git_output(&repo, &["rev-parse", "HEAD"]);
            record.answer(
                GitCallKind::WorktreeList,
                Some(answered(&format!(
                    "worktree {}\0HEAD {head}\0branch refs/heads/main\0\0",
                    repo.display()
                ))),
            );
            (6_000, 6_000)
        }
    };
    // For one gather only the resolver fails; the fact probe and the fixture's own git do not.
    worker.repo_cache = RepoCache::new(failure.resolver(&sandbox));
    let (snapshot, derived, _) = worker.gather(&raised, &with_agent, failed_at);
    let outcome = resolution_of(&snapshot, &wt_a);
    match failure {
        FailedResolution::NoGit => assert!(
            matches!(outcome, Some(RepoOutcome::Unresolved { .. })),
            "{label}: the control: its proof could not be read, got {outcome:?}"
        ),
        FailedResolution::RefusedConfig => {
            assert!(
                matches!(outcome, Some(RepoOutcome::WorktreeLinkBroken { .. })),
                "{label}: the control: git refused with exit 128, got {outcome:?}"
            );
            assert!(
                matches!(
                    sandbox.repo_probe().resolve(&wt_a),
                    Ok(Some(info)) if info.toplevel == wt_a
                ),
                "{label}: the control: a clean resolver still resolves the unchanged worktree"
            );
        }
    }
    assert_eq!(
        fresh_paths(listing_of(&snapshot, &repo), &label),
        (vec![repo.clone()], sampled),
        "{label}: a successful listing without it"
    );
    assert!(!rows(&derived, &repo).contains(&wt_a), "{label}");

    record.answer(GitCallKind::WorktreeList, None);
    record.create(&wt_a, Timestamp::new(200));
    let (_, derived, _) = worker.gather_resolving(&raised, &with_agent, failed_at + 1_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(1_000)),
        "{label}: a failed observation is no end: the same worktree, its creation time kept"
    );
}

#[test]
fn a_card_proven_row_keeps_its_creation_time_through_a_resolution_that_could_not_be_read() {
    for listing in [
        ListingDuringFailure::CachedBefore,
        ListingDuringFailure::OmittingAfter,
    ] {
        a_card_proven_row_keeps_its_creation_time_through_a_failed_resolution(
            FailedResolution::NoGit,
            listing,
        );
    }
}

#[test]
fn a_card_proven_row_keeps_its_creation_time_through_a_git_configuration_refusal() {
    for listing in [
        ListingDuringFailure::CachedBefore,
        ListingDuringFailure::OmittingAfter,
    ] {
        a_card_proven_row_keeps_its_creation_time_through_a_failed_resolution(
            FailedResolution::RefusedConfig,
            listing,
        );
    }
}

#[test]
fn a_listing_cached_before_a_worktree_was_seen_does_not_end_it_while_it_is_unoccupied() {
    for reread in [None, Some(Timestamp::new(200))] {
        let label = format!("metadata rereads {reread:?}");
        let sandbox = Sandbox::new();
        let repo = sandbox.repository("repo", &[]);
        let wt_a = sandbox.root.join("wt-a");
        let record = Record::default();
        let agent = card("agent");
        let with_agent = Tracked {
            raised: vec![agent.clone()],
            sticky: vec![repo.clone()],
            ..Tracked::default()
        }
        .build();
        let without = sticky(&[&repo]);
        let quiet = ports(&sandbox, &record, &[]);
        let mut worker = Worker::new(&sandbox, &[]);
        let (snapshot, _, _) = worker.gather(&quiet, &without, 0);
        assert_eq!(
            fresh_paths(listing_of(&snapshot, &repo), &label),
            (vec![repo.clone()], 0),
            "{label}: a main-only listing, cached at 0"
        );

        sandbox.git(
            &repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "wt-a",
                &wt_a.to_string_lossy(),
            ],
        );
        record.create(&wt_a, Timestamp::new(100));
        let raised = ports(&sandbox, &record, &[(agent.clone(), wt_a.clone(), None)]);
        let (_, derived, _) = worker.gather(&raised, &with_agent, 1_000);
        assert_eq!(
            row(&derived, &repo, &wt_a).created,
            GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(1_000)),
            "{label}: Card-proven, birth learned at 1000"
        );

        // Unoccupied for one gather: nothing resolves into wt-a, and the listing served is
        // still the one sampled before wt-a was seen. The worktree itself is untouched.
        let (snapshot, derived, _) = worker.gather(&quiet, &without, 2_000);
        assert_eq!(
            fresh_paths(listing_of(&snapshot, &repo), &label),
            (vec![repo.clone()], 0),
            "{label}: the control: the cached listing, sampled at 0"
        );
        assert!(!rows(&derived, &repo).contains(&wt_a), "{label}");
        assert!(
            matches!(
                sandbox.repo_probe().resolve(&wt_a),
                Ok(Some(info)) if info.toplevel == wt_a
            ),
            "{label}: the control: wt-a still exists"
        );

        match reread {
            Some(birth) => record.create(&wt_a, birth),
            None => record.fail_created(&wt_a),
        }
        let (_, derived, _) = worker.gather_resolving(&raised, &with_agent, 3_000);
        assert_eq!(
            row(&derived, &repo, &wt_a).created,
            GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(1_000)),
            "{label}: a listing sampled before wt-a was seen is no end: its birth is kept"
        );
    }
}

#[test]
fn a_worktree_recreated_inside_the_fact_ttl_reads_its_own_status_and_creation_time() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let context = |snapshot: &TickSnapshot| match listing_of(snapshot, &repo) {
        Some(Listing::Fresh { entries, .. }) => entries
            .iter()
            .find(|entry| entry.path == wt_a)
            .map(|entry| (entry.head.clone(), entry.branch.clone())),
        other => panic!("a fresh listing, got {other:?}"),
    };
    ok(std::fs::write(wt_a.join("new.txt"), "x\n"), "untracked");
    record.create(&wt_a, Timestamp::new(100));
    let (snapshot, derived, _) = worker.gather(&ports, &tracking, 0);
    let before = context(&snapshot);
    assert!(before.is_some());
    let drawn = row(&derived, &repo, &wt_a);
    assert_eq!(
        drawn.facts.untracked,
        GitAnswer::known(1, ElapsedMillis::new(0))
    );
    assert_eq!(
        drawn.created,
        GitAnswer::known(Timestamp::new(100), ElapsedMillis::new(0))
    );

    sandbox.git(
        &repo,
        &["worktree", "remove", "--force", &wt_a.to_string_lossy()],
    );
    let (snapshot, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(
        fresh_paths(listing_of(&snapshot, &repo), "removed"),
        (vec![repo.clone()], 6_000)
    );
    assert_eq!(rows(&derived, &repo), vec![repo.clone()]);

    // A clean worktree at the same path, branch and tip, inside the fact TTL of the old report;
    // the worktree change's invalidation forces a listing that names it inside the refs window.
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            &wt_a.to_string_lossy(),
            "wt-a",
        ],
    );
    record.create(&wt_a, Timestamp::new(200));
    worker
        .repo_cache
        .invalidator()
        .invalidate_after_worktree_remove_attempt();
    record.clear();
    let (snapshot, derived, _) = worker.gather(&ports, &tracking, 7_000);
    assert_eq!(
        context(&snapshot),
        before,
        "the same context: its HEAD and branch"
    );
    assert!(record.fact_calls_in(&wt_a) > 0, "asked, never served");
    let drawn = row(&derived, &repo, &wt_a);
    assert_eq!(
        drawn.facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(7_000)),
        "a clean replacement's own status, with its own age"
    );
    assert_eq!(
        drawn.created,
        GitAnswer::known(Timestamp::new(200), ElapsedMillis::new(7_000))
    );
}

// --- F-6 and F-9: the fact lane's deadline, on a controlled clock -----------------------------

fn deadline_reason<T: std::fmt::Debug>(answer: &GitAnswer<T>, what: &str) {
    assert_eq!(
        unknown(answer, what).found,
        "cut short by the fact lane's deadline",
        "{what}"
    );
}

#[test]
fn a_row_the_deadline_keeps_cutting_does_not_starve_the_rows_planned_after_it() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let wt_a = sandbox.root.join("wt-a");
    let wt_b = sandbox.root.join("wt-b");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a, &wt_b]);
    worker.fact_lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    record.start_clock();
    // Every call in wt-a outlasts whatever is left of the lane.
    record.cost(&wt_a, Duration::from_secs(60));

    let (_, derived, costs) = worker.gather(&ports, &tracking, 0);
    assert_eq!(costs.fact_rows_probed, 1);
    deadline_reason(&row(&derived, &repo, &wt_a).facts.untracked, "wt-a, first");
    assert_eq!(
        row(&derived, &repo, &wt_b).facts.untracked,
        GitAnswer::NotAsked,
        "unreached in the gather the deadline cut"
    );

    record.clear();
    let (_, derived, costs) = worker.gather(&ports, &tracking, 1_000);
    assert_eq!(
        row(&derived, &repo, &wt_b).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(1_000)),
        "the next accepted gather reaches the row planned after the cut one"
    );
    assert_eq!(
        costs.fact_rows_probed, 2,
        "and still asks the cut row after it"
    );
    deadline_reason(&row(&derived, &repo, &wt_a).facts.untracked, "wt-a, again");

    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 2_000);
    assert_eq!(record.fact_calls_in(&wt_b), 0, "wt-b is cached now");
    assert_eq!(
        row(&derived, &repo, &wt_b).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(1_000))
    );
    assert!(
        record.fact_calls_in(&wt_a) > 0,
        "the cut row is asked again, for what it does not hold"
    );
    deadline_reason(&row(&derived, &repo, &wt_a).facts.untracked, "wt-a, third");
}

/// The position of the first fact-lane call in `dir` among `calls`.
fn first_fact_call(calls: &[(GitCallKind, PathBuf, Duration)], dir: &Path) -> Option<usize> {
    calls
        .iter()
        .position(|(kind, at, _)| at == dir && !not_per_row(*kind))
}

#[test]
fn a_worktree_recreated_where_a_cut_row_ended_is_asked_in_plan_order() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let wt_a = sandbox.root.join("wt-a");
    let wt_b = sandbox.root.join("wt-b");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a, &wt_b]);
    worker.fact_lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    record.start_clock();
    // Every call in the first wt-a outlasts whatever is left of the lane.
    record.cost(&wt_a, Duration::from_secs(60));

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    deadline_reason(&row(&derived, &repo, &wt_a).facts.untracked, "wt-a, cut");
    record.clear();
    let _ = worker.gather(&ports, &tracking, 1_000);
    let calls = record.calls();
    assert!(
        first_fact_call(&calls, &wt_b).is_some()
            && first_fact_call(&calls, &wt_b) < first_fact_call(&calls, &wt_a),
        "the control: while it lives, the cut row waits behind wt-b: {calls:?}"
    );

    // wt-a ends: removed, and a successful listing sampled after it was last seen omits it.
    sandbox.git(
        &repo,
        &["worktree", "remove", "--force", &wt_a.to_string_lossy()],
    );
    let (snapshot, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(
        fresh_paths(listing_of(&snapshot, &repo), "ended"),
        (vec![repo.clone(), wt_b.clone()], 6_000)
    );
    assert_eq!(rows(&derived, &repo), vec![repo.clone(), wt_b.clone()]);

    // A new worktree at the same path, cheap this time; at 17000 the listing names it and
    // wt-b's cached report has expired, so both are due.
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            &wt_a.to_string_lossy(),
            "wt-a",
        ],
    );
    record.cost(&wt_a, Duration::ZERO);
    record.clear();
    let (_, derived, costs) = worker.gather(&ports, &tracking, 17_000);
    let calls = record.calls();
    assert_eq!(costs.fact_rows_probed, 2, "both rows are due: {calls:?}");
    assert!(
        first_fact_call(&calls, &wt_a).is_some()
            && first_fact_call(&calls, &wt_a) < first_fact_call(&calls, &wt_b),
        "the new wt-a is asked in plan order, not behind its predecessor's cut: {calls:?}"
    );
    for at in [&wt_a, &wt_b] {
        assert_eq!(
            row(&derived, &repo, at).facts.untracked,
            GitAnswer::known(0, ElapsedMillis::new(17_000)),
            "{}",
            at.display()
        );
    }
}

#[test]
fn the_fact_lane_deadline_is_one_absolute_budget_spent_call_by_call() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a", "wt-b"]);
    let wt_a = sandbox.root.join("wt-a");
    let wt_b = sandbox.root.join("wt-b");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a, &wt_b]);
    let lane = Duration::from_millis(100);
    worker.fact_lane = lane;
    record.start_clock();
    // Every call in wt-a consumes 30 ms of the controlled clock.
    let each = Duration::from_millis(30);
    record.cost(&wt_a, each);

    let (_, derived, costs) = worker.gather(&ports, &tracking, 0);
    let calls = record.calls();
    let given: Vec<Duration> = calls
        .iter()
        .filter(|(_, dir, _)| *dir == wt_a)
        .map(|(_, _, timeout)| *timeout)
        .collect();
    assert_eq!(
        given,
        [100, 70, 40, 10].map(Duration::from_millis).to_vec(),
        "each call gets what is left of one absolute budget, the last one less than it costs"
    );
    assert_eq!(
        calls
            .last()
            .map(|(_, dir, timeout)| (dir.clone(), *timeout)),
        Some((wt_a.clone(), Duration::from_millis(10))),
        "once spent, no later subprocess starts"
    );
    assert_eq!(record.calls_in(&wt_b), 0);
    assert_eq!(costs.fact_rows_probed, 1);

    let facts = &row(&derived, &repo, &wt_a).facts;
    assert!(
        matches!(facts.untracked, GitAnswer::Known { .. }),
        "answered before the budget ran out: {:?}",
        facts.untracked
    );
    deadline_reason(&facts.lines, "lines, after the cut");
    let unreached = &row(&derived, &repo, &wt_b).facts;
    assert_eq!(unreached.untracked, GitAnswer::NotAsked);
    assert_eq!(unreached.merge, GitAnswer::NotAsked);
}

// --- design R24: a whole answer is kept while what it was read from holds ---------------------

/// The fact lane's TTL: after it a row is asked again, but its whole answer is not forgotten.
const TTL: u64 = agentlemancer_system::worktree_lanes::FACTS_TTL_MILLIS;

/// Whether any of `facts` is the Unknown a deadline cut leaves.
fn cut_short(facts: &agentlemancer_core::git_facts::ChamberFacts) -> bool {
    fn by_deadline<T>(answer: &GitAnswer<T>) -> bool {
        matches!(
            answer,
            GitAnswer::Unknown(failure) if failure.found == "cut short by the fact lane's deadline"
        )
    }
    by_deadline(&facts.merge)
        || by_deadline(&facts.changed)
        || by_deadline(&facts.untracked)
        || by_deadline(&facts.conflicted)
        || by_deadline(&facts.lines)
        || by_deadline(&facts.last_commit)
}

/// Five planned rows (the main checkout and four worktrees) and the gathers that saturate the
/// lane's four rows a gather: the fifth is first answered at 6 s, and at 16 s all five are due,
/// the first four ahead of it.
const FIVE_ROW_GATHERS: [u64; 6] = [0, 6_000, 16_000, 22_000, 32_000, 38_000];

fn five_rows(sandbox: &Sandbox) -> (PathBuf, Vec<PathBuf>) {
    let names = ["wt-1", "wt-2", "wt-3", "wt-4"];
    let repo = sandbox.repository("repo", &names);
    let mut planned = vec![repo.clone()];
    planned.extend(names.iter().map(|name| sandbox.root.join(name)));
    (repo, planned)
}

#[test]
fn an_answered_row_whose_key_holds_never_reads_not_asked_again() {
    let sandbox = Sandbox::new();
    let (repo, planned) = five_rows(&sandbox);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let paths: Vec<&Path> = planned.iter().map(PathBuf::as_path).collect();
    let mut worker = Worker::new(&sandbox, &paths);
    let mut answered: BTreeSet<PathBuf> = BTreeSet::new();
    for elapsed in FIVE_ROW_GATHERS {
        let (_, derived, costs) = worker.gather(&ports, &tracking, elapsed);
        assert!(costs.fact_rows_probed <= FACT_ROWS_PER_GATHER);
        for at in &planned {
            let untracked = &row(&derived, &repo, at).facts.untracked;
            let known = matches!(untracked, GitAnswer::Known { .. });
            assert!(
                known || !answered.contains(at),
                "{} at {elapsed}: an answered row reads {untracked:?}",
                at.display()
            );
            if known {
                answered.insert(at.clone());
            }
        }
    }
    assert_eq!(answered.len(), planned.len(), "every row is answered");
}

#[test]
fn a_kept_answer_keeps_the_instant_it_was_learned() {
    let sandbox = Sandbox::new();
    let (repo, planned) = five_rows(&sandbox);
    let fifth = planned[4].clone();
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let paths: Vec<&Path> = planned.iter().map(PathBuf::as_path).collect();
    let mut worker = Worker::new(&sandbox, &paths);

    let _ = worker.gather(&ports, &tracking, 0);
    let (_, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(
        row(&derived, &repo, &fifth).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(6_000)),
        "the fifth row's first answer"
    );

    record.clear();
    let (_, derived, costs) = worker.gather(&ports, &tracking, 6_000 + TTL);
    assert_eq!(costs.fact_rows_probed, FACT_ROWS_PER_GATHER);
    assert_eq!(
        record.fact_calls_in(&fifth),
        0,
        "the four rows asked longer ago go first"
    );
    assert_eq!(
        row(&derived, &repo, &fifth).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(6_000)),
        "past the TTL and not reached: the kept answer, with the instant it was learned"
    );

    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 22_000);
    assert!(record.fact_calls_in(&fifth) > 0, "asked again next");
    assert_eq!(
        row(&derived, &repo, &fifth).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(22_000)),
        "a whole new answer replaces it, with its own instant"
    );
}

#[test]
fn an_answer_is_never_served_once_what_it_was_read_from_changed() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let names = ["wt-a", "wt-b", "wt-c", "wt-d"];
    let repo = sandbox.repository("repo", &names);
    let [wt_a, wt_b, wt_c, wt_d] = names.map(|name| sandbox.root.join(name));
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert_eq!(
        row(&derived, &repo, &wt_a).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(0))
    );

    // wt-a's HEAD moves; four rows never asked are planned ahead of it, so the lane's four
    // rows go to them and wt-a is not reached in a gather that samples the new HEAD, inside
    // the TTL of its old answer.
    sandbox.git(&wt_a, &["commit", "--quiet", "--allow-empty", "-m", "b"]);
    worker.planned = [&repo, &wt_b, &wt_c, &wt_d, &wt_a]
        .into_iter()
        .map(|path| ChamberId::new(path.clone()))
        .collect();
    let sampled = REFS_FRESHNESS_MILLIS + 1_000;
    assert!(sampled < TTL, "the old answer is still inside its TTL");
    record.clear();
    let (_, derived, costs) = worker.gather(&ports, &tracking, sampled);
    assert_eq!(costs.fact_rows_probed, FACT_ROWS_PER_GATHER);
    assert_eq!(record.fact_calls_in(&wt_a), 0, "wt-a is not reached");
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(
        facts.untracked,
        GitAnswer::NotAsked,
        "an answer about the old HEAD is not this row's"
    );
    assert_eq!(facts.last_commit, GitAnswer::NotAsked);

    let (_, derived, _) = worker.gather(&ports, &tracking, sampled + 1_000);
    assert_eq!(
        row(&derived, &repo, &wt_a).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(sampled + 1_000)),
        "asked about the new HEAD next"
    );
}

/// How many fact-lane calls one whole probe of `at` makes, counted by a throwaway worker before
/// any cost is set.
fn fact_calls_per_probe(
    sandbox: &Sandbox,
    ports: &Ports,
    record: &Record,
    tracking: &TrackingState,
    at: &Path,
) -> u64 {
    record.clear();
    let _ = Worker::new(sandbox, &[at]).gather(ports, tracking, 0);
    let calls = record.fact_calls_in(at);
    record.clear();
    assert!(calls > 0, "{} is asked", at.display());
    ok(u64::try_from(calls), "call count")
}

#[test]
fn a_cut_row_reaches_a_whole_answer_while_refreshes_saturate_the_lane() {
    let sandbox = Sandbox::new();
    let names = ["wt-1", "wt-2", "wt-3", "wt-4", "wt-5"];
    let repo = sandbox.repository("repo", &names);
    let planned = names.map(|name| sandbox.root.join(name));
    let cut_row = planned[2].clone();
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let lane = agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS;
    // Every row's whole probe costs 45 % of the lane: two fit a gather, and the third starts
    // with what they left and is cut.
    let per_call: Vec<Duration> = planned
        .iter()
        .map(|at| {
            let calls = fact_calls_per_probe(&sandbox, &ports, &record, &tracking, at);
            Duration::from_micros(lane * 450 / calls)
        })
        .collect();
    let paths: Vec<&Path> = planned.iter().map(PathBuf::as_path).collect();
    let mut worker = Worker::new(&sandbox, &paths);
    worker.fact_lane = Duration::from_millis(lane);
    record.start_clock();
    for (at, each) in planned.iter().zip(per_call) {
        record.cost(at, each);
    }

    // One gather every 6 s against a 10 s TTL: from the third gather on, two kept answers are
    // due for refresh every gather, which is all the lane completes. wt-3, cut in the first
    // gather with what wt-1 and wt-2 left, must not stay behind them for ever.
    let mut whole: BTreeMap<PathBuf, u64> = BTreeMap::new();
    for step in 0..=6 {
        let elapsed = step * 6_000;
        let (_, derived, _) = worker.gather(&ports, &tracking, elapsed);
        for at in &planned {
            let facts = &row(&derived, &repo, at).facts;
            let answered = matches!(facts.untracked, GitAnswer::Known { .. }) && !cut_short(facts);
            assert!(
                answered || !whole.contains_key(at),
                "{} at {elapsed}: once whole, a whole answer, fresh or kept: {facts:?}",
                at.display()
            );
            if answered {
                whole.entry(at.clone()).or_insert(elapsed);
            }
        }
        if step == 0 {
            assert!(
                cut_short(&row(&derived, &repo, &cut_row).facts),
                "the control: after two rows, wt-3 does not fit"
            );
        }
    }
    assert_eq!(
        whole.get(&cut_row),
        Some(&12_000),
        "the cut row waits since its first cut, reaches the front and completes: {whole:?}"
    );
    assert_eq!(
        whole.len(),
        planned.len(),
        "every row is answered: {whole:?}"
    );
}

#[test]
fn a_row_that_never_fits_the_lane_does_not_starve_the_refreshes() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-p", "wt-r"]);
    let wt_p = sandbox.root.join("wt-p");
    let wt_r = sandbox.root.join("wt-r");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_p, &wt_r]);
    worker.fact_lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    record.start_clock();
    // Every call in wt-p outlasts the whole lane, every gather.
    record.cost(&wt_p, Duration::from_secs(60));

    let _ = worker.gather(&ports, &tracking, 0);
    let (_, derived, _) = worker.gather(&ports, &tracking, 1_000);
    assert_eq!(
        row(&derived, &repo, &wt_r).facts.untracked,
        GitAnswer::known(0, ElapsedMillis::new(1_000))
    );

    // From here wt-r is due once a TTL; wt-p, which never completes a call, backs off each fact
    // a whole lane cannot answer (bugfix-2 D3) and asks each again once per TTL.
    let mut refreshed = Vec::new();
    for elapsed in (1..=4).map(|step| 1_000 + step * TTL / 2) {
        let (_, derived, _) = worker.gather(&ports, &tracking, elapsed);
        match &row(&derived, &repo, &wt_r).facts.untracked {
            GitAnswer::Known { learned, .. } => refreshed.push(learned.as_u64()),
            other => panic!("wt-r at {elapsed}: a whole answer, fresh or kept, got {other:?}"),
        }
        assert!(
            cut_short(&row(&derived, &repo, &wt_p).facts)
                || row(&derived, &repo, &wt_p).facts.untracked == GitAnswer::NotAsked,
            "wt-p never has a whole answer"
        );
    }
    assert!(
        refreshed.iter().any(|learned| *learned > 1_000),
        "wt-r is asked again although wt-p never completes a call: {refreshed:?}"
    );
    // Gathers at 0, 1 000 and every half TTL to 21 000: a fact asked once per TTL is asked at
    // most once before its back-off and once in each TTL after it.
    let last = 1_000 + 4 * TTL / 2;
    let bound = 1 + usize::try_from(last.div_ceil(TTL)).unwrap_or(usize::MAX);
    for kind in [
        GitCallKind::FilterConfig,
        GitCallKind::IsAncestor,
        GitCallKind::Shortstat,
        GitCallKind::LastCommit,
    ] {
        let asked = record.fact_calls_of(&wt_p, kind);
        assert!(
            asked <= bound,
            "wt-p's {kind:?} is asked {asked} times in {last} ms, at most {bound}: {:?}",
            record.fact_kinds_in(&wt_p)
        );
    }
}

// --- bugfix-2 D3 (b): answers kept per fact, under what each was read from --------------------

/// Whether `facts` is a whole answer: status Known and nothing the deadline cut.
fn whole(facts: &agentlemancer_core::git_facts::ChamberFacts) -> bool {
    matches!(facts.untracked, GitAnswer::Known { .. }) && !cut_short(facts)
}

/// The instant a Known answer was learned.
fn learned<T: std::fmt::Debug>(answer: &GitAnswer<T>, what: &str) -> u64 {
    match answer {
        GitAnswer::Known { learned, .. } => learned.as_u64(),
        other => panic!("{what}: Known, got {other:?}"),
    }
}

/// One worktree row `wt-a` planned alone, with a lane worker of `lane` (or unhurried).
fn one_row(
    sandbox: &Sandbox,
    record: &Record,
    lane: Option<Duration>,
) -> (PathBuf, PathBuf, Ports, TrackingState) {
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let ports = ports(sandbox, record, &[]);
    let tracking = sticky(&[&repo]);
    if lane.is_some() {
        record.start_clock();
    }
    (repo, wt_a, ports, tracking)
}

/// A commit of the worktree's own on its branch, so its tip is not in the base (landed path).
fn own_commit(sandbox: &Sandbox, worktree: &Path) {
    sandbox.git(
        worktree,
        &["commit", "--quiet", "--allow-empty", "-m", "own work"],
    );
}

#[test]
fn a_cut_row_resumes_without_asking_what_it_answered() {
    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let calls = fact_calls_per_probe(&sandbox, &ports, &record, &tracking, &wt_a);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    worker.fact_lane = Duration::from_millis(100);
    record.start_clock();
    // Three 30 ms calls fit the 100 ms lane; the fourth is cut.
    record.cost(&wt_a, Duration::from_millis(30));
    let per_gather = 3;
    assert!(
        calls > per_gather,
        "the control: the whole probe needs more than one lane"
    );
    let gathers = calls.div_ceil(per_gather);

    let mut whole_at = None;
    for step in 0..gathers + 2 {
        let elapsed = step * 1_000;
        record.clear();
        let (_, derived, _) = worker.gather(&ports, &tracking, elapsed);
        let facts = &row(&derived, &repo, &wt_a).facts;
        if step == 0 {
            assert!(cut_short(facts), "the control: the first gather is cut");
        } else {
            for kind in [
                GitCallKind::FilterConfig,
                GitCallKind::Status,
                GitCallKind::IsAncestor,
            ] {
                assert_eq!(
                    record.fact_calls_of(&wt_a, kind),
                    0,
                    "at {elapsed}: {kind:?} answered at 0 is not asked again: {:?}",
                    record.fact_kinds_in(&wt_a)
                );
            }
        }
        if whole(facts) && whole_at.is_none() {
            whole_at = Some(elapsed);
            assert_eq!(
                learned(&facts.untracked, "untracked"),
                0,
                "the untracked count keeps the instant git answered it"
            );
            assert!(
                learned(&facts.lines, "lines") > 0,
                "lines carries its own later instant: {:?}",
                facts.lines
            );
        }
    }
    assert_eq!(
        whole_at,
        Some((gathers - 1) * 1_000),
        "whole within as many lanes as its {calls} calls need, three a lane"
    );
}

#[test]
fn a_whole_row_assembled_across_gathers_is_refreshed_from_its_oldest_answer() {
    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, Some(Duration::ZERO));
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    worker.fact_lane = Duration::from_millis(100);
    // Status alone (with its filter query) fits at 0; the reflog is cut, then answered at 1000.
    record.cost_of(&wt_a, GitCallKind::FilterConfig, Duration::from_millis(40));
    record.cost_of(&wt_a, GitCallKind::Status, Duration::from_millis(40));
    record.cost_of(&wt_a, GitCallKind::IsAncestor, Duration::from_millis(15));
    record.cost_of(&wt_a, GitCallKind::Reflog, Duration::from_millis(60));

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert!(
        cut_short(&row(&derived, &repo, &wt_a).facts),
        "the control: cut at 0"
    );
    let (_, derived, _) = worker.gather(&ports, &tracking, 1_000);
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert!(whole(facts), "whole at 1000: {facts:?}");
    assert_eq!(learned(&facts.untracked, "untracked"), 0);
    assert_eq!(learned(&facts.merge, "merge"), 1_000);

    // Status was asked at 0: it is due at the TTL, not at the assembling gather's 1000 + TTL.
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, TTL);
    assert_eq!(
        record.fact_calls_of(&wt_a, GitCallKind::Status),
        1,
        "{:?}",
        record.fact_kinds_in(&wt_a)
    );
    assert_eq!(
        record.fact_calls_of(&wt_a, GitCallKind::Reflog),
        0,
        "the reflog merge, asked at 1000, is not due yet"
    );
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(learned(&facts.untracked, "untracked"), TTL);
    assert_eq!(learned(&facts.merge, "merge"), 1_000);

    // The reflog merge is due at its own 1000 + TTL.
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 1_000 + TTL);
    assert_eq!(
        record.fact_kinds_in(&wt_a),
        [GitCallKind::Reflog],
        "only what expired is asked"
    );
    assert_eq!(
        learned(&row(&derived, &repo, &wt_a).facts.merge, "merge"),
        1_000 + TTL
    );
}

#[test]
fn a_moved_base_tip_asks_again_only_the_answers_read_from_it() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert!(whole(&row(&derived, &repo, &wt_a).facts));

    sandbox.git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "on main"],
    );
    let sampled = REFS_FRESHNESS_MILLIS + 1_000;
    assert!(sampled < TTL, "status is still inside its TTL");
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, sampled);
    let kinds = record.fact_kinds_in(&wt_a);
    for asked in [GitCallKind::IsAncestor, GitCallKind::Shortstat] {
        assert!(
            kinds.contains(&asked),
            "{asked:?} reads the base tip: {kinds:?}"
        );
    }
    for kept in [
        GitCallKind::LastCommit,
        GitCallKind::RevListCount,
        GitCallKind::Status,
        GitCallKind::FilterConfig,
    ] {
        assert!(!kinds.contains(&kept), "{kept:?} does not: {kinds:?}");
    }
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert!(whole(facts), "{facts:?}");
    assert_eq!(learned(&facts.last_commit, "last commit"), 0);
    assert_eq!(learned(&facts.lines, "lines"), sampled);
}

#[test]
fn a_refresh_asks_only_what_expires() {
    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    own_commit(&sandbox, &wt_a);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    assert!(whole(&row(&derived, &repo, &wt_a).facts));
    assert!(
        record.fact_calls_of(&wt_a, GitCallKind::MergeBase) > 0,
        "the control: the landed path was asked"
    );

    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, TTL);
    let kinds = record.fact_kinds_in(&wt_a);
    assert!(kinds.contains(&GitCallKind::Status), "{kinds:?}");
    assert!(
        kinds.iter().all(|kind| matches!(
            kind,
            GitCallKind::FilterConfig
                | GitCallKind::Status
                | GitCallKind::Reflog
                | GitCallKind::IsAncestor
        )),
        "landed-path, lines and last-commit answers are kept by their OIDs: {kinds:?}"
    );
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(learned(&facts.untracked, "untracked"), TTL);
    assert_eq!(learned(&facts.merge, "merge"), 0);
}

/// `rev-parse --is-shallow-repository` answering `value`.
fn shallow(value: bool) -> CallOutcome {
    CallOutcome::Exited {
        code: Some(0),
        stdout: format!("{value}\n").into_bytes(),
        stderr: Vec::new(),
    }
}

/// The calls that read the commit graph.
const GRAPH_CALLS: [GitCallKind; 7] = [
    GitCallKind::IsAncestor,
    GitCallKind::Reflog,
    GitCallKind::MergeBase,
    GitCallKind::DiffRaw,
    GitCallKind::LogRaw,
    GitCallKind::Shortstat,
    GitCallKind::RevListCount,
];

#[test]
fn a_kept_graph_answer_is_never_served_while_history_is_shallow() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    let facts = row(&derived, &repo, &wt_a).facts.clone();
    assert!(whole(&facts));

    record.answer(GitCallKind::IsShallow, Some(shallow(true)));
    let sampled = REFS_FRESHNESS_MILLIS + 1_000;
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, sampled);
    let kinds = record.fact_kinds_in(&wt_a);
    assert!(
        GRAPH_CALLS.iter().all(|kind| !kinds.contains(kind)),
        "{kinds:?}"
    );
    let now = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(
        unknown(&now.lines, "lines while shallow").found,
        "shallow clone: history incomplete"
    );
    assert_eq!(
        unknown(&now.merge, "merge while shallow").found,
        "shallow clone: history incomplete"
    );

    // Complete again: unshallowing only adds history, so the kept answers are served as they
    // were learned, without a graph call.
    record.answer(GitCallKind::IsShallow, None);
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 2 * sampled);
    let kinds = record.fact_kinds_in(&wt_a);
    assert!(
        GRAPH_CALLS.iter().all(|kind| !kinds.contains(kind)),
        "{kinds:?}"
    );
    let again = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(again.lines, facts.lines);
    assert_eq!(again.merge, facts.merge);
}

#[test]
fn an_answer_about_an_older_head_is_never_offered() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let _ = worker.gather(&ports, &tracking, 0);

    own_commit(&sandbox, &wt_a);
    let sampled = REFS_FRESHNESS_MILLIS + 1_000;
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, sampled);
    assert_eq!(
        record.fact_calls_of(&wt_a, GitCallKind::LastCommit),
        1,
        "the last commit of the older HEAD is not this row's"
    );
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert_eq!(learned(&facts.last_commit, "last commit"), sampled);
    assert_eq!(learned(&facts.untracked, "untracked"), sampled);
}

#[test]
fn a_row_assembled_from_kept_answers_costs_no_row_of_the_lane() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let _ = worker.gather(&ports, &tracking, 0);

    // A shallow sample changes what the whole report was read from, and back; every per-fact
    // answer still holds, inside status's TTL.
    record.answer(GitCallKind::IsShallow, Some(shallow(true)));
    let _ = worker.gather(&ports, &tracking, REFS_FRESHNESS_MILLIS);
    record.answer(GitCallKind::IsShallow, None);
    record.clear();
    let (_, derived, costs) = worker.gather(&ports, &tracking, 2 * REFS_FRESHNESS_MILLIS);
    assert_eq!(
        record.fact_calls_in(&wt_a),
        0,
        "{:?}",
        record.fact_kinds_in(&wt_a)
    );
    assert_eq!(costs.fact_rows_probed, 0);
    assert!(whole(&row(&derived, &repo, &wt_a).facts));
}

#[test]
fn an_ended_worktrees_answers_are_retired_with_it() {
    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, None);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let _ = worker.gather(&ports, &tracking, 0);

    sandbox.git(
        &repo,
        &["worktree", "remove", "--force", &wt_a.to_string_lossy()],
    );
    let (_, derived, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(rows(&derived, &repo), vec![repo.clone()], "wt-a has ended");

    // Recreated at the path on the same branch: the same HEAD and tips, but a new worktree.
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            &wt_a.to_string_lossy(),
            "wt-a",
        ],
    );
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 12_000);
    for kind in [
        GitCallKind::Status,
        GitCallKind::IsAncestor,
        GitCallKind::Shortstat,
        GitCallKind::LastCommit,
    ] {
        assert_eq!(
            record.fact_calls_of(&wt_a, kind),
            1,
            "{kind:?}: {:?}",
            record.fact_kinds_in(&wt_a)
        );
    }
    assert_eq!(
        learned(
            &row(&derived, &repo, &wt_a).facts.last_commit,
            "last commit"
        ),
        12_000
    );
}

// --- bugfix-2 D3 (c): a fact that alone exhausts the whole lane is asked once per TTL ---------

#[test]
fn a_fact_that_alone_exhausts_the_whole_lane_is_asked_once_per_ttl() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-p", "wt-r"]);
    let wt_p = sandbox.root.join("wt-p");
    let wt_r = sandbox.root.join("wt-r");
    own_commit(&sandbox, &wt_p);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_p, &wt_r]);
    worker.fact_lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    record.start_clock();
    // wt-p's landed-path `log --raw` outlasts the whole lane; everything else is free.
    record.cost_of(&wt_p, GitCallKind::LogRaw, Duration::from_secs(60));

    let mut log_raw_at = Vec::new();
    let mut backed_off_at = None;
    let mut wt_r_learned = BTreeSet::new();
    for elapsed in (0..=32).map(|step| step * 1_000) {
        record.clear();
        let (_, derived, _) = worker.gather(&ports, &tracking, elapsed);
        if record.fact_calls_of(&wt_p, GitCallKind::LogRaw) > 0 {
            log_raw_at.push(elapsed);
        }
        let facts = &row(&derived, &repo, &wt_p).facts;
        // Whole but for the backed-off merge, which reads the deadline's Unknown.
        let rest_known = matches!(facts.untracked, GitAnswer::Known { .. })
            && matches!(facts.lines, GitAnswer::Known { .. })
            && matches!(facts.last_commit, GitAnswer::Known { .. });
        if backed_off_at.is_none() && rest_known {
            backed_off_at = Some(elapsed);
        }
        if backed_off_at.is_some() {
            deadline_reason(&facts.merge, &format!("wt-p's merge at {elapsed}"));
            for (what, known) in [
                (
                    "untracked",
                    matches!(facts.untracked, GitAnswer::Known { .. }),
                ),
                ("lines", matches!(facts.lines, GitAnswer::Known { .. })),
                (
                    "last commit",
                    matches!(facts.last_commit, GitAnswer::Known { .. }),
                ),
            ] {
                assert!(known, "wt-p's {what} at {elapsed}: {facts:?}");
            }
        }
        if let GitAnswer::Known { learned, .. } = &row(&derived, &repo, &wt_r).facts.untracked {
            wt_r_learned.insert(learned.as_u64());
        }
    }
    assert!(
        backed_off_at.is_some(),
        "the row is whole with its merge backed off: {log_raw_at:?}"
    );
    let after: Vec<u64> = log_raw_at
        .iter()
        .copied()
        .skip_while(|at| Some(*at) < backed_off_at)
        .collect();
    assert!(
        after.windows(2).all(|pair| pair[1] - pair[0] >= TTL),
        "after its back-off, `log --raw` is asked at most once per TTL: {log_raw_at:?}"
    );
    // Before its back-off it is asked at 0 (cut after the row's status), at 1 000 (with what wt-r
    // left) and at 2 000 (the first thing the whole lane asks: backed off); then once per TTL.
    assert!(
        log_raw_at.len() <= 3 + 32_000 / usize::try_from(TTL).unwrap_or(1),
        "not every gather: {log_raw_at:?}"
    );
    assert!(
        wt_r_learned.len() > 2,
        "wt-r is still refreshed: {wt_r_learned:?}"
    );
}

#[test]
fn a_fact_cut_after_its_rows_own_answers_is_asked_again_next_gather() {
    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, Some(Duration::ZERO));
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    worker.fact_lane = Duration::from_millis(100);
    // Status and its filter query use 80 ms; `is-ancestor` needs 30 and is cut, second.
    record.cost_of(&wt_a, GitCallKind::FilterConfig, Duration::from_millis(40));
    record.cost_of(&wt_a, GitCallKind::Status, Duration::from_millis(40));
    record.cost_of(&wt_a, GitCallKind::IsAncestor, Duration::from_millis(30));

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert!(
        matches!(facts.untracked, GitAnswer::Known { .. }),
        "{facts:?}"
    );
    deadline_reason(&facts.merge, "merge, carried from the cut in_base");

    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 1_000);
    assert_eq!(
        record.fact_calls_of(&wt_a, GitCallKind::IsAncestor),
        1,
        "not backed off: it was cut after the row's own status used the lane"
    );
    let facts = &row(&derived, &repo, &wt_a).facts;
    assert!(whole(facts), "the row completes: {facts:?}");
    assert_eq!(learned(&facts.untracked, "untracked"), 0);
}

#[test]
fn a_backed_off_fact_is_cleared_by_an_answer_and_by_a_new_key() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let record = Record::default();
    let (repo, wt_a, ports, tracking) = one_row(&sandbox, &record, Some(Duration::ZERO));
    own_commit(&sandbox, &wt_a);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    worker.fact_lane = Duration::from_millis(100);
    record.cost_of(&wt_a, GitCallKind::LogRaw, Duration::from_secs(60));

    // 0: the merge is cut after status; 1000: it is the first thing asked, and is backed off;
    // 2000: the rest of the row is answered and the row is whole.
    for elapsed in [0, 1_000, 2_000] {
        let _ = worker.gather(&ports, &tracking, elapsed);
    }
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, 3_000);
    assert_eq!(record.fact_calls_in(&wt_a), 0, "backed off, nothing is due");
    deadline_reason(&row(&derived, &repo, &wt_a).facts.merge, "backed off");

    // A new base tip is a new key: the merge is asked at once, not at its TTL.
    sandbox.git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "on main"],
    );
    let moved = REFS_FRESHNESS_MILLIS + 1_000;
    record.clear();
    let _ = worker.gather(&ports, &tracking, moved);
    assert_eq!(
        record.fact_calls_of(&wt_a, GitCallKind::LogRaw),
        1,
        "{:?}",
        record.fact_kinds_in(&wt_a)
    );

    // Backed off again for the new key; once `log --raw` is cheap, its TTL brings an answer.
    let mut merge = GitAnswer::NotAsked;
    let mut elapsed = moved;
    while elapsed < moved + 3 * TTL && !matches!(merge, GitAnswer::Known { .. }) {
        elapsed += 1_000;
        if elapsed == moved + 3_000 {
            record.cost_of(&wt_a, GitCallKind::LogRaw, Duration::ZERO);
        }
        let (_, derived, _) = worker.gather(&ports, &tracking, elapsed);
        merge = row(&derived, &repo, &wt_a).facts.merge.clone();
    }
    assert_eq!(
        learned(&merge, "the merge, answered"),
        elapsed,
        "an answer clears the back-off"
    );
    assert!(elapsed > moved + 3_000, "not before it was cheap");
}

#[test]
fn a_backed_off_row_the_lane_does_not_reach_reads_its_reason_never_not_asked() {
    // Before and after the held answers' TTL: an unreached row serves what it holds, stale or
    // not, with the instants it learned them — it never falls back to "not looked at yet".
    // 3000 is within the TTL of the answers learned at 0 to 2000; the second case is past it.
    for last in [3_000, 3_000 + TTL] {
        an_unreached_backed_off_row_at(last);
    }
}

fn an_unreached_backed_off_row_at(last: u64) {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-p", "wt-q", "wt-r"]);
    let [wt_p, wt_q, wt_r] = ["wt-p", "wt-q", "wt-r"].map(|name| sandbox.root.join(name));
    own_commit(&sandbox, &wt_p);
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_p, &wt_q]);
    worker.fact_lane =
        Duration::from_millis(agentlemancer_system::worktree_lanes::FACT_LANE_DEADLINE_MILLIS);
    record.start_clock();
    record.cost_of(&wt_p, GitCallKind::LogRaw, Duration::from_secs(60));
    // 0: wt-p's merge is cut after its status; 1000: wt-q first; 2000: wt-p's merge is the first
    // thing the whole lane asks, and is backed off; wt-p has no whole report yet.
    for elapsed in [0, 1_000, 2_000] {
        let _ = worker.gather(&ports, &tracking, elapsed);
    }

    // wt-r, never asked, is planned now and takes the whole lane: wt-p is not reached.
    record.cost(&wt_r, Duration::from_secs(60));
    worker.planned = [&wt_r, &wt_p, &wt_q]
        .into_iter()
        .map(|path| ChamberId::new(path.clone()))
        .collect();
    record.clear();
    let (_, derived, _) = worker.gather(&ports, &tracking, last);
    assert_eq!(
        record.fact_calls_in(&wt_p),
        0,
        "at {last}: the control: wt-p is not reached"
    );
    let facts = &row(&derived, &repo, &wt_p).facts;
    deadline_reason(
        &facts.merge,
        &format!("at {last}: a backed-off fact, unreached"),
    );
    assert_eq!(
        learned(&facts.untracked, &format!("at {last}: the status it holds")),
        0,
        "at {last}: kept with the instant it was learned: {facts:?}"
    );
}

// --- F-7, slice3-r2 F-4/F-5: no fixture git child reads the caller's or the installation's
// configuration ---------------------------------------------------------------------------------

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "One hostile parent, its controls, and the child's."
)]
fn every_fixture_git_child_stays_in_its_sandbox_under_a_hostile_parent_home() {
    const CHILD: &str = "AGENTLEMANCER_WORKTREE_GATHER_HOSTILE_PARENT_CHILD";
    /// Every variable the re-executed child is given; it inherits nothing else.
    const CONSTRUCTED: [&str; 10] = [
        "PATH",
        CHILD,
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "PI_CODING_AGENT_DIR",
        "TMPDIR",
    ];
    if std::env::var_os(CHILD).is_some() {
        let foreign: Vec<OsString> = std::env::vars_os()
            .map(|(name, _)| name)
            .filter(|name| !CONSTRUCTED.iter().any(|constructed| name == constructed))
            .collect();
        assert!(
            foreign.is_empty(),
            "the child inherits only the hostile environment built for it: {foreign:?}"
        );
        let sandbox = Sandbox::new();
        let repo = sandbox.repository("repo", &["wt-a"]);
        let wt_a = sandbox.root.join("wt-a");
        // Controls: what the fixture keeps out really breaks git in this process.
        let inherited = RepoProbe::at(PathBuf::from("git")).resolve(&repo);
        assert!(
            !matches!(inherited, Ok(Some(_))),
            "a git inheriting this process's whole environment cannot resolve: {inherited:?}"
        );
        let without_nosystem: Vec<(OsString, OsString)> = sandbox
            .env()
            .into_iter()
            .filter(|(name, _)| name != "GIT_CONFIG_NOSYSTEM")
            .collect();
        let system = RepoProbe::with_env(without_nosystem).resolve(&repo);
        assert!(
            !matches!(system, Ok(Some(_))),
            "the sandbox's own environment less GIT_CONFIG_NOSYSTEM reads the installation's \
             hostile system config: {system:?}"
        );
        // The resolver and the fact probe both stay inside the sandbox.
        let record = Record::default();
        let ports = ports(&sandbox, &record, &[]);
        let (_, derived, _) = Worker::new(&sandbox, &[&wt_a]).gather(&ports, &sticky(&[&repo]), 0);
        assert_eq!(rows(&derived, &repo), vec![repo.clone(), wt_a.clone()]);
        assert!(matches!(
            row(&derived, &repo, &wt_a).facts.untracked,
            GitAnswer::Known { .. }
        ));
        return;
    }

    let hostile = Sandbox::new();
    let home = hostile.root.join("hostile-home");
    let config = home.join(".config");
    let roots = [
        ("XDG_CONFIG_HOME", config.clone()),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_STATE_HOME", home.join(".local/state")),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_RUNTIME_DIR", home.join(".run")),
        ("PI_CODING_AGENT_DIR", home.join(".pi")),
        ("TMPDIR", hostile.root.join("tmp")),
    ];
    for (_, root) in &roots {
        ok(std::fs::create_dir_all(root), "hostile root");
    }
    ok(
        std::fs::create_dir_all(config.join("git")),
        "hostile config",
    );
    ok(
        std::fs::write(home.join(".gitconfig"), "[unterminated\n"),
        "hostile .gitconfig",
    );
    ok(
        std::fs::write(config.join("git").join("config"), "[unterminated\n"),
        "hostile XDG git config",
    );
    // An installation whose own system config is malformed, modelled without touching `/etc`: a
    // `git` first on the child's PATH that points git's system config at it unless the caller set
    // `GIT_CONFIG_NOSYSTEM`.
    let system_config = hostile.root.join("hostile-system.gitconfig");
    ok(
        std::fs::write(&system_config, "[unterminated\n"),
        "hostile system config",
    );
    let path = std::env::var_os("PATH").unwrap_or_default();
    let Some(real_git) = std::env::split_paths(&path)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.is_file())
    else {
        panic!("git on PATH");
    };
    let launcher_dir = hostile.root.join("installation");
    ok(std::fs::create_dir_all(&launcher_dir), "launcher dir");
    let launcher = launcher_dir.join("git");
    ok(
        agentlemancer_testkit::write_executable(
            &launcher,
            &format!(
                "#!/bin/sh\nif [ \"${{GIT_CONFIG_NOSYSTEM-}}\" != 1 ]; then\n    \
                 GIT_CONFIG_SYSTEM='{}'\n    export GIT_CONFIG_SYSTEM\nfi\nexec '{}' \"$@\"\n",
                system_config.display(),
                real_git.display()
            ),
        ),
        "launcher",
    );
    let child_path = ok(
        std::env::join_paths(
            std::iter::once(launcher_dir.clone()).chain(std::env::split_paths(&path)),
        ),
        "the child's PATH",
    );

    let probe = hostile.repository("probe", &[]);
    let toplevel = |git: &Path, env: &[(&str, &OsStr)]| {
        ok(
            Command::new(git)
                .env_clear()
                .env("PATH", &path)
                .envs(env.iter().copied())
                .args([
                    "-C",
                    &probe.to_string_lossy(),
                    "rev-parse",
                    "--show-toplevel",
                ])
                .output(),
            "git",
        )
        .status
        .success()
    };
    let clean_home = hostile.home.as_os_str();
    assert!(
        !toplevel(
            Path::new("git"),
            &[
                ("HOME", home.as_os_str()),
                ("GIT_CONFIG_NOSYSTEM", OsStr::new("1"))
            ]
        ),
        "the control: the hostile home really breaks git"
    );
    assert!(
        !toplevel(&launcher, &[("HOME", clean_home)]),
        "the control: the hostile installation really breaks git"
    );
    assert!(
        toplevel(
            &launcher,
            &[
                ("HOME", clean_home),
                ("GIT_CONFIG_NOSYSTEM", OsStr::new("1"))
            ]
        ),
        "the control: GIT_CONFIG_NOSYSTEM is what keeps it out"
    );

    let exe = ok(std::env::current_exe(), "this test binary");
    let output = ok(
        Command::new(exe)
            .args([
                "worktree_gather_tests::every_fixture_git_child_stays_in_its_sandbox_under_a_hostile_parent_home",
                "--exact",
            ])
            .env_clear()
            .env("PATH", &child_path)
            .env(CHILD, "1")
            .env("HOME", &home)
            .envs(roots.iter().map(|(name, root)| (*name, root.as_os_str())))
            .output(),
        "re-running this test under the hostile parent",
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "the child failed or did not run:\nstdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// --- slice-5 review F-6: the same estate read off the rendered sidebar ------------------------

/// One run of words: a word-wrapped overlay read back as the text it wraps.
fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What the sidebar draws for one gather's real `Derived` at `now`, read off rendered 40-column
/// frames through the UI's own seams (`agentlemancer_ui::frame_lines`, `handle_key`): the worktree
/// row's line, its project header's line, and the text of the info overlay `i` opens on each.
struct Screen {
    /// The worktree row's line in the list.
    row: String,
    /// The project header's line in the list.
    header: String,
    /// The info overlay on the worktree row, as one run of words.
    facts: String,
    /// The info overlay on the project header, as one run of words.
    project: String,
}

fn screen(
    derived: &Derived,
    tracking: &TrackingState,
    now: u64,
    root: &Path,
    worktree: &Path,
) -> Screen {
    use agentlemancer_ui::{
        CatalogView, CockpitFacts, KeyCode, KeyEvent, KeyModifiers, KeyOutcome, Notices, Selection,
        StateSince, UiState, UiView, frame_lines, handle_key,
    };
    let (width, height) = (40, 60);
    let catalog = CatalogView::unloaded();
    let notices = Notices::none();
    let since = StateSince::default();
    let view = UiView {
        derived,
        tracking,
        catalog: &catalog,
        notices: &notices,
        panes: &[],
        own_pane: None,
        occupants: &[],
        since: &since,
        now: Some(ElapsedMillis::new(now)),
        cockpit: &CockpitFacts::EMPTY,
    };
    let list = frame_lines(&view, &UiState::new(), width, height);
    let find = |needle: &str, what: &str| {
        list.iter()
            .find(|line| line.contains(needle) && !line.contains(" · "))
            .cloned()
            .unwrap_or_else(|| panic!("no {what} line holds {needle:?}:\n{}", list.join("\n")))
    };
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let row = find(&name(worktree), "worktree row");
    let header = find(&format!("{}❯", name(root)), "project header");
    let open = |selection: Selection| {
        let mut ui = UiState::new();
        ui.set_frame_size(width, height);
        ui.select(selection);
        assert_eq!(
            handle_key(
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                &mut ui,
                &view
            ),
            KeyOutcome::Handled
        );
        words(&frame_lines(&view, &ui, width, height).join(" "))
    };
    Screen {
        row,
        header,
        facts: open(Selection::Chamber(ChamberId::new(worktree.to_path_buf()))),
        project: open(Selection::Crypt(CryptId::new(root.to_path_buf()))),
    }
}

/// `label: Unknown — <reason>` as the overlay spells it: the reason minted inert, re-spaced the
/// way the wrap re-spaces it.
fn unknown_line(label: &str, failure: &GitFailure) -> String {
    words(&format!(
        "{label}: Unknown — {}",
        agentlemancer_core::domain::InertText::from_untrusted(&failure.found).as_str()
    ))
}

/// The F-6 consumer check, one phase of the estate: the row's mark, its listing facts Unknown
/// with the failure or gap that explains them, its same-gather folder presence, creation time and
/// status each with its own age, and the project header and its overlay saying how the listing
/// stands.
fn assert_on_screen(
    label: &str,
    shown: &Screen,
    drawn: &Chamber,
    listing: Option<&Listing>,
    matching: bool,
    created_age: &str,
    untracked: u32,
) {
    assert_eq!(
        // A word of its own: the row's name, `wt-hidden`, holds the same letters.
        shown
            .row
            .split_whitespace()
            .any(|word| word == agentlemancer_ui::HIDDEN_MARK),
        matching,
        "{label}: the row's own hide result: {:?}",
        shown.row
    );
    for expected in [
        "listing: Card-proven: a Session's folder resolved here; no listing names it".to_owned(),
        "folder: present · 1s ago".to_owned(),
        format!("created: 1970-01-01 00:00 UTC · {created_age}"),
        format!("untracked: {untracked} · 1s ago"),
        unknown_line("HEAD", &unknown(&drawn.head, label)),
        unknown_line("locked", &unknown(&drawn.locked, label)),
        unknown_line("prunable", &unknown(&drawn.prunable, label)),
    ] {
        assert!(
            shown.facts.contains(&expected),
            "{label}: the overlay shows {expected:?}:\n{}",
            shown.facts
        );
    }
    match listing {
        Some(Listing::Never { failed, .. }) => {
            assert!(
                shown.header.contains("❯ ?"),
                "{label}: the header says the listing is Unknown: {:?}",
                shown.header
            );
            let why = words(&format!(
                "listing: Unknown — no listing has succeeded yet: {}",
                agentlemancer_core::domain::InertText::from_untrusted(&failed.found).as_str()
            ));
            assert!(shown.project.contains(&why), "{label}: {}", shown.project);
            assert!(
                shown.facts.contains(&unknown_line("HEAD", failed)),
                "{label}: the listing facts are Unknown with the listing's own failure"
            );
        }
        Some(_) => {
            assert!(
                !shown.header.contains('?'),
                "{label}: a retained listing is not Unknown: {:?}",
                shown.header
            );
            assert!(
                shown.project.contains("listing: stale · last listed"),
                "{label}: {}",
                shown.project
            );
            assert!(
                shown.facts.contains("not in the last successful listing"),
                "{label}: the gap says why: {}",
                shown.facts
            );
        }
        None => panic!("{label}: the repository was listed or failed"),
    }
}

// --- F-8: the missing-listing estates through Raised → Buried while live → death --------------

/// What the Raised phase of [`a_card_proven_row_missing_from_every_listing`] gathered, handed to
/// a caller that acts on it (the go-to tests in `run.rs`, slice-6 review F-5): the accepted
/// snapshot and `Derived`, the tracking it was gathered under, and the Card-proven row's path.
pub(crate) struct RaisedEstate<'a> {
    /// The Raised gather's snapshot.
    pub(crate) snapshot: &'a TickSnapshot,
    /// The `Derived` the gather reconciled from it.
    pub(crate) derived: &'a Derived,
    /// The tracking it was gathered under: the agent Raised, the repository sticky.
    pub(crate) tracking: &'a TrackingState,
    /// The repository's root.
    pub(crate) repo: &'a Path,
    /// The Card-proven worktree row no listing names.
    pub(crate) row: &'a Path,
    /// The Raised Card in it.
    pub(crate) agent: &'a CardId,
}

/// A Raised Card's worktree no listing names — the project's first listing fails (`gap`
/// false), or the retained listing predates the worktree (`gap` true) — goes Raised → Buried
/// while live → dead over one carried lane state, its row planned throughout. `on_raised` sees
/// the Raised phase's gather once its own assertions hold.
#[expect(
    clippy::too_many_lines,
    reason = "One estate, three phases, each asserted whole."
)]
pub(crate) fn a_card_proven_row_missing_from_every_listing(
    gap: bool,
    matching: bool,
    on_raised: &mut dyn FnMut(&RaisedEstate<'_>),
) {
    let label = format!(
        "{} estate, {} glob",
        if gap { "retained-gap" } else { "failed-first" },
        if matching { "matching" } else { "non-matching" }
    );
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["old-hidden"]);
    let sibling = sandbox.root.join("old-hidden");
    let agent_row = sandbox.root.join("wt-hidden");
    let record = Record::default();
    let agent = card("agent");
    let mut worker = Worker::new(&sandbox, &[&agent_row, &sibling]);
    worker.hide = hide(&[if matching {
        "**/*-hidden"
    } else {
        "**/*-elsewhere"
    }]);
    let tracked = |raised: bool| {
        let agent = vec![agent.clone()];
        Tracked {
            raised: if raised { agent.clone() } else { Vec::new() },
            buried: if raised { Vec::new() } else { agent },
            sticky: vec![repo.clone()],
            ..Tracked::default()
        }
        .build()
    };
    let no_card_anywhere = |derived: &Derived| {
        derived
            .crypts
            .iter()
            .flat_map(|crypt| &crypt.chambers)
            .all(|chamber| !chamber.cards.contains(&agent))
    };
    let excluded_untouched = |what: &str| {
        if matching && gap {
            assert!(
                !record.reads().contains(&sibling) && !record.created_reads().contains(&sibling),
                "{label}, {what}: no metadata read for the excluded sibling"
            );
            assert_eq!(record.calls_in(&sibling), 0, "{label}, {what}: no git call");
        }
    };

    if gap {
        let quiet = ports(&sandbox, &record, &[]);
        let (snapshot, _, _) = worker.gather(&quiet, &sticky(&[&repo]), 0);
        assert!(matches!(
            listing_of(&snapshot, &repo),
            Some(Listing::Fresh { .. })
        ));
    }
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "wt-hidden",
            &agent_row.to_string_lossy(),
        ],
    );
    ok(
        std::fs::write(agent_row.join("one.txt"), "1\n"),
        "untracked",
    );
    record.create(&agent_row, Timestamp::new(111));
    record.fail(Some(GitCallKind::WorktreeList));

    // Raised and alive: the row is drawn for its Card, with its own same-gather observations.
    record.clear();
    let raised = ports(
        &sandbox,
        &record,
        &[(agent.clone(), agent_row.clone(), Some(4_242))],
    );
    let raised_tracking = tracked(true);
    let (snapshot, derived, _) = worker.gather(&raised, &raised_tracking, 6_000);
    if gap {
        assert!(
            !stale_paths(listing_of(&snapshot, &repo), 0, &label).contains(&agent_row),
            "{label}: the retained listing lacks the row"
        );
    } else {
        assert!(
            matches!(listing_of(&snapshot, &repo), Some(Listing::Never { .. })),
            "{label}"
        );
    }
    let drawn = row(&derived, &repo, &agent_row);
    assert_eq!(
        drawn.hidden, matching,
        "{label}: the mark is the path's own"
    );
    assert_eq!(drawn.cards, vec![agent.clone()], "{label}");
    assert_eq!(drawn.listing, ListingProvenance::Resolved, "{label}");
    assert_eq!(
        drawn.folder,
        GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(6_000)),
        "{label}"
    );
    assert_eq!(
        drawn.created,
        GitAnswer::known(Timestamp::new(111), ElapsedMillis::new(6_000)),
        "{label}"
    );
    assert_eq!(
        drawn.facts.untracked,
        GitAnswer::known(1, ElapsedMillis::new(6_000)),
        "{label}"
    );
    let _ = unknown(&drawn.head, &label);
    let _ = unknown(&drawn.locked, &label);
    let _ = unknown(&drawn.prunable, &label);
    excluded_untouched("Raised");
    assert_on_screen(
        &format!("{label}, Raised, on screen"),
        &screen(&derived, &tracked(true), 7_000, &repo, &agent_row),
        drawn,
        listing_of(&snapshot, &repo),
        matching,
        "1s ago",
        1,
    );
    on_raised(&RaisedEstate {
        snapshot: &snapshot,
        derived: &derived,
        tracking: &raised_tracking,
        repo: &repo,
        row: &agent_row,
        agent: &agent,
    });

    // Buried while live, past the fact TTL: still drawn without its Card; each observation
    // keeps its own age.
    ok(
        std::fs::write(agent_row.join("two.txt"), "2\n"),
        "untracked",
    );
    record.clear();
    let live = ports(
        &sandbox,
        &record,
        &[(agent.clone(), agent_row.clone(), Some(4_242))],
    );
    let (snapshot, derived, _) = worker.gather(&live, &tracked(false), 18_000);
    let drawn = row(&derived, &repo, &agent_row);
    assert_eq!(drawn.hidden, matching, "{label}");
    assert!(
        drawn.cards.is_empty(),
        "{label}: Bury stays the user's choice"
    );
    assert!(no_card_anywhere(&derived), "{label}: no Card is restored");
    assert_eq!(drawn.listing, ListingProvenance::Resolved, "{label}");
    assert_eq!(
        drawn.folder,
        GitAnswer::known(FolderPresence::Present, ElapsedMillis::new(18_000)),
        "{label}: read again this gather"
    );
    assert_eq!(
        drawn.created,
        GitAnswer::known(Timestamp::new(111), ElapsedMillis::new(6_000)),
        "{label}: the learned creation time with its own age"
    );
    assert_eq!(
        drawn.facts.untracked,
        GitAnswer::known(2, ElapsedMillis::new(18_000)),
        "{label}: this gather's status"
    );
    let _ = unknown(&drawn.head, &label);
    let _ = unknown(&drawn.locked, &label);
    let _ = unknown(&drawn.prunable, &label);
    excluded_untouched("Buried while live");
    assert_on_screen(
        &format!("{label}, Buried while live, on screen"),
        &screen(&derived, &tracked(false), 19_000, &repo, &agent_row),
        drawn,
        listing_of(&snapshot, &repo),
        matching,
        "13s ago",
        2,
    );

    // Dead: the row goes, and nothing more is asked about it.
    record.clear();
    let dead = ports(
        &sandbox,
        &record,
        &[(agent.clone(), agent_row.clone(), None)],
    );
    let (_, derived, _) = worker.gather(&dead, &tracked(false), 30_000);
    assert!(!rows(&derived, &repo).contains(&agent_row), "{label}");
    assert!(no_card_anywhere(&derived), "{label}");
    assert!(
        !record.reads().contains(&agent_row) && !record.created_reads().contains(&agent_row),
        "{label}: no metadata read after the death"
    );
    assert_eq!(
        record.calls_in(&agent_row),
        0,
        "{label}: no git call after the death"
    );
    excluded_untouched("dead");
}

#[test]
fn a_card_proven_row_after_a_failed_first_listing_lives_raised_buried_and_dies_with_its_agent() {
    for matching in [true, false] {
        a_card_proven_row_missing_from_every_listing(false, matching, &mut |_| {});
    }
}

#[test]
fn a_card_proven_row_missing_from_the_retained_listing_lives_raised_buried_and_dies_with_its_agent()
{
    for matching in [true, false] {
        a_card_proven_row_missing_from_every_listing(true, matching, &mut |_| {});
    }
}

// --- F-10: the refs cache's freshness and generation gate, counted ----------------------------

#[test]
fn the_refs_cache_is_reused_while_fresh_and_refreshed_at_five_seconds_or_a_new_generation() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[]);
    let sampled = |snapshot: &TickSnapshot| match listing_of(snapshot, &repo) {
        Some(Listing::Fresh { sampled, .. }) => sampled.as_u64(),
        other => panic!("a fresh listing, got {other:?}"),
    };

    let (snapshot, _, _) = worker.gather(&ports, &tracking, 0);
    assert_eq!((record.refs_calls(), sampled(&snapshot)), (3, 0));

    record.clear();
    let (snapshot, _, _) = worker.gather(&ports, &tracking, 4_999);
    assert_eq!(
        (record.refs_calls(), sampled(&snapshot)),
        (0, 0),
        "fresh: served, with its own sample instant"
    );

    record.clear();
    let (snapshot, _, _) = worker.gather(&ports, &tracking, 5_000);
    assert_eq!(
        (record.refs_calls(), sampled(&snapshot)),
        (3, 5_000),
        "at five seconds: asked again"
    );

    // A worktree-removal attempt moves the generation inside the fresh window; the forced
    // refresh fails.
    worker
        .repo_cache
        .invalidator()
        .invalidate_after_worktree_remove_attempt();
    record.fail(Some(GitCallKind::WorktreeList));
    record.clear();
    let (snapshot, _, _) = worker.gather(&ports, &tracking, 6_000);
    assert_eq!(record.refs_calls(), 3, "a new generation is asked at once");
    assert_eq!(
        stale_paths(
            listing_of(&snapshot, &repo),
            5_000,
            "the original sample instant"
        ),
        vec![repo.clone(), wt_a]
    );
}

/// Slice 6: a drawn plain folder's one row has its folder presence read in the same gather, so
/// a new tab can open there; an undrawn plain folder gets no read.
#[test]
fn a_drawn_plain_folder_row_has_its_folder_presence_and_an_undrawn_one_no_read() {
    let sandbox = Sandbox::new();
    let notes = sandbox.root.join("notes");
    let sketch = sandbox.root.join("sketch");
    ok(std::fs::create_dir(&notes), "notes");
    ok(std::fs::create_dir(&sketch), "sketch");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    // `notes` is added (drawn); `sketch` is only a group_order member (a plain folder there is
    // not a project).
    let tracking = Tracked {
        added: vec![notes.clone()],
        sticky: vec![sketch.clone()],
        ..Tracked::default()
    }
    .build();
    let mut lanes = WorktreeLaneState::default();
    let mut repo_cache = RepoCache::new(sandbox.repo_probe());
    let (_, derived, _) = Gather {
        ports: &ports,
        lanes: &mut lanes,
        repo_cache: &mut repo_cache,
        tracking: &tracking,
        hide: &HideSet::empty(),
        planned: &[],
        elapsed: 7,
        fact_lane: UNHURRIED,
    }
    .run();
    assert_eq!(
        row(&derived, &notes, &notes).folder,
        GitAnswer::Known {
            value: FolderPresence::Present,
            learned: ElapsedMillis::new(7),
        }
    );
    assert!(crypt(&derived, &sketch).is_none());
    assert!(record.reads().contains(&notes));
    assert!(
        !record.reads().contains(&sketch),
        "an undrawn folder is not read"
    );
}

/// Arc 17 slice 2 (`[gone]`): real git through the refs lane, the gather and
/// `reconcile`. Remotes are configured and never contacted; a prune is the deletion of the
/// remote-tracking ref, which is all `fetch --prune` does locally.
#[test]
fn a_gone_upstream_reaches_the_row_apart_from_its_location() {
    use agentlemancer_core::domain::Location;
    use agentlemancer_core::git_facts::{RefName, Upstream};

    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["pruned", "moved", "kept"]);
    let tip = sandbox.git_output(&repo, &["rev-parse", "HEAD"]);
    for remote in ["origin", "backup"] {
        let url = sandbox.root.join(format!("{remote}.git"));
        sandbox.git(&repo, &["remote", "add", remote, &url.to_string_lossy()]);
    }
    for (name, remotes) in [
        ("pruned", &["origin"][..]),
        ("moved", &["origin", "backup"][..]),
        ("kept", &["origin"][..]),
    ] {
        for remote in remotes {
            sandbox.git(
                &repo,
                &["update-ref", &format!("refs/remotes/{remote}/{name}"), &tip],
            );
        }
        sandbox.git(
            &repo,
            &[
                "branch",
                "--quiet",
                &format!("--set-upstream-to=origin/{name}"),
                name,
            ],
        );
    }
    for pruned in ["refs/remotes/origin/pruned", "refs/remotes/origin/moved"] {
        sandbox.git(&repo, &["update-ref", "-d", pruned]);
    }

    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let (_, derived, _) = Worker::new(&sandbox, &[]).gather(&ports, &sticky(&[&repo]), 0);
    let named = |name: &str| row(&derived, &repo, &sandbox.root.join(name)).clone();
    let upstream = |name: &str, gone: bool| {
        GitAnswer::known(
            Some(Upstream {
                name: RefName::new(format!("refs/remotes/origin/{name}")),
                gone,
            }),
            ElapsedMillis::new(0),
        )
    };
    let remotes = |location: &GitAnswer<Location>| -> Vec<String> {
        match location {
            GitAnswer::Known {
                value: Location::Pushed(pushed),
                ..
            } => pushed
                .iter()
                .map(|pushed| pushed.remote.as_str().to_owned())
                .collect(),
            other => panic!("pushed, got {other:?}"),
        }
    };

    let pruned = named("pruned");
    assert_eq!(
        pruned.location,
        GitAnswer::known(
            Location::LocalOnly {
                tracks: Some(RefName::new("refs/remotes/origin/pruned".to_owned()))
            },
            ElapsedMillis::new(0)
        ),
        "the single-remote prune is local-only"
    );
    assert_eq!(pruned.upstream, upstream("pruned", true));

    let moved = named("moved");
    assert_eq!(remotes(&moved.location), vec!["backup".to_owned()]);
    assert_eq!(
        moved.upstream,
        upstream("moved", true),
        "pushed to backup, and its configured origin upstream still says gone"
    );

    let kept = named("kept");
    assert_eq!(remotes(&kept.location), vec!["origin".to_owned()]);
    assert_eq!(kept.upstream, upstream("kept", false), "no prune: not gone");

    assert_eq!(
        row(&derived, &repo, &repo).upstream,
        GitAnswer::known(None, ElapsedMillis::new(0)),
        "main has no upstream"
    );
}

/// Arc 17 slice 2 (the last commit): the fact lane reads the sampled HEAD's subject at
/// the other facts' cadence, and a moved HEAD is read again only once the refs lane samples it.
#[test]
fn the_last_commit_follows_the_sampled_head_at_the_fact_lanes_cadence() {
    use agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS;

    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo", &["wt-a"]);
    let wt_a = sandbox.root.join("wt-a");
    let record = Record::default();
    let ports = ports(&sandbox, &record, &[]);
    let tracking = sticky(&[&repo]);
    let mut worker = Worker::new(&sandbox, &[&wt_a]);
    let summary = |derived: &Derived| match &row(derived, &repo, &wt_a).facts.last_commit {
        GitAnswer::Known { value, .. } => (value.oid.as_str().to_owned(), value.subject.clone()),
        other => panic!("a known last commit, got {other:?}"),
    };

    let (_, derived, _) = worker.gather(&ports, &tracking, 0);
    let first = sandbox.git_output(&wt_a, &["rev-parse", "HEAD"]);
    assert_eq!(summary(&derived), (first.clone(), "a".to_owned()));
    assert_eq!(
        row(&derived, &repo, &repo).facts.last_commit,
        GitAnswer::NotAsked,
        "an unplanned row is not asked"
    );

    ok(std::fs::write(wt_a.join("b.txt"), "b\n"), "file");
    sandbox.git(&wt_a, &["add", "b.txt"]);
    sandbox.git(&wt_a, &["commit", "--quiet", "-m", "b"]);
    let second = sandbox.git_output(&wt_a, &["rev-parse", "HEAD"]);

    let (_, derived, _) = worker.gather(&ports, &tracking, 1_000);
    assert_eq!(
        summary(&derived),
        (first, "a".to_owned()),
        "the refs lane still samples the first commit: the summary stays bound to it"
    );
    let (_, derived, _) = worker.gather(&ports, &tracking, REFS_FRESHNESS_MILLIS + 1_000);
    assert_eq!(
        summary(&derived),
        (second, "b".to_owned()),
        "a new HEAD sample is read at once, not after the facts' TTL"
    );
}
