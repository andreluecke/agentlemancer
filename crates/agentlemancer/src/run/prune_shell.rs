//! `P` driven from the shell (`ADR-0056`): the survey's start and settle, the run's start and
//! settle, the footer and notices. Every decision is the core's (`agentlemancer_core::prune`); this
//! adds what only the shell knows — the creation and sweep in flight, the overlay the answer is
//! for, the cache a git write invalidates. A prune never touches the undo slot, `state.json`,
//! a Card, a folder or a branch.

use std::io;

use agentlemancer_core::domain::CryptId;
use agentlemancer_core::prune::{PrunePreview, PruneReport, PruneSurvey, survey_verdict};
use agentlemancer_ui::{
    ActionOutcome, FooterMessage, Notice, NoticeScope, NoticeSeverity, Overlay, PruneReportView,
};

use super::Shell;
use crate::prune::{PruneOutcome, PruneWake};

/// The action's name in the footer's failed form.
const ACTION: &str = "Prune registrations";

/// The compact refusal result (`ADR-0056`).
const COULD_NOT: &str = "Registrations could not be pruned";

impl Shell {
    /// `P` on a repository's header: the overlay is open in its reading stage; reads the stale
    /// registrations off the UI thread. A survey or run in flight, or a thread that cannot start,
    /// closes the overlay and says so.
    pub(super) fn start_prune_survey(&mut self, crypt: &CryptId) {
        if self.prune.busy() {
            self.ui.close_prune(crypt);
            self.ui.flash_words(agentlemancer_core::prune::BUSY);
            return;
        }
        let started = match self.wake.clone() {
            Some(wake) => {
                self.prune
                    .start_survey(crypt.clone(), crypt.as_path().to_path_buf(), wake)
            }
            None => Err(io::Error::other("the cockpit has no wake channel yet")),
        };
        if let Err(error) = started {
            self.ui.close_prune(crypt);
            self.report_prune_lines(&[format!(
                "git could not be asked: the thread could not start ({})",
                inert(&error.to_string())
            )]);
        }
    }

    /// The preview's Yes: re-surveys, asks git and prunes exactly the previewed set on a thread of
    /// its own, under the creation and the sweep read **now**. The footer says what is happening
    /// until the run answers.
    pub(super) fn start_prune_run(&mut self, preview: PrunePreview) {
        let crypt = CryptId::new(preview.root().to_path_buf());
        if self.prune.busy() {
            self.ui.flash_words(agentlemancer_core::prune::BUSY);
            return;
        }
        let gates = (
            self.creating_name(),
            self.sweep.running_project().map(str::to_owned),
        );
        let started = match self.wake.clone() {
            Some(wake) => self.prune.start_run(crypt, preview, gates, wake),
            None => Err(io::Error::other("the cockpit has no wake channel yet")),
        };
        match started {
            Ok(()) => self.ui.report(ActionOutcome::Done {
                summary: FooterMessage::same("Reading stale registrations".to_owned()),
            }),
            Err(error) => self.report_prune_lines(&[format!(
                "git could not be asked: the thread could not start ({})",
                inert(&error.to_string())
            )]),
        }
    }

    /// Settles one answer of a prune thread; an answer of an older survey or run is dropped.
    pub(super) fn settle_prune(&mut self, wake: PruneWake) {
        match wake {
            PruneWake::Surveyed {
                id,
                entries,
                presence,
            } => self.settle_surveyed_prune(id, entries, presence),
            PruneWake::Done { id, outcome } => {
                if self.prune.take_run(id).is_none() {
                    return;
                }
                match *outcome {
                    PruneOutcome::Refused { project, refusal } => {
                        self.report_prune_lines(&refusal.lines(&project));
                    }
                    PruneOutcome::Reported(report) => self.report_prune(&report),
                }
            }
            PruneWake::Lost { id } => {
                if let Some(crypt) = self.prune.take_survey(id) {
                    self.ui.close_prune(&crypt);
                }
                if self.prune.take_run(id).is_some() {
                    // A write may have started before the thread ended: the cache is cleared and
                    // the next gather shows what git left.
                    self.after_creation_write();
                }
                self.report_prune_lines(&[
                    "a prune thread ended without an answer — what git did is unknown until the \
                     next listing"
                        .to_owned(),
                ]);
            }
        }
    }

