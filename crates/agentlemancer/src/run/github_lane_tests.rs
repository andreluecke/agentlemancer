//! Arc 16 slice 6 (R15, R16, R23, R25, R34, R35, R36, R37, R40, R44, R45, R46):
//! the `gh` lane through the **real shell, the real gather worker and the real lane driver**.
//!
//! Every case reaches the lane the way production does: ticks are real worker gathers over a
//! `git_fixture` repository (real `git`, a cleared environment bound to the sandbox, remotes
//! configured and never contacted), delivered as [`Wake::Gathered`]; keys and wheel steps are
//! [`Wake::Key`] / [`Wake::Mouse`] through [`Shell::serve`], which ends every wake in
//! `reconcile_lanes`; the shell's ask comes only from the PR planner over the frame it draws —
//! never a hand-built `GhAsk`. The lane asks git where each branch pushes, inside its worktree,
//! and runs a **counting stand-in `gh`** written into the test's temp dir and started with
//! `ChildEnv::Exact` (R27): `PATH` naming only its own directory and `/usr/bin:/bin`, `HOME` and
//! every `XDG_*` inside the temp dir, no credential. It logs every call's argv and answers from
//! files the case wrote. Never the network, never a real `gh`, never a token.
//!
//! Time moves only when a case writes the clock file; the lane's clock waits for a message
//! rather than for real time, and [`GhRig::settle`] asks the lane to answer once it has applied
//! everything sent before and has nothing left to do at this instant — so no case sleeps.
//!
//! Inline under `run` because it drives `Shell`'s private fields and methods.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use agentlemancer_core::domain::{
    CardId, ChamberId, CryptId, HarnessKind, SessionId, SessionListing, Timestamp, TrackingState,
    TrackingStateParts,
};
use agentlemancer_core::github::{GhAsk, GhUnknown, PrAnswer};
use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
use agentlemancer_core::tick_schedule::{ElapsedMillis, GatherCause};
use agentlemancer_e2e::git_fixture::GitSandbox;
use agentlemancer_system::github::{ChildEnv as GhEnv, GhCli};
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_probe::{
    CallOutcome, ChildEnv, GitCall, GitCallKind, GitRunner, ProcessGitRunner, WorktreeProbe,
};
use agentlemancer_ui::{InfoSubject, KeyCode, KeyEvent, KeyModifiers, PaneFocus, Selection};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::archive_undo_tests::shell_over;
use super::preview_lane_tests::{draw_frame_into, set_clock};
use super::{ElapsedSource, RuntimeParts, Shell};
use crate::gather::{self, ProductionGatherer};
use crate::github_lane::{
    GhCommand, GhInput, GhLaneParts, GithubLane, ProbeResolver, PushResolver,
};
use crate::poll::Wake;
use crate::preview_lane::LaneClock;
use crate::test_doubles::StubAdapter;

pub(super) fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

/// A frame tall and wide enough for a worktree's every fact and its actions: the capped list and
/// a 39-column pane drawing the curated detail (Arc 18 slice 2 — was 120, L's narrowest).
const WIDE: (u16, u16) = (132, 40);

/// The common push URL of every fixture repository.
const COMMON: &str = "https://github.com/common/project.git";

/// The wall clock the lane reads: before every fixture's rate-limit reset.
fn wall() -> Timestamp {
    Timestamp::new(1_792_000_000_000)
}

/// The lane's clock in a test: the shell's clock file, and no real waiting — time moves only
/// when the test writes the file, and the lane learns of it from the next message.
struct HeldClock(PathBuf);

impl LaneClock for HeldClock {
    fn now(&self) -> ElapsedMillis {
        ElapsedSource::Controlled(self.0.clone()).read()
    }

    fn wait_for(&self, _deadline: ElapsedMillis) -> Option<Duration> {
        None
    }
}

// ---------------------------------------------------------------------------------------------
// The counting stand-in `gh`
// ---------------------------------------------------------------------------------------------

/// A stand-in `gh` in its own temp dir: logs every call (its arguments but the query, one line
/// per call), blocks on a FIFO when one is armed, then answers with a fixed failure when one is
/// set, else from `answers/<host>.<owner>.<name>.json` (`<host>` the `--hostname` it was given),
/// else "no PR" for every alias.
pub(super) struct StandIn {
    dir: TempDir,
}

impl StandIn {
    pub(super) fn new() -> Self {
        let dir = ok(TempDir::new(), "a temp dir");
        let root = dir.path();
        for sub in ["bin", "home", "home/.config", "gh-config", "answers"] {
            ok(std::fs::create_dir_all(root.join(sub)), sub);
        }
        let script = format!(
            "#!/bin/sh\n\
             dir='{root}'\n\
             if [ -p \"$dir/hold\" ]; then mv \"$dir/hold\" \"$dir/held\"; fi\n\
             line=''\n\
             host=''\n\
             owner=''\n\
             name=''\n\
             prev=''\n\
             for a in \"$@\"; do\n\
             \x20 if [ \"$prev\" = --hostname ]; then host=\"$a\"; fi\n\
             \x20 case \"$a\" in\n\
             \x20   query=*) ;;\n\
             \x20   owner=*) owner=\"${{a#owner=}}\"; line=\"$line $a\" ;;\n\
             \x20   name=*) name=\"${{a#name=}}\"; line=\"$line $a\" ;;\n\
             \x20   *) line=\"$line $a\" ;;\n\
             \x20 esac\n\
             \x20 prev=\"$a\"\n\
             done\n\
             printf '%s\\n' \"$line\" >> \"$dir/calls.log\"\n\
             if [ -p \"$dir/held\" ]; then exec 3<>\"$dir/held\"; : > \"$dir/holding\"; read -r _ <&3; exec 3<&-; rm -f \"$dir/held\" \"$dir/holding\"; fi\n\
             if [ -f \"$dir/exit\" ]; then cat \"$dir/stderr\" >&2; exit \"$(cat \"$dir/exit\")\"; fi\n\
             if [ -f \"$dir/answers/$host.$owner.$name.json\" ]; then cat \"$dir/answers/$host.$owner.$name.json\"; exit 0; fi\n\
             cat \"$dir/default.json\"\n",
            root = root.display()
        );
        ok(
            agentlemancer_testkit::write_executable(&root.join("bin/gh"), &script),
            "the stand-in's writer",
        );
        ok(
            std::fs::write(root.join("default.json"), answer("x/y", &[]).to_string()),
            "the default answer",
        );
        Self { dir }
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    pub(super) fn program(&self) -> PathBuf {
        self.root().join("bin/gh")
    }

    /// The exact environment the lane's `gh` child gets: nothing from this process.
    fn env(&self) -> Vec<(OsString, OsString)> {
        let root = self.root();
        let at = |sub: &str| root.join(sub).into_os_string();
        let mut path = root.join("bin").into_os_string();
        path.push(":/usr/bin:/bin");
        vec![
            (OsString::from("PATH"), path),
            (OsString::from("HOME"), at("home")),
            (OsString::from("XDG_CONFIG_HOME"), at("home/.config")),
            (OsString::from("XDG_CACHE_HOME"), at("home/.cache")),
            (OsString::from("XDG_DATA_HOME"), at("home/.local/share")),
            (OsString::from("XDG_STATE_HOME"), at("home/.local/state")),
            (OsString::from("GH_CONFIG_DIR"), at("gh-config")),
            (OsString::from("PI_CODING_AGENT_DIR"), at("home/.pi")),
        ]
    }

    /// The lane's `gh`: this stand-in, a bound no held call reaches (a held call is released by
    /// the case, and every wait on it is bounded by [`HANG_GUARD`] instead), the exact
    /// environment.
    pub(super) fn cli(&self) -> GhCli {
        GhCli::new(
            self.program(),
            Duration::from_secs(3_600),
            GhEnv::Exact(self.env()),
        )
    }

    /// What `owner/name` on github.com answers.
    pub(super) fn answers(&self, owner: &str, name: &str, body: &Value) {
        self.answers_on("github.com", owner, name, body);
    }

    /// What `owner/name` on `host` answers.
    pub(super) fn answers_on(&self, host: &str, owner: &str, name: &str, body: &Value) {
        ok(
            std::fs::write(
                self.root()
                    .join(format!("answers/{host}.{owner}.{name}.json")),
                body.to_string(),
            ),
            "an answer",
        );
    }

    /// From now on every call fails with `exit` and `stderr` (gh's own text, never shown).
    pub(super) fn fails_with(&self, exit: i32, stderr: &str) {
        ok(std::fs::write(self.root().join("stderr"), stderr), "stderr");
        ok(
            std::fs::write(self.root().join("exit"), exit.to_string()),
            "exit",
        );
    }

    /// Holds the next call on a FIFO until [`Self::release`]: the call opens the FIFO for
    /// reading (read-write, so the open never waits), then says so with a `holding` file, then
    /// blocks on the read.
    pub(super) fn hold_next(&self) {
        let status = std::process::Command::new("/usr/bin/mkfifo")
            .arg(self.root().join("hold"))
            .env_clear()
            .status();
        assert!(
            ok(status, "mkfifo").success(),
            "the stand-in's FIFO must be made"
        );
    }

    /// Waits until the held call holds its FIFO open and is blocked on it — a state, waited on,
    /// bounded only by [`HANG_GUARD`].
    pub(super) fn wait_until_held(&self) {
        let holding = self.root().join("holding");
        until(
            &format!("the held gh call to hold {}", holding.display()),
            || holding.exists(),
        );
    }

    /// Lets the held call go on ([`Self::wait_until_held`] first). The write happens on its own
    /// thread so a reader that has gone — the held call ended some other way — fails the case
    /// after [`HANG_GUARD`] instead of hanging the run.
    pub(super) fn release(&self) {
        self.wait_until_held();
        let fifo = self.root().join("held");
        let (done, written) = mpsc::channel();
        std::thread::spawn(move || {
            use std::io::Write as _;
            let wrote = std::fs::OpenOptions::new()
                .write(true)
                .open(&fifo)
                .and_then(|mut fifo| fifo.write_all(b"go\n"));
            let _ = done.send(wrote.map_err(|error| error.to_string()));
        });
        match written.recv_timeout(HANG_GUARD) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => panic!("releasing the held gh call: {error}"),
            Err(error) => panic!(
                "the held gh call has no reader after {HANG_GUARD:?} ({error:?}): it ended \
                 without being released"
            ),
        }
    }

