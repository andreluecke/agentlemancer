//! `GitWorktreeRemover::remove` and `RepoProbe::detached_head_facts`, against real repositories
//! (`ADR-0020`, D9, D10, D16 — F8-I3).
//!
//! Local substitution, not a mock (ARCHITECTURE.md "Dependency strategy"): every test builds a
//! real `git init`/`git worktree add` tree in its own temp directory, mirroring
//! `repo_probe.rs`'s own `Sandbox` pattern exactly, because a worktree's dirty/clean/detached
//! shape is the risk under test and a mock would only restate what we already believe.

use agentlemancer_core::domain::WorktreeTarget;
use agentlemancer_core::ports::WorktreeRemover;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_system::worktree_remove::GitWorktreeRemover;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// Set (to the fixture's root) only in the isolated child.
const ROOT_VARIABLE: &str = "AGENTLEMANCER_ISOLATED_TEST_ROOT";

/// The six roots an isolated child holds, as `(variable, directory under the root)`.
const ROOTS: [(&str, &str); 6] = [
    ("HOME", "home"),
    ("XDG_CONFIG_HOME", "xdg/config"),
    ("XDG_DATA_HOME", "xdg/data"),
    ("XDG_CACHE_HOME", "xdg/cache"),
    ("XDG_STATE_HOME", "xdg/state"),
    ("PI_CODING_AGENT_DIR", "omp"),
];

/// A re-run of this test binary with a **cleared, explicitly rebuilt** environment whose `HOME`,
/// the four XDG roots and `PI_CODING_AGENT_DIR` are directories under `root`, so nothing of the
/// operator's roots reaches an adapter's child however the suite is launched.
fn isolated_command(root: &Path) -> Command {
    let exe = ok(
        std::env::current_exe(),
        "finding this test binary's own path",
    );
    let mut command = Command::new(exe);
    command
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env(ROOT_VARIABLE, root);
    for (variable, under) in ROOTS {
        let directory = root.join(under);
        ok(std::fs::create_dir_all(&directory), "creating a root");
        command.env(variable, directory);
    }
    command
}

/// In the outer test process: re-runs the test `name` in the isolated child, asserts it passed
/// and returns `None` (the caller returns). In the child: returns the fixture's root.
fn isolated(name: &str) -> Option<PathBuf> {
    if let Ok(root) = std::env::var(ROOT_VARIABLE) {
        return Some(PathBuf::from(root));
    }
    let root = ok(TempDir::new(), "a fixture root");
    let output = ok(
        isolated_command(root.path())
            .args(["--exact", name, "--test-threads=1"])
            .output(),
        "the isolated child",
    );
    assert!(
        output.status.success(),
        "{name} in its isolated environment:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    // `--exact` of a name that does not exist passes with zero tests: say so.
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("1 passed"),
        "the isolated child ran no test named {name}"
    );
    None
}

/// Asserts that `dump` (an `env` dump the adapter's own child wrote) holds exactly the fixture's
/// six roots under `root`.
fn assert_roots(dump: &Path, root: &Path) {
    let env = ok(
        std::fs::read_to_string(dump),
        "the child's environment dump",
    );
    for (variable, under) in ROOTS {
        let expected = format!("{variable}={}", root.join(under).display());
        assert!(
            env.lines().any(|line| line == expected),
            "the adapter's child must hold {expected}:\n{env}"
        );
    }
}

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what} must succeed, got Err({error:?})"),
    }
}

struct Sandbox {
    dir: TempDir,
    root: PathBuf,
}

