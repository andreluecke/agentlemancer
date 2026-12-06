//! Removing a linked worktree on the operator's request — `d` and `gentle worktree remove`
//! (`ADR-0043`): the facts a removal is decided from, the **proven merged** verdict that decides
//! whether its local branch may be deleted (L4, L5, L8), who is in it (L21), the panes that stay
//! (L22), and the payloads only Rule Rw (`crate::plan`) mints. Pure: the shell observes, this
//! decides.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::domain::{
    Card, CardId, CardState, DegradedSurface, DetachedHeadFacts, HarnessKind, InertText, Standing,
    StateReason, TrackingState, UncardedAgent, UncardedReading, WorktreeTarget, session_reference,
};
use crate::git_facts::{
    BaseBranch, BranchName, FolderPresence, GitAnswer, GitFailure, Inapplicable, MergeState, Oid,
};
use crate::github::{PrAnswer, PrFacts, PrNumber, PrState};
use crate::landing::longest_prefix;
use crate::lexicon::Words;
use crate::plan::ArchiveSafetyRefusal;
use crate::ports::{HarnessReach, PaneObservation, Pid, SHADOWREALM_WORKSPACE};
mod force;
pub use force::{
    Answered, ConfirmedForce, ForceOffer, LockReading, LossCounts, LossReading, LossSet, NoForce,
    ShownDialog, offer_force,
};

/// What a removal is decided from, observed fresh at the moment it is decided (`ADR-0043`): by
/// the shell at the key and again at the dialog's Yes, and once by `gentle worktree remove`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalFacts {
    /// `ADR-0032`'s "folder exists" fact: `Known(Present)` for a directory, `Known(Gone)` on
    /// not-found, `Unknown` with the error's words for anything else — a permission denial is
    /// never read as gone.
    pub folder: GitAnswer<FolderPresence>,
    /// What git said about the folder's repository, its three outcomes kept apart.
    pub repo: RepoReading,
    /// Every non-bare worktree `git worktree list` names for the repository, or why that failed.
    pub listed: Result<Vec<PathBuf>, GitFailure>,
    /// `ADR-0020` D10's probe; `None`: it could not answer.
    pub detached_head: Option<DetachedHeadFacts>,
    /// The listing entry's branch for the folder; `None` when detached (or unlisted).
    pub branch: Option<BranchName>,
    /// The refs lane's sampled tip of `branch` — the commit `merge` was read for.
    pub tip: Option<Oid>,
    /// The project's base, as the refs lane sampled it.
    pub base: GitAnswer<BaseBranch>,
    /// `ADR-0032`'s merge fact for `tip` against `base`.
    pub merge: GitAnswer<MergeState>,
    /// L5's own-work fact for `tip`, read independently of `merge`; `NotAsked` when `branch` or
    /// `tip` is `None`.
    pub own_work: GitAnswer<OwnWork>,
    /// The branch's pull request: the lane's answer (cockpit) or one `gh` call (CLI).
    pub pr: PrAnswer,
    /// Every pane the mux listed this tick, for the open-pane line.
    pub panes: Vec<PaneObservation>,
    /// Every Session this tick has no Card for and could not call Dead (`ADR-0043`, L21): the
    /// caller's latest reconcile's [`crate::reconcile::Reconciled::uncarded_agents`].
    pub uncarded_agents: Vec<UncardedAgent>,
    /// The working folders of the pids [`crate::reconcile::Reconciled::working_folder_pids`] links to each Session the
    /// decision weighs, read at this decision by the caller (`crate::removal::complete_facts` in the binary). A
    /// Session with no entry has no linked live pid. Evidence only inside gates 6 and 6b; never drawn, never stored.
    pub working_folders: BTreeMap<CardId, Vec<ProcessFolder>>,
    /// The `reach` of every Harness observation in the snapshot the same reconcile ran on, as
    /// `(harness, reach)`: gate 6c reads whether the Catalog that bounds `uncarded_agents` was
    /// read at all. `observe_removal` leaves it empty; the caller fills it. Empty reads as "not
    /// observed" for every Harness.
    pub catalogs: Vec<(HarnessKind, HarnessReach)>,
    /// The physical form of every folder this decision compares, keyed by the spelling the
    /// observation uses. `observe_removal` leaves it empty; the caller fills it
    /// (`crate::removal::complete_facts` in the binary). A spelling with no entry reads as
    /// [`PhysicalFolder::Unresolved`].
    pub physical: BTreeMap<PathBuf, PhysicalFolder>,
    /// The name of the worktree this cockpit is creating while its `git worktree add` and the
    /// user's hooks run (`ADR-0044`): the shell's own fact, filled by the shell's
    /// `removal_facts` from its one creation in flight. `None` from [`Self::unobserved`], from
    /// `observe_removal` and in `gentle worktree remove`, which cannot see another process's
    /// creation.
    pub creating: Option<String>,
    /// The project this cockpit is sweeping while its rows are removed off the UI thread
    /// (`ADR-0045`): the shell's own fact, filled by the shell's `removal_facts` from its one
    /// sweep in flight. `None` from [`Self::unobserved`], from `observe_removal`, in `gentle worktree
    /// remove`, and in the sweep's own rows (it is the sweep deciding).
    pub sweeping: Option<String>,
}

/// Where a folder is on disk, observed at the I/O boundary: never computed in core, which does
/// no I/O. Two spellings of one folder (a symlink and its target) have one `Resolved` form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PhysicalFolder {
    /// The deepest existing ancestor, symlinks resolved, with the components below it appended
    /// as written (a folder that is gone still has a physical form).
    Resolved(PathBuf),
    /// It could not be resolved: where it is, is unknown — never read as "elsewhere".
    Unresolved {
        /// What the resolution met.
        found: String,
    },
}

/// One linked pid's working folder, read at a removal's decision (`ADR-0043`'s 2026-11-16 amendment): `None` when it
/// could not be read or was unusable (`ProcessFactError`, every variant). Never drawn, never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessFolder {
    /// The pid Rule L1 links to the Session.
    pub pid: Pid,
    /// Its working folder, absolute and UTF-8, as the OS spelled it.
    pub folder: Option<PathBuf>,
}

/// A named folder against a removal target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    /// Its spelling, or its physical form, has the target as its longest listed prefix.
    In,
    /// Neither does, and both were resolved.
    Out,
    /// Its spelling does not place it in the target, and its physical form is unknown.
    Unresolved {
        /// Why the physical form is unknown.
        found: String,
    },
}

