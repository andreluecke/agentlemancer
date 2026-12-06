//! Production `WorktreeCreator`: one `git worktree add` (`ADR-0042`, ruling L11) — the write that
//! runs the repository's own hooks, so a `post-checkout` hook sets the new worktree up.
//!
//! Not a [`crate::worktree_probe::GitCall`]: those are observation calls with an allowlisted
//! environment and options that switch the user's configuration off. This call is the user's own
//! `git worktree add`, run with the user's environment minus every `GIT_*` variable (an inherited
//! one would aim the write at another repository), plus `GIT_TERMINAL_PROMPT=0` (no credential
//! prompt can block) and `GIT_NO_LAZY_FETCH=1` (a partial clone's checkout fails honestly rather
//! than fetching — "nothing is fetched", L15; honoured from git 2.44, which the caller checks
//! first). Never `-f`/`--force`, `-B`, `--detach`, `--no-checkout`, `--guess-remote` or a
//! `core.hooksPath` override: [`create_argv`] has no branch that adds one.
//!
//! The runner tells "git never started" from "git started and was lost" and from "git exited and
//! its words could not be read" (the crate's private `RunFailure`): only the first may be read as
//! "nothing was created", and the caller re-reads the world after every result that is not a
//! clean exit (`ADR-0042`'s outcome rule). Its output goes to capture files git holds itself, so
//! a creation outlives the process that asked for it (`ADR-0044`).

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::ports::{CancelRequest, WorktreeCreateError, WorktreeCreator};
use agentlemancer_core::worktree_create::{BranchPlan, GitRun, WorktreeCreation};

use crate::{
    GIT_BIN, RunFailure, Stoppable, reported_argv, run_outliving_with_timeout,
    run_owned_stoppable_with_timeout,
};

/// Bound on one `git worktree add`, hooks included: a checkout plus a setup hook (copying files,
/// installing dependencies) is minutes, not the 5 s a removal gets.
pub const CREATE_TIMEOUT_MILLIS: u64 = 600_000;

/// The `WorktreeCreator` port's one real adapter.
#[derive(Debug, Clone)]
pub struct GitWorktreeCreator {
    git: PathBuf,
}

impl GitWorktreeCreator {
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
}

/// The whole argv (element 0 is `git`): `git -C <root> worktree add …` per plan —
/// `-- <target> <branch>` to check a local branch out, `--track -b <b> -- <target>
/// refs/remotes/<r>/<b>` for a remote-tracking one, `--no-track -b <b> -- <target> <oid>` for a
/// new branch at the base's sampled tip or at `--from`'s commit.
#[must_use]
pub fn create_argv(creation: &WorktreeCreation) -> Vec<OsString> {
    let mut argv = vec![
        OsString::from(GIT_BIN),
        OsString::from("-C"),
        creation.root().as_os_str().to_os_string(),
        OsString::from("worktree"),
        OsString::from("add"),
    ];
    let target = creation.target().as_os_str().to_os_string();
    match creation.plan() {
        BranchPlan::CheckOutLocal { branch } => {
            argv.extend([
                OsString::from("--"),
                target,
                OsString::from(branch.as_str()),
            ]);
        }
        BranchPlan::TrackRemote { branch, remote } => {
            argv.extend([
                OsString::from("--track"),
                OsString::from("-b"),
                OsString::from(branch.as_str()),
                OsString::from("--"),
                target,
                OsString::from(format!(
                    "refs/remotes/{}/{}",
                    remote.as_str(),
                    branch.as_str()
                )),
            ]);
        }
        BranchPlan::NewFromBase { branch, base } => {
            argv.extend([
                OsString::from("--no-track"),
                OsString::from("-b"),
                OsString::from(branch.as_str()),
                OsString::from("--"),
                target,
                OsString::from(base.tip.as_str()),
            ]);
        }
        BranchPlan::NewFrom { branch, commit, .. } => {
            argv.extend([
                OsString::from("--no-track"),
                OsString::from("-b"),
                OsString::from(branch.as_str()),
                OsString::from("--"),
                target,
                OsString::from(commit.as_str()),
            ]);
        }
    }
    argv
}

