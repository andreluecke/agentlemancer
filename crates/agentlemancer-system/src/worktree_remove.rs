//! Production `WorktreeRemover`: one `git worktree remove` shell-out — the removal write
//! (`ADR-0020`); creation is `worktree_create`'s (`ADR-0042`). Its second write, the one forced
//! form, is reachable only from a `ConfirmedForce` (`ADR-0055`).
//!
//! Follows `repo_probe`'s own discipline exactly (module doc there): `Command::new(GIT_BIN)`,
//! hostile `git` env vars stripped, `run_with_timeout`, folder existence checked
//! structurally rather than inferred from git's wording, `thiserror` at the boundary,
//! retriable-vs-terminal structural. It does not reuse `RepoProbe` itself: a **write** earns its
//! own port for reasons `RepoProbe` never needed (see
//! `agentlemancer_core::ports::WorktreeRemover`'s own doc).

use std::ffi::OsString;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agentlemancer_core::domain::WorktreeTarget;
use agentlemancer_core::ports::{WorktreeRemoveError, WorktreeRemover};
use agentlemancer_core::worktree_remove::{ConfirmedForce, LossReading, LossSet};

use crate::reported_argv;
use crate::run_with_timeout;
use crate::{GIT_BIN, HOSTILE_GIT_ENV_VARS};

/// Bound on one `git worktree remove` call (and on each of the loss set's reads).
pub const CALL_TIMEOUT_MILLIS: u64 = 5_000;

/// The `WorktreeRemover` port's one real adapter: plain `git worktree remove`, and — only from a
/// `ConfirmedForce` — the one forced form.
#[derive(Debug, Clone)]
pub struct GitWorktreeRemover {
    git: PathBuf,
}

impl Default for GitWorktreeRemover {
    fn default() -> Self {
        Self::on_path()
    }
}

impl GitWorktreeRemover {
    /// Uses `git` as found on `PATH` at call time.
    #[must_use]
    pub fn on_path() -> Self {
        Self {
            git: PathBuf::from(GIT_BIN),
        }
    }

    /// Uses exactly this binary, with no search — the injection point for tests and for an
    /// unusual installation.
    #[must_use]
    pub fn at(git: PathBuf) -> Self {
        Self { git }
    }
}

/// `git -C <root> worktree remove <toplevel>` — the whole argv, as a pure function (A6).
///
/// Element 0 is the binary's own name, matching this crate's other argv builders
/// (`agentlemancer_system::ps::terminate_argv`) so an error type can print the whole invocation as one
/// vector.
///
/// **Never `-f`/`--force`, structurally**: there is no branch in this function that could add a
/// third argument to `worktree remove`, so a caller cannot reach one by any combination of
/// inputs — the "no `-f` can appear" property `A6` asks for is a fact about this function's
/// *shape*, not a value it happens not to produce today.
#[must_use]
pub fn remove_argv(target: &WorktreeTarget) -> Vec<OsString> {
    vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        target.root().as_os_str().to_os_string(),
        OsString::from("worktree"),
        OsString::from("remove"),
        target.toplevel().as_os_str().to_os_string(),
    ]
}

/// `git -C <root> worktree remove --force <toplevel>` — the whole forced argv (`ADR-0055`).
///
/// Only a [`ConfirmedForce`] — minted by `plan` after the typed name and every fresh gate — can
/// be passed in, and the argv holds exactly one `--force`.
#[must_use]
pub fn force_remove_argv(force: &ConfirmedForce) -> Vec<OsString> {
    let target = force.removal().target();
    vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        target.root().as_os_str().to_os_string(),
        OsString::from("worktree"),
        OsString::from("remove"),
        OsString::from("--force"),
        target.toplevel().as_os_str().to_os_string(),
    ]
}

/// The two reads that make up a loss set: git's status bytes, then its submodule status.
#[must_use]
pub fn loss_argvs(target: &WorktreeTarget) -> [Vec<OsString>; 2] {
    let at = |args: &[&str]| {
        let mut argv = vec![
            OsString::from(GIT_BIN),
            OsString::from("-C"),
            target.toplevel().as_os_str().to_os_string(),
        ];
        argv.extend(args.iter().map(OsString::from));
        argv
    };
    [
        at(&[
            "status",
            "--porcelain=v2",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
            "--no-renames",
        ]),
        at(&["submodule", "status"]),
    ]
}