impl RemovalFacts {
    /// Nothing observed yet about `folder`: every answer unasked, no listing, no pane, no agent.
    /// The observer fills in what it reads.
    #[must_use]
    pub fn unobserved() -> Self {
        Self {
            folder: GitAnswer::NotAsked,
            repo: RepoReading::NotAsked,
            listed: Err(GitFailure {
                expected: "the worktree listing".to_owned(),
                found: "not read".to_owned(),
                at: crate::tick_schedule::ElapsedMillis::new(0),
            }),
            detached_head: None,
            branch: None,
            tip: None,
            base: GitAnswer::NotAsked,
            merge: GitAnswer::NotAsked,
            own_work: GitAnswer::NotAsked,
            pr: PrAnswer::NotAsked,
            panes: Vec::new(),
            uncarded_agents: Vec::new(),
            working_folders: BTreeMap::new(),
            catalogs: Vec::new(),
            physical: BTreeMap::new(),
            creating: None,
            sweeping: None,
        }
    }
}

/// What git said about the folder's repository — never collapsed into an `Option`, so "git
/// could not say" is never read as "not a working tree".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoReading {
    /// git named the repository's root and the folder's toplevel.
    Repository {
        /// The repository's root: the main checkout, or a bare hub.
        root: PathBuf,
        /// The folder's own working tree.
        toplevel: PathBuf,
    },
    /// git answered that the folder is in no working tree.
    NotARepository,
    /// git could not answer (its error's words, made inert where they are rendered).
    Unread {
        /// What git met.
        found: String,
    },
    /// Not asked, because the folder was not observed present.
    NotAsked,
}

/// The proof that a branch is merged, named in the dialog and the output (L19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeEvidence {
    /// `MergeState::Landed`: every change it introduces is on the base (a squash merge).
    Landed {
        /// The base.
        base: BranchName,
    },
    /// `MergeState::Merged`: its tip is in the base and carries its own recorded work.
    InBase {
        /// The base.
        base: BranchName,
    },
    /// `gh`: its pull request was merged with its head at the branch's own tip.
    PullRequest {
        /// The pull request.
        number: PrNumber,
    },
}

impl MergeEvidence {
    /// `landed on {base}` / `in {base}` / `PR #{n}` — the words after `merged: `, the base's
    /// name inert.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Landed { base } => format!("landed on {}", inert(base.as_str())),
            Self::InBase { base } => format!("in {}", inert(base.as_str())),
            Self::PullRequest { number } => format!("PR #{}", number.get()),
        }
    }
}

/// Whether a branch's tip carries commits of its own (L5), from its reflog alone. `Unknown` (in
/// its `GitAnswer`) whenever the reflog cannot say — never read as either value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnWork {
    /// The newest reflog entry after the creation record that records the branch's own work,
    /// and it is the tip or an ancestor of it.
    Recorded {
        /// That entry's commit.
        newest: Oid,
    },
    /// The tip is still the commit the creation record names: nothing of its own.
    Nothing,
}

/// Why a branch is not proven merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotProvenWhy {
    /// Its reflog says it has no commits of its own (L5).
    NoOwnCommits,
    /// Whether it has commits of its own is unknown.
    OwnWorkUnknown {
        /// Why.
        found: String,
    },
    /// Nothing it introduces is on the base.
    Unmerged {
        /// The base.
        base: BranchName,
    },
    /// Only some of what it introduces is on the base.
    PartlyLanded {
        /// Landed pairs.
        landed: u32,
        /// Introduced pairs.
        of: u32,
        /// The base.
        base: BranchName,
    },
    /// It is the project's base branch.
    IsTheBase,
    /// The merge fact could not be read.
    MergeUnknown {
        /// Why.
        found: String,
    },
    /// Its tip could not be read.
    TipUnread,
}

impl NotProvenWhy {
    /// The words of `{why}`, foreign parts inert.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::NoOwnCommits => "it has no commits of its own".to_owned(),
            Self::OwnWorkUnknown { found } => format!(
                "whether it has commits of its own is unknown: {}",
                inert(found)
            ),
            Self::Unmerged { base } => {
                format!("none of its changes are on {}", inert(base.as_str()))
            }
            Self::PartlyLanded { landed, of, base } => format!(
                "only {landed} of its {of} changed files are on {}",
                inert(base.as_str())
            ),
            Self::IsTheBase => "it is the project's base branch".to_owned(),
            Self::MergeUnknown { found } => {
                format!("whether it is merged is unknown: {}", inert(found))
            }
            Self::TipUnread => "its tip could not be read".to_owned(),
        }
    }
}

/// What a pull request adds to a not-proven verdict, when one is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrNote {
    /// It is open.
    Open {
        /// The pull request.
        number: PrNumber,
    },
    /// It was closed without merging.
    Closed {
        /// The pull request.
        number: PrNumber,
    },
    /// It was merged, but not with its head at the branch's tip.
    MergedElsewhere {
        /// The pull request.
        number: PrNumber,
        /// The head GitHub named, if any.
        head: Option<Oid>,
        /// The branch's tip.
        tip: Oid,
    },
}

impl PrNote {
    /// The words of `{pr}`, starting with `; `.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Open { number } => format!("; PR #{} is open", number.get()),
            Self::Closed { number } => {
                format!("; PR #{} is closed without merging", number.get())
            }
            Self::MergedElsewhere { number, head, tip } => format!(
                "; PR #{} was merged {}, not at its tip {}",
                number.get(),
                head.as_ref().map_or_else(
                    || "at an unnamed commit".to_owned(),
                    |head| format!("at {}", short(head))
                ),
                short(tip)
            ),
        }
    }
}

/// The branch line's verdict for one worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchVerdict {
    /// Proven merged.
    Proven {
        /// The branch.
        branch: BranchName,
        /// The tip the proof is about.
        tip: Oid,
        /// The proof.
        evidence: MergeEvidence,
        /// The base a git proof was read against; `None` for a pull request's proof, which is
        /// GitHub's terminal merged state at `tip` and needs no base.
        base: Option<BaseBranch>,
    },
    /// Not proven merged.
    NotProven {
        /// The branch.
        branch: BranchName,
        /// Its tip, when read.
        tip: Option<Oid>,
        /// Why not.
        why: NotProvenWhy,
        /// What its pull request adds, when one is known.
        pr: Option<PrNote>,
    },
}