    /// Every call so far: its arguments but the query, one line each.
    pub(super) fn calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.root().join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// The last-resort bound on every wait in these rigs (AGENTS.md: tests wait on state, never on
/// time; this only turns a defect that would hang the run into a failure naming what never
/// came).
pub(super) const HANG_GUARD: Duration = Duration::from_secs(120);

/// Yields until `done` holds; panics naming `what` after [`HANG_GUARD`].
pub(super) fn until(what: &str, mut done: impl FnMut() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(
            started.elapsed() < HANG_GUARD,
            "waited {HANG_GUARD:?} for {what}"
        );
        std::thread::yield_now();
    }
}

/// One `{"data": …}` answer for `name_with_owner`: every alias `b0`…`b7` holds the same complete
/// connection of `prs` (number, head branch), each open with a successful rollup of 2 checks on
/// `HEAD_OID`, no review rule, no review or thread, not queued and no auto-merge (Arc 17), so
/// each asked branch matches only its own head.
pub(super) fn answer(name_with_owner: &str, prs: &[(u64, &str)]) -> Value {
    let nodes: Vec<Value> = prs
        .iter()
        .map(|(number, head)| {
            json!({
                "number": number,
                "state": "OPEN",
                "isDraft": false,
                "url": format!("https://github.com/{name_with_owner}/pull/{number}"),
                "createdAt": "2026-10-01T10:00:00Z",
                "mergedAt": null,
                "headRefName": head,
                "headRepository": {"nameWithOwner": name_with_owner},
                "reviewDecision": null,
                "isInMergeQueue": false,
                "mergeable": "MERGEABLE",
                "mergeQueueEntry": null,
                "autoMergeRequest": null,
                "latestReviews": {"totalCount": 0, "nodes": []},
                "reviewThreads": {"totalCount": 0, "nodes": []},
                "commits": {"nodes": [{"commit": {"oid": HEAD_OID, "statusCheckRollup": {
                    "state": "SUCCESS",
                    "contexts": {
                        "totalCount": 2,
                        "checkRunCount": 2,
                        "checkRunCountsByState": [{"state": "SUCCESS", "count": 2}],
                        "statusContextCount": 0,
                        "statusContextCountsByState": [],
                    }
                }}}]},
            })
        })
        .collect();
    let connection = json!({"totalCount": nodes.len(), "nodes": nodes});
    let mut repository = json!({"nameWithOwner": name_with_owner, "isFork": false, "parent": null});
    for index in 0..8 {
        repository[format!("b{index}")] = connection.clone();
    }
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4900, "limit": 5000, "resetAt": "2026-10-16T09:00:00Z"},
        "repository": repository,
    }})
}

/// The commit every stand-in pull request's checks ran on.
const HEAD_OID: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

// ---------------------------------------------------------------------------------------------
// The controlled git runners
// ---------------------------------------------------------------------------------------------

/// How the resolver's git calls are answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum GitMode {
    /// Real git.
    Real,
    /// Call 1 exits 128.
    FailExit,
    /// Call 1 times out.
    TimedOut,
    /// git cannot be started.
    Unavailable,
}

/// A held call's two ends: told when the call starts, waited on until the case releases it.
type Hold = (Sender<()>, Receiver<()>);

/// The resolver's controlled runner: real git unless told otherwise, every call kind counted,
/// and the next push-destination call held on request until the case releases it.
#[derive(Clone)]
pub(super) struct LaneGit {
    inner: ProcessGitRunner,
    mode: Arc<Mutex<GitMode>>,
    calls: Arc<Mutex<Vec<GitCallKind>>>,
    hold: Arc<Mutex<Option<Hold>>>,
}

impl LaneGit {
    fn new() -> Self {
        Self {
            inner: ProcessGitRunner::on_path(),
            mode: Arc::new(Mutex::new(GitMode::Real)),
            calls: Arc::new(Mutex::new(Vec::new())),
            hold: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn set(&self, mode: GitMode) {
        *self.mode.lock().unwrap_or_else(PoisonError::into_inner) = mode;
    }

    /// How many git calls the resolver made.
    pub(super) fn count(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Holds the next push-destination call: answers a receiver that hears when it has
    /// started, and a sender that releases it.
    pub(super) fn hold_next(&self) -> (Receiver<()>, Sender<()>) {
        let (entered, on_entry) = mpsc::channel();
        let (release, released) = mpsc::channel();
        *self.hold.lock().unwrap_or_else(PoisonError::into_inner) = Some((entered, released));
        (on_entry, release)
    }
}

impl GitRunner for LaneGit {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        self.calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call.kind());
        if call.kind() == GitCallKind::PushDestination {
            let held = self
                .hold
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some((entered, released)) = held {
                let _ = entered.send(());
                let _ = released.recv();
            }
            match *self.mode.lock().unwrap_or_else(PoisonError::into_inner) {
                GitMode::Real => {}
                GitMode::FailExit => {
                    return CallOutcome::Exited {
                        code: Some(128),
                        stdout: Vec::new(),
                        stderr: b"fatal: git-stderr-canary".to_vec(),
                    };
                }
                GitMode::TimedOut => return CallOutcome::TimedOut,
                GitMode::Unavailable => {
                    return CallOutcome::Unavailable {
                        reason: "git-unavailable-canary".to_owned(),
                    };
                }
            }
        }
        self.inner.run(call, timeout)
    }
}

/// The gatherer's runner: real git, except that `git worktree list` in `failing` exits 128.
struct GatherGit {
    inner: ProcessGitRunner,
    failing: Option<PathBuf>,
}

impl GitRunner for GatherGit {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        let in_failing = self.failing.as_ref().is_some_and(|failing| {
            call.argv()
                .get(1)
                .is_some_and(|dir| Path::new(dir) == failing.as_path())
        });
        if call.kind() == GitCallKind::WorktreeList && in_failing {
            return CallOutcome::Exited {
                code: Some(128),
                stdout: Vec::new(),
                stderr: b"fatal: listing refused by the fixture".to_vec(),
            };
        }
        self.inner.run(call, timeout)
    }
}

// ---------------------------------------------------------------------------------------------
// The estate
// ---------------------------------------------------------------------------------------------

/// A sandboxed repository `repo` (one commit on `main`, `origin` = [`COMMON`], `main` tracking
/// `origin/main`, the remote-tracking ref made with `update-ref`), plus whatever a case adds.
pub(super) struct Estate {
    pub(super) sandbox: GitSandbox,
    pub(super) repo: PathBuf,
}

impl Estate {
    pub(super) fn new(root: &Path) -> Self {
        let sandbox = ok(GitSandbox::new(&root.join("git")), "the git sandbox");
        let repo = sandbox.root().join("repo");
        ok(std::fs::create_dir_all(&repo), "the repository folder");
        let estate = Self { sandbox, repo };
        estate.git(&estate.repo, &["init", "--quiet", "--initial-branch=main"]);
        ok(
            estate
                .sandbox
                .commit_file(&estate.repo, "README", "estate\n", "first"),
            "the first commit",
        );
        estate.git(&estate.repo, &["remote", "add", "origin", COMMON]);
        estate.track(&estate.repo, "main", "origin", "main");
        estate
    }

    pub(super) fn git(&self, cwd: &Path, args: &[&str]) -> String {
        ok(
            self.sandbox.git(cwd, args),
            &format!("git {}", args.join(" ")),
        )
    }

    /// `branch` tracks `remote/upstream`, whose remote-tracking ref is made at `branch`'s tip.
    pub(super) fn track(&self, cwd: &Path, branch: &str, remote: &str, upstream: &str) {
        self.git(
            cwd,
            &[
                "update-ref",
                &format!("refs/remotes/{remote}/{upstream}"),
                &format!("refs/heads/{branch}"),
            ],
        );
        self.git(cwd, &["config", &format!("branch.{branch}.remote"), remote]);
        self.git(
            cwd,
            &[
                "config",
                &format!("branch.{branch}.merge"),
                &format!("refs/heads/{upstream}"),
            ],
        );
    }

    /// A linked worktree `name` on a new branch `branch`, tracking `origin/branch`.
    pub(super) fn worktree(&self, name: &str, branch: &str) -> PathBuf {
        let path = self.sandbox.root().join(name);
        let at = path.to_string_lossy().into_owned();
        self.git(
            &self.repo,
            &["worktree", "add", "--quiet", "-b", branch, &at],
        );
        self.track(&self.repo, branch, "origin", branch);
        path
    }

    /// A commit in `worktree`: only its `HEAD` moves.
    pub(super) fn commit(&self, worktree: &Path, file: &str) {
        ok(
            self.sandbox.commit_file(worktree, file, file, file),
            "a commit",
        );
    }

    /// A commit object on top of `main` that no branch or `HEAD` holds.
    pub(super) fn dangling_commit(&self) -> String {
        self.git(
            &self.repo,
            &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "moved"],
        )
    }
}

// ---------------------------------------------------------------------------------------------
// The rig
// ---------------------------------------------------------------------------------------------

