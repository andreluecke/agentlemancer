//! A worktree creation outlives the process that asked for it (`ADR-0044`, D4): the
//! cockpit never joins its creation thread, so quitting while a
//! repository's `post-checkout` hook runs must leave the hook able to write its output and finish
//! its setup — the prime directive's "agentlemancer dying must affect nothing".
//!
//! The caller is this test binary re-run as a child (the pattern of
//! `worktree_remove_adapter.rs`'s immunity test): it runs the real `GitWorktreeCreator` on a
//! thread of its own, waits until the hook has started and is held on a FIFO, and exits without
//! joining. Only then does the parent release the hook, which writes to its stdout and stderr and
//! sets the worktree up. Every child runs in a cleared environment whose `HOME`, `XDG_*` and
//! `PI_CODING_AGENT_DIR` are the sandbox's own; only `PATH` is inherited (to find `git`, `sh`,
//! `cat`).

use agentlemancer_core::git_facts::BranchName;
use agentlemancer_core::ports::WorktreeCreator;
use agentlemancer_core::worktree_create::{BranchPlan, plan_creation};
use agentlemancer_core::worktree_path::{PathTemplate, Slug};
use agentlemancer_system::worktree_create::GitWorktreeCreator;
use std::ffi::OsString;
use std::fmt::Debug;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const CHILD_VAR: &str = "AGENTLEMANCER_CREATION_OUTLIVES_CALLER_CHILD";
const ROOT_VAR: &str = "AGENTLEMANCER_CREATION_OUTLIVES_CALLER_ROOT";
const MARKS_VAR: &str = "AGENTLEMANCER_CREATION_OUTLIVES_CALLER_MARKS";
const BRANCH: &str = "feature";
const BOUND: Duration = Duration::from_secs(60);

fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
    match result {
        Ok(value) => value,
        Err(error) => panic!("{what} must succeed, got Err({error:?})"),
    }
}