/// Proven merged (`ADR-0043`, L4, L5, L8): the first rule that applies decides. `None` for a
/// detached `HEAD` (no branch line).
///
/// Own work is decided first and overrides both proof arms (L5): `ADR-0032`'s `Landed`
/// compares blobs and never asks whose commits introduced them, so a branch created at an
/// already-landed commit reads `Landed` with nothing of its own. Given own work, `Landed` with
/// at least one file and `Merged` are git's proof against the sampled base; a pull request merged
/// with its head at the tip is GitHub's. Every `Unknown` is never merged.
#[must_use]
pub fn branch_verdict(facts: &RemovalFacts) -> Option<BranchVerdict> {
    let branch = facts.branch.clone()?;
    let Some(tip) = facts.tip.clone() else {
        return Some(BranchVerdict::NotProven {
            branch,
            tip: None,
            why: NotProvenWhy::TipUnread,
            pr: pr_note(&facts.pr, None),
        });
    };
    let not_proven = |why: NotProvenWhy| {
        Some(BranchVerdict::NotProven {
            branch: branch.clone(),
            tip: Some(tip.clone()),
            why,
            pr: pr_note(&facts.pr, Some(&tip)),
        })
    };
    match &facts.own_work {
        GitAnswer::Known {
            value: OwnWork::Recorded { .. },
            ..
        } => {}
        GitAnswer::Known {
            value: OwnWork::Nothing,
            ..
        } => return not_proven(NotProvenWhy::NoOwnCommits),
        GitAnswer::Unknown(failure) => {
            return not_proven(NotProvenWhy::OwnWorkUnknown {
                found: failure.found.clone(),
            });
        }
        GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => {
            return not_proven(NotProvenWhy::OwnWorkUnknown {
                found: "its reflog was not read".to_owned(),
            });
        }
    }
    let base = facts.base.value();
    let proven = |evidence: MergeEvidence, base: Option<BaseBranch>| {
        Some(BranchVerdict::Proven {
            branch: branch.clone(),
            tip: tip.clone(),
            evidence,
            base,
        })
    };
    match (facts.merge.value(), base) {
        (Some(MergeState::Empty), _) => return not_proven(NotProvenWhy::NoOwnCommits),
        (Some(MergeState::Landed { files }), Some(base)) if *files > 0 => {
            return proven(
                MergeEvidence::Landed {
                    base: base.name.clone(),
                },
                Some(base.clone()),
            );
        }
        (Some(MergeState::Merged), Some(base)) => {
            return proven(
                MergeEvidence::InBase {
                    base: base.name.clone(),
                },
                Some(base.clone()),
            );
        }
        // Not proof by git: nothing landed, a partial landing, an empty `Landed`, no merge
        // answer, or no base to read the answer against.
        (
            None
            | Some(
                MergeState::Landed { .. }
                | MergeState::Merged
                | MergeState::PartlyLanded { .. }
                | MergeState::Unmerged,
            ),
            _,
        ) => {}
    }
    if let PrAnswer::Known {
        value: PrFacts::PullRequest(pr),
        ..
    } = &facts.pr
        && matches!(pr.state, PrState::Merged { .. })
        && pr.head_oid.as_ref() == Some(&tip)
    {
        return proven(MergeEvidence::PullRequest { number: pr.number }, None);
    }
    not_proven(merge_why(&facts.merge, base))
}

/// Why a merge answer is not proof, given the base it was read against.
fn merge_why(merge: &GitAnswer<MergeState>, base: Option<&BaseBranch>) -> NotProvenWhy {
    let no_base = || NotProvenWhy::MergeUnknown {
        found: "no base branch".to_owned(),
    };
    match merge {
        GitAnswer::Known { value, .. } => match (value, base) {
            (MergeState::Unmerged | MergeState::Landed { .. }, Some(base)) => {
                NotProvenWhy::Unmerged {
                    base: base.name.clone(),
                }
            }
            (MergeState::PartlyLanded { landed, of }, Some(base)) => NotProvenWhy::PartlyLanded {
                landed: *landed,
                of: *of,
                base: base.name.clone(),
            },
            (MergeState::Empty, _) => NotProvenWhy::NoOwnCommits,
            (
                MergeState::Merged
                | MergeState::Unmerged
                | MergeState::Landed { .. }
                | MergeState::PartlyLanded { .. },
                _,
            ) => no_base(),
        },
        GitAnswer::NotApplicable(Inapplicable::IsTheBase) => NotProvenWhy::IsTheBase,
        GitAnswer::Unknown(failure) => NotProvenWhy::MergeUnknown {
            found: failure.found.clone(),
        },
        GitAnswer::NotAsked
        | GitAnswer::NotApplicable(
            Inapplicable::PlainFolder
            | Inapplicable::MainCheckout
            | Inapplicable::BareRepository
            | Inapplicable::Unborn,
        ) => NotProvenWhy::MergeUnknown {
            found: "the merge fact was not read".to_owned(),
        },
    }
}

/// What a known pull request adds to a not-proven verdict. A pull request merged at `tip` adds
/// nothing: without own work it proves nothing, and the verdict's own words say why.
fn pr_note(pr: &PrAnswer, tip: Option<&Oid>) -> Option<PrNote> {
    let PrAnswer::Known {
        value: PrFacts::PullRequest(pr),
        ..
    } = pr
    else {
        return None;
    };
    match pr.state {
        PrState::Open => Some(PrNote::Open { number: pr.number }),
        PrState::Closed => Some(PrNote::Closed { number: pr.number }),
        PrState::Merged { .. } => {
            let tip = tip?;
            (pr.head_oid.as_ref() != Some(tip)).then(|| PrNote::MergedElsewhere {
                number: pr.number,
                head: pr.head_oid.clone(),
                tip: tip.clone(),
            })
        }
    }
}

/// `named`'s physical form as the facts hold it: an absent spelling reads as unresolved.
fn physical_of<'a>(
    physical: &'a BTreeMap<PathBuf, PhysicalFolder>,
    named: &Path,
) -> Result<&'a Path, String> {
    match physical.get(named) {
        Some(PhysicalFolder::Resolved(path)) => Ok(path.as_path()),
        Some(PhysicalFolder::Unresolved { found }) => Err(found.clone()),
        None => Err("not resolved".to_owned()),
    }
}

