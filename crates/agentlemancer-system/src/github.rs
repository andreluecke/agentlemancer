//! The `gh` adapter (`ADR-0034`): one read-only GraphQL call per GitHub push
//! repository, through the user's own `gh`, classified into a closed set of answers.
//!
//! A concrete adapter, not a port (R11): the stand-in executable a test writes is the test
//! seam, and every decision on the answer is pure core code (`agentlemancer_core::github`).
//!
//! - **The argv** (R12): `gh api graphql --hostname <host> -f query=… -f owner=… -f name=…
//!   -f b<i>=…`, `<host>` the push repository's own GitHub host — `github.com` or a configured
//!   Enterprise host (`ADR-0048`). The query is built from fixed tokens and indices only; every
//!   foreign value (the owner, the name, each pushed branch) travels as a `-f` raw-string
//!   variable — never `-F`, which reads `@file` arguments, and never on stdin
//!   (`run_with_timeout` offers none).
//! - **The child environment** is an input ([`ChildEnv`], R27): production inherits the user's
//!   (gh needs its `HOME`, keyring session, token variables and proxy settings) minus the
//!   variables that would change what gh asks or prints; tests pass an exact one rooted in their
//!   own temporary directory.
//! - **The outcome is classified, never shown** (`ADR-0034`'s table): gh's stderr is matched
//!   against fixed patterns and dropped; only the class reaches a value. A partial answer (exit 1
//!   with data) is used per connection.
//! - **`gentle doctor`'s one other call** is [`GhCli::version`]: `gh --version`, which is answered
//!   locally and never reaches GitHub (R18).

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::{InertText, Timestamp};
use agentlemancer_core::git_facts::{BranchName, Oid};
use agentlemancer_core::github::{
    BranchConnections, Checks, Connection, ConnectionSource, GH_CALL_TIMEOUT_MILLIS, GhCall,
    GhUnknown, GithubRepo, LatestReview, MergeFields, Mergeable, PR_CANDIDATES_PER_BRANCH,
    PrCandidate, PrNumber, PrState, QueueEntryState, RateLimit, ReadConnection, RepoAnswer,
    RepoNameWithOwner, ReviewDecision, ReviewFields, ReviewThread, RollupState, group_checks,
};
use serde_json::Value;

use crate::{find_on_path, run_with_timeout};

/// The program [`GhCli::on_path`] runs, found through `PATH` when the call starts.
pub const GH_BIN: &str = "gh";

/// Variables removed from the user's environment before gh starts: each would change what gh
/// asks, where, or how it prints (debug output, another host or repository, a pager, a forced
/// terminal).
pub const USER_ENV_REMOVED: [&str; 7] = [
    "GH_DEBUG",
    "DEBUG",
    "GH_HOST",
    "GH_REPO",
    "GH_PAGER",
    "PAGER",
    "GH_FORCE_TTY",
];

/// Settings every gh child gets, in either environment: no prompt, no update check (which would
/// write gh's own state), no spinner, no colour.
pub const GH_SETTINGS: [(&str, &str); 5] = [
    ("GH_PROMPT_DISABLED", "1"),
    ("GH_NO_UPDATE_NOTIFIER", "1"),
    ("GH_SPINNER_DISABLED", "1"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
];

/// The environment a gh child runs with (R27, step0 F-6).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChildEnv {
    /// Production only: this process's environment minus [`USER_ENV_REMOVED`], plus
    /// [`GH_SETTINGS`].
    User,
    /// Exactly these variables, plus [`GH_SETTINGS`]; nothing inherited. Every test passes one,
    /// rooted in its own temporary directory, with no `GH_*`/`GITHUB_*` credential.
    Exact(Vec<(OsString, OsString)>),
}

/// What `<gh> --version` said, for `gentle doctor`'s `gh:` row: a local question only — `--version`
/// never contacts GitHub (R18).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhVersion {
    /// It ran and exited 0.
    Found {
        /// The program that ran: a bare name resolved through the child's `PATH`, else the
        /// program path as given.
        path: PathBuf,
        /// The first line of its stdout, minted inert (`ADR-0026`).
        first_line: InertText,
    },
    /// No such program (spawn "not found").
    NotInstalled,
    /// It could not run to a clean exit: a non-zero exit, a signal or the timeout (`exit: None`).
    /// Its stdout and stderr are not kept.
    Failed {
        /// Its exit code, when it exited.
        exit: Option<i32>,
    },
}

