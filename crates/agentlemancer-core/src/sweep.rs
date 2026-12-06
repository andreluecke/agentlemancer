//! Sweep (`R`, `ADR-0045`): which worktree rows of a project may go, which start checked, and
//! what each row says — pure. The shell observes each row's facts (`observe_removal`) off the UI
//! thread and asks Rule Rw ([`crate::plan::plan_removal_row`]) here; the UI draws the result.

use std::fmt::Write as _;

use crate::domain::{Chamber, InertText, TreeKind};
use crate::git_facts::{BranchName, GitAnswer, RefName};
use crate::github::PrNumber;
use crate::lexicon::Words;
use crate::plan::{
    Confirmation, ConfirmationReason, Intent, Planned, Refusal, RefusalReason, SweepPick,
};
use crate::worktree_remove::{
    BranchChoice, BranchVerdict, MergeEvidence, NotProvenWhy, PrNote, RemovalFacts, RemovalRefusal,
    RemoveAnswer, branch_verdict,
};

/// What the survey decided for one worktree row (Rule Rw's `Ask` over fresh facts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SweepVerdict {
    /// Rule Rw would open `d`'s dialog: the row gets a box.
    Candidate(SweepCandidate),
    /// Rule Rw refused: no box, and why.
    Refused(RemovalRefusal),
}

/// A row Rule Rw allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepCandidate {
    /// The branch choice its Yes carries: Rule Rw's `Ask` arm's own (`Checked` at the proven tip,
    /// `NotProven`, or `NoBranch` for a detached HEAD).
    pub choice: BranchChoice,
    /// The branch verdict, `None` for a detached HEAD.
    pub verdict: Option<BranchVerdict>,
    /// The panes that stay open (L22): Rule Rw's `open_panes`.
    pub open_panes: (usize, Vec<String>),
    /// How many Dead Raised Cards it would Bury with it (L21).
    pub buried: usize,
}

impl SweepCandidate {
    /// Pre-checked only on proof (L8, L24): its branch verdict is `Proven`.
    #[must_use]
    pub const fn proven(&self) -> bool {
        matches!(self.verdict, Some(BranchVerdict::Proven { .. }))
    }
}

/// The survey's verdict from Rule Rw's answer to `Ask`: a dialog is a [`SweepVerdict::Candidate`],
/// a refusal is [`SweepVerdict::Refused`], and every other shape — unreachable from `Ask` — fails
/// closed as [`RemovalRefusal::NotObserved`], never a box.
#[must_use]
pub fn survey_verdict(planned: Planned, facts: &RemovalFacts) -> SweepVerdict {
    match planned {
        Planned::NeedsConfirm(Confirmation {
            on_confirm:
                Intent::RemoveWorktree {
                    answer: RemoveAnswer::Dialog(choice),
                    ..
                },
            reason:
                ConfirmationReason::RemoveWorktree {
                    open_panes, buried, ..
                },
            ..
        }) => SweepVerdict::Candidate(SweepCandidate {
            choice,
            verdict: branch_verdict(facts),
            open_panes,
            buried,
        }),
        Planned::Refuse(Refusal {
            reason: RefusalReason::RemovalRefused(reason),
            ..
        }) => SweepVerdict::Refused(reason),
        Planned::Do(..) | Planned::NeedsConfirm(_) | Planned::Refuse(_) => {
            SweepVerdict::Refused(RemovalRefusal::NotObserved)
        }
    }
}

/// Why a row has no box before Rule Rw is even asked, from this frame's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SweepHold {
    /// `Chamber::main`.
    MainCheckout,
    /// `TreeKind::Bare` or `TreeKind::Disputed`.
    NoWorkingTree,
}

/// `main` → `MainCheckout`; `tree` Bare/Disputed → `NoWorkingTree`; else `None`.
#[must_use]
pub fn sweep_hold(chamber: &Chamber) -> Option<SweepHold> {
    if chamber.main {
        return Some(SweepHold::MainCheckout);
    }
    match chamber.tree {
        TreeKind::Working => None,
        TreeKind::Bare | TreeKind::Disputed(_) => Some(SweepHold::NoWorkingTree),
    }
}