/// One named folder's place against the target `folder`. An empty or relative `named` is
/// `Unresolved` before any prefix is tried: a place that names no absolute folder is a place
/// nobody observed, and an unobserved place is never "elsewhere". Otherwise `In` when `folder` is
/// the component-wise longest prefix of `named` among `listed` (the rule `reconcile`'s places
/// use), **or** when `named`'s resolved form has `folder`'s resolved form as its longest prefix
/// among the resolved forms of `listed`; otherwise `Unresolved` when `named`'s physical form is
/// unknown, else `Out` — only ever a positive observation. Pure.
#[must_use]
pub fn membership(
    named: &Path,
    folder: &Path,
    listed: &[PathBuf],
    physical: &BTreeMap<PathBuf, PhysicalFolder>,
) -> Membership {
    if named.as_os_str().is_empty() {
        return Membership::Unresolved {
            found: "no folder was recorded".to_owned(),
        };
    }
    if named.is_relative() {
        return Membership::Unresolved {
            found: "the recorded folder is relative".to_owned(),
        };
    }
    if longest_prefix(listed, named).is_some_and(|found| found == folder) {
        return Membership::In;
    }
    let named_form = match physical_of(physical, named) {
        Ok(form) => form,
        Err(found) => return Membership::Unresolved { found },
    };
    let Ok(folder_form) = physical_of(physical, folder) else {
        return Membership::Out;
    };
    let resolved: Vec<PathBuf> = listed
        .iter()
        .filter_map(|path| physical_of(physical, path).ok().map(Path::to_path_buf))
        .collect();
    if longest_prefix(&resolved, named_form).is_some_and(|found| found == folder_form) {
        Membership::In
    } else {
        Membership::Out
    }
}

/// Whether a Harness's process working folder was measured to stay its launch folder, so that it may place a Session
/// whose own folder is unknown (`ADR-0043`'s 2026-11-16 amendment; measured on Claude Code only: 15 of 15
/// readings, 0 changes in 1 319 samples over 140.7 s). Unmeasured is not evidence either way: opencode's and omp's
/// folderless Sessions stay `Unresolved`, as before.
#[must_use]
pub const fn working_folder_measured(harness: HarnessKind) -> bool {
    match harness {
        HarnessKind::ClaudeCode => true,
        HarnessKind::Opencode | HarnessKind::Omp => false,
    }
}

/// A Session's place against the target: [`membership`] of its recorded folder, unless that folder is empty or
/// relative — then its linked pids' working folders decide: any `In` → `In`; every one read and `Out` → `Out`;
/// otherwise (no pid, a pid unread, unusable, or physically unresolved) the recorded folder's own `Unresolved`, with
/// today's words. A recorded absolute folder keeps its meaning whatever the working folders say — it is never turned
/// from `In` to `Out`, and (operator ruling O2) never from `Out` to `In` either. Pure.
#[must_use]
pub fn session_membership(
    recorded: &Path,
    working: Option<&[ProcessFolder]>,
    folder: &Path,
    listed: &[PathBuf],
    physical: &BTreeMap<PathBuf, PhysicalFolder>,
) -> Membership {
    let base = membership(recorded, folder, listed, physical);
    if !recorded.as_os_str().is_empty() && recorded.is_absolute() {
        return base;
    }
    let Some(working) = working.filter(|working| !working.is_empty()) else {
        return base;
    };
    let mut unknown = false;
    for process in working {
        let Some(path) = &process.folder else {
            unknown = true;
            continue;
        };
        match membership(path, folder, listed, physical) {
            Membership::In => return Membership::In,
            Membership::Unresolved { .. } => unknown = true,
            Membership::Out => {}
        }
    }
    if unknown { base } else { Membership::Out }
}

/// The listing's paths, or none when it failed (the gates refuse a failed listing first).
fn listed_of(facts: &RemovalFacts) -> &[PathBuf] {
    facts.listed.as_deref().unwrap_or(&[])
}

/// The Cards whose folder's [`session_membership`] is `In` or `Unresolved`, each with it, in `cards`'
/// order.
#[must_use]
pub fn occupants<'a>(
    cards: &'a [Card],
    facts: &RemovalFacts,
    folder: &Path,
) -> Vec<(&'a Card, Membership)> {
    cards
        .iter()
        .filter_map(|card| {
            let found = session_membership(
                &card.folder,
                facts.working_folders.get(&card.id).map(Vec::as_slice),
                folder,
                listed_of(facts),
                &facts.physical,
            );
            (found != Membership::Out).then_some((card, found))
        })
        .collect()
}

/// The same over the Sessions with no Card this tick that are not observed Dead.
#[must_use]
pub fn uncarded_occupants<'a>(
    facts: &'a RemovalFacts,
    folder: &Path,
) -> Vec<(&'a UncardedAgent, Membership)> {
    facts
        .uncarded_agents
        .iter()
        .filter_map(|agent| {
            let found = session_membership(
                &agent.folder,
                facts.working_folders.get(&agent.id).map(Vec::as_slice),
                folder,
                listed_of(facts),
                &facts.physical,
            );
            (found != Membership::Out).then_some((agent, found))
        })
        .collect()
}

/// The open-pane line's tab labels: every pane whose cwd's membership is `In`, one label per
/// distinct (window, tab) in (window, tab, pane) order — `tab {tab_title}` (inert) when the mux
/// gave a non-empty title, else `tab {tab id}`, with ` (parked)` for a Shadowrealm tab. Returns
/// (pane count, labels). A pane whose cwd is unresolved is not counted: the line informs, it
/// gates nothing, and such a pane may be anywhere.
#[must_use]
pub fn open_panes(facts: &RemovalFacts, folder: &Path) -> (usize, Vec<String>) {
    let mut found: Vec<&PaneObservation> = facts
        .panes
        .iter()
        .filter(|pane| {
            pane.cwd.as_deref().is_some_and(|cwd| {
                membership(cwd, folder, listed_of(facts), &facts.physical) == Membership::In
            })
        })
        .collect();
    found.sort_by_key(|pane| (pane.window, pane.tab, pane.pane));
    let mut labels: Vec<String> = Vec::new();
    let mut seen = Vec::new();
    for pane in &found {
        if seen.contains(&(pane.window, pane.tab)) {
            continue;
        }
        seen.push((pane.window, pane.tab));
        let title = pane
            .tab_title
            .as_deref()
            .filter(|title| !title.trim().is_empty());
        let mut label = title.map_or_else(
            || format!("tab {}", pane.tab.as_u64()),
            |title| format!("tab {}", inert(title)),
        );
        if pane.workspace == SHADOWREALM_WORKSPACE {
            label.push_str(" (parked)");
        }
        labels.push(label);
    }
    (found.len(), labels)
}

