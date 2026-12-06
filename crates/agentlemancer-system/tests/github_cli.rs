//! Arc 16 slice 5 (`ADR-0034`): the `gh` adapter against a stand-in `gh`.
//!
//! Hermetic (R27): every `GhCli` here runs a stand-in executable written into the test's
//! own `TempDir`, with `ChildEnv::Exact` — `PATH` naming only the stand-in's directory and
//! `/usr/bin:/bin`, and `HOME`, every `XDG_*`, `GH_CONFIG_DIR` and `PI_CODING_AGENT_DIR` inside
//! the `TempDir`; no `GH_*`/`GITHUB_*` credential. The stand-in appends its argv to a log and
//! answers from files the scenario wrote: stdout, stderr and an exit code. Never the network,
//! never a real `gh`, never a token. The one timeout case blocks the stand-in on a FIFO nobody
//! writes, with the adapter's bound at 100 ms; no test sleeps.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::{InertText, Timestamp};
use agentlemancer_core::git_facts::{BranchName, Oid};
use agentlemancer_core::github::{
    CheckCounts, Checks, ConnectionSource, GhCall, GhUnknown, GithubHost, GithubRepo,
    MergeProgress, PrFacts, PrState, RateLimit, RepoAnswer, ReviewState, RollupState,
};
use agentlemancer_system::github::{ChildEnv, GhCli, GhVersion};
use serde_json::{Value, json};
use tempfile::TempDir;

fn ok<T, E: std::fmt::Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what}: {error:?}"),
    }
}

const REPO_OWNER: &str = "contributor";
const REPO_NAME: &str = "project";
const PUSH_REPO: &str = "contributor/project";
const PARENT_REPO: &str = "upstream/project";
const HEAD: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

/// gh's measured "not logged in" stderr.
const NOT_LOGGED_IN: &str = "To get started with GitHub CLI, please run:  gh auth login\n\
Alternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n";

/// One call of `cli` for `names` on the test repository.
fn ask(cli: &GhCli, names: &[&str]) -> GhCall {
    cli.pull_requests(&repo(), &branches(names))
}

/// A stand-in `gh` in its own temp dir.
struct StandIn {
    dir: TempDir,
}

