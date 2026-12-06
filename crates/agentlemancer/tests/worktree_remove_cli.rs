//! Arc 19 slice 2 — `gentle worktree remove <path> [--delete-branch]` through the built binary
//! (`ADR-0043`; rulings L3, L4, L5, L8, L9, L10, L21, L23).
//!
//! Real git in a temp sandbox. Every `gentle` child gets a cleared environment: a `PATH` holding only a
//! recording `git` wrapper (and, where a test says so, a stand-in `gh`), private HOME, XDG, config,
//! data and `PI_CODING_AGENT_DIR` roots, and hostile `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`
//! and `GIT_COMMON_DIR` that must redirect nothing. No `wezterm` and no `ps` are on that `PATH`,
//! so the command's headless tick reads both as unreadable: every Session in the Catalog then
//! reads Unknown, Raised or Buried (`reconcile` never declares a Session Dead on an unreadable
//! port), and a worktree no Session's folder is in is removable. The stand-in `gh` uses shell
//! built-ins only. Each test names the acceptance item it pins.

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use agentlemancer_core::domain::{
    CardId, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use serde_json::{Value, json};
use tempfile::TempDir;

/// The stand-in GitHub repository every `gh` test pushes to (by URL only; nothing is contacted).
const OWNER: &str = "acme";
const NAME: &str = "widget";

/// A commit id GitHub might name that is no commit of the sandbox.
const OTHER_OID: &str = "a2cc1a300f01072e9157b4ca13ba3bc785c58565";

struct Sandbox {
    dir: TempDir,
    real_git: PathBuf,
}

#[derive(Debug)]
struct Ran {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn assert_code(&self, code: i32, what: &str) {
        assert_eq!(
            self.code,
            Some(code),
            "{what}: exit code; stderr {:?}, stdout {:?}",
            self.stderr,
            self.stdout
        );
    }

    fn assert_stderr_has(&self, needle: &str, what: &str) {
        assert!(
            self.stderr.contains(needle),
            "{what}: stderr must say {needle:?}: stderr {:?}, stdout {:?}",
            self.stderr,
            self.stdout
        );
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        panic!("{} must be creatable: {error}", parent.display());
    }
    if let Err(error) = std::fs::write(path, contents) {
        panic!("{} must be writable: {error}", path.display());
    }
}

/// Writes an executable (creating its folder) through `agentlemancer_testkit`'s one writer: this
/// test process never holds it open for writing, so a sibling test's fork cannot fail its exec
/// with `ETXTBSY`.
fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        panic!("{} must be creatable: {error}", parent.display());
    }
    if let Err(error) = agentlemancer_testkit::write_executable(path, body) {
        panic!("{error}");
    }
}