/// The user's `gh`, asked one read-only GraphQL question per call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhCli {
    program: PathBuf,
    timeout: Duration,
    env: ChildEnv,
}

impl GhCli {
    /// Production: `gh` resolved through `PATH` when each call starts, the user's environment
    /// ([`ChildEnv::User`]), and the [`GH_CALL_TIMEOUT_MILLIS`] bound.
    #[must_use]
    pub fn on_path() -> Self {
        Self::new(
            PathBuf::from(GH_BIN),
            Duration::from_millis(GH_CALL_TIMEOUT_MILLIS),
            ChildEnv::User,
        )
    }

    /// Exactly this program, bound, and environment (tests: a stand-in and
    /// [`ChildEnv::Exact`]).
    #[must_use]
    pub fn new(program: PathBuf, timeout: Duration, env: ChildEnv) -> Self {
        Self {
            program,
            timeout,
            env,
        }
    }

    /// One call: the pull requests whose head is each of `branches` (R44's pushed names, in this
    /// order) on `repo` and on its parent, with their last commit's checks, and the call's
    /// rate-limit reading. The process group is killed at the timeout.
    ///
    /// Classified as `ADR-0034` says: a bare program name no non-empty `PATH` entry holds, or
    /// spawn "not found" → [`GhUnknown::NotInstalled`]; the timeout → [`GhUnknown::TimedOut`];
    /// exit 4 → [`GhUnknown::NotLoggedIn`]; exit 0 or 1 with
    /// a `data` object on stdout → the answer, per connection (exit 1 is partial: a connection
    /// an error path names, or that is missing, carries `error`; a repository `NOT_FOUND` →
    /// [`GhUnknown::RepositoryNotFound`]); exit 1 without data → stderr's class
    /// ([`GhUnknown::TokenRefused`], [`GhUnknown::RateLimited`], [`GhUnknown::Unreachable`]);
    /// anything else → [`GhUnknown::Failed`]. A `data` object not in the asked shape is
    /// [`GhUnknown::NotUnderstood`].
    #[must_use]
    pub fn pull_requests(&self, repo: &GithubRepo, branches: &[BranchName]) -> GhCall {
        let Some(program) = self.resolved_program() else {
            return GhCall::Unknown(GhUnknown::NotInstalled);
        };
        let mut command = self.command(&program, repo, branches);
        match run_with_timeout(&mut command, self.timeout) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                GhCall::Unknown(GhUnknown::NotInstalled)
            }
            Err(_) => GhCall::Unknown(GhUnknown::Failed { exit: None }),
            Ok(None) => GhCall::Unknown(GhUnknown::TimedOut {
                after_millis: u64::try_from(self.timeout.as_millis()).unwrap_or(u64::MAX),
            }),
            Ok(Some(output)) => classify(
                output.status.code(),
                &output.stdout,
                &output.stderr,
                branches,
            ),
        }
    }

    /// `<program> --version`, with the same program, environment and bound as every other call:
    /// what `gentle doctor` reports about the `gh` the lane would run. Never asks GitHub anything
    /// (R18). A bare program name no non-empty `PATH` entry holds is [`GhVersion::NotInstalled`].
    #[must_use]
    pub fn version(&self) -> GhVersion {
        let Some(program) = self.resolved_program() else {
            return GhVersion::NotInstalled;
        };
        let mut command = self.base_command(&program);
        command.arg("--version");
        match run_with_timeout(&mut command, self.timeout) {
            Err(error) if error.kind() == ErrorKind::NotFound => GhVersion::NotInstalled,
            Err(_) | Ok(None) => GhVersion::Failed { exit: None },
            Ok(Some(output)) if output.status.success() => GhVersion::Found {
                path: program,
                first_line: InertText::from_untrusted(
                    String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .next()
                        .unwrap_or_default(),
                ),
            },
            Ok(Some(output)) => GhVersion::Failed {
                exit: output.status.code(),
            },
        }
    }

    /// The program a call runs, and `gentle doctor` reports: a bare name (one plain component)
    /// is the first executable file of that name in the child's `PATH` (the user's own, or the
    /// exact environment's), found by [`crate::find_on_path`], which never searches an empty
    /// entry (the current directory), or `None` when no entry holds one. Any other spelling is
    /// the program as given.
    ///
    /// The call then spawns this path, never the bare name: the OS's own `PATH` search would
    /// read an empty entry as the current directory and could run a `gh` planted there.
    fn resolved_program(&self) -> Option<PathBuf> {
        let mut components = self.program.components();
        let bare = matches!(
            (components.next(), components.next()),
            (Some(Component::Normal(_)), None)
        );
        if !bare {
            return Some(self.program.clone());
        }
        let path = match &self.env {
            ChildEnv::User => std::env::var_os("PATH"),
            ChildEnv::Exact(vars) => vars
                .iter()
                .rev()
                .find(|(name, _)| name == "PATH")
                .map(|(_, value)| value.clone()),
        };
        path.and_then(|path| find_on_path(&path, &self.program).ok())
    }

    /// The command [`Self::pull_requests`] runs: `program` (resolved), the environment, the argv.
    fn command(&self, program: &Path, repo: &GithubRepo, branches: &[BranchName]) -> Command {
        let mut command = self.base_command(program);
        command.args(pull_requests_argv(repo, branches));
        command
    }

    /// `program` (resolved) with every call's environment ([`ChildEnv`], then [`GH_SETTINGS`]),
    /// no argv.
    fn base_command(&self, program: &Path) -> Command {
        let mut command = Command::new(program);
        match &self.env {
            ChildEnv::User => {
                for name in USER_ENV_REMOVED {
                    command.env_remove(name);
                }
            }
            ChildEnv::Exact(vars) => {
                command.env_clear();
                command.envs(vars.iter().map(|(name, value)| (name, value)));
            }
        }
        command.envs(GH_SETTINGS);
        command
    }
}

