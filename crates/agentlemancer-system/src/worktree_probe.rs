//! Read-only git facts about a project's worktrees (`ADR-0032`).
//!
//! Every git call this module makes is built by one builder, [`GitCall`], and every builder
//! applies the same guards, so no call can forget one:
//! - the child environment is **built, not inherited** ([`ChildEnv`]): only [`ENV_ALLOWLIST`]
//!   passes through, plus [`GUARD_ENV`], so no inherited `GIT_*` variable reaches git;
//! - every argv starts `-C <path>` followed by [`LEADING_OPTIONS`];
//! - each subcommand carries its own guards (`--no-ext-diff --no-textconv` on `diff`,
//!   `--ignore-submodules=all` and the discovered filters disabled on `status`,
//!   `--no-show-signature` on `log` and `reflog show`, `--no-renames` wherever renames would make
//!   git read blobs).
//!
//! The subprocess is run behind [`GitRunner`], so a test can fail, time out, or interleave any
//! single call without sleeping. [`ProcessGitRunner`] is the production runner; it is the only
//! impure thing here apart from the two filesystem reads ([`folder_presence`], [`created`]).
//!
//! **What is never asked.** No call fetches, contacts a remote, or writes a ref or an object.
//! Every history question takes the commit ids the refs lane sampled, never a ref name
//! (`ADR-0032` "Every history probe is bound to the commits the refs lane sampled"), and the one
//! piece of evidence that only exists per ref name — a reflog — counts only when its newest entry
//! is the sampled tip.
//! The two calls that ask where a branch pushes ([`WorktreeProbe::resolve_push`], `ADR-0034`)
//! name a remote and read its URLs; they never contact it, and git resolves the configuration
//! itself, inside the branch's worktree.
//!
//! Caching and lane scheduling are not here: this module answers one question per call and
//! reports what it learned, stamped with the instant the caller supplies.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use agentlemancer_core::calendar::days_from_civil;
use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::git_facts::{
    BaseBranch, BaseSource, BranchFacts, BranchName, ChamberEntry, ChamberFacts, CommitSummary,
    FolderPresence, GitAnswer, GitFailure, Inapplicable, MergeState, Oid, PushedRemote, RefName,
    RemoteName,
};
use agentlemancer_core::github::{
    GhUnknown, GithubHosts, ResolvedPush, parse_push_destination, parse_push_urls,
};
use agentlemancer_core::text::briefly;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_create::NameFacts;
use agentlemancer_core::worktree_remove::{OwnWork, PhysicalFolder};

use crate::repo_probe::CALL_TIMEOUT_MILLIS;
use crate::{GIT_BIN, run_with_timeout};

/// The parent environment variables a git child may inherit, each only when set.
pub const ENV_ALLOWLIST: [&str; 7] = [
    "PATH",
    "HOME",
    "XDG_CONFIG_HOME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
];

/// The variables every git child gets, whatever the parent holds (`ADR-0032`'s guard table):
/// no lazy fetch from a promisor remote, no legacy grafts, no Trace2 files.
pub const GUARD_ENV: [(&str, &str); 5] = [
    ("GIT_NO_LAZY_FETCH", "1"),
    ("GIT_GRAFT_FILE", "/dev/null"),
    ("GIT_TRACE2", "0"),
    ("GIT_TRACE2_EVENT", "0"),
    ("GIT_TRACE2_PERF", "0"),
];

/// The options every argv carries right after `-C <path>`: no optional locks (no index refresh
/// write), no pager, no replace refs, no fsmonitor daemon, no signature verification.
pub const LEADING_OPTIONS: [&str; 7] = [
    "--no-optional-locks",
    "--no-pager",
    "--no-replace-objects",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "log.showSignature=false",
];

/// The oldest git that honours `GIT_NO_LAZY_FETCH`. Below it, no blob-reading call is made.
pub const BLOB_SAFE_GIT: GitVersion = GitVersion {
    major: 2,
    minor: 44,
};

/// The bound on one git call when the lane has more time left than this.
pub const CALL_TIMEOUT: Duration = Duration::from_millis(CALL_TIMEOUT_MILLIS);

/// The reflog subject prefix of a branch's creation record.
const CREATION_SUBJECT: &str = "branch: Created from";

/// The reason every graph answer gives in a shallow repository.
const SHALLOW_REASON: &str = "shallow clone: history incomplete";

/// R44 call 1's format, as amended by R45: per ref, `%(refname)` and git's push and upstream
/// fields (the ref, the remote's name, the remote-side ref), NUL-separated.
pub const PUSH_DESTINATION_FORMAT: &str = "--format=%(refname)%00%(push)%00%(push:remotename)\
%00%(push:remoteref)%00%(upstream)%00%(upstream:remotename)%00%(upstream:remoteref)";

/// The refs lane's `for-each-ref`: every local and remote-tracking branch, five NUL-separated
/// fields per ref.
const FOR_EACH_REF_ARGS: [&str; 4] = [
    "for-each-ref",
    "--format=%(refname)%00%(objectname)%00%(upstream)%00%(upstream:track)%00%(symref)",
    "refs/heads",
    "refs/remotes",
];

/// The refs lane's `worktree list`.
const WORKTREE_LIST_ARGS: [&str; 4] = ["worktree", "list", "--porcelain", "-z"];

/// A `git version` reading, major and minor only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GitVersion {
    /// The major version.
    pub major: u32,
    /// The minor version.
    pub minor: u32,
}

/// Which question a [`GitCall`] asks. Each kind has exactly one builder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GitCallKind {
    /// `git version`, read once per probe.
    Version,
    /// `worktree list --porcelain -z`.
    WorktreeList,
    /// `for-each-ref` over local and remote-tracking branches.
    ForEachRef,
    /// `rev-parse --is-shallow-repository`.
    IsShallow,
    /// `rev-parse --is-bare-repository --absolute-git-dir`.
    IsBareHub,
    /// The filter discovery query (`config --get-regexp`).
    FilterConfig,
    /// `status --porcelain=v2`.
    Status,
    /// `merge-base --is-ancestor <oid> <oid>`.
    IsAncestor,
    /// `reflog show` of one branch.
    Reflog,
    /// `merge-base <oid> <oid>`.
    MergeBase,
    /// `diff --raw` between two commits.
    DiffRaw,
    /// `log --raw` over a commit range.
    LogRaw,
    /// `diff --shortstat <base>...<head>`.
    Shortstat,
    /// `rev-list --left-right --count`.
    RevListCount,
    /// R44 call 1: `for-each-ref` with R45's seven push and upstream fields for one local
    /// branch, run in that branch's worktree.
    PushDestination,
    /// R44 call 2: `remote get-url --push --all` for the remote call 1 named, run in the same
    /// worktree.
    PushUrls,
    /// `log -1 --no-show-signature --format=%s%x00%cI <sampled HEAD> --`: the last commit's
    /// subject and committer date (Q8 (a)).
    LastCommit,
}

impl GitCallKind {
    /// Every kind, for tests that pin the builders.
    pub const ALL: [Self; 17] = [
        Self::Version,
        Self::WorktreeList,
        Self::ForEachRef,
        Self::IsShallow,
        Self::IsBareHub,
        Self::FilterConfig,
        Self::Status,
        Self::IsAncestor,
        Self::Reflog,
        Self::MergeBase,
        Self::DiffRaw,
        Self::LogRaw,
        Self::Shortstat,
        Self::RevListCount,
        Self::PushDestination,
        Self::PushUrls,
        Self::LastCommit,
    ];

    /// Whether git may read file contents to answer: such a call is never made below
    /// [`BLOB_SAFE_GIT`], because only from there can a lazy fetch be refused.
    #[must_use]
    pub const fn reads_blobs(self) -> bool {
        match self {
            Self::Status | Self::DiffRaw | Self::LogRaw | Self::Shortstat => true,
            Self::Version
            | Self::WorktreeList
            | Self::ForEachRef
            | Self::IsShallow
            | Self::IsBareHub
            | Self::FilterConfig
            | Self::IsAncestor
            | Self::Reflog
            | Self::MergeBase
            | Self::RevListCount
            | Self::PushDestination
            | Self::PushUrls
            | Self::LastCommit => false,
        }
    }

    /// The words naming the call in a [`GitFailure`].
    const fn words(self) -> &'static str {
        match self {
            Self::Version => "git version",
            Self::WorktreeList => "git worktree list",
            Self::ForEachRef => "git for-each-ref",
            Self::IsShallow => "git rev-parse --is-shallow-repository",
            Self::IsBareHub => "git rev-parse --is-bare-repository",
            Self::FilterConfig => "git config --get-regexp (filters)",
            Self::Status => "git status",
            Self::IsAncestor => "git merge-base --is-ancestor",
            Self::Reflog => "git reflog show",
            Self::MergeBase => "git merge-base",
            Self::DiffRaw => "git diff --raw",
            Self::LogRaw => "git log --raw",
            Self::Shortstat => "git diff --shortstat",
            Self::RevListCount => "git rev-list --left-right --count",
            Self::PushDestination => "git for-each-ref (push destination)",
            Self::PushUrls => "git remote get-url --push --all",
            Self::LastCommit => "git log -1 (last commit)",
        }
    }
}

/// The environment a git child runs with: the allowlisted part of a parent environment plus
/// [`GUARD_ENV`]. Nothing else, so an inherited `GIT_DIR`, `GIT_TRACE` or `GIT_CONFIG_*` never
/// reaches git.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildEnv(Vec<(OsString, OsString)>);

impl ChildEnv {
    /// Builds the child environment from `parent` (production passes `std::env::vars_os()`).
    pub fn from_parent(parent: impl IntoIterator<Item = (OsString, OsString)>) -> Self {
        let mut vars: Vec<(OsString, OsString)> = parent
            .into_iter()
            .filter(|(name, _)| ENV_ALLOWLIST.iter().any(|allowed| name == allowed))
            .collect();
        vars.extend(
            GUARD_ENV
                .iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        Self(vars)
    }

    /// The child environment built from this process's own environment.
    #[must_use]
    pub fn from_process() -> Self {
        Self::from_parent(std::env::vars_os())
    }

    /// This environment with `extra` set after the allowlisted variables and the guards. No
    /// production probe calls it: it is the injection point for a test fixture whose git children
    /// must also leave the installation's global and system configuration unread
    /// (`GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_GLOBAL`, `ADR-0032` "Testing the prime directive"),
    /// which the allowlist would otherwise discard.
    #[must_use]
    pub fn with_fixture_vars(
        mut self,
        extra: impl IntoIterator<Item = (OsString, OsString)>,
    ) -> Self {
        self.0.extend(extra);
        self
    }

    /// The variables, in the order they are set.
    #[must_use]
    pub fn vars(&self) -> &[(OsString, OsString)] {
        &self.0
    }
}

/// One guarded git invocation: its kind, its full argv (without the binary) and its complete
/// environment. Only this module's builders make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCall {
    kind: GitCallKind,
    argv: Vec<OsString>,
    env: ChildEnv,
}

impl GitCall {
    /// `git -C <dir> <LEADING_OPTIONS> <extra_config…> <rest…>`.
    fn new(
        kind: GitCallKind,
        env: &ChildEnv,
        dir: &Path,
        extra_config: &[OsString],
        rest: &[&OsStr],
    ) -> Self {
        let mut argv: Vec<OsString> = vec!["-C".into(), dir.as_os_str().to_owned()];
        argv.extend(LEADING_OPTIONS.iter().map(OsString::from));
        for setting in extra_config {
            argv.push("-c".into());
            argv.push(setting.clone());
        }
        argv.extend(rest.iter().map(|arg| (*arg).to_owned()));
        Self {
            kind,
            argv,
            env: env.clone(),
        }
    }

    /// Which question this call asks.
    #[must_use]
    pub const fn kind(&self) -> GitCallKind {
        self.kind
    }

    /// The argv after the binary.
    #[must_use]
    pub fn argv(&self) -> &[OsString] {
        &self.argv
    }

    /// The complete child environment (the runner clears everything else).
    #[must_use]
    pub fn env(&self) -> &ChildEnv {
        &self.env
    }
}

/// What running one [`GitCall`] produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallOutcome {
    /// git exited (by any status; a signal is `code: None`).
    Exited {
        /// The exit code.
        code: Option<i32>,
        /// Its stdout.
        stdout: Vec<u8>,
        /// Its stderr.
        stderr: Vec<u8>,
    },
    /// git did not finish within the timeout it was given; it was killed.
    TimedOut,
    /// git could not be started.
    Unavailable {
        /// The spawn error.
        reason: String,
    },
}

/// Runs guarded git calls. The production runner is [`ProcessGitRunner`]; tests substitute a
/// controlled runner to fail, time out or interleave single calls, with no sleeps.
pub trait GitRunner {
    /// Runs `call` with at most `timeout`.
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome;

    /// The instant a lane deadline is measured against: the monotonic clock in production. A
    /// controlled runner that spends lane time without sleeping answers with its own instant,
    /// advanced by what its calls consumed.
    fn now(&self) -> Instant {
        Instant::now()
    }
}

impl<R: GitRunner + ?Sized> GitRunner for Box<R> {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        (**self).run(call, timeout)
    }

    fn now(&self) -> Instant {
        (**self).now()
    }
}

/// The production [`GitRunner`]: a cleared environment, the call's own variables, and the
/// crate's shared `run_with_timeout`.
#[derive(Debug, Clone)]
pub struct ProcessGitRunner {
    git: PathBuf,
}

impl ProcessGitRunner {
    /// Uses `git` as found on the child's `PATH`.
    #[must_use]
    pub fn on_path() -> Self {
        Self {
            git: PathBuf::from(GIT_BIN),
        }
    }

    /// Uses exactly this binary.
    #[must_use]
    pub fn at(git: PathBuf) -> Self {
        Self { git }
    }
}

