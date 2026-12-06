//! `P` — the prune's threads and its seat (`ADR-0056`). One survey or run at a time, each on a
//! thread of its own that sends one [`Wake::Pruned`]; every decision (Rule Pe, Rule Pr) is a pure
//! function of the core's and the gates are read on the UI thread, so a prune never races the
//! cockpit's own creation or sweep. Memory only: nothing here is persisted, and a prune never
//! touches the tracking, a Card, a folder or a branch.
//!
//! This module holds the threads and the seat; `run::prune_shell` drives them from the shell,
//! because every step after a wake is a decision about the shell's facts.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use agentlemancer_core::domain::CryptId;
use agentlemancer_core::git_facts::{ChamberEntry, FolderPresence, GitAnswer, GitFailure};
use agentlemancer_core::ports::{PruneOutput, WorktreePruneError, WorktreePruner};
use agentlemancer_core::prune::{
    ConfirmedPrune, PrunePreview, PruneRefusal, PruneReport, PruneSurvey, prune_report, recheck,
    survey_verdict,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;

use crate::poll::Wake;
use crate::sweep::{Spawner, ThreadSpawner};

/// A survey's or run's identity: an answer of an older one is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PruneId(u64);

/// What a prune's threads report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PruneWake {
    /// The survey's git facts: the fresh listing and every `prunable` entry's folder.
    Surveyed {
        /// The survey.
        id: PruneId,
        /// The listing, or why it could not be read.
        entries: Result<Vec<ChamberEntry>, GitFailure>,
        /// Every `prunable` entry's folder, as read.
        presence: BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
    },
    /// The run's outcome.
    Done {
        /// The run.
        id: PruneId,
        /// Refused before any write, or what the prune came to.
        outcome: Box<PruneOutcome>,
    },
    /// A thread ended without sending its answer (sent by the guard on drop).
    Lost {
        /// The survey or the run.
        id: PruneId,
    },
}

/// What a run came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PruneOutcome {
    /// Nothing was written: the fresh survey or git's dry run did not agree with the preview.
    Refused {
        /// The project's title (foreign).
        project: String,
        /// Why.
        refusal: PruneRefusal,
    },
    /// `git worktree prune` was attempted (or failed to start) and the listing read back.
    Reported(PruneReport),
}

/// The git work a prune does, injectable: production [`GitPruneRunner`]; the shell's own tests a
/// scripted one (the shell's tests never run git).
pub(crate) trait PruneRunner: Send + Sync {
    /// The repository's fresh worktree listing and, for every non-bare `prunable` entry, whether
    /// its folder is there.
    fn read(
        &self,
        root: &Path,
    ) -> (
        Result<Vec<ChamberEntry>, GitFailure>,
        BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
    );
    /// Just the listing — the read-back after a write.
    fn list(&self, root: &Path) -> Result<Vec<ChamberEntry>, GitFailure>;
    /// How many registrations git itself would prune now, or why that is not known.
    fn would_prune(&self, root: &Path) -> Result<usize, String>;
    /// The one write.
    fn prune(&self, confirmed: &ConfirmedPrune) -> Result<PruneOutput, WorktreePruneError>;
}

/// The instant stamped on the reads' failures: no lane runs here.
const AT: ElapsedMillis = ElapsedMillis::new(0);

/// Production: the guarded probe and the one write adapter, each constructed on the thread.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GitPruneRunner;

