//! The executable Spell's repository ask, off the input path (ADR-0058).
//!
//! `S` freezes only what is in memory. The repository of the selected Card's folder — one `git`
//! crossing per ancestor, each bounded at two seconds — is asked on this thread, one at a time, and
//! answered by [`Wake::SpellRepo`]. An executable's `enter` while the ask is in flight is refused
//! (N7); a Spell file, a digit, Summon and `esc` never wait for it.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;

use agentlemancer_core::domain::CardId;
use agentlemancer_core::plan::RepoRoot;
use agentlemancer_core::ports::CancelRequest;
use agentlemancer_system::repo_probe::RepoProbe;

use crate::poll::Wake;

/// One ask's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RepoAnswer {
    /// The ask's id; an answer applies only to the Spellbook that asked.
    pub(crate) ask: u64,
    /// The Card whose folder was asked about.
    pub(crate) card: CardId,
    /// What the probe found: `Root`, `NotARepository` or `Unknown`, exactly as `plan` reads them.
    pub(crate) repo_root: RepoRoot,
}

/// A repository ask not yet started: what [`RepoAsk::start`] needs, held back while another ask is
/// live (D-22).
pub(crate) struct RepoRequest {
    /// The id the opening Spellbook is waiting for.
    pub(crate) id: u64,
    /// The Card whose folder is asked about.
    pub(crate) card: CardId,
    /// The folder whose repository is asked.
    pub(crate) folder: PathBuf,
    /// The probe the walk reads.
    pub(crate) probe: RepoProbe,
    /// Where the answer goes.
    pub(crate) wake: Sender<Wake>,
}

/// The repository ask in flight: at most one exists, owned by `SpellRuns`, joined when retired and
/// cancelled then joined at shutdown — never detached.
pub(crate) struct RepoAsk {
    /// Its id.
    pub(crate) id: u64,
    /// The Card it is about.
    pub(crate) card: CardId,
    handle: JoinHandle<()>,
    /// Set by the thread just before it sends its answer: a finished thread that never set it ended
    /// without answering.
    sent: Arc<AtomicBool>,
    /// Checked between ancestors: once requested no further `git` is started.
    cancel: CancelRequest,
}

impl RepoAsk {
    /// Starts the ask on its own thread. `None` when no thread could be made — the caller then
    /// records [`RepoRoot::Unknown`] for the ask: one honest "unknown", never a guess.
    pub(crate) fn start(request: RepoRequest) -> Option<Self> {
        let RepoRequest {
            id,
            card,
            folder,
            probe,
            wake,
        } = request;
        let asked = card.clone();
        let sent = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&sent);
        let cancel = CancelRequest::new();
        let thread_cancel = cancel.clone();
        let handle = std::thread::Builder::new()
            .name("agentlemancer-spell-repo".to_owned())
            .spawn(move || {
                let mut git_ms = 0;
                let repo_root =
                    crate::gather::repo_root_for(&probe, &folder, &thread_cancel, &mut git_ms);
                flag.store(true, Ordering::SeqCst);
                let _ = wake.send(Wake::SpellRepo(Box::new(RepoAnswer {
                    ask: id,
                    card: asked,
                    repo_root,
                })));
            })
            .ok()?;
        Some(Self {
            id,
            card,
            handle,
            sent,
            cancel,
        })
    }

    /// Whether the thread ended without ever answering: a lost ask (a panic).
    pub(crate) fn is_lost(&self) -> bool {
        self.handle.is_finished() && !self.sent.load(Ordering::SeqCst)
    }

    /// Asks the walk to stop before its next ancestor.
    pub(crate) fn cancel(&self) {
        self.cancel.request();
    }

    /// Joins the thread (finished, or about to be).
    pub(crate) fn join(self) {
        let _ = self.handle.join();
    }
}

#[cfg(test)]
mod tests {
    use agentlemancer_core::plan::RepoRoot;
    use agentlemancer_core::ports::CancelRequest;
    use agentlemancer_system::repo_probe::RepoProbe;

    /// A `git` that records each call in `log` and fails.
    fn recording_git(dir: &std::path::Path) -> (RepoProbe, std::path::PathBuf) {
        let log = dir.join("calls");
        let script = dir.join("git");
        let body = format!(
            "#!/bin/sh\necho call >> '{log}'\nfor v in HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME XDG_STATE_HOME PI_CODING_AGENT_DIR; do\n  eval \"echo $v=\\${{$v-unset}}\" >> '{log}'\ndone\nexit 1\n",
            log = log.display()
        );
        agentlemancer_testkit::write_executable(&script, &body)
            .unwrap_or_else(|error| panic!("the stand-in git: {error:?}"));
        (RepoProbe::at(script), log)
    }

    #[test]
    fn a_requested_cancel_starts_no_further_git_and_answers_unknown() {
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let (probe, log) = recording_git(dir.path());
        let cancel = CancelRequest::new();
        cancel.request();
        let mut ms = 0;
        let root = crate::gather::repo_root_for(&probe, dir.path(), &cancel, &mut ms);
        assert_eq!(root, RepoRoot::Unknown);
        assert!(!log.exists(), "no git was started after the cancel");
    }

    #[test]
    fn an_uncancelled_walk_asks_git() {
        let Some(fixture) =
            crate::isolated_test::isolated(module_path!(), "an_uncancelled_walk_asks_git")
        else {
            return;
        };
        let dir = tempfile::tempdir().unwrap_or_else(|error| panic!("a temp dir: {error:?}"));
        let (probe, log) = recording_git(dir.path());
        let mut ms = 0;
        let root = crate::gather::repo_root_for(&probe, dir.path(), &CancelRequest::new(), &mut ms);
        assert_eq!(
            root,
            RepoRoot::Unknown,
            "a failing git is unknown, never absent"
        );
        assert!(log.exists(), "git was asked");
        let seen = std::fs::read_to_string(&log)
            .unwrap_or_else(|error| panic!("the stand-in git's log: {error:?}"));
        for variable in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "PI_CODING_AGENT_DIR",
        ] {
            let line = seen
                .lines()
                .find_map(|line| line.strip_prefix(&format!("{variable}=")))
                .unwrap_or_else(|| panic!("{variable} not recorded:\n{seen}"));
            assert!(
                line == "unset" || std::path::Path::new(line).starts_with(&fixture),
                "the git child's {variable} is {line}, outside the fixture root {}",
                fixture.display()
            );
        }
    }
}