impl GitRunner for ProcessGitRunner {
    fn run(&self, call: &GitCall, timeout: Duration) -> CallOutcome {
        let mut command = Command::new(&self.git);
        command.env_clear();
        command.envs(call.env.vars().iter().map(|(name, value)| (name, value)));
        command.args(call.argv());
        match run_with_timeout(&mut command, timeout) {
            Ok(Some(output)) => CallOutcome::Exited {
                code: output.status.code(),
                stdout: output.stdout,
                stderr: output.stderr,
            },
            Ok(None) => CallOutcome::TimedOut,
            Err(error) => CallOutcome::Unavailable {
                reason: format!("{}: {error}", self.git.display()),
            },
        }
    }
}

/// How much time a lane has left: each call gets `min(CALL_TIMEOUT, remaining)` (`ADR-0032`
/// "The deadline is absolute"), and no call starts once it is spent.
#[derive(Debug, Clone, Copy)]
pub struct LaneBudget {
    deadline: Option<Instant>,
}

impl LaneBudget {
    /// No lane deadline: every call gets the full [`CALL_TIMEOUT`] (the refs lane).
    #[must_use]
    pub const fn unbounded() -> Self {
        Self { deadline: None }
    }

    /// Calls end by `deadline` (the fact lane).
    #[must_use]
    pub const fn until(deadline: Instant) -> Self {
        Self {
            deadline: Some(deadline),
        }
    }

    /// The next call's timeout at `now` and whether the lane deadline (not [`CALL_TIMEOUT`])
    /// set it; `None` once the deadline has passed.
    fn next_call(self, now: Instant) -> Option<(Duration, bool)> {
        match self.deadline {
            None => Some((CALL_TIMEOUT, false)),
            Some(deadline) => {
                let remaining = deadline.saturating_duration_since(now);
                if remaining.is_zero() {
                    None
                } else if remaining < CALL_TIMEOUT {
                    Some((remaining, true))
                } else {
                    Some((CALL_TIMEOUT, false))
                }
            }
        }
    }
}

/// What the refs lane learned about one project, in one pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefsReport {
    /// `git worktree list`: the entries, or why the call failed.
    pub listing: Result<Vec<ChamberEntry>, GitFailure>,
    /// Whether the repository is shallow (every graph answer is Unknown when it is).
    pub shallow: GitAnswer<bool>,
    /// The base branch with its sampled tip.
    pub base: GitAnswer<BaseBranch>,
    /// Every local branch's sampled tip, upstream and pushed remotes. `in_base` is
    /// [`GitAnswer::NotAsked`] until the fact lane asks.
    pub branches: GitAnswer<BTreeMap<BranchName, BranchFacts>>,
}

/// One worktree the fact lane is asked about, with what the refs lane sampled for it.
#[derive(Debug, Clone, Copy)]
pub struct ChamberFactRequest<'a> {
    /// The worktree's folder.
    pub path: &'a Path,
    /// Its sampled `HEAD`, when a listing entry gave one.
    pub head: Option<&'a Oid>,
    /// Its branch, when known.
    pub branch: Option<&'a BranchName>,
    /// A bare hub's own entry (no working tree).
    pub bare: bool,
    /// The project's refs-lane report.
    pub refs: &'a RefsReport,
}

/// What the fact lane learned about one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChamberFactReport {
    /// The worktree's own facts.
    pub facts: ChamberFacts,
    /// Its branch's `in_base` ([`GitAnswer::NotAsked`] without a branch, or when not reached).
    pub in_base: GitAnswer<bool>,
    /// Ahead/behind for each pushed remote of its branch the refs lane could not answer.
    pub ahead_behind: Vec<(RemoteName, GitAnswer<(u32, u32)>)>,
}

/// Answers the lane already holds for one row, each about what the refs lane samples now. The
/// probe uses one instead of asking git; it never checks keys (the lane offers only matches).
#[derive(Debug, Clone, Default)]
pub struct PriorAnswers {
    /// `changed`, `untracked` and `conflicted`, from one status.
    pub status: Option<StatusAnswers>,
    /// The branch's (or detached `HEAD`'s) `in_base`.
    pub in_base: Option<GitAnswer<bool>>,
    /// The merge state, read by the path `in_base` decides.
    pub merge: Option<GitAnswer<MergeState>>,
    /// Lines added and removed against the base.
    pub lines: Option<GitAnswer<(u32, u32)>>,
    /// Ahead/behind per remote the refs lane left unasked.
    pub ahead_behind: BTreeMap<RemoteName, GitAnswer<(u32, u32)>>,
    /// The sampled `HEAD`'s last commit.
    pub last_commit: Option<GitAnswer<CommitSummary>>,
}

/// One status call's three answers: `changed`, `untracked`, `conflicted`.
pub type StatusAnswers = (GitAnswer<u32>, GitAnswer<u32>, GitAnswer<u32>);

/// One fact a probe asked git about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fact {
    /// The status counts.
    Status,
    /// `in_base`.
    InBase,
    /// The merge state.
    Merge,
    /// Lines changed.
    Lines,
    /// Ahead/behind against one remote.
    AheadBehind(RemoteName),
    /// The last commit.
    LastCommit,
}

/// A resumed probe's report and what it asked ([`WorktreeProbe::resume_chamber`]).
#[derive(Debug, Clone)]
pub struct ChamberProbe {
    /// The report: offered answers as given, the rest asked or derived.
    pub report: ChamberFactReport,
    /// Each fact this probe asked git about, in order, and whether the lane deadline cut it (a
    /// call killed by it, or refused because it was spent).
    pub asked: Vec<(Fact, bool)>,
    /// The `in_base` the merge was read from, also for a detached `HEAD`, whose report reads
    /// [`GitAnswer::NotAsked`] for it.
    pub in_base: GitAnswer<bool>,
}

/// The reason a call the fact lane's deadline killed or refused gives.
pub const CUT_SHORT: &str = "cut short by the fact lane's deadline";

/// What a resumed probe threads through its fact sites.
struct Resume<'a> {
    prior: &'a PriorAnswers,
    /// `None`: a recall, which asks git nothing.
    budget: Option<LaneBudget>,
    asked: Vec<(Fact, bool)>,
    /// The `in_base` the merge was read from ([`ChamberProbe::in_base`]).
    in_base: GitAnswer<bool>,
}

/// One fact's answer shape: what it reads unasked, and whether the deadline cut it.
trait Answer {
    fn not_asked() -> Self;
    fn is_cut(&self) -> bool;
}

impl<T> Answer for GitAnswer<T> {
    fn not_asked() -> Self {
        Self::NotAsked
    }

    fn is_cut(&self) -> bool {
        matches!(self, Self::Unknown(failure) if failure.found == CUT_SHORT)
    }
}

impl Answer for StatusAnswers {
    fn not_asked() -> Self {
        (
            GitAnswer::NotAsked,
            GitAnswer::NotAsked,
            GitAnswer::NotAsked,
        )
    }

    fn is_cut(&self) -> bool {
        self.0.is_cut() || self.1.is_cut() || self.2.is_cut()
    }
}

/// One call's completion, already known not to be a timeout or a spawn failure.
struct Answered {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Answered {
    /// The `found` text for an exit this call's caller did not accept.
    fn exit_found(&self) -> String {
        let code = self
            .code
            .map_or_else(|| "a signal".to_owned(), |code| format!("exit {code}"));
        format!(
            "{code}: {}",
            briefly(&String::from_utf8_lossy(&self.stderr))
        )
    }
}

/// The read-only git fact probe: one runner, one child environment, one cached version reading.
#[derive(Debug)]
pub struct WorktreeProbe<R> {
    runner: R,
    env: ChildEnv,
    version: OnceLock<GitVersion>,
    /// Every call [`Self::ask`] was handed, refused ones included: how a resumed probe tells a
    /// fact it asked from one it derived. Atomic, not a `Cell`, so the probe stays `Sync`; the
    /// fact lane is single-threaded, so the count is exact.
    asks: AtomicU32,
}

impl WorktreeProbe<ProcessGitRunner> {
    /// The production probe: `git` on `PATH`, this process's allowlisted environment.
    #[must_use]
    pub fn for_process() -> Self {
        Self::new(ProcessGitRunner::on_path(), ChildEnv::from_process())
    }
}

impl<R: GitRunner> WorktreeProbe<R> {
    /// A probe running its calls through `runner` with `env`.
    pub fn new(runner: R, env: ChildEnv) -> Self {
        Self {
            runner,
            env,
            version: OnceLock::new(),
            asks: AtomicU32::new(0),
        }
    }

    /// The runner, for tests that inspect what a controlled runner recorded.
    pub fn runner(&self) -> &R {
        &self.runner
    }

    /// The instant the fact lane's deadline is measured against ([`GitRunner::now`]).
    #[must_use]
    pub fn now(&self) -> Instant {
        self.runner.now()
    }

    /// The `git version` this probe has read, or `None` when no call has needed it yet (no
    /// repository was asked about) or every read failed. Never reads it itself.
    #[must_use]
    pub fn cached_git_version(&self) -> Option<GitVersion> {
        self.version.get().copied()
    }

    /// `git version`, read once per probe (the cached reading when there is one) with the full
    /// [`CALL_TIMEOUT`]: the gate a write that checks files out passes first (`ADR-0042`).
    ///
    /// # Errors
    ///
    /// The call failed, timed out or answered in an unknown shape.
    pub fn git_version(&self, at: ElapsedMillis) -> Result<GitVersion, GitFailure> {
        self.version(LaneBudget::unbounded(), at)
    }

    /// The `for-each-ref` rows of `refs/heads` and `refs/remotes` in `root` — the refs lane's
    /// own call.
    ///
    /// # Errors
    ///
    /// The call failed, timed out or answered in an unknown shape.
    pub fn ref_rows(&self, root: &Path, at: ElapsedMillis) -> Result<Vec<RefRow>, GitFailure> {
        self.parsed(
            GitCallKind::ForEachRef,
            root,
            &FOR_EACH_REF_ARGS,
            parse_for_each_ref,
            LaneBudget::unbounded(),
            at,
        )
    }

    /// `git worktree list` in `root` — the refs lane's own call.
    ///
    /// # Errors
    ///
    /// The call failed, timed out or answered in an unknown shape.
    pub fn list_worktrees(
        &self,
        root: &Path,
        at: ElapsedMillis,
    ) -> Result<Vec<ChamberEntry>, GitFailure> {
        self.parsed(
            GitCallKind::WorktreeList,
            root,
            &WORKTREE_LIST_ARGS,
            parse_worktree_list,
            LaneBudget::unbounded(),
            at,
        )
    }

    /// The refs lane for one project: `worktree list`, `for-each-ref` and the shallow check, each
    /// with the full [`CALL_TIMEOUT`]. Each call's failure makes only its own facts Unknown.
    pub fn probe_refs(&self, root: &Path, at: ElapsedMillis) -> RefsReport {
        let budget = LaneBudget::unbounded();
        let listing = self.list_worktrees(root, at);
        let shallow = match self.parsed(
            GitCallKind::IsShallow,
            root,
            &["rev-parse", "--is-shallow-repository"],
            parse_bool_line,
            budget,
            at,
        ) {
            Ok(value) => GitAnswer::known(value, at),
            Err(failure) => GitAnswer::Unknown(failure),
        };
        let refs = self.ref_rows(root, at);

        let (base, branches) = match refs {
            Ok(rows) => {
                let base = select_base(&rows).map_or_else(
                    || {
                        GitAnswer::Unknown(GitFailure {
                            expected: "a base branch: origin/HEAD's target, main or master"
                                .to_owned(),
                            found: "none of them exists".to_owned(),
                            at,
                        })
                    },
                    |base| GitAnswer::known(base, at),
                );
                let branches = GitAnswer::known(branch_facts(&rows, &shallow, at), at);
                (base, branches)
            }
            Err(failure) => (
                GitAnswer::Unknown(failure.clone()),
                GitAnswer::Unknown(failure),
            ),
        };

        RefsReport {
            listing,
            shallow,
            base,
            branches,
        }
    }

    /// The fact lane for one worktree: status counts, merge state, lines changed, ahead/behind
    /// where the refs lane could not answer it, and the sampled `HEAD`'s last commit. Each call
    /// respects `budget`; each failure makes only the facts depending on it Unknown.
    pub fn probe_chamber(
        &self,
        request: &ChamberFactRequest<'_>,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> ChamberFactReport {
        self.resume_chamber(request, &PriorAnswers::default(), budget, at)
            .report
    }