impl StandIn {
    fn new() -> Self {
        let dir = ok(TempDir::new(), "a temp dir");
        let root = dir.path();
        ok(std::fs::create_dir_all(root.join("bin")), "bin");
        for sub in ["home", "home/.config", "gh-config"] {
            ok(std::fs::create_dir_all(root.join(sub)), sub);
        }
        let script = format!(
            "#!/bin/sh\n\
             dir='{root}'\n\
             printf '%s\\0' \"$@\" >> \"$dir/argv.log\"\n\
             printf '\\036' >> \"$dir/argv.log\"\n\
             env > \"$dir/env.txt\"\n\
             if [ -p \"$dir/fifo\" ]; then read -r _ < \"$dir/fifo\"; fi\n\
             cat \"$dir/stdout\"\n\
             cat \"$dir/stderr\" >&2\n\
             exit \"$(cat \"$dir/exit\")\"\n",
            root = root.display()
        );
        // Written by `agentlemancer_testkit`'s one writer: no descriptor of this test binary ever
        // holds the script open for writing, so no fork can make its exec fail with `ETXTBSY`.
        let program = root.join("bin/gh");
        ok(
            agentlemancer_testkit::write_executable(&program, &script),
            "the stand-in",
        );
        let stand_in = Self { dir };
        stand_in.answers("", "", 0);
        stand_in
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn program(&self) -> PathBuf {
        self.root().join("bin/gh")
    }

    /// The scenario: what the stand-in prints and how it exits.
    fn answers(&self, stdout: &str, stderr: &str, exit: i32) {
        ok(std::fs::write(self.root().join("stdout"), stdout), "stdout");
        ok(std::fs::write(self.root().join("stderr"), stderr), "stderr");
        ok(
            std::fs::write(self.root().join("exit"), exit.to_string()),
            "exit",
        );
    }

    fn answers_json(&self, value: &Value, exit: i32) {
        self.answers(&value.to_string(), "", exit);
    }

    /// The exact environment every test's child gets: nothing from this process.
    fn env(&self) -> Vec<(OsString, OsString)> {
        Self::env_at(self.root())
    }

    fn cli(&self) -> GhCli {
        self.cli_with(Duration::from_secs(10))
    }

    fn cli_with(&self, timeout: Duration) -> GhCli {
        GhCli::new(self.program(), timeout, ChildEnv::Exact(self.env()))
    }

    /// Every argv the stand-in was started with, in order.
    fn calls(&self) -> Vec<Vec<String>> {
        let log = std::fs::read(self.root().join("argv.log")).unwrap_or_default();
        log.split(|byte| *byte == 0x1e)
            .filter(|record| !record.is_empty())
            .map(|record| {
                record
                    .split(|byte| *byte == 0)
                    .filter(|arg| !arg.is_empty())
                    .map(|arg| String::from_utf8_lossy(arg).into_owned())
                    .collect()
            })
            .collect()
    }

    /// The environment the stand-in last ran with, as `env` printed it.
    fn child_env(&self) -> String {
        ok(
            std::fs::read_to_string(self.root().join("env.txt")),
            "the stand-in's environment dump",
        )
    }
}

fn repo() -> GithubRepo {
    GithubRepo {
        host: GithubHost::github_com(),
        owner: REPO_OWNER.to_owned(),
        name: REPO_NAME.to_owned(),
    }
}

fn branches(names: &[&str]) -> Vec<BranchName> {
    names
        .iter()
        .map(|name| BranchName::new((*name).to_owned()))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The answers, in the measured shape plus `createdAt`, the head
// repository and the parent.

fn rollup(state: &str, total: u32, runs: &[(&str, u32)], contexts: &[(&str, u32)]) -> Value {
    let counts = |list: &[(&str, u32)]| -> Value {
        list.iter()
            .map(|(state, count)| json!({"state": state, "count": count}))
            .collect()
    };
    json!({
        "state": state,
        "contexts": {
            "totalCount": total,
            "checkRunCount": runs.iter().map(|(_, count)| count).sum::<u32>(),
            "checkRunCountsByState": counts(runs),
            "statusContextCount": contexts.iter().map(|(_, count)| count).sum::<u32>(),
            "statusContextCountsByState": counts(contexts),
        }
    })
}

#[derive(Clone)]
struct Node {
    number: u64,
    state: &'static str,
    draft: bool,
    created: &'static str,
    merged: Option<&'static str>,
    head: &'static str,
    head_repo: Option<&'static str>,
    rollup: Value,
    /// The review and merge fields (`ADR-0035`), each present unless removed: no review
    /// rule, no review, no thread, not queued, no auto-merge, mergeable.
    progress: serde_json::Map<String, Value>,
}

fn node(number: u64, created: &'static str, head: &'static str, head_repo: &'static str) -> Node {
    let progress = json!({
        "reviewDecision": null,
        "isInMergeQueue": false,
        "mergeable": "MERGEABLE",
        "mergeQueueEntry": null,
        "autoMergeRequest": null,
        "latestReviews": {"totalCount": 0, "nodes": []},
        "reviewThreads": {"totalCount": 0, "nodes": []},
    });
    Node {
        number,
        state: "OPEN",
        draft: false,
        created,
        merged: None,
        head,
        head_repo: Some(head_repo),
        rollup: Value::Null,
        progress: progress.as_object().cloned().unwrap_or_default(),
    }
}

impl Node {
    fn json(&self) -> Value {
        let mut node = json!({
            "number": self.number,
            "state": self.state,
            "isDraft": self.draft,
            "url": format!("https://github.com/{PUSH_REPO}/pull/{}", self.number),
            "createdAt": self.created,
            "mergedAt": self.merged,
            "headRefName": self.head,
            "headRepository": self.head_repo.map(|name| json!({"nameWithOwner": name})),
            "commits": {"nodes": [{"commit": {"oid": HEAD, "statusCheckRollup": self.rollup}}]},
        });
        if let Some(fields) = node.as_object_mut() {
            fields.extend(self.progress.clone());
        }
        node
    }

    /// Sets one of the review and merge fields.
    fn with(mut self, field: &str, value: Value) -> Self {
        self.progress.insert(field.to_owned(), value);
        self
    }

    /// Leaves one of the review and merge fields out of the node.
    fn without(mut self, field: &str) -> Self {
        self.progress.remove(field);
        self
    }
}

fn connection(total: u32, nodes: &[Node]) -> Value {
    json!({"totalCount": total, "nodes": nodes.iter().map(Node::json).collect::<Vec<_>>()})
}

const RATE: &str =
    r#"{"cost": 1, "remaining": 4911, "limit": 5000, "resetAt": "2026-10-16T09:00:00Z"}"#;

/// `{"data": …}` for one repository: `own[i]` is alias `b<i>`; `parent`, when given, is the
/// parent's name and its `p<i>` connections.
fn repo_body(own: Vec<Value>, parent: Option<Vec<Value>>) -> Value {
    let mut repository = json!({"nameWithOwner": PUSH_REPO, "isFork": parent.is_some()});
    for (index, connection) in own.into_iter().enumerate() {
        repository[format!("b{index}")] = connection;
    }
    repository["parent"] = parent.map_or(Value::Null, |connections| {
        let mut parent = json!({"nameWithOwner": PARENT_REPO});
        for (index, connection) in connections.into_iter().enumerate() {
            parent[format!("p{index}")] = connection;
        }
        parent
    });
    let rate: Value = ok(serde_json::from_str(RATE), "the rate fixture");
    json!({"data": {"rateLimit": rate, "repository": repository}})
}

fn answered(call: GhCall) -> RepoAnswer {
    match call {
        GhCall::Answered(answer) => answer,
        GhCall::Unknown(reason) => panic!("an answer, got Unknown({reason:?})"),
    }
}

fn unknown(call: GhCall) -> GhUnknown {
    match call {
        GhCall::Answered(answer) => panic!("Unknown, got {answer:?}"),
        GhCall::Unknown(reason) => reason,
    }
}

fn only_fact(answer: &RepoAnswer) -> Result<PrFacts, GhUnknown> {
    match answer.facts().as_slice() {
        [(_, facts)] => facts.clone(),
        other => panic!("one branch, got {other:?}"),
    }
}

fn pull_request(facts: Result<PrFacts, GhUnknown>) -> agentlemancer_core::github::PullRequest {
    match facts {
        Ok(PrFacts::PullRequest(pull)) => pull,
        other => panic!("a pull request, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------
// The matrix.

#[test]
fn a_pr_with_checks_is_read_with_its_grouped_counts_commit_and_the_rate() {
    let stand_in = StandIn::new();
    let mut open = node(7, "2026-10-01T10:00:00Z", "feat", PUSH_REPO);
    open.rollup = rollup("SUCCESS", 2, &[("SUCCESS", 1)], &[("SUCCESS", 1)]);
    stand_in.answers_json(&repo_body(vec![connection(1, &[open])], None), 0);

    let answer = answered(ask(&stand_in.cli(), &["feat"]));
    assert_eq!(
        answer.rate,
        Some(RateLimit {
            cost: 1,
            remaining: 4911,
            limit: 5000,
            reset_at: Timestamp::new(1_792_141_200_000),
        })
    );
    let pull = pull_request(only_fact(&answer));
    assert_eq!(pull.number.get(), 7);
    assert_eq!(pull.state, PrState::Open);
    assert_eq!(pull.url, "https://github.com/contributor/project/pull/7");
    assert_eq!(pull.head_oid, Oid::parse(HEAD));
    assert_eq!(
        pull.checks,
        Checks::Rollup {
            state: RollupState::Success,
            counts: CheckCounts {
                passed: 2,
                total: 2,
                ..CheckCounts::default()
            }
        }
    );
}

#[test]
fn no_pr_is_a_complete_empty_connection() {
    let stand_in = StandIn::new();
    stand_in.answers_json(&repo_body(vec![connection(0, &[])], None), 0);
    let answer = answered(ask(&stand_in.cli(), &["feat"]));
    assert_eq!(only_fact(&answer), Ok(PrFacts::NoPullRequest));
}

#[test]
fn a_null_rollup_is_no_checks_never_zero_checks() {
    let stand_in = StandIn::new();
    let open = node(3, "2026-10-01T10:00:00Z", "feat", PUSH_REPO);
    stand_in.answers_json(&repo_body(vec![connection(1, &[open])], None), 0);
    let answer = answered(ask(&stand_in.cli(), &["feat"]));
    assert_eq!(pull_request(only_fact(&answer)).checks, Checks::None);
}

#[test]
fn a_merged_pr_keeps_its_failing_rollup_and_its_merge_time() {
    let stand_in = StandIn::new();
    let mut merged = node(22, "2026-09-10T08:00:00Z", "fix", PUSH_REPO);
    merged.state = "MERGED";
    merged.merged = Some("2026-09-13T20:51:00Z");
    merged.rollup = rollup("FAILURE", 2, &[("FAILURE", 1), ("SUCCESS", 1)], &[]);
    stand_in.answers_json(&repo_body(vec![connection(1, &[merged])], None), 0);
    let answer = answered(ask(&stand_in.cli(), &["fix"]));
    let pull = pull_request(only_fact(&answer));
    assert_eq!(
        pull.state,
        PrState::Merged {
            at: Timestamp::new(1_789_332_660_000)
        }
    );
    assert_eq!(
        pull.checks,
        Checks::Rollup {
            state: RollupState::Failure,
            counts: CheckCounts {
                passed: 1,
                failed: 1,
                total: 2,
                ..CheckCounts::default()
            }
        }
    );
}

#[test]
fn a_partial_answer_marks_only_the_named_alias_and_answers_the_others() {
    let stand_in = StandIn::new();
    let mut body = repo_body(
        vec![
            connection(1, &[node(5, "2026-10-01T10:00:00Z", "one", PUSH_REPO)]),
            Value::Null,
            connection(0, &[]),
        ],
        None,
    );
    body["errors"] = json!([
        {"type": "SOMETHING", "path": ["repository", "b1"], "message": "server text"}
    ]);
    stand_in.answers(&body.to_string(), "gh: server text\n", 1);

    let answer = answered(ask(&stand_in.cli(), &["one", "two", "three"]));
    let facts = answer.facts();
    assert_eq!(facts.len(), 3);
    assert_eq!(
        pull_request(facts[0].1.clone()).number.get(),
        5,
        "{facts:?}"
    );
    assert_eq!(facts[1].1, Err(GhUnknown::AliasError));
    assert_eq!(facts[2].1, Ok(PrFacts::NoPullRequest));
    assert_eq!(facts[1].0, BranchName::new("two".to_owned()));

    // A missing alias is the same as one an error names.
    let mut missing = answer_without_alias();
    missing["errors"] = json!([]);
    stand_in.answers(&missing.to_string(), "", 1);
    let answer = answered(ask(&stand_in.cli(), &["one"]));
    assert_eq!(only_fact(&answer), Err(GhUnknown::AliasError));
}

/// F-1 (slice-5 review): an error path wins over data GitHub returned for the same alias, so a
/// populated but errored connection never becomes a PR or "no PR". Each alias carries a
/// plausible, matching answer here; only the error path can make it Unknown.
#[test]
fn an_errored_alias_is_unknown_even_when_its_connection_came_back_populated() {
    let stand_in = StandIn::new();
    let populated = |number: u64, head: &'static str| {
        connection(1, &[node(number, "2026-10-01T10:00:00Z", head, PUSH_REPO)])
    };

    // The push repository's aliases: `b1` named whole, `b2` through a nested field.
    let mut body = repo_body(
        vec![
            populated(5, "one"),
            populated(6, "two"),
            populated(7, "three"),
        ],
        None,
    );
    body["errors"] = json!([
        {"type": "SOMETHING", "path": ["repository", "b1"], "message": "server text"},
        {"type": "SOMETHING", "path": ["repository", "b2", "nodes", 0, "commits"],
         "message": "server text"}
    ]);
    stand_in.answers(&body.to_string(), "gh: server text\n", 1);
    let answer = answered(ask(&stand_in.cli(), &["one", "two", "three"]));
    let facts = answer.facts();
    assert_eq!(facts.len(), 3, "{facts:?}");
    assert_eq!(pull_request(facts[0].1.clone()).number.get(), 5);
    assert_eq!(facts[1].1, Err(GhUnknown::AliasError), "{facts:?}");
    assert_eq!(facts[2].1, Err(GhUnknown::AliasError), "{facts:?}");

    // The parent's aliases: `p0` named, its sibling `p1` answered; the own connections are
    // complete and empty, so only the parent decides.
    let mut body = repo_body(
        vec![connection(0, &[]), connection(0, &[])],
        Some(vec![populated(8, "one"), populated(9, "two")]),
    );
    body["errors"] = json!([
        {"type": "SOMETHING", "path": ["repository", "parent", "p0"], "message": "server text"}
    ]);
    stand_in.answers(&body.to_string(), "gh: server text\n", 1);
    let answer = answered(ask(&stand_in.cli(), &["one", "two"]));
    let facts = answer.facts();
    assert_eq!(facts[0].1, Err(GhUnknown::AliasError), "{facts:?}");
    assert_eq!(pull_request(facts[1].1.clone()).number.get(), 9);
}

fn answer_without_alias() -> Value {
    repo_body(Vec::new(), None)
}

#[test]
fn a_repository_github_does_not_find_reads_not_found() {
    let stand_in = StandIn::new();
    let rate: Value = ok(serde_json::from_str(RATE), "rate");
    let body = json!({
        "data": {"rateLimit": rate, "repository": null},
        "errors": [{"type": "NOT_FOUND", "path": ["repository"],
                    "message": "Could not resolve to a Repository with the name 'contributor/project'."}]
    });
    stand_in.answers(
        &body.to_string(),
        "gh: Could not resolve to a Repository with the name 'contributor/project'.\n",
        1,
    );
    assert_eq!(
        unknown(ask(&stand_in.cli(), &["feat"])),
        GhUnknown::RepositoryNotFound
    );
}

#[test]
fn a_forks_pr_under_the_same_branch_name_is_filtered_out_and_the_parents_own_pr_is_found() {
    let stand_in = StandIn::new();
    let stranger = node(41, "2026-10-05T10:00:00Z", "main", "stranger/project");
    let ours = node(40, "2026-10-04T10:00:00Z", "main", PUSH_REPO);
    stand_in.answers_json(
        &repo_body(
            vec![connection(0, &[])],
            Some(vec![connection(2, &[stranger, ours])]),
        ),
        0,
    );
    let answer = answered(ask(&stand_in.cli(), &["main"]));
    assert_eq!(pull_request(only_fact(&answer)).number.get(), 40);

    // Only the stranger's: no PR, never the stranger's.
    let stranger = node(41, "2026-10-05T10:00:00Z", "main", "stranger/project");
    stand_in.answers_json(
        &repo_body(
            vec![connection(0, &[])],
            Some(vec![connection(1, &[stranger])]),
        ),
        0,
    );
    let answer = answered(ask(&stand_in.cli(), &["main"]));
    assert_eq!(only_fact(&answer), Ok(PrFacts::NoPullRequest));
}

#[test]
fn a_fork_whose_parent_did_not_come_back_is_unknown_never_no_pr() {
    let stand_in = StandIn::new();
    let mut body = repo_body(vec![connection(0, &[])], None);
    body["data"]["repository"]["isFork"] = json!(true);
    stand_in.answers_json(&body, 0);
    let answer = answered(ask(&stand_in.cli(), &["main"]));
    assert_eq!(only_fact(&answer), Err(GhUnknown::AliasError));
}

#[test]
fn a_truncated_connection_and_the_step0_two_source_counterexample_are_incomplete() {
    let stand_in = StandIn::new();
    // No match with a truncated own connection.
    let strangers: Vec<Node> = (0..5)
        .map(|index| {
            node(
                10 + index,
                "2026-10-01T10:00:00Z",
                "main",
                "stranger/project",
            )
        })
        .collect();
    stand_in.answers_json(&repo_body(vec![connection(9, &strangers)], None), 0);
    let answer = answered(ask(&stand_in.cli(), &["main"]));
    assert_eq!(
        only_fact(&answer),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Push,
            total: 9,
            read: 5,
        })
    );

    // own = {#1 matching, the oldest}; parent = five newer non-matching, total 6.
    let ours = node(1, "2026-01-01T00:00:01Z", "main", PUSH_REPO);
    let created = [
        "2026-01-01T00:01:40Z",
        "2026-01-01T00:01:39Z",
        "2026-01-01T00:01:38Z",
        "2026-01-01T00:01:37Z",
        "2026-01-01T00:01:36Z",
    ];
    let parents: Vec<Node> = created
        .iter()
        .zip(100..)
        .map(|(at, number)| node(number, at, "main", "stranger/project"))
        .collect();
    stand_in.answers_json(
        &repo_body(
            vec![connection(1, &[ours])],
            Some(vec![connection(6, &parents)]),
        ),
        0,
    );
    let answer = answered(ask(&stand_in.cli(), &["main"]));
    assert_eq!(
        only_fact(&answer),
        Err(GhUnknown::IncompleteCandidates {
            connection: ConnectionSource::Parent,
            total: 6,
            read: 5,
        })
    );
}

#[test]
fn not_logged_in_is_exit_four_with_the_measured_text() {
    let stand_in = StandIn::new();
    stand_in.answers("", NOT_LOGGED_IN, 4);
    assert_eq!(
        unknown(ask(&stand_in.cli(), &["feat"])),
        GhUnknown::NotLoggedIn
    );
}

#[test]
fn a_program_that_does_not_exist_is_not_installed() {
    let stand_in = StandIn::new();
    let missing = GhCli::new(
        stand_in.root().join("bin/no-such-gh"),
        Duration::from_secs(10),
        ChildEnv::Exact(stand_in.env()),
    );
    assert_eq!(unknown(ask(&missing, &["feat"])), GhUnknown::NotInstalled);
}

// ---------------------------------------------------------------------------------------------
// `gentle doctor`'s `gh --version` (R18): one local call, no other argv.

/// `cli.version()`.
fn version(cli: &GhCli) -> GhVersion {
    cli.version()
}

#[test]
fn version_runs_only_dash_dash_version_and_reads_its_first_line_inert() {
    let stand_in = StandIn::new();
    stand_in.answers(
        "gh version 2.99.0 (2026-01-01)\nhttps://github.com/cli/cli/releases/tag/v2.99.0\n",
        "",
        0,
    );
    assert_eq!(
        version(&stand_in.cli()),
        GhVersion::Found {
            path: stand_in.program(),
            first_line: InertText::from_untrusted("gh version 2.99.0 (2026-01-01)"),
        }
    );
    // A bare name is resolved through the child's own `PATH`, whose first entry is the stand-in's.
    let bare = GhCli::new(
        PathBuf::from("gh"),
        Duration::from_secs(10),
        ChildEnv::Exact(stand_in.env()),
    );
    assert_eq!(
        version(&bare),
        GhVersion::Found {
            path: stand_in.program(),
            first_line: InertText::from_untrusted("gh version 2.99.0 (2026-01-01)"),
        }
    );
    assert_eq!(
        stand_in.calls(),
        vec![vec!["--version".to_owned()], vec!["--version".to_owned()]],
        "exactly `--version`, never `api`"
    );

    stand_in.answers("gh \u{1b}[31mversion\n", "", 0);
    match version(&stand_in.cli()) {
        GhVersion::Found { first_line, .. } => assert!(
            !first_line.as_str().contains('\u{1b}'),
            "a raw escape survived: {first_line:?}"
        ),
        other => panic!("expected Found, got {other:?}"),
    }
}

#[test]
fn version_of_a_program_that_does_not_exist_is_not_installed() {
    let stand_in = StandIn::new();
    for program in [
        stand_in.root().join("bin/no-such-gh"),
        PathBuf::from("no-such-gh-on-any-path"),
    ] {
        let missing = GhCli::new(
            program.clone(),
            Duration::from_secs(10),
            ChildEnv::Exact(stand_in.env()),
        );
        assert_eq!(version(&missing), GhVersion::NotInstalled, "{program:?}");
    }
    assert_eq!(stand_in.calls(), Vec::<Vec<String>>::new());
}

#[test]
fn version_that_exits_non_zero_is_failed_with_its_exit_and_nothing_it_printed() {
    let stand_in = StandIn::new();
    stand_in.answers("partial stdout\n", "secret stderr text\n", 3);
    assert_eq!(
        version(&stand_in.cli()),
        GhVersion::Failed { exit: Some(3) }
    );
    assert_eq!(stand_in.calls(), vec![vec!["--version".to_owned()]]);
}

#[test]
fn a_stand_in_that_never_answers_is_killed_at_the_timeout() {
    let stand_in = StandIn::new();
    let fifo = stand_in.root().join("fifo");
    let made = ok(
        Command::new("mkfifo")
            .arg(&fifo)
            .env_clear()
            .envs(stand_in.env())
            .status(),
        "running mkfifo",
    );
    assert!(made.success(), "mkfifo");
    assert_eq!(
        unknown(ask(
            &stand_in.cli_with(Duration::from_millis(100)),
            &["feat"]
        )),
        GhUnknown::TimedOut { after_millis: 100 }
    );
}

#[test]
fn each_measured_stderr_class_is_classified_and_never_kept() {
    let canary = "CANARY-server-text";
    let cases: [(&str, &str, i32, GhUnknown); 9] = [
        (
            r#"{"message":"Bad credentials","documentation_url":"https://docs.github.com/rest","status":"401"}"#,
            "gh: Bad credentials (HTTP 401)\n",
            1,
            GhUnknown::TokenRefused,
        ),
        (
            "",
            "Post \"https://api.github.com/graphql\": proxyconnect tcp: dial tcp 127.0.0.1:9: connect: connection refused\n",
            1,
            GhUnknown::Unreachable,
        ),
        (
            "",
            "Post \"https://api.github.com/graphql\": dial tcp 140.82.121.6:443: connect: network is unreachable\n",
            1,
            GhUnknown::Unreachable,
        ),
        (
            "",
            "Post \"https://api.github.com/graphql\": context deadline exceeded\n",
            1,
            GhUnknown::Unreachable,
        ),
        (
            "",
            "gh: API rate limit exceeded for user ID 1.\n",
            1,
            GhUnknown::RateLimited { resume_at: None },
        ),
        (
            "",
            "none of the git remotes configured for this repository point to a known GitHub host.\n",
            1,
            GhUnknown::Failed { exit: Some(1) },
        ),
        (
            "",
            "something new\n",
            2,
            GhUnknown::Failed { exit: Some(2) },
        ),
        ("not json at all", "", 0, GhUnknown::NotUnderstood),
        (
            r#"{"data": {"repository": {"nameWithOwner": 7}}}"#,
            "",
            0,
            GhUnknown::NotUnderstood,
        ),
    ];
    let stand_in = StandIn::new();
    for (stdout, stderr, exit, expected) in cases {
        stand_in.answers(stdout, &format!("{stderr}{canary}\n"), exit);
        let call = ask(&stand_in.cli(), &["feat"]);
        assert!(
            !format!("{call:?}").contains(canary),
            "gh's stderr is never kept: {call:?}"
        );
        assert_eq!(unknown(call), expected, "{stderr}");
    }
}

#[test]
fn a_rate_limited_answer_names_githubs_reset_time() {
    let stand_in = StandIn::new();
    let mut body = repo_body(Vec::new(), None);
    body["data"]["repository"] = Value::Null;
    body["errors"] = json!([{"type": "RATE_LIMITED", "message": "API rate limit exceeded"}]);
    stand_in.answers(&body.to_string(), "gh: API rate limit exceeded\n", 1);
    assert_eq!(
        unknown(ask(&stand_in.cli(), &["feat"])),
        GhUnknown::RateLimited {
            resume_at: Some(Timestamp::new(1_792_141_200_000))
        }
    );
}

/// The call goes to the push repository's own host (`ADR-0048`): `--hostname github.com` for a
/// github.com repository, the Enterprise host for one on it — never gh's default host.
#[test]
fn the_argv_is_api_graphql_on_the_repositorys_host_with_only_raw_fields_and_no_mutation() {
    let stand_in = StandIn::new();
    stand_in.answers_json(
        &repo_body(vec![connection(0, &[]), connection(0, &[])], None),
        0,
    );
    // Hostile branch names travel as raw `-f` values, never as flags or `@file` reads.
    let _ = ask(&stand_in.cli(), &["@/etc/passwd", "-F x=@y"]);
    let enterprise = GithubRepo {
        host: ok(GithubHost::parse("ghe.example.com"), "a bare hostname"),
        ..repo()
    };
    let _ = stand_in
        .cli()
        .pull_requests(&enterprise, &branches(&["feat"]));
    let calls = stand_in.calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(
        calls[1][..4],
        ["api", "graphql", "--hostname", "ghe.example.com"]
    );
    let argv = &calls[0];
    assert_eq!(argv[..4], ["api", "graphql", "--hostname", "github.com"]);
    let fields: Vec<&str> = argv[4..]
        .chunks(2)
        .map(|pair| {
            assert_eq!(pair.len(), 2, "{argv:?}");
            assert_eq!(pair[0], "-f", "only raw-string fields: {argv:?}");
            pair[1].as_str()
        })
        .collect();
    assert_eq!(fields.len(), 5, "{fields:?}");
    let query = fields[0]
        .strip_prefix("query=")
        .unwrap_or_else(|| panic!("the query first: {fields:?}"));
    assert_eq!(
        fields[1..],
        [
            "owner=contributor",
            "name=project",
            "b0=@/etc/passwd",
            "b1=-F x=@y"
        ]
    );
    for forbidden in ["-F", "--field", "--input", "-X", "--method", "--paginate"] {
        assert!(!argv.iter().any(|arg| arg == forbidden), "{forbidden}");
    }
    assert!(!query.to_ascii_lowercase().contains("mutation"), "{query}");
    assert!(query.starts_with("query("), "{query}");
    for needle in [
        "$b0: String!",
        "$b1: String!",
        "b1: pullRequests(headRefName: $b1, first: 5, states: [OPEN, CLOSED, MERGED]",
        "p1: pullRequests(headRefName: $b1, first: 5",
        "headRepository { nameWithOwner }",
        "rateLimit { cost remaining limit resetAt }",
        "contexts(first: 0)",
    ] {
        assert!(query.contains(needle), "{needle} in {query}");
    }
    assert!(
        !query.contains("passwd"),
        "a branch name never enters the query text"
    );
}

/// slice5-r2 F-1: `match_pull_request`'s truncation proof holds only for a window of the
/// **newest** candidates (`ADR-0034`: "the newest five", "nodes newest first"). Every
/// connection the outgoing query asks — each `b<i>` and each parent `p<i>` — is pinned whole,
/// so an oldest-first order, another field, another limit or a missing state fails here.
#[test]
fn every_connection_the_query_asks_is_the_newest_five_by_creation() {
    let stand_in = StandIn::new();
    stand_in.answers_json(
        &repo_body(
            vec![connection(0, &[]), connection(0, &[]), connection(0, &[])],
            None,
        ),
        0,
    );
    let _ = ask(&stand_in.cli(), &["a", "b", "c"]);
    let calls = stand_in.calls();
    let query = calls
        .first()
        .and_then(|argv| argv.iter().find_map(|arg| arg.strip_prefix("query=")))
        .unwrap_or_else(|| panic!("a query field: {calls:?}"));
    let window = "first: 5, states: [OPEN, CLOSED, MERGED], \
                  orderBy: {field: CREATED_AT, direction: DESC}";
    let mut expected = Vec::new();
    for index in 0..3 {
        for alias in ['b', 'p'] {
            expected.push(format!(
                "{alias}{index}: pullRequests(headRefName: $b{index}, {window}) {{ ...prs }}"
            ));
        }
    }
    for connection in &expected {
        assert_eq!(
            query.matches(connection.as_str()).count(),
            1,
            "{connection} in {query}"
        );
    }
    assert_eq!(
        query.matches("pullRequests(").count(),
        expected.len(),
        "no other connection is asked: {query}"
    );
    assert!(!query.contains("ASC"), "{query}");
}

/// The query `ADR-0034` specifies for two branches, spelled here independently of
/// the adapter, so no table the adapter builds it from is also the oracle.
const EXPECTED_QUERY_FOR_TWO: &str = r"
query($owner: String!, $name: String!, $b0: String!, $b1: String!) {
  rateLimit { cost remaining limit resetAt }
  repository(owner: $owner, name: $name) {
    nameWithOwner isFork
    b0: pullRequests(headRefName: $b0, first: 5, states: [OPEN, CLOSED, MERGED],
                     orderBy: {field: CREATED_AT, direction: DESC}) { ...prs }
    b1: pullRequests(headRefName: $b1, first: 5, states: [OPEN, CLOSED, MERGED],
                     orderBy: {field: CREATED_AT, direction: DESC}) { ...prs }
    parent { nameWithOwner
      p0: pullRequests(headRefName: $b0, first: 5, states: [OPEN, CLOSED, MERGED],
                       orderBy: {field: CREATED_AT, direction: DESC}) { ...prs }
      p1: pullRequests(headRefName: $b1, first: 5, states: [OPEN, CLOSED, MERGED],
                       orderBy: {field: CREATED_AT, direction: DESC}) { ...prs }
    }
  }
}
fragment prs on PullRequestConnection {
  totalCount
  nodes { number state isDraft url createdAt mergedAt headRefName
    headRepository { nameWithOwner }
    reviewDecision isInMergeQueue mergeable
    mergeQueueEntry { state } autoMergeRequest { enabledAt }
    latestReviews(first: 100) { totalCount nodes { state } }
    reviewThreads(first: 100) { totalCount nodes { isResolved } }
    commits(last: 1) { nodes { commit { oid statusCheckRollup { state
      contexts(first: 0) { totalCount checkRunCount checkRunCountsByState { state count }
                           statusContextCount statusContextCountsByState { state count } } } } } } }
}
";

/// GraphQL tokens: names and numbers whole, `...` whole, every other punctuator alone;
/// whitespace and commas (insignificant in GraphQL) dropped.
fn graphql_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch.is_whitespace() || ch == ',' {
            continue;
        }
        let mut token = String::from(ch);
        if ch.is_ascii_alphanumeric() || ch == '_' {
            while let Some(next) =
                chars.next_if(|next| next.is_ascii_alphanumeric() || *next == '_')
            {
                token.push(next);
            }
        } else if ch == '.' {
            while let Some(next) = chars.next_if(|next| *next == '.') {
                token.push(next);
            }
        }
        tokens.push(token);
    }
    tokens
}

