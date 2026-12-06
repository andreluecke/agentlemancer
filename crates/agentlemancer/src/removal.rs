//! The one sequence a requested removal runs (`ADR-0043`) — `d`'s Yes in the cockpit and
//! `gentle worktree remove` alike: remove the worktree; only when the world shows it gone, Bury the
//! Dead Cards that were in it, then delete the branch when the step says so and the proof's
//! inputs re-read unchanged. **The outcome rule** (`ADR-0042`) at every step: a result that is
//! not a clean success is never read as a claim about the world — the listing, the folder, the
//! branch and `state.json` are read back and exactly that is reported; a read that fails is
//! reported as unknown.
//!
//! A process error is named as what git or the runner said — its kind and git's own words,
//! minted inert at the interpolation (`ADR-0026`) — never as a claim about the folder or the
//! branch (operator ruling O1, O2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::WorktreeTarget;
use agentlemancer_core::domain::{
    Card, CardId, CardState, InertText, TrackingState, session_reference,
};
use agentlemancer_core::git_facts::{
    BaseBranch, BranchName, FolderPresence, GitAnswer, GitFailure, Oid,
};
use agentlemancer_core::lexicon::Words;
use agentlemancer_core::ports::{
    BranchDeleteError, BranchDeleter, OpenFileProbe, Pid, WorktreeRemoveError, WorktreeRemover,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_core::worktree_remove::{
    BranchStep, ConfirmedForce, KeepReason, LockReading, MergeEvidence, ProcessFolder,
    RemovalFacts, RepoReading, WorktreeRemoval, short,
};
use agentlemancer_store::Store;
use agentlemancer_system::worktree_probe::{
    GitRunner, WorktreeProbe, folder_presence, lists_folder, physical_folders,
};

/// The instant stamped on the read-backs' failures: no lane runs here.
const AT: ElapsedMillis = ElapsedMillis::new(0);

/// What the read-backs need, through the guarded probe. Every read runs `git -C <root>`: the
/// repository's root, which a removal never touches, so it answers after the linked worktree is
/// gone (`refs/heads/*` and their reflogs live in the common dir).
pub(crate) trait RemovalReader {
    /// `git worktree list`'s non-bare paths.
    fn listed(&self, root: &Path) -> Result<Vec<PathBuf>, GitFailure>;
    /// `refs/heads/<branch>`'s commit; `Ok(None)` when the branch is gone.
    fn branch_tip(&self, root: &Path, branch: &BranchName) -> Result<Option<Oid>, GitFailure>;
    /// The proof's inputs as git shows them now: the branch's tip and the base, from one refs
    /// pass. `Err` only when the ref rows failed.
    fn proof_inputs(&self, root: &Path, branch: &BranchName) -> Result<ProofInputs, GitFailure>;
    /// The lock `git worktree list` shows for the entry whose path is `toplevel`
    /// ([`lists_folder`]), from a fresh listing of `root`. A failed listing, or no entry for the
    /// toplevel, is [`LockReading::Unread`] — never `Unlocked`.
    fn lock(&self, root: &Path, toplevel: &Path) -> LockReading;
}

/// The proof's inputs, re-read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProofInputs {
    /// The branch's tip; `None` when the branch is gone.
    pub(crate) tip: Option<Oid>,
    /// The base as the refs lane samples it now.
    pub(crate) base: GitAnswer<BaseBranch>,
}

impl<R: GitRunner> RemovalReader for WorktreeProbe<R> {
    fn listed(&self, root: &Path) -> Result<Vec<PathBuf>, GitFailure> {
        self.list_worktrees(root, AT).map(|entries| {
            entries
                .into_iter()
                .filter(|entry| !entry.bare)
                .map(|entry| entry.path)
                .collect()
        })
    }

    fn branch_tip(&self, root: &Path, branch: &BranchName) -> Result<Option<Oid>, GitFailure> {
        let refname = format!("refs/heads/{}", branch.as_str());
        self.ref_rows(root, AT).map(|rows| {
            rows.into_iter()
                .find(|row| row.refname.as_str() == refname)
                .map(|row| row.oid)
        })
    }

    fn lock(&self, root: &Path, toplevel: &Path) -> LockReading {
        match self.list_worktrees(root, AT) {
            Err(failure) => LockReading::Unread {
                found: failure.found,
            },
            Ok(entries) => entries
                .iter()
                .find(|entry| !entry.bare && lists_folder(&entry.path, toplevel))
                .map_or_else(
                    || LockReading::Unread {
                        found: "the worktree listing does not name the worktree".to_owned(),
                    },
                    |entry| {
                        if entry.locked {
                            LockReading::Locked
                        } else {
                            LockReading::Unlocked
                        }
                    },
                ),
        }
    }

    fn proof_inputs(&self, root: &Path, branch: &BranchName) -> Result<ProofInputs, GitFailure> {
        let refs = self.probe_refs(root, AT);
        match refs.branches {
            GitAnswer::Known { value, .. } => Ok(ProofInputs {
                tip: value.get(branch).map(|facts| facts.tip.clone()),
                base: refs.base,
            }),
            GitAnswer::Unknown(failure) => Err(failure),
            GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => Err(GitFailure {
                expected: "the branch's tip".to_owned(),
                found: "the ref rows were not read".to_owned(),
                at: AT,
            }),
        }
    }
}