    /// [`Self::probe_chamber`] with the answers the lane already holds (bugfix-2 D3): each fact
    /// `prior` carries is used instead of asking git, and the probe reports which facts it asked
    /// and whether the lane deadline cut each one.
    pub fn resume_chamber(
        &self,
        request: &ChamberFactRequest<'_>,
        prior: &PriorAnswers,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> ChamberProbe {
        let mut resume = Resume {
            prior,
            budget: Some(budget),
            asked: Vec::new(),
            in_base: GitAnswer::NotAsked,
        };
        let report = self.chamber(request, &mut resume, at);
        ChamberProbe {
            report,
            asked: resume.asked,
            in_base: resume.in_base,
        }
    }

    /// The report `prior` and the refs report alone make, asking git nothing: a fact neither
    /// carries nor derives reads [`GitAnswer::NotAsked`]. For a row the lane did not reach this
    /// gather that holds answers but no whole report (bugfix-2 D3).
    pub fn recall_chamber(
        &self,
        request: &ChamberFactRequest<'_>,
        prior: &PriorAnswers,
        at: ElapsedMillis,
    ) -> ChamberFactReport {
        self.chamber(
            request,
            &mut Resume {
                prior,
                budget: None,
                asked: Vec::new(),
                in_base: GitAnswer::NotAsked,
            },
            at,
        )
    }

    /// The body of [`Self::resume_chamber`] and [`Self::recall_chamber`].
    fn chamber(
        &self,
        request: &ChamberFactRequest<'_>,
        resume: &mut Resume<'_>,
        at: ElapsedMillis,
    ) -> ChamberFactReport {
        if request.bare {
            return ChamberFactReport {
                facts: ChamberFacts::inapplicable(Inapplicable::BareRepository),
                in_base: GitAnswer::NotAsked,
                ahead_behind: Vec::new(),
            };
        }
        let prior = resume.prior;
        let (changed, untracked, conflicted) =
            self.answer_fact(resume, Fact::Status, prior.status.clone(), |budget| {
                self.status_facts(request.path, budget, at)
            });

        let branch_facts = request.branch.and_then(|branch| {
            request
                .refs
                .branches
                .value()
                .and_then(|branches| branches.get(branch))
        });
        let blocked = |failure: GitFailure| {
            (
                GitAnswer::Unknown(failure.clone()),
                GitAnswer::Unknown(failure.clone()),
                GitAnswer::Unknown(failure),
            )
        };
        let (merge, in_base, lines) = match (&request.refs.base, request.branch) {
            (GitAnswer::Known { value: base, .. }, Some(branch)) if base.is_local(branch) => (
                GitAnswer::NotApplicable(Inapplicable::IsTheBase),
                // Trivially in itself, but still a graph answer: Unknown while shallow.
                graph_blocker(&request.refs.shallow, at)
                    .map_or_else(|| GitAnswer::known(true, at), GitAnswer::Unknown),
                GitAnswer::NotApplicable(Inapplicable::IsTheBase),
            ),
            (GitAnswer::Known { value: base, .. }, _) => {
                if let Some(failure) = graph_blocker(&request.refs.shallow, at) {
                    blocked(failure)
                } else {
                    let (merge, in_base) =
                        self.merge_state(request, branch_facts, base, resume, at);
                    let lines =
                        self.answer_fact(resume, Fact::Lines, prior.lines.clone(), |budget| {
                            self.lines(request.path, request.head, base, budget, at)
                        });
                    (merge, in_base, lines)
                }
            }
            (base, _) => blocked(carried_failure(base, "a base branch", at)),
        };

        let mut ahead_behind = Vec::new();
        if let Some(facts) = branch_facts {
            for pushed in facts
                .pushed
                .iter()
                .filter(|pushed| matches!(pushed.ahead_behind, GitAnswer::NotAsked))
            {
                let answer = match graph_blocker(&request.refs.shallow, at) {
                    Some(failure) => GitAnswer::Unknown(failure),
                    None => self.answer_fact(
                        resume,
                        Fact::AheadBehind(pushed.remote.clone()),
                        prior.ahead_behind.get(&pushed.remote).cloned(),
                        |budget| {
                            self.ahead_behind(request.path, &facts.tip, &pushed.tip, budget, at)
                        },
                    ),
                };
                ahead_behind.push((pushed.remote.clone(), answer));
            }
        }
        let last_commit = self.answer_fact(
            resume,
            Fact::LastCommit,
            prior.last_commit.clone(),
            |budget| self.last_commit(request.path, request.head, budget, at),
        );
        resume.in_base = in_base.clone();

        ChamberFactReport {
            facts: ChamberFacts {
                merge,
                changed,
                untracked,
                conflicted,
                lines,
                last_commit,
            },
            in_base: if request.branch.is_some() {
                in_base
            } else {
                GitAnswer::NotAsked
            },
            ahead_behind,
        }
    }

    /// One fact of a resumed probe: `prior` when the lane holds it; otherwise nothing when the
    /// probe may ask nothing (a recall), else `ask`. The fact is recorded as asked when any call
    /// passed [`Self::ask`] meanwhile — the one place every fact-lane call passes, a refused one
    /// included — so a fact derived without a call is never recorded.
    fn answer_fact<T: Answer>(
        &self,
        resume: &mut Resume<'_>,
        fact: Fact,
        prior: Option<T>,
        ask: impl FnOnce(LaneBudget) -> T,
    ) -> T {
        if let Some(prior) = prior {
            return prior;
        }
        let Some(budget) = resume.budget else {
            return T::not_asked();
        };
        let before = self.asks.load(Ordering::Relaxed);
        let answer = ask(budget);
        if self.asks.load(Ordering::Relaxed) != before {
            resume.asked.push((fact, answer.is_cut()));
        }
        answer
    }

    /// The last commit's subject and committer date, read for the sampled `HEAD` and never the
    /// name `HEAD` (`ADR-0032`: history reads take sampled OIDs): not asked without a sample, not
    /// applicable for an unborn branch's null id, Unknown when the call fails.
    fn last_commit(
        &self,
        path: &Path,
        head: Option<&Oid>,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<CommitSummary> {
        let Some(head) = head else {
            return GitAnswer::NotAsked;
        };
        if head.is_null() {
            return GitAnswer::NotApplicable(Inapplicable::Unborn);
        }
        let read = self.parsed(
            GitCallKind::LastCommit,
            path,
            &[
                "log",
                "-1",
                "--no-show-signature",
                "--format=%s%x00%cI",
                head.as_str(),
                "--",
            ],
            parse_last_commit,
            budget,
            at,
        );
        into_answer(
            read.map(|(subject, committed)| CommitSummary {
                oid: head.clone(),
                subject,
                at: committed,
            }),
            at,
        )
    }

    /// Whether `path` is itself a bare repository's git directory: a bare hub's root
    /// (`ADR-0031`, step0-r3 F-4).
    ///
    /// `Ok(false)` is affirmative and comes from the filesystem, never from a failed call: `path`
    /// lacks the `HEAD`, `objects` and `refs` entries every git directory has, so git is not
    /// asked. Once `path` has that shape, git decides, and any failure is an error rather than a
    /// negative answer (a malformed config makes git exit 128 exactly as "not a repository"
    /// does).
    ///
    /// # Errors
    ///
    /// The filesystem could not be read, the call failed, timed out or answered in an unknown
    /// shape, or `path` could not be resolved for the comparison.
    pub fn is_bare_hub(&self, path: &Path, at: ElapsedMillis) -> Result<bool, GitFailure> {
        let kind = GitCallKind::IsBareHub;
        let io_failure = |what: &str, error: std::io::Error| GitFailure {
            expected: format!("{what} of {}", path.display()),
            found: error.to_string(),
            at,
        };
        if !has_git_dir_shape(path)
            .map_err(|error| io_failure("the git-directory entries", error))?
        {
            return Ok(false);
        }
        let answered = self.ask(
            &self.call(
                kind,
                path,
                &[],
                &["rev-parse", "--is-bare-repository", "--absolute-git-dir"],
            ),
            LaneBudget::unbounded(),
            at,
        )?;
        require_exit_zero(kind, &answered, at)?;
        let (bare, git_dir) =
            parse_bare_answer(&answered.stdout).map_err(|found| unparseable(kind, found, at))?;
        let canonical =
            std::fs::canonicalize(path).map_err(|error| io_failure("the resolved path", error))?;
        Ok(bare && canonical.as_os_str() == git_dir)
    }

    /// R44: git's own answer to "where does a push of `branch` go", asked inside `worktree` (the
    /// branch's worktree, so its `config.worktree` and `includeIf "onbranch:…"` apply), with the
    /// full [`CALL_TIMEOUT`] per call. Call 1 is `for-each-ref` over `refs/heads/<branch>` with
    /// R45's seven fields; for the remote it names, call 2 is `remote get-url --push --all`.
    /// Both are read-only and carry every guard of this module's builder. Nothing is cached and
    /// no configuration is read here: git applies it, and `agentlemancer_core::github` parses what
    /// git printed, reading a URL as GitHub only on one of `hosts` (`ADR-0048`).
    ///
    /// # Errors
    ///
    /// The fixed reasons of [`parse_push_destination`] and [`parse_push_urls`], and
    /// [`GhUnknown::PushUnresolved`] when either call exits non-zero, times out, or git cannot
    /// run (a gone worktree folder included). git's stderr is not kept.
    pub fn resolve_push(
        &self,
        worktree: &Path,
        branch: &BranchName,
        hosts: &GithubHosts,
    ) -> Result<ResolvedPush, GhUnknown> {
        let pattern = format!("refs/heads/{}", branch.as_str());
        let destination = self.push_call(
            GitCallKind::PushDestination,
            worktree,
            &["for-each-ref", PUSH_DESTINATION_FORMAT, &pattern],
        )?;
        let (remote, pushed_branch) = parse_push_destination(branch, &destination)?;
        let urls = self.push_call(
            GitCallKind::PushUrls,
            worktree,
            &[
                "remote",
                "get-url",
                "--push",
                "--all",
                "--",
                remote.as_str(),
            ],
        )?;
        let repo = parse_push_urls(&remote, &urls, hosts)?;
        Ok(ResolvedPush {
            remote,
            pushed_branch,
            repo,
        })
    }

    /// One of R44's calls: its stdout on exit 0, [`GhUnknown::PushUnresolved`] otherwise.
    fn push_call(
        &self,
        kind: GitCallKind,
        worktree: &Path,
        rest: &[&str],
    ) -> Result<Vec<u8>, GhUnknown> {
        match self
            .runner
            .run(&self.call(kind, worktree, &[], rest), CALL_TIMEOUT)
        {
            CallOutcome::Exited {
                code: Some(0),
                stdout,
                ..
            } => Ok(stdout),
            CallOutcome::Exited { .. }
            | CallOutcome::TimedOut
            | CallOutcome::Unavailable { .. } => Err(GhUnknown::PushUnresolved),
        }
    }

    /// `changed`, `untracked` and `conflicted` from one `status`, with every discovered filter
    /// disabled (changed Unknown when any is configured).
    fn status_facts(
        &self,
        path: &Path,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> (GitAnswer<u32>, GitAnswer<u32>, GitAnswer<u32>) {
        let all_unknown = |failure: GitFailure| {
            (
                GitAnswer::Unknown(failure.clone()),
                GitAnswer::Unknown(failure.clone()),
                GitAnswer::Unknown(failure),
            )
        };
        if let Err(failure) = self.blob_gate(GitCallKind::Status, budget, at) {
            return all_unknown(failure);
        }
        let filters = match self.filter_drivers(path, budget, at) {
            Ok(filters) => filters,
            Err(failure) => return all_unknown(failure),
        };
        if let Some(name) = filters.iter().find(|name| name.contains('=')) {
            return all_unknown(GitFailure {
                expected: "filter drivers agentlemancer can disable".to_owned(),
                found: format!("a filter named {name:?}, which `-c` cannot address"),
                at,
            });
        }
        let disable: Vec<OsString> = filters
            .iter()
            .flat_map(|name| {
                [
                    OsString::from(format!("filter.{name}.clean=")),
                    OsString::from(format!("filter.{name}.process=")),
                    OsString::from(format!("filter.{name}.required=false")),
                ]
            })
            .collect();
        let kind = GitCallKind::Status;
        let counts = self
            .ask(
                &self.call(
                    kind,
                    path,
                    &disable,
                    &[
                        "status",
                        "--porcelain=v2",
                        "-z",
                        "--untracked-files=normal",
                        "--ignore-submodules=all",
                        "--no-renames",
                    ],
                ),
                budget,
                at,
            )
            .and_then(|answered| {
                require_exit_zero(kind, &answered, at)?;
                parse_status(&answered.stdout).map_err(|found| unparseable(kind, found, at))
            });
        match counts {
            Ok(counts) => {
                let changed = if filters.is_empty() {
                    GitAnswer::known(counts.changed, at)
                } else {
                    GitAnswer::Unknown(GitFailure {
                        expected: "a changed count".to_owned(),
                        found: "a clean filter is configured; agentlemancer does not run it"
                            .to_owned(),
                        at,
                    })
                };
                (
                    changed,
                    GitAnswer::known(counts.untracked, at),
                    GitAnswer::known(counts.conflicted, at),
                )
            }
            Err(failure) => all_unknown(failure),
        }
    }

    /// The filter discovery query: the configured clean/process driver names.
    fn filter_drivers(
        &self,
        path: &Path,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> Result<Vec<String>, GitFailure> {
        let kind = GitCallKind::FilterConfig;
        let answered = self.ask(
            &self.call(
                kind,
                path,
                &[],
                &[
                    "config",
                    "-z",
                    "--get-regexp",
                    r"^filter\..*\.(clean|process)$",
                ],
            ),
            budget,
            at,
        )?;
        match answered.code {
            Some(1) if answered.stdout.is_empty() => Ok(Vec::new()),
            Some(0) => {
                parse_filter_names(&answered.stdout).map_err(|found| unparseable(kind, found, at))
            }
            Some(_) | None => Err(GitFailure {
                expected: format!("`{}` to answer", kind.words()),
                found: answered.exit_found(),
                at,
            }),
        }
    }

    /// The merge state and the branch's `in_base`, from the sampled commits: `in_base` from the
    /// prior or `is_ancestor`, then the merge from the prior or the reflog or landed path, which
    /// still decides from the `in_base` value.
    fn merge_state(
        &self,
        request: &ChamberFactRequest<'_>,
        branch_facts: Option<&BranchFacts>,
        base: &BaseBranch,
        resume: &mut Resume<'_>,
        at: ElapsedMillis,
    ) -> (GitAnswer<MergeState>, GitAnswer<bool>) {
        let target = match (request.branch, branch_facts) {
            (Some(_), Some(facts)) => &facts.tip,
            (Some(branch), None) => {
                let failure = carried_failure(
                    &request.refs.branches,
                    &format!("a sampled tip for branch {}", branch.as_str()),
                    at,
                );
                return (
                    GitAnswer::Unknown(failure.clone()),
                    GitAnswer::Unknown(failure),
                );
            }
            (None, _) => match request.head {
                Some(head) => head,
                None => {
                    return (
                        GitAnswer::Unknown(GitFailure {
                            expected: "a sampled HEAD".to_owned(),
                            found: "no listing entry gave one".to_owned(),
                            at,
                        }),
                        GitAnswer::NotAsked,
                    );
                }
            },
        };
        let prior = resume.prior;
        let in_base = self.answer_fact(resume, Fact::InBase, prior.in_base.clone(), |budget| {
            into_answer(
                self.is_ancestor(request.path, target, &base.tip, budget, at),
                at,
            )
        });
        let merge = match &in_base {
            GitAnswer::Known { value: true, .. } => match request.branch {
                Some(branch) => {
                    self.answer_fact(resume, Fact::Merge, prior.merge.clone(), |budget| {
                        self.empty_or_merged(request.path, branch, target, budget, at)
                    })
                }
                None => GitAnswer::Unknown(GitFailure {
                    expected: "a branch reflog to tell merged from empty".to_owned(),
                    found: "a detached HEAD has none".to_owned(),
                    at,
                }),
            },
            GitAnswer::Known { value: false, .. } => {
                self.answer_fact(resume, Fact::Merge, prior.merge.clone(), |budget| {
                    self.landed(request.path, target, base, budget, at)
                })
            }
            GitAnswer::Unknown(failure) => GitAnswer::Unknown(failure.clone()),
            // Only a recall, which asks nothing, leaves `in_base` unanswered.
            GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => GitAnswer::NotAsked,
        };
        (merge, in_base)
    }

    /// Empty vs merged for a branch whose sampled tip is in the base (`ADR-0032`): the own-work
    /// fact read for that tip — nothing of its own is `Empty`, recorded own work in the tip is
    /// `Merged` — so `ADR-0032`'s two readings and L5's fact cannot drift apart (`ADR-0043`).
    fn empty_or_merged(
        &self,
        path: &Path,
        branch: &BranchName,
        tip: &Oid,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<MergeState> {
        match self.own_work(path, branch, tip, budget, at) {
            GitAnswer::Known {
                value: OwnWork::Nothing,
                learned,
            } => GitAnswer::known(MergeState::Empty, learned),
            GitAnswer::Known {
                value: OwnWork::Recorded { .. },
                learned,
            } => GitAnswer::known(MergeState::Merged, learned),
            GitAnswer::Unknown(failure) => GitAnswer::Unknown(failure),
            GitAnswer::NotAsked => GitAnswer::NotAsked,
            GitAnswer::NotApplicable(why) => GitAnswer::NotApplicable(why),
        }
    }

    /// L5's own-work fact for `tip` from `refs/heads/<branch>`'s reflog alone (`ADR-0043`):
    /// `Nothing` only while the tip is still the commit the creation record names, `Recorded`
    /// only for the newest record of the branch's own work (`commit`, `cherry-pick`, `revert`, a
    /// true merge) that is in the tip. Fail-closed: no reflog, a ref moved while read, an
    /// expired or missing creation record, a tip moved with no own-work record, or own work not
    /// in the tip are each `Unknown`, never either value.
    pub fn own_work(
        &self,
        path: &Path,
        branch: &BranchName,
        tip: &Oid,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<OwnWork> {
        let refname = format!("refs/heads/{}", branch.as_str());
        let entries = self.parsed(
            GitCallKind::Reflog,
            path,
            &[
                "reflog",
                "show",
                "--no-show-signature",
                "--format=%H%x00%gs",
                &refname,
                "--",
            ],
            parse_reflog,
            budget,
            at,
        );
        let entries = match entries {
            Ok(entries) => entries,
            Err(failure) => return GitAnswer::Unknown(failure),
        };
        let unprovable = |found: &str| {
            GitAnswer::Unknown(GitFailure {
                expected: "proof of merged or empty".to_owned(),
                found: found.to_owned(),
                at,
            })
        };
        let (Some(newest), Some(oldest)) = (entries.first(), entries.last()) else {
            return unprovable("the branch has no reflog");
        };
        if &newest.oid != tip {
            return unprovable("the ref moved while agentlemancer looked");
        }
        if !oldest.subject.starts_with(CREATION_SUBJECT) {
            return unprovable("no creation record in the reflog (expired or never written)");
        }
        if &oldest.oid == tip {
            return GitAnswer::known(OwnWork::Nothing, at);
        }
        let own_work = entries[..entries.len() - 1]
            .iter()
            .find(|entry| records_own_work(&entry.subject));
        let Some(own_work) = own_work else {
            return unprovable(
                "the tip moved since creation with no record of the branch's own work",
            );
        };
        match self.is_ancestor(path, &own_work.oid, tip, budget, at) {
            Ok(true) => GitAnswer::known(
                OwnWork::Recorded {
                    newest: own_work.oid.clone(),
                },
                at,
            ),
            Ok(false) => unprovable("the branch's newest own work is not in its tip"),
            Err(failure) => GitAnswer::Unknown(failure),
        }
    }

    /// Landed blobs for a tip not in the base (ADR-0032).
    fn landed(
        &self,
        path: &Path,
        tip: &Oid,
        base: &BaseBranch,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<MergeState> {
        if let Err(failure) = self.blob_gate(GitCallKind::DiffRaw, budget, at) {
            return GitAnswer::Unknown(failure);
        }
        let merge_base = self.parsed(
            GitCallKind::MergeBase,
            path,
            &["merge-base", base.tip.as_str(), tip.as_str()],
            parse_oid_line,
            budget,
            at,
        );
        let merge_base = match merge_base {
            Ok(oid) => oid,
            Err(failure) => return GitAnswer::Unknown(failure),
        };
        let introduced = self.parsed(
            GitCallKind::DiffRaw,
            path,
            &[
                "diff",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "-z",
                merge_base.as_str(),
                tip.as_str(),
                "--",
            ],
            parse_raw,
            budget,
            at,
        );
        let introduced = match introduced {
            Ok(pairs) => pairs,
            Err(failure) => return GitAnswer::Unknown(failure),
        };
        let range = format!("{}..{}", merge_base.as_str(), base.tip.as_str());
        let on_base = self.parsed(
            GitCallKind::LogRaw,
            path,
            &[
                "log",
                "--no-show-signature",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "-z",
                "--format=",
                &range,
                "--",
            ],
            parse_raw,
            budget,
            at,
        );
        match on_base.and_then(|on_base| {
            classify_landed(&introduced, &on_base.into_iter().collect()).map_err(|found| {
                GitFailure {
                    expected: "a countable number of introduced files".to_owned(),
                    found,
                    at,
                }
            })
        }) {
            Ok(state) => GitAnswer::known(state, at),
            Err(failure) => GitAnswer::Unknown(failure),
        }
    }

    /// Runs one guarded call in `path`, requires exit 0, and parses its stdout.
    fn parsed<T>(
        &self,
        kind: GitCallKind,
        path: &Path,
        rest: &[&str],
        parse: fn(&[u8]) -> Result<T, String>,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> Result<T, GitFailure> {
        let answered = self.ask(&self.call(kind, path, &[], rest), budget, at)?;
        require_exit_zero(kind, &answered, at)?;
        parse(&answered.stdout).map_err(|found| unparseable(kind, found, at))
    }

    /// Lines added and removed by committed work: `diff --shortstat <base tip>...<HEAD>`.
    fn lines(
        &self,
        path: &Path,
        head: Option<&Oid>,
        base: &BaseBranch,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<(u32, u32)> {
        let kind = GitCallKind::Shortstat;
        if let Err(failure) = self.blob_gate(kind, budget, at) {
            return GitAnswer::Unknown(failure);
        }
        let Some(head) = head else {
            return GitAnswer::Unknown(GitFailure {
                expected: "a sampled HEAD".to_owned(),
                found: "no listing entry gave one".to_owned(),
                at,
            });
        };
        let range = format!("{}...{}", base.tip.as_str(), head.as_str());
        into_answer(
            self.parsed(
                kind,
                path,
                &[
                    "diff",
                    "--shortstat",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    &range,
                    "--",
                ],
                parse_shortstat,
                budget,
                at,
            ),
            at,
        )
    }

    /// `rev-list --left-right --count <tip>...<remote tip>`: (ahead, behind).
    fn ahead_behind(
        &self,
        path: &Path,
        tip: &Oid,
        remote_tip: &Oid,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> GitAnswer<(u32, u32)> {
        let range = format!("{}...{}", tip.as_str(), remote_tip.as_str());
        into_answer(
            self.parsed(
                GitCallKind::RevListCount,
                path,
                &["rev-list", "--left-right", "--count", &range, "--"],
                parse_left_right,
                budget,
                at,
            ),
            at,
        )
    }

    /// `merge-base --is-ancestor <ancestor> <descendant>`: exit 0 true, 1 false, else a failure.
    fn is_ancestor(
        &self,
        path: &Path,
        ancestor: &Oid,
        descendant: &Oid,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> Result<bool, GitFailure> {
        let kind = GitCallKind::IsAncestor;
        let answered = self.ask(
            &self.call(
                kind,
                path,
                &[],
                &[
                    "merge-base",
                    "--is-ancestor",
                    ancestor.as_str(),
                    descendant.as_str(),
                ],
            ),
            budget,
            at,
        )?;
        match answered.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            Some(_) | None => Err(GitFailure {
                expected: format!("`{}` to answer", kind.words()),
                found: answered.exit_found(),
                at,
            }),
        }
    }

    /// `Ok` when git is new enough to refuse a lazy fetch, so a blob-reading `kind` may run.
    fn blob_gate(
        &self,
        kind: GitCallKind,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> Result<(), GitFailure> {
        let version = self.version(budget, at)?;
        if version >= BLOB_SAFE_GIT {
            Ok(())
        } else {
            Err(GitFailure {
                expected: format!("git ≥ 2.44 before `{}`", kind.words()),
                found: format!(
                    "git {}.{}: git < 2.44 cannot refuse a lazy fetch",
                    version.major, version.minor
                ),
                at,
            })
        }
    }

    /// `git version`, read once per probe and kept only when it succeeded. The read is one call
    /// of the caller's lane, bound by its budget like any other.
    fn version(&self, budget: LaneBudget, at: ElapsedMillis) -> Result<GitVersion, GitFailure> {
        if let Some(version) = self.version.get() {
            return Ok(*version);
        }
        let kind = GitCallKind::Version;
        let call = GitCall::new(
            kind,
            &self.env,
            Path::new("/"),
            &[],
            &[OsStr::new("version")],
        );
        let answered = self.ask(&call, budget, at)?;
        require_exit_zero(kind, &answered, at)?;
        let version =
            parse_version(&answered.stdout).map_err(|found| unparseable(kind, found, at))?;
        Ok(*self.version.get_or_init(|| version))
    }

    /// Builds one guarded call in `dir`.
    fn call(
        &self,
        kind: GitCallKind,
        dir: &Path,
        extra_config: &[OsString],
        rest: &[&str],
    ) -> GitCall {
        let rest: Vec<&OsStr> = rest.iter().map(OsStr::new).collect();
        GitCall::new(kind, &self.env, dir, extra_config, &rest)
    }

    /// Runs one call within `budget`; a timeout, a spawn failure or a spent budget is a failure.
    fn ask(
        &self,
        call: &GitCall,
        budget: LaneBudget,
        at: ElapsedMillis,
    ) -> Result<Answered, GitFailure> {
        self.asks.fetch_add(1, Ordering::Relaxed);
        let expected = format!("`{}` to answer", call.kind().words());
        let Some((timeout, by_deadline)) = budget.next_call(self.runner.now()) else {
            return Err(GitFailure {
                expected,
                found: CUT_SHORT.to_owned(),
                at,
            });
        };
        match self.runner.run(call, timeout) {
            CallOutcome::Exited {
                code,
                stdout,
                stderr,
            } => Ok(Answered {
                code,
                stdout,
                stderr,
            }),
            CallOutcome::TimedOut => Err(GitFailure {
                expected,
                found: if by_deadline {
                    CUT_SHORT.to_owned()
                } else {
                    format!("timed out after {} ms", timeout.as_millis())
                },
                at,
            }),
            CallOutcome::Unavailable { reason } => Err(GitFailure {
                expected,
                found: format!("git could not be run: {reason}"),
                at,
            }),
        }
    }
}

/// A call's result as a fact: Known when it answered, Unknown with its failure otherwise.
fn into_answer<T>(result: Result<T, GitFailure>, at: ElapsedMillis) -> GitAnswer<T> {
    match result {
        Ok(value) => GitAnswer::known(value, at),
        Err(failure) => GitAnswer::Unknown(failure),
    }
}

/// Whether the refs lane's shallow answer blocks every graph answer, and why.
fn graph_blocker(shallow: &GitAnswer<bool>, at: ElapsedMillis) -> Option<GitFailure> {
    match shallow {
        GitAnswer::Known { value: false, .. } => None,
        GitAnswer::Known { value: true, .. } => Some(GitFailure {
            expected: "a complete history".to_owned(),
            found: SHALLOW_REASON.to_owned(),
            at,
        }),
        other => Some(carried_failure(
            other,
            "whether the repository is shallow",
            at,
        )),
    }
}

/// The failure to report for a fact that depends on `answer`, which is not Known.
fn carried_failure<T>(answer: &GitAnswer<T>, needed: &str, at: ElapsedMillis) -> GitFailure {
    match answer {
        GitAnswer::Unknown(failure) => GitFailure {
            expected: needed.to_owned(),
            found: format!("{} failed: {}", failure.expected, failure.found),
            at,
        },
        GitAnswer::Known { .. } | GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => GitFailure {
            expected: needed.to_owned(),
            found: "not learned".to_owned(),
            at,
        },
    }
}

/// A non-zero exit is a failure naming the call, its status and git's stderr.
fn require_exit_zero(
    kind: GitCallKind,
    answered: &Answered,
    at: ElapsedMillis,
) -> Result<(), GitFailure> {
    if answered.code == Some(0) {
        Ok(())
    } else {
        Err(GitFailure {
            expected: format!("`{}` to answer", kind.words()),
            found: answered.exit_found(),
            at,
        })
    }
}

/// An answer this module's parser could not read.
fn unparseable(kind: GitCallKind, found: String, at: ElapsedMillis) -> GitFailure {
    GitFailure {
        expected: format!("`{}` output in the documented shape", kind.words()),
        found,
        at,
    }
}

/// Whether a reflog subject records a commit of the branch's own (`ADR-0032`).
fn records_own_work(subject: &str) -> bool {
    subject.starts_with("commit")
        || subject.starts_with("cherry-pick")
        || subject.starts_with("revert")
        || (subject.starts_with("merge ") && subject.contains("Merge made by"))
}

/// N of M landed (`ADR-0032` "squash-landed"): every introduced `(path, blob)` pair that the
/// base's own range also introduces has landed.
fn classify_landed(
    introduced: &[RawChange],
    on_base: &BTreeSet<RawChange>,
) -> Result<MergeState, String> {
    let landed = introduced
        .iter()
        .filter(|change| on_base.contains(*change))
        .count();
    let (Ok(total), Ok(landed)) = (u32::try_from(introduced.len()), u32::try_from(landed)) else {
        return Err(format!("{} files", introduced.len()));
    };
    Ok(if landed == 0 {
        MergeState::Unmerged
    } else if landed == total {
        MergeState::Landed { files: total }
    } else {
        MergeState::PartlyLanded { landed, of: total }
    })
}

/// Picks the base from the refs listing (`ADR-0032` "base", Q2(b)).
#[must_use]
pub fn select_base(rows: &[RefRow]) -> Option<BaseBranch> {
    let tip_of = |refname: &str| {
        rows.iter()
            .find(|row| row.refname.as_str() == refname)
            .map(|row| row.oid.clone())
    };
    let origin_head = rows
        .iter()
        .find(|row| row.refname.as_str() == "refs/remotes/origin/HEAD")
        .and_then(|row| row.symref.as_ref());
    if let Some(target) = origin_head
        && let Some(name) = target.as_str().strip_prefix("refs/remotes/origin/")
    {
        if let Some(tip) = tip_of(&format!("refs/heads/{name}")) {
            return Some(BaseBranch {
                name: BranchName::new(name.to_owned()),
                tip,
                source: BaseSource::OriginHeadLocal,
            });
        }
        if let Some(tip) = tip_of(target.as_str()) {
            return Some(BaseBranch {
                name: BranchName::new(format!("origin/{name}")),
                tip,
                source: BaseSource::OriginHeadRemote,
            });
        }
    }
    for (name, source) in [("main", BaseSource::Main), ("master", BaseSource::Master)] {
        if let Some(tip) = tip_of(&format!("refs/heads/{name}")) {
            return Some(BaseBranch {
                name: BranchName::new(name.to_owned()),
                tip,
                source,
            });
        }
    }
    None
}

/// What one `for-each-ref` listing says about `name` (`ADR-0042`, L15): `refs/heads/<name>`
/// present, every configured remote `r` (`configured`, from
/// [`crate::repo_probe::RepoProbe::remote_names`]) with a non-symbolic
/// `refs/remotes/<r>/<name>` (sorted, deduplicated), [`select_base`] over the same rows, and
/// `from_commit: None` — the shell sets that from
/// [`crate::repo_probe::RepoProbe::resolve_commit`] when `--from` was given.
///
/// A remote's name may hold a `/` (`team/origin`), so a ref is matched against each configured
/// name whole, never split at its first `/`: `refs/remotes/team/origin/b` is `team/origin`'s
/// `b` and, when `team` is configured too, `team`'s `origin/b`. A ref under no configured
/// remote (a removed remote's leftovers) is no remote-tracking branch git would track.
#[must_use]
pub fn name_facts_from_rows(name: &str, rows: &[RefRow], configured: &[RemoteName]) -> NameFacts {
    let local_ref = format!("refs/heads/{name}");
    let remotes: BTreeSet<RemoteName> = configured
        .iter()
        .filter(|remote| !remote.as_str().is_empty())
        .filter(|remote| {
            let remote_ref = format!("refs/remotes/{}/{name}", remote.as_str());
            rows.iter()
                .any(|row| row.symref.is_none() && row.refname.as_str() == remote_ref)
        })
        .cloned()
        .collect();
    NameFacts {
        local: rows.iter().any(|row| row.refname.as_str() == local_ref),
        remotes: remotes.into_iter().collect(),
        base: select_base(rows),
        from_commit: None,
    }
}

/// Every local branch's refs-lane facts. A branch is pushed to remote `r` when
/// `refs/remotes/<r>/<same name>` exists; `r` is the first component after `refs/remotes/`.
fn branch_facts(
    rows: &[RefRow],
    shallow: &GitAnswer<bool>,
    at: ElapsedMillis,
) -> BTreeMap<BranchName, BranchFacts> {
    let remote_refs: Vec<(RemoteName, &str, &RefRow)> = rows
        .iter()
        .filter_map(|row| {
            let rest = row.refname.as_str().strip_prefix("refs/remotes/")?;
            let (remote, branch) = rest.split_once('/')?;
            (branch != "HEAD").then(|| (RemoteName::new(remote.to_owned()), branch, row))
        })
        .collect();
    rows.iter()
        .filter_map(|row| {
            let name = row.refname.as_str().strip_prefix("refs/heads/")?;
            let pushed = remote_refs
                .iter()
                .filter(|(_, branch, _)| *branch == name)
                .map(|(remote, _, remote_row)| {
                    let is_upstream = row.upstream.as_ref() == Some(&remote_row.refname);
                    let ahead_behind = match graph_blocker(shallow, at) {
                        Some(failure) => GitAnswer::Unknown(failure),
                        None if is_upstream => match parse_track(&row.track) {
                            Ok(counts) => GitAnswer::known(counts, at),
                            Err(found) => {
                                GitAnswer::Unknown(unparseable(GitCallKind::ForEachRef, found, at))
                            }
                        },
                        None => GitAnswer::NotAsked,
                    };
                    PushedRemote {
                        remote: remote.clone(),
                        tip: remote_row.oid.clone(),
                        ahead_behind,
                    }
                })
                .collect();
            Some((
                BranchName::new(name.to_owned()),
                BranchFacts {
                    tip: row.oid.clone(),
                    upstream: row.upstream.clone(),
                    upstream_gone: row.upstream.is_some() && row.track == "[gone]",
                    pushed,
                    in_base: GitAnswer::NotAsked,
                },
            ))
        })
        .collect()
}

/// Whether `path` has the shape of a git directory: a `HEAD` file and `objects` and `refs`
/// directories, read from the filesystem alone. `Ok(false)` is affirmative (an entry is missing
/// or of the wrong kind); a read that fails otherwise is an error, never "no".
///
/// # Errors
///
/// An entry could not be inspected for a reason other than its absence.
pub fn has_git_dir_shape(path: &Path) -> std::io::Result<bool> {
    for (entry, directory) in [("HEAD", false), ("objects", true), ("refs", true)] {
        match std::fs::metadata(path.join(entry)) {
            Ok(metadata) if metadata.is_dir() == directory => {}
            Ok(_) => return Ok(false),
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(false);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

/// Whether `listed` (a path git printed) names `folder` — equal, or equal to `folder`'s canonical
/// form (git reports real paths).
#[must_use]
pub fn lists_folder(listed: &Path, folder: &Path) -> bool {
    listed == folder || std::fs::canonicalize(folder).is_ok_and(|real| listed == real)
}

/// The fresh facts a removal is decided from (`ADR-0043`); `pr` is `PrAnswer::NotAsked`, and
/// `panes` and `uncarded_agents` empty — the caller fills all three.
///
/// The folder by `ADR-0032`'s own reader; nothing else is asked unless it is present. The
/// repository by `resolve`'s three outcomes; nothing else unless it is one. Then the listing,
/// `ADR-0020` D10's probe, the refs lane, the merge fact (only `in_base` and the merge are
/// asked) and the own-work reflog, each kept as git answered it.
pub fn observe_removal<R: GitRunner>(
    probe: &WorktreeProbe<R>,
    repos: &crate::repo_probe::RepoProbe,
    folder: &Path,
    at: ElapsedMillis,
) -> agentlemancer_core::worktree_remove::RemovalFacts {
    use agentlemancer_core::worktree_remove::{RemovalFacts, RepoReading};
    let mut facts = RemovalFacts::unobserved();
    let not_read = |found: &str| GitFailure {
        expected: "the worktree listing".to_owned(),
        found: found.to_owned(),
        at,
    };
    facts.folder = folder_presence(folder, at);
    facts.listed = Err(not_read(
        "not read: the folder is not there or could not be read",
    ));
    if !matches!(
        facts.folder,
        GitAnswer::Known {
            value: FolderPresence::Present,
            ..
        }
    ) {
        return facts;
    }
    facts.repo = match repos.resolve(folder) {
        Ok(Some(info)) => RepoReading::Repository {
            root: info.root,
            toplevel: info.toplevel,
        },
        Ok(None) => RepoReading::NotARepository,
        Err(error) => RepoReading::Unread {
            found: error.to_string(),
        },
    };
    let RepoReading::Repository { root, .. } = &facts.repo else {
        facts.listed = Err(not_read(
            "not read: the folder is in no repository git named",
        ));
        return facts;
    };
    let root = root.clone();
    let entries = probe.list_worktrees(&root, at);
    let own = entries.as_ref().ok().and_then(|entries| {
        entries
            .iter()
            .find(|entry| !entry.bare && lists_folder(&entry.path, folder))
            .cloned()
    });
    facts.listed = entries.map(|entries| {
        entries
            .into_iter()
            .filter(|entry| !entry.bare)
            .map(|entry| entry.path)
            .collect()
    });
    facts.branch = own.as_ref().and_then(|entry| entry.branch.clone());
    facts.detached_head = repos.detached_head_facts(folder).ok();

    let refs = probe.probe_refs(&root, at);
    facts.base = refs.base.clone();
    let branch_facts = facts.branch.as_ref().and_then(|branch| {
        refs.branches
            .value()
            .and_then(|branches| branches.get(branch))
            .cloned()
    });
    facts.tip = branch_facts.as_ref().map(|branch| branch.tip.clone());
    if let (Some(entry), Some(branch)) = (&own, &facts.branch) {
        let prior = PriorAnswers {
            status: Some((
                GitAnswer::NotAsked,
                GitAnswer::NotAsked,
                GitAnswer::NotAsked,
            )),
            in_base: None,
            merge: None,
            lines: Some(GitAnswer::NotAsked),
            ahead_behind: branch_facts
                .iter()
                .flat_map(|facts| facts.pushed.iter())
                .map(|pushed| (pushed.remote.clone(), GitAnswer::NotAsked))
                .collect(),
            last_commit: Some(GitAnswer::NotAsked),
        };
        let request = ChamberFactRequest {
            path: folder,
            head: entry.head.as_ref(),
            branch: Some(branch),
            bare: false,
            refs: &refs,
        };
        facts.merge = probe
            .resume_chamber(&request, &prior, LaneBudget::unbounded(), at)
            .report
            .facts
            .merge;
    }
    if let (Some(branch), Some(tip)) = (&facts.branch, &facts.tip) {
        facts.own_work = probe.own_work(folder, branch, tip, LaneBudget::unbounded(), at);
    }
    facts
}

/// Whether a folder is there (`ADR-0032` "folder exists", step0-r9 F-3): following symlinks,
/// present only for a directory, gone on not-found (a dangling symlink included), Unknown for a
/// non-directory occupant or any other error.
#[must_use]
pub fn folder_presence(path: &Path, at: ElapsedMillis) -> GitAnswer<FolderPresence> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_dir() => GitAnswer::known(FolderPresence::Present, at),
        Ok(_) => GitAnswer::Unknown(GitFailure {
            expected: "a directory or nothing".to_owned(),
            found: "not a directory".to_owned(),
            at,
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            GitAnswer::known(FolderPresence::Gone, at)
        }
        Err(error) => GitAnswer::Unknown(GitFailure {
            expected: "the folder's metadata".to_owned(),
            found: error.to_string(),
            at,
        }),
    }
}

/// Where `path` is on disk (`ADR-0043`): the deepest existing ancestor with symlinks resolved
/// (`std::fs::canonicalize`), the components below it appended as written — so a folder that is
/// gone still has a physical form. Not-found is an answer; any other error, or a `..` below a
/// folder that does not exist (its meaning depends on symlinks that cannot be read), is
/// [`PhysicalFolder::Unresolved`], never "elsewhere". An empty or relative path is
/// `Unresolved` too: no observation says against which folder it is relative, so its place is
/// unknown. No git call, no write.
#[must_use]
pub fn physical_folder(path: &Path) -> PhysicalFolder {
    if path.as_os_str().is_empty() {
        return PhysicalFolder::Unresolved {
            found: "no folder was recorded".to_owned(),
        };
    }
    if path.is_relative() {
        return PhysicalFolder::Unresolved {
            found: "the recorded folder is relative".to_owned(),
        };
    }
    let mut existing = path.to_path_buf();
    let mut below: Vec<OsString> = Vec::new();
    loop {
        match std::fs::canonicalize(&existing) {
            Ok(mut real) => {
                real.extend(below.iter().rev());
                return PhysicalFolder::Resolved(real);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let (Some(name), Some(parent)) = (existing.file_name(), existing.parent()) else {
                    return PhysicalFolder::Unresolved {
                        found: "a `..` below a folder that does not exist".to_owned(),
                    };
                };
                below.push(name.to_owned());
                existing = parent.to_path_buf();
            }
            Err(error) => {
                return PhysicalFolder::Unresolved {
                    found: error.to_string(),
                };
            }
        }
    }
}

/// Every spelling in `paths`, deduplicated, with its [`physical_folder`].
#[must_use]
pub fn physical_folders<'a>(
    paths: impl IntoIterator<Item = &'a Path>,
) -> BTreeMap<PathBuf, PhysicalFolder> {
    paths
        .into_iter()
        .map(|path| (path.to_path_buf(), physical_folder(path)))
        .collect()
}

/// A linked worktree's creation time: the birth time of the admin directory its `.git` file
/// names. The main checkout has none.
#[must_use]
pub fn created(worktree: &Path, main: bool, at: ElapsedMillis) -> GitAnswer<Timestamp> {
    if main {
        return GitAnswer::NotApplicable(Inapplicable::MainCheckout);
    }
    let unknown = |expected: &str, found: String| {
        GitAnswer::Unknown(GitFailure {
            expected: expected.to_owned(),
            found,
            at,
        })
    };
    let dot_git = worktree.join(".git");
    let text = match crate::read_dot_git_file(&dot_git) {
        Ok(bytes) => bytes,
        Err(error) => return unknown("the worktree's .git file", error.to_string()),
    };
    let Some(target) = text
        .strip_prefix(b"gitdir: ")
        .map(|rest| rest.strip_suffix(b"\n").unwrap_or(rest))
    else {
        return unknown(
            "a `gitdir: <path>` line in the worktree's .git file",
            briefly(&String::from_utf8_lossy(&text)),
        );
    };
    let admin = worktree.join(OsStr::from_bytes(target));
    let metadata = match std::fs::metadata(&admin) {
        Ok(metadata) if metadata.is_dir() => metadata,
        Ok(_) => {
            return unknown(
                "the admin directory the .git file names",
                format!("{} is not a directory", admin.display()),
            );
        }
        Err(error) => return unknown("the admin directory's metadata", error.to_string()),
    };
    let born = match metadata.created() {
        Ok(born) => born,
        Err(error) => return unknown("the admin directory's birth time", error.to_string()),
    };
    GitAnswer::known(Timestamp::from_system_time(born), at)
}

/// One row of the `for-each-ref` listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefRow {
    /// The full ref name.
    pub refname: RefName,
    /// The commit it points at.
    pub oid: Oid,
    /// Its configured upstream, if any.
    pub upstream: Option<RefName>,
    /// `%(upstream:track)` verbatim (`[ahead 1, behind 2]`, `[gone]`, or empty).
    pub track: String,
    /// The target when the ref is symbolic (`refs/remotes/origin/HEAD`).
    pub symref: Option<RefName>,
}

/// Counts from one `status --porcelain=v2 -z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StatusCounts {
    changed: u32,
    untracked: u32,
    conflicted: u32,
}

/// One reflog entry.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReflogEntry {
    oid: Oid,
    subject: String,
}

/// One `(path, new blob)` pair of a raw diff.
type RawChange = (Vec<u8>, Oid);

/// Parses `worktree list --porcelain -z`: records of NUL-terminated fields, each record ended
/// by an empty field. Unknown fields are skipped (git may add some).
fn parse_worktree_list(bytes: &[u8]) -> Result<Vec<ChamberEntry>, String> {
    let mut entries = Vec::new();
    let mut current: Option<ChamberEntry> = None;
    let fields = bytes.strip_suffix(b"\0").unwrap_or(bytes);
    for field in fields.split(|byte| *byte == 0) {
        if field.is_empty() {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            continue;
        }
        if let Some(path) = field.strip_prefix(b"worktree ") {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            current = Some(ChamberEntry {
                path: PathBuf::from(OsStr::from_bytes(path)),
                head: None,
                branch: None,
                bare: false,
                locked: false,
                prunable: false,
            });
            continue;
        }
        let Some(entry) = current.as_mut() else {
            return Err(format!(
                "a field before any `worktree` line: {}",
                briefly(&String::from_utf8_lossy(field))
            ));
        };
        let text = String::from_utf8_lossy(field);
        if let Some(head) = text.strip_prefix("HEAD ") {
            entry.head =
                Some(Oid::parse(head).ok_or_else(|| format!("HEAD {head:?} is not a full id"))?);
        } else if let Some(branch) = text.strip_prefix("branch ") {
            let short = branch
                .strip_prefix("refs/heads/")
                .ok_or_else(|| format!("branch {branch:?} is not under refs/heads/"))?;
            entry.branch = Some(BranchName::new(short.to_owned()));
        } else if text == "bare" {
            entry.bare = true;
        } else if text == "locked" || text.starts_with("locked ") {
            entry.locked = true;
        } else if text == "prunable" || text.starts_with("prunable ") {
            entry.prunable = true;
        }
    }
    if let Some(entry) = current.take() {
        entries.push(entry);
    }
    Ok(entries)
}

/// Parses the `for-each-ref` listing: one line per ref, five NUL-separated fields.
fn parse_for_each_ref(bytes: &[u8]) -> Result<Vec<RefRow>, String> {
    let text =
        std::str::from_utf8(bytes).map_err(|error| format!("non-UTF-8 ref listing: {error}"))?;
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let fields: Vec<&str> = line.split('\0').collect();
            let [refname, oid, upstream, track, symref] = fields.as_slice() else {
                return Err(format!("{} fields, not 5: {}", fields.len(), briefly(line)));
            };
            let oid =
                Oid::parse(oid).ok_or_else(|| format!("{refname}: {oid:?} is not a full id"))?;
            let optional =
                |field: &str| (!field.is_empty()).then(|| RefName::new(field.to_owned()));
            Ok(RefRow {
                refname: RefName::new((*refname).to_owned()),
                oid,
                upstream: optional(upstream),
                track: (*track).to_owned(),
                symref: optional(symref),
            })
        })
        .collect()
}

/// Parses `%(upstream:track)`: empty is in sync, `[ahead N]`, `[behind M]`,
/// `[ahead N, behind M]`. `[gone]` is an error: the ref exists, so the listing raced.
fn parse_track(track: &str) -> Result<(u32, u32), String> {
    if track.is_empty() {
        return Ok((0, 0));
    }
    let inner = track
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .ok_or_else(|| format!("track {track:?} is not bracketed"))?;
    let (mut ahead, mut behind) = (0, 0);
    for part in inner.split(", ") {
        let (word, count) = part
            .split_once(' ')
            .ok_or_else(|| format!("track part {part:?}"))?;
        let count: u32 = count
            .parse()
            .map_err(|_| format!("track count {count:?}"))?;
        match word {
            "ahead" => ahead = count,
            "behind" => behind = count,
            _ => return Err(format!("track word {word:?}")),
        }
    }
    Ok((ahead, behind))
}

/// Parses `rev-parse --is-bare-repository --absolute-git-dir`: a `true`/`false` line, then the
/// git directory's path bytes verbatim (a path may hold a newline or non-UTF-8 bytes), without the
/// one newline git ends its output with.
fn parse_bare_answer(bytes: &[u8]) -> Result<(bool, OsString), String> {
    let newline = bytes
        .iter()
        .position(|byte| *byte == b'\n')
        .ok_or_else(|| "no git directory line".to_owned())?;
    let (first, rest) = (&bytes[..newline], &bytes[newline + 1..]);
    let bare = match first {
        b"true" => true,
        b"false" => false,
        other => {
            return Err(format!(
                "first line {:?}, not true or false",
                String::from_utf8_lossy(other)
            ));
        }
    };
    let dir = rest.strip_suffix(b"\n").unwrap_or(rest);
    if dir.is_empty() {
        return Err("an empty git directory line".to_owned());
    }
    Ok((bare, OsStr::from_bytes(dir).to_owned()))
}

/// Parses a `true`/`false` line.
fn parse_bool_line(bytes: &[u8]) -> Result<bool, String> {
    match String::from_utf8_lossy(bytes).trim_end() {
        "true" => Ok(true),
        "false" => Ok(false),
        other => Err(format!("{other:?}, not true or false")),
    }
}

/// Parses one full object id on a line.
fn parse_oid_line(bytes: &[u8]) -> Result<Oid, String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.trim_end();
    Oid::parse(line).ok_or_else(|| format!("{line:?} is not a full id"))
}

/// Parses `config -z --get-regexp` output: `key\nvalue\0` records; the driver name is the key
/// between `filter.` and its last dot.
fn parse_filter_names(bytes: &[u8]) -> Result<Vec<String>, String> {
    let mut names = BTreeSet::new();
    for record in bytes
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let key = record.split(|byte| *byte == b'\n').next().unwrap_or(record);
        let key = std::str::from_utf8(key).map_err(|error| format!("non-UTF-8 key: {error}"))?;
        let name = key
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
            .map(|(name, _)| name)
            .ok_or_else(|| format!("key {key:?} is not filter.<name>.<key>"))?;
        names.insert(name.to_owned());
    }
    Ok(names.into_iter().collect())
}

/// Parses `status --porcelain=v2 -z`: `1`/`2` entries are changed (a `2` carries one more
/// NUL-terminated path), `u` conflicted, `?` untracked; `!` and `#` lines are not counted.
fn parse_status(bytes: &[u8]) -> Result<StatusCounts, String> {
    let mut counts = StatusCounts {
        changed: 0,
        untracked: 0,
        conflicted: 0,
    };
    let fields = bytes.strip_suffix(b"\0").unwrap_or(bytes);
    if fields.is_empty() {
        return Ok(counts);
    }
    let mut fields = fields.split(|byte| *byte == 0);
    while let Some(field) = fields.next() {
        match field.first() {
            Some(b'1') => counts.changed += 1,
            Some(b'2') => {
                counts.changed += 1;
                if fields.next().is_none() {
                    return Err("a rename entry without its original path".to_owned());
                }
            }
            Some(b'u') => counts.conflicted += 1,
            Some(b'?') => counts.untracked += 1,
            Some(b'!' | b'#') => {}
            _ => {
                return Err(format!(
                    "status entry {}",
                    briefly(&String::from_utf8_lossy(field))
                ));
            }
        }
    }
    Ok(counts)
}

/// Parses `reflog show --format=%H%x00%gs`: newest first, one `<oid>\0<subject>` per line.
fn parse_reflog(bytes: &[u8]) -> Result<Vec<ReflogEntry>, String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (oid, subject) = line
                .split_once('\0')
                .ok_or_else(|| format!("reflog line without a separator: {}", briefly(line)))?;
            let oid = Oid::parse(oid).ok_or_else(|| format!("{oid:?} is not a full id"))?;
            Ok(ReflogEntry {
                oid,
                subject: subject.to_owned(),
            })
        })
        .collect()
}

/// Parses `--raw --no-abbrev --no-renames -z` output (`diff` or `log`): each header
/// `:<modes> <src> <dst> <status>` is followed by one path. Empty fields between commits are
/// skipped.
fn parse_raw(bytes: &[u8]) -> Result<Vec<RawChange>, String> {
    let mut changes = Vec::new();
    let mut fields = bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty());
    while let Some(header) = fields.next() {
        let header = String::from_utf8_lossy(header);
        let parts: Vec<&str> = header.trim_start_matches(':').split(' ').collect();
        let [_, _, _, dst, status] = parts.as_slice() else {
            return Err(format!("raw header {}", briefly(&header)));
        };
        if status.starts_with('R') || status.starts_with('C') {
            return Err(format!(
                "a rename or copy entry ({status}) despite --no-renames"
            ));
        }
        let dst = Oid::parse(dst).ok_or_else(|| format!("raw blob {dst:?} is not a full id"))?;
        let path = fields
            .next()
            .ok_or_else(|| "a raw header without its path".to_owned())?;
        changes.push((path.to_vec(), dst));
    }
    Ok(changes)
}

/// Parses `diff --shortstat`: empty is no change; otherwise the insertion and deletion counts
/// (either may be absent).
fn parse_shortstat(bytes: &[u8]) -> Result<(u32, u32), String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.trim();
    if line.is_empty() {
        return Ok((0, 0));
    }
    let (mut added, mut removed) = (0, 0);
    for part in line.split(", ") {
        let (count, word) = part
            .split_once(' ')
            .ok_or_else(|| format!("shortstat part {part:?}"))?;
        let count: u32 = count
            .parse()
            .map_err(|_| format!("shortstat count {count:?}"))?;
        if word.starts_with("insertion") {
            added = count;
        } else if word.starts_with("deletion") {
            removed = count;
        } else if !word.starts_with("file") {
            return Err(format!("shortstat part {part:?}"));
        }
    }
    Ok((added, removed))
}

/// Parses `rev-list --left-right --count`: `<left>\t<right>`.
fn parse_left_right(bytes: &[u8]) -> Result<(u32, u32), String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.trim_end();
    let (left, right) = line
        .split_once('\t')
        .ok_or_else(|| format!("{line:?} is not two tab-separated counts"))?;
    let parse = |count: &str| count.parse::<u32>().map_err(|_| format!("count {count:?}"));
    Ok((parse(left)?, parse(right)?))
}