/// Why a row's uncommitted changes are not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesUnread {
    /// The fact lane has not looked at the row yet: its box waits (`[?]`), the facts are being
    /// read.
    NotYet,
    /// git was asked and could not say: no box, and why.
    Failed,
}

/// Uncommitted changes by the list's `✎` rule: `Some(Ok((changed, untracked, conflicted)))` when
/// one is Known and non-zero; `Some(Err(_))` when none is non-zero and one is Unknown
/// ([`ChangesUnread::Failed`]) or none is Unknown and one is not asked yet
/// ([`ChangesUnread::NotYet`]); `None` when all are Known zero or not applicable.
#[must_use]
pub fn changes(chamber: &Chamber) -> Option<Result<(u32, u32, u32), ChangesUnread>> {
    let facts = &chamber.facts;
    let counts = [&facts.changed, &facts.untracked, &facts.conflicted];
    if counts
        .iter()
        .any(|count| count.value().is_some_and(|count| *count > 0))
    {
        let known = |answer: &GitAnswer<u32>| answer.value().copied().unwrap_or(0);
        return Some(Ok((
            known(&facts.changed),
            known(&facts.untracked),
            known(&facts.conflicted),
        )));
    }
    if counts
        .iter()
        .any(|count| matches!(count, GitAnswer::Unknown(_)))
    {
        return Some(Err(ChangesUnread::Failed));
    }
    counts
        .iter()
        .any(|count| matches!(count, GitAnswer::NotAsked))
        .then_some(Err(ChangesUnread::NotYet))
}

/// What a swept row draws in its box column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepMark {
    /// `[x]`.
    Checked,
    /// `[ ]`.
    Unchecked,
    /// `[?]`: its facts are being read.
    Reading,
    /// Three blanks: no box.
    NoBox,
}

/// A swept row's second line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SweepNote {
    /// Its facts are being read.
    Reading,
    /// A row that appeared after `R` listed the project.
    NotInSweep,
    /// The main checkout.
    MainCheckout,
    /// A bare hub's own entry.
    NoWorkingTree,
    /// Uncommitted changes.
    Changes {
        /// Tracked files changed.
        changed: u32,
        /// Untracked files.
        untracked: u32,
        /// Conflicted paths.
        conflicted: u32,
    },
    /// Whether it has uncommitted changes is not known yet.
    ChangesUnknown,
    /// Rule Rw refused it.
    Refused(RemovalRefusal),
    /// Proven merged: its branch goes with it.
    Proven {
        /// The branch.
        branch: BranchName,
        /// The proof.
        evidence: MergeEvidence,
    },
    /// Its pull request was closed without merging.
    PrClosed {
        /// The branch.
        branch: BranchName,
        /// The pull request.
        number: PrNumber,
    },
    /// Its upstream is gone, as of the last fetch.
    UpstreamGone {
        /// The branch.
        branch: BranchName,
        /// The upstream.
        upstream: RefName,
    },
    /// Not proven merged.
    NotProven {
        /// The branch.
        branch: BranchName,
        /// Why not.
        why: NotProvenWhy,
    },
    /// A detached HEAD: no branch goes.
    Detached,
}

fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

