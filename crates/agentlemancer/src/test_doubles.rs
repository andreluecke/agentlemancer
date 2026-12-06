//! Test doubles this crate's own tests share. Compiled only under `cfg(test)`.
//!
//! `core::ports::fakes` covers the two OS-facing ports, because there is no local substitute
//! for a running `WezTerm` or the OS process table. The third port has no fake there **on
//! purpose**: an `HarnessAdapter`'s hostile files are locally substituted *inside* each
//! adapter (a temp `~/.claude` tree, a temp fixture database), which is the higher-fidelity
//! test and the one `agentlemancer-agents` runs.
//!
//! The shell's tests need something different and much smaller: an adapter that answers the
//! four questions `gather`, `execute`, and `integration` ask, with answers a test names
//! directly. Building a temp `~/.claude` tree to check that `execute` asks the *right* adapter
//! for a resume command line would test the adapter, not the shell.
//!
//! Kept in one module rather than one copy per test module so the three call sites cannot
//! drift into three slightly different adapters.

use std::sync::atomic::{AtomicUsize, Ordering};

use agentlemancer_core::domain::{
    HarnessKind, SessionId, SessionListing, SkippedSession, Timestamp,
};
use agentlemancer_core::ports::{
    Argv, HarnessAdapter, HarnessObservation, HarnessReach, InstallPlan, IntegrationError,
    PlannedWrite, RenameError, SessionSignal,
};
use std::path::PathBuf;

/// What a stub's `rename_session` answers.
///
/// An enum rather than a stored `Result` because the boundary errors are not `Clone` (they wrap
/// `io::Error`), and a stub must be able to answer more than once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenameAnswer {
    /// The write-through succeeded.
    Succeeds,
    /// The harness has no native rename at all.
    Unsupported,
}

/// What a stub's `plan_integration_install` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanAnswer {
    /// A plan holding these writes.
    Writes(Vec<PlannedWrite>),
    /// A plan with no writes — already installed.
    AlreadyInstalled,
    /// The user's config holds something the installer will not touch.
    Refuses {
        /// The file that was refused.
        path: PathBuf,
        /// What the installer expected there.
        expected: String,
        /// What it found instead.
        found: String,
    },
}

/// An `HarnessAdapter` whose every answer a test names outright.
///
/// `Send + Sync` like the real port requires, which is why the counters are atomics rather than
/// cells: the trait is used behind `dyn` across the shell's threads.
#[derive(Debug)]
pub struct StubAdapter {
    harness: HarnessKind,
    reach: HarnessReach,
    sessions: Vec<SessionListing>,
    signals: Vec<SessionSignal>,
    skipped: Vec<SkippedSession>,
    rename: RenameAnswer,
    plan: PlanAnswer,
    applied: AtomicUsize,
    removed: AtomicUsize,
}

impl StubAdapter {
    /// An adapter for `harness` that holds nothing and refuses nothing.
    pub fn new(harness: HarnessKind) -> Self {
        Self {
            harness,
            reach: HarnessReach::Read,
            sessions: Vec::new(),
            signals: Vec::new(),
            skipped: Vec::new(),
            rename: RenameAnswer::Succeeds,
            plan: PlanAnswer::AlreadyInstalled,
            applied: AtomicUsize::new(0),
            removed: AtomicUsize::new(0),
        }
    }

    /// The Sessions this harness reports.
    #[must_use]
    pub fn with_sessions(mut self, sessions: Vec<SessionListing>) -> Self {
        self.sessions = sessions;
        self
    }

    /// The corroborating signals this harness reports — a pid it names for a Session, an
    /// activity hint, a touch. Empty by default, which is a harness that says only *which*
    /// Sessions it holds.
    #[must_use]
    pub fn with_signals(mut self, signals: Vec<SessionSignal>) -> Self {
        self.signals = signals;
        self
    }

    /// Whether this harness's store could be reached.
    #[must_use]
    pub fn with_reach(mut self, reach: HarnessReach) -> Self {
        self.reach = reach;
        self
    }

    /// The entries this harness could not read.
    #[must_use]
    pub fn with_skipped(mut self, skipped: Vec<SkippedSession>) -> Self {
        self.skipped = skipped;
        self
    }

    /// How this harness answers a native rename.
    #[must_use]
    pub fn with_rename(mut self, rename: RenameAnswer) -> Self {
        self.rename = rename;
        self
    }

    /// What planning an install answers.
    #[must_use]
    pub fn with_plan(mut self, plan: PlanAnswer) -> Self {
        self.plan = plan;
        self
    }

    /// How many times a plan was applied.
    pub fn applied(&self) -> usize {
        self.applied.load(Ordering::Relaxed)
    }

    /// How many times the Integration was removed.
    pub fn removed(&self) -> usize {
        self.removed.load(Ordering::Relaxed)
    }
}

impl HarnessAdapter for StubAdapter {
    fn harness(&self) -> HarnessKind {
        self.harness
    }