/// Parses `log -1 --format=%s%x00%cI`: the subject's bytes (decoded lossily, control characters
/// kept: the renderer mints them inert), a NUL, and the strict ISO 8601 committer date, ended by
/// one newline. The date is after the last NUL, so a subject can hold anything but a newline.
fn parse_last_commit(bytes: &[u8]) -> Result<(String, Timestamp), String> {
    let record = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    let separator = record.iter().rposition(|byte| *byte == 0).ok_or_else(|| {
        format!(
            "no subject/date separator: {}",
            briefly(&String::from_utf8_lossy(record))
        )
    })?;
    let (subject, date) = (&record[..separator], &record[separator + 1..]);
    let date = std::str::from_utf8(date).map_err(|error| format!("non-UTF-8 date: {error}"))?;
    let at =
        parse_strict_iso(date).ok_or_else(|| format!("date {date:?} is not strict ISO 8601"))?;
    Ok((String::from_utf8_lossy(subject).into_owned(), at))
}

/// git's strict ISO 8601 (`%cI`): `YYYY-MM-DDTHH:MM:SS` then `Z` or `±HH:MM`, as UTC
/// milliseconds.
fn parse_strict_iso(text: &str) -> Option<Timestamp> {
    let digits = |part: &str, width: usize| -> Option<i64> {
        (part.len() == width && part.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    };
    let (date, rest) = text.split_once('T')?;
    let (clock, offset_seconds) = if let Some(clock) = rest.strip_suffix('Z') {
        (clock, 0)
    } else {
        let split = rest.len().checked_sub(6)?;
        let (clock, zone) = (rest.get(..split)?, rest.get(split..)?);
        let sign = match zone.as_bytes().first() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return None,
        };
        let (hours, minutes) = zone.get(1..)?.split_once(':')?;
        let (hours, minutes) = (digits(hours, 2)?, digits(minutes, 2)?);
        (clock, sign * (hours * 3_600 + minutes * 60))
    };
    let mut date_parts = date.split('-');
    let year = digits(date_parts.next()?, 4)?;
    let month = digits(date_parts.next()?, 2)?;
    let day = digits(date_parts.next()?, 2)?;
    let mut clock_parts = clock.split(':');
    let hour = digits(clock_parts.next()?, 2)?;
    let minute = digits(clock_parts.next()?, 2)?;
    let second = digits(clock_parts.next()?, 2)?;
    let valid = date_parts.next().is_none()
        && clock_parts.next().is_none()
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second <= 60;
    if !valid {
        return None;
    }
    let local = ((days_from_civil(year, month, day) * 24 + hour) * 60 + minute) * 60 + second;
    Some(Timestamp::new((local - offset_seconds) * 1_000))
}