impl Sandbox {
    fn new() -> Self {
        let dir = match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable: {error}"),
        };
        for sub in ["config", "bin", "gentle-bin", "home"] {
            if let Err(error) = std::fs::create_dir_all(dir.path().join(sub)) {
                panic!("the sandbox must be creatable: {error}");
            }
        }
        let real_git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|entry| entry.join("git"))
            .find(|candidate| candidate.is_file())
            .unwrap_or_else(|| panic!("the test host must provide git"));
        let sandbox = Self { dir, real_git };
        let root = sandbox.root();
        if let Err(error) = std::os::unix::fs::symlink(&sandbox.real_git, root.join("bin/git")) {
            panic!("the fixture PATH must link git: {error}");
        }
        sandbox.git_wrapper("");
        sandbox
    }

    /// (Re)writes `gentle-bin/git`, the only git on every `gentle` child's `PATH`: it records `"$*"`,
    /// runs `prelude` (`/bin/sh`), then execs the real git.
    fn git_wrapper(&self, prelude: &str) {
        let root = self.root();
        let wrapper = root.join("gentle-bin/git");
        write_executable(
            &wrapper,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n{prelude}\nexec '{}' \"$@\"\n",
                text(&root.join("git-calls.log")),
                text(&self.real_git)
            ),
        );
    }

    /// Installs `gentle-bin/gh`: it records `"$*"` as one record ended by U+001E (ADR-0034's argv
    /// carries the multi-line GraphQL query, so a newline cannot end a record) and prints
    /// `answer` (a GraphQL response). The
    /// script uses shell built-ins only (`printf`, `read`, `[`) and absolute paths, because the
    /// `gentle` child's sealed `PATH` holds nothing but `gentle-bin`; before any test relies on it, it is
    /// run once under exactly that `PATH` and must print `answer`, and that call is forgotten.
    fn gh_stand_in(&self, answer: &str) {
        let root = self.root();
        write(&root.join("gh-answer.json"), answer);
        let gh = root.join("gentle-bin/gh");
        write_executable(
            &gh,
            &format!(
                "#!/bin/sh\nprintf '%s\\036' \"$*\" >> '{}'\n\
                 while IFS= read -r line || [ -n \"$line\" ]; do printf '%s\\n' \"$line\"; done < '{}'\n",
                text(&root.join("gh-calls.log")),
                text(&root.join("gh-answer.json"))
            ),
        );
        let checked = Command::new(&gh)
            .args(["api", "graphql"])
            .env_clear()
            .env("PATH", root.join("gentle-bin"))
            .env("HOME", self.home())
            .output();
        match checked {
            Ok(output)
                if output.status.success()
                    && String::from_utf8_lossy(&output.stdout).trim_end() == answer => {}
            other => panic!("the stand-in gh must answer under the sealed PATH: {other:?}"),
        }
        let _ = std::fs::remove_file(root.join("gh-calls.log"));
    }

    fn gh_calls(&self) -> Vec<String> {
        match std::fs::read_to_string(self.root().join("gh-calls.log")) {
            Ok(log) => log
                .split('\u{1e}')
                .filter(|call| !call.is_empty())
                .map(str::to_owned)
                .collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the gh call log must be readable: {error}"),
        }
    }

    fn root(&self) -> PathBuf {
        match std::fs::canonicalize(self.dir.path()) {
            Ok(root) => root,
            Err(error) => panic!("the sandbox must canonicalize: {error}"),
        }
    }

    fn home(&self) -> PathBuf {
        self.root().join("home")
    }

    fn write_config(&self, toml: &str) {
        write(&self.root().join("config/config.toml"), toml);
    }

    fn data_dir(&self) -> PathBuf {
        self.root().join("data")
    }

    /// `gentle worktree remove` never creates the data dir.
    fn assert_no_data_dir(&self, what: &str) {
        assert!(
            !self.data_dir().exists(),
            "{what}: the data dir {} must not be created",
            self.data_dir().display()
        );
    }

    fn fixture_git(&self, cwd: &Path) -> Command {
        let root = self.root();
        let mut command = Command::new(&self.real_git);
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", root.join("bin"))
            .env("HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "init.defaultBranch=main",
            ]);
        command
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        match self.fixture_git(cwd).args(args).output() {
            Ok(output) if output.status.success() => {}
            other => panic!("git {args:?} must succeed in the fixture: {other:?}"),
        }
    }

    fn git_answer(&self, cwd: &Path, args: &[&str]) -> Option<String> {
        match self.fixture_git(cwd).args(args).output() {
            Ok(output) if output.status.success() => Some(
                String::from_utf8_lossy(&output.stdout)
                    .trim_end_matches('\n')
                    .to_owned(),
            ),
            Ok(_) => None,
            Err(error) => panic!("git {args:?} must run: {error}"),
        }
    }

    fn git_out(&self, cwd: &Path, args: &[&str]) -> String {
        self.git_answer(cwd, args)
            .unwrap_or_else(|| panic!("git {args:?} must answer in {}", cwd.display()))
    }

    /// A repository `<root>/repo` on `main`, one commit holding `base.txt`.
    fn repo(&self) -> PathBuf {
        let repo = self.root().join("repo");
        if let Err(error) = std::fs::create_dir_all(&repo) {
            panic!("the repository folder must be creatable: {error}");
        }
        self.git(&repo, &["init", "-q"]);
        self.commit(&repo, "base.txt", "base\n", "base");
        repo
    }

    /// Writes `file` in `dir` and commits it there.
    fn commit(&self, dir: &Path, file: &str, contents: &str, message: &str) {
        write(&dir.join(file), contents);
        self.git(dir, &["add", file]);
        self.git(dir, &["commit", "-q", "-m", message]);
    }

    /// A linked worktree `<root>/repo-<branch>` on a new branch `branch` from `main`.
    fn worktree(&self, repo: &Path, branch: &str) -> PathBuf {
        let path = self.root().join(format!("repo-{branch}"));
        self.git(
            repo,
            &["worktree", "add", "-q", "-b", branch, &text(&path), "main"],
        );
        path
    }

    /// A worktree on `branch` with one own commit (`<branch>.txt`), squash-merged into `main`:
    /// every change it introduces has landed on the base (ADR-0032 "squash-landed").
    fn squash_landed(&self, repo: &Path, branch: &str) -> PathBuf {
        let path = self.worktree(repo, branch);
        self.commit(&path, &format!("{branch}.txt"), "work\n", "the work");
        self.git(repo, &["merge", "--squash", branch]);
        self.git(repo, &["commit", "-q", "-m", "squash"]);
        path
    }

    /// A worktree on `branch` with one own commit that never landed.
    fn unmerged(&self, repo: &Path, branch: &str) -> PathBuf {
        let path = self.worktree(repo, branch);
        self.commit(&path, &format!("{branch}.txt"), "work\n", "the work");
        path
    }

    fn branch_tip(&self, repo: &Path, branch: &str) -> Option<String> {
        self.git_answer(
            repo,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                &format!("refs/heads/{branch}"),
            ],
        )
    }

    /// Whether `git worktree list` names `path`.
    fn listed(&self, repo: &Path, path: &Path) -> bool {
        self.git_out(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|line| line == format!("worktree {}", text(path)))
    }

    fn git_calls(&self) -> Vec<String> {
        match std::fs::read_to_string(self.root().join("git-calls.log")) {
            Ok(log) => log.lines().map(str::to_owned).collect(),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => panic!("the git call log must be readable: {error}"),
        }
    }

    fn forget_git_calls(&self) {
        let _ = std::fs::remove_file(self.root().join("git-calls.log"));
    }

    fn gentle_command(&self, cwd: &Path) -> Command {
        let root = self.root();
        let nowhere = root.join("nowhere");
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentlemancer"));
        command
            .current_dir(cwd)
            .env_clear()
            .env("PATH", root.join("gentle-bin"))
            .env("HOME", self.home())
            .env("AGENTLEMANCER_DATA_DIR", self.data_dir())
            .env("AGENTLEMANCER_CONFIG_DIR", root.join("config"))
            .env("XDG_CONFIG_HOME", root.join("home/xdg-config"))
            .env("XDG_DATA_HOME", root.join("home/xdg-data"))
            .env("XDG_STATE_HOME", root.join("home/xdg-state"))
            .env("XDG_CACHE_HOME", root.join("home/xdg-cache"))
            .env("PI_CODING_AGENT_DIR", root.join("home/omp-agent"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_DIR", nowhere.join("git-dir"))
            .env("GIT_WORK_TREE", nowhere.join("work-tree"))
            .env("GIT_INDEX_FILE", nowhere.join("index"))
            .env("GIT_COMMON_DIR", nowhere.join("common"));
        command
    }

    fn gentle(&self, args: &[&str]) -> Ran {
        match self.gentle_command(&self.root()).args(args).output() {
            Ok(output) => Ran {
                code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            },
            Err(error) => panic!("the binary must run: {error}"),
        }
    }

    fn remove(&self, worktree: &Path, delete_branch: bool) -> Ran {
        let path = text(worktree);
        if delete_branch {
            self.gentle(&["worktree", "remove", &path, "--delete-branch"])
        } else {
            self.gentle(&["worktree", "remove", &path])
        }
    }

    /// `main` pushed to a bare `origin`, `branch` pushed there with an upstream from `worktree`,
    /// then `origin`'s URL pointed at github.com — nothing is contacted (the stand-in `gh`
    /// answers), and a fetch would fail.
    fn github_remote(&self, repo: &Path, worktree: &Path, branch: &str) {
        let bare = self.root().join("origin.git");
        self.git(&self.root(), &["init", "-q", "--bare", &text(&bare)]);
        self.git(repo, &["remote", "add", "origin", &text(&bare)]);
        self.git(repo, &["push", "-q", "origin", "main"]);
        self.git(worktree, &["push", "-q", "-u", "origin", branch]);
        self.git(
            repo,
            &[
                "remote",
                "set-url",
                "origin",
                &format!("https://github.com/{OWNER}/{NAME}.git"),
            ],
        );
    }
}

/// No git call asked for a removal, a branch deletion, or anything that reaches a remote.
fn assert_no_write(calls: &[String], what: &str) {
    for call in calls {
        for word in ["worktree remove", "branch -D", "branch -d", "update-ref"] {
            assert!(
                !call.contains(word),
                "{what}: no write may run before a refusal, found {call:?}"
            );
        }
    }
}

/// Never forced, never a remote write or read, never the merge-judging `-d` (L9, L10).
fn assert_never_forced_or_remote(calls: &[String], what: &str) {
    for call in calls {
        let words: Vec<&str> = call.split(' ').collect();
        if call.contains("worktree remove") {
            assert!(
                !words.contains(&"-f") && !words.contains(&"--force"),
                "{what}: `worktree remove` is never forced: {call:?}"
            );
        }
        assert!(
            !call.contains("branch -d") && !call.contains("branch -r"),
            "{what}: never `branch -d` or a remote branch: {call:?}"
        );
        for verb in ["push", "fetch", "pull", "merge", "ls-remote", "prune"] {
            assert!(!words.contains(&verb), "{what}: never `{verb}`: {call:?}");
        }
    }
}

/// A GraphQL answer for `{OWNER}/{NAME}` with one pull request, #12, from `feat`.
fn gh_answer(state: &str, merged_at: Option<&str>, head_oid: &str) -> String {
    let name_with_owner = format!("{OWNER}/{NAME}");
    let node = json!({
        "number": 12,
        "state": state,
        "isDraft": false,
        "url": format!("https://github.com/{name_with_owner}/pull/12"),
        "createdAt": "2026-10-01T10:00:00Z",
        "mergedAt": merged_at,
        "headRefName": "feat",
        "headRepository": {"nameWithOwner": name_with_owner},
        "reviewDecision": null,
        "isInMergeQueue": false,
        "mergeable": "MERGEABLE",
        "mergeQueueEntry": null,
        "autoMergeRequest": null,
        "latestReviews": {"totalCount": 0, "nodes": []},
        "reviewThreads": {"totalCount": 0, "nodes": []},
        "commits": {"nodes": [{"commit": {
            "oid": head_oid,
            "statusCheckRollup": {
                "state": "SUCCESS",
                "contexts": {
                    "totalCount": 1,
                    "checkRunCount": 1,
                    "checkRunCountsByState": [{"state": "SUCCESS", "count": 1}],
                    "statusContextCount": 0,
                    "statusContextCountsByState": [],
                }
            },
        }}]},
    });
    let connection = json!({"totalCount": 1, "nodes": [node]});
    let mut repository: Value = json!({
        "nameWithOwner": name_with_owner,
        "isFork": false,
        "parent": null,
    });
    repository["b0"] = connection;
    json!({"data": {
        "rateLimit": {"cost": 1, "remaining": 4900, "limit": 5000, "resetAt": "2026-10-23T09:00:00Z"},
        "repository": repository,
    }})
    .to_string()
}

/// `state.json` raising one Claude Code Session, written through the real store (its schema is a
/// one-way door owned by `agentlemancer-store`).
fn track(sandbox: &Sandbox, session: &str) {
    record(sandbox, &[session], &[]);
}

/// `state.json` recording one Claude Code Session Buried by the user — no Card (ADR-0011).
fn bury_record(sandbox: &Sandbox, session: &str) {
    record(sandbox, &[], &[session]);
}

fn record(sandbox: &Sandbox, raised: &[&str], buried: &[&str]) {
    let card = |session: &&str| CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new((*session).to_owned()),
    };
    let raised: Vec<CardId> = raised.iter().map(card).collect();
    let group = CryptId::new(sandbox.root().join("repo"));
    let tracking = TrackingState::from_parts(TrackingStateParts {
        tracked: raised.iter().cloned().collect(),
        buried: buried.iter().map(card).collect(),
        adopted: BTreeSet::new(),
        aliases: BTreeMap::new(),
        group_order: vec![group.clone()],
        collapsed: BTreeSet::new(),
        card_order: BTreeMap::from([(group, raised)]),
        lineage_expanded: BTreeSet::new(),
        seen: BTreeMap::new(),
        crypts_added: BTreeSet::new(),
        crypts_hidden: BTreeSet::new(),
        folded_chambers: BTreeSet::new(),
    });
    let store = match agentlemancer_store::Store::open(sandbox.data_dir()) {
        Ok(store) => store,
        Err(error) => panic!("the sandbox store must open: {error}"),
    };
    if let Err(error) = store.save(&tracking) {
        panic!("the sandbox state.json must save: {error}");
    }
}