/// The argv after the program: `api graphql --hostname <repo's host>`, then only `-f` pairs.
/// The explicit host is the only thing that routes the call: `GH_HOST` is never passed on.
#[must_use]
pub fn pull_requests_argv(repo: &GithubRepo, branches: &[BranchName]) -> Vec<OsString> {
    let mut argv: Vec<OsString> = ["api", "graphql", "--hostname", repo.host.as_str()]
        .into_iter()
        .map(OsString::from)
        .collect();
    let mut field = |key: &str, value: &str| {
        argv.push(OsString::from("-f"));
        argv.push(OsString::from(format!("{key}={value}")));
    };
    field("query", &pull_requests_query(branches.len()));
    field("owner", &repo.owner);
    field("name", &repo.name);
    for (index, branch) in branches.iter().enumerate() {
        field(&format!("b{index}"), branch.as_str());
    }
    argv
}

/// The selection every `pullRequests` connection makes (the counts form as measured,
/// plus `createdAt` and the head repository's canonical name), and the review and merge
/// fields the worktree cells read (`ADR-0035`).
const PRS_FRAGMENT: &str = "fragment prs on PullRequestConnection {\n  totalCount\n  nodes { \
number state isDraft url createdAt mergedAt headRefName\n    headRepository { nameWithOwner }\n    \
reviewDecision isInMergeQueue mergeable\n    mergeQueueEntry { state } autoMergeRequest { \
enabledAt }\n    latestReviews(first: 100) { totalCount nodes { state } }\n    \
reviewThreads(first: 100) { totalCount nodes { isResolved } }\n    \
commits(last: 1) { nodes { commit { oid statusCheckRollup { state\n      contexts(first: 0) { \
totalCount checkRunCount checkRunCountsByState { state count }\n                           \
statusContextCount statusContextCountsByState { state count } } } } } } }\n}\n";