impl Sandbox {
    fn new() -> Self {
        let dir = ok(TempDir::new(), "creating a temp dir");
        let root = ok(dir.path().canonicalize(), "canonicalizing the temp dir");
        Self { dir, root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    /// The production probe with an environment of its own: `PATH` to find git, and `HOME`,
    /// `XDG_CONFIG_HOME` and both git config scopes inside the sandbox, so the user's
    /// `~/.gitconfig` never reaches it.
    fn probe(&self) -> RepoProbe {
        let home = self.dir.path();
        RepoProbe::with_env(vec![
            ("PATH".into(), std::env::var_os("PATH").unwrap_or_default()),
            ("HOME".into(), home.as_os_str().to_owned()),
            ("XDG_CONFIG_HOME".into(), home.join("xdg-config").into()),
            (
                "GIT_CONFIG_GLOBAL".into(),
                home.join("absent-gitconfig").into(),
            ),
            ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ])
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let absent = self.dir.path().join("absent-gitconfig");
        let output = ok(
            Command::new("git")
                .args(args)
                .current_dir(cwd)
                .env("HOME", self.dir.path())
                .env("GIT_CONFIG_GLOBAL", &absent)
                .env("GIT_CONFIG_SYSTEM", &absent)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_TERMINAL_PROMPT", "0")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .output(),
            "running git",
        );
        assert!(
            output.status.success(),
            "`git {args:?}` in {} failed: {}",
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn repository(&self, name: &str) -> PathBuf {
        let root = self.root.join(name);
        ok(std::fs::create_dir_all(&root), "creating a folder");
        self.git(&root, &["init", "--quiet", "--initial-branch=main"]);
        self.git(
            &root,
            &["config", "--local", "user.name", "agentlemancer tests"],
        );
        self.git(
            &root,
            &[
                "config",
                "--local",
                "user.email",
                "tests@agentlemancer.invalid",
            ],
        );
        self.git(&root, &["config", "--local", "commit.gpgsign", "false"]);
        self.git(
            &root,
            &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
        );
        root
    }

    fn worktree(&self, repository: &Path, name: &str, branch: &str) -> PathBuf {
        let path = self.root.join(name);
        let printable = path.display().to_string();
        self.git(
            repository,
            &["worktree", "add", "--quiet", "-b", branch, &printable],
        );
        path
    }
}

// ---------------------------------------------------------------------------------------
// GitWorktreeRemover::remove (A6, A8, D9)
// ---------------------------------------------------------------------------------------

#[test]
fn a_clean_worktree_is_actually_removed_from_disk() {
    if isolated("a_clean_worktree_is_actually_removed_from_disk").is_none() {
        return;
    }
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-1234");
    assert!(worktree_path.exists());

    let Some(target) = WorktreeTarget::for_test(repo.clone(), worktree_path.clone()) else {
        panic!("distinct root/toplevel must mint");
    };
    let remover = GitWorktreeRemover::on_path();

    let outcome = remover.remove(&target);

    assert!(
        outcome.is_ok(),
        "a clean worktree must remove cleanly: {outcome:?}"
    );
    assert!(
        !worktree_path.exists(),
        "the worktree's own folder must actually be gone from disk"
    );
    let _ = sandbox.path();
}

#[test]
fn a_dirty_worktree_is_refused_by_git_and_left_on_disk() {
    if isolated("a_dirty_worktree_is_refused_by_git_and_left_on_disk").is_none() {
        return;
    }
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-dirty");
    ok(
        std::fs::write(worktree_path.join("untracked.txt"), b"hello"),
        "writing an untracked file",
    );

    let Some(target) = WorktreeTarget::for_test(repo, worktree_path.clone()) else {
        panic!("distinct root/toplevel must mint");
    };
    let remover = GitWorktreeRemover::on_path();

    let outcome = remover.remove(&target);

    assert!(
        outcome.is_err(),
        "git itself must refuse a worktree with untracked files, with no -f (D9)"
    );
    assert!(
        worktree_path.exists(),
        "a refused removal must leave the worktree exactly as it was"
    );
}

#[test]
fn removal_never_appends_a_force_flag_even_when_git_would_have_accepted_one() {
    // The structural guarantee `remove_argv` already proves (A6) exercised through the real
    // adapter: a dirty worktree stays refused rather than being coaxed through with `-f`.
    if isolated("removal_never_appends_a_force_flag_even_when_git_would_have_accepted_one")
        .is_none()
    {
        return;
    }
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-force");
    ok(
        std::fs::write(worktree_path.join("dirty.txt"), b"x"),
        "writing an untracked file",
    );
    let Some(target) = WorktreeTarget::for_test(repo, worktree_path.clone()) else {
        panic!("distinct root/toplevel must mint");
    };

    let outcome = GitWorktreeRemover::on_path().remove(&target);

    assert!(outcome.is_err());
    assert!(worktree_path.exists(), "never forced through");
}

#[test]
fn a_gone_folder_is_reported_structurally_not_as_a_command_failure() {
    if isolated("a_gone_folder_is_reported_structurally_not_as_a_command_failure").is_none() {
        return;
    }
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-gone");
    ok(
        std::fs::remove_dir_all(&worktree_path),
        "removing the worktree folder out from under agentlemancer",
    );

    let Some(target) = WorktreeTarget::for_test(repo, worktree_path) else {
        panic!("distinct root/toplevel must mint");
    };

    let outcome = GitWorktreeRemover::on_path().remove(&target);

    match outcome {
        Err(agentlemancer_core::ports::WorktreeRemoveError::FolderGone { .. }) => {}
        other => panic!("a vanished worktree folder must be FolderGone, structurally: {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------
// RepoProbe::detached_head_facts (A7, D10, F8-I4)
// ---------------------------------------------------------------------------------------

#[test]
fn an_ordinary_branch_checkout_has_zero_unreferenced_commits() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");

    let facts = ok(
        sandbox.probe().detached_head_facts(&repo),
        "probing an ordinary branch checkout",
    );

    assert_eq!(
        facts.unreferenced_commits, 0,
        "every commit on a checked-out branch is reachable via that branch"
    );
}

#[test]
fn a_detached_head_with_an_extra_commit_has_a_positive_count() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    sandbox.git(&repo, &["checkout", "--quiet", "--detach", "HEAD"]);
    sandbox.git(
        &repo,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "detached commit",
        ],
    );

    let facts = ok(
        sandbox.probe().detached_head_facts(&repo),
        "probing a detached HEAD with an unreferenced commit",
    );

    assert!(
        facts.unreferenced_commits > 0,
        "the detached commit is reachable from HEAD and from no branch, tag, or remote"
    );
}

#[test]
fn a_detached_head_with_no_extra_commits_has_zero_unreferenced_commits() {
    // F8-I4's own point: "detached" alone is not the fact D10 needs — a detached HEAD sitting
    // exactly on a commit a branch also reaches loses nothing if the worktree is removed.
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    sandbox.git(&repo, &["checkout", "--quiet", "--detach", "HEAD"]);

    let facts = ok(
        sandbox.probe().detached_head_facts(&repo),
        "probing a detached HEAD with nothing of its own",
    );

    assert_eq!(facts.unreferenced_commits, 0);
}

#[test]
fn detached_head_facts_on_a_linked_worktree_reads_that_worktrees_own_head() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-own-head");
    sandbox.git(&worktree_path, &["checkout", "--quiet", "--detach", "HEAD"]);
    sandbox.git(
        &worktree_path,
        &[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "in the worktree",
        ],
    );

    let worktree_facts = ok(
        sandbox.probe().detached_head_facts(&worktree_path),
        "probing the worktree's own HEAD",
    );
    let main_facts = ok(
        sandbox.probe().detached_head_facts(&repo),
        "probing the main checkout's own HEAD",
    );

    assert!(
        worktree_facts.unreferenced_commits > 0,
        "the worktree's own detached commit"
    );
    assert_eq!(
        main_facts.unreferenced_commits, 0,
        "the main checkout is unaffected by the worktree's own HEAD"
    );
}

// ---------------------------------------------------------------------------------------
// F12-I3: the structural cases A6 also asks for — unavailable git, a timeout, and immunity to
// a hostile inherited GIT_* environment.
// ---------------------------------------------------------------------------------------

#[test]
fn a_missing_git_binary_is_unavailable_not_a_command_failure() {
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-1234");
    let Some(target) = WorktreeTarget::for_test(repo, worktree_path) else {
        panic!("distinct root/toplevel must mint");
    };
    let remover =
        GitWorktreeRemover::at(PathBuf::from("/nonexistent-git-binary-agentlemancer-test"));

    let outcome = remover.remove(&target);

    match outcome {
        Err(agentlemancer_core::ports::WorktreeRemoveError::Unavailable { .. }) => {}
        other => panic!("a missing git binary must be Unavailable, structurally: {other:?}"),
    }
}

#[test]
fn a_git_that_never_returns_times_out_rather_than_hanging_forever() {
    // Mirrors `agentlemancer-system/tests/repo_probe.rs`'s own timeout coverage at the
    // `run_with_timeout` layer; this proves `GitWorktreeRemover::remove` is actually wired to
    // that same bound, not merely assumed to be from its own doc comment.
    let Some(root) = isolated("a_git_that_never_returns_times_out_rather_than_hanging_forever")
    else {
        return;
    };
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-1234");
    let Some(target) = WorktreeTarget::for_test(repo, worktree_path) else {
        panic!("distinct root/toplevel must mint");
    };

    let slow_git = sandbox.path().join("slow-git.sh");
    let env_dump = sandbox.path().join("slow-git.env");
    let sleep_seconds = agentlemancer_system::worktree_remove::CALL_TIMEOUT_MILLIS / 1000 + 3;
    executable(
        &slow_git,
        &format!(
            "#!/bin/sh\nenv > {}\nsleep {sleep_seconds}\n",
            quoted(env_dump.as_os_str())
        ),
    );

    let remover = GitWorktreeRemover::at(slow_git);
    let started = std::time::Instant::now();

    let outcome = remover.remove(&target);

    match outcome {
        Err(agentlemancer_core::ports::WorktreeRemoveError::Timeout { .. }) => {}
        other => panic!("a git that never returns must Timeout: {other:?}"),
    }
    assert!(
        started.elapsed().as_millis()
            < u128::from(agentlemancer_system::worktree_remove::CALL_TIMEOUT_MILLIS) + 2_000,
        "the call must actually be bounded, not merely eventually return"
    );
    assert_roots(&env_dump, &root);
}

/// F20-I3: `a_gone_folder_is_reported_structurally_not_as_a_command_failure` (elsewhere in this
/// file) deletes the folder *before* calling `remove`, which only exercises the precheck
/// (`GitWorktreeRemover::remove`'s own doc, point 1) — it cannot reach the race the review named:
/// the folder vanishing *during* the call, after git has already started, which a naive
/// implementation would report as a `CommandFailed` (a real, if confusing, git error) rather than
/// the structural `FolderGone` fact. This test's `git` stand-in deletes the worktree itself
/// before exiting non-zero, so the precheck cannot have caught it and only a post-run re-check
/// can.
#[test]
fn a_folder_that_vanishes_during_the_call_is_reported_as_folder_gone_not_a_command_failure() {
    let Some(root) = isolated(
        "a_folder_that_vanishes_during_the_call_is_reported_as_folder_gone_not_a_command_failure",
    ) else {
        return;
    };
    let sandbox = Sandbox::new();
    let repo = sandbox.repository("repo");
    let worktree_path = sandbox.worktree(&repo, "wt", "fix-1234");
    let Some(target) = WorktreeTarget::for_test(repo, worktree_path.clone()) else {
        panic!("distinct root/toplevel must mint");
    };

    let vanishing_git = sandbox.path().join("vanishing-git.sh");
    let env_dump = sandbox.path().join("vanishing-git.env");
    executable(
        &vanishing_git,
        &format!(
            "#!/bin/sh\nenv > {}\nrm -rf '{}'\nexit 1\n",
            quoted(env_dump.as_os_str()),
            worktree_path.display()
        ),
    );

    let remover = GitWorktreeRemover::at(vanishing_git);
    let outcome = remover.remove(&target);

    match outcome {
        Err(agentlemancer_core::ports::WorktreeRemoveError::FolderGone { .. }) => {}
        other => panic!(
            "a folder that vanished during the call must report FolderGone, not a git quote: {other:?}"
        ),
    }
    assert_roots(&env_dump, &root);
}

#[test]
fn removal_is_immune_to_an_inherited_hostile_git_environment() {
    // Cannot mutate this test's own environment (`std::env::set_var` is `unsafe`, forbidden
    // workspace-wide, and would race every other test in this process) — re-execs the test
    // binary as a child with `GIT_DIR`/`GIT_WORK_TREE` set only for that child, mirroring
    // `repo_probe.rs`'s own `resolve_is_immune_to_an_inherited_git_dir_environment_variable`.
    const REEXEC_VAR: &str = "AGENTLEMANCER_WORKTREE_REMOVE_GIT_DIR_IMMUNITY_CHILD";

    if std::env::var_os(REEXEC_VAR).is_some() {
        let sandbox = Sandbox::new();
        let repo = sandbox.repository("repo");
        let worktree_path = sandbox.worktree(&repo, "wt", "fix-1234");
        let Some(target) = WorktreeTarget::for_test(repo, worktree_path.clone()) else {
            panic!("distinct root/toplevel must mint");
        };

        let outcome = GitWorktreeRemover::on_path().remove(&target);

        assert!(
            outcome.is_ok(),
            "an inherited GIT_DIR/GIT_WORK_TREE must not make removal target the wrong \
             repository or fail confusingly: {outcome:?}"
        );
        assert!(!worktree_path.exists());
        return;
    }

    let root = ok(TempDir::new(), "a fixture root");
    let output = ok(
        isolated_command(root.path())
            .arg("removal_is_immune_to_an_inherited_hostile_git_environment")
            .arg("--exact")
            .env(REEXEC_VAR, "1")
            .env("GIT_DIR", "/nonexistent/.git")
            .env("GIT_WORK_TREE", "/nonexistent")
            .output(),
        "re-running this test with GIT_DIR and GIT_WORK_TREE exported",
    );

    assert!(
        output.status.success(),
        "the child (run with GIT_DIR exported) failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

// ---------------------------------------------------------------------------------------
// Arc 21 slice 1 (ADR-0055, redraft 4): a signalled removal is no refusal (W8.1), and the
// loss read in the removal's own environment (W8.6). Every child here runs `git` through a
// wrapper that rebuilds its environment (`env -i`): nothing of the parent's HOME, XDG roots,
// `PI_CODING_AGENT_DIR` or `GIT_*` variables reaches it.
// ---------------------------------------------------------------------------------------

use agentlemancer_core::git_facts::GitAnswer;
use agentlemancer_core::ports::WorktreeRemoveError;
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_remove::LossReading;
use agentlemancer_system::worktree_probe::{
    ChamberFactRequest, ChildEnv, LaneBudget, ProcessGitRunner, WorktreeProbe,
};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt as _;

fn quoted(text: &OsStr) -> String {
    format!("'{}'", text.to_string_lossy().replace('\'', r"'\''"))
}

/// A sandbox whose `git` is a wrapper script running the real one in a private environment.
struct Hermetic {
    sandbox: Sandbox,
    wrapper: PathBuf,
}

impl Hermetic {
    fn new() -> Self {
        let sandbox = Sandbox::new();
        let home = sandbox.dir.path().join("private-home");
        ok(std::fs::create_dir_all(&home), "creating the private home");
        let absent = sandbox.dir.path().join("absent-gitconfig");
        let path = std::env::var_os("PATH").unwrap_or_default();
        let wrapper = sandbox.dir.path().join("private-git");
        let roots: Vec<String> = [
            ("HOME", home.clone()),
            ("XDG_CONFIG_HOME", home.join("config")),
            ("XDG_DATA_HOME", home.join("data")),
            ("XDG_CACHE_HOME", home.join("cache")),
            ("XDG_STATE_HOME", home.join("state")),
            ("PI_CODING_AGENT_DIR", home.join("omp")),
            ("GIT_CONFIG_GLOBAL", absent.clone()),
            ("GIT_CONFIG_SYSTEM", absent),
        ]
        .iter()
        .map(|(name, value)| format!("{name}={}", quoted(value.as_os_str())))
        .collect();
        // The wrapper records the environment it was started with (the adapter child's, or the
        // test's own for a fixture call) before it seals git's.
        let dump = sandbox.dir.path().join("private-git.env");
        let script = format!(
            "#!/bin/sh\nenv > {}\nexec env -i PATH={} {} GIT_CONFIG_NOSYSTEM=1 GIT_TERMINAL_PROMPT=0 LC_ALL=C git \"$@\"\n",
            quoted(dump.as_os_str()),
            quoted(&path),
            roots.join(" ")
        );
        executable(&wrapper, &script);
        Self { sandbox, wrapper }
    }

    fn remover(&self) -> GitWorktreeRemover {
        GitWorktreeRemover::at(self.wrapper.clone())
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let output = ok(
            Command::new(&self.wrapper)
                .args(args)
                .current_dir(cwd)
                .output(),
            "running the private git",
        );
        assert!(
            output.status.success(),
            "`git {args:?}` in {} failed: {}",
            cwd.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn repository(&self, name: &str) -> PathBuf {
        let root = self.sandbox.path().join(name);
        ok(std::fs::create_dir_all(&root), "creating a folder");
        self.git(&root, &["init", "--quiet", "--initial-branch=main"]);
        self.git(&root, &["config", "user.name", "agentlemancer tests"]);
        self.git(
            &root,
            &["config", "user.email", "tests@agentlemancer.invalid"],
        );
        self.git(&root, &["config", "commit.gpgsign", "false"]);
        self.git(
            &root,
            &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
        );
        root
    }

    fn worktree(&self, repository: &Path, name: &str, branch: &str) -> PathBuf {
        let path = self.sandbox.path().join(name);
        self.git(
            repository,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                branch,
                &path.display().to_string(),
            ],
        );
        path
    }

    /// The file a `git` stand-in named `name` dumps its own environment into.
    fn env_dump(&self, name: &str) -> PathBuf {
        self.sandbox.dir.path().join(format!("{name}.env"))
    }

    /// A `git` stand-in running `body` for every call (after dumping its environment, see
    /// `env_dump`), as a remover over it.
    fn stand_in(&self, name: &str, body: &str) -> GitWorktreeRemover {
        let script = self.sandbox.dir.path().join(name);
        let dump = self.env_dump(name);
        executable(
            &script,
            &format!("#!/bin/sh\nenv > {}\n{body}\n", quoted(dump.as_os_str())),
        );
        GitWorktreeRemover::at(script)
    }

    fn target(repository: &Path, worktree: &Path) -> WorktreeTarget {
        match WorktreeTarget::for_test(repository.to_path_buf(), worktree.to_path_buf()) {
            Some(target) => target,
            None => panic!("distinct root/toplevel must mint"),
        }
    }
}

/// Writes `script` through `agentlemancer_testkit`'s one writer: no descriptor of this test binary
/// ever holds it open for writing, so no other test thread's `fork` can make its exec fail with
/// `ETXTBSY`, and the adapters under test never meet that.
fn executable(path: &Path, script: &str) {
    ok(
        agentlemancer_testkit::write_executable(path, script),
        "writing a script",
    );
}

#[test]
fn w8_1_a_removal_git_ended_by_a_signal_is_no_command_failure_whatever_it_wrote() {
    let Some(root) =
        isolated("w8_1_a_removal_git_ended_by_a_signal_is_no_command_failure_whatever_it_wrote")
    else {
        return;
    };
    // A git ended by a signal completed no refusal, so it can authorise no forced deletion
    // (ADR-0055). Today `ExitStatus::code() == None` is folded into `CommandFailed*`, which the
    // shell reads as "git refused": the five variants that exist today must all be wrong.
    for (name, body) in [
        ("empty", "kill -TERM $$"),
        (
            "half-written",
            "echo 'error: half a refusal' >&2; kill -TERM $$",
        ),
    ] {
        let hermetic = Hermetic::new();
        let repo = hermetic.repository("repo");
        let worktree = hermetic.worktree(&repo, "wt", "signalled");
        let target = Hermetic::target(&repo, &worktree);

        let outcome = hermetic.stand_in("signalling-git", body).remove(&target);

        let Err(error) = outcome else {
            panic!("{name}: a git ended by a signal did not remove anything: {outcome:?}");
        };
        assert!(
            !matches!(
                error,
                WorktreeRemoveError::CommandFailed { .. }
                    | WorktreeRemoveError::CommandFailedUnusable { .. }
                    | WorktreeRemoveError::FolderGone { .. }
                    | WorktreeRemoveError::Timeout { .. }
                    | WorktreeRemoveError::Unavailable { .. }
            ),
            "{name}: a signal is not a refusal, a timeout, a missing git or a gone folder; it must \
             be its own outcome, got {error:?}"
        );
        assert!(!error.retriable(), "{name}: a signalled git is not retried");
        assert_roots(&hermetic.env_dump("signalling-git"), &root);
        assert!(worktree.is_dir(), "{name}: nothing was removed");
    }
}

#[test]
fn w8_6_a_configured_clean_filter_is_run_by_the_loss_read_and_not_by_the_sealed_probe() {
    let Some(root) = isolated(
        "w8_6_a_configured_clean_filter_is_run_by_the_loss_read_and_not_by_the_sealed_probe",
    ) else {
        return;
    };
    // A clean filter makes a differently spelled tracked file equal to its index entry. git's own
    // refusal (and so the loss read, in the removal's environment) runs the filter; the sealed
    // fact probe disables it and reports `changed` unknown — the loss set can never come from it.
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    hermetic.git(&repo, &["config", "filter.norm.clean", "tr a-z A-Z"]);
    hermetic.git(&repo, &["config", "filter.norm.smudge", "cat"]);
    ok(
        std::fs::write(repo.join(".gitattributes"), "*.dat filter=norm\n"),
        "attributes",
    );
    ok(
        std::fs::write(repo.join("note.dat"), "HELLO\n"),
        "the tracked file",
    );
    hermetic.git(&repo, &["add", ".gitattributes", "note.dat"]);
    hermetic.git(&repo, &["commit", "--quiet", "-m", "the filtered file"]);
    let worktree = hermetic.worktree(&repo, "wt", "filtered");
    // Same size, different bytes, equal once the filter has run: clean for git, modified for a
    // reader that does not run the filter.
    ok(
        std::fs::write(worktree.join("note.dat"), "hello\n"),
        "respelling the file",
    );
    ok(
        std::fs::write(worktree.join("scratch.txt"), "mine\n"),
        "an untracked file",
    );
    let target = Hermetic::target(&repo, &worktree);

    // Control: with the filter disabled the file reads modified.
    let unfiltered = hermetic.git(
        &worktree,
        &[
            "-c",
            "filter.norm.clean=",
            "status",
            "--porcelain=v2",
            "--no-renames",
        ],
    );
    assert!(
        unfiltered
            .lines()
            .any(|line| line.starts_with("1 .M") && line.ends_with("note.dat")),
        "control: without the filter the respelled file is modified: {unfiltered:?}"
    );

    // git's own refusal: untracked work only.
    let refusal = hermetic.remover().remove(&target);
    let Err(WorktreeRemoveError::CommandFailed { stderr, .. }) = refusal else {
        panic!("git refuses the worktree holding an untracked file: {refusal:?}");
    };
    assert!(
        stderr.contains("scratch.txt") || stderr.contains("untracked"),
        "{stderr}"
    );
    assert!(worktree.is_dir());

    // The loss read agrees with that refusal: one untracked, nothing modified.
    let LossReading::Read(loss) = hermetic.remover().read_loss(&target) else {
        panic!("the loss read must succeed in the removal's environment");
    };
    let counts = loss.counts();
    assert_eq!(
        (counts.modified, counts.staged, counts.untracked),
        (0, 0, 1),
        "the filter ran: the respelled tracked file is not lost work, the untracked one is"
    );

    // The sealed probe disables the filter and says it does not know.
    // The adapter's own child was started in the fixture's roots (the probe's runner below is
    // given a cleared `PATH`-only environment).
    assert_roots(&hermetic.env_dump("private-git"), &root);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let probe = WorktreeProbe::new(
        ProcessGitRunner::at(hermetic.wrapper.clone()),
        ChildEnv::from_parent(vec![(OsString::from("PATH"), path)]),
    );
    let at = ElapsedMillis::new(7);
    let refs = probe.probe_refs(&repo, at);
    let Ok(entries) = &refs.listing else {
        panic!("the listing must succeed: {:?}", refs.listing);
    };
    let Some(entry) = entries.iter().find(|entry| entry.path == worktree) else {
        panic!("the worktree must be listed: {entries:?}");
    };
    let report = probe.probe_chamber(
        &ChamberFactRequest {
            path: &worktree,
            head: entry.head.as_ref(),
            branch: entry.branch.as_ref(),
            bare: entry.bare,
            refs: &refs,
        },
        LaneBudget::unbounded(),
        at,
    );
    assert!(
        matches!(report.facts.changed, GitAnswer::Unknown(_)),
        "the sealed probe does not run a configured clean filter and cannot count changes: {:?}",
        report.facts.changed
    );
}

#[test]
fn w8_6_a_loss_read_with_non_text_paths_keeps_the_raw_bytes() {
    let Some(root) = isolated("w8_6_a_loss_read_with_non_text_paths_keeps_the_raw_bytes") else {
        return;
    };
    // Real git's `-z` records: a newline and a byte that is not UTF-8 in untracked names.
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "odd-names");
    let not_text = OsStr::from_bytes(b"bad-\xff.txt");
    ok(
        std::fs::write(worktree.join(not_text), "x"),
        "a non-UTF-8 name",
    );
    ok(
        std::fs::write(worktree.join("new\nline.txt"), "y"),
        "a name with a newline",
    );
    let target = Hermetic::target(&repo, &worktree);

    let LossReading::Read(loss) = hermetic.remover().read_loss(&target) else {
        panic!("the loss read must succeed");
    };

    assert_roots(&hermetic.env_dump("private-git"), &root);
    assert_eq!(loss.counts().untracked, 2);
    let (shown, more) = loss.shown();
    assert_eq!(more, 0);
    assert!(
        shown.iter().any(|path| path.as_os_str() == not_text),
        "the raw non-UTF-8 name is kept byte for byte: {shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|path| path.as_os_str() == OsStr::new("new\nline.txt"))
    );
}

fn unread(remover: &GitWorktreeRemover, target: &WorktreeTarget, what: &str) -> String {
    match remover.read_loss(target) {
        LossReading::Unread { found } => found,
        LossReading::Read(loss) => {
            panic!(
                "{what}: an unreadable loss must be unread, never known (empty: {})",
                loss.is_empty()
            )
        }
    }
}

#[test]
fn w8_6_a_loss_read_that_git_fails_is_unread_never_empty() {
    let Some(root) = isolated("w8_6_a_loss_read_that_git_fails_is_unread_never_empty") else {
        return;
    };
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "failing");
    let target = Hermetic::target(&repo, &worktree);
    let remover = hermetic.stand_in("failing-git", "echo 'fatal: boom' >&2; exit 128");

    let found = unread(&remover, &target, "a failing git");
    assert_roots(&hermetic.env_dump("failing-git"), &root);

    assert!(
        found.contains("128") && found.contains("fatal: boom"),
        "{found}"
    );
}

#[test]
fn w8_6_a_loss_read_ended_by_a_signal_is_unread_never_empty() {
    let Some(root) = isolated("w8_6_a_loss_read_ended_by_a_signal_is_unread_never_empty") else {
        return;
    };
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "signalled-read");
    let target = Hermetic::target(&repo, &worktree);
    let remover = hermetic.stand_in("signalling-git", "kill -TERM $$");

    let found = unread(&remover, &target, "a signalled git");
    assert_roots(&hermetic.env_dump("signalling-git"), &root);

    assert!(found.contains("signal"), "{found}");
}

#[test]
fn w8_6_a_loss_read_that_outlasts_its_bound_is_unread_and_stopped() {
    let Some(root) = isolated("w8_6_a_loss_read_that_outlasts_its_bound_is_unread_and_stopped")
    else {
        return;
    };
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "slow-read");
    let target = Hermetic::target(&repo, &worktree);
    let remover = hermetic.stand_in("slow-git", "exec sleep 120");

    let started = std::time::Instant::now();
    let found = unread(&remover, &target, "a git that does not finish");
    assert_roots(&hermetic.env_dump("slow-git"), &root);

    assert!(found.contains("did not finish"), "{found}");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(60),
        "the read is bounded, not left to run to the end of the sleep"
    );
}

#[test]
fn w8_6_a_loss_read_whose_second_call_fails_is_unread_never_empty() {
    let Some(root) = isolated("w8_6_a_loss_read_whose_second_call_fails_is_unread_never_empty")
    else {
        return;
    };
    // `status` answers cleanly and empty; `submodule status` fails: the loss is not "empty".
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "half-read");
    let target = Hermetic::target(&repo, &worktree);
    let remover = hermetic.stand_in(
        "half-git",
        "case \"$*\" in *\" submodule status\") echo 'fatal: no submodule' >&2; exit 1;; esac\nexit 0",
    );

    let found = unread(&remover, &target, "a second read that fails");
    assert_roots(&hermetic.env_dump("half-git"), &root);

    assert!(
        found.contains("submodule") && found.contains('1'),
        "{found}"
    );
}

#[test]
fn w8_6_a_loss_read_of_a_status_record_it_does_not_know_is_unread_never_empty() {
    let Some(root) =
        isolated("w8_6_a_loss_read_of_a_status_record_it_does_not_know_is_unread_never_empty")
    else {
        return;
    };
    let hermetic = Hermetic::new();
    let repo = hermetic.repository("repo");
    let worktree = hermetic.worktree(&repo, "wt", "unknown-record");
    let target = Hermetic::target(&repo, &worktree);
    let remover = hermetic.stand_in(
        "unknown-git",
        "case \"$*\" in *\" submodule status\") exit 0;; esac\nprintf '9 a record from the future\\0'",
    );

    let _ = unread(&remover, &target, "an unknown status record");
    assert_roots(&hermetic.env_dump("unknown-git"), &root);
}