/// One Claude Code transcript for `session` in `folder`, where Claude Code itself would write it
/// (the adapter's own published layout); `prompt` becomes its title.
fn transcript(sandbox: &Sandbox, session: &str, prompt: &str, folder: &Path) {
    let dir = sandbox
        .home()
        .join(".claude")
        .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
        .join(agentlemancer_agents::claude_code::project_dir_name(folder));
    let cwd = text(folder);
    let lines = format!(
        "{}\n{}\n",
        json!({ "type": "session", "cwd": cwd }),
        json!({ "type": "user", "cwd": cwd, "message": { "content": prompt } }),
    );
    write(
        &dir.join(format!(
            "{session}.{}",
            agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
        )),
        &lines,
    );
}

#[test]
fn s2_a1_a_clean_linked_worktree_is_removed_and_its_branch_kept() {
    // A1; L3 (a standalone removal), L23 (every write prints what it did), W1/B1.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(0, "a clean linked worktree");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has(&text(&worktree), "the removal names the folder");
    ran.assert_stderr_has("branch feat is kept", "the branch is said to be kept");
    assert!(ran.stdout.is_empty(), "stdout carries nothing: {ran:?}");
    assert!(!worktree.exists(), "the folder is gone");
    assert!(!sandbox.listed(&repo, &worktree), "git no longer lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is kept, unmoved"
    );
    let calls = sandbox.git_calls();
    assert!(
        calls.iter().any(|call| call.contains("worktree remove")),
        "git was asked to remove it: {calls:?}"
    );
    assert!(
        !calls.iter().any(|call| call.contains("branch -D")),
        "no branch deletion without --delete-branch: {calls:?}"
    );
    assert_never_forced_or_remote(&calls, "A1");
    sandbox.assert_no_data_dir("A1");
}

#[test]
fn s2_a2_a_squash_landed_branch_is_deleted_with_the_worktree_naming_the_evidence() {
    // A2; L4, L8 (landed blobs prove it), L9 (the local branch only); `-D` only after the
    // worktree is gone, never `-d`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(0, "a squash-landed branch with --delete-branch");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has("deleted branch feat", "the deletion is said");
    ran.assert_stderr_has("merged: landed on main", "the evidence is named");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        None,
        "the local branch is gone"
    );
    let calls = sandbox.git_calls();
    let removal = calls
        .iter()
        .position(|call| call.contains("worktree remove"));
    let deletion = calls
        .iter()
        .position(|call| call.ends_with("branch -D -- feat"));
    assert!(
        matches!((removal, deletion), (Some(r), Some(d)) if r < d),
        "`worktree remove` runs, then `branch -D -- feat` (the operand behind `--`): {calls:?}"
    );
    assert_never_forced_or_remote(&calls, "A2");
    sandbox.assert_no_data_dir("A2");
}

#[test]
fn s2_a2_a_true_merge_with_its_own_work_is_proven_in_the_base() {
    // A2; L8 (ADR-0032's merge fact: in the base with a record of its own work), `in {base}`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.git(
        &repo,
        &["merge", "-q", "--no-ff", "-m", "merge feat", "feat"],
    );

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(0, "a branch merged with --no-ff");
    ran.assert_stderr_has("deleted branch feat", "the deletion is said");
    ran.assert_stderr_has("merged: in main", "the evidence is named");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        None,
        "the local branch is gone"
    );
}

#[test]
fn s2_a2_an_unmerged_branch_refuses_delete_branch_before_any_write() {
    // A2; L8 (only proof offers the deletion), L23 (`--delete-branch` refuses and says why).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "an unmerged branch with --delete-branch");
    ran.assert_stderr_has("not proven merged", "the refusal says why");
    ran.assert_stderr_has(
        "nothing was removed",
        "the refusal says nothing was written",
    );
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert!(sandbox.listed(&repo, &worktree), "git still lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A2 unmerged");
    sandbox.assert_no_data_dir("A2 unmerged");
}

#[test]
fn s2_a3_a_branch_with_no_commits_of_its_own_is_never_proven_merged() {
    // A3; L5 (a worktree with no commits of its own never counts as merged).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "fresh");

    // At the base's own tip: in the base, and empty.
    let ran = sandbox.remove(&worktree, true);
    ran.assert_code(1, "a branch still at the base's tip");
    ran.assert_stderr_has("has no commits of its own", "the refusal says why");
    ran.assert_stderr_has("nothing was removed", "nothing was written");

    // The base moved on: still in the base, still empty.
    sandbox.commit(&repo, "later.txt", "later\n", "later");
    sandbox.forget_git_calls();
    let ran = sandbox.remove(&worktree, true);
    ran.assert_code(1, "a branch the base moved past");
    ran.assert_stderr_has("has no commits of its own", "the refusal says why");
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert!(
        sandbox.branch_tip(&repo, "fresh").is_some(),
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A3");
}

#[test]
fn s2_a3_an_untouched_branch_created_from_a_squash_landed_tip_is_never_proven_merged() {
    // A3; L5 (own work is its own fact, read before either arm): `fresh` is
    // created at `feat`'s tip after `feat` was squash-merged, so every change `fresh` introduces
    // has landed on main by blobs (ADR-0032 `Landed`), yet nothing in it is its own.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let _feat = sandbox.squash_landed(&repo, "feat");
    let fresh = sandbox.root().join("repo-fresh");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "fresh",
            &text(&fresh),
            "feat",
        ],
    );
    let tip = sandbox.branch_tip(&repo, "fresh");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&fresh, true);

    ran.assert_code(1, "a branch created at a landed tip, nothing of its own");
    ran.assert_stderr_has("has no commits of its own", "the refusal says why");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(fresh.is_dir(), "the worktree is untouched");
    assert_eq!(
        sandbox.branch_tip(&repo, "fresh"),
        tip,
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A3 landed tip");
    sandbox.assert_no_data_dir("A3 landed tip");
}

#[test]
fn s2_a3_a_merged_pr_proves_nothing_when_own_work_cannot_be_read() {
    // A3; L5 on the PR arm: `feat` has a commit of its own,
    // but its creation record is gone from its reflog, so whether it has work of its own is
    // unknown — a PR merged at its very tip proves nothing, and `gh` is not even asked.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.github_remote(&repo, &worktree, "feat");
    let Some(tip) = sandbox.branch_tip(&repo, "feat") else {
        panic!("feat must have a tip")
    };
    let reflog = sandbox.git_out(
        &repo,
        &["reflog", "show", "--format=%gs", "refs/heads/feat"],
    );
    let creation = reflog
        .lines()
        .position(|subject| subject.starts_with("branch: Created from"))
        .unwrap_or_else(|| panic!("feat's reflog must hold its creation record: {reflog:?}"));
    sandbox.git(
        &repo,
        &[
            "reflog",
            "delete",
            &format!("refs/heads/feat@{{{creation}}}"),
        ],
    );
    let reflog = sandbox.git_out(
        &repo,
        &["reflog", "show", "--format=%gs", "refs/heads/feat"],
    );
    assert!(
        !reflog.is_empty() && !reflog.contains("branch: Created from"),
        "the fixture must leave feat's own commit and no creation record: {reflog:?}"
    );
    sandbox.gh_stand_in(&gh_answer("MERGED", Some("2026-10-02T10:00:00Z"), &tip));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "own work unreadable, a PR merged at the tip");
    ran.assert_stderr_has(
        "whether it has commits of its own is unknown",
        "the refusal says why",
    );
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat").as_deref(),
        Some(tip.as_str()),
        "the branch is untouched"
    );
    assert!(
        sandbox.gh_calls().is_empty(),
        "no gh process starts without own work"
    );
    assert_no_write(&sandbox.git_calls(), "A3 PR arm");
}