/// Whether the folder `relative` (a submodule's path in `toplevel`) holds a checkout: `Ok(true)`
/// when `<folder>/.git` exists, `Ok(false)` when the folder exists without one, `Err` when either
/// could not be read or the folder is gone (a submodule git lists as initialised has a folder).
fn holds_checkout(toplevel: &Path, relative: &Path) -> Result<bool, String> {
    let folder = toplevel.join(relative);
    std::fs::symlink_metadata(&folder).map_err(|error| {
        format!(
            "could not read the submodule folder {} ({error})",
            folder.display()
        )
    })?;
    match std::fs::symlink_metadata(folder.join(".git")) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(format!(
            "could not read {} ({error})",
            folder.join(".git").display()
        )),
    }
}

impl GitWorktreeRemover {
    /// One read of the loss set: `argv` run in this remover's environment, its stdout when it
    /// exited zero, else the words of what happened.
    fn read_stdout(&self, argv: &[OsString]) -> Result<Vec<u8>, String> {
        let name = argv
            .get(3)
            .map_or_else(String::new, |word| word.to_string_lossy().into_owned());
        let mut command = std::process::Command::new(&self.git);
        command.args(&argv[1..]);
        for var in HOSTILE_GIT_ENV_VARS {
            command.env_remove(var);
        }
        match run_with_timeout(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS)) {
            Err(source) => Err(format!(
                "git {name} could not be run: {} ({source})",
                self.git.display()
            )),
            Ok(None) => Err(format!(
                "git {name} did not finish within {CALL_TIMEOUT_MILLIS} ms and was stopped"
            )),
            Ok(Some(output)) if output.status.success() => Ok(output.stdout),
            Ok(Some(output)) => {
                let said = String::from_utf8_lossy(&output.stderr);
                let first = said
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("");
                let status = output
                    .status
                    .code()
                    .map_or_else(|| "a signal".to_owned(), |code| code.to_string());
                Err(format!("git {name} exited {status}: {}", first.trim()))
            }
        }
    }

    /// One removal call over `argv` (plain or forced), with the four-point folder discipline
    /// below (`ADR-0020`).
    fn run_removal(
        &self,
        target: &WorktreeTarget,
        argv: &[OsString],
    ) -> Result<(), WorktreeRemoveError> {
        // Builder's contract (`ADR-0020`, D9, D16, D17d, `F20-I3`): mirror `RepoProbe::run`'s own
        // four-point folder-existence discipline exactly — a git failure and a vanished folder
        // are different facts, told apart structurally by asking the filesystem, at every point
        // this function could observe the difference, never by matching on git's wording:
        //
        // 1. Before spawning at all: `target.toplevel().exists()` false → `FolderGone`
        //    immediately (the common case — a worktree removed out from under agentlemancer by
        //    something else — caught without even trying to spawn `git`).
        // 2. If `run_with_timeout` itself errors (git could not be spawned): re-check
        //    `target.toplevel().exists()` — `false` → `FolderGone` (the folder vanished in the
        //    gap between check 1 and the spawn attempt); `true` → `Unavailable`.
        // 3. If `run_with_timeout` returns `None` (the bound was exceeded): re-check existence —
        //    `false` → `FolderGone`; `true` → `Timeout`.
        // 4. **The gap `F20-I3` closes**: if git *did* run and exited non-zero, do not assume the
        //    non-zero exit is git's own refusal — re-check `target.toplevel().exists()` one more
        //    time before building `command_failed`. `false` → `FolderGone` (the folder
        //    disappeared *during* the call — `worktree_remove_adapter.rs`'s own
        //    `a_folder_that_vanishes_during_the_call_is_reported_as_folder_gone_not_a_command_failure`
        //    drives this with a `git`-standing-in script that deletes its own target before
        //    exiting non-zero, so the precheck at point 1 cannot have caught it); `true` →
        //    `WorktreeRemoveError::command_failed(argv, &raw_stderr_bytes)` — that constructor is
        //    the *only* place the usable-vs-not decision is made for a **genuine** refusal
        //    (F8-I7); do not decide it here.
        //
        // Otherwise: build `Command::new(&self.git)` from `argv[1..]`, with `self.git`
        // overriding element 0's `GIT_BIN` default; strip the same hostile `GIT_*` env vars
        // `repo_probe` strips; run through `run_with_timeout(&mut command,
        // Duration::from_millis(CALL_TIMEOUT_MILLIS))`.
        let folder = target.toplevel();
        let folder_gone = || WorktreeRemoveError::FolderGone {
            folder: folder.to_path_buf(),
        };

        if !folder.exists() {
            return Err(folder_gone());
        }

        let mut command = std::process::Command::new(&self.git);
        command.args(&argv[1..]);
        for var in HOSTILE_GIT_ENV_VARS {
            command.env_remove(var);
        }

        let outcome = run_with_timeout(&mut command, Duration::from_millis(CALL_TIMEOUT_MILLIS))
            .map_err(|source| {
                if folder.exists() {
                    WorktreeRemoveError::Unavailable {
                        bin: self.git.clone(),
                        source,
                    }
                } else {
                    folder_gone()
                }
            })?;

        let output = match outcome {
            Some(output) => output,
            None if folder.exists() => {
                return Err(WorktreeRemoveError::Timeout {
                    argv: reported_argv(argv),
                    after_millis: CALL_TIMEOUT_MILLIS,
                });
            }
            None => return Err(folder_gone()),
        };

        if output.status.success() {
            return Ok(());
        }

        if !folder.exists() {
            return Err(folder_gone());
        }

        // Ended by a signal: no refusal was completed, so whatever it wrote is never read and no
        // forced deletion can follow (ADR-0055).
        if output.status.code().is_none() {
            return Err(WorktreeRemoveError::Signaled {
                argv: reported_argv(argv),
                signal: output.status.signal(),
            });
        }

        Err(WorktreeRemoveError::command_failed(
            reported_argv(argv),
            &output.stderr,
        ))
    }
}

