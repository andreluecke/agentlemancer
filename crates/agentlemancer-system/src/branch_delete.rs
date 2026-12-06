//! Production `BranchDeleter`: one `git -C <root> branch -D <branch>` (`ADR-0043`) —
//! agentlemancer's third git write, run only after the worktree is observed gone and the proof's
//! inputs re-read unchanged (the binary's `removal::carry_out`).
//!
//! `-D`, never `-d`: `-d` judges "merged" against `HEAD` or the upstream of wherever it runs and
//! refuses a squash-merged branch, and where it would accept it adds nothing agentlemancer's own proof
//! did not establish. Never `-r`, never a remote ref, never `push`: [`delete_argv`] has no branch
//! that adds one. A valid ref may begin with `-` (`refs/heads/--show-current`), so the branch
//! follows `--` and is always an operand. `-c core.hooksPath=/dev/null` keeps every repository
//! hook (git runs `reference-transaction` on a branch delete) from running: only `gentle worktree
//! add`'s create runs the user's hooks.
//!
//! The environment is slice 1's exact one ([`crate::worktree_create::create_env`]): every
//! `GIT_*` removed, `GIT_TERMINAL_PROMPT=0`, `GIT_NO_LAZY_FETCH=1`. The runner tells "git never
//! started" from "git started and was lost"; the caller reads the branch back after every result
//! that is not a clean exit.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::ports::{BranchDeleteError, BranchDeleter};
use agentlemancer_core::worktree_create::GitRun;
use agentlemancer_core::worktree_remove::BranchDeletion;

use crate::worktree_create::create_env;
use crate::{GIT_BIN, RunFailure, reported_argv, run_with_timeout_classified};

/// Bound on one `git branch -D`: the removal's bound.
pub const DELETE_TIMEOUT_MILLIS: u64 = 5_000;

/// The `BranchDeleter` port's one real adapter.
#[derive(Debug, Clone)]
pub struct GitBranchDeleter {
    git: PathBuf,
    /// The environment the child's is built from; `None` is this process's own (production).
    /// Only the tests set it, so a test's child never inherits the runner's roots.
    env: Option<Vec<(OsString, OsString)>>,
}

impl GitBranchDeleter {
    /// Uses `git` as found on `PATH` at call time.
    #[must_use]
    pub fn on_path() -> Self {
        Self {
            git: PathBuf::from(GIT_BIN),
            env: None,
        }
    }

    /// Uses exactly this binary, with no search (tests, an unusual installation).
    #[must_use]
    pub fn at(git: PathBuf) -> Self {
        Self { git, env: None }
    }
}

/// The whole argv (element 0 is `git`):
/// `git -C <root> -c core.hooksPath=/dev/null branch -D -- <branch>`.
#[must_use]
pub fn delete_argv(deletion: &BranchDeletion) -> Vec<OsString> {
    vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        deletion.root().as_os_str().to_os_string(),
        OsString::from("-c"),
        OsString::from("core.hooksPath=/dev/null"),
        OsString::from("branch"),
        OsString::from("-D"),
        OsString::from("--"),
        OsString::from(deletion.branch().as_str()),
    ]
}