/// slice5-r3 F-1: every name,
/// argument, value and selection of the query the stand-in received is the specified one,
/// token for token — the operation, the variables and their types, `rateLimit`'s four fields,
/// the repository's arguments and fields, each connection's window (`first`, `states`,
/// `orderBy`), the parent block, and the fragment's whole selection, `commits(last: 1)` and
/// `contexts(first: 0)` included. A one-token change anywhere fails here.
#[test]
fn the_query_gh_receives_is_the_specified_one_token_for_token() {
    let stand_in = StandIn::new();
    stand_in.answers_json(
        &repo_body(vec![connection(0, &[]), connection(0, &[])], None),
        0,
    );
    let _ = ask(&stand_in.cli(), &["a", "b"]);
    let calls = stand_in.calls();
    let query = calls
        .first()
        .and_then(|argv| argv.iter().find_map(|arg| arg.strip_prefix("query=")))
        .unwrap_or_else(|| panic!("a query field: {calls:?}"));
    let received = graphql_tokens(query);
    let expected = graphql_tokens(EXPECTED_QUERY_FOR_TWO);
    let first_difference = received
        .iter()
        .zip(&expected)
        .position(|(left, right)| left != right);
    assert_eq!(
        received, expected,
        "first difference at token {first_difference:?}:\n{query}"
    );
}