#[test]
fn s2_a4_gh_merged_at_the_branchs_own_head_proves_it() {
    // A4; L8 (`gh` reporting the PR merged at the branch's own head, one call).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.github_remote(&repo, &worktree, "feat");
    let Some(tip) = sandbox.branch_tip(&repo, "feat") else {
        panic!("feat must have a tip")
    };
    sandbox.gh_stand_in(&gh_answer("MERGED", Some("2026-10-02T10:00:00Z"), &tip));

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(0, "a PR merged at the branch's head");
    ran.assert_stderr_has("deleted branch feat", "the deletion is said");
    ran.assert_stderr_has("merged: PR #12", "the evidence is named");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        None,
        "the local branch is gone"
    );
    assert_eq!(sandbox.gh_calls().len(), 1, "gh is asked exactly once");
    assert_never_forced_or_remote(&sandbox.git_calls(), "A4");
    assert!(
        sandbox
            .git_answer(
                &repo,
                &[
                    "ls-remote",
                    "--heads",
                    &text(&sandbox.root().join("origin.git")),
                    "feat"
                ]
            )
            .is_some_and(|line| line.contains("refs/heads/feat")),
        "the remote branch is never deleted (L9)"
    );
}

#[test]
fn s2_a4_gh_merged_at_another_head_or_closed_refuses() {
    // A4; L8 (merged at another head proves nothing about this tip; closed is not merged).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.github_remote(&repo, &worktree, "feat");
    let tip = sandbox.branch_tip(&repo, "feat");

    sandbox.gh_stand_in(&gh_answer(
        "MERGED",
        Some("2026-10-02T10:00:00Z"),
        OTHER_OID,
    ));
    sandbox.forget_git_calls();
    let ran = sandbox.remove(&worktree, true);
    ran.assert_code(1, "a PR merged at another head");
    ran.assert_stderr_has("not proven merged", "the refusal says why");
    ran.assert_stderr_has("PR #12 was merged at", "the PR is named");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert_no_write(&sandbox.git_calls(), "A4 merged elsewhere");
    assert_eq!(sandbox.gh_calls().len(), 1, "one gh call for the command");

    sandbox.gh_stand_in(&gh_answer(
        "CLOSED",
        None,
        tip.as_deref().unwrap_or(OTHER_OID),
    ));
    sandbox.forget_git_calls();
    let ran = sandbox.remove(&worktree, true);
    ran.assert_code(1, "a closed PR");
    ran.assert_stderr_has("PR #12 is closed", "the PR is named");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert_no_write(&sandbox.git_calls(), "A4 closed");

    assert!(worktree.is_dir(), "the worktree is untouched");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
    assert_eq!(sandbox.gh_calls().len(), 1, "one gh call for the command");
}

#[test]
fn s2_a4_pull_requests_off_starts_no_gh() {
    // A4 (`[github] pull_requests = false` starts no `gh` process, ADR-0034).
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.github_remote(&repo, &worktree, "feat");
    let Some(tip) = sandbox.branch_tip(&repo, "feat") else {
        panic!("feat must have a tip")
    };
    sandbox.gh_stand_in(&gh_answer("MERGED", Some("2026-10-02T10:00:00Z"), &tip));
    sandbox.write_config("[github]\npull_requests = false\n");

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "pull requests off");
    ran.assert_stderr_has("not proven merged", "git alone does not prove it");
    assert!(sandbox.gh_calls().is_empty(), "no gh process starts");
    assert!(worktree.is_dir(), "the worktree is untouched");
}

#[test]
fn s2_a3_own_work_reset_out_of_the_tip_is_never_proven_even_when_the_older_commit_landed() {
    // A3/A2; L5 (own work is a fail-closed fact), the own-work rule (g)
    // (the NEWEST own-work record must be in the tip), review round 4 F-2. `feat` has two own
    // commits, is reset back to the older one, and exactly that older tree is landed on `main`.
    // An implementation reading the oldest own-work record instead would find it in the tip,
    // call the landed blobs proof and delete a branch whose newest work never landed.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    sandbox.commit(&worktree, "feat.txt", "one\n", "the older work");
    let older = sandbox.branch_tip(&repo, "feat");
    sandbox.commit(&worktree, "feat.txt", "two\n", "the newer work");
    sandbox.git(&worktree, &["reset", "-q", "--hard", "HEAD~1"]);
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        older,
        "the fixture must leave feat at its older own commit"
    );
    sandbox.commit(&repo, "feat.txt", "one\n", "the older tree, landed");
    let main = sandbox.branch_tip(&repo, "main");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "the newest own work is not in the tip");
    ran.assert_stderr_has(
        "whether it has commits of its own is unknown",
        "the refusal says why",
    );
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(worktree.is_dir(), "the folder is untouched");
    assert!(sandbox.listed(&repo, &worktree), "git still lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        older,
        "the branch is untouched"
    );
    assert_eq!(
        sandbox.branch_tip(&repo, "main"),
        main,
        "the base is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A3 own work reset out of the tip");
    sandbox.assert_no_data_dir("A3 own work reset out of the tip");
}

#[test]
fn s2_a2_a_branch_whose_newest_own_commit_is_its_landed_tip_is_deleted() {
    // A2; the positive control of the test above (review round 4 F-2): the same two own commits,
    // no reset, and the newest tree landed on `main` — proven, so both writes run.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    sandbox.commit(&worktree, "feat.txt", "one\n", "the older work");
    sandbox.commit(&worktree, "feat.txt", "two\n", "the newer work");
    sandbox.git(&repo, &["merge", "--squash", "feat"]);
    sandbox.git(&repo, &["commit", "-q", "-m", "squash"]);
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(0, "the newest own commit is the landed tip");
    ran.assert_stderr_has("deleted branch feat", "the deletion is said");
    ran.assert_stderr_has("merged: landed on main", "the evidence is named");
    assert!(!worktree.exists(), "the folder is gone");
    assert!(!sandbox.listed(&repo, &worktree), "git no longer lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        None,
        "the local branch is gone"
    );
    assert_never_forced_or_remote(&sandbox.git_calls(), "A2 newest own work landed");
}

#[test]
fn s2_a1_keeping_the_branch_starts_no_gh_even_with_a_github_upstream() {
    // A1; L23 (`gh` is asked only for `--delete-branch`), review
    // round 4 F-6. A clean unmerged worktree whose branch tracks a GitHub remote, and a recording
    // stand-in `gh` that would report its PR merged at the very tip: without `--delete-branch`
    // the worktree is removed, the branch kept, and no `gh` process starts.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.github_remote(&repo, &worktree, "feat");
    let Some(tip) = sandbox.branch_tip(&repo, "feat") else {
        panic!("feat must have a tip")
    };
    sandbox.gh_stand_in(&gh_answer("MERGED", Some("2026-10-02T10:00:00Z"), &tip));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(0, "a clean worktree, branch kept");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has("branch feat is kept", "the branch is said to be kept");
    assert!(!worktree.exists(), "the folder is gone");
    assert!(!sandbox.listed(&repo, &worktree), "git no longer lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat").as_deref(),
        Some(tip.as_str()),
        "the branch is kept, unmoved"
    );
    assert_eq!(
        sandbox.gh_calls(),
        Vec::<String>::new(),
        "no gh process starts without --delete-branch"
    );
    let calls = sandbox.git_calls();
    assert!(
        !calls.iter().any(|call| call.contains("branch -D")),
        "no branch deletion without --delete-branch: {calls:?}"
    );
    assert_never_forced_or_remote(&calls, "A1 with a GitHub upstream");
}

#[test]
fn s2_a5_the_main_checkout_is_refused_and_nothing_is_written() {
    // A5; L3 (the main checkout is never a target), R1.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let _worktree = sandbox.worktree(&repo, "feat");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&repo, false);

    ran.assert_code(1, "the main checkout");
    ran.assert_stderr_has("is the main checkout", "the refusal names it");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(repo.join(".git").is_dir(), "the repository is untouched");
    assert_no_write(&sandbox.git_calls(), "A5 main");
    sandbox.assert_no_data_dir("A5 main");
}

#[test]
fn s2_a5_a_detached_head_with_unreferenced_commits_is_refused() {
    // A5; ADR-0020 D10's gate, R3.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "det");
    sandbox.git(&worktree, &["checkout", "-q", "--detach"]);
    sandbox.commit(&worktree, "lost.txt", "lost\n", "only here");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "a detached HEAD with an unreferenced commit");
    ran.assert_stderr_has("commit(s) no branch, tag, or remote holds", "D10's words");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(
        worktree.join("lost.txt").is_file(),
        "the worktree is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 detached");
}

