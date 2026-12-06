//! Sweep (`R`, `ADR-0045`): the survey and the removals off the UI thread (`ADR-0024`). One job
//! at a time, each on a thread of its own that sends one or more [`Wake::Swept`]; every decision
//! (Rule Rw, the Bury) stays on the UI thread, so the tracking is only ever written there.
//!
//! This module holds the threads and the sweep's own state; `run::sweep_shell` drives them from
//! the shell, because every step after a wake is a decision about the shell's facts.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use agentlemancer_core::domain::CryptId;
use agentlemancer_core::plan::SweepPick;
use agentlemancer_core::worktree_remove::{RemovalFacts, WorktreeRemoval};

use crate::poll::Wake;
use crate::removal::{Branch, RemovalReport, Worktree};

/// A sweep's identity: wakes from an older survey or run are dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SweepId(u64);

/// The stage a job belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// The survey's reads, every worktree of the project.
    Survey,
    /// One row's fresh facts at its turn.
    Observe,
    /// One row's `git worktree remove`.
    Remove,
    /// One row's `git branch -D`.
    Branch,
}

/// What the threads report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SweepWake {
    /// One surveyed row's fresh git facts.
    Surveyed {
        /// The survey.
        id: SweepId,
        /// The worktree.
        folder: PathBuf,
        /// What git said.
        facts: Box<RemovalFacts>,
    },
    /// One row's fresh git facts at its turn.
    Observed {
        /// The run.
        id: SweepId,
        /// What git said.
        facts: Box<RemovalFacts>,
    },
    /// The row's `git worktree remove` and, when it is not gone, what the branch read back.
    Removed {
        /// The run.
        id: SweepId,
        /// What the world shows.
        worktree: Worktree,
        /// The branch's read-back, when the worktree is not gone.
        not_gone: Option<Branch>,
    },
    /// The row's branch step.
    Branched {
        /// The run.
        id: SweepId,
        /// What the world shows.
        branch: Branch,
    },
    /// A job's thread ended without sending its answer: sent by the closure's [`JobEnd`] guard on
    /// drop.
    Lost {
        /// The survey or the run.
        id: SweepId,
        /// The job that ended.
        stage: Stage,
    },
}

/// The git work a sweep does, injectable: production [`GitSweepRunner`]; the shell's own tests a
/// scripted one (the shell's tests never run git).
pub(crate) trait SweepRunner: Send + Sync {
    /// `observe_removal` for `folder` (`at` = 0): the removal's facts a thread can read.
    fn observe(&self, folder: &Path) -> RemovalFacts;
    /// `removal::remove_step`, then, when the worktree is not gone, `removal::not_reached`'s
    /// branch.
    fn remove(&self, removal: &WorktreeRemoval) -> (Worktree, Option<Branch>);
    /// `removal::branch_step`.
    fn branch(&self, removal: &WorktreeRemoval) -> Branch;
}

/// Production: the guarded probes and the two write adapters, each constructed on the thread.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GitSweepRunner;

impl SweepRunner for GitSweepRunner {
    fn observe(&self, folder: &Path) -> RemovalFacts {
        agentlemancer_system::worktree_probe::observe_removal(
            &crate::gather::production_worktree_probe(),
            &agentlemancer_system::repo_probe::RepoProbe::on_path(),
            folder,
            agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        )
    }

    fn remove(&self, removal: &WorktreeRemoval) -> (Worktree, Option<Branch>) {
        let probe = crate::gather::production_worktree_probe();
        let worktree = crate::removal::remove_step(
            removal,
            &agentlemancer_system::worktree_remove::GitWorktreeRemover::on_path(),
            &probe,
        );
        let not_gone = (!worktree.gone()).then(|| crate::removal::not_reached(removal, &probe));
        (worktree, not_gone)
    }

    fn branch(&self, removal: &WorktreeRemoval) -> Branch {
        let probe = crate::gather::production_worktree_probe();
        crate::removal::branch_step(
            removal,
            &crate::removal::RemovalPorts {
                remover: &agentlemancer_system::worktree_remove::GitWorktreeRemover::on_path(),
                deleter: &agentlemancer_system::branch_delete::GitBranchDeleter::on_path(),
                reader: &probe,
                store: None,
            },
        )
    }
}

/// Starts one job's closure on a thread of its own: production [`ThreadSpawner`]; the shell's own
/// tests a scripted one that fails at a chosen job. `Err` means the closure never ran.
pub(crate) trait Spawner: Send + Sync {
    /// Runs `job` on a new thread.
    ///
    /// # Errors
    ///
    /// The thread could not be created: `job` never ran, so nothing it would have written was
    /// written.
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> io::Result<()>;
}

/// Production: `std::thread::Builder`, named `agentlemancer-sweep`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ThreadSpawner;

impl Spawner for ThreadSpawner {
    fn spawn(&self, job: Box<dyn FnOnce() + Send>) -> io::Result<()> {
        std::thread::Builder::new()
            .name("agentlemancer-sweep".to_owned())
            .spawn(job)
            .map(|_handle| ())
    }
}

/// The guard a running job holds: it sends [`SweepWake::Lost`] on drop unless the job's answer was
/// sent, so a thread that panics cannot leave a sweep waiting for ever (and so holding gate 5″).
pub(crate) struct JobEnd {
    wake: mpsc::Sender<Wake>,
    id: SweepId,
    stage: Stage,
    done: bool,
}

impl JobEnd {
    /// Sends one answer, ignoring a closed channel (the shell has quit).
    pub(crate) fn send(&self, wake: SweepWake) {
        let _ = self.wake.send(Wake::Swept(Box::new(wake)));
    }