// ---------------------------------------------------------------------------------------------
// The `ChildEnv` builder pin (step0 F-6): nothing of the parent reaches an `Exact` child.

/// Set only in the child test process this pin re-runs, naming the stand-in's directory.
const CHILD_MARKER: &str = "AGENTLEMANCER_GH_ENV_PIN_DIR";
const CANARY_GH_TOKEN: &str = "canary-gh-token";
const CANARY_GITHUB_TOKEN: &str = "canary-github-token";
const CANARY_HOME: &str = "/canary-parent-home";

/// Re-runs this one test in a child process whose environment carries a `GH_TOKEN`, a
/// `GITHUB_TOKEN` and a `HOME` (setting them here would need `unsafe`, and would leak into
/// every parallel test); there it starts the stand-in with `ChildEnv::Exact`, and here the
/// stand-in's own `env` dump is read.
#[test]
fn a_parent_token_and_home_never_reach_an_exact_child() {
    if let Some(dir) = std::env::var_os(CHILD_MARKER) {
        run_as_the_parent(&PathBuf::from(dir));
        return;
    }
    let stand_in = StandIn::new();
    stand_in.answers_json(&repo_body(vec![connection(0, &[])], None), 0);
    let exe = ok(std::env::current_exe(), "this test binary");
    let mut rerun = Command::new(exe);
    // The re-run test process gets the stand-in's sandbox environment and nothing of this
    // process's (F-2, slice-5 review); only then the marker and the deliberate canaries.
    rerun
        .env_clear()
        .envs(stand_in.env())
        .args([
            "--exact",
            "a_parent_token_and_home_never_reach_an_exact_child",
            "--test-threads=1",
        ])
        .env(CHILD_MARKER, stand_in.root())
        .env("GH_TOKEN", CANARY_GH_TOKEN)
        .env("GITHUB_TOKEN", CANARY_GITHUB_TOKEN)
        .env("HOME", CANARY_HOME);
    let output = ok(rerun.output(), "re-running this test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "the parent half ran and passed: {stdout}{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let env = stand_in.child_env();
    for canary in [CANARY_GH_TOKEN, CANARY_GITHUB_TOKEN, CANARY_HOME] {
        assert!(!env.contains(canary), "{canary} reached the child:\n{env}");
    }
    let lines: Vec<&str> = env.lines().collect();
    assert!(
        !lines
            .iter()
            .any(|line| line.starts_with("GH_TOKEN=") || line.starts_with("GITHUB_TOKEN=")),
        "{env}"
    );
    assert!(
        lines.contains(&format!("HOME={}", stand_in.root().join("home").display()).as_str()),
        "HOME is the test's own: {env}"
    );
    // slice5-r3 F-3: the settings are the specified ones, spelled here, not read from the adapter.
    for setting in [
        "GH_PROMPT_DISABLED=1",
        "GH_NO_UPDATE_NOTIFIER=1",
        "GH_SPINNER_DISABLED=1",
        "NO_COLOR=1",
        "CLICOLOR=0",
    ] {
        assert!(lines.contains(&setting), "{setting}: {env}");
    }
    // And nothing else reaches the child: exactly the test's variables and those five, beside
    // what `/bin/sh` itself exports to the `env` it runs.
    let shell_own = ["PWD", "OLDPWD", "SHLVL", "_"];
    let mut names: Vec<String> = lines
        .iter()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name.to_owned()))
        .filter(|name| !shell_own.contains(&name.as_str()))
        .collect();
    names.sort();
    let mut expected: Vec<String> = StandIn::env_at(stand_in.root())
        .into_iter()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .chain(
            [
                "GH_PROMPT_DISABLED",
                "GH_NO_UPDATE_NOTIFIER",
                "GH_SPINNER_DISABLED",
                "NO_COLOR",
                "CLICOLOR",
            ]
            .map(str::to_owned),
        )
        .collect();
    expected.sort();
    assert_eq!(names, expected, "nothing else of the parent: {env}");
}