/// What a rig is built with beyond the estate.
#[derive(Default)]
pub(super) struct Setup {
    /// Writes `[github] pull_requests = false` into the rig's `config.toml`; the shell's own
    /// startup ([`Shell::start_runtime_with`]) decides from the parsed file.
    pub(super) off: bool,
    /// Projects added beside the estate's repository.
    pub(super) projects: Vec<PathBuf>,
    /// Raised Sessions: (session id, folder).
    pub(super) agents: Vec<(&'static str, PathBuf)>,
    /// A repository whose `git worktree list` fails.
    pub(super) failing_listing: Option<PathBuf>,
    /// Writes `[github] hosts = [...]` into the rig's `config.toml`: the GitHub Enterprise hosts
    /// the lane asks besides github.com.
    pub(super) hosts: Vec<&'static str>,
}

/// A real shell with a running gather worker over the estate and a running `gh` lane over the
/// stand-in, on a controlled clock, with the wake channel in the test's hand.
pub(super) struct GhRig {
    _store: TempDir,
    clock: PathBuf,
    now: u64,
    pub(super) shell: Shell,
    pub(super) gh: StandIn,
    pub(super) git: LaneGit,
    pub(super) wakes: Receiver<Wake>,
    pub(super) size: Cell<(u16, u16)>,
    /// The area the terminal actually hands the draw, when it differs from [`Self::size`] (what
    /// `serve` measured): a resize between the wake's measurement and the draw.
    pub(super) drawn: Cell<Option<(u16, u16)>>,
    /// Every draw fails, as a terminal that refuses a frame does (lanes-r1 F-2).
    pub(super) draw_fails: Cell<bool>,
}

impl GhRig {
    /// The shell over `estate` with the production lane driver.
    pub(super) fn new(estate: &Estate, setup: Setup) -> Self {
        Self::with_lane(estate, setup, None)
    }

    /// The shell over `estate`, with `driver` in place of the production driver when given (a
    /// test's own body for a lane that ends by a panic, R34).
    pub(super) fn with_lane(
        estate: &Estate,
        setup: Setup,
        driver: Option<Box<dyn FnOnce(Receiver<GhInput>) + Send>>,
    ) -> Self {
        let ports = gather_ports(estate, &setup);
        let Setup {
            off,
            projects: added,
            agents,
            failing_listing: _,
            hosts,
        } = setup;
        let store = ok(TempDir::new(), "a temp dir");
        let clock = store.path().join("elapsed");
        set_clock(&clock, 0);
        let ids: Vec<CardId> = agents.iter().map(|(id, _)| card(id)).collect();
        let raised: Vec<&CardId> = ids.iter().collect();
        let mut shell = shell_over(&store, &raised);
        let mut projects = BTreeSet::from([CryptId::new(estate.repo.clone())]);
        projects.extend(added.into_iter().map(CryptId::new));
        shell.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: ids.iter().cloned().collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: std::collections::BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: std::collections::BTreeMap::new(),
            lineage_expanded: BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: projects,
            crypts_hidden: BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        // The configuration as production reads it: a `config.toml` file, parsed by
        // `config::load` (slice 6 r1 F-5) — the rig never decides the lane itself.
        let config_path = store.path().join("config.toml");
        let config_text = if off {
            "[github]\npull_requests = false\n".to_owned()
        } else if hosts.is_empty() {
            "# every key at its default\n".to_owned()
        } else {
            let quoted: Vec<String> = hosts.iter().map(|host| format!("{host:?}")).collect();
            format!("[github]\nhosts = [{}]\n", quoted.join(", "))
        };
        ok(std::fs::write(&config_path, config_text), "config.toml");
        shell.config = ok(crate::config::load(&config_path), "config.toml parses").config;
        let lane_hosts = shell.config.github.known_hosts();

        let (gatherer, repo_cache_invalidator) = ProductionGatherer::new(ports);
        let (wake, wakes) = mpsc::channel();
        let gh = StandIn::new();
        let git = LaneGit::new();
        let lane_gh = gh.cli();
        let lane_git = git.clone();
        let lane_env = probe_env(estate);
        let lane_clock = clock.clone();
        let github: Box<dyn FnOnce(mpsc::Sender<Wake>) -> GithubLane> = match driver {
            Some(driver) => Box::new(move |_wake| GithubLane::spawn_with(driver)),
            None => Box::new(move |wake| {
                GithubLane::spawn(GhLaneParts {
                    resolver: Box::new(ProbeResolver {
                        probe: WorktreeProbe::new(lane_git, lane_env),
                        hosts: lane_hosts,
                    }),
                    gh: lane_gh,
                    clock: Box::new(HeldClock(lane_clock)),
                    wall,
                    wake,
                })
            }),
        };
        shell.start_runtime_with(
            wake,
            RuntimeParts {
                gatherer: Box::new(gatherer),
                repo_cache_invalidator,
                elapsed: ElapsedSource::Controlled(clock.clone()),
                preview: None,
                github,
                ledger: None,
                trace: None,
                observer: None,
            },
        );
        let mut rig = Self {
            _store: store,
            clock,
            now: 0,
            shell,
            gh,
            git,
            wakes,
            size: Cell::new(WIDE),
            // The startup tick is drawn into one row — the footer's, no worktree row — so it asks
            // nothing (Arc 17 R9 asks every visible row): the lane's first call waits for the
            // case's own answers and its own first step, never racing them.
            drawn: Cell::new(Some((WIDE.0, 1))),
            draw_fails: Cell::new(false),
        };
        rig.until_ticked();
        rig.drawn.set(None);
        rig
    }

    /// Serves wakes until a new tick is installed (the startup gather, or one a case asked for).
    fn until_ticked(&mut self) {
        let before = self.shell.derived.tick;
        while self.shell.derived.tick == before {
            let wake = self
                .wakes
                .recv_timeout(HANG_GUARD)
                .unwrap_or_else(|error| panic!("the worker delivers its gather: {error:?}"));
            self.serve(wake);
        }
    }

    /// Moves the controlled clock to `millis`.
    pub(super) fn at(&mut self, millis: u64) {
        self.now = millis;
        set_clock(&self.clock, millis);
    }

    /// The controlled clock's reading.
    pub(super) const fn now(&self) -> u64 {
        self.now
    }

    /// Hands one wake to the shell exactly as the run loop does.
    pub(super) fn serve(&mut self, wake: Wake) {
        let size = self.size.get();
        let _ = self.shell.serve(wake, &self.wakes, &|| Some(size));
        // Then the run loop's draw, into the terminal's actual area: the lanes are told of the
        // layout drawn (design R22, R40) — or a draw that fails, when `draw_fails` is set.
        let (width, height) = self.drawn.get().unwrap_or(size);
        let _ = draw_frame_into(&mut self.shell, (width, height), self.draw_fails.get());
    }

    /// A wake that changes nothing — the shell still reconciles on it.
    pub(super) fn nudge(&mut self) {
        self.serve(Wake::Focus(PaneFocus::Focused));
    }

    /// One real gather, requested now and served when the worker delivers it, plus whatever
    /// arrived beside it; returns once a new tick is installed.
    pub(super) fn tick(&mut self) {
        self.shell.request_async_pass(GatherCause::Tick, 1);
        self.until_ticked();
    }

    /// A tick after git changed something: the refs lane's freshness passed first, so the
    /// listing is read afresh.
    pub(super) fn relist(&mut self) {
        let later = self.now + agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS + 1;
        self.at(later);
        self.tick();
        self.settle();
    }

    /// The lane's command sender, as the shell holds it.
    pub(super) fn sender(&self) -> Option<Sender<GhInput>> {
        self.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.github.as_ref())
            .map(GithubLane::sender)
    }

    /// Wakes the lane so it reads the moved clock, without waiting for it — for a step the
    /// test is about to hold.
    pub(super) fn poke(&self) {
        if let Some(sender) = self.sender() {
            let (answer, _unheard) = mpsc::channel();
            let _ = sender.send(GhInput {
                command: None,
                settle: Some(answer),
            });
        }
    }

    /// Waits until the lane has applied everything sent to it and done every step due at this
    /// instant, then serves every wake that produced — again, until nothing more arrives. A lane
    /// that has ended answers at once.
    pub(super) fn settle(&mut self) {
        loop {
            if let Some(sender) = self.sender() {
                let (answer, answered) = mpsc::channel();
                let asked = sender.send(GhInput {
                    command: None,
                    settle: Some(answer),
                });
                if asked.is_ok()
                    && let Err(mpsc::RecvTimeoutError::Timeout) = answered.recv_timeout(HANG_GUARD)
                {
                    panic!("the gh lane did not settle within {HANG_GUARD:?}");
                }
            }
            let mut served = false;
            while let Ok(wake) = self.wakes.try_recv() {
                self.serve(wake);
                served = true;
            }
            if !served {
                return;
            }
        }
    }

    /// `steps` lane steps: the clock moves one step gap at a time and the lane catches up.
    pub(super) fn run(&mut self, steps: usize) {
        for _ in 0..steps {
            let next = self.now + agentlemancer_core::github::GH_CALL_GAP_MILLIS;
            self.at(next);
            self.settle();
        }
    }

    /// Selects `selection` (a fixture step, not the input under test) and lets the shell
    /// reconcile on a neutral wake.
    pub(super) fn select(&mut self, selection: Selection) {
        self.shell.ui.select(selection);
        self.nudge();
    }

    /// Selects the worktree at `path`.
    pub(super) fn select_worktree(&mut self, path: &Path) {
        self.select(Selection::Chamber(ChamberId::new(path.to_path_buf())));
    }

    /// Presses `key`.
    pub(super) fn key(&mut self, key: KeyEvent) {
        self.serve(Wake::Key(key));
    }