    /// The job has sent everything it will: its drop sends nothing.
    pub(crate) const fn finish(&mut self) {
        self.done = true;
    }
}

impl Drop for JobEnd {
    fn drop(&mut self) {
        if !self.done {
            let _ = self.wake.send(Wake::Swept(Box::new(SweepWake::Lost {
                id: self.id,
                stage: self.stage,
            })));
        }
    }
}

/// What one row came to when it was not a [`RemovalReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowOutcome {
    /// Nothing was written for the row: Rule Rw's refusal at its turn, or a job that could not
    /// start; the sentence is already inert.
    Refused {
        /// The worktree's name, inert.
        name: String,
        /// Why, in full.
        sentence: String,
    },
    /// A job ended without an answer: what is known and what is not.
    Unknown {
        /// The worktree's name, inert.
        name: String,
        /// What is known and what is not.
        sentence: String,
        /// The worktree's removal is known to have happened (the branch step is what ended
        /// without an answer); `false` when whether it was removed is itself not known.
        removed: bool,
    },
    /// The removal's own report, every step read back.
    Reported(Box<RemovalReport>),
}

/// The row in flight.
#[derive(Debug, Clone)]
pub(crate) struct Current {
    /// The checked row.
    pub(crate) pick: SweepPick,
    /// The worktree's name, inert.
    pub(crate) name: String,
    /// Rule Rw's removal, once decided.
    pub(crate) removal: Option<WorktreeRemoval>,
    /// The removal's result, once known.
    pub(crate) worktree: Option<Worktree>,
    /// The Bury's result, once made.
    pub(crate) bury: Option<crate::removal::Bury>,
}

/// The run in flight: every row one at a time, in order.
#[derive(Debug)]
pub(crate) struct Run {
    /// The run's identity.
    pub(crate) id: SweepId,
    /// The project's title, raw (inert where interpolated).
    pub(crate) project: String,
    /// How many rows the Yes carried.
    pub(crate) total: usize,
    /// The rows still to go.
    pub(crate) picks: VecDeque<SweepPick>,
    /// The row in flight.
    pub(crate) current: Option<Current>,
    /// The rows done, in run order.
    pub(crate) rows: Vec<RowOutcome>,
}

/// The shell's sweep seat (`Shell::sweep`, beside `Shell::creation`).
pub(crate) struct Seat {
    /// The git work.
    pub(crate) runner: Arc<dyn SweepRunner>,
    /// Starts a job's thread.
    pub(crate) spawner: Arc<dyn Spawner>,
    next: u64,
    /// The survey in flight: its identity and the project.
    pub(crate) survey: Option<(SweepId, CryptId)>,
    /// The run in flight.
    pub(crate) run: Option<Run>,
}

impl Seat {
    /// A seat over `runner` and `spawner`.
    pub(crate) fn with(runner: Arc<dyn SweepRunner>, spawner: Arc<dyn Spawner>) -> Self {
        Self {
            runner,
            spawner,
            next: 0,
            survey: None,
            run: None,
        }
    }

    /// The project being swept while a run is in flight (gate 5″): `Some` from the Yes until the
    /// run's last row is settled.
    pub(crate) fn running_project(&self) -> Option<&str> {
        self.run.as_ref().map(|run| run.project.as_str())
    }

    /// A fresh identity.
    pub(crate) fn fresh(&mut self) -> SweepId {
        self.next += 1;
        SweepId(self.next)
    }

    /// Starts the survey of `folders` of `crypt`: one thread reads each in order and sends a
    /// [`SweepWake::Surveyed`] per row.
    ///
    /// # Errors
    ///
    /// The thread could not be started: nothing was read.
    pub(crate) fn start_survey(
        &mut self,
        crypt: CryptId,
        folders: Vec<PathBuf>,
        wake: mpsc::Sender<Wake>,
    ) -> io::Result<()> {
        let id = self.fresh();
        let runner = Arc::clone(&self.runner);
        self.spawner.spawn(Box::new(move || {
            let mut end = JobEnd {
                wake,
                id,
                stage: Stage::Survey,
                done: false,
            };
            for folder in folders {
                let facts = Box::new(runner.observe(&folder));
                end.send(SweepWake::Surveyed { id, folder, facts });
            }
            end.finish();
        }))?;
        self.survey = Some((id, crypt));
        Ok(())
    }

    /// Starts one job of the run: `job` runs on a thread of its own with the run's runner and a
    /// guard that reports [`SweepWake::Lost`] when it ends without answering.
    ///
    /// # Errors
    ///
    /// The thread could not be started: `job` never ran.
    pub(crate) fn start_job(
        &self,
        stage: Stage,
        wake: mpsc::Sender<Wake>,
        job: impl FnOnce(&dyn SweepRunner, SweepId, &JobEnd) + Send + 'static,
    ) -> io::Result<()> {
        let Some(run) = self.run.as_ref() else {
            return Err(io::Error::other("no sweep is running"));
        };
        let id = run.id;
        let runner = Arc::clone(&self.runner);
        self.spawner.spawn(Box::new(move || {
            let mut end = JobEnd {
                wake,
                id,
                stage,
                done: false,
            };
            job(runner.as_ref(), id, &end);
            end.finish();
        }))
    }
}

impl Default for Seat {
    fn default() -> Self {
        Self::with(Arc::new(GitSweepRunner), Arc::new(ThreadSpawner))
    }
}

impl std::fmt::Debug for Seat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Seat")
            .field("survey", &self.survey)
            .field("run", &self.run)
            .finish_non_exhaustive()
    }
}