/// The half that runs with the canaries in its own environment.
fn run_as_the_parent(dir: &Path) {
    assert_eq!(
        std::env::var("GH_TOKEN").as_deref(),
        Ok(CANARY_GH_TOKEN),
        "control: the parent holds the token"
    );
    assert_eq!(std::env::var("HOME").as_deref(), Ok(CANARY_HOME));
    // The re-run itself inherits no state root of the outer test process: each is the sandbox's.
    for (name, value) in StandIn::env_at(dir) {
        if name != "HOME" {
            assert_eq!(std::env::var_os(&name), Some(value), "{}", name.display());
        }
    }
    for name in ["XDG_RUNTIME_DIR", "XDG_CONFIG_DIRS", "XDG_DATA_DIRS"] {
        assert_eq!(std::env::var_os(name), None, "{name} is not inherited");
    }
    let stand_in_env = StandIn::env_at(dir);
    let cli = GhCli::new(
        dir.join("bin/gh"),
        Duration::from_secs(10),
        ChildEnv::Exact(stand_in_env),
    );
    let _ = answered(ask(&cli, &["feat"]));
}

impl StandIn {
    /// [`StandIn::env`] for a stand-in directory this process did not create.
    fn env_at(root: &Path) -> Vec<(OsString, OsString)> {
        let inside = |sub: &str| root.join(sub).into_os_string();
        vec![
            (
                OsString::from("PATH"),
                OsString::from(format!("{}:/usr/bin:/bin", root.join("bin").display())),
            ),
            (OsString::from("HOME"), inside("home")),
            (OsString::from("XDG_CONFIG_HOME"), inside("home/.config")),
            (OsString::from("XDG_DATA_HOME"), inside("home/.local/share")),
            (
                OsString::from("XDG_STATE_HOME"),
                inside("home/.local/state"),
            ),
            (OsString::from("XDG_CACHE_HOME"), inside("home/.cache")),
            (OsString::from("GH_CONFIG_DIR"), inside("gh-config")),
            (
                OsString::from("PI_CODING_AGENT_DIR"),
                inside("home/.omp/agent"),
            ),
        ]
    }
}

