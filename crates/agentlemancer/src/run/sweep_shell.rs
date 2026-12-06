//! `ADR-0045`: the shell around `R`. The survey reads every worktree's facts off the UI
//! thread and Rule Rw decides each box here; the run removes the checked rows one at a time, each
//! decided by Rule Rw **again** at its turn on facts read then, with the Bury made here, on the UI
//! thread, into the tracking of the moment. Inline under `run` because it drives `Shell`'s private
//! fields; the threads and the sweep's own state are [`crate::sweep`].

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{ChamberId, CryptId, InertText};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::plan::{Command, Planned, SweepPick, plan_removal_row};
use agentlemancer_core::sweep::{progress_words, summary_words, survey_verdict};
use agentlemancer_core::worktree_remove::{
    BranchStep, RemovalFacts, RemovalRefusal, RemoveAnswer, WorktreeRemoval,
};
use agentlemancer_ui::{
    ActionOutcome, FooterMessage, Notice, NoticeScope, NoticeSeverity, SweepReport, SweepReportRow,
};

use super::Shell;
use crate::removal::{self, Branch, Bury, OnDisk, RemovalReport, Worktree};
use crate::sweep::{Current, JobEnd, RowOutcome, Run, Stage, SweepId, SweepRunner, SweepWake};

/// `text` as presentation: control and bidi characters encoded.
fn inert(text: &str) -> String {
    InertText::from_untrusted(text).as_str().to_owned()
}

/// The branch a removal's branch step names, when it names one.
fn step_branch(removal: &WorktreeRemoval) -> Option<agentlemancer_core::git_facts::BranchName> {
    match removal.branch() {
        BranchStep::NoBranch => None,
        BranchStep::Keep { branch, .. } => Some(branch.clone()),
        BranchStep::Delete(deletion) => Some(deletion.branch().clone()),
    }
}

impl Shell {
    /// `R` on a repository's header: reads every worktree's facts off the UI thread, one wake per
    /// row. A run or a creation in flight leaves sweep and says so; a thread that cannot start
    /// leaves sweep and says nothing was changed.
    pub(super) fn start_survey(&mut self, crypt: CryptId, folders: Vec<PathBuf>) {
        if self.sweep.run.is_some() {
            self.ui.leave_sweep();
            self.ui.flash_phrase(Phrase::SweepBusy);
            return;
        }
        if self.creating_name().is_some() {
            self.ui.leave_sweep();
            self.ui.flash_phrase(Phrase::SweepWhileCreating);
            return;
        }
        let started = match self.wake.clone() {
            Some(wake) => self.sweep.start_survey(crypt, folders, wake),
            None => Err(io::Error::other("the cockpit has no wake channel yet")),
        };
        if let Err(error) = started {
            self.ui.leave_sweep();
            self.ui.report(ActionOutcome::Failed {
                action: "Sweep".to_owned(),
                detail: format!(
                    "could not read the worktrees ({}) — nothing was changed",
                    inert(&error.to_string())
                ),
            });
        }
    }

    /// The sweep's Yes: leaves sweep, clears the undo slot (L21: a removal leaves nothing older
    /// for `u`) and starts the run at its first row.
    pub(super) fn start_sweep(&mut self, project: String, picks: Vec<SweepPick>) {
        if self.sweep.run.is_some() {
            self.ui.flash_phrase(Phrase::SweepBusy);
            return;
        }
        if self.creating_name().is_some() {
            self.ui.flash_phrase(Phrase::SweepWhileCreating);
            return;
        }
        if self.wake.is_none() {
            self.ui.report(ActionOutcome::Failed {
                action: "Sweep".to_owned(),
                detail: "could not start the sweep (the cockpit has no wake channel yet) — \
                         nothing was removed"
                    .to_owned(),
            });
            return;
        }
        self.ui.leave_sweep();
        self.undo = None;
        let id = self.sweep.fresh();
        self.sweep.run = Some(Run {
            id,
            project,
            total: picks.len(),
            picks: VecDeque::from(picks),
            current: None,
            rows: Vec::new(),
        });
        self.next_row();
    }