/// The read-only query for `branch_count` branches: aliases `b<i>` on the repository and `p<i>`
/// on its parent, each asking for the newest [`PR_CANDIDATES_PER_BRANCH`] pull requests whose
/// head is the variable `$b<i>`, in any state. Built from fixed tokens and indices only.
#[must_use]
pub fn pull_requests_query(branch_count: usize) -> String {
    let arguments = format!(
        "first: {PR_CANDIDATES_PER_BRANCH}, states: [OPEN, CLOSED, MERGED], \
         orderBy: {{field: CREATED_AT, direction: DESC}}"
    );
    let mut variables = String::from("$owner: String!, $name: String!");
    let mut own = String::new();
    let mut parent = String::new();
    for index in 0..branch_count {
        let _ = write!(variables, ", $b{index}: String!");
        let _ = writeln!(
            own,
            "    b{index}: pullRequests(headRefName: $b{index}, {arguments}) {{ ...prs }}"
        );
        let _ = writeln!(
            parent,
            "      p{index}: pullRequests(headRefName: $b{index}, {arguments}) {{ ...prs }}"
        );
    }
    format!(
        "query({variables}) {{\n  rateLimit {{ cost remaining limit resetAt }}\n  \
         repository(owner: $owner, name: $name) {{\n    nameWithOwner isFork\n{own}    \
         parent {{ nameWithOwner\n{parent}    }}\n  }}\n}}\n{PRS_FRAGMENT}"
    )
}

/// `gh`'s exit, stdout and stderr → the call's answer.
fn classify(code: Option<i32>, stdout: &[u8], stderr: &[u8], branches: &[BranchName]) -> GhCall {
    match code {
        Some(4) => GhCall::Unknown(GhUnknown::NotLoggedIn),
        Some(0) => answer(stdout, branches).unwrap_or(GhCall::Unknown(GhUnknown::NotUnderstood)),
        Some(1) => answer(stdout, branches).unwrap_or_else(|| {
            GhCall::Unknown(stderr_class(stderr).unwrap_or(GhUnknown::Failed { exit: code }))
        }),
        Some(_) | None => GhCall::Unknown(GhUnknown::Failed { exit: code }),
    }
}

/// The class gh's stderr names, by fixed patterns; the text itself is dropped.
fn stderr_class(stderr: &[u8]) -> Option<GhUnknown> {
    let text = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let names = |patterns: &[&str]| patterns.iter().any(|pattern| text.contains(pattern));
    if names(&["http 401", "bad credentials"]) {
        Some(GhUnknown::TokenRefused)
    } else if names(&["rate limit"]) {
        Some(GhUnknown::RateLimited { resume_at: None })
    } else if names(&[
        "dial tcp",
        "proxyconnect",
        "no such host",
        "connection refused",
        "network is unreachable",
        "tls handshake",
        "context deadline exceeded",
        "i/o timeout",
    ]) {
        Some(GhUnknown::Unreachable)
    } else {
        None
    }
}

/// `None` when stdout carries no `data` object (the caller falls back to stderr or the exit);
/// otherwise the answer, or [`GhUnknown::NotUnderstood`] when `data` is not the asked shape.
fn answer(stdout: &[u8], branches: &[BranchName]) -> Option<GhCall> {
    let value: Value = serde_json::from_slice(stdout).ok()?;
    let data = value.get("data").filter(|data| data.is_object())?;
    let errors = match value.get("errors") {
        None | Some(Value::Null) => Some(ErrorPaths::default()),
        Some(Value::Array(errors)) => Some(ErrorPaths::read(errors)),
        Some(_) => None,
    };
    Some(
        errors
            .and_then(|errors| repo_answer(data, &errors, branches))
            .unwrap_or(GhCall::Unknown(GhUnknown::NotUnderstood)),
    )
}

/// Whether an answer as a whole can be trusted, as its errors say.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Whole {
    /// No error names the answer as a whole.
    #[default]
    Trusted,
    /// An error with no path, or a path naming the repository itself or a part of it no alias
    /// covers: nothing in the answer is trusted.
    Untrusted,
    /// `NOT_FOUND` on the repository.
    RepositoryNotFound,
}

/// Which parts of an answer GitHub's `errors[].path` entries name.
#[derive(Debug, Default)]
struct ErrorPaths {
    /// The answer as a whole.
    whole: Whole,
    /// A `RATE_LIMITED` error.
    rate_limited: bool,
    /// `repository.parent` itself.
    parent_all: bool,
    /// The `b<i>` aliases named.
    own: Vec<usize>,
    /// The `p<i>` aliases named.
    parent: Vec<usize>,
}