/// The ports one removal crosses.
pub(crate) struct RemovalPorts<'a> {
    /// The removal write.
    pub(crate) remover: &'a dyn WorktreeRemover,
    /// The branch write.
    pub(crate) deleter: &'a dyn BranchDeleter,
    /// The read-backs.
    pub(crate) reader: &'a dyn RemovalReader,
    /// The tracking store; `None` only for `gentle worktree remove` without a data dir, where
    /// nothing is ever Buried.
    pub(crate) store: Option<&'a Store>,
}

/// What the world shows after a removal that did not return `Ok(())`: the listing and the
/// folder, each read and each kept as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorktreeWorld {
    /// `Ok(true)`: the listing names the worktree; `Ok(false)`: it does not; `Err`: it failed.
    pub(crate) listed: Result<bool, GitFailure>,
    /// `ADR-0032`'s "folder exists".
    pub(crate) folder: GitAnswer<FolderPresence>,
}

impl WorktreeWorld {
    /// Only an unlisted worktree whose folder is gone is gone.
    pub(crate) fn gone(&self) -> bool {
        matches!(self.listed, Ok(false))
            && matches!(
                self.folder,
                GitAnswer::Known {
                    value: FolderPresence::Gone,
                    ..
                }
            )
    }
}

/// Reads the world back after a removal that did not return `Ok(())`.
pub(crate) fn read_back(reader: &dyn RemovalReader, target: &WorktreeTarget) -> WorktreeWorld {
    WorktreeWorld {
        listed: reader.listed(target.root()).map(|listed| {
            listed
                .iter()
                .any(|path| lists_folder(path, target.toplevel()))
        }),
        folder: folder_presence(target.toplevel(), AT),
    }
}

/// Fills `facts.working_folders` and `facts.physical`. The working folder of each pid Rule L1 links to a Session the
/// decision weighs — a Card that is not Dead, or an un-Carded agent — is read **now**, one read per distinct pid per
/// call and never kept (`ADR-0043`'s 2026-11-16 amendment, `ADR-0059`); a Dead Card's and an unweighed id's pids are
/// never read. `physical` is then the physical form of `folder`, every listed path, the repository's root, every
/// Card's folder, every un-Carded Session's folder, every read working folder and every pane's cwd, each keyed by the
/// spelling its observation uses. The one place `d`, ADR-0020's offer, the sweep and `gentle worktree remove` resolve
/// spellings, so all of them compare the same identities.
pub(crate) fn complete_facts(
    facts: &mut RemovalFacts,
    folder: &Path,
    cards: &[Card],
    linked: &BTreeMap<CardId, Vec<Pid>>,
    probe: &dyn OpenFileProbe,
) {
    let mut read: BTreeMap<Pid, Option<PathBuf>> = BTreeMap::new();
    facts.working_folders = BTreeMap::new();
    for (id, pids) in linked {
        let weighed = cards
            .iter()
            .any(|card| &card.id == id && card.state != CardState::Dead)
            || facts.uncarded_agents.iter().any(|agent| &agent.id == id);
        if !weighed {
            continue;
        }
        let folders = pids
            .iter()
            .map(|pid| ProcessFolder {
                pid: *pid,
                folder: read
                    .entry(*pid)
                    .or_insert_with(|| probe.working_folder(*pid).ok())
                    .clone(),
            })
            .collect();
        facts.working_folders.insert(id.clone(), folders);
    }
    let mut spellings: Vec<&Path> = vec![folder];
    if let Ok(listed) = &facts.listed {
        spellings.extend(listed.iter().map(PathBuf::as_path));
    }
    if let RepoReading::Repository { root, .. } = &facts.repo {
        spellings.push(root);
    }
    spellings.extend(cards.iter().map(|card| card.folder.as_path()));
    spellings.extend(
        facts
            .uncarded_agents
            .iter()
            .map(|agent| agent.folder.as_path()),
    );
    spellings.extend(
        facts
            .working_folders
            .values()
            .flatten()
            .filter_map(|process| process.folder.as_deref()),
    );
    spellings.extend(facts.panes.iter().filter_map(|pane| pane.cwd.as_deref()));
    facts.physical = physical_folders(spellings);
}

/// What git or the runner said when a removal returned an error — never a claim about the
/// folder: that is [`WorktreeWorld`]'s alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RemoverSaid {
    /// git could not be run.
    NotRun {
        /// The binary.
        bin: PathBuf,
        /// The OS error's words.
        error: String,
    },
    /// git ran past its bound and was stopped.
    TimedOut {
        /// The bound.
        after_millis: u64,
    },
    /// git was ended by a signal before it finished: not a completed refusal, whatever it had
    /// written by then (which is never kept).
    Signaled {
        /// The signal's number, where the platform reports it.
        signal: Option<i32>,
    },
    /// The remover reported the folder missing before it ran git.
    FolderMissing,
    /// git refused, with its own words (its stderr as it wrote it, trimmed).
    GitWrote {
        /// git's stderr.
        stderr: String,
    },
    /// git refused and wrote nothing readable.
    GitWroteNothing,
}