/// Parses `git version`: `git version <major>.<minor>…` (a vendor suffix is ignored).
fn parse_version(bytes: &[u8]) -> Result<GitVersion, String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text.trim_end();
    let number = line
        .strip_prefix("git version ")
        .ok_or_else(|| format!("{line:?} does not start `git version `"))?;
    let mut parts = number.split(|ch: char| !ch.is_ascii_digit());
    let mut next = || {
        parts
            .next()
            .and_then(|part| part.parse::<u32>().ok())
            .ok_or_else(|| format!("version {number:?}"))
    };
    Ok(GitVersion {
        major: next()?,
        minor: next()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";
    const B: &str = "93932dde3da6d4780ab5c2f11fae6023ad1aefe8";

    fn oid(text: &str) -> Oid {
        match Oid::parse(text) {
            Some(oid) => oid,
            None => panic!("{text} is a full id"),
        }
    }

    /// Recorded from git 2.56.0: the main checkout, a detached worktree, a branch worktree, and a
    /// locked worktree whose folder was deleted (listed without `prunable`).
    #[test]
    fn worktree_list_records_parse_with_their_flags() {
        type Shape<'a> = (&'a str, Option<&'a str>, bool, bool, bool, bool);
        let bytes = format!(
            "worktree /r/repo\0HEAD {A}\0branch refs/heads/main\0\0\
             worktree /r/wt-det\0HEAD {A}\0detached\0\0\
             worktree /r/wt-feat\0HEAD {A}\0branch refs/heads/feat\0\0\
             worktree /r/wt-lk\0HEAD {A}\0branch refs/heads/lk\0locked a b\0\0\
             worktree /r/hub.git\0bare\0\0\
             worktree /r/gone\0HEAD {A}\0detached\0prunable gitdir file points to non-existent location\0\0"
        );
        let entries = parse_worktree_list(bytes.as_bytes());
        let Ok(entries) = entries else {
            panic!("parses: {entries:?}");
        };
        let shape: Vec<Shape<'_>> = entries
            .iter()
            .map(|entry| {
                (
                    entry.path.to_str().unwrap_or_default(),
                    entry.branch.as_ref().map(BranchName::as_str),
                    entry.head.is_some(),
                    entry.bare,
                    entry.locked,
                    entry.prunable,
                )
            })
            .collect();
        assert_eq!(
            shape,
            vec![
                ("/r/repo", Some("main"), true, false, false, false),
                ("/r/wt-det", None, true, false, false, false),
                ("/r/wt-feat", Some("feat"), true, false, false, false),
                ("/r/wt-lk", Some("lk"), true, false, true, false),
                ("/r/hub.git", None, false, true, false, false),
                ("/r/gone", None, true, false, false, true),
            ]
        );
    }

    #[test]
    fn a_worktree_path_with_a_newline_and_non_utf8_bytes_survives_verbatim() {
        let mut bytes = b"worktree /r/odd\nname\xff\0HEAD ".to_vec();
        bytes.extend_from_slice(A.as_bytes());
        bytes.extend_from_slice(b"\0detached\0\0");
        let entries = parse_worktree_list(&bytes);
        let Ok(entries) = entries else {
            panic!("parses: {entries:?}");
        };
        assert_eq!(
            entries
                .first()
                .map(|entry| entry.path.as_os_str().as_bytes()),
            Some(b"/r/odd\nname\xff".as_slice())
        );
    }

    #[test]
    fn a_short_head_is_refused_rather_than_kept() {
        assert!(parse_worktree_list(b"worktree /r\0HEAD a2cc1a3\0\0").is_err());
    }

    #[test]
    fn for_each_ref_rows_keep_upstream_track_and_symref() {
        let bytes = format!(
            "refs/heads/feat\0{B}\0refs/remotes/origin/feat\0[ahead 1, behind 2]\0\n\
             refs/heads/main\0{A}\0\0\0\n\
             refs/remotes/origin/HEAD\0{A}\0\0\0refs/remotes/origin/main\n"
        );
        let rows = parse_for_each_ref(bytes.as_bytes());
        let Ok(rows) = rows else {
            panic!("parses: {rows:?}");
        };
        assert_eq!(rows.len(), 3);
        assert_eq!(
            rows.first()
                .and_then(|row| row.upstream.as_ref())
                .map(RefName::as_str),
            Some("refs/remotes/origin/feat")
        );
        assert_eq!(
            rows.first().map(|row| parse_track(&row.track)),
            Some(Ok((1, 2)))
        );
        assert_eq!(
            rows.get(2)
                .and_then(|row| row.symref.as_ref())
                .map(RefName::as_str),
            Some("refs/remotes/origin/main")
        );
    }

    #[test]
    fn track_spellings_parse_and_gone_does_not() {
        assert_eq!(parse_track(""), Ok((0, 0)));
        assert_eq!(parse_track("[ahead 3]"), Ok((3, 0)));
        assert_eq!(parse_track("[behind 4]"), Ok((0, 4)));
        assert!(parse_track("[gone]").is_err());
    }

    fn tracked(refname: &str, upstream: &str, track: &str) -> RefRow {
        RefRow {
            upstream: (!upstream.is_empty()).then(|| RefName::new(upstream.to_owned())),
            track: track.to_owned(),
            ..row(refname, A, "")
        }
    }

    #[test]
    fn a_gone_upstream_is_read_from_its_track_and_nothing_else_says_gone() {
        let at = ElapsedMillis::new(1);
        let shallow = GitAnswer::known(false, at);
        let rows = [
            tracked("refs/heads/pruned", "refs/remotes/origin/pruned", "[gone]"),
            tracked("refs/heads/moved", "refs/remotes/origin/moved", "[gone]"),
            row("refs/remotes/backup/moved", A, ""),
            tracked("refs/heads/kept", "refs/remotes/origin/kept", ""),
            row("refs/remotes/origin/kept", A, ""),
            tracked("refs/heads/alone", "", ""),
        ];
        let facts = branch_facts(&rows, &shallow, at);
        let gone = |name: &str| {
            facts
                .get(&BranchName::new(name.to_owned()))
                .map(|facts| (facts.upstream_gone, facts.pushed.len()))
        };
        assert_eq!(gone("pruned"), Some((true, 0)), "single-remote prune");
        assert_eq!(
            gone("moved"),
            Some((true, 1)),
            "origin gone while backup holds the branch"
        );
        assert_eq!(gone("kept"), Some((false, 1)), "no prune: nothing gone");
        assert_eq!(gone("alone"), Some((false, 0)), "no upstream: never gone");
    }

    #[test]
    fn a_last_commit_record_keeps_its_subject_bytes_and_reads_its_date_as_utc() {
        assert_eq!(
            parse_last_commit(b"fix the thing\x002023-11-14T23:13:20+01:00\n"),
            Ok((
                "fix the thing".to_owned(),
                Timestamp::new(1_700_000_000_000)
            ))
        );
        assert_eq!(
            parse_last_commit(b"bell\x07 esc\x1b[2J \xff\x002023-11-14T22:13:20Z\n"),
            Ok((
                "bell\u{7} esc\u{1b}[2J \u{fffd}".to_owned(),
                Timestamp::new(1_700_000_000_000)
            )),
            "control characters kept, non-UTF-8 decoded lossily"
        );
        assert_eq!(
            parse_strict_iso("1970-01-01T00:00:00-05:30"),
            Some(Timestamp::new(19_800_000))
        );
        assert_eq!(
            parse_strict_iso("1969-12-31T23:59:59Z"),
            Some(Timestamp::new(-1_000))
        );
        assert_eq!(
            parse_last_commit(b"a\0b\x002023-11-14T22:13:20Z\n").map(|(subject, _)| subject),
            Ok("a\0b".to_owned()),
            "the date is after the last NUL"
        );
        for bad in [
            b"no separator\n".as_slice(),
            b"s\x002023-11-14 22:13:20 +0100\n",
            b"s\x002023-11-14T22:13:20\n",
            b"s\x002023-13-14T22:13:20Z\n",
            b"s\x002023-11-14T22:13:20+0100\n",
            b"s\x00\n",
        ] {
            assert!(
                parse_last_commit(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn filter_names_come_from_keys_including_spaced_subsections() {
        let names =
            parse_filter_names(b"filter.x.clean\ncat\0filter.a b.process\ny\0filter.x.process\0");
        assert_eq!(names, Ok(vec!["a b".to_owned(), "x".to_owned()]));
    }

    #[test]
    fn status_counts_changed_untracked_and_conflicted() {
        let bytes = format!(
            "1 .M N... 100644 100644 100644 {A} {A} a\0\
             2 R. N... 100644 100644 100644 {A} {A} R100 new\0old\0\
             u UU N... 100644 100644 100644 100644 {A} {A} {A} c\0\
             ? u\0? v\0! ignored\0"
        );
        assert_eq!(
            parse_status(bytes.as_bytes()),
            Ok(StatusCounts {
                changed: 2,
                untracked: 2,
                conflicted: 1
            })
        );
        assert_eq!(
            parse_status(b""),
            Ok(StatusCounts {
                changed: 0,
                untracked: 0,
                conflicted: 0
            })
        );
    }

    #[test]
    fn reflog_lines_are_newest_first_with_subjects() {
        let bytes = format!("{B}\0commit: own\n{A}\0branch: Created from HEAD\n");
        let entries = parse_reflog(bytes.as_bytes());
        assert_eq!(
            entries,
            Ok(vec![
                ReflogEntry {
                    oid: oid(B),
                    subject: "commit: own".to_owned()
                },
                ReflogEntry {
                    oid: oid(A),
                    subject: "branch: Created from HEAD".to_owned()
                },
            ])
        );
    }

    #[test]
    fn own_work_subjects_are_commits_picks_reverts_and_true_merges_only() {
        for own in [
            "commit: x",
            "commit (amend): x",
            "commit (merge): x",
            "cherry-pick: x",
            "revert: x",
            "merge topic: Merge made by the 'ort' strategy.",
        ] {
            assert!(records_own_work(own), "{own}");
        }
        for not_own in [
            "merge topic: Fast-forward",
            "branch: Reset to main",
            "reset: moving to HEAD~1",
            "pull: Fast-forward",
            "rebase (finish): refs/heads/x onto y",
        ] {
            assert!(!records_own_work(not_own), "{not_own}");
        }
    }

    /// Recorded from git 2.56.0: a modification and an addition; `log` output separates commits
    /// with an extra empty field.
    #[test]
    fn raw_entries_pair_each_path_with_its_new_blob() {
        let zero = "0".repeat(40);
        let bytes = format!(
            ":100644 100644 {A} {B} M\0a\0:000000 100644 {zero} {B} A\0x\0\0:100644 000000 {A} {zero} D\0gone\0"
        );
        assert_eq!(
            parse_raw(bytes.as_bytes()),
            Ok(vec![
                (b"a".to_vec(), oid(B)),
                (b"x".to_vec(), oid(B)),
                (b"gone".to_vec(), oid(&zero)),
            ])
        );
        assert!(parse_raw(format!(":100644 100644 {A} {B} R100\0a\0b\0").as_bytes()).is_err());
    }

    #[test]
    fn shortstat_spellings_parse() {
        assert_eq!(
            parse_shortstat(b" 2 files changed, 2 insertions(+), 1 deletion(-)\n"),
            Ok((2, 1))
        );
        assert_eq!(
            parse_shortstat(b" 1 file changed, 1 deletion(-)\n"),
            Ok((0, 1))
        );
        assert_eq!(
            parse_shortstat(b" 1 file changed, 4 insertions(+)\n"),
            Ok((4, 0))
        );
        assert_eq!(parse_shortstat(b""), Ok((0, 0)));
    }

    #[test]
    fn version_and_counts_parse() {
        assert_eq!(
            parse_version(b"git version 2.56.0\n"),
            Ok(GitVersion {
                major: 2,
                minor: 56
            })
        );
        assert_eq!(
            parse_version(b"git version 2.39.5 (Apple Git-154)\n"),
            Ok(GitVersion {
                major: 2,
                minor: 39
            })
        );
        assert_eq!(parse_left_right(b"2\t1\n"), Ok((2, 1)));
        assert_eq!(parse_bool_line(b"false\n"), Ok(false));
    }

    #[test]
    fn the_child_environment_keeps_only_the_allowlist_and_adds_the_guards() {
        let env = ChildEnv::from_parent([
            (OsString::from("PATH"), OsString::from("/bin")),
            (OsString::from("GIT_DIR"), OsString::from("/elsewhere")),
            (OsString::from("GIT_TRACE"), OsString::from("/tmp/trace")),
            (OsString::from("GIT_NO_LAZY_FETCH"), OsString::from("0")),
            (OsString::from("SECRET"), OsString::from("x")),
        ]);
        let names: Vec<&OsStr> = env
            .vars()
            .iter()
            .map(|(name, _)| name.as_os_str())
            .collect();
        assert_eq!(
            names,
            [
                "PATH",
                "GIT_NO_LAZY_FETCH",
                "GIT_GRAFT_FILE",
                "GIT_TRACE2",
                "GIT_TRACE2_EVENT",
                "GIT_TRACE2_PERF"
            ]
        );
        assert!(
            env.vars()
                .iter()
                .any(|(name, value)| name == "GIT_NO_LAZY_FETCH" && value == "1")
        );
    }

    fn row(refname: &str, oid_text: &str, symref: &str) -> RefRow {
        RefRow {
            refname: RefName::new(refname.to_owned()),
            oid: oid(oid_text),
            upstream: None,
            track: String::new(),
            symref: (!symref.is_empty()).then(|| RefName::new(symref.to_owned())),
        }
    }

    #[test]
    fn base_selection_prefers_origin_head_local_then_remote_then_main_then_master() {
        let origin_head = row("refs/remotes/origin/HEAD", A, "refs/remotes/origin/trunk");
        let remote_trunk = row("refs/remotes/origin/trunk", A, "");
        let local_trunk = row("refs/heads/trunk", B, "");
        let main = row("refs/heads/main", B, "");
        let master = row("refs/heads/master", B, "");

        let pick = |rows: &[RefRow]| {
            select_base(rows).map(|base| (base.name.as_str().to_owned(), base.source))
        };
        assert_eq!(
            pick(&[
                origin_head.clone(),
                remote_trunk.clone(),
                local_trunk,
                main.clone()
            ]),
            Some(("trunk".to_owned(), BaseSource::OriginHeadLocal))
        );
        assert_eq!(
            pick(&[origin_head, remote_trunk, main.clone()]),
            Some(("origin/trunk".to_owned(), BaseSource::OriginHeadRemote))
        );
        assert_eq!(
            pick(&[main, master.clone()]),
            Some(("main".to_owned(), BaseSource::Main))
        );
        assert_eq!(
            pick(&[master]),
            Some(("master".to_owned(), BaseSource::Master))
        );
        assert_eq!(pick(&[row("refs/heads/other", A, "")]), None);
    }

    fn remotes(names: &[&str]) -> Vec<RemoteName> {
        names
            .iter()
            .map(|name| RemoteName::new((*name).to_owned()))
            .collect()
    }

    #[test]
    fn name_facts_read_local_and_every_configured_remote_but_symbolic_ones_sorted_with_the_base() {
        let rows = [
            row("refs/heads/main", A, ""),
            row("refs/heads/fix/1", B, ""),
            row("refs/remotes/zeta/fix/1", B, ""),
            row("refs/remotes/origin/fix/1", B, ""),
            row("refs/remotes/origin/HEAD", A, "refs/remotes/origin/main"),
            row("refs/remotes/origin/main", A, ""),
            row("refs/remotes/up/other/fix/1", B, ""),
            row("refs/remotes/gone/fix/1", B, ""),
        ];
        let configured = remotes(&["zeta", "origin", "up"]);
        let facts = name_facts_from_rows("fix/1", &rows, &configured);
        assert!(facts.local);
        assert_eq!(facts.remotes, remotes(&["origin", "zeta"]));
        assert_eq!(
            facts.base.map(|base| base.name),
            Some(BranchName::new("main".to_owned()))
        );
        assert_eq!(facts.from_commit, None);

        let head = name_facts_from_rows("HEAD", &rows, &configured);
        assert!(!head.local);
        assert!(
            head.remotes.is_empty(),
            "origin/HEAD is symbolic: {:?}",
            head.remotes
        );
        let absent = name_facts_from_rows("b", &rows, &configured);
        assert!(!absent.local && absent.remotes.is_empty());
    }

    #[test]
    fn a_remote_whose_name_holds_a_slash_is_matched_whole() {
        let rows = [
            row("refs/heads/main", A, ""),
            row("refs/remotes/team/origin/b", B, ""),
            row("refs/remotes/origin/nested/b", B, ""),
        ];
        let facts = name_facts_from_rows("b", &rows, &remotes(&["origin", "team/origin"]));
        assert!(!facts.local);
        assert_eq!(facts.remotes, remotes(&["team/origin"]));

        // An ordinary remote's nested branch is that branch, never another remote's `b`.
        let nested = name_facts_from_rows("nested/b", &rows, &remotes(&["origin", "team/origin"]));
        assert_eq!(nested.remotes, remotes(&["origin"]));
        // `team`'s `origin/b` and `team/origin`'s `b` are the same ref, each under its own name.
        let both = remotes(&["team", "team/origin"]);
        assert_eq!(
            name_facts_from_rows("origin/b", &rows, &both).remotes,
            remotes(&["team"])
        );
        assert_eq!(
            name_facts_from_rows("b", &rows, &both).remotes,
            remotes(&["team/origin"])
        );
        // Without its remote configured the ref names nothing to track.
        assert_eq!(
            name_facts_from_rows("b", &rows, &remotes(&["origin"])).remotes,
            Vec::new()
        );
    }

    /// A runner answering `reflog` with `reflog` and `merge-base --is-ancestor` with `ancestor`
    /// (an exit code), recording nothing else; any other call fails loudly.
    struct Reflogged {
        reflog: CallOutcome,
        ancestor: Option<i32>,
    }

    impl GitRunner for Reflogged {
        fn run(&self, call: &GitCall, _timeout: Duration) -> CallOutcome {
            let argv: Vec<String> = call
                .argv()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            if argv.iter().any(|arg| arg == "reflog") {
                return self.reflog.clone();
            }
            if argv.iter().any(|arg| arg == "merge-base") {
                return CallOutcome::Exited {
                    code: self.ancestor,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                };
            }
            panic!("own_work asked an unexpected call: {argv:?}")
        }
    }

    fn reflog(entries: &[(&str, &str)]) -> CallOutcome {
        let mut stdout = Vec::new();
        for (oid, subject) in entries {
            stdout.extend_from_slice(format!("{oid}\0{subject}\n").as_bytes());
        }
        CallOutcome::Exited {
            code: Some(0),
            stdout,
            stderr: Vec::new(),
        }
    }

    fn own_work_of(reflog: CallOutcome, ancestor: Option<i32>) -> GitAnswer<OwnWork> {
        WorktreeProbe::new(Reflogged { reflog, ancestor }, ChildEnv::from_parent([])).own_work(
            Path::new("/r/wt"),
            &BranchName::new("feat".to_owned()),
            &oid(A),
            LaneBudget::unbounded(),
            ElapsedMillis::new(0),
        )
    }

    fn found(answer: &GitAnswer<OwnWork>) -> &str {
        match answer {
            GitAnswer::Unknown(failure) => &failure.found,
            other => panic!("expected Unknown, got {other:?}"),
        }
    }

    const CREATED: &str = "branch: Created from main";
    const C: &str = "c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3c3";

    #[test]
    fn own_work_is_read_from_the_reflog_alone_and_fails_closed() {
        // (a) the call failed.
        let failed = own_work_of(
            CallOutcome::Exited {
                code: Some(128),
                stdout: Vec::new(),
                stderr: b"fatal: no reflog".to_vec(),
            },
            None,
        );
        assert!(matches!(failed, GitAnswer::Unknown(_)), "{failed:?}");
        // (b) no entries.
        assert_eq!(
            found(&own_work_of(reflog(&[]), None)),
            "the branch has no reflog"
        );
        // (c) the newest entry is not the tip.
        assert_eq!(
            found(&own_work_of(
                reflog(&[(B, "commit: x"), (A, CREATED)]),
                None
            )),
            "the ref moved while agentlemancer looked"
        );
        // (d) no creation record.
        assert_eq!(
            found(&own_work_of(
                reflog(&[(A, "commit: x"), (B, "reset: moving")]),
                None
            )),
            "no creation record in the reflog (expired or never written)"
        );
        // (e) still at the commit it was created from.
        assert_eq!(
            own_work_of(reflog(&[(A, CREATED)]), None),
            GitAnswer::known(OwnWork::Nothing, ElapsedMillis::new(0))
        );
        // (f) moved since creation with no record of its own work.
        assert_eq!(
            found(&own_work_of(
                reflog(&[(A, "pull: fast-forward"), (B, CREATED)]),
                None
            )),
            "the tip moved since creation with no record of the branch's own work"
        );
        // (g) the newest own work, in the tip, out of it, or unreadable.
        let worked = reflog(&[(A, "reset: moving to A"), (C, "commit: mine"), (B, CREATED)]);
        assert_eq!(
            own_work_of(worked.clone(), Some(0)),
            GitAnswer::known(OwnWork::Recorded { newest: oid(C) }, ElapsedMillis::new(0))
        );
        assert_eq!(
            found(&own_work_of(worked.clone(), Some(1))),
            "the branch's newest own work is not in its tip"
        );
        assert!(matches!(
            own_work_of(worked, Some(128)),
            GitAnswer::Unknown(_)
        ));
    }

    #[test]
    fn a_folder_that_cannot_be_read_or_is_not_there_asks_git_nothing() {
        struct Untouchable;
        impl GitRunner for Untouchable {
            fn run(&self, call: &GitCall, _timeout: Duration) -> CallOutcome {
                panic!("no git call may run: {:?}", call.argv())
            }
        }
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        };
        let file = dir.path().join("a-file");
        if let Err(error) = std::fs::write(&file, b"x") {
            panic!("{error}");
        }
        let probe = WorktreeProbe::new(Untouchable, ChildEnv::from_parent([]));
        let repos = crate::repo_probe::RepoProbe::at(PathBuf::from("/nonexistent/git"));
        for (folder, gone) in [(dir.path().join("missing"), true), (file, false)] {
            let facts = observe_removal(&probe, &repos, &folder, ElapsedMillis::new(0));
            match (&facts.folder, gone) {
                (
                    GitAnswer::Known {
                        value: FolderPresence::Gone,
                        ..
                    },
                    true,
                )
                | (GitAnswer::Unknown(_), false) => {}
                (other, _) => panic!("{folder:?}: {other:?}"),
            }
            assert_eq!(
                facts.repo,
                agentlemancer_core::worktree_remove::RepoReading::NotAsked
            );
            assert!(facts.listed.is_err());
            assert_eq!(facts.own_work, GitAnswer::NotAsked);
        }
    }

    #[test]
    fn a_repository_probe_that_errors_is_unread_never_not_a_worktree() {
        struct Untouchable;
        impl GitRunner for Untouchable {
            fn run(&self, call: &GitCall, _timeout: Duration) -> CallOutcome {
                panic!("no listing may run: {:?}", call.argv())
            }
        }
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        };
        let probe = WorktreeProbe::new(Untouchable, ChildEnv::from_parent([]));
        let repos = crate::repo_probe::RepoProbe::at(dir.path().join("no-such-git"));
        let facts = observe_removal(&probe, &repos, dir.path(), ElapsedMillis::new(0));
        assert!(
            matches!(
                facts.repo,
                agentlemancer_core::worktree_remove::RepoReading::Unread { .. }
            ),
            "{:?}",
            facts.repo
        );
        assert!(facts.listed.is_err());
    }

    #[test]
    fn a_symlink_and_its_target_share_one_physical_form_and_a_gone_folder_keeps_one() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        };
        let real = match std::fs::canonicalize(dir.path()) {
            Ok(real) => real.join("real"),
            Err(error) => panic!("{error}"),
        };
        if let Err(error) = std::fs::create_dir(&real) {
            panic!("{error}");
        }
        let link = dir.path().join("link");
        if let Err(error) = std::os::unix::fs::symlink(&real, &link) {
            panic!("{error}");
        }
        assert_eq!(
            physical_folder(&real),
            PhysicalFolder::Resolved(real.clone())
        );
        assert_eq!(
            physical_folder(&link),
            PhysicalFolder::Resolved(real.clone())
        );
        assert_eq!(
            physical_folder(&link.join("gone").join("deeper")),
            PhysicalFolder::Resolved(real.join("gone").join("deeper"))
        );
        assert!(matches!(
            physical_folder(&link.join("gone").join("..").join("x")),
            PhysicalFolder::Unresolved { .. }
        ));
        assert_eq!(
            physical_folder(Path::new("relative/path")),
            PhysicalFolder::Unresolved {
                found: "the recorded folder is relative".to_owned()
            }
        );
        assert_eq!(
            physical_folder(Path::new("")),
            PhysicalFolder::Unresolved {
                found: "no folder was recorded".to_owned()
            }
        );
    }

    #[test]
    fn a_component_that_is_a_file_or_cannot_be_searched_is_unresolved_never_elsewhere() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir: {error}"),
        };
        let file = dir.path().join("a-file");
        if let Err(error) = std::fs::write(&file, b"x") {
            panic!("{error}");
        }
        assert!(matches!(
            physical_folder(&file.join("inside")),
            PhysicalFolder::Unresolved { .. }
        ));
        let locked = dir.path().join("locked");
        if let Err(error) = std::fs::create_dir(&locked) {
            panic!("{error}");
        }
        let none = std::fs::Permissions::from_mode(0o000);
        if let Err(error) = std::fs::set_permissions(&locked, none) {
            panic!("{error}");
        }
        // A privileged runner can search a mode-0 folder: then there is nothing to refuse.
        let denied = std::fs::symlink_metadata(locked.join("x"))
            .is_err_and(|error| error.kind() == std::io::ErrorKind::PermissionDenied);
        if denied {
            assert!(matches!(
                physical_folder(&locked.join("child")),
                PhysicalFolder::Unresolved { .. }
            ));
        }
        if let Err(error) =
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755))
        {
            panic!("{error}");
        }
    }
}