impl ErrorPaths {
    fn read(errors: &[Value]) -> Self {
        let mut paths = Self::default();
        for error in errors {
            let kind = error.get("type").and_then(Value::as_str);
            if kind == Some("RATE_LIMITED") {
                paths.rate_limited = true;
            }
            let Some(path) = error.get("path").and_then(Value::as_array) else {
                paths.distrust();
                continue;
            };
            let segments: Vec<&str> = path
                .iter()
                .map(|part| part.as_str().unwrap_or(""))
                .collect();
            match segments.as_slice() {
                ["rateLimit", ..] => {}
                ["repository"] if kind == Some("NOT_FOUND") => {
                    paths.whole = Whole::RepositoryNotFound;
                }
                ["repository", "parent"] => paths.parent_all = true,
                ["repository", "parent", alias, ..] => match alias_index(alias, 'p') {
                    Some(index) => paths.parent.push(index),
                    None => paths.parent_all = true,
                },
                ["repository", alias, ..] => match alias_index(alias, 'b') {
                    Some(index) => paths.own.push(index),
                    None => paths.distrust(),
                },
                _ => paths.distrust(),
            }
        }
        paths
    }

    /// Nothing in the answer is trusted (a repository `NOT_FOUND` stays the stronger reading).
    fn distrust(&mut self) {
        if self.whole == Whole::Trusted {
            self.whole = Whole::Untrusted;
        }
    }

    /// Whether every connection is to be read as errored.
    fn everything(&self) -> bool {
        match self.whole {
            Whole::Trusted => false,
            Whole::Untrusted | Whole::RepositoryNotFound => true,
        }
    }
}

/// `b3` → 3 for `prefix` `'b'`.
fn alias_index(alias: &str, prefix: char) -> Option<usize> {
    alias.strip_prefix(prefix)?.parse().ok()
}

/// The `data` object → the call's answer; `None` when it is not the asked shape.
fn repo_answer(data: &Value, errors: &ErrorPaths, branches: &[BranchName]) -> Option<GhCall> {
    let rate = match data.get("rateLimit") {
        None | Some(Value::Null) => None,
        Some(value) => Some(rate_limit(value)?),
    };
    if errors.rate_limited {
        return Some(GhCall::Unknown(GhUnknown::RateLimited {
            resume_at: rate.map(|rate| rate.reset_at),
        }));
    }
    let repository = match data.get("repository") {
        None | Some(Value::Null) => {
            return Some(GhCall::Unknown(match errors.whole {
                Whole::RepositoryNotFound => GhUnknown::RepositoryNotFound,
                Whole::Trusted | Whole::Untrusted => GhUnknown::AliasError,
            }));
        }
        Some(repository) => repository,
    };
    let name_with_owner = repository.get("nameWithOwner")?.as_str()?;
    let is_fork = repository.get("isFork")?.as_bool()?;
    let parent = match repository.get("parent") {
        None | Some(Value::Null) => None,
        Some(parent) if parent.is_object() => Some(parent),
        Some(_) => return None,
    };
    let mut answered = Vec::with_capacity(branches.len());
    for (index, pushed) in branches.iter().enumerate() {
        let own = if errors.everything() || errors.own.contains(&index) {
            Connection::errored(ConnectionSource::Push)
        } else {
            connection(repository.get(format!("b{index}")), ConnectionSource::Push)?
        };
        let parent_errored =
            errors.everything() || errors.parent_all || errors.parent.contains(&index);
        let parent = match parent {
            Some(_) if parent_errored => Some(Connection::errored(ConnectionSource::Parent)),
            Some(parent) => Some(connection(
                parent.get(format!("p{index}")),
                ConnectionSource::Parent,
            )?),
            // A fork whose parent did not come back is a needed connection GitHub left out.
            None if is_fork || parent_errored => {
                Some(Connection::errored(ConnectionSource::Parent))
            }
            None => None,
        };
        answered.push(BranchConnections {
            pushed: pushed.clone(),
            own,
            parent,
        });
    }
    Some(GhCall::Answered(RepoAnswer {
        repository: RepoNameWithOwner::new(name_with_owner.to_owned()),
        branches: answered,
        rate,
    }))
}

/// `rateLimit { cost remaining limit resetAt }`.
fn rate_limit(value: &Value) -> Option<RateLimit> {
    Some(RateLimit {
        cost: count(value.get("cost")?)?,
        remaining: count(value.get("remaining")?)?,
        limit: count(value.get("limit")?)?,
        reset_at: Timestamp::parse_utc(value.get("resetAt")?.as_str()?)?,
    })
}