impl RemoverSaid {
    /// The error, kept as what was said.
    pub(crate) fn of(error: &WorktreeRemoveError) -> Self {
        match error {
            WorktreeRemoveError::Unavailable { bin, source } => Self::NotRun {
                bin: bin.clone(),
                error: source.to_string(),
            },
            WorktreeRemoveError::Timeout { after_millis, .. } => Self::TimedOut {
                after_millis: *after_millis,
            },
            WorktreeRemoveError::Signaled { signal, .. } => Self::Signaled { signal: *signal },
            WorktreeRemoveError::FolderGone { .. } => Self::FolderMissing,
            WorktreeRemoveError::CommandFailed { stderr, .. } => Self::GitWrote {
                stderr: stderr.clone(),
            },
            WorktreeRemoveError::CommandFailedUnusable { .. } => Self::GitWroteNothing,
        }
    }

    /// Its lines: one of agentlemancer's own, or `what git wrote:` and git's lines.
    pub(crate) fn lines(&self) -> Vec<Line> {
        match self {
            Self::NotRun { bin, error } => vec![Line::Ours(format!(
                "git could not be run: {} ({})",
                shown(bin),
                inert(error)
            ))],
            Self::TimedOut { after_millis } => vec![Line::Ours(format!(
                "git worktree remove did not finish within {after_millis} ms and was stopped"
            ))],
            Self::Signaled { signal } => vec![Line::Ours(format!(
                "git worktree remove {}",
                agentlemancer_core::ports::signal_words(*signal)
            ))],
            Self::FolderMissing => vec![Line::Ours(
                "the remover reported the folder missing before it ran git".to_owned(),
            )],
            Self::GitWrote { stderr } => {
                let mut lines = vec![Line::Ours("what git wrote:".to_owned())];
                lines.extend(stderr.lines().map(|line| Line::Git(inert(line))));
                lines
            }
            Self::GitWroteNothing => vec![Line::Ours(
                "git refused and wrote no readable message".to_owned(),
            )],
        }
    }
}

/// One report line: agentlemancer's own, or one of git's (indented under its heading).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Line {
    /// agentlemancer's words.
    Ours(String),
    /// git's words, inert.
    Git(String),
}

impl Line {
    /// As the cockpit's notice detail shows it: git's lines indented two spaces.
    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Ours(text) => text.clone(),
            Self::Git(text) => format!("  {text}"),
        }
    }
}

/// What happened to the worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Worktree {
    /// `git worktree remove` returned `Ok(())`.
    Removed,
    /// It returned an error; the world as read back.
    AfterError {
        /// What git or the runner said.
        said: RemoverSaid,
        /// The world.
        world: WorktreeWorld,
    },
}

impl Worktree {
    /// The worktree is gone: removed, or observed gone after an error.
    pub(crate) fn gone(&self) -> bool {
        match self {
            Self::Removed => true,
            Self::AfterError { world, .. } => world.gone(),
        }
    }
}

/// What a `git branch -D` attempt returned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Attempt {
    /// git exited (not 0), or was ended by a signal (`None`).
    Exit {
        /// The status.
        status: Option<i32>,
        /// git's stderr then stdout, lossy.
        wrote: String,
    },
    /// git never started.
    NotStarted {
        /// The OS error's words.
        error: String,
    },
    /// git ran past the bound and was stopped.
    TimedOut {
        /// The bound.
        after_millis: u64,
    },
    /// git started, then its exit could not be read.
    Lost {
        /// The error's words.
        error: String,
    },
}

/// What happened to the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Branch {
    /// No branch (a detached `HEAD`).
    None,
    /// Kept, and why.
    Kept {
        /// The branch.
        branch: BranchName,
        /// Why.
        why: KeepReason,
    },
    /// Not deleted, and the branch could not be read (the ref rows failed), so whether it is
    /// still there is unknown.
    KeptUnread {
        /// The branch.
        branch: BranchName,
        /// Why.
        found: String,
    },
    /// It was already gone when read.
    AlreadyGone {
        /// The branch.
        branch: BranchName,
    },
    /// `git branch -D` exited 0.
    Deleted {
        /// The branch.
        branch: BranchName,
        /// The tip it was at.
        tip: Oid,
        /// The proof.
        evidence: MergeEvidence,
    },
    /// `git branch -D` did not exit 0; the branch as read back after it.
    AfterWrite {
        /// The branch.
        branch: BranchName,
        /// What git returned.
        attempt: Attempt,
        /// The branch's tip now (`Ok(None)`: gone), or why it could not be read.
        now: Result<Option<Oid>, String>,
    },
    /// The worktree was not observed gone, so the branch step did not run; the branch as read
    /// back.
    NotReached {
        /// The branch.
        branch: BranchName,
        /// The branch's tip now (`Ok(None)`: gone), or why it could not be read.
        now: Result<Option<Oid>, String>,
    },
}

/// Whether `state.json` holds the Bury, as read back after a save error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OnDisk {
    /// Every buried Card is Buried there.
    All,
    /// None of them is.
    NoneOf,
    /// `k` of them are.
    Some {
        /// How many.
        k: usize,
    },
    /// It could not be read back.
    Unknown {
        /// Why.
        found: String,
    },
}

/// What happened to the Dead Cards in the worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bury {
    /// None was in it.
    None,
    /// Saved.
    Saved,
    /// The save reported an error; `state.json` as read back.
    AfterError {
        /// The error's words.
        error: String,
        /// What `state.json` shows.
        on_disk: OnDisk,
    },
    /// No data dir to save into.
    NoStore,
    /// The worktree was not observed gone, so nothing was Buried.
    NotReached,
}