/// Polls `done` until it holds or [`BOUND`] passes: a wait on a state, never a fixed sleep.
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + BOUND;
    while !done() {
        assert!(
            Instant::now() < deadline,
            "{what} did not happen within {BOUND:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The sealed environment every child of this test runs in.
fn sealed_env(sandbox: &Path) -> Vec<(OsString, OsString)> {
    let mut env = vec![
        ("HOME".into(), sandbox.join("home").into_os_string()),
        (
            "XDG_CONFIG_HOME".into(),
            sandbox.join("xdg/config").into_os_string(),
        ),
        (
            "XDG_DATA_HOME".into(),
            sandbox.join("xdg/data").into_os_string(),
        ),
        (
            "XDG_STATE_HOME".into(),
            sandbox.join("xdg/state").into_os_string(),
        ),
        (
            "XDG_CACHE_HOME".into(),
            sandbox.join("xdg/cache").into_os_string(),
        ),
        (
            "XDG_RUNTIME_DIR".into(),
            sandbox.join("xdg/runtime").into_os_string(),
        ),
        (
            "PI_CODING_AGENT_DIR".into(),
            sandbox.join("omp").into_os_string(),
        ),
        ("LC_ALL".into(), "C".into()),
    ];
    if let Some(path) = std::env::var_os("PATH") {
        env.push(("PATH".into(), path));
    }
    env
}

fn git(sandbox: &Path, cwd: &Path, args: &[&str]) -> String {
    let absent = sandbox.join("absent-gitconfig");
    let output = ok(
        Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .envs(sealed_env(sandbox))
            .env("GIT_CONFIG_GLOBAL", &absent)
            .env("GIT_CONFIG_SYSTEM", &absent)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .output(),
        "running git",
    );
    assert!(
        output.status.success(),
        "`git {args:?}` in {} failed: {}",
        cwd.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// The caller's side: the real creator on an unjoined thread, then exit once the hook is held.
fn run_as_the_quitting_caller() {
    let root = PathBuf::from(ok(
        std::env::var_os(ROOT_VAR).ok_or("unset"),
        "reading the repository root",
    ));
    let marks = PathBuf::from(ok(
        std::env::var_os(MARKS_VAR).ok_or("unset"),
        "reading the marks folder",
    ));
    let slug = ok(Slug::of(BRANCH).ok_or("no slug"), "slugging the branch");
    let creation = ok(
        plan_creation(
            &root,
            BranchPlan::CheckOutLocal {
                branch: BranchName::new(BRANCH.to_owned()),
            },
            &PathTemplate::default_template(),
            &slug,
            None,
        ),
        "planning the creation",
    );
    // Never joined, as the cockpit never joins its creation thread.
    let _creation = std::thread::spawn(move || GitWorktreeCreator::on_path().create(&creation));
    let started = marks.join("started");
    wait_for("the post-checkout hook's start", || started.exists());
    // The quit: the process ends while the creation is still running.
    std::process::exit(0);
}

/// A repository with the branch `feature` and a `post-checkout` hook held on a FIFO: started,
/// held on the gate, then — after the caller is gone — one line on each stream and the worktree's
/// setup. A write that fails or a SIGPIPE is recorded in `marks/failed`. Returns (root, marks).
fn prepare(sandbox: &Path) -> (PathBuf, PathBuf) {
    for sub in [
        "home",
        "xdg/config",
        "xdg/data",
        "xdg/state",
        "xdg/cache",
        "xdg/runtime",
        "omp",
        "marks",
        "repo",
    ] {
        ok(
            std::fs::create_dir_all(sandbox.join(sub)),
            "creating a folder",
        );
    }
    let root = sandbox.join("repo");
    let marks = sandbox.join("marks");
    git(
        sandbox,
        &root,
        &["init", "--quiet", "--initial-branch=main"],
    );
    git(
        sandbox,
        &root,
        &["config", "--local", "user.name", "agentlemancer tests"],
    );
    git(
        sandbox,
        &root,
        &[
            "config",
            "--local",
            "user.email",
            "tests@agentlemancer.invalid",
        ],
    );
    git(
        sandbox,
        &root,
        &["config", "--local", "commit.gpgsign", "false"],
    );
    git(
        sandbox,
        &root,
        &["commit", "--quiet", "--allow-empty", "-m", "root commit"],
    );
    git(sandbox, &root, &["branch", BRANCH]);

    let gate = marks.join("gate");
    let made = ok(
        Command::new("mkfifo")
            .arg(&gate)
            .env_clear()
            .envs(sealed_env(sandbox))
            .status(),
        "running mkfifo",
    );
    assert!(made.success(), "mkfifo {} failed", gate.display());

    let hook = root.join(".git/hooks/post-checkout");
    let script = format!(
        "#!/bin/sh\n\
         m='{marks}'\n\
         trap 'printf \"a write hit a closed pipe (SIGPIPE)\\n\" >> \"$m/failed\"; exit 141' PIPE\n\
         printf started > \"$m/started\"\n\
         cat \"$m/gate\" > /dev/null\n\
         echo 'the hook writes to stdout after its caller quit' \
           || printf 'the stdout write failed\\n' >> \"$m/failed\"\n\
         echo 'the hook writes to stderr after its caller quit' >&2 \
           || printf 'the stderr write failed\\n' >> \"$m/failed\"\n\
         printf 'set up\\n' > .setup-done\n\
         printf completed > \"$m/completed\"\n",
        marks = marks.display()
    );
    ok(
        agentlemancer_testkit::write_executable(&hook, &script),
        "writing the hook",
    );
    (root, marks)
}

#[test]
fn a_creation_whose_caller_quits_while_its_hook_runs_still_writes_its_output_and_finishes_its_setup()
 {
    if std::env::var_os(CHILD_VAR).is_some() {
        run_as_the_quitting_caller();
        return;
    }

    let dir = ok(TempDir::new(), "creating a temp dir");
    let sandbox = ok(dir.path().canonicalize(), "canonicalizing the temp dir");
    let (root, marks) = prepare(&sandbox);
    let gate = marks.join("gate");

    let exe = ok(
        std::env::current_exe(),
        "finding this test binary's own path",
    );
    let caller = ok(
        Command::new(exe)
            .arg("a_creation_whose_caller_quits_while_its_hook_runs_still_writes_its_output_and_finishes_its_setup")
            .arg("--exact")
            .arg("--test-threads=1")
            .env_clear()
            .envs(sealed_env(&sandbox))
            .env(CHILD_VAR, "1")
            .env(ROOT_VAR, &root)
            .env(MARKS_VAR, &marks)
            .output(),
        "running the quitting caller",
    );
    assert!(
        caller.status.success() && marks.join("started").exists(),
        "the caller must exit cleanly while the hook is held:\nstatus: {:?}\nstdout: {}\nstderr: {}",
        caller.status,
        String::from_utf8_lossy(&caller.stdout),
        String::from_utf8_lossy(&caller.stderr)
    );
    assert!(
        !marks.join("completed").exists(),
        "the hook must still be held when its caller has exited"
    );

    // Release the hook: opening the FIFO for writing meets the hook's `cat`; closing it ends it.
    drop(ok(
        std::fs::OpenOptions::new().write(true).open(&gate),
        "opening the gate",
    ));

    let completed = marks.join("completed");
    let failed = marks.join("failed");
    wait_for("the hook's end (completed or failed)", || {
        completed.exists() || failed.exists()
    });
    let failures = std::fs::read_to_string(&failed).unwrap_or_default();
    assert!(
        failures.is_empty(),
        "after its caller quit, the creation's hook could not write its output: {failures}"
    );
    wait_for("the hook's completion", || completed.exists());

    let target = sandbox.join(format!("repo-{BRANCH}"));
    assert!(
        target.join(".setup-done").is_file(),
        "the hook's setup must be in the new worktree {}",
        target.display()
    );
    let listing = git(&sandbox, &root, &["worktree", "list", "--porcelain"]);
    assert!(
        listing
            .lines()
            .any(|line| line == format!("worktree {}", target.display())),
        "git must list the new worktree {}:\n{listing}",
        target.display()
    );
}
