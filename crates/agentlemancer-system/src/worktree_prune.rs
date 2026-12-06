//! Production `WorktreePruner`: `git worktree prune --expire now --verbose` and its read-only dry
//! run (`ADR-0056`). Plain git, in the removal write's environment: the five relocation variables
//! removed and nothing else. No admin-dir read or deletion, no `worktree remove`, no folder or
//! branch operation, no fallback — git's own prune is the only way a registration goes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::time::Duration;

use agentlemancer_core::ports::{PruneOutput, WorktreePruneError, WorktreePruner};
use agentlemancer_core::prune::ConfirmedPrune;

use crate::worktree_remove::CALL_TIMEOUT_MILLIS;
use crate::{
    GIT_BIN, HOSTILE_GIT_ENV_VARS, RunFailure, reported_argv, run_with_timeout_classified,
};

/// The `WorktreePruner` port's one real adapter.
#[derive(Debug, Clone)]
pub struct GitWorktreePruner {
    git: PathBuf,
}

impl Default for GitWorktreePruner {
    fn default() -> Self {
        Self::on_path()
    }
}

impl GitWorktreePruner {
    /// Uses `git` as found on `PATH` at call time.
    #[must_use]
    pub fn on_path() -> Self {
        Self {
            git: PathBuf::from(GIT_BIN),
        }
    }

    /// Test-only: uses exactly this binary, with no search.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn at(git: PathBuf) -> Self {
        Self { git }
    }

    /// Runs `argv` (element 0 replaced by this adapter's binary), bounded, and returns what the
    /// call did: `Ok(output)` when git ran to the end, else the error that says how it did not.
    fn run(&self, argv: &[OsString]) -> Result<Output, WorktreePruneError> {
        let mut command = std::process::Command::new(&self.git);
        command.args(&argv[1..]);
        for var in HOSTILE_GIT_ENV_VARS {
            command.env_remove(var);
        }
        match run_with_timeout_classified(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS))
        {
            Ok(Some(output)) => Ok(output),
            Ok(None) => Err(WorktreePruneError::Timeout {
                argv: reported_argv(argv),
                after_millis: CALL_TIMEOUT_MILLIS,
            }),
            Err(RunFailure::NotStarted(source)) => Err(WorktreePruneError::NotStarted {
                bin: self.git.clone(),
                source,
            }),
            Err(RunFailure::Lost(source) | RunFailure::Unread { source, .. }) => {
                Err(WorktreePruneError::Lost {
                    argv: reported_argv(argv),
                    source,
                })
            }
        }
    }
}

/// `git -C <root> worktree prune --dry-run --expire now --verbose`.
#[must_use]
pub fn dry_run_argv(root: &Path) -> Vec<OsString> {
    vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        root.as_os_str().to_os_string(),
        OsString::from("worktree"),
        OsString::from("prune"),
        OsString::from("--dry-run"),
        OsString::from("--expire"),
        OsString::from("now"),
        OsString::from("--verbose"),
    ]
}

/// `git -C <root> worktree prune --expire now --verbose` — the whole argv of the one write. Only a
/// [`ConfirmedPrune`] can be passed in.
#[must_use]
pub fn prune_argv(confirmed: &ConfirmedPrune) -> Vec<OsString> {
    vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        confirmed.root().as_os_str().to_os_string(),
        OsString::from("worktree"),
        OsString::from("prune"),
        OsString::from("--expire"),
        OsString::from("now"),
        OsString::from("--verbose"),
    ]
}

/// The error for a completed non-zero exit, both streams kept raw.
fn exited(argv: &[OsString], output: Output) -> WorktreePruneError {
    WorktreePruneError::Exited {
        argv: reported_argv(argv),
        status: output.status.code(),
        stderr: output.stderr,
        stdout: output.stdout,
    }
}

impl WorktreePruner for GitWorktreePruner {
    fn would_prune(&self, root: &Path) -> Result<usize, WorktreePruneError> {
        let argv = dry_run_argv(root);
        let output = self.run(&argv)?;
        if !output.status.success() {
            return Err(exited(&argv, output));
        }
        // git writes one `Removing worktrees/<id>: <reason>` line per registration on stderr and
        // nothing on stdout: counted, never classified. Anything on stdout is a form this was
        // never measured over, so the count is not read.
        if !output.stdout.is_empty() {
            return Err(WorktreePruneError::UnexpectedOutput {
                argv: reported_argv(&argv),
                stdout: output.stdout,
            });
        }
        Ok(String::from_utf8_lossy(&output.stderr)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count())
    }