impl WorktreeRemover for GitWorktreeRemover {
    fn remove(&self, target: &WorktreeTarget) -> Result<(), WorktreeRemoveError> {
        self.run_removal(target, &remove_argv(target))
    }

    fn read_loss(&self, target: &WorktreeTarget) -> LossReading {
        let [status, submodules] = loss_argvs(target);
        let status = match self.read_stdout(&status) {
            Ok(bytes) => bytes,
            Err(found) => return LossReading::Unread { found },
        };
        let submodules = match self.read_stdout(&submodules) {
            Ok(bytes) => bytes,
            Err(found) => return LossReading::Unread { found },
        };
        LossSet::parse(status, submodules, |relative| {
            holds_checkout(target.toplevel(), relative)
        })
    }

    fn force_remove(&self, force: &ConfirmedForce) -> Result<(), WorktreeRemoveError> {
        self.run_removal(force.removal().target(), &force_remove_argv(force))
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use agentlemancer_core::domain::WorktreeTarget;
    use agentlemancer_core::ports::WorktreeRemover;
    use agentlemancer_core::worktree_remove::{
        Answered, BranchChoice, BranchStep, ConfirmedForce, LossReading, ShownDialog,
        WorktreeRemoval,
    };

    use super::{GitWorktreeRemover, force_remove_argv, loss_argvs, remove_argv};

    /// A stand-in `git` that records one line of argv per call in `<dir>/calls` and answers by its
    /// first sub-command: `status` writes `status_out`, `submodule` writes `submodule_out`, `worktree`
    /// exits `worktree_code`. Written by `agentlemancer_testkit`'s one writer, never through a
    /// descriptor of this test binary ("text file busy").
    fn standin(dir: &Path, status_out: &str, submodule_out: &str, worktree_code: i32) -> PathBuf {
        let program = dir.join("git");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{dir}/calls'\n\
             env > '{dir}/env'\n\
             case \"$3\" in\n\
             status) printf '{status_out}' ;;\n\
             submodule) printf '{submodule_out}' ;;\n\
             worktree) exit {worktree_code} ;;\n\
             esac\n",
            dir = dir.display()
        );
        agentlemancer_testkit::write_executable(&program, &script)
            .unwrap_or_else(|error| panic!("{error}"));
        program
    }