#[test]
fn s2_a5_a_gone_folder_is_refused() {
    // A5 ("a folder already gone"), R4.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "gone");
    if let Err(error) = std::fs::remove_dir_all(&worktree) {
        panic!("the worktree folder must be deletable: {error}");
    }
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "a gone folder");
    ran.assert_stderr_has("is already gone", "the refusal says so");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(
        sandbox.branch_tip(&repo, "gone").is_some(),
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 gone");
}

#[test]
fn s2_a5_a_dirty_worktree_is_gits_refusal_verbatim_and_nothing_else_happens() {
    // A5; L3 (git's own refusal is the gate, shown verbatim, never `-f`), W2/W7: no branch
    // deletion follows a removal git refused.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    write(&worktree.join("feat.txt"), "edited\n");
    write(&worktree.join("scratch.txt"), "untracked\n");
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "a dirty worktree");
    ran.assert_stderr_has("contains modified or untracked files", "git's own words");
    ran.assert_stderr_has(
        "git did not remove the worktree",
        "what agentlemancer read back",
    );
    ran.assert_stderr_has("it is still there", "what agentlemancer read back");
    assert!(
        worktree.join("scratch.txt").is_file(),
        "nothing in the worktree was lost"
    );
    assert_eq!(sandbox.branch_tip(&repo, "feat"), tip, "the branch is kept");
    // D7 (W7b): a branch is named only as read back after the error.
    let short: String = tip.as_deref().unwrap_or_default().chars().take(7).collect();
    ran.assert_stderr_has(
        &format!("branch feat is still there at {short}"),
        "the branch as read back after git's refusal",
    );
    let calls = sandbox.git_calls();
    assert!(
        !calls.iter().any(|call| call.contains("branch -D")),
        "no branch deletion after git refused: {calls:?}"
    );
    assert_never_forced_or_remote(&calls, "A5 dirty");
    sandbox.assert_no_data_dir("A5 dirty");
}

#[test]
fn s2_a5_a_raised_card_whose_liveness_cannot_be_read_refuses_like_a_living_agent() {
    // A5; L21 (a living agent refuses): with no readable mux a
    // Raised Card reads Unknown, which is alive — the removal fails closed.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    transcript(&sandbox, "s-parser", "fix the parser", &worktree);
    track(&sandbox, "s-parser");
    let state = sandbox.data_dir().join("state.json");
    let before = std::fs::read(&state).ok();
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "a Raised Card in the worktree");
    ran.assert_stderr_has(
        "an agent is still working in it — Slay it first",
        "L21's words",
    );
    ran.assert_stderr_has("fix the parser", "the agent is named");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert_eq!(
        std::fs::read(&state).ok(),
        before,
        "state.json is byte-identical"
    );
    assert_no_write(&sandbox.git_calls(), "A5 living");
}

#[test]
fn s2_a5_a_buried_session_whose_liveness_cannot_be_read_refuses_like_a_living_agent() {
    // A5; L21 (a living agent refuses — Raised or not), R2u: a Session the user Buried has no
    // Card, and with no readable mux Rule D cannot call it
    // Dead, so the removal fails closed and names it; its Bury is untouched.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    transcript(&sandbox, "s-ghost", "fix the ghost", &worktree);
    bury_record(&sandbox, "s-ghost");
    let state = sandbox.data_dir().join("state.json");
    let before = std::fs::read(&state).ok();
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "a Buried Session in the worktree");
    ran.assert_stderr_has(
        "an agent is still working in it — Slay it first",
        "L21's words",
    );
    ran.assert_stderr_has("fix the ghost", "the agent is named");
    ran.assert_stderr_has("Buried", "its standing is named");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert_eq!(
        std::fs::read(&state).ok(),
        before,
        "state.json is byte-identical"
    );
    assert_no_write(&sandbox.git_calls(), "A5 buried");
}

/// One Claude Code transcript for `session` filed under `filed_under`'s project folder (where
/// Claude Code files it), whose recorded `cwd` is `cwd` exactly as written — an empty or a
/// relative spelling included.
fn transcript_with_cwd(
    sandbox: &Sandbox,
    session: &str,
    prompt: &str,
    filed_under: &Path,
    cwd: &str,
) {
    let dir = sandbox
        .home()
        .join(".claude")
        .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
        .join(agentlemancer_agents::claude_code::project_dir_name(
            filed_under,
        ));
    let lines = format!(
        "{}\n{}\n",
        json!({ "type": "session", "cwd": cwd }),
        json!({ "type": "user", "cwd": cwd, "message": { "content": prompt } }),
    );
    write(
        &dir.join(format!(
            "{session}.{}",
            agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
        )),
        &lines,
    );
}

#[test]
fn s2_a5_a_living_session_whose_folder_is_empty_or_relative_refuses_as_unknown() {
    // A5; L21 fail-closed (`membership`, R16; review round 2,
    // F-2): a Session whose recorded folder is empty or relative has no observed place, so it may
    // be working in the worktree — read as unknown, never as "elsewhere". With no readable mux
    // the Raised Card reads Unknown (alive), so the removal refuses naming it and writes nothing.
    for (case, cwd) in [("empty", ""), ("relative", "repo-feat")] {
        let sandbox = Sandbox::new();
        let repo = sandbox.repo();
        let worktree = sandbox.worktree(&repo, "feat");
        transcript_with_cwd(&sandbox, "s-nowhere", "fix the unplaced", &worktree, cwd);
        track(&sandbox, "s-nowhere");
        let state = sandbox.data_dir().join("state.json");
        let before = std::fs::read(&state).ok();
        sandbox.forget_git_calls();

        let ran = sandbox.remove(&worktree, false);

        ran.assert_code(1, &format!("a living Session whose folder is {case}"));
        ran.assert_stderr_has(
            "could not tell whether an agent is working in it",
            &format!("R16's words ({case})"),
        );
        ran.assert_stderr_has("fix the unplaced", &format!("the agent is named ({case})"));
        ran.assert_stderr_has(
            "nothing was removed",
            &format!("nothing was written ({case})"),
        );
        assert!(worktree.is_dir(), "{case}: the worktree is untouched");
        assert!(
            sandbox.branch_tip(&repo, "feat").is_some(),
            "{case}: the branch is untouched"
        );
        assert_eq!(
            std::fs::read(&state).ok(),
            before,
            "{case}: state.json is byte-identical"
        );
        assert_no_write(&sandbox.git_calls(), &format!("A5 unplaced ({case})"));
    }
}

#[test]
fn s2_a7_a_tip_moved_during_the_removal_keeps_the_branch_and_says_why() {
    // A7 (the tip re-read immediately before `branch -D`), B4. The
    // wrapper moves `feat` to a commit with the same tree while git removes the worktree, so the
    // removal still succeeds and only the branch's proof is stale.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    let moved = sandbox.git_out(
        &repo,
        &[
            "commit-tree",
            "feat^{tree}",
            "-p",
            "feat",
            "-m",
            "moved meanwhile",
        ],
    );
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'worktree remove'*) '{}' -C '{}' update-ref refs/heads/feat {moved} ;; esac",
        text(&sandbox.real_git),
        text(&repo)
    ));

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "an asked deletion that did not happen");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has("branch feat is kept: its tip moved from", "why it is kept");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat").as_deref(),
        Some(moved.as_str()),
        "the branch is kept at its new tip"
    );
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("branch -D")),
        "no deletion of a moved branch"
    );
}

#[test]
fn s2_a7_a_base_moved_during_the_removal_keeps_the_branch_and_says_why() {
    // A7 (the proof is a function of the tip and the base), B10:
    // `feat`'s tip never moves, but `main` is reset back over its squash commit while git removes
    // the worktree, so the landed proof shown no longer holds and the branch is kept.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    let tip = sandbox.branch_tip(&repo, "feat");
    let before_squash = sandbox.git_out(&repo, &["rev-parse", "main~1"]);
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'worktree remove'*) '{}' -C '{}' update-ref refs/heads/main {before_squash} ;; esac",
        text(&sandbox.real_git),
        text(&repo)
    ));

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "an asked deletion that did not happen");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has(
        "branch feat is kept: the base main moved from",
        "why it is kept",
    );
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is kept at its proven tip"
    );
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("branch -D")),
        "no deletion against a moved base"
    );
}