    /// Always `None`: the stub speaks for whichever harness a test names it, and inventing a
    /// resume-flag grammar here would let a test pass against a parse no real adapter has.
    /// Tests that need an argv-named Session build the `ProcessObservation` themselves.
    fn session_in_argv(&self, _args: &str) -> Option<agentlemancer_core::domain::SessionId> {
        None
    }

    fn observe(&self, now: Timestamp) -> HarnessObservation {
        HarnessObservation {
            harness: self.harness,
            at: now,
            reach: self.reach.clone(),
            sessions: self.sessions.clone(),
            signals: self.signals.clone(),
            skipped: self.skipped.clone(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }
    }

    fn resume_argv(&self, session: &SessionId) -> Argv {
        Argv::new(
            "stub".to_owned(),
            vec!["--resume".to_owned(), session.as_str().to_owned()],
        )
    }

    fn summon_argv(&self, _prompt: Option<&agentlemancer_core::ports::SummonPrompt>) -> Argv {
        Argv::new("stub".to_owned(), Vec::new())
    }

    fn rename_session(&self, _session: &SessionId, _title: &str) -> Result<(), RenameError> {
        match self.rename {
            RenameAnswer::Succeeds => Ok(()),
            RenameAnswer::Unsupported => Err(RenameError::Unsupported {
                harness: self.harness,
            }),
        }
    }

    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError> {
        match &self.plan {
            PlanAnswer::Writes(writes) => Ok(InstallPlan {
                harness: self.harness,
                writes: writes.clone(),
            }),
            PlanAnswer::AlreadyInstalled => Ok(InstallPlan {
                harness: self.harness,
                writes: Vec::new(),
            }),
            PlanAnswer::Refuses {
                path,
                expected,
                found,
            } => Err(IntegrationError::ConfigUnexpected {
                path: path.clone(),
                expected: expected.clone(),
                found: found.clone(),
            }),
        }
    }

    fn apply_integration(&self, _plan: &InstallPlan) -> Result<(), IntegrationError> {
        self.applied.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn uninstall_integration(&self) -> Result<(), IntegrationError> {
        self.removed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// The `Effects::worktree_remover`/`Shell::worktree_remover` every test that does not exercise
/// `Command::RemoveWorktree` passes (`ADR-0020`); it panics if called.
#[derive(Debug, Clone, Copy, Default)]
pub struct StubWorktreeRemover;

impl agentlemancer_core::ports::WorktreeRemover for StubWorktreeRemover {
    fn remove(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        unimplemented!("no test using this stub exercises Command::RemoveWorktree")
    }

    fn read_loss(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> agentlemancer_core::worktree_remove::LossReading {
        unimplemented!("no test using this stub exercises Command::RemoveWorktree")
    }

    fn force_remove(
        &self,
        _force: &agentlemancer_core::worktree_remove::ConfirmedForce,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        unimplemented!("no test using this stub exercises Command::RemoveWorktree")
    }
}

/// The `Effects::branch_deleter`/`Shell::branch_deleter` every test that does not exercise a
/// requested removal's branch step passes (`ADR-0043`); it panics if called.
#[derive(Debug, Clone, Copy, Default)]
pub struct StubBranchDeleter;

impl agentlemancer_core::ports::BranchDeleter for StubBranchDeleter {
    fn delete(
        &self,
        _deletion: &agentlemancer_core::worktree_remove::BranchDeletion,
    ) -> Result<
        agentlemancer_core::worktree_create::GitRun,
        agentlemancer_core::ports::BranchDeleteError,
    > {
        unimplemented!("no test using this stub exercises a branch deletion")
    }
}

/// The `Effects::removal_reader` every test that does not exercise a removal's read-back passes
/// (`ADR-0043`); it panics if called.
#[derive(Debug, Clone, Copy, Default)]
pub struct StubRemovalReader;

impl crate::removal::RemovalReader for StubRemovalReader {
    fn listed(
        &self,
        _root: &std::path::Path,
    ) -> Result<Vec<std::path::PathBuf>, agentlemancer_core::git_facts::GitFailure> {
        unimplemented!("no test using this stub reads a removal back")
    }

    fn branch_tip(
        &self,
        _root: &std::path::Path,
        _branch: &agentlemancer_core::git_facts::BranchName,
    ) -> Result<Option<agentlemancer_core::git_facts::Oid>, agentlemancer_core::git_facts::GitFailure>
    {
        unimplemented!("no test using this stub reads a removal back")
    }

    fn proof_inputs(
        &self,
        _root: &std::path::Path,
        _branch: &agentlemancer_core::git_facts::BranchName,
    ) -> Result<crate::removal::ProofInputs, agentlemancer_core::git_facts::GitFailure> {
        unimplemented!("no test using this stub reads a removal back")
    }

    fn lock(
        &self,
        _root: &std::path::Path,
        _toplevel: &std::path::Path,
    ) -> agentlemancer_core::worktree_remove::LockReading {
        unimplemented!("no test using this stub reads a removal back")
    }
}

/// A `WorktreeRemover` that always succeeds, but *counts* — for a test that must prove D10's
/// gate refused **without ever calling the port**, which `StubWorktreeRemover`'s panic could
/// never distinguish from "never reached this line for an unrelated reason" (`ADR-0020`, F10-I2).
///
/// `Clone`s share the same counter (an `Arc` inside), so a test can hand one clone to a `Shell`
/// (which owns it as a boxed trait object) and keep another to read `call_count()` back.
#[derive(Debug, Clone, Default)]
pub struct RecordingWorktreeRemover {
    calls: std::sync::Arc<AtomicUsize>,
}

impl RecordingWorktreeRemover {
    /// A fresh remover, zero calls so far.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many times [`Self::remove`] was actually called.
    #[must_use]
    pub fn call_count(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }
}

impl agentlemancer_core::ports::WorktreeRemover for RecordingWorktreeRemover {
    fn remove(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn read_loss(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> agentlemancer_core::worktree_remove::LossReading {
        agentlemancer_core::worktree_remove::LossReading::Unread {
            found: "this double reads nothing".to_owned(),
        }
    }

    fn force_remove(
        &self,
        _force: &agentlemancer_core::worktree_remove::ConfirmedForce,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// A `WorktreeRemover` that always refuses, exactly as git itself would for a dirty worktree —
/// for A8's own shell-level test (`F16-I2`): what a Card's `Standing` reads *after* a completed
/// Bury whose own archive removal then fails. Never `Unavailable`/`Timeout` (retriable, and not
/// what this double is for): always `WorktreeRemoveError::command_failed`, deterministic and
/// usable (a real stderr line, never empty), so a caller reading `.compact_in`/`.full_in` sees a
/// real git-shaped quote rather than a structural reason.
#[derive(Debug, Clone, Copy, Default)]
pub struct RefusingWorktreeRemover;

impl agentlemancer_core::ports::WorktreeRemover for RefusingWorktreeRemover {
    fn remove(
        &self,
        target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        Err(
            agentlemancer_core::ports::WorktreeRemoveError::command_failed(
                vec![
                    "git".to_owned(),
                    "-C".to_owned(),
                    target.root().display().to_string(),
                    "worktree".to_owned(),
                    "remove".to_owned(),
                    target.toplevel().display().to_string(),
                ],
                b"fatal: '..' contains modified or untracked files, use --force to delete it",
            ),
        )
    }

    fn read_loss(
        &self,
        _target: &agentlemancer_core::domain::WorktreeTarget,
    ) -> agentlemancer_core::worktree_remove::LossReading {
        agentlemancer_core::worktree_remove::LossReading::Unread {
            found: "this double reads nothing".to_owned(),
        }
    }

    fn force_remove(
        &self,
        _force: &agentlemancer_core::worktree_remove::ConfirmedForce,
    ) -> Result<(), agentlemancer_core::ports::WorktreeRemoveError> {
        unimplemented!("no test using this double exercises a forced removal")
    }
}

/// A `git` command for a test's own fixture repository: a cleared environment with `PATH` from
/// the caller, and `HOME`, every XDG root and `PI_CODING_AGENT_DIR` under `home`, with the system
/// and global git config neutralised (slice7-r6 F-2). Nothing the test process
/// inherited — the operator's roots, a `GIT_DIR`, a git config — reaches the fixture.
pub(crate) fn fixture_git(home: &std::path::Path) -> std::process::Command {
    let mut command = std::process::Command::new("git");
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join("xdg-config"))
        .env("XDG_DATA_HOME", home.join("xdg-data"))
        .env("XDG_STATE_HOME", home.join("xdg-state"))
        .env("XDG_CACHE_HOME", home.join("xdg-cache"))
        .env("XDG_RUNTIME_DIR", home.join("xdg-runtime"))
        .env("PI_CODING_AGENT_DIR", home.join("pi-agent"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", home.join("absent-gitconfig"))
        .env("GIT_TERMINAL_PROMPT", "0");
    command
}

/// [`fixture_git`]'s environment as a list, for the production probes' constructors.
pub(crate) fn fixture_env(home: &std::path::Path) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    fixture_git(home)
        .get_envs()
        .filter_map(|(name, value)| Some((name.to_owned(), value?.to_owned())))
        .collect()
}

/// The repository probe and the worktree probe a shell test hands its ports, both reading the
/// fixture's own roots ([`fixture_env`]) — never the runner's `HOME` or XDG directories, which
/// `RepoProbe::on_path` and `production_worktree_probe` would pass to every git child.
pub(crate) fn fixture_probes(
    home: &std::path::Path,
) -> (
    agentlemancer_system::repo_probe::RepoProbe,
    agentlemancer_system::worktree_probe::WorktreeProbe<
        Box<dyn agentlemancer_system::worktree_probe::GitRunner + Send>,
    >,
) {
    let env = fixture_env(home);
    (
        agentlemancer_system::repo_probe::RepoProbe::with_env(env.clone()),
        agentlemancer_system::worktree_probe::WorktreeProbe::new(
            Box::new(agentlemancer_system::worktree_probe::ProcessGitRunner::on_path()),
            agentlemancer_system::worktree_probe::ChildEnv::from_parent(env),
        ),
    )
}