impl SweepNote {
    /// Its words, every foreign part inert at its interpolation.
    #[must_use]
    pub fn words(&self, words: Words) -> String {
        match self {
            Self::Reading => "reading its facts".to_owned(),
            Self::NotInSweep => "not read for this sweep — esc, then R again".to_owned(),
            Self::MainCheckout => match words {
                Words::Necromancer => "the main checkout is never removed".to_owned(),
                Words::Plain => "the main checkout is never deleted".to_owned(),
            },
            Self::NoWorkingTree => "a bare repository's own entry has no working tree".to_owned(),
            Self::Changes {
                changed,
                untracked,
                conflicted,
            } => {
                let mut parts = Vec::new();
                if *changed > 0 {
                    parts.push(format!("{changed} changed"));
                }
                if *untracked > 0 {
                    parts.push(format!("{untracked} untracked"));
                }
                if *conflicted > 0 {
                    parts.push(format!("{conflicted} conflicted"));
                }
                format!("it has uncommitted changes ({})", parts.join(", "))
            }
            Self::ChangesUnknown => {
                "whether it has uncommitted changes is not known yet".to_owned()
            }
            Self::Refused(reason) => reason.compact_in(words),
            Self::Proven { branch, evidence } => format!(
                "merged: {} — branch {} goes with it",
                evidence.words(),
                inert(branch.as_str())
            ),
            Self::PrClosed { branch, number } => format!(
                "PR #{} is closed without merging — branch {} is kept",
                number.get(),
                inert(branch.as_str())
            ),
            Self::UpstreamGone { branch, upstream } => format!(
                "its upstream {} is gone (as of the last fetch) — branch {} is kept",
                inert(
                    upstream
                        .as_str()
                        .strip_prefix("refs/remotes/")
                        .unwrap_or_else(|| upstream.as_str())
                ),
                inert(branch.as_str())
            ),
            Self::NotProven { branch, why } => format!(
                "not proven merged: {} — branch {} is kept",
                why.words(),
                inert(branch.as_str())
            ),
            Self::Detached => "a detached HEAD — no branch goes".to_owned(),
        }
    }
}

/// One swept row's mark and note, first rule that applies: a hold; a row `R` did not list; facts
/// still being read; a Rule Rw refusal (it outranks the changes hold: it is what `d` says first);
/// uncommitted changes; then the candidate's own note. `surveyed`: `None` while its facts are
/// being read; `in_sweep`: whether `R` listed it.
#[must_use]
pub fn sweep_row(
    chamber: &Chamber,
    in_sweep: bool,
    surveyed: Option<&SweepVerdict>,
    checked: bool,
) -> (SweepMark, SweepNote) {
    match sweep_hold(chamber) {
        Some(SweepHold::MainCheckout) => return (SweepMark::NoBox, SweepNote::MainCheckout),
        Some(SweepHold::NoWorkingTree) => return (SweepMark::NoBox, SweepNote::NoWorkingTree),
        None => {}
    }
    if !in_sweep {
        return (SweepMark::NoBox, SweepNote::NotInSweep);
    }
    let Some(verdict) = surveyed else {
        return (SweepMark::Reading, SweepNote::Reading);
    };
    let candidate = match verdict {
        SweepVerdict::Refused(reason) => {
            return (SweepMark::NoBox, SweepNote::Refused(reason.clone()));
        }
        SweepVerdict::Candidate(candidate) => candidate,
    };
    match changes(chamber) {
        Some(Ok((changed, untracked, conflicted))) => {
            return (
                SweepMark::NoBox,
                SweepNote::Changes {
                    changed,
                    untracked,
                    conflicted,
                },
            );
        }
        Some(Err(ChangesUnread::Failed)) => return (SweepMark::NoBox, SweepNote::ChangesUnknown),
        Some(Err(ChangesUnread::NotYet)) => return (SweepMark::Reading, SweepNote::Reading),
        None => {}
    }
    let mark = if checked {
        SweepMark::Checked
    } else {
        SweepMark::Unchecked
    };
    let note = match &candidate.verdict {
        None => SweepNote::Detached,
        Some(BranchVerdict::Proven {
            branch, evidence, ..
        }) => SweepNote::Proven {
            branch: branch.clone(),
            evidence: evidence.clone(),
        },
        Some(BranchVerdict::NotProven {
            branch,
            pr: Some(PrNote::Closed { number }),
            ..
        }) => SweepNote::PrClosed {
            branch: branch.clone(),
            number: *number,
        },
        Some(BranchVerdict::NotProven { branch, why, .. }) => match chamber.upstream.value() {
            Some(Some(upstream)) if upstream.gone => SweepNote::UpstreamGone {
                branch: branch.clone(),
                upstream: upstream.name.clone(),
            },
            Some(Some(_) | None) | None => SweepNote::NotProven {
                branch: branch.clone(),
                why: why.clone(),
            },
        },
    };
    (mark, note)
}