    /// Every fact line of the worktree at `path`, as the detail pane and the `i` overlay draw
    /// them.
    pub(super) fn facts(&self, path: &Path) -> Vec<String> {
        agentlemancer_ui::render::detail_lines(
            &self.shell.ui_view(),
            &self.shell.ui,
            &InfoSubject::Chamber(ChamberId::new(path.to_path_buf())),
        )
        .iter()
        .map(|line| line.text().to_owned())
        .collect()
    }

    /// The `PR` line of the worktree at `path`.
    pub(super) fn pr_line(&self, path: &Path) -> String {
        let facts = self.facts(path);
        facts
            .iter()
            .find(|line| line.starts_with("PR"))
            .cloned()
            .unwrap_or_else(|| panic!("{} draws a PR line: {facts:#?}", path.display()))
    }

    /// The fact lines the detail pane draws for the current state at the rig's size — the frame
    /// the shell lays out from the current state and tells the lanes of (design R22).
    pub(super) fn drawn_facts(&self) -> Vec<String> {
        let (width, height) = self.size.get();
        agentlemancer_ui::render::frame_at(&self.shell.ui_view(), &self.shell.ui, width, height)
            .detail
            .map(|detail| {
                detail
                    .fact_lines
                    .iter()
                    .map(|line| line.text().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The ask last sent to the lane.
    pub(super) fn sent(&self) -> Option<GhAsk> {
        self.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.github_sent.clone())
    }

    /// The branch names the last sent ask names.
    pub(super) fn asked_branches(&self) -> Vec<String> {
        self.sent()
            .map(|ask| {
                ask.repos
                    .iter()
                    .flat_map(|repo| repo.branches.iter())
                    .map(|branch| branch.branch.as_str().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// How many standing notices say the GitHub lane stopped.
    pub(super) fn stopped_notices(&self) -> usize {
        self.shell
            .standing
            .iter()
            .filter(|notice| notice.summary == "GitHub lane stopped")
            .count()
    }

    /// The shell's answer for `(chamber, branch)` of the estate's repository, if any.
    pub(super) fn answer(&self, estate: &Estate, chamber: &Path, branch: &str) -> Option<PrAnswer> {
        let key = agentlemancer_core::github::AnswerKey {
            crypt: CryptId::new(estate.repo.clone()),
            chamber: ChamberId::new(chamber.to_path_buf()),
            branch: agentlemancer_core::git_facts::BranchName::new(branch.to_owned()),
        };
        self.shell.runtime.as_ref().and_then(|runtime| {
            runtime
                .cockpit
                .facts
                .github()
                .answers
                .get(&key)
                .map(|(answer, _)| answer.clone())
        })
    }
}

/// A guarded git probe's environment inside `estate`'s sandbox: the sandbox's own variables plus
/// its config guards.
fn probe_env(estate: &Estate) -> ChildEnv {
    ChildEnv::from_parent(estate.sandbox.parent_env())
        .with_fixture_vars(estate.sandbox.config_guards())
}

/// The gather worker's ports over `estate`: real git in its sandbox (with `setup`'s failing
/// listing), a fake mux and process table, `setup`'s Sessions from a stub adapter.
fn gather_ports(estate: &Estate, setup: &Setup) -> gather::Ports {
    let sandbox = &estate.sandbox;
    let sessions: Vec<SessionListing> = setup
        .agents
        .iter()
        .map(|(id, folder)| SessionListing {
            id: card(id),
            title: format!("agent {id}"),
            title_is_derived: false,
            folder: folder.clone(),
            last_active: None,
        })
        .collect();
    gather::Ports {
        mux: Box::new(FakeMux::new()),
        processes: Box::new(FakeProcessTable::new()),
        adapters: vec![Box::new(
            StubAdapter::new(HarnessKind::ClaudeCode).with_sessions(sessions),
        )],
        repos: RepoProbe::with_env(
            sandbox
                .parent_env()
                .into_iter()
                .chain(sandbox.config_guards())
                .collect(),
        ),
        fd_probe: Box::new(agentlemancer_system::open_files::ProcFd::new(
            "/nonexistent",
        )),
        omp_agent_dir: None,
        worktrees: WorktreeProbe::new(
            Box::new(GatherGit {
                inner: ProcessGitRunner::on_path(),
                failing: setup.failing_listing.clone(),
            }),
            probe_env(estate),
        ),
        worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
    }
}

/// The Card id of a fixture Session.
pub(super) fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

pub(super) fn plain(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE)
}

/// The calls among `calls` naming `owner`/`name`.
pub(super) fn calls_to(calls: &[String], owner: &str, name: &str) -> Vec<String> {
    calls
        .iter()
        .filter(|call| {
            call.contains(&format!(" owner={owner} ")) && call.contains(&format!(" name={name} "))
        })
        .cloned()
        .collect()
}

/// An estate with one linked worktree `w` on branch `a`, tracking `origin/a`; the stand-in has
/// PR #7 open for `a` on `common/project`.
pub(super) fn one_worktree(root: &Path) -> (Estate, PathBuf) {
    let estate = Estate::new(root);
    let w = estate.worktree("w", "a");
    (estate, w)
}

/// A rig over `one_worktree`, `w` selected, the first tick in, its PR answered: PR #7 Known.
pub(super) fn answered_rig(estate: &Estate, w: &Path) -> GhRig {
    let mut rig = GhRig::new(estate, Setup::default());
    rig.gh
        .answers("common", "project", &answer("common/project", &[(7, "a")]));
    rig.select_worktree(w);
    rig.tick();
    rig.settle();
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "one call: {:?}", rig.gh.calls());
    assert!(
        rig.pr_line(w).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(w)
    );
    rig
}

// ---------------------------------------------------------------------------------------------
// (a) The key off: no process — decided by the shell's own startup from a parsed config.toml
// (slice 6 r1 F-5); `gentle doctor` with the key off is `tests/doctor_github.rs`.
// ---------------------------------------------------------------------------------------------

/// The rig over `w`'s estate for `setup`, `w`'s `PR:` line drawn, then its `i` overlay open, with
/// three lane steps after each — every chance an enabled lane has to call.
fn drawn_then_overlaid(estate: &Estate, w: &Path, setup: Setup) -> (GhRig, String) {
    let mut rig = GhRig::new(estate, setup);
    rig.select_worktree(w);
    rig.tick();
    rig.run(3);
    rig.key(plain('i'));
    rig.run(3);
    let (width, height) = rig.size.get();
    let screen = agentlemancer_ui::frame_lines(&rig.shell.ui_view(), &rig.shell.ui, width, height)
        .join("\n");
    (rig, screen)
}

#[test]
fn off_starts_no_gh_process_and_every_asked_branch_reads_off() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let off = "PR: off (config.toml [github] pull_requests = false)";
    let (rig, screen) = drawn_then_overlaid(
        &estate,
        &w,
        Setup {
            off: true,
            ..Setup::default()
        },
    );
    assert!(
        rig.shell
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.cockpit.github.is_none()),
        "startup started no gh lane"
    );
    assert_eq!(rig.pr_line(&w), off);
    assert_eq!(rig.pr_line(&estate.repo), off);
    assert!(screen.contains(off), "{screen}");
    assert!(screen.contains("GitHub: off"), "{screen}");
    assert_eq!(rig.sent(), None, "no lane, nothing sent");
    assert_eq!(rig.gh.calls(), Vec::<String>::new(), "no gh process, ever");
    assert_eq!(rig.git.count(), 0, "no push resolution either");

    // The control: the same estate, steps and screen with the key at its default — the stand-in
    // and the drawn line really do produce a call.
    let (rig, _) = drawn_then_overlaid(&estate, &w, Setup::default());
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    assert_ne!(rig.pr_line(&w), off);
}

// ---------------------------------------------------------------------------------------------
// (b) The shell-to-lane path, one variable at a time (step0 F-4, step0-r2 F-7, R23, R36)
// ---------------------------------------------------------------------------------------------

#[test]
fn only_the_local_head_moving_asks_again_before_the_ttl() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let first = rig.sent();
    // A commit in `w`: `HEAD` moves; `refs/remotes/origin/a` does not.
    estate.commit(&w, "local");
    rig.relist();
    let second = rig.sent();
    assert_ne!(first, second, "a second Ask: the fingerprint changed");
    assert_eq!(
        rig.asked_branches(),
        vec!["a", "main"],
        "the drawn branch set is unchanged"
    );
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 2, "a second call before the TTL: {calls:?}");
    assert!(
        calls[1].ends_with(" b0=a"),
        "only a is asked again: {calls:?}"
    );
    assert!(rig.now() < agentlemancer_core::github::GH_TTL_MILLIS);
}

#[test]
fn only_the_remote_tracking_tip_moving_asks_again_before_the_ttl() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let first = rig.sent();
    // `origin/a` moves to a commit no branch holds; no `HEAD` moves.
    let moved = estate.dangling_commit();
    estate.git(
        &estate.repo,
        &["update-ref", "refs/remotes/origin/a", &moved],
    );
    rig.relist();
    assert_ne!(first, rig.sent(), "a second Ask: the fingerprint changed");
    assert_eq!(rig.asked_branches(), vec!["a", "main"]);
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(
        calls[1].ends_with(" b0=a"),
        "only a is asked again: {calls:?}"
    );
    assert!(rig.now() < agentlemancer_core::github::GH_TTL_MILLIS);
}

#[test]
fn identical_tips_ask_once_and_call_once() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let first = rig.sent();
    rig.relist();
    rig.relist();
    rig.run(3);
    assert_eq!(first, rig.sent(), "the same ask is never sent again");
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
}

// ---------------------------------------------------------------------------------------------
// (c) What is drawn is asked, and nothing else (R15; Arc 17 R9, ADR-0035 amending ADR-0034)
// ---------------------------------------------------------------------------------------------