/// One alias's connection; a missing or null alias is one GitHub left out.
fn connection(value: Option<&Value>, source: ConnectionSource) -> Option<Connection> {
    let value = match value {
        None | Some(Value::Null) => return Some(Connection::errored(source)),
        Some(value) => value,
    };
    let nodes = value
        .get("nodes")?
        .as_array()?
        .iter()
        .map(candidate)
        .collect::<Option<Vec<_>>>()?;
    Some(Connection {
        source,
        total: count(value.get("totalCount")?)?,
        nodes,
        error: false,
    })
}

/// One `pullRequests` node.
fn candidate(node: &Value) -> Option<PrCandidate> {
    let state = match node.get("state")?.as_str()? {
        "OPEN" => PrState::Open,
        "CLOSED" => PrState::Closed,
        "MERGED" => PrState::Merged {
            at: Timestamp::parse_utc(node.get("mergedAt")?.as_str()?)?,
        },
        _ => return None,
    };
    let head_repository = match node.get("headRepository")? {
        Value::Null => None,
        repository => Some(RepoNameWithOwner::new(
            repository.get("nameWithOwner")?.as_str()?.to_owned(),
        )),
    };
    let (head_oid, checks) = match node.get("commits")?.get("nodes")?.as_array()?.first() {
        None => (None, Checks::NotRead),
        Some(last) => {
            let commit = last.get("commit")?;
            (
                Some(Oid::parse(commit.get("oid")?.as_str()?)?),
                rollup(commit.get("statusCheckRollup")?)?,
            )
        }
    };
    Some(PrCandidate {
        number: PrNumber::new(node.get("number")?.as_u64()?),
        state,
        draft: node.get("isDraft")?.as_bool()?,
        url: InertText::from_untrusted(node.get("url")?.as_str()?),
        created_at: Timestamp::parse_utc(node.get("createdAt")?.as_str()?)?,
        head_ref: BranchName::new(node.get("headRefName")?.as_str()?.to_owned()),
        head_repository,
        head_oid,
        checks,
        review: review_fields(node)
            .map(|fields| fields.state())
            .ok_or(GhUnknown::NotUnderstood),
        merge: merge_fields(node)
            .map(|fields| fields.progress())
            .ok_or(GhUnknown::NotUnderstood),
    })
}

/// A field present but not in the asked shape.
struct Malformed;

/// `value` read by `read`, or `Ok(None)` for an explicit `null`; [`Malformed`] when `read` fails.
fn nullable<T>(
    value: &Value,
    read: impl FnOnce(&Value) -> Option<T>,
) -> Result<Option<T>, Malformed> {
    if value.is_null() {
        Ok(None)
    } else {
        read(value).map(Some).ok_or(Malformed)
    }
}

/// One review connection `{ totalCount nodes { … } }`, each node read by `node`.
fn read_connection<T>(
    value: &Value,
    node: impl Fn(&Value) -> Option<T>,
) -> Option<ReadConnection<T>> {
    Some(ReadConnection {
        total: count(value.get("totalCount")?)?,
        nodes: value
            .get("nodes")?
            .as_array()?
            .iter()
            .map(node)
            .collect::<Option<Vec<_>>>()?,
    })
}

/// A node's `reviewDecision`, `latestReviews` and `reviewThreads`: `None` when one is
/// absent or malformed; an explicit `null` decision is "no decision", an explicit `null`
/// connection is incomplete.
fn review_fields(node: &Value) -> Option<ReviewFields> {
    Some(ReviewFields {
        decision: nullable(node.get("reviewDecision")?, |decision| {
            decision.as_str().map(ReviewDecision::parse)
        })
        .ok()?,
        latest_reviews: nullable(node.get("latestReviews")?, |reviews| {
            read_connection(reviews, |review| {
                review.get("state")?.as_str().map(LatestReview::parse)
            })
        })
        .ok()?,
        threads: nullable(node.get("reviewThreads")?, |threads| {
            read_connection(threads, |thread| {
                thread
                    .get("isResolved")?
                    .as_bool()
                    .map(ReviewThread::from_resolved)
            })
        })
        .ok()?,
    })
}