// ---------------------------------------------------------------------------------------------
// Slice 6 r1 (F-2, F-6): the adapter's rate-limit answers through the lane's pure round and
// schedule — the boundary where a reset deadline must survive.

mod rate_limit_through_the_schedule {
    use super::{RATE, StandIn, ask, connection, json, ok, repo_body};
    use agentlemancer_core::domain::{ChamberId, CryptId, Timestamp};
    use agentlemancer_core::git_facts::{BranchName, RemoteName};
    use agentlemancer_core::github::{
        AnswerKey, BranchAsk, BranchEpoch, GH_RATE_FLOOR, GhAsk, GhRound, GhSchedule, GhStep,
        GhUnknown, GithubRepo, Observed, PrAnswer, RepoAsk, RepoCall, ResolvedPush, TipFingerprint,
    };
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    use serde_json::Value;
    use std::path::PathBuf;

    /// The fixtures' `resetAt`, `2026-10-16T09:00:00Z`.
    const RESET: Timestamp = Timestamp::new(1_792_141_200_000);
    /// A wall clock an hour before it.
    const BEFORE: Timestamp = Timestamp::new(1_792_141_200_000 - 3_600_000);

    fn at(millis: u64) -> ElapsedMillis {
        ElapsedMillis::new(millis)
    }

    fn key() -> AnswerKey {
        AnswerKey {
            crypt: CryptId::new(PathBuf::from("/w/p")),
            chamber: ChamberId::new(PathBuf::from("/w/p")),
            branch: BranchName::new("feat".to_owned()),
        }
    }

    fn asked(local: Observed<agentlemancer_core::git_facts::Oid>) -> GhAsk {
        GhAsk {
            repos: vec![RepoAsk {
                crypt: key().crypt,
                branches: vec![BranchAsk {
                    chamber: key().chamber,
                    branch: key().branch,
                    tips: TipFingerprint {
                        local,
                        remote_tracking: Observed::Unobserved,
                    },
                    epoch: BranchEpoch::new(1),
                }],
            }],
        }
    }

    fn oid(digit: char) -> Observed<agentlemancer_core::git_facts::Oid> {
        match agentlemancer_core::git_facts::Oid::parse(&digit.to_string().repeat(40)) {
            Some(oid) => Observed::Seen(oid),
            None => panic!("a full id"),
        }
    }

    /// Resolves the asked branch and returns the call the schedule then starts at `now`.
    fn call_at(schedule: &mut GhSchedule, now: u64, wall: Timestamp) -> RepoCall {
        let GhStep::Resolve(keys) = schedule.next_call(at(now), wall) else {
            panic!("a resolution first");
        };
        for key in keys {
            let push = ResolvedPush {
                remote: RemoteName::new("origin".to_owned()),
                pushed_branch: key.branch.clone(),
                repo: GithubRepo {
                    host: super::GithubHost::github_com(),
                    owner: super::REPO_OWNER.to_owned(),
                    name: super::REPO_NAME.to_owned(),
                },
            };
            assert_eq!(schedule.on_resolved(&key, Ok(push), at(now)), None);
        }
        schedule.resolutions_ended();
        match schedule.next_call(at(now), wall) {
            GhStep::Call(call) => call,
            other => panic!("a call, got {other:?}"),
        }
    }

    #[test]
    fn a_rate_limited_refusal_keeps_its_reset_and_nothing_is_asked_before_it() {
        let stand_in = StandIn::new();
        let mut body = repo_body(Vec::new(), None);
        body["data"]["repository"] = Value::Null;
        body["data"]["rateLimit"] = ok(serde_json::from_str::<Value>(RATE), "rate");
        body["data"]["rateLimit"]["remaining"] = json!(0);
        body["errors"] = json!([{"type": "RATE_LIMITED", "path": ["repository"]}]);
        stand_in.answers(&body.to_string(), "gh: API rate limit exceeded\n", 1);

        let mut schedule = GhSchedule::new();
        schedule.on_ask(asked(oid('1')));
        let call = call_at(&mut schedule, 0, BEFORE);
        let outcome = ask(&stand_in.cli(), &["feat"]);
        let round = GhRound::of_call(&call, &outcome, at(1_000));
        assert_eq!(
            round.answers,
            vec![(
                key(),
                BranchEpoch::new(1),
                PrAnswer::Unknown(GhUnknown::RateLimited {
                    resume_at: Some(RESET)
                })
            )]
        );
        schedule.answered(call, &round, at(1_000));

        // A tip change, then the TTL: nothing starts before the reset — no gh, no git.
        schedule.on_ask(asked(oid('2')));
        let wait = |now: u64| at(now + 3_600_000);
        assert_eq!(
            schedule.next_call(at(2_000), BEFORE),
            GhStep::WaitUntil(wait(2_000))
        );
        assert_eq!(
            schedule.next_call(at(62_000), Timestamp::new(BEFORE.as_millis() + 60_000)),
            GhStep::WaitUntil(at(62_000 + 3_540_000))
        );
        assert!(
            matches!(schedule.next_call(at(3_602_000), RESET), GhStep::Resolve(_)),
            "asked again only at the reset, git first"
        );
        assert_eq!(stand_in.calls().len(), 1);
    }

    #[test]
    fn a_complete_answer_below_the_floor_is_rate_limited_never_known() {
        let stand_in = StandIn::new();
        let mut body = repo_body(vec![connection(0, &[])], None);
        body["data"]["rateLimit"]["remaining"] = json!(GH_RATE_FLOOR - 1);
        stand_in.answers_json(&body, 0);

        let mut schedule = GhSchedule::new();
        schedule.on_ask(asked(oid('1')));
        let call = call_at(&mut schedule, 0, BEFORE);
        let round = GhRound::of_call(&call, &ask(&stand_in.cli(), &["feat"]), at(1_000));
        assert_eq!(
            round.answers,
            vec![(
                key(),
                BranchEpoch::new(1),
                PrAnswer::Unknown(GhUnknown::RateLimited {
                    resume_at: Some(RESET)
                })
            )],
            "not Known(no PR) during the window GitHub said is spent"
        );
        assert_eq!(
            round.rate.map(|rate| (rate.cost, rate.remaining)),
            Some((1, GH_RATE_FLOOR - 1)),
            "the reading is kept for the throttle and the cost line"
        );

        // The control: at the floor exactly, the answer is Known.
        let mut body = repo_body(vec![connection(0, &[])], None);
        body["data"]["rateLimit"]["remaining"] = json!(GH_RATE_FLOOR);
        stand_in.answers_json(&body, 0);
        let mut schedule = GhSchedule::new();
        schedule.on_ask(asked(oid('1')));
        let call = call_at(&mut schedule, 0, BEFORE);
        let round = GhRound::of_call(&call, &ask(&stand_in.cli(), &["feat"]), at(1_000));
        assert!(
            matches!(round.answers[0].2, PrAnswer::Known { .. }),
            "{:?}",
            round.answers
        );
    }
}