    /// The survey's answer: Rule Pe's verdict under the creation and sweep in flight now — a
    /// preview in the open overlay, or a refusal that closes it.
    fn settle_surveyed_prune(
        &mut self,
        id: crate::prune::PruneId,
        entries: Result<
            Vec<agentlemancer_core::git_facts::ChamberEntry>,
            agentlemancer_core::git_facts::GitFailure,
        >,
        presence: std::collections::BTreeMap<
            std::path::PathBuf,
            agentlemancer_core::git_facts::GitAnswer<agentlemancer_core::git_facts::FolderPresence>,
        >,
    ) {
        let Some(crypt) = self.prune.take_survey(id) else {
            return;
        };
        let project = match self.ui.overlay() {
            Overlay::Prune {
                crypt: open,
                project,
                ..
            } if *open == crypt => project.clone(),
            // The operator left the overlay: nothing is shown and nothing is said.
            _ => return,
        };
        let survey = PruneSurvey {
            root: crypt.as_path().to_path_buf(),
            project,
            entries,
            presence,
            creating: self.creating_name(),
            sweeping: self.sweep.running_project().map(str::to_owned),
            pruning: false,
        };
        match survey_verdict(&survey) {
            Ok(preview) => {
                self.ui.show_prune_preview(&crypt, preview);
            }
            Err(refusal) => {
                self.ui.close_prune(&crypt);
                self.report_prune_lines(&refusal.lines(&survey.project));
            }
        }
    }

    /// A refusal: nothing was written. The footer is the compact refusal; the notice holds the
    /// lines.
    fn report_prune_lines(&mut self, lines: &[String]) {
        self.ui.report(ActionOutcome::Failed {
            action: ACTION.to_owned(),
            detail: COULD_NOT.to_owned(),
        });
        self.action_failures = vec![Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Action,
            summary: COULD_NOT.to_owned(),
            detail: lines.join("\n"),
        }];
    }

    /// A prune that ran: the cache cleared and the generation advanced (so the next gather lists
    /// what is left), the compact footer counted from the read-back, and — unless the result is
    /// clean — one notice with every registration's observed result and what git wrote.
    fn report_prune(&mut self, report: &PruneReport) {
        self.after_creation_write();
        let footer = report.footer();
        if report.count().is_some_and(|n| n >= 1) {
            self.ui.report(ActionOutcome::Done {
                summary: FooterMessage::same(footer.clone()),
            });
        } else {
            self.ui.report(ActionOutcome::Failed {
                action: ACTION.to_owned(),
                detail: footer.clone(),
            });
        }
        // A clean result raises no degradation, so its per-registration account is kept under the
        // notices; anything else is one notice carrying the same lines.
        if report.clean() {
            self.action_failures = Vec::new();
            self.ui.settle_prune_report(Some(PruneReportView {
                summary: footer,
                lines: report.lines(),
            }));
        } else {
            self.ui.settle_prune_report(None);
            self.action_failures = vec![Notice {
                severity: NoticeSeverity::Degraded,
                scope: NoticeScope::Action,
                summary: footer,
                detail: report.lines().join("\n"),
            }];
        }
    }
}

/// `text` as presentation: control and bidi characters encoded.
fn inert(text: &str) -> String {
    agentlemancer_core::domain::InertText::from_untrusted(text)
        .as_str()
        .to_owned()
}

#[cfg(test)]
mod tests {
    //! The notice surface after a prune and after a typed-confirmation refusal, read the way the
    //! cockpit reads it: once a snapshot has been accepted (`Shell::notices_for`), not as the
    //! transient footer.

    use std::path::PathBuf;

    use agentlemancer_core::domain::WorktreeTarget;
    use agentlemancer_core::plan::{Intent, Refusal, RefusalReason};
    use agentlemancer_core::ports::PruneOutput;
    use agentlemancer_core::prune::{ConfirmedPrune, prune_report};
    use agentlemancer_core::worktree_remove::{
        Answered, BranchChoice, LockReading, LossSet, RemovalRefusal, ShownDialog, offer_force,
    };
    use agentlemancer_ui::{Notice, NoticeScope, NoticeSeverity};

    use super::super::RefusalEffect;
    use super::super::go_to_worktree_tests::{empty_tick, shell};