    fn target(dir: &Path) -> WorktreeTarget {
        let toplevel = dir.join("repo-feat");
        std::fs::create_dir_all(&toplevel).unwrap_or_else(|error| panic!("{error}"));
        WorktreeTarget::for_test(dir.join("repo"), toplevel)
            .unwrap_or_else(|| panic!("a linked worktree"))
    }

    fn force_of(target: WorktreeTarget) -> ConfirmedForce {
        ConfirmedForce::for_test(
            WorktreeRemoval::for_test(target, BranchStep::NoBranch, None, Vec::new())
                .with_answered(Answered::for_test(
                    BranchChoice::NoBranch,
                    ShownDialog {
                        branch: None,
                        open_panes: (0, Vec::new()),
                        buried: 0,
                    },
                )),
        )
    }

    fn words(argv: &[std::ffi::OsString]) -> Vec<String> {
        argv.iter()
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn exactly_one_force_appears_and_only_in_the_forced_argv() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let target = target(dir.path());
        let plain = words(&remove_argv(&target));
        assert!(
            !plain
                .iter()
                .any(|word| word.starts_with("--force") || word == "-f")
        );
        let forced = words(&force_remove_argv(&force_of(target.clone())));
        assert_eq!(forced.iter().filter(|word| *word == "--force").count(), 1);
        assert_eq!(forced[4..6], ["remove", "--force"]);
        assert_eq!(
            forced.last().map(String::as_str),
            target.toplevel().to_str()
        );
    }

    #[test]
    fn the_loss_reads_are_git_s_own_status_and_submodule_status() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let target = target(dir.path());
        let [status, submodules] = loss_argvs(&target);
        let status = words(&status);
        assert_eq!(
            status[3..],
            [
                "status",
                "--porcelain=v2",
                "-z",
                "--untracked-files=all",
                "--ignore-submodules=none",
                "--no-renames"
            ]
        );
        assert_eq!(words(&submodules)[3..], ["submodule", "status"]);
    }

    #[test]
    fn a_loss_read_parses_git_s_bytes_and_a_failed_or_unknown_read_is_unread_never_empty() {
        let Some(root) = crate::isolated_test::isolated(
            module_path!(),
            "a_loss_read_parses_git_s_bytes_and_a_failed_or_unknown_read_is_unread_never_empty",
        ) else {
            return;
        };
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let target = target(dir.path());
        let git = standin(dir.path(), "? a.txt\\0", "", 0);
        let LossReading::Read(set) = GitWorktreeRemover::at(git).read_loss(&target) else {
            panic!("a loss set");
        };
        assert_eq!(set.counts().untracked, 1);
        let env = std::fs::read_to_string(dir.path().join("env")).unwrap_or_default();
        crate::isolated_test::assert_child_roots(&env, &root);
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();
        assert_eq!(
            calls.lines().count(),
            2,
            "the status then the submodule status: {calls}"
        );
        let unknown = standin(dir.path(), "# branch.head x\\0", "", 0);
        assert!(matches!(
            GitWorktreeRemover::at(unknown).read_loss(&target),
            LossReading::Unread { .. }
        ));
        let missing = GitWorktreeRemover::at(dir.path().join("no-such-git"));
        let LossReading::Unread { found } = missing.read_loss(&target) else {
            panic!("unread");
        };
        assert!(found.contains("could not be run"), "{found}");
    }

    #[test]
    fn a_forced_removal_runs_git_with_the_one_force_and_a_refusal_is_the_same_error_as_plain() {
        let Some(root) = crate::isolated_test::isolated(
            module_path!(),
            "a_forced_removal_runs_git_with_the_one_force_and_a_refusal_is_the_same_error_as_plain",
        ) else {
            return;
        };
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let target = target(dir.path());
        let force = force_of(target.clone());
        let git = standin(dir.path(), "", "", 0);
        assert!(GitWorktreeRemover::at(git).force_remove(&force).is_ok());
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();
        assert!(calls.contains("worktree remove --force"), "{calls}");
        let env = std::fs::read_to_string(dir.path().join("env")).unwrap_or_default();
        crate::isolated_test::assert_child_roots(&env, &root);
        let refusing = standin(dir.path(), "", "", 1);
        let error = GitWorktreeRemover::at(refusing).force_remove(&force);
        assert!(
            error.is_err(),
            "a non-zero exit with the folder still there is the refusal"
        );
    }
}