/// One removal's whole outcome.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemovalReport {
    /// The worktree's basename.
    pub(crate) name: String,
    /// Its folder.
    pub(crate) path: PathBuf,
    /// The Cards the Bury was to bury, with their titles.
    pub(crate) buried: Vec<(CardId, String)>,
    /// The worktree step.
    pub(crate) worktree: Worktree,
    /// The Bury step.
    pub(crate) bury: Bury,
    /// The branch step.
    pub(crate) branch: Branch,
}

/// Step 1 (`ADR-0043`): the removal write and, after any `Err`, its read-back — the listing and
/// the folder, each kept as read.
pub(crate) fn remove_step(
    removal: &WorktreeRemoval,
    remover: &dyn WorktreeRemover,
    reader: &dyn RemovalReader,
) -> Worktree {
    let target = removal.target();
    after_attempt(target, remover.remove(target), reader)
}

/// What the removal call returned, as step 1's outcome: `Removed`, or the error as said and the
/// world as read back.
fn after_attempt(
    target: &WorktreeTarget,
    attempt: Result<(), WorktreeRemoveError>,
    reader: &dyn RemovalReader,
) -> Worktree {
    match attempt {
        Ok(()) => Worktree::Removed,
        Err(error) => Worktree::AfterError {
            said: RemoverSaid::of(&error),
            world: read_back(reader, target),
        },
    }
}

/// A worktree that is not gone: what the branch step's branch reads now (`NotReached`), and
/// nothing is deleted.
pub(crate) fn not_reached(removal: &WorktreeRemoval, reader: &dyn RemovalReader) -> Branch {
    let root = removal.target().root();
    let read_tip = |branch: &BranchName| {
        reader
            .branch_tip(root, branch)
            .map_err(|failure| failure.found)
    };
    match removal.branch() {
        BranchStep::NoBranch => Branch::None,
        BranchStep::Keep { branch, .. } => Branch::NotReached {
            branch: branch.clone(),
            now: read_tip(branch),
        },
        BranchStep::Delete(deletion) => Branch::NotReached {
            branch: deletion.branch().clone(),
            now: read_tip(deletion.branch()),
        },
    }
}

/// The Bury of a worktree that is not gone: not reached when one was to be made.
pub(crate) fn bury_not_reached(removal: &WorktreeRemoval) -> Bury {
    if removal.bury().is_some() {
        Bury::NotReached
    } else {
        Bury::None
    }
}

/// One removal's whole report from its three steps.
pub(crate) fn report_of(
    removal: &WorktreeRemoval,
    worktree: Worktree,
    bury: Bury,
    branch: Branch,
) -> RemovalReport {
    let target = removal.target();
    RemovalReport {
        name: target
            .toplevel()
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: target.toplevel().to_path_buf(),
        buried: removal.buried().to_vec(),
        worktree,
        bury,
        branch,
    }
}

/// Carries out one requested removal (`ADR-0043`): remove; only when gone, Bury, then the
/// branch. Every step's outcome is what the world shows.
pub(crate) fn carry_out(removal: &WorktreeRemoval, ports: &RemovalPorts<'_>) -> RemovalReport {
    let worktree = remove_step(removal, ports.remover, ports.reader);
    settle(removal, ports, worktree)
}

/// Carries out the forced removal the operator typed the name for (`ADR-0055`): the same steps
/// as [`carry_out`] with the one `--force` as step 1 — read back after any error, the Bury only
/// when the worktree is observed gone, the branch only when the step says so and its proof's
/// inputs re-read unchanged.
pub(crate) fn carry_out_forced(force: &ConfirmedForce, ports: &RemovalPorts<'_>) -> RemovalReport {
    let removal = force.removal();
    let worktree = after_attempt(
        removal.target(),
        ports.remover.force_remove(force),
        ports.reader,
    );
    settle(removal, ports, worktree)
}

/// Steps 2 and 3 after step 1's outcome.
fn settle(
    removal: &WorktreeRemoval,
    ports: &RemovalPorts<'_>,
    worktree: Worktree,
) -> RemovalReport {
    let (bury, branch) = if worktree.gone() {
        (
            bury_step_with(removal.bury(), removal.buried(), ports.store),
            branch_step(removal, ports),
        )
    } else {
        (
            bury_not_reached(removal),
            not_reached(removal, ports.reader),
        )
    };
    report_of(removal, worktree, bury, branch)
}

/// Step 2: the Bury of `tracking` (`None`: nothing to bury), its `Err` read back from
/// `state.json`. `buried` is what the Bury was to bury, for the read-back's count.
pub(crate) fn bury_step_with(
    tracking: Option<&TrackingState>,
    buried: &[(CardId, String)],
    store: Option<&Store>,
) -> Bury {
    let Some(tracking) = tracking else {
        return Bury::None;
    };
    let Some(store) = store else {
        return Bury::NoStore;
    };
    match store.save(tracking) {
        Ok(()) => Bury::Saved,
        Err(error) => {
            let on_disk = match store.load() {
                Ok(state) => {
                    let n = buried.len();
                    let k = buried.iter().filter(|(id, _)| state.is_buried(id)).count();
                    if k == n {
                        OnDisk::All
                    } else if k == 0 {
                        OnDisk::NoneOf
                    } else {
                        OnDisk::Some { k }
                    }
                }
                Err(failure) => OnDisk::Unknown {
                    found: failure.to_string(),
                },
            };
            Bury::AfterError {
                error: error.to_string(),
                on_disk,
            }
        }
    }
}