#[test]
fn s2_a10_foreign_text_in_the_report_and_gits_words_is_inert() {
    // A10; ADR-0026 (another program's bytes reach a terminal only through the inert boundary):
    // a folder name with an escape byte, in git's refusal and in agentlemancer's own lines.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.root().join("repo-\u{1b}[31mred");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "red",
            &text(&worktree),
            "main",
        ],
    );
    write(&worktree.join("scratch.txt"), "untracked\n");

    let ran = sandbox.remove(&worktree, false);
    ran.assert_code(1, "git refuses a dirty worktree named with an escape");
    assert!(
        !ran.stdout.contains('\u{1b}'),
        "a raw escape reached stdout: {ran:?}"
    );
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a raw escape reached stderr: {ran:?}"
    );
    ran.assert_stderr_has("<U+001B>", "the escape is shown, encoded");

    if let Err(error) = std::fs::remove_file(worktree.join("scratch.txt")) {
        panic!("the untracked file must be removable: {error}");
    }
    let ran = sandbox.remove(&worktree, false);
    ran.assert_code(0, "the clean worktree named with an escape is removed");
    assert!(
        !ran.stdout.contains('\u{1b}'),
        "a raw escape reached stdout: {ran:?}"
    );
    assert!(
        !ran.stderr.contains('\u{1b}'),
        "a raw escape reached stderr: {ran:?}"
    );
    ran.assert_stderr_has("<U+001B>", "the removed path is shown, encoded");
    assert!(!worktree.exists(), "the folder is gone");
}

/// Restores a folder's mode when a test ends, however it ends, so the temp dir can be cleaned
/// up and the worktree inspected.
struct ModeGuard(PathBuf);

impl Drop for ModeGuard {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// Every entry under `dir`, relative, with each file's bytes (`None` for a folder), sorted.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(root: &Path, dir: &Path, into: &mut BTreeMap<PathBuf, Option<Vec<u8>>>) {
        let entries = match std::fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) => panic!("{} must be listable: {error}", dir.display()),
        };
        for entry in entries {
            let path = match entry {
                Ok(entry) => entry.path(),
                Err(error) => panic!("{} must be listable: {error}", dir.display()),
            };
            let relative = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
            if path.is_dir() {
                into.insert(relative, None);
                walk(root, &path, into);
            } else {
                match std::fs::read(&path) {
                    Ok(bytes) => into.insert(relative, Some(bytes)),
                    Err(error) => panic!("{} must be readable: {error}", path.display()),
                };
            }
        }
    }
    let mut into = BTreeMap::new();
    walk(dir, dir, &mut into);
    into
}

#[test]
fn s2_a5_a_folder_that_cannot_be_read_is_refused_as_unread_never_as_gone() {
    // A5, A10; design review 2 D7, R4u: ADR-0032's "folder exists"
    // reads a permission denial as Unknown, never as gone, and the refusal says which.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let locked = sandbox.root().join("locked");
    let worktree = locked.join("repo-feat");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "feat",
            &text(&worktree),
            "main",
        ],
    );
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    if let Err(error) = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)) {
        panic!("the worktree's parent must be lockable: {error}");
    }
    let guard = ModeGuard(locked.clone());
    assert!(
        std::fs::metadata(&worktree).is_err(),
        "the worktree's metadata must be unreadable at mode 000 (is the test running as root?)"
    );
    let ran = sandbox.remove(&worktree, false);
    drop(guard);

    ran.assert_code(1, "an unreadable folder");
    ran.assert_stderr_has("could not read the folder", "R4u: unreadable, said as such");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(
        !ran.stderr.contains("already gone"),
        "an unreadable folder is never reported gone: {ran:?}"
    );
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert!(sandbox.listed(&repo, &worktree), "git still lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 unreadable folder");
}

#[test]
fn s2_a5_a_worktree_probe_that_fails_is_refused_as_unread_never_as_not_a_worktree() {
    // A5, A10; design review 2 D7, R5u: `resolve`'s error
    // (here exit 1 — not git's not-a-repository 128) is "git could not say", never "not a
    // worktree".
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'-C {} rev-parse --path-format=absolute --show-toplevel'*) \
         printf 'fatal: the probe was refused\\n' >&2; exit 1 ;; esac",
        text(&worktree)
    ));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "a worktree git could not answer about");
    ran.assert_stderr_has("could not tell whether", "R5u: git could not say");
    ran.assert_stderr_has("the probe was refused", "git's own words are named");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(
        !ran.stderr.contains("is not a linked worktree's own folder"),
        "a failed probe is never reported as an answer: {ran:?}"
    );
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert_no_write(&sandbox.git_calls(), "A5 failed probe");
}

#[test]
fn s2_a10_a_failed_removal_whose_branch_vanished_says_so_and_never_that_it_is_kept() {
    // A10; design review 2 D7, W7b: after git refuses, the branch is
    // read back before it is named. The wrapper lets git refuse (dirty), then deletes the branch
    // ref beside it — agentlemancer must say what it reads, not what it planned.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    write(&worktree.join("scratch.txt"), "untracked\n");
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'worktree remove'*) '{git}' \"$@\"; status=$?; \
         '{git}' -C '{repo}' update-ref -d refs/heads/feat; exit $status ;; esac",
        git = text(&sandbox.real_git),
        repo = text(&repo)
    ));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "git refused the removal");
    ran.assert_stderr_has("contains modified or untracked files", "git's own words");
    ran.assert_stderr_has("git did not remove the worktree", "W2, read back");
    ran.assert_stderr_has(
        "branch feat is no longer there, though agentlemancer did not delete it",
        "W7b: the branch as read back",
    );
    assert!(
        !ran.stderr.contains("branch feat is kept") && !ran.stderr.contains("still there at"),
        "a branch that is gone is never reported kept: {ran:?}"
    );
    assert!(worktree.join("scratch.txt").is_file(), "nothing was lost");
    assert!(
        sandbox.branch_tip(&repo, "feat").is_none(),
        "the fixture deleted it"
    );
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("branch -D")),
        "agentlemancer deleted nothing"
    );
}

#[test]
fn s2_a10_a_failed_removal_whose_listing_and_branch_cannot_be_read_says_unknown() {
    // A10; design review 2 D7, W6 and W7b: git refuses (dirty), and from
    // then on every listing and ref read fails. The report says the removal's outcome and the
    // branch are unknown, and states the folder it could read.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    write(&worktree.join("scratch.txt"), "untracked\n");
    let tip = sandbox.branch_tip(&repo, "feat");
    let mark = sandbox.root().join("removal-attempted");
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'worktree remove'*) : > '{mark}' ;; \
         *'worktree list'*|*'for-each-ref'*|*'rev-parse'*|*'show-ref'*) \
         if [ -e '{mark}' ]; then printf 'fatal: the read was refused\\n' >&2; exit 1; fi ;; esac",
        mark = text(&mark)
    ));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, false);

    ran.assert_code(1, "git refused the removal");
    ran.assert_stderr_has("contains modified or untracked files", "git's own words");
    ran.assert_stderr_has(
        "was removed is unknown",
        "W6: the listing could not be read",
    );
    ran.assert_stderr_has("its folder is there", "W6: the folder it could read");
    ran.assert_stderr_has(
        "whether branch feat is still there is unknown",
        "W7b: the branch could not be read",
    );
    assert!(
        !ran.stderr.contains("branch feat is kept") && !ran.stderr.contains("still there at"),
        "an unread branch is never reported kept: {ran:?}"
    );
    assert!(worktree.join("scratch.txt").is_file(), "nothing was lost");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
}

#[test]
fn s2_a5_a_refusal_and_a_removal_create_nothing_in_an_existing_data_dir() {
    // A5, A1; design review 2 D9: the headless tick reads the store and
    // the event log without creating anything — no `events/` appears beside `state.json`, on a
    // refusal or on a removal that Buries nothing.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.unmerged(&repo, "feat");
    record(&sandbox, &[], &[]);
    let before = tree(&sandbox.data_dir());
    assert_eq!(
        before.keys().cloned().collect::<Vec<_>>(),
        vec![PathBuf::from("state.json")],
        "the fixture's data dir holds state.json alone"
    );

    let ran = sandbox.remove(&repo, false);
    ran.assert_code(1, "the main checkout");
    ran.assert_stderr_has("is the main checkout", "the refusal names it");
    assert_eq!(
        tree(&sandbox.data_dir()),
        before,
        "a refusal changes nothing in the data dir"
    );

    let ran = sandbox.remove(&worktree, false);
    ran.assert_code(0, "a clean linked worktree with no Session in it");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        tree(&sandbox.data_dir()),
        before,
        "a removal that Buries nothing changes nothing in the data dir"
    );
}