impl PruneRunner for GitPruneRunner {
    fn read(
        &self,
        root: &Path,
    ) -> (
        Result<Vec<ChamberEntry>, GitFailure>,
        BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
    ) {
        let entries = self.list(root);
        let presence = entries
            .as_ref()
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| entry.prunable && !entry.bare)
                    .map(|entry| {
                        (
                            entry.path.clone(),
                            agentlemancer_system::worktree_probe::folder_presence(&entry.path, AT),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        (entries, presence)
    }

    fn list(&self, root: &Path) -> Result<Vec<ChamberEntry>, GitFailure> {
        crate::gather::production_worktree_probe().list_worktrees(root, AT)
    }

    fn would_prune(&self, root: &Path) -> Result<usize, String> {
        agentlemancer_system::worktree_prune::GitWorktreePruner::on_path()
            .would_prune(root)
            .map_err(|error| error.to_string())
    }

    fn prune(&self, confirmed: &ConfirmedPrune) -> Result<PruneOutput, WorktreePruneError> {
        agentlemancer_system::worktree_prune::GitWorktreePruner::on_path().prune(confirmed)
    }
}

/// The guard a running thread holds: it sends [`PruneWake::Lost`] on drop unless the thread's
/// answer was sent, so a thread that panics cannot leave the cockpit waiting for ever.
struct End {
    wake: mpsc::Sender<Wake>,
    id: PruneId,
    done: bool,
}

impl End {
    fn send(&mut self, wake: PruneWake) {
        let _ = self.wake.send(Wake::Pruned(Box::new(wake)));
        self.done = true;
    }
}

impl Drop for End {
    fn drop(&mut self) {
        if !self.done {
            let _ = self
                .wake
                .send(Wake::Pruned(Box::new(PruneWake::Lost { id: self.id })));
        }
    }
}

/// The shell's prune seat (`Shell::prune`, beside `Shell::sweep`): at most one survey or run.
pub(crate) struct Seat {
    /// The git work.
    pub(crate) runner: Arc<dyn PruneRunner>,
    /// Starts a thread.
    pub(crate) spawner: Arc<dyn Spawner>,
    next: u64,
    /// The survey in flight: its identity, the project and the repository's root.
    pub(crate) survey: Option<(PruneId, CryptId)>,
    /// The run in flight: its identity and the project.
    pub(crate) run: Option<(PruneId, CryptId)>,
}

impl Seat {
    /// A seat over `runner` and `spawner`.
    pub(crate) fn with(runner: Arc<dyn PruneRunner>, spawner: Arc<dyn Spawner>) -> Self {
        Self {
            runner,
            spawner,
            next: 0,
            survey: None,
            run: None,
        }
    }

    /// Whether a survey or a run is in flight: one at a time.
    pub(crate) fn busy(&self) -> bool {
        self.survey.is_some() || self.run.is_some()
    }

    fn fresh(&mut self) -> PruneId {
        self.next += 1;
        PruneId(self.next)
    }

    /// Starts the survey of `root` for `crypt`: one thread reads the listing and each `prunable`
    /// entry's folder and sends one [`PruneWake::Surveyed`].
    ///
    /// # Errors
    ///
    /// The thread could not be started: nothing was read.
    pub(crate) fn start_survey(
        &mut self,
        crypt: CryptId,
        root: PathBuf,
        wake: mpsc::Sender<Wake>,
    ) -> io::Result<()> {
        let id = self.fresh();
        let runner = Arc::clone(&self.runner);
        self.spawner.spawn(Box::new(move || {
            let mut end = End {
                wake,
                id,
                done: false,
            };
            let (entries, presence) = runner.read(&root);
            end.send(PruneWake::Surveyed {
                id,
                entries,
                presence,
            });
        }))?;
        self.survey = Some((id, crypt));
        Ok(())
    }

    /// Starts the run of `preview` for `crypt`: one thread re-surveys (under `gates`, the
    /// creation and sweep the UI thread read at the Yes), asks git what it would prune, rechecks
    /// — and writes only on a [`ConfirmedPrune`] — then always reads the listing back.
    ///
    /// # Errors
    ///
    /// The thread could not be started: nothing was read or written.
    pub(crate) fn start_run(
        &mut self,
        crypt: CryptId,
        preview: PrunePreview,
        gates: (Option<String>, Option<String>),
        wake: mpsc::Sender<Wake>,
    ) -> io::Result<()> {
        let id = self.fresh();
        let runner = Arc::clone(&self.runner);
        self.spawner.spawn(Box::new(move || {
            let mut end = End {
                wake,
                id,
                done: false,
            };
            let outcome = run_prune(runner.as_ref(), &preview, gates);
            end.send(PruneWake::Done {
                id,
                outcome: Box::new(outcome),
            });
        }))?;
        self.run = Some((id, crypt));
        Ok(())
    }

    /// The survey's identity and project, when `id` is the one in flight.
    pub(crate) fn take_survey(&mut self, id: PruneId) -> Option<CryptId> {
        match self.survey.take() {
            Some((current, crypt)) if current == id => Some(crypt),
            other => {
                self.survey = other;
                None
            }
        }
    }

    /// The run's project, when `id` is the one in flight.
    pub(crate) fn take_run(&mut self, id: PruneId) -> Option<CryptId> {
        match self.run.take() {
            Some((current, crypt)) if current == id => Some(crypt),
            other => {
                self.run = other;
                None
            }
        }
    }
}

/// One run, on its thread: the fresh survey, git's dry run, Rule Pr's recheck and — only when it
/// confirmed — the prune and the read-back.
fn run_prune(
    runner: &dyn PruneRunner,
    preview: &PrunePreview,
    (creating, sweeping): (Option<String>, Option<String>),
) -> PruneOutcome {
    let root = preview.root();
    let (entries, presence) = runner.read(root);
    let fresh = PruneSurvey {
        root: root.to_path_buf(),
        project: preview.project().to_owned(),
        entries,
        presence,
        creating,
        sweeping,
        pruning: false,
    };
    // The dry run is read-only; `recheck` reads the survey's own verdict before it.
    let would = survey_verdict(&fresh).map_or_else(
        |_| Err("not asked: the survey refused first".to_owned()),
        |_| runner.would_prune(root),
    );
    match recheck(preview, &fresh, &would) {
        Err(refusal) => PruneOutcome::Refused {
            project: preview.project().to_owned(),
            refusal,
        },
        Ok(confirmed) => {
            let attempt = runner.prune(&confirmed);
            let after = runner.list(root);
            PruneOutcome::Reported(prune_report(preview.project(), &confirmed, attempt, after))
        }
    }
}

impl Default for Seat {
    fn default() -> Self {
        Self::with(Arc::new(GitPruneRunner), Arc::new(ThreadSpawner))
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use agentlemancer_core::git_facts::{ChamberEntry, FolderPresence, GitAnswer, GitFailure};
    use agentlemancer_core::ports::{PruneOutput, WorktreePruneError};
    use agentlemancer_core::prune::{ConfirmedPrune, PrunePreview, PruneRefusal};

    use super::{PruneOutcome, PruneRunner, run_prune};

    fn entry(path: &str, prunable: bool) -> ChamberEntry {
        ChamberEntry {
            path: PathBuf::from(path),
            head: None,
            branch: None,
            bare: false,
            locked: false,
            prunable,
        }
    }

    /// A runner answering what it is told and counting its writes.
    struct Scripted {
        listing: Mutex<Vec<Result<Vec<ChamberEntry>, GitFailure>>>,
        presence: BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
        would: Result<usize, String>,
        prune_answer: fn() -> Result<PruneOutput, WorktreePruneError>,
        writes: Mutex<usize>,
    }

    impl PruneRunner for Scripted {
        fn read(
            &self,
            root: &Path,
        ) -> (
            Result<Vec<ChamberEntry>, GitFailure>,
            BTreeMap<PathBuf, GitAnswer<FolderPresence>>,
        ) {
            (self.list(root), self.presence.clone())
        }

        fn list(&self, _root: &Path) -> Result<Vec<ChamberEntry>, GitFailure> {
            let mut listing = self
                .listing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if listing.len() > 1 {
                listing.remove(0)
            } else {
                listing.first().cloned().unwrap_or_else(|| Ok(Vec::new()))
            }
        }

        fn would_prune(&self, _root: &Path) -> Result<usize, String> {
            self.would.clone()
        }

        fn prune(&self, _confirmed: &ConfirmedPrune) -> Result<PruneOutput, WorktreePruneError> {
            *self
                .writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
            (self.prune_answer)()
        }
    }

    fn gone() -> GitAnswer<FolderPresence> {
        GitAnswer::known(
            FolderPresence::Gone,
            agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        )
    }

    #[expect(clippy::unnecessary_wraps, reason = "the port's own return shape")]
    fn quiet() -> Result<PruneOutput, WorktreePruneError> {
        Ok(PruneOutput {
            stdout: Vec::new(),
            stderr: b"Removing worktrees/a: gone\n".to_vec(),
        })
    }

    fn rig(would: Result<usize, String>) -> Scripted {
        let before = vec![entry("/w/repo", false), entry("/w/a", true)];
        let after = vec![entry("/w/repo", false)];
        Scripted {
            listing: Mutex::new(vec![Ok(before), Ok(after)]),
            presence: [(PathBuf::from("/w/a"), gone())].into_iter().collect(),
            would,
            prune_answer: quiet,
            writes: Mutex::new(0),
        }
    }

    fn preview() -> PrunePreview {
        PrunePreview::for_test(
            PathBuf::from("/w/repo"),
            "repo".to_owned(),
            vec![PathBuf::from("/w/a")],
        )
    }

    fn writes(rig: &Scripted) -> usize {
        *rig.writes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    #[test]
    fn an_agreeing_run_writes_once_and_reports_from_the_read_back() {
        let rig = rig(Ok(1));
        let outcome = run_prune(&rig, &preview(), (None, None));
        let PruneOutcome::Reported(report) = outcome else {
            panic!("a report: {outcome:?}");
        };
        assert_eq!(report.count(), Some(1));
        assert_eq!(writes(&rig), 1);
    }

    #[test]
    fn a_dry_run_that_disagrees_or_is_unread_or_a_gate_writes_nothing() {
        for (would, gates) in [
            (Ok(2), (None, None)),
            (Err("timed out".to_owned()), (None, None)),
            (Ok(1), (Some("new".to_owned()), None)),
            (Ok(1), (None, Some("repo".to_owned()))),
        ] {
            let rig = rig(would);
            let outcome = run_prune(&rig, &preview(), gates);
            assert!(
                matches!(outcome, PruneOutcome::Refused { .. }),
                "{outcome:?}"
            );
            assert_eq!(writes(&rig), 0, "nothing is written on a refusal");
        }
    }

    #[test]
    fn a_set_that_moved_since_the_preview_is_refused_naming_it() {
        let rig = rig(Ok(1));
        let moved = PrunePreview::for_test(
            PathBuf::from("/w/repo"),
            "repo".to_owned(),
            vec![PathBuf::from("/w/a"), PathBuf::from("/w/b")],
        );
        let outcome = run_prune(&rig, &moved, (None, None));
        assert_eq!(
            outcome,
            PruneOutcome::Refused {
                project: "repo".to_owned(),
                refusal: PruneRefusal::SetChanged {
                    now_stale: Vec::new(),
                    no_longer: vec![PathBuf::from("/w/b")],
                }
            }
        );
        assert_eq!(writes(&rig), 0);
    }

    #[test]
    fn a_failed_prune_is_still_read_back_never_assumed_unchanged() {
        let mut failing = rig(Ok(1));
        failing.prune_answer = || {
            Err(WorktreePruneError::Exited {
                argv: vec!["git".to_owned()],
                status: Some(1),
                stderr: b"error".to_vec(),
                stdout: Vec::new(),
            })
        };
        let outcome = run_prune(&failing, &preview(), (None, None));
        let PruneOutcome::Reported(report) = outcome else {
            panic!("a report: {outcome:?}");
        };
        assert_eq!(
            report.count(),
            Some(1),
            "git exited non-zero, yet the listing no longer holds the registration"
        );
        assert!(!report.clean());
    }
}