/// A branch kept by decision, said kept only of a branch this read found there: the decision to
/// keep it is not an observation of it.
fn kept_step(
    removal: &WorktreeRemoval,
    ports: &RemovalPorts<'_>,
    branch: &BranchName,
    why: &KeepReason,
) -> Branch {
    match ports.reader.branch_tip(removal.target().root(), branch) {
        Ok(Some(_)) => Branch::Kept {
            branch: branch.clone(),
            why: why.clone(),
        },
        Ok(None) => Branch::AlreadyGone {
            branch: branch.clone(),
        },
        Err(failure) => Branch::KeptUnread {
            branch: branch.clone(),
            found: failure.found,
        },
    }
}

/// Step 3: the branch — the proof's inputs re-read, nothing proven anew.
pub(crate) fn branch_step(removal: &WorktreeRemoval, ports: &RemovalPorts<'_>) -> Branch {
    let deletion = match removal.branch() {
        BranchStep::NoBranch => return Branch::None,
        BranchStep::Keep { branch, why } => return kept_step(removal, ports, branch, why),
        BranchStep::Delete(deletion) => deletion,
    };
    let branch = deletion.branch().clone();
    let root = deletion.root();
    let inputs = match ports.reader.proof_inputs(root, &branch) {
        Ok(inputs) => inputs,
        Err(failure) => {
            return Branch::KeptUnread {
                branch,
                found: failure.found,
            };
        }
    };
    let kept = |why: KeepReason| Branch::Kept {
        branch: branch.clone(),
        why,
    };
    let Some(now) = inputs.tip else {
        return Branch::AlreadyGone { branch };
    };
    if &now != deletion.tip() {
        return kept(KeepReason::Moved {
            from: deletion.tip().clone(),
            to: now,
        });
    }
    if let Some(proven) = deletion.base() {
        match &inputs.base {
            GitAnswer::Known { value, .. } if value.name != proven.name => {
                return kept(KeepReason::BaseChanged {
                    from: proven.name.clone(),
                    to: value.name.clone(),
                });
            }
            GitAnswer::Known { value, .. } if value.tip != proven.tip => {
                return kept(KeepReason::BaseMoved {
                    base: proven.name.clone(),
                    from: proven.tip.clone(),
                    to: value.tip.clone(),
                });
            }
            GitAnswer::Known { .. } => {}
            GitAnswer::Unknown(failure) => {
                return kept(KeepReason::BaseUnread {
                    found: failure.found.clone(),
                });
            }
            GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => {
                return kept(KeepReason::BaseUnread {
                    found: "no base branch".to_owned(),
                });
            }
        }
    }
    let attempt = match ports.deleter.delete(deletion) {
        Ok(run) if run.status == Some(0) => {
            return Branch::Deleted {
                branch,
                tip: now,
                evidence: deletion.evidence().clone(),
            };
        }
        Ok(run) => Attempt::Exit {
            status: run.status,
            wrote: format!(
                "{}{}",
                String::from_utf8_lossy(&run.stderr),
                String::from_utf8_lossy(&run.stdout)
            ),
        },
        Err(BranchDeleteError::NotStarted { source, .. }) => Attempt::NotStarted {
            error: source.to_string(),
        },
        Err(BranchDeleteError::Timeout { after_millis, .. }) => Attempt::TimedOut { after_millis },
        Err(BranchDeleteError::Lost { source, .. }) => Attempt::Lost {
            error: source.to_string(),
        },
    };
    Branch::AfterWrite {
        now: ports
            .reader
            .branch_tip(root, &branch)
            .map_err(|failure| failure.found),
        branch,
        attempt,
    }
}

/// A foreign value minted inert at its interpolation.
fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