/// The branch names `ask` names, sorted.
fn sorted_branches(ask: &[String]) -> Vec<String> {
    let mut branches = ask.to_vec();
    branches.sort();
    branches
}

/// R9 (rewritten from "an agent or project selection and a clipped `PR:` line make no call",
/// which ADR-0035 reverses): with an agent or the project selected — no `PR:` line anywhere —
/// the visible worktree rows are asked in every band, the 40-column sidebar included; one call
/// answers them, and changing band or selection asks nothing again before the TTL.
#[test]
fn an_agent_or_project_selection_asks_the_visible_worktree_rows_in_every_band() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = GhRig::new(
        &estate,
        Setup {
            agents: vec![("s1", w.clone())],
            ..Setup::default()
        },
    );
    rig.gh
        .answers("common", "project", &answer("common/project", &[(7, "a")]));
    rig.tick();
    for size in [(40, 30), (92, 30), WIDE] {
        rig.size.set(size);
        for selection in [
            Selection::Card(card("s1")),
            Selection::Crypt(CryptId::new(estate.repo.clone())),
        ] {
            rig.select(selection.clone());
            rig.run(1);
            assert_eq!(
                sorted_branches(&rig.asked_branches()),
                ["a", "main"],
                "{selection:?} at {size:?}"
            );
        }
    }
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    assert!(
        rig.pr_line(&w).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&w)
    );
}

/// R9: an overlay that covers the list draws no worktree row and no `PR:` line, so it asks
/// nothing: no git or `gh` process starts when the answers come due. The control: closed, the
/// rows are drawn and asked again.
#[test]
fn an_overlay_over_the_list_asks_nothing_and_closing_it_asks_again() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    rig.key(plain('?'));
    assert_eq!(
        rig.sent(),
        Some(GhAsk::default()),
        "the help overlay covers the list"
    );
    let git_before = rig.git.count();
    rig.at(rig.now() + 61_000);
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    assert_eq!(rig.git.count(), git_before, "no git process either");

    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    rig.run(3);
    assert_eq!(sorted_branches(&rig.asked_branches()), ["a", "main"]);
    assert_eq!(rig.gh.calls().len(), 2, "{:?}", rig.gh.calls());
}

/// Slice2-r3 F-1 / slice4-r2 F-1, the `gh` twin (R9's rows now, not only the `PR:` line): the
/// measured 132×40 layout draws `w`'s and the main checkout's rows, but the terminal hands the
/// draw a frame too short for any worktree row. Nothing drawn asks: the ask empties and no git
/// or `gh` process starts when the answers come due. Drawn at the measured size, it asks.
#[test]
fn a_row_only_the_undrawn_layout_would_show_is_never_asked() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    // One row: the footer's, so no list row at all (two rows draw the selected `w`'s row).
    let short = (WIDE.0, 1);
    let chamber_rows = |rig: &GhRig, (width, height): (u16, u16)| {
        agentlemancer_ui::render::frame_at(&rig.shell.ui_view(), &rig.shell.ui, width, height)
            .list_rows
            .iter()
            .filter(|row| matches!(row, agentlemancer_ui::Row::ChamberRow { .. }))
            .count()
    };
    assert_eq!(
        chamber_rows(&rig, short),
        0,
        "the fixture draws no worktree row"
    );
    assert_eq!(
        chamber_rows(&rig, WIDE),
        2,
        "the measured layout would draw both"
    );
    rig.drawn.set(Some(short));
    rig.nudge();
    assert_eq!(rig.sent(), Some(GhAsk::default()), "{:?}", rig.sent());
    let git_before = rig.git.count();
    rig.at(rig.now() + 61_000);
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    assert_eq!(rig.git.count(), git_before, "not even git is asked");

    // The control: drawn at the measured size, the rows are drawn and asked about.
    rig.drawn.set(None);
    rig.nudge();
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 2, "{:?}", rig.gh.calls());
}

/// Lanes-r1 F-1/F-2, the `gh` twin: a draw the terminal refuses draws no `PR:` line, so the ask
/// the previous drawn frame sent is withdrawn — the next ask is the empty one — and no git or
/// `gh` process starts when the answer comes due. The control: the next draw that succeeds asks
/// again and the due answer is called for.
#[test]
fn a_failed_draw_withdraws_the_pr_ask_and_the_next_drawn_frame_asks_again() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    assert!(rig.sent().is_some_and(|ask| !ask.repos.is_empty()));

    rig.draw_fails.set(true);
    rig.nudge();
    assert_eq!(
        rig.sent(),
        Some(GhAsk::default()),
        "the failed draw sent the empty ask"
    );
    let git_before = rig.git.count();
    rig.at(rig.now() + 61_000);
    rig.run(3);
    assert_eq!(rig.gh.calls().len(), 1, "{:?}", rig.gh.calls());
    assert_eq!(rig.git.count(), git_before, "no git process either");

    rig.draw_fails.set(false);
    rig.nudge();
    rig.run(3);
    assert!(rig.sent().is_some_and(|ask| !ask.repos.is_empty()));
    assert_eq!(rig.gh.calls().len(), 2, "{:?}", rig.gh.calls());
}

// ---------------------------------------------------------------------------------------------
// (d) Push-destination failures (step0-r2 F-2, R16, R34, R44)
// ---------------------------------------------------------------------------------------------

#[test]
fn a_failed_push_resolution_reads_unknown_with_no_call_and_a_later_success_calls_again() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let unresolved = "PR: Unknown — git could not name the push destination";
    let mut refresh_at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    for mode in [GitMode::FailExit, GitMode::TimedOut, GitMode::Unavailable] {
        rig.git.set(mode);
        rig.at(refresh_at);
        rig.settle();
        assert_eq!(rig.pr_line(&w), unresolved, "{mode:?}");
        assert_eq!(rig.gh.calls().len(), 1, "{mode:?}: no gh call");
        let text = rig.facts(&w).join("\n");
        assert!(!text.contains("canary"), "git's text never shows: {text}");
        refresh_at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    }
    // git answers again; a tip change refreshes at once: the resolution, then the call (only gh
    // calls wait a gap, and the last one was long ago).
    rig.git.set(GitMode::Real);
    estate.commit(&w, "after");
    rig.relist();
    assert_eq!(rig.gh.calls().len(), 2, "{:?}", rig.gh.calls());
    assert!(
        rig.pr_line(&w).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&w)
    );
}

// ---------------------------------------------------------------------------------------------
// (e) The production driver (R35)
// ---------------------------------------------------------------------------------------------

/// A resolver that answers every branch `x` with the GitHub repository `x/x`.
struct OwnRepo;

impl PushResolver for OwnRepo {
    fn resolve_push(
        &self,
        _worktree: &Path,
        branch: &agentlemancer_core::git_facts::BranchName,
    ) -> Result<agentlemancer_core::github::ResolvedPush, GhUnknown> {
        Ok(agentlemancer_core::github::ResolvedPush {
            remote: agentlemancer_core::git_facts::RemoteName::new("origin".to_owned()),
            pushed_branch: branch.clone(),
            repo: agentlemancer_core::github::GithubRepo {
                host: agentlemancer_core::github::GithubHost::github_com(),
                owner: branch.as_str().to_owned(),
                name: branch.as_str().to_owned(),
            },
        })
    }
}

/// An ask for branch `name` of worktree `/w/name`.
fn ask_for(name: &str) -> GhAsk {
    use agentlemancer_core::github::{BranchAsk, BranchEpoch, Observed, RepoAsk, TipFingerprint};
    GhAsk {
        repos: vec![RepoAsk {
            crypt: CryptId::new(PathBuf::from("/w")),
            branches: vec![BranchAsk {
                chamber: ChamberId::new(PathBuf::from(format!("/w/{name}"))),
                branch: agentlemancer_core::git_facts::BranchName::new(name.to_owned()),
                tips: TipFingerprint {
                    local: Observed::Unobserved,
                    remote_tracking: Observed::Unobserved,
                },
                epoch: BranchEpoch::new(1),
            }],
        }],
    }
}

#[test]
fn the_driver_applies_the_latest_queued_ask_and_a_queued_shutdown_before_any_further_call() {
    let dir = ok(TempDir::new(), "a temp dir");
    let clock = dir.path().join("elapsed");
    set_clock(&clock, 0);
    let gh = StandIn::new();
    let (wake, woken) = mpsc::channel();
    let lane = GithubLane::spawn(GhLaneParts {
        resolver: Box::new(OwnRepo),
        gh: gh.cli(),
        clock: Box::new(HeldClock(clock.clone())),
        wall,
        wake,
    });
    let send = |command: GhCommand| {
        assert!(
            lane.sender().send(GhInput::command(command)).is_ok(),
            "the lane is listening"
        );
    };
    let settle = || {
        let (answer, answered) = mpsc::channel();
        if lane
            .sender()
            .send(GhInput {
                command: None,
                settle: Some(answer),
            })
            .is_ok()
            && let Err(mpsc::RecvTimeoutError::Timeout) = answered.recv_timeout(HANG_GUARD)
        {
            panic!("the gh lane did not settle within {HANG_GUARD:?}");
        }
    };

    // The first call, for `x`: resolved and called at once (no call before it), and held.
    gh.hold_next();
    send(GhCommand::Ask(ask_for("x")));
    gh.wait_until_held();
    send(GhCommand::Ask(ask_for("a")));
    send(GhCommand::Ask(ask_for("b")));
    send(GhCommand::Ask(ask_for("c")));
    gh.release();
    // Released, the driver drains a, b and c and keeps c: resolved at once, its call a gap
    // after x's.
    settle();
    assert_eq!(gh.calls().len(), 1, "{:?}", gh.calls());
    set_clock(&clock, 1_000);
    settle();
    let calls = gh.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls_to(&calls[1..], "c", "c").len(), 1, "{calls:?}");
    assert!(
        calls_to(&calls, "a", "a").is_empty() && calls_to(&calls, "b", "b").is_empty(),
        "the older queued asks are never called: {calls:?}"
    );
    while woken.try_recv().is_ok() {}

    // A call held again, with an ask and `Shutdown` queued behind it.
    gh.hold_next();
    set_clock(&clock, 2_000);
    send(GhCommand::Ask(ask_for("d")));
    gh.wait_until_held();
    send(GhCommand::Ask(ask_for("e")));
    send(GhCommand::Shutdown);
    gh.release();
    until("the gh lane to end", || lane.is_finished());
    let calls = gh.calls();
    assert_eq!(calls.len(), 3, "no call after Shutdown: {calls:?}");
    assert!(calls_to(&calls, "e", "e").is_empty(), "{calls:?}");
}