/// Final review F-1: a matching PR whose `commits.nodes` came back empty — neither its last
/// commit nor its rollup read — carries `Checks::NotRead`, never `Checks::None`, in a complete
/// answer and in a partial one alike. The explicit-null rollup stays "no checks".
#[test]
fn a_pr_whose_last_commit_was_not_returned_has_unread_checks_never_no_checks() {
    for exit in [0, 1] {
        let stand_in = StandIn::new();
        let open = node(77, "2026-10-01T00:00:00Z", "feat", PUSH_REPO);
        let mut body = repo_body(vec![connection(1, &[open])], None);
        body["data"]["repository"]["b0"]["nodes"][0]["commits"]["nodes"] = json!([]);
        stand_in.answers_json(&body, exit);
        let pull = pull_request(only_fact(&answered(ask(&stand_in.cli(), &["feat"]))));
        assert_eq!(pull.number.get(), 77, "exit {exit}");
        assert_eq!(pull.head_oid, None, "exit {exit}");
        assert_eq!(pull.checks, Checks::NotRead, "exit {exit}");
    }
    // The control: the commit read, its rollup `null`.
    let stand_in = StandIn::new();
    let open = node(77, "2026-10-01T00:00:00Z", "feat", PUSH_REPO);
    stand_in.answers_json(&repo_body(vec![connection(1, &[open])], None), 0);
    let pull = pull_request(only_fact(&answered(ask(&stand_in.cli(), &["feat"]))));
    assert_eq!(pull.checks, Checks::None);
    assert!(pull.head_oid.is_some());
}

// ---------------------------------------------------------------------------------------------
// Arc 17 slice 2 (`ADR-0035`): one stand-in answer per intent `gh` case, through the real
// adapter — the review and merge fields read, derived, and an unreadable one Unknown.

/// What GitHub answered for `feat` when its one candidate is `pr`.
fn feat_with(pr: Node) -> Result<PrFacts, GhUnknown> {
    let stand_in = StandIn::new();
    stand_in.answers_json(&repo_body(vec![connection(1, &[pr])], None), 0);
    only_fact(&answered(ask(&stand_in.cli(), &["feat"])))
}

fn feat() -> Node {
    node(57, "2026-10-01T10:00:00Z", "feat", PUSH_REPO)
}

/// `count` review or thread nodes, each `node`, with `total` reported.
fn nodes_of(total: u32, count: usize, node: &Value) -> Value {
    json!({"totalCount": total, "nodes": vec![node.clone(); count]})
}

/// The rollup's own state, when there is one.
fn ci(checks: Checks) -> Option<RollupState> {
    match checks {
        Checks::Rollup { state, .. } => Some(state),
        Checks::None | Checks::NotRead => None,
    }
}

/// One intent case: its name, the candidate, and what the matched PR must read — state, draft,
/// the rollup's state, review, merge.
type IntentCase = (
    &'static str,
    Node,
    PrState,
    bool,
    Option<RollupState>,
    ReviewState,
    MergeProgress,
);

/// Every case's matched PR reads its own state, draft, rollup state, review and merge.
fn assert_intent_cases(cases: Vec<IntentCase>) {
    for (case, pr, state, draft, rollup_state, review, merge) in cases {
        let pull = pull_request(feat_with(pr));
        assert_eq!(
            (
                pull.state,
                pull.draft,
                ci(pull.checks),
                pull.review,
                pull.merge
            ),
            (state, draft, rollup_state, review, merge),
            "{case}"
        );
    }
}

#[test]
fn the_draft_and_ci_intent_gh_cases_read_their_state_draft_ci_review_and_merge() {
    assert_intent_cases(vec![
        (
            "draft",
            Node {
                draft: true,
                ..feat()
            },
            PrState::Open,
            true,
            None,
            ReviewState::NoneYet,
            MergeProgress::Open,
        ),
        (
            "CI pending",
            Node {
                rollup: rollup("PENDING", 2, &[("IN_PROGRESS", 1), ("SUCCESS", 1)], &[]),
                ..feat()
            },
            PrState::Open,
            false,
            Some(RollupState::Pending),
            ReviewState::NoneYet,
            MergeProgress::Open,
        ),
        (
            "CI red",
            Node {
                rollup: rollup("FAILURE", 2, &[("FAILURE", 1)], &[("SUCCESS", 1)]),
                ..feat()
            },
            PrState::Open,
            false,
            Some(RollupState::Failure),
            ReviewState::NoneYet,
            MergeProgress::Open,
        ),
        (
            "CI green",
            Node {
                rollup: rollup("SUCCESS", 1, &[("SUCCESS", 1)], &[]),
                ..feat()
            },
            PrState::Open,
            false,
            Some(RollupState::Success),
            ReviewState::NoneYet,
            MergeProgress::Open,
        ),
    ]);
}

#[test]
fn the_review_intent_gh_cases_read_their_state_draft_ci_review_and_merge() {
    assert_intent_cases(vec![
        (
            "changes requested",
            feat()
                .with("reviewDecision", json!("CHANGES_REQUESTED"))
                .with(
                    "latestReviews",
                    nodes_of(1, 1, &json!({"state": "CHANGES_REQUESTED"})),
                ),
            PrState::Open,
            false,
            None,
            ReviewState::ChangesRequested,
            MergeProgress::Open,
        ),
        (
            "open threads",
            feat().with(
                "reviewThreads",
                json!({"totalCount": 2, "nodes": [{"isResolved": true}, {"isResolved": false}]}),
            ),
            PrState::Open,
            false,
            None,
            ReviewState::ThreadsOpen,
            MergeProgress::Open,
        ),
        (
            "approved without a review rule",
            feat().with(
                "latestReviews",
                nodes_of(1, 1, &json!({"state": "APPROVED"})),
            ),
            PrState::Open,
            false,
            None,
            ReviewState::Approved,
            MergeProgress::Open,
        ),
    ]);
}

#[test]
fn the_merge_intent_gh_cases_read_their_state_draft_ci_review_and_merge() {
    let enabled = json!({"enabledAt": "2026-10-02T10:00:00Z"});
    assert_intent_cases(vec![
        (
            "merge queue",
            feat()
                .with("reviewDecision", json!("APPROVED"))
                .with("isInMergeQueue", json!(true))
                .with("mergeQueueEntry", json!({"state": "AWAITING_CHECKS"})),
            PrState::Open,
            false,
            None,
            ReviewState::Approved,
            MergeProgress::Queued,
        ),
        (
            "queue failed",
            feat()
                .with("reviewDecision", json!("APPROVED"))
                .with("isInMergeQueue", json!(true))
                .with("mergeQueueEntry", json!({"state": "UNMERGEABLE"})),
            PrState::Open,
            false,
            None,
            ReviewState::Approved,
            MergeProgress::QueueFailed,
        ),
        (
            "auto-merge",
            feat().with("autoMergeRequest", enabled.clone()),
            PrState::Open,
            false,
            None,
            ReviewState::NoneYet,
            MergeProgress::AutoMerge,
        ),
        (
            "auto-merge conflicting",
            feat()
                .with("autoMergeRequest", enabled)
                .with("mergeable", json!("CONFLICTING")),
            PrState::Open,
            false,
            None,
            ReviewState::NoneYet,
            MergeProgress::Conflicting,
        ),
    ]);
}