impl BranchDeleter for GitBranchDeleter {
    fn delete(&self, deletion: &BranchDeletion) -> Result<GitRun, BranchDeleteError> {
        let argv = delete_argv(deletion);
        let mut command = Command::new(&self.git);
        command
            .args(&argv[1..])
            .env_clear()
            .envs(match &self.env {
                Some(env) => create_env(env.iter().cloned()),
                None => create_env(std::env::vars_os()),
            })
            .current_dir(deletion.root());
        match run_with_timeout_classified(
            &mut command,
            Duration::from_millis(DELETE_TIMEOUT_MILLIS),
        ) {
            Err(RunFailure::NotStarted(source)) => Err(BranchDeleteError::NotStarted {
                bin: self.git.clone(),
                source,
            }),
            // `Unread` is minted by the capture-file runner alone, which `git branch -D` does not
            // use; were it ever to arrive, "lost" (an unknown result, read back) is its honest
            // reading here.
            Err(RunFailure::Lost(source) | RunFailure::Unread { source, .. }) => {
                Err(BranchDeleteError::Lost {
                    argv: reported_argv(&argv),
                    source,
                })
            }
            Ok(None) => Err(BranchDeleteError::Timeout {
                argv: reported_argv(&argv),
                after_millis: DELETE_TIMEOUT_MILLIS,
            }),
            Ok(Some(output)) => Ok(GitRun {
                status: output.status.code(),
                stdout: output.stdout,
                stderr: output.stderr,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GitBranchDeleter, delete_argv};
    use agentlemancer_core::git_facts::{BranchName, Oid};
    use agentlemancer_core::github::PrNumber;
    use agentlemancer_core::ports::{BranchDeleteError, BranchDeleter};
    use agentlemancer_core::worktree_remove::{BranchDeletion, MergeEvidence};
    use std::ffi::OsString;
    use std::path::Path;

    fn deletion(root: &Path, branch: &str, tip: &str) -> BranchDeletion {
        BranchDeletion::for_test(
            root.to_path_buf(),
            BranchName::new(branch.to_owned()),
            Oid::parse(tip).unwrap_or_else(|| panic!("a full id: {tip}")),
            MergeEvidence::PullRequest {
                number: PrNumber::new(1),
            },
            None,
        )
    }

    /// An environment rooted in the fixture: nothing is inherited from the test process.
    fn fixture_env(dir: &Path) -> Vec<(OsString, OsString)> {
        let roots = dir.join("roots");
        let at = |leaf: &str| roots.join(leaf).into_os_string();
        vec![
            (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
            (OsString::from("HOME"), at("home")),
            (OsString::from("XDG_CONFIG_HOME"), at("config")),
            (OsString::from("XDG_DATA_HOME"), at("data")),
            (OsString::from("XDG_STATE_HOME"), at("state")),
            (OsString::from("XDG_CACHE_HOME"), at("cache")),
            (OsString::from("XDG_RUNTIME_DIR"), at("runtime")),
            (OsString::from("PI_CODING_AGENT_DIR"), at("omp")),
        ]
    }

    /// Runs the real `git` in `dir` with the fixture's environment and a fixed identity.
    fn git(dir: &Path, args: &[&str]) -> std::process::Output {
        let mut command = std::process::Command::new("git");
        command
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(fixture_env(dir))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid");
        let output = command
            .output()
            .unwrap_or_else(|error| panic!("git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output
    }

    /// A repository holding one commit, and every hook git knows writing a marker line.
    fn repository_with_marker_hooks(dir: &Path) -> std::path::PathBuf {
        let root = dir.join("repo");
        std::fs::create_dir_all(&root).unwrap_or_else(|error| panic!("{error}"));
        git(&root, &["init", "-q", "-b", "main"]);
        git(&root, &["commit", "-q", "--allow-empty", "-m", "one"]);
        let hooks = root.join(".git").join("hooks");
        std::fs::create_dir_all(&hooks).unwrap_or_else(|error| panic!("{error}"));
        let marker = dir.join("hook-ran");
        for hook in ["reference-transaction", "pre-auto-gc", "post-checkout"] {
            agentlemancer_testkit::write_executable(
                &hooks.join(hook),
                &format!("#!/bin/sh\necho {hook} \"$@\" >> '{}'\n", marker.display()),
            )
            .unwrap_or_else(|error| panic!("{error}"));
        }
        root
    }

    fn real_git_deleter(dir: &Path) -> GitBranchDeleter {
        let mut deleter = GitBranchDeleter::on_path();
        let mut env = fixture_env(dir);
        env.push((OsString::from("GIT_CONFIG_NOSYSTEM"), OsString::from("1")));
        deleter.env = Some(env);
        deleter
    }

    #[test]
    fn a_branch_that_begins_with_a_dash_is_deleted_as_an_operand_without_running_a_hook() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let root = repository_with_marker_hooks(dir.path());
        git(&root, &["update-ref", "refs/heads/--show-current", "HEAD"]);
        git(&root, &["update-ref", "refs/heads/keep", "HEAD"]);
        let tip = String::from_utf8_lossy(&git(&root, &["rev-parse", "HEAD"]).stdout)
            .trim()
            .to_owned();
        // The hooks are in place and git runs them for an ordinary ref write: the control.
        git(&root, &["update-ref", "refs/heads/control", "HEAD"]);
        assert!(
            dir.path().join("hook-ran").is_file(),
            "the marker hooks are live, so their absence below means something"
        );
        std::fs::remove_file(dir.path().join("hook-ran")).unwrap_or_else(|error| panic!("{error}"));
        let outcome = real_git_deleter(dir.path())
            .delete(&deletion(&root, "--show-current", &tip))
            .unwrap_or_else(|error| panic!("git ran: {error}"));
        assert_eq!(
            outcome.status,
            Some(0),
            "{}",
            String::from_utf8_lossy(&outcome.stderr)
        );
        let branches = String::from_utf8_lossy(&git(&root, &["branch", "--list"]).stdout)
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert!(
            !branches.iter().any(|b| b == "--show-current"),
            "{branches:?}"
        );
        assert!(branches.iter().any(|b| b == "keep"), "{branches:?}");
        assert!(
            !dir.path().join("hook-ran").exists(),
            "no repository hook ran for the delete"
        );
    }

    /// The adapter reports the exit status git completed with, and git's own words.
    #[test]
    fn a_git_that_completes_with_a_failure_status_is_reported_with_that_status_and_its_words() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let script = dir.path().join("git");
        agentlemancer_testkit::write_executable(
            &script,
            "#!/bin/sh\necho refused by the stand-in >&2\nexit 17\n",
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let mut deleter = GitBranchDeleter::at(script);
        deleter.env = Some(fixture_env(dir.path()));
        let run = deleter
            .delete(&deletion(
                dir.path(),
                "feat",
                "1111111111111111111111111111111111111111",
            ))
            .unwrap_or_else(|error| panic!("git ran: {error}"));
        assert_eq!(run.status, Some(17));
        assert_eq!(
            String::from_utf8_lossy(&run.stderr).trim(),
            "refused by the stand-in"
        );
    }

    #[test]
    fn the_argv_deletes_one_local_branch_with_capital_d_and_nothing_else() {
        let argv = delete_argv(&deletion(
            Path::new("/repo"),
            "feat",
            "1111111111111111111111111111111111111111",
        ));
        let expected: Vec<OsString> = [
            "git",
            "-C",
            "/repo",
            "-c",
            "core.hooksPath=/dev/null",
            "branch",
            "-D",
            "--",
            "feat",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        assert_eq!(argv, expected);
        for forbidden in ["-d", "-r", "--remotes", "push", "--force", "-f"] {
            assert!(
                !argv.iter().any(|word| word == forbidden),
                "{forbidden} in {argv:?}"
            );
        }
    }

    #[test]
    fn a_git_that_cannot_be_started_is_not_started() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let missing = dir.path().join("no-such-git");
        let mut deleter = GitBranchDeleter::at(missing.clone());
        deleter.env = Some(fixture_env(dir.path()));
        let outcome = deleter.delete(&deletion(
            dir.path(),
            "feat",
            "1111111111111111111111111111111111111111",
        ));
        assert!(
            matches!(&outcome, Err(BranchDeleteError::NotStarted { bin, .. }) if *bin == missing),
            "{outcome:?}"
        );
    }

    /// The production bound: a git that blocks is stopped after `DELETE_TIMEOUT_MILLIS` (five
    /// seconds, not five thousand), classified `Timeout`, and its process is gone — ended and
    /// reaped, not left a zombie.
    #[test]
    fn a_git_that_blocks_is_stopped_at_the_bound_and_reaped() {
        let sleep = ["/usr/bin/sleep", "/bin/sleep"]
            .into_iter()
            .find(|path| Path::new(path).is_file())
            .unwrap_or_else(|| panic!("a `sleep` binary at a fixed path"));
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"));
        let pid_file = dir.path().join("pid");
        let env_file = dir.path().join("env");
        let script = dir.path().join("git");
        // Writes its own pid and environment, then becomes a `sleep` far past the bound but
        // short enough that a bound counted in the wrong unit ends this test in a failed
        // assertion, not a hang.
        agentlemancer_testkit::write_executable(
            &script,
            &format!(
                "#!/bin/sh\necho $$ > '{}'\nenv > '{}'\nexec {sleep} 30\n",
                pid_file.display(),
                env_file.display()
            ),
        )
        .unwrap_or_else(|error| panic!("{error}"));
        let roots = dir.path().join("roots");
        let mut deleter = GitBranchDeleter::at(script);
        deleter.env = Some(fixture_env(dir.path()));
        let started = std::time::Instant::now();
        let outcome = deleter.delete(&deletion(
            dir.path(),
            "feat",
            "1111111111111111111111111111111111111111",
        ));
        let took = started.elapsed();
        assert!(
            matches!(
                &outcome,
                Err(BranchDeleteError::Timeout {
                    after_millis: 5_000,
                    ..
                })
            ),
            "{outcome:?}"
        );
        // Five seconds plus a scheduler allowance: a bound of twenty seconds must fail.
        assert!(
            took >= std::time::Duration::from_secs(5) && took < std::time::Duration::from_secs(10),
            "stopped at the five-second bound, took {took:?}"
        );
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap_or_else(|error| panic!("the stand-in started and wrote its pid: {error}"));
        assert!(
            !Path::new("/proc").join(pid.trim()).exists(),
            "the stopped child {} is gone, not a zombie",
            pid.trim()
        );
        let env = std::fs::read_to_string(&env_file)
            .unwrap_or_else(|error| panic!("the stand-in recorded its environment: {error}"));
        for var in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
            "PI_CODING_AGENT_DIR",
        ] {
            let value = env
                .lines()
                .find_map(|line| line.strip_prefix(var)?.strip_prefix('='));
            assert!(
                value.is_some_and(|value| Path::new(value).starts_with(&roots)),
                "{var} is not the fixture's own: {value:?}\n{env}"
            );
        }
    }
}