// ---------------------------------------------------------------------------------------------
// (f) A gone lane (R34): the send fails
// ---------------------------------------------------------------------------------------------

#[test]
fn a_lane_that_dropped_its_receiver_reads_stopped_with_one_notice() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    // A driver that stops listening at once but whose thread lives on until the test ends.
    let (keep, kept) = mpsc::channel::<()>();
    let driver: Box<dyn FnOnce(Receiver<GhInput>) + Send> = Box::new(move |inputs| {
        drop(inputs);
        let _ = kept.recv();
    });
    let mut rig = GhRig::with_lane(&estate, Setup::default(), Some(driver));
    rig.select_worktree(&w);
    rig.tick();
    assert!(
        rig.shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.github.as_ref())
            .is_some_and(|lane| !lane.is_finished()),
        "the thread is alive: only the send fails"
    );
    assert_eq!(rig.pr_line(&w), "PR: Unknown — the GitHub lane stopped");
    assert_eq!(rig.stopped_notices(), 1);
    rig.relist();
    estate.commit(&w, "more");
    rig.relist();
    assert_eq!(rig.pr_line(&w), "PR: Unknown — the GitHub lane stopped");
    assert_eq!(rig.stopped_notices(), 1, "said once");
    assert_eq!(rig.gh.calls(), Vec::<String>::new());
    drop(keep);
}

// ---------------------------------------------------------------------------------------------
// step0-r3 audit: applicability at the production planner (R25, R37)
// ---------------------------------------------------------------------------------------------

#[test]
fn rows_that_cannot_be_asked_read_why_and_start_no_process() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    // The project's own checkout is detached too, so no row of it can be asked.
    estate.git(&estate.repo, &["checkout", "--quiet", "--detach"]);
    let detached = estate.sandbox.root().join("det");
    estate.git(
        &estate.repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &detached.to_string_lossy(),
        ],
    );
    let hub = estate.sandbox.root().join("hub.git");
    estate.git(
        estate.sandbox.root(),
        &["init", "--quiet", "--bare", &hub.to_string_lossy()],
    );
    let folder = estate.sandbox.root().join("plain");
    ok(std::fs::create_dir_all(&folder), "a plain folder");
    // A second repository whose listing fails, with a Card in its linked worktree.
    let other = estate.sandbox.root().join("other");
    ok(std::fs::create_dir_all(&other), "the other repository");
    estate.git(&other, &["init", "--quiet", "--initial-branch=main"]);
    ok(
        estate
            .sandbox
            .commit_file(&other, "README", "other\n", "first"),
        "a commit",
    );
    let proven = estate.sandbox.root().join("other-wt");
    estate.git(
        &other,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "fix",
            &proven.to_string_lossy(),
        ],
    );
    let mut rig = GhRig::new(
        &estate,
        Setup {
            projects: vec![hub.clone(), folder.clone(), other.clone()],
            agents: vec![("proven", proven.clone())],
            failing_listing: Some(other.clone()),
            ..Setup::default()
        },
    );
    rig.tick();
    rig.relist();
    // EDITED (Arc 17 slice 6): `i`'s `PR:` line keeps its words; the detail pane says
    // why on its `cells` line, in the cells' own words.
    for (row, line, drawn) in [
        (
            &detached,
            "PR: no branch (detached HEAD)".to_owned(),
            "no branch (detached HEAD): no cells",
        ),
        (
            &hub,
            "PR: bare repository: no branch".to_owned(),
            "bare repository, no branch: no cells",
        ),
        (
            &folder,
            "PR: no git facts: plain folder".to_owned(),
            "no git facts (plain folder): no cells",
        ),
    ] {
        rig.select_worktree(row);
        rig.run(2);
        assert_eq!(rig.pr_line(row), line, "{}", row.display());
        assert!(
            rig.drawn_facts()
                .iter()
                .any(|fact| fact.trim_start().starts_with("cells") && fact.ends_with(drawn)),
            "{} draws it: {:?}",
            row.display(),
            rig.drawn_facts()
        );
        assert_eq!(
            rig.asked_branches(),
            Vec::<String>::new(),
            "{}",
            row.display()
        );
    }
    rig.select_worktree(&proven);
    rig.run(2);
    let line = rig.pr_line(&proven);
    assert!(
        line.starts_with("PR: Unknown — ") || line == "PR: not asked yet",
        "Unknown with the listing's reason, never detached: {line}"
    );
    assert!(!line.contains("detached"), "{line}");
    assert_eq!(rig.asked_branches(), Vec::<String>::new());
    assert_eq!(rig.gh.calls(), Vec::<String>::new());
    assert_eq!(rig.git.count(), 0);
}

// ---------------------------------------------------------------------------------------------
// step0-r5, revised for R44: each worktree's own push repository, end to end
// ---------------------------------------------------------------------------------------------

/// Worktrees `a` and `b` on branches `a` and `b`; with `own_pushurl`, `b` alone pushes to
/// `contributor/fork` through its own `config.worktree`.
fn two_worktrees(root: &Path, own_pushurl: bool) -> (Estate, PathBuf, PathBuf) {
    let estate = Estate::new(root);
    let a = estate.worktree("a", "a");
    let b = estate.worktree("b", "b");
    if own_pushurl {
        estate.git(
            &estate.repo,
            &["config", "extensions.worktreeConfig", "true"],
        );
        estate.git(
            &b,
            &[
                "config",
                "--worktree",
                "remote.origin.pushurl",
                "https://github.com/contributor/fork.git",
            ],
        );
    }
    (estate, a, b)
}

#[test]
fn each_worktree_is_asked_about_its_own_push_repository() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, a, b) = two_worktrees(root.path(), true);
    let mut rig = GhRig::new(&estate, Setup::default());
    rig.gh
        .answers("common", "project", &answer("common/project", &[(7, "a")]));
    rig.gh.answers(
        "contributor",
        "fork",
        &answer("contributor/fork", &[(9, "b")]),
    );
    rig.select_worktree(&a);
    rig.tick();
    rig.settle();
    assert_eq!(
        rig.asked_branches(),
        vec!["a", "main", "b"],
        "a's line first, then the project's other drawn rows"
    );
    rig.run(6);
    let calls = rig.gh.calls();
    let common = calls_to(&calls, "common", "project");
    let fork = calls_to(&calls, "contributor", "fork");
    assert_eq!(common.len(), 1, "{calls:?}");
    assert!(common[0].contains(" b0=a "), "{calls:?}");
    assert_eq!(fork.len(), 1, "{calls:?}");
    assert!(fork[0].ends_with(" b0=b"), "{calls:?}");
    assert!(
        rig.pr_line(&a).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&a)
    );
    assert!(
        rig.pr_line(&b).starts_with("PR #9 open"),
        "{}",
        rig.pr_line(&b)
    );

    // `b`'s folder goes: its next refresh cannot name a push destination.
    ok(std::fs::remove_dir_all(&b), "removing b's folder");
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(at);
    rig.tick();
    rig.settle();
    rig.run(6);
    assert_eq!(
        rig.pr_line(&b),
        "PR: Unknown — git could not name the push destination"
    );
    assert!(
        rig.pr_line(&a).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&a)
    );
    let later: Vec<String> = rig.gh.calls().into_iter().skip(calls.len()).collect();
    assert!(
        later
            .iter()
            .all(|call| !call.contains(" b0=b") && !call.contains(" b1=b")),
        "no later call names b: {later:?}"
    );
}

#[test]
fn without_a_worktree_setting_both_branches_share_one_call_to_the_common_repository() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, a, _b) = two_worktrees(root.path(), false);
    let mut rig = GhRig::new(&estate, Setup::default());
    rig.select_worktree(&a);
    rig.tick();
    rig.settle();
    rig.run(6);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].ends_with(" owner=common -f name=project -f b0=a -f b1=main -f b2=b"),
        "{calls:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// step0-r8 (R44), step0-r9 (R45, R46): git's answer, per branch, end to end
// ---------------------------------------------------------------------------------------------