/// The removal's scope gates, in order, over fresh `facts` and this tick's `cards`: no creation
/// of this cockpit in flight (5′, `ADR-0044`); no sweep of this cockpit running (5″, `ADR-0045`);
/// the listing read (5); the target's physical form (5a); nothing physically beneath the target — another
/// listed worktree or the repository itself — which the recursive delete would take with it
/// (5b); no living Session in it, Card or not, nor one whose place is unknown (6, 6b); and every
/// Harness's Catalog read, because a Session can only be named where one was (6c). One function
/// for every entry point: `d`, `gentle worktree remove` and ADR-0020's offer. `None`: nothing in the
/// folder's recursive deletion scope stops the removal.
#[must_use]
pub fn scope_refusal(
    folder: &Path,
    facts: &RemovalFacts,
    cards: &[Card],
) -> Option<RemovalRefusal> {
    // 5′. `ADR-0044`: a creation this cockpit runs may be setting up any folder the template names.
    if let Some(name) = &facts.creating {
        return Some(RemovalRefusal::CreationRunning { name: name.clone() });
    }
    // 5″. `ADR-0045`: a sweep removes worktrees off the UI thread, one write at a time.
    if let Some(project) = &facts.sweeping {
        return Some(RemovalRefusal::SweepRunning {
            project: project.clone(),
        });
    }
    // 5.
    let listed = match &facts.listed {
        Ok(listed) => listed,
        Err(failure) => {
            return Some(RemovalRefusal::ListingUnread {
                found: failure.found.clone(),
            });
        }
    };
    // 5a.
    let own = match physical_of(&facts.physical, folder) {
        Ok(own) => own,
        Err(found) => {
            return Some(RemovalRefusal::FolderUnresolved {
                folder: folder.to_path_buf(),
                found,
            });
        }
    };
    // 5b. `git worktree remove` deletes the folder with everything in it, ignored files
    // included, so what lies physically beneath it goes with it.
    let beneath = |path: &Path| -> Result<bool, String> {
        if path == folder {
            return Ok(false);
        }
        if path.starts_with(folder) {
            return Ok(true);
        }
        let form = physical_of(&facts.physical, path)?;
        Ok(form != own && form.starts_with(own))
    };
    for nested in listed {
        match beneath(nested) {
            Ok(false) => {}
            Ok(true) => {
                return Some(RemovalRefusal::NestedWorktree {
                    nested: nested.clone(),
                });
            }
            Err(found) => {
                return Some(RemovalRefusal::NestedUnresolved {
                    nested: nested.clone(),
                    found,
                });
            }
        }
    }
    if let RepoReading::Repository { root, .. } = &facts.repo {
        match beneath(root) {
            Ok(false) => {}
            Ok(true) => return Some(RemovalRefusal::RepositoryInside { root: root.clone() }),
            Err(found) => {
                return Some(RemovalRefusal::NestedUnresolved {
                    nested: root.clone(),
                    found,
                });
            }
        }
    }
    // 6. L21: every Session in it, Card or not; a place that is unknown is not "elsewhere".
    for (card, found) in occupants(cards, facts, folder) {
        if card.state == CardState::Dead {
            continue;
        }
        return Some(match found {
            Membership::In | Membership::Out => RemovalRefusal::LivingAgent {
                card: card.id.clone(),
                title: card.title.clone(),
                state: card.state,
            },
            Membership::Unresolved { found } => RemovalRefusal::OccupancyUnresolved {
                title: session_reference(&card.title, &card.id.session),
                harness: card.id.harness,
                found,
            },
        });
    }
    // 6b.
    if let Some((agent, found)) = uncarded_occupants(facts, folder).into_iter().next() {
        return Some(match found {
            Membership::In | Membership::Out => RemovalRefusal::LivingUncarded {
                card: agent.id.clone(),
                title: agent.title.clone(),
                standing: agent.standing,
                reading: agent.reading.clone(),
            },
            Membership::Unresolved { found } => RemovalRefusal::OccupancyUnresolved {
                title: session_reference(&agent.title, &agent.id.session),
                harness: agent.id.harness,
                found,
            },
        });
    }
    catalog_refusal(facts)
}

/// Gate 6c: every Harness's Catalog was read (or is absent), else absence of agents is unknown.
fn catalog_refusal(facts: &RemovalFacts) -> Option<RemovalRefusal> {
    for harness in HarnessKind::ALL {
        let mut seen = false;
        for (kind, reach) in &facts.catalogs {
            if *kind != harness {
                continue;
            }
            seen = true;
            match reach {
                HarnessReach::Unreadable { found, .. } => {
                    return Some(RemovalRefusal::CatalogUnread {
                        harness,
                        found: found.clone(),
                    });
                }
                HarnessReach::Read | HarnessReach::Absent { .. } => {}
            }
        }
        if !seen {
            return Some(RemovalRefusal::CatalogUnread {
                harness,
                found: "not observed".to_owned(),
            });
        }
    }
    None
}

/// An oid's first seven hex digits.
#[must_use]
pub fn short(oid: &Oid) -> String {
    oid.as_str().chars().take(7).collect()
}

/// One foreign value, inert.
fn inert(value: &str) -> String {
    InertText::from_untrusted(value).as_str().to_owned()
}

/// A path, inert (`to_string_lossy` first).
fn inert_path(path: &Path) -> String {
    inert(&path.to_string_lossy())
}

/// One local branch deletion, minted only by Rule Rw from a Proven verdict (L8, L9). Its
/// `base` is the verdict's: the proof's second input, re-read before the write with the tip.
///
/// Minting outside this crate does not compile — fields are `pub(crate)`, like
/// [`WorktreeTarget`]'s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchDeletion {
    pub(crate) root: PathBuf,
    pub(crate) branch: BranchName,
    pub(crate) tip: Oid,
    pub(crate) evidence: MergeEvidence,
    pub(crate) base: Option<BaseBranch>,
}

impl BranchDeletion {
    /// The repository root `git -C` runs in.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The local branch.
    #[must_use]
    pub const fn branch(&self) -> &BranchName {
        &self.branch
    }

    /// The tip the proof is about.
    #[must_use]
    pub const fn tip(&self) -> &Oid {
        &self.tip
    }

    /// The proof.
    #[must_use]
    pub const fn evidence(&self) -> &MergeEvidence {
        &self.evidence
    }

    /// The base a git proof was read against; `None` for a pull request's proof.
    #[must_use]
    pub const fn base(&self) -> Option<&BaseBranch> {
        self.base.as_ref()
    }

    /// Mints a deletion — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(
        root: PathBuf,
        branch: BranchName,
        tip: Oid,
        evidence: MergeEvidence,
        base: Option<BaseBranch>,
    ) -> Self {
        Self {
            root,
            branch,
            tip,
            evidence,
            base,
        }
    }
}

/// What happens to a removal's branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchStep {
    /// A detached `HEAD`: no branch.
    NoBranch,
    /// The branch is kept, and why.
    Keep {
        /// The branch.
        branch: BranchName,
        /// Why.
        why: KeepReason,
    },
    /// The branch is deleted once the worktree is gone and the proof's inputs still hold.
    Delete(BranchDeletion),
}