#[test]
fn the_merged_and_closed_intent_gh_cases_read_their_state_draft_ci_review_and_merge() {
    assert_intent_cases(vec![
        (
            "merged",
            Node {
                state: "MERGED",
                merged: Some("2026-09-13T20:51:00Z"),
                ..feat()
            }
            .with("reviewDecision", json!("APPROVED")),
            PrState::Merged {
                at: Timestamp::new(1_789_332_660_000),
            },
            false,
            None,
            ReviewState::Approved,
            MergeProgress::Open,
        ),
        (
            "closed",
            Node {
                state: "CLOSED",
                ..feat()
            }
            .with(
                "latestReviews",
                nodes_of(1, 1, &json!({"state": "COMMENTED"})),
            ),
            PrState::Closed,
            false,
            None,
            ReviewState::NoneYet,
            MergeProgress::Open,
        ),
    ]);
}

#[test]
fn a_review_or_merge_field_absent_from_the_node_makes_the_pr_unknown() {
    // The fixture: an ABSENT `reviewThreads` beside CHANGES_REQUESTED — not a change
    // request, not "no PR": Unknown, so the cells fall back to "no PR".
    assert_eq!(
        feat_with(
            feat()
                .with("reviewDecision", json!("CHANGES_REQUESTED"))
                .without("reviewThreads")
        ),
        Err(GhUnknown::NotUnderstood)
    );
    for field in [
        "reviewDecision",
        "isInMergeQueue",
        "mergeable",
        "mergeQueueEntry",
        "autoMergeRequest",
        "latestReviews",
        "reviewThreads",
    ] {
        assert_eq!(
            feat_with(feat().without(field)),
            Err(GhUnknown::NotUnderstood),
            "{field} absent"
        );
    }
}

#[test]
fn a_malformed_review_or_merge_field_makes_the_pr_unknown() {
    for (field, value) in [
        ("reviewDecision", json!(7)),
        ("isInMergeQueue", json!("yes")),
        ("mergeable", json!(true)),
        ("mergeQueueEntry", json!({"position": 1})),
        ("autoMergeRequest", json!("on")),
        ("autoMergeRequest", json!({})),
        ("autoMergeRequest", json!({"enabledAt": 42})),
        ("latestReviews", json!({"totalCount": 1})),
        (
            "latestReviews",
            json!({"totalCount": 1, "nodes": [{"state": 1}]}),
        ),
        ("reviewThreads", json!({"nodes": []})),
        (
            "reviewThreads",
            json!({"totalCount": 1, "nodes": [{"isResolved": "no"}]}),
        ),
    ] {
        assert_eq!(
            feat_with(feat().with(field, value.clone())),
            Err(GhUnknown::NotUnderstood),
            "{field}: {value}"
        );
    }
}

/// Arc 17 final F-5: `enabledAt` is a date-time or `null` (ADR-0035); a string that is not a
/// date-time is not understood — never a known auto-merge — beside the wrong-type cases above.
#[test]
fn a_malformed_auto_merge_timestamp_makes_the_pr_unknown() {
    for spelling in ["not-a-date", "", "2026-10-02", "2026-13-02T10:00:00Z"] {
        assert_eq!(
            feat_with(feat().with("autoMergeRequest", json!({ "enabledAt": spelling }))),
            Err(GhUnknown::NotUnderstood),
            "enabledAt: {spelling:?}"
        );
    }
}

/// final-r2 F-2: a date-time is a real Gregorian instant — a day its month has (29 February only
/// in a leap year: every fourth, not a century unless the 400th) — and a `.` carries its digits.
/// An impossible one is not understood; its valid neighbours read as the known auto-merge.
#[test]
fn an_impossible_auto_merge_date_time_makes_the_pr_unknown_and_its_valid_neighbours_do_not() {
    let enabled_at = |spelling: &str| {
        feat_with(feat().with("autoMergeRequest", json!({ "enabledAt": spelling })))
    };
    for impossible in [
        "2026-02-31T10:00:00Z",
        "2026-02-30T10:00:00Z",
        "2026-04-31T10:00:00Z",
        "2026-06-31T10:00:00Z",
        "2026-09-31T10:00:00Z",
        "2026-11-31T10:00:00Z",
        "2026-02-29T10:00:00Z",
        "2100-02-29T10:00:00Z",
        "2026-10-00T10:00:00Z",
        "2026-10-02T10:00:00.Z",
    ] {
        assert_eq!(
            enabled_at(impossible),
            Err(GhUnknown::NotUnderstood),
            "enabledAt: {impossible:?}"
        );
    }
    for valid in [
        "2024-02-29T10:00:00Z",
        "2000-02-29T10:00:00Z",
        "2026-02-28T23:59:59Z",
        "2026-01-31T10:00:00Z",
        "2026-04-30T10:00:00Z",
        "2026-12-31T10:00:00Z",
        "2026-10-02T10:00:00.5Z",
        "2026-10-02T10:00:00Z",
    ] {
        assert_eq!(
            pull_request(enabled_at(valid)).merge,
            MergeProgress::AutoMerge,
            "enabledAt: {valid:?}"
        );
    }
}

#[test]
fn an_unreadable_field_on_a_candidate_that_does_not_match_changes_nothing() {
    let stand_in = StandIn::new();
    let stranger =
        node(58, "2026-10-02T10:00:00Z", "feat", "stranger/project").without("reviewThreads");
    stand_in.answers_json(
        &repo_body(vec![connection(2, &[stranger, feat()])], None),
        0,
    );
    let pull = pull_request(only_fact(&answered(ask(&stand_in.cli(), &["feat"]))));
    assert_eq!(pull.number.get(), 57);
    assert_eq!(pull.review, ReviewState::NoneYet);
}

#[test]
fn the_design_review_fixtures_read_through_the_adapter() {
    let approved = json!({"state": "APPROVED"});
    let cases = [
        (
            "explicit-null reviewThreads, CHANGES_REQUESTED",
            feat()
                .with("reviewDecision", json!("CHANGES_REQUESTED"))
                .with("reviewThreads", Value::Null),
            ReviewState::ChangesRequested,
        ),
        (
            "explicit-null reviewThreads, APPROVED",
            feat()
                .with("reviewDecision", json!("APPROVED"))
                .with("latestReviews", nodes_of(1, 1, &approved))
                .with("reviewThreads", Value::Null),
            ReviewState::NotFullyRead {
                threads: None,
                reviewers: Some(1),
            },
        ),
        (
            "explicit-null latestReviews, null decision",
            feat().with("latestReviews", Value::Null),
            ReviewState::NotFullyRead {
                threads: Some(0),
                reviewers: None,
            },
        ),
        (
            "an omitted changes-requested reviewer beyond 100",
            feat()
                .with("reviewDecision", json!("CHANGES_REQUESTED"))
                .with("latestReviews", nodes_of(101, 100, &approved)),
            ReviewState::ChangesRequested,
        ),
        (
            "more than 100 threads, every one read resolved",
            feat().with("reviewDecision", json!("APPROVED")).with(
                "reviewThreads",
                nodes_of(150, 100, &json!({"isResolved": true})),
            ),
            ReviewState::NotFullyRead {
                threads: Some(150),
                reviewers: Some(0),
            },
        ),
        (
            "101 reviewers, APPROVED",
            feat()
                .with("reviewDecision", json!("APPROVED"))
                .with("latestReviews", nodes_of(101, 100, &approved)),
            ReviewState::NotFullyRead {
                threads: Some(0),
                reviewers: Some(101),
            },
        ),
        (
            "100 reviewers, APPROVED",
            feat()
                .with("reviewDecision", json!("APPROVED"))
                .with("latestReviews", nodes_of(100, 100, &approved)),
            ReviewState::Approved,
        ),
    ];
    for (case, pr, review) in cases {
        assert_eq!(pull_request(feat_with(pr)).review, review, "{case}");
    }
}

#[test]
fn null_scalars_and_objects_read_their_nothing_value() {
    let pull = pull_request(feat_with(
        feat()
            .with("isInMergeQueue", Value::Null)
            .with("mergeable", Value::Null)
            .with(
                "autoMergeRequest",
                json!({"enabledAt": "2026-10-02T10:00:00Z"}),
            ),
    ));
    assert_eq!(
        pull.merge,
        MergeProgress::AutoMerge,
        "not queued; `mergeable: null` is UNKNOWN, no conflict yet"
    );
}