    #[test]
    fn a_clean_prune_keeps_every_registrations_result_under_the_notices_and_raises_no_degradation()
    {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        let confirmed =
            ConfirmedPrune::for_test(PathBuf::from("/w/repo"), vec![PathBuf::from("/w/gone")]);
        let report = prune_report(
            "repo",
            &confirmed,
            Ok(PruneOutput {
                stdout: Vec::new(),
                stderr: b"Removing worktrees/gone: gitdir file points to non-existent location\n"
                    .to_vec(),
            }),
            Ok(Vec::new()),
        );
        assert!(report.clean(), "the premise: nothing wrong in this result");
        shell.report_prune(&report);
        empty_tick(&mut shell);
        let kept = shell
            .ui
            .prune_report()
            .unwrap_or_else(|| panic!("the clean result is kept under the notices"));
        assert_eq!(kept.summary, "Pruned 1 registrations");
        assert!(
            kept.lines.iter().any(|line| line == "pruned /w/gone"),
            "{:?}",
            kept.lines
        );
        assert!(
            shell.notices.is_empty(),
            "a result with nothing wrong is no degradation: {:?}",
            shell.notices.items
        );
    }

    #[test]
    fn a_result_that_is_not_clean_is_one_degraded_notice_and_forgets_the_older_clean_report() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        let confirmed =
            ConfirmedPrune::for_test(PathBuf::from("/w/repo"), vec![PathBuf::from("/w/gone")]);
        let clean = prune_report(
            "repo",
            &confirmed,
            Ok(PruneOutput {
                stdout: Vec::new(),
                stderr: Vec::new(),
            }),
            Ok(Vec::new()),
        );
        shell.report_prune(&clean);
        assert!(shell.ui.prune_report().is_some());
        let unread = prune_report(
            "repo",
            &confirmed,
            Ok(PruneOutput {
                stdout: Vec::new(),
                stderr: Vec::new(),
            }),
            Err(agentlemancer_core::git_facts::GitFailure {
                expected: "`git worktree list` to answer".to_owned(),
                found: "no listing".to_owned(),
                at: agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
            }),
        );
        assert!(!unread.clean());
        shell.report_prune(&unread);
        empty_tick(&mut shell);
        assert!(shell.ui.prune_report().is_none());
        assert_eq!(shell.notices.items.len(), 1);
        assert_eq!(shell.notices.items[0].severity, NoticeSeverity::Degraded);
        assert!(shell.notices.items[0].detail.contains("unknown"));
    }

    #[test]
    fn a_changed_gate_of_the_typed_confirmation_is_kept_in_full_beside_gits_own_refusal() {
        let dir = tempfile::TempDir::new().unwrap_or_else(|error| panic!("{error}"));
        let (mut shell, _mux) = shell(&dir);
        let git = Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Action,
            summary: "Could not delete".to_owned(),
            detail: "what git wrote: contains modified or untracked files".to_owned(),
        };
        shell.action_failures = vec![git.clone()];
        let target =
            WorktreeTarget::for_test(PathBuf::from("/w/repo"), PathBuf::from("/w/repo-feat"))
                .unwrap_or_else(|| panic!("a linked worktree"));
        let answered = Answered::for_test(
            BranchChoice::NoBranch,
            ShownDialog {
                branch: None,
                open_panes: (0, Vec::new()),
                buried: 0,
            },
        );
        let loss = LossSet::parse(b"? a.txt\0".to_vec(), Vec::new(), |_| Ok(true));
        let offer = offer_force(&target, &answered, None, loss, &LockReading::Unlocked)
            .unwrap_or_else(|why| panic!("an offer: {why:?}"));
        let refusal = Refusal {
            refused: Intent::ForceRemoveWorktree {
                offer: Box::new(offer),
                typed: "repo-feat".to_owned(),
                facts: None,
                loss: None,
                locked: None,
            },
            reason: RefusalReason::RemovalRefused(RemovalRefusal::ForceLossChanged),
        };
        shell.report_refusal(&refusal, RefusalEffect::Nothing);
        shell.report_refusal(&refusal, RefusalEffect::Nothing);
        empty_tick(&mut shell);
        let words = shell.ui.words();
        let items = &shell.notices.items;
        assert_eq!(
            items.len(),
            2,
            "git's refusal and the gate, once: {items:?}"
        );
        assert_eq!(items[0], git);
        assert_eq!(items[1].severity, NoticeSeverity::Failed);
        assert_eq!(items[1].detail, refusal.reason.full_in(words));
        assert_eq!(items[1].summary, refusal.reason.compact_in(words));
    }
}
