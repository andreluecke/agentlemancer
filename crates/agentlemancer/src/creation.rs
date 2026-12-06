//! The `n` key's creation (`ADR-0044`): one at a time, on a thread of its own, so a 600 s
//! `git worktree add` and the hooks it runs never block the tick or the input loop
//! (`ADR-0024`). The thread runs [`crate::worktree::create_for_cockpit`] and sends one
//! [`Wake::Created`]; nothing on it touches the UI, the store or the data dir.
//!
//! On quit the thread is not joined and git is not stopped: its output goes to capture files git
//! holds itself (`agentlemancer_system`'s outliving runner), so the creation finishes without us.

use std::path::PathBuf;
use std::sync::{Arc, mpsc};

use agentlemancer_core::domain::{CryptId, InertText};
use agentlemancer_core::worktree_path::PathTemplate;

use crate::poll::Wake;

/// One creation's inputs, owned by its thread.
#[derive(Debug, Clone)]
pub(crate) struct CreationJob {
    /// The project the name field was opened for.
    pub(crate) crypt: CryptId,
    /// The project's folder (its main checkout for a repository).
    pub(crate) project: PathBuf,
    /// The typed name, verbatim.
    pub(crate) name: String,
    /// `[worktrees] path`, read once at startup.
    pub(crate) template: PathTemplate,
    /// `[worktrees] hide`, for the new tab's title.
    pub(crate) hide: crate::hide::HideSet,
}

/// What one creation came to (`ADR-0044`): every string already inert where it interpolates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreationReport {
    /// Refused before any write; nothing was written.
    Refused {
        /// The refusal's sentence.
        sentence: String,
    },
    /// git exited 0.
    Created {
        /// The new worktree's folder.
        target: PathBuf,
        /// `ADR-0042`'s S1–S4 line.
        line: String,
        /// The case words alone (`ADR-0044` C1–C4).
        compact: String,
        /// `ψ <short>` by `gentle summon`'s rule, `None` for no worktree; `Err` when the worktree
        /// listing it is read from failed (its words, inert).
        title: Result<Option<InertText>, String>,
    },
    /// git was asked and the result was not a clean exit 0: the read-back's line and git's
    /// words, one inert line each (empty when git wrote nothing).
    Failed {
        /// What the read-back shows.
        line: String,
        /// git's and its hooks' words.
        said: Vec<String>,
    },
}

/// One finished creation, for [`Wake::Created`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// The project the field was opened for.
    pub crypt: CryptId,
    /// The name that was typed.
    pub name: String,
    /// What it came to.
    pub report: CreationReport,
}

/// The creation's whole run — [`crate::worktree::create_for_cockpit`] in production; unit-test
/// shells inject a scripted one (the shell's own tests never run git).
pub(crate) trait CreationRunner: Send + Sync {
    /// Runs `job` to its end.
    fn run(&self, job: &CreationJob) -> CreationReport;
}

/// The production runner: slice 1's creation, the key's way.
#[derive(Debug, Clone, Copy)]
pub(crate) struct GitCreationRunner;

impl CreationRunner for GitCreationRunner {
    fn run(&self, job: &CreationJob) -> CreationReport {
        crate::worktree::create_for_cockpit(job)
    }
}

/// The one creation in flight, if any.
#[derive(Debug, Default)]
pub(crate) struct Creations {
    running: Option<(CryptId, String)>,
}

impl Creations {
    /// Whether a creation is running.
    pub(crate) fn running(&self) -> bool {
        self.running.is_some()
    }

    /// The name of the creation in flight, if any (`ADR-0044`): every cockpit removal refuses
    /// while it is `Some`.
    pub(crate) fn in_flight(&self) -> Option<&str> {
        self.running.as_ref().map(|(_, name)| name.as_str())
    }

    /// Spawns the thread, which runs `runner` on `job` and sends one [`Wake::Created`], ignoring
    /// a closed channel (the shell has quit).
    ///
    /// # Errors
    ///
    /// The thread could not be spawned: nothing ran.
    pub(crate) fn start(
        &mut self,
        job: CreationJob,
        runner: Arc<dyn CreationRunner>,
        wake: mpsc::Sender<Wake>,
    ) -> std::io::Result<()> {
        let key = (job.crypt.clone(), job.name.clone());
        std::thread::Builder::new()
            .name("agentlemancer-create".to_owned())
            .spawn(move || {
                let report = runner.run(&job);
                let finished = Finished {
                    crypt: job.crypt,
                    name: job.name,
                    report,
                };
                let _ = wake.send(Wake::Created(Box::new(finished)));
            })?;
        self.running = Some(key);
        Ok(())
    }

    /// Marks the creation finished (called when its [`Wake::Created`] is settled).
    pub(crate) fn finish(&mut self) {
        self.running = None;
    }
}

/// What the shell holds for the `n` key: the one creation in flight, the runner that does the
/// work (git in production, scripted in the shell's own tests) and the `[worktrees] path`
/// template read once at startup (Fail at Startup, like every config value).
pub(crate) struct Seat {
    /// The creation in flight, if any.
    pub(crate) creations: Creations,
    /// Runs one job to its end.
    pub(crate) runner: Arc<dyn CreationRunner>,
    /// `[worktrees] path`.
    pub(crate) template: PathTemplate,
}

impl Seat {
    /// The production seat for `template`.
    pub(crate) fn new(template: PathTemplate) -> Self {
        Self {
            creations: Creations::default(),
            runner: Arc::new(GitCreationRunner),
            template,
        }
    }
}

impl Default for Seat {
    fn default() -> Self {
        Self::new(PathTemplate::default_template())
    }
}

#[cfg(test)]
mod tests {
    use super::{CreationJob, CreationReport, CreationRunner, Creations};
    use crate::poll::Wake;
    use agentlemancer_core::domain::CryptId;
    use agentlemancer_core::worktree_path::PathTemplate;
    use std::path::PathBuf;
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    struct Scripted;

    impl CreationRunner for Scripted {
        fn run(&self, job: &CreationJob) -> CreationReport {
            CreationReport::Refused {
                sentence: format!("scripted for {}", job.name),
            }
        }
    }

    fn job(name: &str) -> CreationJob {
        CreationJob {
            crypt: CryptId::new(PathBuf::from("/w/repo")),
            project: PathBuf::from("/w/repo"),
            name: name.to_owned(),
            template: PathTemplate::default_template(),
            hide: crate::hide::HideSet::empty(),
        }
    }

    #[test]
    fn one_creation_runs_sends_one_wake_and_is_finished_by_its_settling() {
        let (wake, woken) = mpsc::channel();
        let mut creations = Creations::default();
        assert!(!creations.running());
        assert_eq!(creations.in_flight(), None);
        creations
            .start(job("fix-1"), Arc::new(Scripted), wake)
            .unwrap_or_else(|error| panic!("the thread starts: {error}"));
        assert!(creations.running(), "running from the start until settled");
        assert_eq!(creations.in_flight(), Some("fix-1"), "named while it runs");
        let Ok(Wake::Created(finished)) = woken.recv_timeout(Duration::from_secs(30)) else {
            panic!("a Wake::Created arrives");
        };
        assert_eq!(finished.name, "fix-1");
        assert_eq!(
            finished.report,
            CreationReport::Refused {
                sentence: "scripted for fix-1".to_owned()
            }
        );
        assert!(creations.running(), "the result alone does not end it");
        assert_eq!(creations.in_flight(), Some("fix-1"));
        creations.finish();
        assert!(!creations.running());
        assert_eq!(
            creations.in_flight(),
            None,
            "the gate lifts with the settling"
        );
    }
}