    fn prune(&self, confirmed: &ConfirmedPrune) -> Result<PruneOutput, WorktreePruneError> {
        let argv = prune_argv(confirmed);
        let output = self.run(&argv)?;
        if output.status.success() {
            Ok(PruneOutput {
                stdout: output.stdout,
                stderr: output.stderr,
            })
        } else {
            Err(exited(&argv, output))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{GitWorktreePruner, dry_run_argv, prune_argv};
    use agentlemancer_core::ports::{WorktreePruneError, WorktreePruner};
    use agentlemancer_core::prune::ConfirmedPrune;
    use std::path::{Path, PathBuf};

    /// A stand-in `git` that records its argv and the relocation variables it was handed, then
    /// writes `stdout`/`stderr` and exits `code`.
    fn standin(dir: &Path, stdout: &str, stderr: &str, code: i32) -> PathBuf {
        let program = dir.join("git");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{dir}/argv'\n\
             env > '{dir}/env'\nprintf '{stdout}'\nprintf '{stderr}' >&2\nexit {code}\n",
            dir = dir.display()
        );
        // Never through a descriptor of this test binary: "text file busy".
        agentlemancer_testkit::write_executable(&program, &script)
            .unwrap_or_else(|error| panic!("{error}"));
        program
    }

    fn confirmed() -> ConfirmedPrune {
        ConfirmedPrune::for_test(PathBuf::from("/w/repo"), vec![PathBuf::from("/w/gone")])
    }

    fn temp() -> tempfile::TempDir {
        tempfile::TempDir::new().unwrap_or_else(|error| panic!("a temp dir: {error}"))
    }

    #[test]
    fn the_argv_is_exactly_the_designs_and_never_removes_a_folder_or_a_branch() {
        let argv: Vec<String> = prune_argv(&confirmed())
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            argv,
            [
                "git",
                "-C",
                "/w/repo",
                "worktree",
                "prune",
                "--expire",
                "now",
                "--verbose"
            ]
        );
        let dry: Vec<String> = dry_run_argv(Path::new("/w/repo"))
            .iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            dry,
            [
                "git",
                "-C",
                "/w/repo",
                "worktree",
                "prune",
                "--dry-run",
                "--expire",
                "now",
                "--verbose"
            ]
        );
    }

    #[test]
    fn the_dry_run_counts_the_non_empty_lines_of_stderr_and_nothing_else() {
        let Some(root) = crate::isolated_test::isolated(
            module_path!(),
            "the_dry_run_counts_the_non_empty_lines_of_stderr_and_nothing_else",
        ) else {
            return;
        };
        let dir = temp();
        let git = standin(
            dir.path(),
            "",
            "Removing worktrees/a: gone\\n\\nRemoving worktrees/b: gone\\n",
            0,
        );
        let pruner = GitWorktreePruner::at(git);
        assert_eq!(pruner.would_prune(Path::new("/w/repo")).ok(), Some(2));
        let recorded = std::fs::read_to_string(dir.path().join("argv")).unwrap_or_default();
        assert!(recorded.contains("--dry-run"), "{recorded}");
        let env = std::fs::read_to_string(dir.path().join("env")).unwrap_or_default();
        crate::isolated_test::assert_child_roots(&env, &root);
        let silent = standin(dir.path(), "", "", 0);
        assert_eq!(
            GitWorktreePruner::at(silent)
                .would_prune(Path::new("/w/repo"))
                .ok(),
            Some(0),
            "exit 0 with empty stderr is zero"
        );
    }

    #[test]
    fn a_dry_run_that_wrote_on_stdout_or_failed_is_unread_never_zero() {
        if crate::isolated_test::isolated(
            module_path!(),
            "a_dry_run_that_wrote_on_stdout_or_failed_is_unread_never_zero",
        )
        .is_none()
        {
            return;
        }
        let dir = temp();
        let loud = standin(dir.path(), "surprise\\n", "", 0);
        assert!(matches!(
            GitWorktreePruner::at(loud).would_prune(Path::new("/w/repo")),
            Err(WorktreePruneError::UnexpectedOutput { .. })
        ));
        let failing = standin(dir.path(), "", "fatal: not a git repository\\n", 128);
        assert!(matches!(
            GitWorktreePruner::at(failing).would_prune(Path::new("/w/repo")),
            Err(WorktreePruneError::Exited {
                status: Some(128),
                ..
            })
        ));
        let missing = GitWorktreePruner::at(dir.path().join("no-such-git"));
        assert!(matches!(
            missing.would_prune(Path::new("/w/repo")),
            Err(WorktreePruneError::NotStarted { .. })
        ));
    }

    #[test]
    fn a_prune_keeps_both_streams_and_hands_git_no_relocation_variable() {
        let Some(root) = crate::isolated_test::isolated(
            module_path!(),
            "a_prune_keeps_both_streams_and_hands_git_no_relocation_variable",
        ) else {
            return;
        };
        let dir = temp();
        let git = standin(
            dir.path(),
            "",
            "Removing worktrees/gone: gitdir file points to non-existent location\\n",
            0,
        );
        // SAFETY-free: the variable is set on the child only, through the adapter's own removal of
        // it; the parent's environment is never touched. `GIT_DIR` is absent in the child whatever
        // this process holds.
        let output = GitWorktreePruner::at(git).prune(&confirmed());
        let Ok(output) = output else {
            panic!("a clean prune: {output:?}");
        };
        assert_eq!(output.stdout, Vec::<u8>::new());
        assert!(String::from_utf8_lossy(&output.stderr).starts_with("Removing worktrees/gone"));
        let env = std::fs::read_to_string(dir.path().join("env")).unwrap_or_default();
        crate::isolated_test::assert_child_roots(&env, &root);
        for var in [
            "GIT_DIR=",
            "GIT_WORK_TREE=",
            "GIT_COMMON_DIR=",
            "GIT_INDEX_FILE=",
            "GIT_CEILING_DIRECTORIES=",
        ] {
            assert!(!env.lines().any(|line| line.starts_with(var)), "{var}");
        }
        let recorded = std::fs::read_to_string(dir.path().join("argv")).unwrap_or_default();
        assert!(!recorded.contains("--dry-run"));
        assert!(recorded.lines().any(|line| line == "prune"));
    }

    #[test]
    fn a_prune_that_exits_non_zero_is_an_error_with_git_s_words() {
        if crate::isolated_test::isolated(
            module_path!(),
            "a_prune_that_exits_non_zero_is_an_error_with_git_s_words",
        )
        .is_none()
        {
            return;
        }
        let dir = temp();
        let git = standin(dir.path(), "", "error: could not remove\\n", 1);
        let result = GitWorktreePruner::at(git).prune(&confirmed());
        let Err(WorktreePruneError::Exited { status, stderr, .. }) = result else {
            panic!("an exit error: {result:?}");
        };
        assert_eq!(status, Some(1));
        assert!(String::from_utf8_lossy(&stderr).contains("could not remove"));
    }
}