#[test]
fn s2_help_names_worktree_remove() {
    // A11; L14/L23 (the spelling is public surface).
    let sandbox = Sandbox::new();
    let ran = sandbox.gentle(&["--help"]);
    ran.assert_code(0, "--help");
    assert!(
        ran.stdout
            .contains("agentlemancer worktree remove <path> [--delete-branch]"),
        "--help must list the verb: {}",
        ran.stdout
    );
}

#[test]
fn s2_a5_a_worktree_with_another_worktree_inside_it_is_refused() {
    // A5; review round 1 F-1/F-4, R13: `git worktree remove` deletes a
    // worktree's ignored files with it, so a linked worktree nested under an ignored folder of the
    // target would go with it, uncommitted work and all — while the parent reads clean to git.
    // Longest-prefix membership says which worktree an agent belongs to, never what is deleted.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let parent = sandbox.worktree(&repo, "feat");
    sandbox.commit(&parent, ".gitignore", "child/\n", "ignore the child");
    let child = parent.join("child");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "child",
            &text(&child),
            "main",
        ],
    );
    write(&child.join("uncommitted-agent-work"), "precious\n");
    assert_eq!(
        sandbox.git_out(&parent, &["status", "--porcelain"]),
        "",
        "the fixture: the parent must read clean to git, its child being ignored content"
    );
    let before = tree(&child);
    let feat = sandbox.branch_tip(&repo, "feat");
    let child_tip = sandbox.branch_tip(&repo, "child");
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&parent, false);

    ran.assert_code(1, "a worktree with another worktree inside it");
    ran.assert_stderr_has("is inside it", "R13: the nested worktree is the reason");
    ran.assert_stderr_has(&text(&child), "R13 names the nested worktree");
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert_eq!(
        tree(&child),
        before,
        "the nested worktree's files, its uncommitted work included, are untouched"
    );
    assert!(parent.is_dir(), "the parent is untouched");
    assert!(sandbox.listed(&repo, &parent), "git still lists the parent");
    assert!(sandbox.listed(&repo, &child), "git still lists the child");
    assert_eq!(sandbox.branch_tip(&repo, "feat"), feat, "feat is untouched");
    assert_eq!(
        sandbox.branch_tip(&repo, "child"),
        child_tip,
        "child is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 nested worktree");
    sandbox.assert_no_data_dir("A5 nested worktree");
}

#[test]
fn s2_a5_an_agent_whose_folder_is_a_symlink_to_the_worktree_refuses_like_one_in_it() {
    // A5; L21, review round 1 F-2/F-4 (`membership`): identity is physical. A
    // never-Raised Session whose recorded folder is a symlink to the worktree works in the folder
    // the removal would delete; with no readable mux it reads Undecided, exactly as the same
    // Session spelled canonically does; asked by either spelling, the removal refuses. Control:
    // `s2_a5_a_buried_session_whose_liveness_cannot_be_read_refuses_like_a_living_agent`.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    let alias = sandbox.root().join("alias");
    if let Err(error) = std::os::unix::fs::symlink(&worktree, &alias) {
        panic!("the alias must be creatable: {error}");
    }
    transcript(&sandbox, "s-alias", "fix through the alias", &alias);
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    for (asked, spelling) in [(&worktree, "the real path"), (&alias, "the symlink")] {
        let ran = sandbox.remove(asked, false);

        ran.assert_code(1, &format!("an aliased agent, asked by {spelling}"));
        ran.assert_stderr_has(
            "an agent is still working in it — Slay it first",
            &format!("L21's words, asked by {spelling}"),
        );
        ran.assert_stderr_has(
            "fix through the alias",
            &format!("the agent is named, asked by {spelling}"),
        );
        ran.assert_stderr_has("nothing was removed", "nothing was written");
        assert!(worktree.is_dir(), "the worktree is untouched ({spelling})");
        assert!(
            sandbox.listed(&repo, &worktree),
            "git still lists it ({spelling})"
        );
    }
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 aliased agent");
    sandbox.assert_no_data_dir("A5 aliased agent");
}

/// A living stand-in Claude Code process with no Catalog entry: its interpreter is a symlink to the
/// system shell named `claude` (so the process lister attributes it to Claude Code), it is started in
/// `folder`, writes Claude Code's status record `<home>/.claude/sessions/<pid>.json` (`pid`,
/// `sessionId` and `cwd`, its launch folder) and nothing else — no transcript, no hook — then prints
/// `ready` and waits on stdin. Killed when dropped.
struct StandIn {
    child: std::process::Child,
    record: PathBuf,
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_file(&self.record);
    }
}

fn stand_in(sandbox: &Sandbox, session: &str, folder: &Path) -> StandIn {
    use std::io::BufRead as _;
    let root = sandbox.root();
    let libexec = root.join("libexec");
    if let Err(error) = std::fs::create_dir_all(&libexec) {
        panic!("the stand-in's folder must be creatable: {error}");
    }
    let interpreter = libexec.join("claude");
    if !interpreter.exists()
        && let Err(error) = std::os::unix::fs::symlink("/bin/sh", &interpreter)
    {
        panic!("the stand-in's interpreter must link: {error}");
    }
    let script = root.join("claude-stand-in");
    write_executable(
        &script,
        &format!(
            "#!{}\nsessions=\"$2\"\nmkdir -p \"$sessions\"\n\
             printf '{{\"pid\":%s,\"sessionId\":\"%s\",\"cwd\":\"%s\"}}\\n' \"$$\" \"$1\" \"$PWD\" > \"$sessions/$$.json\"\n\
             printf 'ready\\n'\nread -r line\n",
            text(&interpreter)
        ),
    );
    let mut child = match Command::new(&script)
        .arg(session)
        .arg(sandbox.home().join(".claude/sessions"))
        .current_dir(folder)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => panic!("the stand-in must start: {error}"),
    };
    let Some(stdout) = child.stdout.take() else {
        panic!("the stand-in must have a piped stdout");
    };
    let mut line = String::new();
    match std::io::BufReader::new(stdout).read_line(&mut line) {
        Ok(_) if line.trim() == "ready" => {}
        other => panic!("the stand-in must say ready: {other:?} {line:?}"),
    }
    let record = sandbox
        .home()
        .join(".claude/sessions")
        .join(format!("{}.json", child.id()));
    StandIn { child, record }
}

#[test]
fn s2_a2_a_status_only_process_is_placed_by_its_working_folder_in_the_headless_removal() {
    // Slice 2 (S-15): `gentle worktree remove` reads the same live working folder as `d`.
    // A living Claude Code process with no Catalog entry and a status record only has no recorded
    // folder; its working folder alone places it. In the target it refuses as working in it; in
    // another worktree the removal goes ahead. Dropping the working folders from the headless
    // tick leaves both unresolved, so the second removal is refused.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let target = sandbox.worktree(&repo, "feat");
    let other = sandbox.worktree(&repo, "other");
    // The `gentle` child's `PATH` holds only `gentle-bin`; the process table needs the host's `ps`.
    let ps = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|entry| entry.join("ps"))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("the test host must provide ps"));
    if let Err(error) = std::os::unix::fs::symlink(&ps, sandbox.root().join("gentle-bin/ps")) {
        panic!("the fixture PATH must link ps: {error}");
    }
    // Buried, as the issue's world has it: no Card, no Catalog entry.
    bury_record(&sandbox, "0e80c1aa-5b2e-4c1d-9a7f-3d0c8e1b2a40");
    sandbox.forget_git_calls();

    {
        let _inside = stand_in(&sandbox, "0e80c1aa-5b2e-4c1d-9a7f-3d0c8e1b2a40", &target);
        let ran = sandbox.remove(&target, false);
        ran.assert_code(1, "a status-only process working in the target");
        ran.assert_stderr_has(
            "an agent is still working in it — Slay it first",
            "the process is found in the target by its working folder",
        );
        ran.assert_stderr_has("nothing was removed", "nothing was written");
        assert!(target.is_dir(), "the worktree is untouched");
        assert_no_write(&sandbox.git_calls(), "a status-only process inside");
    }

    let _elsewhere = stand_in(&sandbox, "0e80c1aa-5b2e-4c1d-9a7f-3d0c8e1b2a40", &other);
    let ran = sandbox.remove(&target, false);
    ran.assert_code(0, "a status-only process working in another worktree");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    assert!(!target.exists(), "the folder is gone");
    assert!(other.is_dir(), "the other worktree is untouched");
}