#[test]
fn r9_1_a_branch_switch_asks_the_new_branchs_repository_and_never_draws_the_old_answer() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    estate.git(&estate.repo, &["branch", "b"]);
    for (remote, owner) in [("one", "first"), ("two", "second")] {
        estate.git(
            &estate.repo,
            &[
                "remote",
                "add",
                remote,
                &format!("https://github.com/{owner}/project.git"),
            ],
        );
    }
    let w = estate.sandbox.root().join("w");
    estate.git(
        &estate.repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "a",
            &w.to_string_lossy(),
        ],
    );
    estate.track(&estate.repo, "a", "one", "a");
    estate.track(&estate.repo, "b", "two", "b");
    let mut rig = GhRig::new(&estate, Setup::default());
    rig.gh
        .answers("first", "project", &answer("first/project", &[(1, "a")]));
    rig.gh
        .answers("second", "project", &answer("second/project", &[(2, "b")]));
    rig.select_worktree(&w);
    rig.tick();
    rig.settle();
    rig.run(3);
    assert!(
        rig.pr_line(&w).starts_with("PR #1 open"),
        "{}",
        rig.pr_line(&w)
    );
    assert_eq!(calls_to(&rig.gh.calls(), "first", "project").len(), 1);

    estate.git(&w, &["switch", "--quiet", "b"]);
    rig.relist();
    assert!(
        !rig.pr_line(&w).starts_with("PR #1"),
        "w's line never draws a's answer: {}",
        rig.pr_line(&w)
    );
    assert_eq!(rig.answer(&estate, &w, "a"), None, "a's answer is dropped");
    rig.run(3);
    let calls = rig.gh.calls();
    let second = calls_to(&calls, "second", "project");
    assert_eq!(second.len(), 1, "{calls:?}");
    assert!(second[0].ends_with(" b0=b"), "{calls:?}");
    assert!(
        rig.pr_line(&w).starts_with("PR #2 open"),
        "{}",
        rig.pr_line(&w)
    );

    estate.git(&w, &["switch", "--quiet", "a"]);
    rig.relist();
    rig.run(3);
    assert_eq!(
        calls_to(&rig.gh.calls(), "first", "project").len(),
        2,
        "back on a: resolved and called again"
    );
    assert!(
        rig.pr_line(&w).starts_with("PR #1 open"),
        "{}",
        rig.pr_line(&w)
    );
}

#[test]
fn r9_2_an_onbranch_include_names_each_branchs_push_repository() {
    for unconditional in [false, true] {
        let root = ok(TempDir::new(), "a temp dir");
        let estate = Estate::new(root.path());
        estate.git(
            &estate.repo,
            &[
                "remote",
                "set-url",
                "origin",
                "https://github.com/first/project.git",
            ],
        );
        let a = estate.worktree("wa", "a");
        let b = estate.worktree("wb", "b");
        let include = estate.sandbox.root().join("second.gitconfig");
        ok(
            estate.sandbox.write(
                &include,
                "[remote \"origin\"]\n\tpushurl = https://github.com/second/project.git\n",
            ),
            "the included config",
        );
        let key = if unconditional {
            "include.path".to_owned()
        } else {
            "includeIf.onbranch:b.path".to_owned()
        };
        estate.git(&estate.repo, &["config", &key, &include.to_string_lossy()]);
        let mut rig = GhRig::new(&estate, Setup::default());
        rig.select_worktree(&a);
        rig.tick();
        rig.settle();
        rig.run(6);
        let calls = rig.gh.calls();
        let names = |owner: &str| -> Vec<String> {
            calls_to(&calls, owner, "project")
                .iter()
                .flat_map(|call| {
                    call.split(' ')
                        .filter_map(|arg| arg.split_once('=').map(|(_, value)| value.to_owned()))
                        .skip(2)
                        .collect::<Vec<_>>()
                })
                .collect()
        };
        if unconditional {
            assert_eq!(names("first"), Vec::<String>::new(), "{calls:?}");
            assert_eq!(names("second"), vec!["a", "main", "b"], "{calls:?}");
        } else {
            assert_eq!(names("first"), vec!["a", "main"], "{calls:?}");
            assert_eq!(names("second"), vec!["b"], "{calls:?}");
        }
        drop(b);
    }
}

#[test]
fn r9_3_a_renamed_pushed_branch_is_asked_by_its_remote_name_or_reads_unnamed() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    let w = estate.sandbox.root().join("w");
    estate.git(
        &estate.repo,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "ren",
            &w.to_string_lossy(),
        ],
    );
    estate.track(&estate.repo, "ren", "origin", "other-name");
    estate.git(&estate.repo, &["config", "push.default", "upstream"]);
    let mut rig = GhRig::new(&estate, Setup::default());
    // GitHub has a PR whose head is the *local* name: it must not match.
    rig.gh.answers(
        "common",
        "project",
        &answer("common/project", &[(5, "ren")]),
    );
    rig.select_worktree(&w);
    rig.tick();
    rig.settle();
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(calls[0].contains(" b0=other-name "), "{calls:?}");
    assert!(
        rig.pr_line(&w).starts_with("PR: no PR"),
        "{}",
        rig.pr_line(&w)
    );

    estate.git(&estate.repo, &["config", "push.default", "current"]);
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(at);
    rig.tick();
    rig.settle();
    rig.run(3);
    assert_eq!(
        rig.pr_line(&w),
        "PR: Unknown — git does not name the branch this pushes to"
    );
    let calls = rig.gh.calls();
    assert!(
        calls[1..]
            .iter()
            .all(|call| !call.contains("ren") && !call.contains("other-name")),
        "no call names it (main's own refresh aside): {calls:?}"
    );
}

#[test]
fn r9_4_a_branch_that_loses_its_push_destination_reads_unknown_and_is_never_called() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    estate.git(&estate.repo, &["config", "--unset", "branch.a.remote"]);
    estate.git(&estate.repo, &["config", "--unset", "branch.a.merge"]);
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(at);
    rig.tick();
    rig.settle();
    assert_eq!(
        rig.pr_line(&w),
        "PR: Unknown — git names no push destination for this branch"
    );
    let names_a = |calls: &[String]| calls.iter().filter(|call| call.contains("=a")).count();
    assert_eq!(names_a(&rig.gh.calls()), 1, "only the first call named a");
    let resolutions = rig.git.count();
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(at);
    rig.tick();
    rig.settle();
    assert!(
        rig.git.count() > resolutions,
        "one more resolution at the TTL"
    );
    assert_eq!(names_a(&rig.gh.calls()), 1, "and still no gh call names a");
}