/// A path, lossy first, then inert.
fn shown(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

impl RemovalReport {
    /// The worktree's line: W1, or the W-line for what was read back.
    fn worktree_line(&self) -> String {
        let path = shown(&self.path);
        let Worktree::AfterError { world, .. } = &self.worktree else {
            return format!("removed the worktree {path}");
        };
        let unknown = |failure: &GitFailure| inert(&failure.found);
        match (&world.listed, &world.folder) {
            (
                Ok(true),
                GitAnswer::Known {
                    value: FolderPresence::Present,
                    ..
                },
            ) => format!("git did not remove the worktree {path}; it is still there"),
            (
                Ok(false),
                GitAnswer::Known {
                    value: FolderPresence::Gone,
                    ..
                },
            ) => format!("the worktree {path} is gone, though git reported an error"),
            (
                Ok(false),
                GitAnswer::Known {
                    value: FolderPresence::Present,
                    ..
                },
            ) => format!("git no longer lists the worktree {path}, but its folder is still there"),
            (
                Ok(true),
                GitAnswer::Known {
                    value: FolderPresence::Gone,
                    ..
                },
            ) => format!("the folder {path} is gone, but git still lists the worktree"),
            (Ok(true), GitAnswer::Unknown(folder)) => format!(
                "git still lists the worktree {path}, but whether its folder is still there is \
                 unknown ({})",
                unknown(folder)
            ),
            (Ok(false), GitAnswer::Unknown(folder)) => format!(
                "git no longer lists the worktree {path}, but whether its folder is still there \
                 is unknown ({})",
                unknown(folder)
            ),
            (Ok(listed), GitAnswer::NotAsked | GitAnswer::NotApplicable(_)) => format!(
                "git {} the worktree {path}, but whether its folder is still there is unknown \
                 (it was not read)",
                if *listed {
                    "still lists"
                } else {
                    "no longer lists"
                }
            ),
            (Err(listing), folder) => {
                let folder = match folder {
                    GitAnswer::Known {
                        value: FolderPresence::Present,
                        ..
                    } => "there".to_owned(),
                    GitAnswer::Known {
                        value: FolderPresence::Gone,
                        ..
                    } => "gone".to_owned(),
                    GitAnswer::Unknown(failure) => format!("unknown ({})", unknown(failure)),
                    GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => {
                        "unknown (it was not read)".to_owned()
                    }
                };
                format!(
                    "whether the worktree {path} was removed is unknown: could not list the \
                     worktrees ({}); its folder is {folder}",
                    unknown(listing)
                )
            }
        }
    }

    /// The Bury's line, when it has one (Y1–Y6, W7c).
    fn bury_line(&self, words: Words) -> Option<String> {
        let n = self.buried.len();
        let line = match (&self.bury, words) {
            (Bury::None, Words::Necromancer | Words::Plain) => return None,
            (Bury::Saved, Words::Necromancer | Words::Plain) => {
                let titles: Vec<String> = self
                    .buried
                    .iter()
                    .map(|(id, title)| inert(&session_reference(title, &id.session)))
                    .collect();
                let titles = titles.join(", ");
                match (n, words) {
                    (1, Words::Necromancer) => {
                        format!("Buried 1 Dead Card in it: {titles} — the Finder still lists it")
                    }
                    (_, Words::Necromancer) => format!(
                        "Buried {n} Dead Cards in it: {titles} — the Finder still lists them"
                    ),
                    (1, Words::Plain) => {
                        format!("hid 1 dead row in it: {titles} — search still lists it")
                    }
                    (_, Words::Plain) => {
                        format!("hid {n} dead rows in it: {titles} — search still lists them")
                    }
                }
            }
            (Bury::AfterError { error, on_disk }, Words::Necromancer | Words::Plain) => {
                let error = inert(error);
                match (on_disk, words) {
                    (OnDisk::NoneOf, Words::Necromancer) => format!(
                        "could not save the Bury of {n} Dead Card(s) ({error}); state.json shows \
                         none of them Buried"
                    ),
                    (OnDisk::NoneOf, Words::Plain) => format!(
                        "could not save hiding {n} dead row(s) ({error}); state.json shows none \
                         of them hidden"
                    ),
                    (OnDisk::All, Words::Necromancer) => format!(
                        "the Bury of {n} Dead Card(s) is in state.json, but saving it reported an \
                         error ({error}), so it may not survive a crash"
                    ),
                    (OnDisk::All, Words::Plain) => format!(
                        "hiding {n} dead row(s) is in state.json, but saving it reported an error \
                         ({error}), so it may not survive a crash"
                    ),
                    (OnDisk::Some { k }, Words::Necromancer) => format!(
                        "saving the Bury of {n} Dead Card(s) reported an error ({error}); \
                         state.json shows {k} of them Buried"
                    ),
                    (OnDisk::Some { k }, Words::Plain) => format!(
                        "saving hiding {n} dead row(s) reported an error ({error}); state.json \
                         shows {k} of them hidden"
                    ),
                    (OnDisk::Unknown { found }, Words::Necromancer) => format!(
                        "saving the Bury of {n} Dead Card(s) reported an error ({error}), and \
                         state.json could not be read back ({}); whether they are Buried is \
                         unknown",
                        inert(found)
                    ),
                    (OnDisk::Unknown { found }, Words::Plain) => format!(
                        "saving hiding {n} dead row(s) reported an error ({error}), and \
                         state.json could not be read back ({}); whether they are hidden is \
                         unknown",
                        inert(found)
                    ),
                }
            }
            (Bury::NoStore, Words::Necromancer) => {
                format!("could not Bury {n} Dead Card(s): there is no data dir")
            }
            (Bury::NoStore, Words::Plain) => {
                format!("could not hide {n} dead row(s): there is no data dir")
            }
            (Bury::NotReached, Words::Necromancer) => "no Card was Buried".to_owned(),
            (Bury::NotReached, Words::Plain) => "no row was hidden".to_owned(),
        };
        Some(line)
    }

    /// The branch's lines (B1–B12, W7b), git's words included.
    #[expect(
        clippy::too_many_lines,
        reason = "one sentence per branch outcome, written out whole"
    )]
    fn branch_lines(&self) -> Vec<Line> {
        let named = |branch: &BranchName| inert(branch.as_str());
        let read = |branch: &str, now: &Result<Option<Oid>, String>| match now {
            Ok(Some(tip)) => format!("branch {branch} is still there at {}", short(tip)),
            Ok(None) => {
                format!(
                    "branch {branch} is no longer there, though agentlemancer did not delete it"
                )
            }
            Err(found) => format!(
                "whether branch {branch} is still there is unknown: it could not be read ({})",
                inert(found)
            ),
        };
        match &self.branch {
            Branch::None => Vec::new(),
            Branch::Kept { branch, why } => {
                let b = named(branch);
                let line = match why {
                    KeepReason::NotAsked | KeepReason::Unchecked => format!("branch {b} is kept"),
                    KeepReason::NotProven => format!("branch {b} is kept (not proven merged)"),
                    KeepReason::Moved { from, to } => format!(
                        "branch {b} is kept: its tip moved from {} to {} after it was proven \
                         merged",
                        short(from),
                        short(to)
                    ),
                    KeepReason::NoLongerProven => {
                        format!("branch {b} is kept: it is no longer proven merged")
                    }
                    KeepReason::NoLongerOnBranch => {
                        format!("branch {b} is kept: the worktree is no longer on it")
                    }
                    KeepReason::BaseMoved { base, from, to } => format!(
                        "branch {b} is kept: the base {} moved from {} to {} after it was proven \
                         merged",
                        named(base),
                        short(from),
                        short(to)
                    ),
                    KeepReason::BaseChanged { from, to } => format!(
                        "branch {b} is kept: the base is now {}, not {}, which it was proven \
                         against",
                        named(to),
                        named(from)
                    ),
                    KeepReason::BaseUnread { found } => format!(
                        "branch {b} is kept: the base it was proven against could not be re-read \
                         ({})",
                        inert(found)
                    ),
                };
                vec![Line::Ours(line)]
            }
            Branch::KeptUnread { branch, found } => vec![Line::Ours(format!(
                "agentlemancer did not delete branch {}: its tip could not be re-read ({}), so \
                 whether it is still there is unknown",
                named(branch),
                inert(found)
            ))],
            Branch::AlreadyGone { branch } => vec![Line::Ours(format!(
                "branch {} was already gone",
                named(branch)
            ))],
            Branch::Deleted {
                branch,
                tip,
                evidence,
            } => vec![Line::Ours(format!(
                "deleted branch {} (it was at {}; merged: {})",
                named(branch),
                short(tip),
                evidence.words()
            ))],
            Branch::AfterWrite {
                branch,
                attempt,
                now,
            } => {
                let b = named(branch);
                let what = match attempt {
                    Attempt::Exit {
                        status: Some(code), ..
                    } => format!("git branch -D {b} exited with status {code}"),
                    Attempt::Exit { status: None, .. } => {
                        format!("git branch -D {b} was ended by a signal")
                    }
                    Attempt::NotStarted { error } => format!(
                        "git could not be started to delete branch {b} ({})",
                        inert(error)
                    ),
                    Attempt::TimedOut { after_millis } => format!(
                        "git branch -D {b} did not finish within {after_millis} ms and was stopped"
                    ),
                    Attempt::Lost { error } => format!(
                        "lost track of git branch -D {b} after starting it ({})",
                        inert(error)
                    ),
                };
                let world = match now {
                    Ok(None) => format!("; branch {b} is gone"),
                    Ok(Some(tip)) => format!("; branch {b} is still there at {}", short(tip)),
                    Err(found) => format!(
                        "; whether branch {b} still exists is unknown ({})",
                        inert(found)
                    ),
                };
                let mut lines = vec![Line::Ours(format!("{what}{world}"))];
                if let Attempt::Exit { wrote, .. } = attempt
                    && !wrote.trim().is_empty()
                {
                    lines.push(Line::Ours("what git wrote:".to_owned()));
                    lines.extend(wrote.lines().map(|line| Line::Git(inert(line))));
                }
                lines
            }
            Branch::NotReached { branch, now } => {
                vec![Line::Ours(read(&named(branch), now))]
            }
        }
    }

    /// Every line, in step order: the worktree (and what git or the runner said), the Bury,
    /// the branch — or, when the worktree was not observed gone, `nothing else was done` and
    /// each planned step as read back.
    pub(crate) fn lines(&self, words: Words) -> Vec<Line> {
        let mut lines = vec![Line::Ours(self.worktree_line())];
        if let Worktree::AfterError { said, .. } = &self.worktree {
            lines.extend(said.lines());
        }
        let planned = !matches!(self.branch, Branch::None) || !matches!(self.bury, Bury::None);
        if !self.worktree.gone() && planned {
            lines.push(Line::Ours("nothing else was done".to_owned()));
            lines.extend(self.branch_lines());
            lines.extend(self.bury_line(words).map(Line::Ours));
            return lines;
        }
        lines.extend(self.bury_line(words).map(Line::Ours));
        lines.extend(self.branch_lines());
        lines
    }

    /// F3's compact form: what `read_back` showed, never more. Only an unlisted worktree whose
    /// folder is gone is gone, so every other pair says what was read.
    fn not_gone_compact(&self, name: &str, words: Words) -> String {
        let unknown = || match words {
            Words::Necromancer => format!("whether {name} was removed is unknown"),
            Words::Plain => format!("whether {name} was deleted is unknown"),
        };
        let Worktree::AfterError { world, .. } = &self.worktree else {
            // `Removed` is gone by definition; kept for exhaustiveness.
            return unknown();
        };
        match (&world.listed, &world.folder) {
            (
                Ok(true),
                GitAnswer::Known {
                    value: FolderPresence::Present,
                    ..
                },
            ) => match words {
                Words::Necromancer => format!("{name} was not removed"),
                Words::Plain => format!("{name} was not deleted"),
            },
            (
                Ok(false),
                GitAnswer::Known {
                    value: FolderPresence::Present,
                    ..
                },
            ) => format!("{name}: folder still there, git no longer lists it"),
            (
                Ok(true),
                GitAnswer::Known {
                    value: FolderPresence::Gone,
                    ..
                },
            ) => format!("{name}: folder gone, git still lists it"),
            (
                Ok(false),
                GitAnswer::Known {
                    value: FolderPresence::Gone,
                    ..
                },
            )
            | (
                Ok(true | false),
                GitAnswer::Unknown(_) | GitAnswer::NotAsked | GitAnswer::NotApplicable(_),
            )
            | (
                Err(_),
                GitAnswer::Known { .. }
                | GitAnswer::Unknown(_)
                | GitAnswer::NotAsked
                | GitAnswer::NotApplicable(_),
            ) => unknown(),
        }
    }

    /// The cockpit's footer pair: full and compact (F1, F3).
    pub(crate) fn summary(&self, words: Words) -> (String, String) {
        let name = inert(&self.name);
        if !self.worktree.gone() {
            return (self.worktree_line(), self.not_gone_compact(&name, words));
        }
        let head = match words {
            Words::Necromancer => format!("{name} removed"),
            Words::Plain => format!("{name} deleted"),
        };
        let (branch_full, branch_compact) = match &self.branch {
            Branch::None | Branch::NotReached { .. } => (String::new(), String::new()),
            Branch::Deleted { branch, .. } => (
                format!(" · branch {} deleted", inert(branch.as_str())),
                " · branch deleted".to_owned(),
            ),
            Branch::Kept { branch, why } => {
                let b = inert(branch.as_str());
                let full = match why {
                    KeepReason::NotAsked | KeepReason::Unchecked | KeepReason::NotProven => {
                        format!(" · branch {b} kept")
                    }
                    KeepReason::Moved { .. } => format!(" · branch {b} kept: its tip moved"),
                    KeepReason::BaseMoved { .. } => format!(" · branch {b} kept: the base moved"),
                    KeepReason::BaseChanged { .. } => {
                        format!(" · branch {b} kept: the base changed")
                    }
                    KeepReason::BaseUnread { .. } => {
                        format!(" · branch {b} kept: the base could not be re-read")
                    }
                    KeepReason::NoLongerProven => {
                        format!(" · branch {b} kept: no longer proven merged")
                    }
                    KeepReason::NoLongerOnBranch => {
                        format!(" · branch {b} kept: the worktree is not on it")
                    }
                };
                (full, " · branch kept".to_owned())
            }
            Branch::KeptUnread { branch, .. } => (
                format!(
                    " · branch {} not deleted, whether it is there is unknown",
                    inert(branch.as_str())
                ),
                " · branch unknown".to_owned(),
            ),
            Branch::AlreadyGone { branch } => (
                format!(" · branch {} already gone", inert(branch.as_str())),
                " · branch gone".to_owned(),
            ),
            Branch::AfterWrite { branch, now, .. } => {
                let b = inert(branch.as_str());
                match now {
                    Ok(None) => (format!(" · branch {b} gone"), " · branch gone".to_owned()),
                    Ok(Some(_)) => (
                        format!(" · branch {b} not deleted"),
                        " · branch not deleted".to_owned(),
                    ),
                    Err(_) => (
                        format!(" · branch {b} unknown"),
                        " · branch unknown".to_owned(),
                    ),
                }
            }
        };
        let n = self.buried.len();
        let bury = match (&self.bury, words) {
            (Bury::None | Bury::NotReached, Words::Necromancer | Words::Plain) => String::new(),
            (Bury::Saved, Words::Necromancer) => format!(" · {n} Buried"),
            (Bury::Saved, Words::Plain) => format!(" · {n} hidden"),
            (Bury::AfterError { .. } | Bury::NoStore, Words::Necromancer) => {
                " · Bury not confirmed".to_owned()
            }
            (Bury::AfterError { .. } | Bury::NoStore, Words::Plain) => {
                " · hiding not confirmed".to_owned()
            }
        };
        (
            format!("{head}{branch_full}{bury}"),
            format!("{head}{branch_compact}"),
        )
    }

    /// The worktree is gone and every asked step did what was asked.
    pub(crate) fn clean(&self) -> bool {
        let branch = match &self.branch {
            Branch::None | Branch::Deleted { .. } | Branch::AlreadyGone { .. } => true,
            Branch::Kept { why, .. } => match why {
                KeepReason::NotAsked | KeepReason::Unchecked | KeepReason::NotProven => true,
                KeepReason::Moved { .. }
                | KeepReason::NoLongerProven
                | KeepReason::NoLongerOnBranch
                | KeepReason::BaseMoved { .. }
                | KeepReason::BaseChanged { .. }
                | KeepReason::BaseUnread { .. } => false,
            },
            Branch::KeptUnread { .. } | Branch::AfterWrite { .. } | Branch::NotReached { .. } => {
                false
            }
        };
        let bury = match &self.bury {
            Bury::None | Bury::Saved => true,
            Bury::AfterError { .. } | Bury::NoStore | Bury::NotReached => false,
        };
        self.worktree.gone() && branch && bury
    }
}

#[cfg(test)]
mod tests;