/// The sweep's one question (`ConfirmationReason::Sweep`'s `full_in`): Q1 the count and the
/// project, Q2 the branches that go, Q3 the branches kept, Q4 the open panes that stay, Q5 the Dead
/// Cards Buried; one line each, Q3–Q5 only when they have something to say. `full == false` is Q1
/// alone. Every foreign value inert.
#[must_use]
pub fn question(project: &str, picks: &[SweepPick], words: Words, full: bool) -> String {
    let count = picks.len();
    let mut text = format!(
        "Delete {count} {} of \"{}\"? Yes / No",
        if count == 1 { "worktree" } else { "worktrees" },
        inert(project)
    );
    if !full {
        return text;
    }
    let mut goes = Vec::new();
    let mut kept = Vec::new();
    for pick in picks {
        match &pick.choice {
            BranchChoice::Checked { branch, .. } => goes.push(inert(branch.as_str())),
            BranchChoice::NotProven { branch } | BranchChoice::Unchecked { branch, .. } => {
                kept.push(inert(branch.as_str()));
            }
            BranchChoice::NoBranch => {}
        }
    }
    if goes.is_empty() {
        text.push_str("\nno branch goes");
    } else {
        let _ = write!(text, "\nbranches that go: {}", goes.join(", "));
    }
    if !kept.is_empty() {
        let _ = write!(text, "\nbranches kept: {}", kept.join(", "));
    }
    let panes: usize = picks.iter().map(|pick| pick.open_panes.0).sum();
    let tabs: Vec<&str> = picks
        .iter()
        .flat_map(|pick| pick.open_panes.1.iter().map(String::as_str))
        .collect();
    match panes {
        0 => {}
        1 => {
            let _ = write!(text, "\n1 open pane stays: {}", tabs.join(", "));
        }
        n => {
            let _ = write!(text, "\n{n} open panes stay: {}", tabs.join(", "));
        }
    }
    let buried: usize = picks.iter().map(|pick| pick.buried).sum();
    match (buried, words) {
        (0, Words::Necromancer | Words::Plain) => {}
        (1, Words::Necromancer) => text.push_str("\n1 Dead Card in them is Buried with them"),
        (1, Words::Plain) => text.push_str("\n1 dead row in them is hidden with them"),
        (n, Words::Necromancer) => {
            let _ = write!(text, "\n{n} Dead Cards in them are Buried with them");
        }
        (n, Words::Plain) => {
            let _ = write!(text, "\n{n} dead rows in them are hidden with them");
        }
    }
    text
}

/// The footer's progress while a run removes rows (P1): `(full, compact)`.
#[must_use]
pub fn progress_words(project: &str, done: usize, total: usize) -> (String, String) {
    (
        format!("sweeping {}: {done} of {total}", inert(project)),
        format!("sweeping: {done} of {total}"),
    )
}

/// The footer's outcome (S1): `(full, compact)`, `gone` of `total` worktrees removed, and —
/// only when `unknown` is not zero — how many removals ended without an answer, so that a worktree
/// whose removal is known is never erased by another step's uncertainty and one whose removal is
/// not known is never counted as either.
#[must_use]
pub fn summary_words(
    project: &str,
    gone: usize,
    unknown: usize,
    total: usize,
    words: Words,
) -> (String, String) {
    let verb = match words {
        Words::Necromancer => "removed",
        Words::Plain => "deleted",
    };
    let (full_unknown, compact_unknown) = if unknown == 0 {
        (String::new(), String::new())
    } else {
        (
            format!(", {unknown} not known to be {verb}"),
            format!(", {unknown} not known"),
        )
    };
    (
        format!(
            "swept {}: {gone} of {total} worktrees {verb}{full_unknown} — ! for details",
            inert(project)
        ),
        format!("swept: {gone} of {total} {verb}{compact_unknown} — !"),
    )
}

#[cfg(test)]
mod tests;