/// The write's exact environment: `parent` (production: `std::env::vars_os()`) minus every name
/// starting `GIT_`, plus `GIT_TERMINAL_PROMPT=0` and `GIT_NO_LAZY_FETCH=1`.
pub fn create_env(
    parent: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = parent
        .into_iter()
        .filter(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_"))
        .collect();
    env.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
    env.push(("GIT_NO_LAZY_FETCH".into(), "1".into()));
    env
}

impl GitWorktreeCreator {
    /// The command `creation` describes: git's argv and exact environment, in the repository's root.
    fn command_for(&self, creation: &WorktreeCreation) -> (Command, Vec<OsString>) {
        let argv = create_argv(creation);
        let mut command = Command::new(&self.git);
        command
            .args(&argv[1..])
            .env_clear()
            .envs(create_env(std::env::vars_os()))
            .current_dir(creation.root());
        (command, argv)
    }
}

impl WorktreeCreator for GitWorktreeCreator {
    fn create_stoppable(
        &self,
        creation: &WorktreeCreation,
        cancel: &CancelRequest,
    ) -> Result<GitRun, WorktreeCreateError> {
        let (mut command, argv) = self.command_for(creation);
        if cancel.is_requested() {
            return Err(WorktreeCreateError::Stopped { argv: Vec::new() });
        }
        match run_owned_stoppable_with_timeout(
            &mut command,
            Duration::from_millis(CREATE_TIMEOUT_MILLIS),
            cancel,
        ) {
            Err(RunFailure::NotStarted(source)) => Err(WorktreeCreateError::NotStarted {
                bin: self.git.clone(),
                source,
            }),
            Err(RunFailure::Lost(source)) => Err(WorktreeCreateError::Lost {
                argv: reported_argv(&argv),
                source,
            }),
            Err(RunFailure::Unread { status, source }) => Err(WorktreeCreateError::Unread {
                argv: reported_argv(&argv),
                code: status.code(),
                source,
            }),
            Ok(Stoppable::TimedOut) => Err(WorktreeCreateError::Timeout {
                argv: reported_argv(&argv),
                after_millis: CREATE_TIMEOUT_MILLIS,
            }),
            Ok(Stoppable::Stopped) => Err(WorktreeCreateError::Stopped {
                argv: reported_argv(&argv),
            }),
            Ok(Stoppable::Exited(output)) => Ok(GitRun {
                status: output.status.code(),
                stdout: output.stdout,
                stderr: output.stderr,
            }),
        }
    }

    fn create(&self, creation: &WorktreeCreation) -> Result<GitRun, WorktreeCreateError> {
        let (mut command, argv) = self.command_for(creation);
        match run_outliving_with_timeout(&mut command, Duration::from_millis(CREATE_TIMEOUT_MILLIS))
        {
            Err(RunFailure::NotStarted(source)) => Err(WorktreeCreateError::NotStarted {
                bin: self.git.clone(),
                source,
            }),
            Err(RunFailure::Lost(source)) => Err(WorktreeCreateError::Lost {
                argv: reported_argv(&argv),
                source,
            }),
            Err(RunFailure::Unread { status, source }) => Err(WorktreeCreateError::Unread {
                argv: reported_argv(&argv),
                code: status.code(),
                source,
            }),
            Ok(None) => Err(WorktreeCreateError::Timeout {
                argv: reported_argv(&argv),
                after_millis: CREATE_TIMEOUT_MILLIS,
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
    use super::{GitWorktreeCreator, create_argv, create_env};
    use agentlemancer_core::git_facts::{BaseBranch, BaseSource, BranchName, Oid, RemoteName};
    use agentlemancer_core::ports::{WorktreeCreateError, WorktreeCreator};
    use agentlemancer_core::worktree_create::{BranchPlan, WorktreeCreation, plan_creation};
    use agentlemancer_core::worktree_path::{PathTemplate, Slug};
    use std::ffi::OsString;
    use std::path::Path;

    const TIP: &str = "1111111111111111111111111111111111111111";

    fn oid() -> Oid {
        Oid::parse(TIP).unwrap_or_else(|| panic!("a full id"))
    }

    fn b() -> BranchName {
        BranchName::new("fix/1".to_owned())
    }

    fn creation(plan: BranchPlan) -> WorktreeCreation {
        let slug = Slug::of("fix/1").unwrap_or_else(|| panic!("slugs"));
        plan_creation(
            Path::new("/src/repo"),
            plan,
            &PathTemplate::default_template(),
            &slug,
            None,
        )
        .unwrap_or_else(|refusal| panic!("{refusal}"))
    }

    fn words(argv: &[OsString]) -> Vec<String> {
        argv.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn each_plan_has_its_one_argv_and_none_can_force() {
        let head = ["git", "-C", "/src/repo", "worktree", "add"];
        let cases = [
            (
                BranchPlan::CheckOutLocal { branch: b() },
                vec!["--", "/src/repo-fix-1", "fix/1"],
            ),
            (
                BranchPlan::TrackRemote {
                    branch: b(),
                    remote: RemoteName::new("origin".to_owned()),
                },
                vec![
                    "--track",
                    "-b",
                    "fix/1",
                    "--",
                    "/src/repo-fix-1",
                    "refs/remotes/origin/fix/1",
                ],
            ),
            (
                BranchPlan::NewFromBase {
                    branch: b(),
                    base: BaseBranch {
                        name: BranchName::new("main".to_owned()),
                        tip: oid(),
                        source: BaseSource::Main,
                    },
                },
                vec!["--no-track", "-b", "fix/1", "--", "/src/repo-fix-1", TIP],
            ),
            (
                BranchPlan::NewFrom {
                    branch: b(),
                    typed: "-f".to_owned(),
                    commit: oid(),
                },
                vec!["--no-track", "-b", "fix/1", "--", "/src/repo-fix-1", TIP],
            ),
        ];
        for (plan, tail) in cases {
            let argv = words(&create_argv(&creation(plan)));
            let expected: Vec<String> = head
                .iter()
                .chain(tail.iter())
                .map(|word| (*word).to_owned())
                .collect();
            assert_eq!(argv, expected);
            for forbidden in [
                "-f",
                "--force",
                "-B",
                "--detach",
                "--no-checkout",
                "--guess-remote",
            ] {
                assert!(
                    !argv.iter().any(|word| word == forbidden),
                    "{forbidden} in {argv:?}"
                );
            }
        }
    }

    #[test]
    fn the_environment_drops_every_git_variable_and_sets_the_two_guards() {
        let parent = [
            ("PATH", "/bin"),
            ("HOME", "/h"),
            ("GIT_DIR", "/elsewhere"),
            ("GIT_WORK_TREE", "/w"),
            ("GIT_TERMINAL_PROMPT", "1"),
            ("GIT_NO_LAZY_FETCH", "0"),
            ("GIT_CONFIG_PARAMETERS", "'core.hooksPath'='/dev/null'"),
            ("XGIT_KEEP", "kept"),
        ]
        .map(|(name, value)| (OsString::from(name), OsString::from(value)));
        let env = create_env(parent);
        let pairs: Vec<(String, String)> = env
            .iter()
            .map(|(name, value)| {
                (
                    name.to_string_lossy().into_owned(),
                    value.to_string_lossy().into_owned(),
                )
            })
            .collect();
        let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        assert_eq!(
            pairs,
            owned(&[
                ("PATH", "/bin"),
                ("HOME", "/h"),
                ("XGIT_KEEP", "kept"),
                ("GIT_TERMINAL_PROMPT", "0"),
                ("GIT_NO_LAZY_FETCH", "1"),
            ])
        );
    }

    #[test]
    fn a_git_that_cannot_be_started_is_not_started() {
        let missing = std::env::temp_dir().join("agentlemancer-no-such-git-binary");
        let outcome = GitWorktreeCreator::at(missing.clone())
            .create(&creation(BranchPlan::CheckOutLocal { branch: b() }));
        assert!(
            matches!(&outcome, Err(WorktreeCreateError::NotStarted { bin, .. }) if *bin == missing),
            "{outcome:?}"
        );
    }
}