/// Why a removal keeps its branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeepReason {
    /// The CLI without `--delete-branch`.
    NotAsked,
    /// The dialog's box was unchecked.
    Unchecked,
    /// The dialog showed it not proven merged.
    NotProven,
    /// The tip is no longer the proven one (at Yes, or before `-D`).
    Moved {
        /// The proven tip.
        from: Oid,
        /// The tip now.
        to: Oid,
    },
    /// A fresh verdict is not proven, with the same tip.
    NoLongerProven,
    /// The worktree is on another branch (or detached) now.
    NoLongerOnBranch,
    /// Before `-D`: the git proof's base is at another commit.
    BaseMoved {
        /// The base.
        base: BranchName,
        /// Its proven tip.
        from: Oid,
        /// Its tip now.
        to: Oid,
    },
    /// Before `-D`: the base rule now picks another branch.
    BaseChanged {
        /// The proven base.
        from: BranchName,
        /// The base now.
        to: BranchName,
    },
    /// Before `-D`: the base could not be re-read.
    BaseUnread {
        /// Why.
        found: String,
    },
}

/// A removal the operator asked for (`d`'s Yes, `gentle worktree remove`), minted only by Rule Rw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeRemoval {
    pub(crate) target: WorktreeTarget,
    pub(crate) branch: BranchStep,
    pub(crate) bury: Option<TrackingState>,
    pub(crate) buried: Vec<(CardId, String)>,
    /// The first `d` dialog's answer, whole: `Some` only for a removal planned from a
    /// `RemoveAnswer::Confirmed` (never for `Ask`, `Dialog` or `Direct`).
    pub(crate) answered: Option<Answered>,
}

impl WorktreeRemoval {
    /// The worktree.
    #[must_use]
    pub const fn target(&self) -> &WorktreeTarget {
        &self.target
    }

    /// What happens to its branch.
    #[must_use]
    pub const fn branch(&self) -> &BranchStep {
        &self.branch
    }

    /// The tracking state with every Card of [`Self::buried`] Buried; `None` when none is.
    #[must_use]
    pub const fn bury(&self) -> Option<&TrackingState> {
        self.bury.as_ref()
    }

    /// The Cards the Bury buries, each with the title it had this tick.
    #[must_use]
    pub fn buried(&self) -> &[(CardId, String)] {
        &self.buried
    }

    /// The first dialog's answer as it was given (the branch choice with the tip it was shown
    /// against, and the lines it showed); `None` for a sweep row's, the CLI's or any removal that
    /// did not come from `d`'s own dialog.
    #[must_use]
    pub const fn answered(&self) -> Option<&Answered> {
        self.answered.as_ref()
    }

    /// `tracking` with every Card of [`Self::buried`] Buried; `None` when nothing is buried. A
    /// sweep applies a row's Bury to the tracking of the moment its removal is done, never to the
    /// tracking it was planned against, so a Bury, Raise or fold the operator made meanwhile is
    /// kept (`ADR-0045`).
    #[must_use]
    pub fn bury_into(&self, tracking: &TrackingState) -> Option<TrackingState> {
        (!self.buried.is_empty()).then(|| {
            self.buried.iter().fold(tracking.clone(), |next, (id, _)| {
                crate::plan::bury_in_tracking(&next, id)
            })
        })
    }

    /// Mints a removal — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(
        target: WorktreeTarget,
        branch: BranchStep,
        bury: Option<TrackingState>,
        buried: Vec<(CardId, String)>,
    ) -> Self {
        Self {
            target,
            branch,
            bury,
            buried,
            answered: None,
        }
    }

    /// The same removal as `d`'s own dialog's Yes would have planned it — **test kit only**.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub fn with_answered(mut self, answered: Answered) -> Self {
        self.answered = Some(answered);
        self
    }
}

/// How a removal intent is answered (`ADR-0043`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoveAnswer {
    /// The key: open the dialog.
    Ask,
    /// The dialog's Yes, with the branch box as it was answered.
    Dialog(BranchChoice),
    /// `d`'s dialog's Yes, produced only by `Confirmation::confirmed`: the same choice as
    /// [`Self::Dialog`] decides the branch step on fresh facts, and the lines the dialog showed
    /// travel beside it for the second dialog (`ADR-0055`). Memory-only; sweep and the CLI never
    /// produce it.
    Confirmed {
        /// The branch box as it was answered.
        choice: BranchChoice,
        /// The lines the dialog showed when Yes was pressed.
        shown: Box<ShownDialog>,
    },
    /// The CLI: no dialog.
    Direct {
        /// `--delete-branch`.
        delete_branch: bool,
    },
}

/// The dialog's branch line as it was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchChoice {
    /// No branch line (a detached `HEAD`).
    NoBranch,
    /// `branch {b} is kept (not proven merged)`.
    NotProven {
        /// The branch.
        branch: BranchName,
    },
    /// `[x] also delete branch {b}`, at the proven tip.
    Checked {
        /// The branch.
        branch: BranchName,
        /// The tip the dialog showed proven.
        tip: Oid,
    },
    /// `[ ] also delete branch {b}`.
    Unchecked {
        /// The branch.
        branch: BranchName,
        /// The tip the dialog showed proven.
        tip: Oid,
    },
}

/// The dialog's branch line (L19).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchLine {
    /// Proven merged: a box, pre-checked; `space` toggles it.
    Proven {
        /// The branch.
        branch: BranchName,
        /// The proof.
        evidence: MergeEvidence,
        /// Whether the box is checked.
        checked: bool,
    },
    /// Not proven merged: no box.
    NotProven {
        /// The branch.
        branch: BranchName,
    },
}