    /// Settles one answer of a sweep job; an answer of an older survey or run is dropped.
    pub(super) fn settle_sweep(&mut self, wake: SweepWake) {
        match wake {
            SweepWake::Surveyed { id, folder, facts } => self.settle_surveyed(id, folder, *facts),
            SweepWake::Observed { id, facts } => self.settle_observed(id, *facts),
            SweepWake::Removed {
                id,
                worktree,
                not_gone,
            } => self.settle_removed(id, worktree, not_gone),
            SweepWake::Branched { id, branch } => self.settle_branched(id, branch),
            SweepWake::Lost { id, stage } => self.settle_lost(id, stage),
        }
    }

    /// One surveyed row: the shell's half of the facts, then Rule Rw's `Ask`, then the box.
    fn settle_surveyed(&mut self, id: SweepId, folder: PathBuf, mut facts: RemovalFacts) {
        let Some((survey, crypt)) = self.sweep.survey.clone() else {
            return;
        };
        if survey != id {
            return;
        }
        self.complete_removal_facts(&mut facts, &folder);
        let planned = plan_removal_row(
            &folder,
            &facts,
            &RemoveAnswer::Ask,
            &self.derived,
            &self.tracking,
        );
        let verdict = survey_verdict(planned, &facts);
        let _ = self
            .ui
            .settle_sweep_row(&crypt, &ChamberId::new(folder), verdict);
    }

    /// The run's id when `id` is it.
    fn run_is(&self, id: SweepId) -> bool {
        self.sweep.run.as_ref().is_some_and(|run| run.id == id)
    }

    /// The row in flight.
    fn current(&self) -> Option<Current> {
        self.sweep.run.as_ref().and_then(|run| run.current.clone())
    }

    /// Records a finished row.
    fn push_row(&mut self, outcome: RowOutcome) {
        if let Some(run) = self.sweep.run.as_mut() {
            run.rows.push(outcome);
        }
    }

    /// Starts one job of the run on a thread of its own.
    fn start_sweep_job(
        &self,
        stage: Stage,
        job: impl FnOnce(&dyn SweepRunner, SweepId, &JobEnd) + Send + 'static,
    ) -> io::Result<()> {
        let wake = self
            .wake
            .clone()
            .ok_or_else(|| io::Error::other("the cockpit has no wake channel"))?;
        self.sweep.start_job(stage, wake, job)
    }