#[test]
fn s2_a5_an_unreadable_session_catalog_refuses_as_unknown_never_as_empty() {
    // A5, A10; L21, review round 1 F-3/F-4, R17: an unreadable store
    // says nothing about who works in the worktree, so it is never read as "no agent". A1 is the
    // control for an absent store (no `.claude` at all: removed), and the canonical living-agent
    // refusals the control for a readable one.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.worktree(&repo, "feat");
    transcript(&sandbox, "s-hidden", "work nobody can list", &worktree);
    let projects = sandbox
        .home()
        .join(".claude")
        .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME);
    let tip = sandbox.branch_tip(&repo, "feat");
    sandbox.forget_git_calls();

    if let Err(error) = std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o000))
    {
        panic!("the transcripts folder must be lockable: {error}");
    }
    let guard = ModeGuard(projects.clone());
    assert!(
        std::fs::read_dir(&projects).is_err(),
        "the transcripts folder must be unlistable at mode 000 (is the test running as root?)"
    );
    let ran = sandbox.remove(&worktree, false);
    drop(guard);

    ran.assert_code(1, "an unreadable Catalog");
    ran.assert_stderr_has("could not read", "R17: the store, said unread");
    ran.assert_stderr_has(
        "whether an agent is working in it is unknown",
        "R17: absence is not concluded",
    );
    ran.assert_stderr_has("nothing was removed", "nothing was written");
    assert!(
        !ran.stderr.contains("removed the worktree"),
        "an unread Catalog never lets the removal run: {ran:?}"
    );
    assert!(worktree.is_dir(), "the worktree is untouched");
    assert!(sandbox.listed(&repo, &worktree), "git still lists it");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        tip,
        "the branch is untouched"
    );
    assert_no_write(&sandbox.git_calls(), "A5 unreadable Catalog");
    sandbox.assert_no_data_dir("A5 unreadable Catalog");
}

#[test]
fn s2_a7_a_branch_whose_tip_cannot_be_re_read_is_not_deleted_and_said_unknown() {
    // A7, A10; review round 1 F-7, B7: the removal succeeds, then every
    // ref read fails, so the proof cannot be re-checked and the branch's existence was not read.
    // agentlemancer deletes nothing and says what it did and what is unknown — never "is kept".
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    let tip = sandbox.branch_tip(&repo, "feat");
    let mark = sandbox.root().join("removal-attempted");
    sandbox.git_wrapper(&format!(
        "case \"$*\" in *'worktree remove'*) : > '{mark}' ;; \
         *'for-each-ref'*|*'rev-parse'*|*'show-ref'*|*'symbolic-ref'*) \
         if [ -e '{mark}' ]; then printf 'fatal: the read was refused\\n' >&2; exit 1; fi ;; esac",
        mark = text(&mark)
    ));
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(1, "an asked deletion that could not be re-checked");
    ran.assert_stderr_has("removed the worktree", "the removal is said");
    ran.assert_stderr_has(
        "agentlemancer did not delete branch feat: its tip could not be re-read",
        "B7: what agentlemancer did",
    );
    ran.assert_stderr_has(
        "whether it is still there is unknown",
        "B7: what is unknown",
    );
    assert!(
        !ran.stderr.contains("branch feat is kept"),
        "an unread branch is never reported kept: {ran:?}"
    );
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(sandbox.branch_tip(&repo, "feat"), tip, "feat is at its tip");
    assert!(
        !sandbox
            .git_calls()
            .iter()
            .any(|call| call.contains("branch -D")),
        "no deletion without a re-checked proof"
    );
}

/// Every hook git knows, by its file name in the hooks folder.
const EVERY_HOOK: [&str; 21] = [
    "applypatch-msg",
    "pre-applypatch",
    "post-applypatch",
    "pre-commit",
    "pre-merge-commit",
    "prepare-commit-msg",
    "commit-msg",
    "post-commit",
    "pre-rebase",
    "post-checkout",
    "post-merge",
    "pre-push",
    "pre-receive",
    "update",
    "proc-receive",
    "post-receive",
    "post-update",
    "reference-transaction",
    "push-to-checkout",
    "pre-auto-gc",
    "post-rewrite",
];

#[test]
fn s2_a10_neither_write_of_a_removal_runs_a_repository_hook() {
    // A10; intent ("only create runs the user's hooks"): the removal runs none, measured, and
    // `-c core.hooksPath=/dev/null` is on `branch -D`; review round 3 F-2.
    // Every hook git knows is installed in the repository's hooks folder after the fixture is
    // built; each one, if run, appends its name and arguments to a marker. A removal with a
    // proven deletion must leave the marker absent.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let worktree = sandbox.squash_landed(&repo, "feat");
    let marker = sandbox.root().join("hooks-ran.log");
    let hooks = repo.join(".git/hooks");
    if let Err(error) = std::fs::create_dir_all(&hooks) {
        panic!("the hooks folder must be creatable: {error}");
    }
    for hook in EVERY_HOOK {
        let path = hooks.join(hook);
        write_executable(
            &path,
            &format!(
                "#!/bin/sh\nprintf '%s %s\\n' '{hook}' \"$*\" >> '{}'\nexit 0\n",
                text(&marker)
            ),
        );
    }
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(
        0,
        "a squash-landed branch with --delete-branch and hooks installed",
    );
    ran.assert_stderr_has("deleted branch feat", "the deletion is said");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, "feat"),
        None,
        "the local branch is gone"
    );
    let ran_hooks = std::fs::read_to_string(&marker).unwrap_or_default();
    assert!(
        ran_hooks.is_empty(),
        "no repository hook may run during a removal or a branch deletion, ran: {ran_hooks:?}"
    );
    sandbox.assert_no_data_dir("A10 hooks");
}

#[test]
fn s2_a2_a_proven_branch_whose_name_begins_with_a_dash_is_deleted_not_read_as_an_option() {
    // A2, A10 (the branch operand behind `--`), review round 3 F-8. A ref
    // `refs/heads/--show-current` is a valid branch git lists for a worktree; created with a
    // creation record, given one own commit and squash-landed on `main`, it is proven merged, so
    // `--delete-branch` must delete it — not hand `--show-current` to `git branch` as an option.
    let sandbox = Sandbox::new();
    let repo = sandbox.repo();
    let branch = "--show-current";
    let reference = format!("refs/heads/{branch}");
    sandbox.git(
        &repo,
        &[
            "update-ref",
            "-m",
            "branch: Created from main",
            &reference,
            "main",
        ],
    );
    let worktree = sandbox.root().join("repo-dash");
    sandbox.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            &text(&worktree),
            "main",
        ],
    );
    sandbox.git(&worktree, &["symbolic-ref", "HEAD", &reference]);
    sandbox.commit(&worktree, "dash.txt", "work\n", "the work");
    sandbox.git(&repo, &["merge", "--squash", &reference]);
    sandbox.git(&repo, &["commit", "-q", "-m", "squash"]);
    assert!(
        sandbox
            .git_out(&repo, &["worktree", "list", "--porcelain"])
            .lines()
            .any(|line| line == format!("branch {reference}")),
        "the fixture: git lists the worktree on {reference}"
    );
    sandbox.forget_git_calls();

    let ran = sandbox.remove(&worktree, true);

    ran.assert_code(
        0,
        "a proven branch named --show-current with --delete-branch",
    );
    ran.assert_stderr_has("merged: landed on main", "the evidence is named");
    assert!(!worktree.exists(), "the folder is gone");
    assert_eq!(
        sandbox.branch_tip(&repo, branch),
        None,
        "the local branch {branch} is gone"
    );
    let calls = sandbox.git_calls();
    assert!(
        calls
            .iter()
            .any(|call| call.ends_with(&format!("branch -D -- {branch}"))),
        "the branch operand follows `--`: {calls:?}"
    );
    assert_never_forced_or_remote(&calls, "A2 dash");
    sandbox.assert_no_data_dir("A2 dash");
}