#[test]
fn r9_5_a_fetch_mapping_never_renames_the_pushed_branch_and_a_push_refspec_does() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    estate.git(
        &estate.repo,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/prefix/*",
        ],
    );
    estate.git(
        &estate.repo,
        &[
            "update-ref",
            "refs/remotes/origin/prefix/main",
            "refs/heads/main",
        ],
    );
    let mut rig = GhRig::new(&estate, Setup::default());
    rig.select_worktree(&estate.repo);
    rig.tick();
    rig.settle();
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].ends_with(" b0=main"),
        "never prefix/main: {calls:?}"
    );

    estate.git(
        &estate.repo,
        &[
            "config",
            "remote.origin.push",
            "refs/heads/main:refs/heads/actual-head",
        ],
    );
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    rig.at(at);
    rig.tick();
    rig.settle();
    rig.run(3);
    let calls = rig.gh.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[1].ends_with(" b0=actual-head"), "{calls:?}");
}

#[test]
fn r9_6_a_branch_deleted_while_its_resolution_runs_is_gone_never_its_descendant() {
    let root = ok(TempDir::new(), "a temp dir");
    let estate = Estate::new(root.path());
    let w = estate.worktree("w", "parent");
    let mut rig = GhRig::new(&estate, Setup::default());
    let (entered, release) = rig.git.hold_next();
    rig.select_worktree(&w);
    rig.tick();
    rig.at(1_000);
    rig.poke();
    ok(
        entered.recv_timeout(Duration::from_secs(60)),
        "the resolution of (w, parent) starts",
    );
    estate.git(&estate.repo, &["update-ref", "-d", "refs/heads/parent"]);
    estate.git(&estate.repo, &["branch", "parent/child", "main"]);
    estate.track(&estate.repo, "parent/child", "origin", "child");
    ok(release.send(()), "releasing the resolution");
    rig.settle();
    rig.run(3);
    assert_eq!(rig.pr_line(&w), "PR: Unknown — the branch is gone");
    let calls = rig.gh.calls();
    assert!(
        calls.iter().all(|call| !call.contains("parent")),
        "no call names parent/child for it (main's own call aside): {calls:?}"
    );
}

#[test]
fn r9_7_a_switch_seen_while_the_pr_gate_is_closed_discards_the_held_answer() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    estate.git(&estate.repo, &["branch", "b", "a"]);
    let mut rig = answered_rig(&estate, &w);

    // A second refresh of (w, a), its call held in the stand-in.
    rig.gh.hold_next();
    let at = rig.now() + agentlemancer_core::github::GH_TTL_MILLIS;
    // At the TTL: its resolutions in one step, then its call — held.
    rig.at(at);
    rig.poke();
    rig.gh.wait_until_held();
    assert_eq!(rig.gh.calls().len(), 2);

    // The gate closes: an overlay covers the list (Arc 17 R9: a project selection no longer
    // closes it, the visible rows are still asked).
    rig.key(plain('?'));
    assert_eq!(
        rig.asked_branches(),
        Vec::<String>::new(),
        "the ask empties"
    );
    let resolutions = rig.git.count();
    estate.git(&w, &["switch", "--quiet", "b"]);
    let later = rig.now() + agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS + 1;
    rig.at(later);
    rig.tick();
    estate.git(&w, &["switch", "--quiet", "a"]);
    let later = rig.now() + agentlemancer_system::worktree_lanes::REFS_FRESHNESS_MILLIS + 1;
    rig.at(later);
    rig.tick();
    rig.gh.release();
    rig.settle();
    assert_eq!(
        rig.git.count(),
        resolutions,
        "no git while the gate was closed"
    );
    assert_eq!(rig.gh.calls().len(), 2, "no gh while the gate was closed");
    assert_eq!(
        rig.answer(&estate, &w, "a"),
        None,
        "the released answer is discarded"
    );
    assert_eq!(rig.pr_line(&w), "PR: not asked yet");

    // The rows and the PR line again, before the TTL: a fresh resolution and call.
    rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    rig.run(3);
    assert!(rig.git.count() > resolutions, "resolved again");
    assert_eq!(rig.gh.calls().len(), 3, "{:?}", rig.gh.calls());
    assert!(
        rig.pr_line(&w).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&w)
    );
}

// ---------------------------------------------------------------------------------------------
// The lines themselves
// ---------------------------------------------------------------------------------------------

#[test]
fn a_known_pr_draws_its_checks_and_a_not_logged_in_gh_reads_a_fixed_reason() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = answered_rig(&estate, &w);
    let facts = rig.facts(&w);
    let checks = facts
        .iter()
        .find(|line| line.starts_with("checks:"))
        .cloned()
        .unwrap_or_default();
    assert!(
        checks.starts_with("checks: SUCCESS · 2 passed of 2 · on a2cc1a300f01"),
        "{facts:#?}"
    );
    assert!(checks.contains("· local tip differs"), "{checks}");

    // gh not logged in, its stderr a canary; a moved remote-tracking ref asks again.
    rig.gh
        .fails_with(4, "gh-stderr-canary: To get started with GitHub CLI");
    let moved = estate.dangling_commit();
    estate.git(
        &estate.repo,
        &["update-ref", "refs/remotes/origin/a", &moved],
    );
    rig.relist();
    rig.run(3);
    assert_eq!(rig.pr_line(&w), "PR: Unknown — gh is not logged in");
    let text = rig.facts(&w).join("\n");
    assert!(!text.contains("canary"), "{text}");
    assert!(
        !text.contains("checks:"),
        "no checks line without a known PR: {text}"
    );
    // The `i` overlay shows the same lines, and what the last call cost.
    rig.key(plain('i'));
    let (width, height) = rig.size.get();
    let screen = agentlemancer_ui::frame_lines(&rig.shell.ui_view(), &rig.shell.ui, width, height)
        .join("\n");
    assert!(
        screen.contains("PR: Unknown — gh is not logged in"),
        "{screen}"
    );
    assert!(screen.contains("GitHub: last call"), "{screen}");
    assert!(
        screen.contains("cost 1 points · 4900 of 5000 left"),
        "{screen}"
    );
}

#[test]
fn the_planner_names_the_drawn_worktrees_branch_first_with_its_tips_and_epoch() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, a, _b) = two_worktrees(root.path(), false);
    let mut rig = GhRig::new(&estate, Setup::default());
    rig.select_worktree(&a);
    rig.tick();
    let sent = rig.sent().unwrap_or_default();
    assert_eq!(sent.repos.len(), 1);
    assert_eq!(sent.repos[0].crypt, CryptId::new(estate.repo.clone()));
    let first = &sent.repos[0].branches[0];
    assert_eq!(first.chamber, ChamberId::new(a.clone()));
    let head = estate.git(&a, &["rev-parse", "HEAD"]);
    assert_eq!(
        first.tips.local,
        agentlemancer_core::github::Observed::Seen(ok(
            agentlemancer_core::git_facts::Oid::parse(&head).ok_or("an oid"),
            "a's head"
        ))
    );
    let epochs = rig
        .shell
        .runtime
        .as_ref()
        .map(|runtime| runtime.cockpit.facts.epochs().map().clone())
        .unwrap_or_default();
    assert_eq!(epochs.get(&first.chamber), Some(&first.epoch));
    assert_eq!(rig.asked_branches(), vec!["a", "main", "b"]);
}

#[test]
fn a_planned_row_is_the_answer_key_the_shell_keeps() {
    // Guards the fixture: the estate's rows are listed, `w` on `a`.
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = GhRig::new(&estate, Setup::default());
    // After the startup tick, before any `PR:` line is drawn: nothing asked.
    assert_eq!(rig.pr_line(&w), "PR: not asked yet");
    assert_eq!(rig.gh.calls(), Vec::<String>::new());
    rig.select_worktree(&w);
    rig.tick();
    assert!(
        rig.facts(&w).iter().any(|line| line == "branch: a"),
        "{:#?}",
        rig.facts(&w)
    );
    rig.run(3);
    assert!(matches!(
        rig.answer(&estate, &w, "a"),
        Some(PrAnswer::Known { .. })
    ));
}

/// Final review F-1, end to end through the real shell, lane and adapter: GitHub answers PR #7
/// for `a` with no last commit (`commits.nodes` empty). The worktree's lines read the PR and an
/// Unknown checks line — never "no checks", which only a read `statusCheckRollup: null` says.
#[test]
fn a_pr_whose_last_commit_was_not_returned_reads_unknown_checks_never_no_checks() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, w) = one_worktree(root.path());
    let mut rig = GhRig::new(&estate, Setup::default());
    let mut body = answer("common/project", &[(7, "a")]);
    for index in 0..8 {
        body["data"]["repository"][format!("b{index}")]["nodes"][0]["commits"]["nodes"] = json!([]);
    }
    rig.gh.answers("common", "project", &body);
    rig.select_worktree(&w);
    rig.tick();
    rig.run(3);
    assert!(
        rig.pr_line(&w).starts_with("PR #7 open"),
        "{}",
        rig.pr_line(&w)
    );
    let facts = rig.facts(&w);
    assert!(
        facts
            .iter()
            .any(|line| line
                == "checks: Unknown — GitHub returned no last commit for this pull request"),
        "{facts:#?}"
    );
    assert!(
        !facts.iter().any(|line| line.contains("no checks")),
        "{facts:#?}"
    );
}

// ---------------------------------------------------------------------------------------------
// ADR-0048: GitHub Enterprise hosts
// ---------------------------------------------------------------------------------------------

/// The GitHub Enterprise host the rig's `config.toml` lists.
const GHE: &str = "ghe.example.com";

/// An estate whose `origin` is github.com's `common/project` and whose `ghe` remote is the same
/// owner and name on [`GHE`]: worktree `wa` on `a` tracking `origin/a`, `wb` on `b` tracking
/// `ghe/b`.
fn two_hosts(root: &Path) -> (Estate, PathBuf, PathBuf) {
    let estate = Estate::new(root);
    estate.git(
        &estate.repo,
        &[
            "remote",
            "add",
            "ghe",
            &format!("https://{GHE}/common/project.git"),
        ],
    );
    let a = estate.worktree("wa", "a");
    let b = estate.worktree("wb", "b");
    estate.track(&estate.repo, "b", "ghe", "b");
    (estate, a, b)
}

/// The calls among `calls` routed to `host`.
fn calls_on(calls: &[String], host: &str) -> Vec<String> {
    calls
        .iter()
        .filter(|call| call.contains(&format!(" --hostname {host} ")))
        .cloned()
        .collect()
}

#[test]
fn one_owner_and_name_on_two_hosts_get_a_call_each_and_their_own_answers() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, a, b) = two_hosts(root.path());
    let mut rig = GhRig::new(
        &estate,
        Setup {
            hosts: vec![GHE],
            ..Setup::default()
        },
    );
    rig.gh
        .answers("common", "project", &answer("common/project", &[(1, "a")]));
    rig.gh.answers_on(
        GHE,
        "common",
        "project",
        &answer("common/project", &[(2, "b")]),
    );
    rig.select_worktree(&a);
    rig.tick();
    rig.settle();
    rig.run(6);
    let calls = rig.gh.calls();
    let dotcom = calls_on(&calls, "github.com");
    let enterprise = calls_on(&calls, GHE);
    assert_eq!(dotcom.len() + enterprise.len(), calls.len(), "{calls:?}");
    assert_eq!(dotcom.len(), 1, "{calls:?}");
    assert_eq!(enterprise.len(), 1, "{calls:?}");
    assert!(
        dotcom[0].ends_with(" owner=common -f name=project -f b0=a -f b1=main"),
        "{calls:?}"
    );
    assert!(
        enterprise[0].ends_with(" owner=common -f name=project -f b0=b"),
        "{calls:?}"
    );
    assert!(
        rig.pr_line(&a).starts_with("PR #1 open"),
        "{}",
        rig.pr_line(&a)
    );
    assert!(
        rig.pr_line(&b).starts_with("PR #2 open"),
        "b draws its own host's answer: {}",
        rig.pr_line(&b)
    );
}

#[test]
fn a_rate_suspension_on_one_host_leaves_the_other_hosts_calls_running() {
    let root = ok(TempDir::new(), "a temp dir");
    let (estate, a, b) = two_hosts(root.path());
    let mut rig = GhRig::new(
        &estate,
        Setup {
            hosts: vec![GHE],
            ..Setup::default()
        },
    );
    rig.gh
        .answers("common", "project", &answer("common/project", &[(1, "a")]));
    // The Enterprise host's window is nearly spent: below the floor until its reset, which is
    // after the rig's wall clock.
    let mut low = answer("common/project", &[(2, "b")]);
    low["data"]["rateLimit"]["remaining"] = json!(5);
    rig.gh.answers_on(GHE, "common", "project", &low);
    rig.select_worktree(&a);
    rig.tick();
    rig.settle();
    rig.run(6);
    assert!(
        matches!(
            rig.answer(&estate, &b, "b"),
            Some(PrAnswer::Unknown(GhUnknown::RateLimited { .. }))
        ),
        "{:?}",
        rig.answer(&estate, &b, "b")
    );
    assert_eq!(calls_on(&rig.gh.calls(), "github.com").len(), 1);

    // Both branches move: github.com is asked again, the suspended host is not.
    estate.commit(&a, "one");
    estate.commit(&b, "two");
    rig.relist();
    rig.run(6);
    let calls = rig.gh.calls();
    assert_eq!(
        calls_on(&calls, "github.com").len(),
        2,
        "github.com's calls go on: {calls:?}"
    );
    assert_eq!(
        calls_on(&calls, GHE).len(),
        1,
        "the suspended host is not asked before its reset: {calls:?}"
    );
    assert!(
        rig.pr_line(&a).starts_with("PR #1 open"),
        "{}",
        rig.pr_line(&a)
    );
}