/// Why a requested removal was refused before anything was written (`ADR-0043`, R1–R9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemovalRefusal {
    /// No facts were observed.
    NotObserved,
    /// The folder is not there.
    FolderGone {
        /// The folder.
        folder: PathBuf,
    },
    /// The folder could not be read: whether anything is there is unknown.
    FolderUnread {
        /// The folder.
        folder: PathBuf,
        /// Why.
        found: String,
    },
    /// git could not say whether the folder is a linked worktree.
    RepoUnread {
        /// The folder.
        folder: PathBuf,
        /// What git met.
        found: String,
    },
    /// The folder is not a linked worktree's own folder.
    NotAWorktree {
        /// The folder.
        folder: PathBuf,
    },
    /// The folder is its project's main checkout, which is never removed.
    MainCheckout {
        /// The folder.
        folder: PathBuf,
    },
    /// The project's worktrees could not be listed.
    ListingUnread {
        /// Why.
        found: String,
    },
    /// A Card in it is not Dead (L21).
    LivingAgent {
        /// The Card.
        card: CardId,
        /// Its title this tick.
        title: String,
        /// Its state.
        state: CardState,
    },
    /// A Session with no Card is in it and not observed Dead (L21).
    LivingUncarded {
        /// The Session.
        card: CardId,
        /// Its listing's title.
        title: String,
        /// Its tracking standing.
        standing: Option<Standing>,
        /// Why it counts as living.
        reading: UncardedReading,
    },
    /// `ADR-0020` D10's gate.
    Unreferenced(ArchiveSafetyRefusal),
    /// `--delete-branch` on a branch not proven merged.
    BranchNotProven {
        /// The branch.
        branch: BranchName,
        /// Why not.
        why: NotProvenWhy,
        /// What its pull request adds.
        pr: Option<PrNote>,
    },
    /// `--delete-branch` on a detached `HEAD`.
    DetachedNoBranch,
    /// Another listed worktree lies physically beneath the folder: removing it would delete that
    /// worktree too.
    NestedWorktree {
        /// The nested worktree.
        nested: PathBuf,
    },
    /// The repository's own root lies physically beneath the folder.
    RepositoryInside {
        /// The repository's root.
        root: PathBuf,
    },
    /// Whether another worktree (or the repository) is beneath the folder could not be told: its
    /// folder could not be resolved.
    NestedUnresolved {
        /// The worktree whose place is unknown.
        nested: PathBuf,
        /// Why.
        found: String,
    },
    /// Where the target is on disk could not be resolved.
    FolderUnresolved {
        /// The folder.
        folder: PathBuf,
        /// Why.
        found: String,
    },
    /// A Session's folder could not be resolved, so whether it works in the target is unknown.
    OccupancyUnresolved {
        /// The Session's title (or its reference).
        title: String,
        /// Its Harness.
        harness: HarnessKind,
        /// Why.
        found: String,
    },
    /// A Harness's Catalog could not be read, so the absence of agents is unknown.
    CatalogUnread {
        /// The Harness.
        harness: HarnessKind,
        /// Why.
        found: String,
    },
    /// This cockpit is still creating a worktree (`ADR-0044`): its hooks may be setting up a
    /// folder the removal would delete, so no removal is decided until the creation is settled.
    CreationRunning {
        /// The name the creation was given (foreign: typed by the operator).
        name: String,
    },
    /// This cockpit is sweeping a project (`ADR-0045`): its rows are removed off the UI thread
    /// one at a time, so no other removal is decided until the sweep is settled.
    SweepRunning {
        /// The project's title (foreign: a folder's name).
        project: String,
    },
    /// The typed name is not the worktree's exact basename (`ADR-0055`): nothing is written.
    NameMismatch {
        /// The basename the operator must type (foreign: a folder's name).
        name: String,
    },
    /// The worktree is locked, so no forced deletion is made (`ADR-0055`).
    ForceLocked,
    /// What the worktree holds could not be read at the typed confirmation, or its lock could not.
    ForceLossUnread,
    /// The status or submodule bytes differ from the ones the offer was made over.
    ForceLossChanged,
    /// The fresh removal's target is not the one the operator confirmed.
    ForceTargetMoved,
}

/// The plain label of a Card state.
const fn state_word(state: CardState) -> &'static str {
    match state {
        CardState::Dead => "Dead",
        CardState::Busy => "Busy",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Unknown => "Unknown",
        CardState::Done => "Done",
    }
}

/// An `Undecided` reading's reason, as a Card names it beside `Unknown`.
fn reason_words(reason: StateReason) -> String {
    let surface = |surface: DegradedSurface| match surface {
        DegradedSurface::HarnessStore => "store",
        DegradedSurface::Mux => "mux",
        DegradedSurface::ProcessTable => "processes",
    };
    match reason {
        StateReason::ReachDegraded { surface: s } => format!("{} unreadable", surface(s)),
        StateReason::HarnessNotObserved => "harness not observed".to_owned(),
        StateReason::JustSpawned { .. } => "starting".to_owned(),
        StateReason::NeverSignalled => "no signal ever".to_owned(),
        StateReason::NoSignal { .. } => "no signal".to_owned(),
        StateReason::SupersededByUnreadableEvent => "event unreadable".to_owned(),
        StateReason::SourcesDisagree => "sources disagree".to_owned(),
        StateReason::AttentionUncorroborated => "attention unconfirmed".to_owned(),
        StateReason::SignalsAgree
        | StateReason::ReportOutranksCorroboration
        | StateReason::NoLiveProcess => "no reason given".to_owned(),
        StateReason::ScreenCorroborated => "screen".to_owned(),
        StateReason::TitleEndsStaleBusy => "title".to_owned(),
        StateReason::RequestRefused => "refused".to_owned(),
    }
}