/// A node's `isInMergeQueue`, `mergeQueueEntry`, `autoMergeRequest` and `mergeable`:
/// `None` when one is absent or malformed; each `null` reads its nothing value.
fn merge_fields(node: &Value) -> Option<MergeFields> {
    Some(MergeFields {
        in_merge_queue: nullable(node.get("isInMergeQueue")?, Value::as_bool)
            .ok()?
            .unwrap_or(false),
        queue_entry: nullable(node.get("mergeQueueEntry")?, |entry| {
            entry.get("state")?.as_str().map(QueueEntryState::parse)
        })
        .ok()?,
        // A request is read only when its selected `enabledAt` is there and spelled as GitHub
        // spells it (a date-time string, or `null`): `{}`, a number or a string that is not a
        // date-time is not understood, never a known auto-merge (s2-facts F-2, final F-5).
        auto_merge: nullable(node.get("autoMergeRequest")?, |request| {
            let enabled_at = request.as_object()?.get("enabledAt")?;
            (enabled_at.is_null() || enabled_at.as_str().and_then(Timestamp::parse_utc).is_some())
                .then_some(())
        })
        .ok()?
        .is_some(),
        mergeable: nullable(node.get("mergeable")?, |mergeable| {
            mergeable.as_str().map(Mergeable::parse)
        })
        .ok()?
        .unwrap_or(Mergeable::Unknown),
    })
}

/// `statusCheckRollup`: `null` is "no checks"; otherwise GitHub's state and grouped counts.
fn rollup(value: &Value) -> Option<Checks> {
    if value.is_null() {
        return Some(Checks::None);
    }
    let contexts = value.get("contexts")?;
    let mut buckets = Vec::new();
    for list in ["checkRunCountsByState", "statusContextCountsByState"] {
        for bucket in contexts.get(list)?.as_array()? {
            buckets.push((
                bucket.get("state")?.as_str()?.to_owned(),
                count(bucket.get("count")?)?,
            ));
        }
    }
    Some(Checks::Rollup {
        state: RollupState::parse(value.get("state")?.as_str()?),
        counts: group_checks(count(contexts.get("totalCount")?)?, &buckets),
    })
}