    /// Takes the next row — a loop, never recursion, so rows that cannot start cannot grow the
    /// stack — or finishes the run when none is left.
    fn next_row(&mut self) {
        loop {
            let Some(run) = self.sweep.run.as_mut() else {
                return;
            };
            run.current = None;
            let Some(pick) = run.picks.pop_front() else {
                self.finish_sweep();
                return;
            };
            let name = inert(
                &pick
                    .folder
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            let (full, compact) = progress_words(&run.project, run.rows.len(), run.total);
            let folder = pick.folder.clone();
            run.current = Some(Current {
                pick,
                name: name.clone(),
                removal: None,
                worktree: None,
                bury: None,
            });
            self.ui.report(ActionOutcome::Done {
                summary: FooterMessage::tiered(full, compact),
            });
            let started = self.start_sweep_job(Stage::Observe, move |runner, id, end| {
                let facts = Box::new(runner.observe(&folder));
                end.send(SweepWake::Observed { id, facts });
            });
            match started {
                Ok(()) => return,
                Err(error) => {
                    self.push_row(RowOutcome::Refused {
                        sentence: format!(
                            "could not start reading {name} ({}) — agentlemancer wrote nothing for it",
                            inert(&error.to_string())
                        ),
                        name,
                    });
                }
            }
        }
    }

    /// The row's fresh facts at its turn: Rule Rw decides it again, on this pass's tracking and
    /// derived state, with the survey's branch choice.
    fn settle_observed(&mut self, id: SweepId, mut facts: RemovalFacts) {
        if !self.run_is(id) {
            return;
        }
        let Some(current) = self.current() else {
            return;
        };
        let (pick, name) = (current.pick, current.name);
        let words = self.ui.words();
        self.complete_removal_facts(&mut facts, &pick.folder);
        let planned = plan_removal_row(
            &pick.folder,
            &facts,
            &RemoveAnswer::Dialog(pick.choice.clone()),
            &self.derived,
            &self.tracking,
        );
        match planned {
            Planned::Refuse(refusal) => {
                self.push_row(RowOutcome::Refused {
                    name,
                    sentence: refusal.reason.full_in(words),
                });
                self.next_row();
            }
            Planned::Do(Command::RemoveRequestedWorktree { removal }, rest) if rest.is_empty() => {
                let removal = *removal;
                self.begin_removal_observation(removal.target().toplevel());
                if let Some(current) = self.sweep.run.as_mut().and_then(|run| run.current.as_mut())
                {
                    current.removal = Some(removal.clone());
                }
                let job = removal.clone();
                let started = self.start_sweep_job(Stage::Remove, move |runner, id, end| {
                    let (worktree, not_gone) = runner.remove(&job);
                    end.send(SweepWake::Removed {
                        id,
                        worktree,
                        not_gone,
                    });
                });
                if let Err(error) = started {
                    let sentence = format!(
                        "could not start the removal of {name} ({}) — agentlemancer ran no git for it",
                        inert(&error.to_string())
                    );
                    self.close_attempt(&removal, false);
                    self.push_row(RowOutcome::Refused { name, sentence });
                    self.next_row();
                }
            }
            Planned::Do(..) | Planned::NeedsConfirm(_) => {
                self.push_row(RowOutcome::Refused {
                    name,
                    sentence: RemovalRefusal::NotObserved.full_in(words),
                });
                self.next_row();
            }
        }
    }

    /// Closes a removal attempt the way `act` closes `d`'s: the repo cache cleared, the action
    /// generation advanced once, the e2e probe told whether the worktree is gone.
    fn close_attempt(&mut self, removal: &WorktreeRemoval, gone: bool) {
        let row = removal.target().toplevel();
        self.invalidate_repo_cache_after_worktree_remove(row);
        self.finish_action_generation(
            &[Command::RemoveRequestedWorktree {
                removal: Box::new(removal.clone()),
            }],
            gone,
        );
        self.observe_removal_reported(row, gone);
    }

    /// The row's removal came back: when the worktree is gone, the Bury is made here and the
    /// branch step follows on a thread; otherwise the row is reported as read back.
    fn settle_removed(&mut self, id: SweepId, worktree: Worktree, not_gone: Option<Branch>) {
        if !self.run_is(id) {
            return;
        }
        let Some(current) = self.current() else {
            return;
        };
        let Some(removal) = current.removal.clone() else {
            return;
        };
        let row = removal.target().toplevel().to_path_buf();
        self.invalidate_repo_cache_after_worktree_remove(&row);
        self.finish_action_generation(
            &[Command::RemoveRequestedWorktree {
                removal: Box::new(removal.clone()),
            }],
            worktree.gone(),
        );
        if !worktree.gone() {
            let branch = not_gone.unwrap_or_else(|| match step_branch(&removal) {
                Some(branch) => Branch::KeptUnread {
                    branch,
                    found: "the read after the failed removal did not arrive".to_owned(),
                },
                None => Branch::None,
            });
            let report = removal::report_of(
                &removal,
                worktree,
                removal::bury_not_reached(&removal),
                branch,
            );
            self.finish_row(report, &row);
            return;
        }
        let bury = self.bury_now(&removal);
        if let Some(current) = self.sweep.run.as_mut().and_then(|run| run.current.as_mut()) {
            current.worktree = Some(worktree.clone());
            current.bury = Some(bury.clone());
        }
        let Some(branch) = step_branch(&removal) else {
            let report = removal::report_of(&removal, worktree, bury, Branch::None);
            self.finish_row(report, &row);
            return;
        };
        let job = removal.clone();
        let started = self.start_sweep_job(Stage::Branch, move |runner, id, end| {
            let branch = runner.branch(&job);
            end.send(SweepWake::Branched { id, branch });
        });
        if let Err(error) = started {
            // The worktree is removed and its Bury was made: the branch is reported not deleted
            // and not read — whether it is still there is unknown — and git runs nothing on the
            // one thread that must stay free (`ADR-0024`).
            let branch = Branch::KeptUnread {
                branch,
                found: format!(
                    "the branch step could not be started ({}); git branch -D never ran",
                    inert(&error.to_string())
                ),
            };
            let report = removal::report_of(&removal, worktree, bury, branch);
            self.finish_row(report, &row);
        }
    }

    /// The Bury of a removed worktree's Dead Cards, into the tracking of this moment, adopted as
    /// `adopt_removal` adopts `d`'s: the choice stands in this session, `tracking_unsaved` only
    /// when `state.json` is behind.
    fn bury_now(&mut self, removal: &WorktreeRemoval) -> Bury {
        let tracking = removal.bury_into(&self.tracking);
        let bury = removal::bury_step_with(tracking.as_ref(), removal.buried(), Some(&self.store));
        if let Some(tracking) = tracking {
            let unsaved = match &bury {
                Bury::Saved
                | Bury::AfterError {
                    on_disk: OnDisk::All,
                    ..
                } => Some(false),
                Bury::AfterError {
                    on_disk: OnDisk::NoneOf | OnDisk::Some { .. } | OnDisk::Unknown { .. },
                    ..
                } => Some(true),
                Bury::None | Bury::NoStore | Bury::NotReached => None,
            };
            if let Some(unsaved) = unsaved {
                self.tracking = tracking;
                self.tracking_unsaved = unsaved;
            }
        }
        bury
    }

    /// The row's branch step came back: the row is reported whole.
    fn settle_branched(&mut self, id: SweepId, branch: Branch) {
        if !self.run_is(id) {
            return;
        }
        let Some(current) = self.current() else {
            return;
        };
        let (Some(removal), Some(worktree), Some(bury)) =
            (current.removal, current.worktree, current.bury)
        else {
            return;
        };
        let report = removal::report_of(&removal, worktree, bury, branch);
        self.finish_row(report, removal.target().toplevel());
    }

    /// A row reported: the e2e probe is told, the row kept, the next row taken.
    fn finish_row(&mut self, report: RemovalReport, row: &Path) {
        self.observe_removal_reported(row, report.worktree.gone());
        self.push_row(RowOutcome::Reported(Box::new(report)));
        self.next_row();
    }

    /// A job's thread ended without an answer, stage by stage: only what is known is said.
    fn settle_lost(&mut self, id: SweepId, stage: Stage) {
        let words = self.ui.words();
        match stage {
            Stage::Survey => {
                if self
                    .sweep
                    .survey
                    .as_ref()
                    .is_none_or(|(survey, _)| *survey != id)
                {
                    return;
                }
                self.sweep.survey = None;
                self.ui.leave_sweep();
                self.ui.report(ActionOutcome::Failed {
                    action: "Sweep".to_owned(),
                    detail: "the read of the worktrees ended without an answer — nothing was \
                             changed"
                        .to_owned(),
                });
            }
            Stage::Observe => {
                if !self.run_is(id) {
                    return;
                }
                let Some(current) = self.current() else {
                    return;
                };
                let name = current.name;
                self.push_row(RowOutcome::Refused {
                    sentence: format!(
                        "reading {name} ended without an answer — agentlemancer wrote nothing for it"
                    ),
                    name,
                });
                self.next_row();
            }
            Stage::Remove => {
                if !self.run_is(id) {
                    return;
                }
                let Some(current) = self.current() else {
                    return;
                };
                if let Some(removal) = &current.removal {
                    self.close_attempt(removal, false);
                }
                let name = current.name;
                self.push_row(RowOutcome::Unknown {
                    sentence: format!(
                        "the removal of {name} ended without an answer — whether it was removed \
                         is not known"
                    ),
                    name,
                    removed: false,
                });
                self.next_row();
            }
            Stage::Branch => {
                if !self.run_is(id) {
                    return;
                }
                let Some(current) = self.current() else {
                    return;
                };
                let name = current.name.clone();
                let worktree_gone = current.worktree.as_ref().is_some_and(Worktree::gone);
                let mut lines = Vec::new();
                if let (Some(removal), Some(worktree), Some(bury)) =
                    (&current.removal, &current.worktree, &current.bury)
                {
                    let report =
                        removal::report_of(removal, worktree.clone(), bury.clone(), Branch::None);
                    lines.extend(report.lines(words).iter().map(removal::Line::detail));
                }
                let branch = current
                    .removal
                    .as_ref()
                    .and_then(step_branch)
                    .map_or_else(String::new, |branch| inert(branch.as_str()));
                lines.push(format!(
                    "the branch step ended without an answer — whether branch {branch} was \
                     deleted is not known"
                ));
                if let Some(removal) = &current.removal {
                    self.observe_removal_reported(removal.target().toplevel(), true);
                }
                self.push_row(RowOutcome::Unknown {
                    name,
                    sentence: lines.join("\n"),
                    removed: worktree_gone,
                });
                self.next_row();
            }
        }
    }

    /// The run is over: the per-row report is kept for every sweep, the footer says how many
    /// worktrees went, and a sweep that is not clean raises one `Degraded` notice.
    fn finish_sweep(&mut self) {
        let words = self.ui.words();
        let Some(run) = self.sweep.run.take() else {
            return;
        };
        let gone = run
            .rows
            .iter()
            .filter(|row| match row {
                RowOutcome::Reported(report) => report.worktree.gone(),
                RowOutcome::Unknown { removed, .. } => *removed,
                RowOutcome::Refused { .. } => false,
            })
            .count();
        let unknown = run
            .rows
            .iter()
            .filter(|row| matches!(row, RowOutcome::Unknown { removed: false, .. }))
            .count();
        let clean = run
            .rows
            .iter()
            .all(|row| matches!(row, RowOutcome::Reported(report) if report.clean()));
        let (full, compact) = summary_words(&run.project, gone, unknown, run.total, words);
        let rows: Vec<SweepReportRow> = run
            .rows
            .iter()
            .map(|row| match row {
                RowOutcome::Reported(report) => SweepReportRow {
                    name: inert(&report.name),
                    clean: report.clean(),
                    lines: report
                        .lines(words)
                        .iter()
                        .map(removal::Line::detail)
                        .collect(),
                },
                RowOutcome::Refused { name, sentence }
                | RowOutcome::Unknown { name, sentence, .. } => SweepReportRow {
                    name: name.clone(),
                    clean: false,
                    lines: vec![sentence.clone()],
                },
            })
            .collect();
        self.ui.settle_sweep_report(SweepReport {
            summary: full.clone(),
            rows,
        });
        if clean {
            self.action_failures = Vec::new();
            self.ui.report(ActionOutcome::Done {
                summary: FooterMessage::tiered(full, compact),
            });
        } else {
            self.ui.report(ActionOutcome::Failed {
                action: "Sweep".to_owned(),
                detail: full.clone(),
            });
            self.action_failures = vec![Notice {
                severity: NoticeSeverity::Degraded,
                scope: NoticeScope::Action,
                summary: compact,
                detail: format!("{full}; every row's outcome is under \"last sweep\" below"),
            }];
        }
    }
}