impl RemovalRefusal {
    /// The whole sentence, in `words`; every foreign value inert at its interpolation.
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        RemovalIn(self, true, words).to_string()
    }

    /// The short form: the part before ` — ` where one exists, else the same.
    #[must_use]
    pub fn compact_in(&self, words: Words) -> String {
        RemovalIn(self, false, words).to_string()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per removal outcome, each sentence written whole"
    )]
    fn render(&self, f: &mut fmt::Formatter<'_>, full: bool, words: Words) -> fmt::Result {
        const NOTHING: &str = "nothing was removed";
        match self {
            Self::NotObserved => {
                if full {
                    write!(f, "the worktree could not be observed — {NOTHING}")
                } else {
                    write!(f, "the worktree could not be observed")
                }
            }
            Self::FolderGone { folder } => {
                write!(f, "the folder {} is already gone", inert_path(folder))?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::FolderUnread { folder, found } => {
                write!(
                    f,
                    "could not read the folder {} ({})",
                    inert_path(folder),
                    inert(found)
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::NotAWorktree { folder } => {
                write!(
                    f,
                    "{} is not a linked worktree's own folder",
                    inert_path(folder)
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::RepoUnread { folder, found } => {
                write!(
                    f,
                    "could not tell whether {} is a linked worktree: git could not answer ({})",
                    inert_path(folder),
                    inert(found)
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::MainCheckout { folder } => {
                write!(
                    f,
                    "{} is the main checkout of its project, which is never removed",
                    inert_path(folder)
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::ListingUnread { found } => {
                write!(
                    f,
                    "could not list the worktrees of its project ({})",
                    inert(found)
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::LivingAgent { card, title, state } => {
                match words {
                    Words::Necromancer => {
                        write!(f, "an agent is still working in it — Slay it first")?;
                    }
                    Words::Plain => write!(f, "an agent is still working in it — Quit it first")?,
                }
                if full {
                    write!(
                        f,
                        ": {} ({}, {}); {NOTHING}",
                        inert(&session_reference(title, &card.session)),
                        card.harness.wire_name(),
                        state_word(*state)
                    )?;
                }
                Ok(())
            }
            Self::LivingUncarded {
                card,
                title,
                standing,
                reading,
            } => {
                match words {
                    Words::Necromancer => {
                        write!(f, "an agent is still working in it — Slay it first")?;
                    }
                    Words::Plain => write!(f, "an agent is still working in it — Quit it first")?,
                }
                if !full {
                    return Ok(());
                }
                let standing = match (standing, words) {
                    (Some(Standing::Buried | Standing::AdoptedBurial), Words::Necromancer) => {
                        "Buried"
                    }
                    (Some(Standing::Buried | Standing::AdoptedBurial), Words::Plain) => "hidden",
                    (Some(Standing::Raised), Words::Necromancer) => "Raised",
                    (Some(Standing::Raised), Words::Plain) => "shown",
                    (None, Words::Necromancer) => "not Raised",
                    (None, Words::Plain) => "not shown",
                };
                let reading = match reading {
                    UncardedReading::Alive => "still running".to_owned(),
                    UncardedReading::Undecided(reason) => {
                        format!("Unknown: {}", reason_words(*reason))
                    }
                };
                let reach = match words {
                    Words::Necromancer => "Raise it from the Finder to reach it",
                    Words::Plain => "show it from search to reach it",
                };
                write!(
                    f,
                    ": {} ({}, {standing}, {reading}); {reach}; {NOTHING}",
                    inert(&session_reference(title, &card.session)),
                    card.harness.wire_name(),
                )
            }
            Self::Unreferenced(ArchiveSafetyRefusal::UnreferencedCommits { count }) => {
                write!(
                    f,
                    "its HEAD is detached and carries {count} commit(s) no branch, tag, or \
                     remote holds"
                )?;
                if full {
                    write!(f, " — removing it would lose them for good; {NOTHING}")?;
                }
                Ok(())
            }
            Self::Unreferenced(ArchiveSafetyRefusal::ProbeInconclusive) => {
                write!(
                    f,
                    "agentlemancer could not confirm its detached HEAD holds no commits of its own"
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::BranchNotProven { branch, why, pr } => {
                write!(
                    f,
                    "--delete-branch refused: branch {} is not proven merged ({}{})",
                    inert(branch.as_str()),
                    why.words(),
                    pr.as_ref().map(PrNote::words).unwrap_or_default()
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::DetachedNoBranch => {
                write!(
                    f,
                    "--delete-branch refused: the worktree has a detached HEAD, so it has no \
                     branch to delete"
                )?;
                if full {
                    write!(f, " — {NOTHING}")?;
                }
                Ok(())
            }
            Self::NestedWorktree { nested } => {
                if full {
                    write!(
                        f,
                        "the worktree {} is inside it, so removing it would delete that worktree \
                         too — {NOTHING}",
                        inert_path(nested)
                    )
                } else {
                    let name = nested
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    write!(f, "another worktree is inside it: {}", inert(&name))
                }
            }
            Self::RepositoryInside { root } => {
                if full {
                    write!(
                        f,
                        "the repository {} is inside it, so removing it would delete the \
                         repository too — {NOTHING}",
                        inert_path(root)
                    )
                } else {
                    write!(f, "the repository is inside it")
                }
            }
            Self::NestedUnresolved { nested, found } => {
                if full {
                    write!(
                        f,
                        "could not tell whether the worktree {} is inside it: its folder could \
                         not be resolved ({}) — {NOTHING}",
                        inert_path(nested),
                        inert(found)
                    )
                } else {
                    write!(f, "could not tell whether another worktree is inside it")
                }
            }
            Self::FolderUnresolved { folder, found } => {
                if full {
                    write!(
                        f,
                        "could not resolve where the folder {} is on disk ({}) — {NOTHING}",
                        inert_path(folder),
                        inert(found)
                    )
                } else {
                    write!(f, "could not resolve where it is on disk")
                }
            }
            Self::OccupancyUnresolved {
                title,
                harness,
                found,
            } => {
                if full {
                    write!(
                        f,
                        "could not tell whether an agent is working in it: the folder of \"{}\" \
                         ({}) could not be resolved ({}) — {NOTHING}",
                        inert(title),
                        harness.wire_name(),
                        inert(found)
                    )
                } else {
                    write!(f, "could not tell whether an agent is working in it")
                }
            }
            Self::CatalogUnread { harness, found } => {
                if full {
                    write!(
                        f,
                        "could not read the {} sessions ({}), so whether an agent is working in \
                         it is unknown — {NOTHING}",
                        harness.wire_name(),
                        inert(found)
                    )
                } else {
                    write!(f, "could not read the {} sessions", harness.wire_name())
                }
            }
            Self::CreationRunning { name } => {
                write!(
                    f,
                    "agentlemancer is still creating the worktree {} — wait until it finishes",
                    inert(name)
                )?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::SweepRunning { project } => {
                write!(
                    f,
                    "agentlemancer is sweeping {} — wait until it finishes",
                    inert(project)
                )?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::NameMismatch { name } => {
                write!(f, "type \"{}\" to delete it", inert(name))?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::ForceLocked => {
                write!(f, "it is locked")?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::ForceLossUnread => {
                write!(f, "what it holds could not be read")?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::ForceLossChanged => {
                write!(f, "its uncommitted work changed since you confirmed")?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
            Self::ForceTargetMoved => {
                write!(f, "it is no longer the worktree you confirmed")?;
                if full {
                    write!(f, "; {NOTHING}")?;
                }
                Ok(())
            }
        }
    }
}

struct RemovalIn<'a>(&'a RemovalRefusal, bool, Words);

impl fmt::Display for RemovalIn<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.render(f, self.1, self.2)
    }
}

/// The dialog's lines (D1–D5), `\n`-joined, each present only when it has something to say.
pub(crate) fn dialog_text(
    worktree: &str,
    branch: Option<&BranchLine>,
    open_panes: &(usize, Vec<String>),
    buried: usize,
    words: Words,
) -> String {
    let mut text = format!("Delete the worktree \"{}\"? Yes / No", inert(worktree));
    let shown = ShownDialog {
        branch: branch.cloned(),
        open_panes: open_panes.clone(),
        buried,
    };
    for line in shown.lines(words) {
        text.push('\n');
        text.push_str(&line);
    }
    text
}

#[cfg(test)]
mod tests;