/// A JSON count that fits a `u32`.
fn count(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Set only in a child [`in_a_folder_holding_a_planted_gh`] re-runs a test in: the folder
    /// holding the `gh` the child's `PATH` names after its empty entry.
    const INSTALLED_FOLDER_VAR: &str = "AGENTLEMANCER_GH_TEST_INSTALLED";

    fn plant_executable(path: &Path) {
        agentlemancer_testkit::write_executable(path, "#!/bin/sh\nexit 0\n")
            .unwrap_or_else(|error| panic!("{error}"));
    }

    /// In the outer test process: re-runs `test` in a child of this test binary whose current
    /// folder holds a planted `gh` and whose `PATH` is an empty entry (POSIX: the current
    /// folder) followed by another folder holding a `gh`; asserts the child passed and returns
    /// `None`. In the child: returns that other folder. This process's own current folder and
    /// `PATH` never change under the other tests.
    fn in_a_folder_holding_a_planted_gh(test: &str) -> Option<PathBuf> {
        if let Some(installed) = std::env::var_os(INSTALLED_FOLDER_VAR) {
            return Some(PathBuf::from(installed));
        }
        let planted =
            tempfile::TempDir::new().unwrap_or_else(|error| panic!("a planted folder: {error}"));
        let installed =
            tempfile::TempDir::new().unwrap_or_else(|error| panic!("an installed folder: {error}"));
        plant_executable(&planted.path().join(GH_BIN));
        plant_executable(&installed.path().join(GH_BIN));
        let mut path = OsString::from(":");
        path.push(installed.path());
        let within = module_path!()
            .split_once("::")
            .map_or(module_path!(), |(_, rest)| rest);
        let output = Command::new(
            std::env::current_exe().unwrap_or_else(|error| panic!("this test binary: {error}")),
        )
        .current_dir(planted.path())
        .env("PATH", path)
        .env(INSTALLED_FOLDER_VAR, installed.path())
        .args(["--exact", &format!("{within}::{test}"), "--test-threads=1"])
        .output()
        .unwrap_or_else(|error| panic!("the child: {error}"));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{test}, in a folder holding a planted gh:\n{stdout}\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        None
    }

    #[test]
    fn a_bare_gh_is_never_resolved_from_an_empty_path_entry() {
        let Some(installed) = in_a_folder_holding_a_planted_gh(
            "a_bare_gh_is_never_resolved_from_an_empty_path_entry",
        ) else {
            return;
        };
        assert!(
            crate::is_executable_file(Path::new(GH_BIN)),
            "the current folder holds the planted gh"
        );
        let cli = |path: &OsString| {
            GhCli::new(
                PathBuf::from(GH_BIN),
                Duration::from_millis(GH_CALL_TIMEOUT_MILLIS),
                ChildEnv::Exact(vec![(OsString::from("PATH"), path.clone())]),
            )
        };
        for leading in [":", "::"] {
            let mut path = OsString::from(leading);
            path.push(&installed);
            assert_eq!(
                cli(&path).resolved_program(),
                Some(installed.join(GH_BIN)),
                "PATH {path:?}: the empty entry (the current folder) is skipped, never searched"
            );
        }
        // Only empty entries: nothing resolves, so nothing is spawned and gh is not installed,
        // although the current folder holds one.
        for path in ["", ":", "::"].map(OsString::from) {
            assert_eq!(cli(&path).resolved_program(), None, "PATH {path:?}");
            assert_eq!(
                cli(&path).version(),
                GhVersion::NotInstalled,
                "PATH {path:?}"
            );
        }
    }

    #[test]
    fn github_date_times_read_as_utc_milliseconds() {
        assert_eq!(
            Timestamp::parse_utc("1970-01-01T00:00:00Z"),
            Some(Timestamp::new(0))
        );
        assert_eq!(
            Timestamp::parse_utc("2023-11-14T22:13:20Z"),
            Some(Timestamp::new(1_700_000_000_000))
        );
        assert_eq!(
            Timestamp::parse_utc("2000-02-29T00:00:01.5Z"),
            Some(Timestamp::new(951_782_401_500))
        );
        for bad in [
            "2023-11-14 22:13:20Z",
            "2023-11-14T22:13:20",
            "2023-13-14T22:13:20Z",
            "2023-11-14T22:13:20+01:00",
            "23-11-14T22:13:20Z",
            "2023-11-14T22:13:20.x1Z",
        ] {
            assert_eq!(Timestamp::parse_utc(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_user_environment_drops_gh_steering_variables_and_adds_the_settings() {
        let Some(installed) = in_a_folder_holding_a_planted_gh(
            "the_user_environment_drops_gh_steering_variables_and_adds_the_settings",
        ) else {
            return;
        };
        let cli = GhCli::on_path();
        let Some(program) = cli.resolved_program() else {
            panic!("the child's PATH holds a gh");
        };
        let command = cli.command(
            &program,
            &GithubRepo {
                host: agentlemancer_core::github::GithubHost::github_com(),
                owner: "o".to_owned(),
                name: "n".to_owned(),
            },
            &[],
        );
        let envs: Vec<(String, Option<String>)> = command
            .get_envs()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        // slice5-r3 F-3: the oracle is the specified list, spelled here, never the adapter's own
        // tables; and nothing else is set or removed.
        let mut expected: Vec<(String, Option<String>)> = [
            "GH_DEBUG",
            "DEBUG",
            "GH_HOST",
            "GH_REPO",
            "GH_PAGER",
            "PAGER",
            "GH_FORCE_TTY",
        ]
        .into_iter()
        .map(|name| (name.to_owned(), None))
        .chain(
            [
                ("GH_PROMPT_DISABLED", "1"),
                ("GH_NO_UPDATE_NOTIFIER", "1"),
                ("GH_SPINNER_DISABLED", "1"),
                ("NO_COLOR", "1"),
                ("CLICOLOR", "0"),
            ]
            .into_iter()
            .map(|(name, value)| (name.to_owned(), Some(value.to_owned()))),
        )
        .collect();
        expected.sort();
        let mut actual = envs.clone();
        actual.sort();
        assert_eq!(actual, expected);
        assert!(
            !envs
                .iter()
                .any(|(name, _)| name == "GH_TOKEN" || name == "GITHUB_TOKEN" || name == "HOME"),
            "the user's credentials and home are inherited, not overridden: {envs:?}"
        );
        assert_eq!(
            command.get_program(),
            installed.join(GH_BIN).as_os_str(),
            "the resolved absolute path runs, never the bare name or the current folder's gh"
        );
    }
}
