//! Creation, removal and the undo slot from the shell: `n`'s worktree creation and its
//! settlement (`ADR-0044`, `ADR-0024`; a Spell's in-flight creation, `ADR-0057`), the post-Bury
//! archive offer and its probes (`ADR-0020`), a removal's adoption and fresh facts (`ADR-0043`,
//! `ADR-0045`), and the one-step undo slot (`ADR-0020`, `ADR-0031`). Inline under `run` because it
//! drives `Shell`'s private fields.

use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{ChamberId, CryptId, InertText};
use agentlemancer_core::lexicon::Phrase;
use agentlemancer_core::plan::{Command, Intent, UndoCandidate};
use agentlemancer_core::tick_schedule::ActionBatch;
use agentlemancer_ui::{
    ActionOutcome, FooterMessage, Notice, NoticeScope, NoticeSeverity, SummonLanding,
};

use super::{Shell, degradation};
use crate::{clock, execute};

impl Shell {
    /// The name of the creation in flight: the `n` key's, else a Spell file's `worktree.add` Step
    /// (`ADR-0057`). Every cockpit exclusion — `n`, `R`, `P`, `d` and the removal offer — reads it.
    pub(super) fn creating_name(&self) -> Option<String> {
        let own = self.creation.creations.in_flight().map(str::to_owned);
        own.or_else(|| self.spells.creating().map(str::to_owned))
    }

    /// `n`'s `enter` (`ADR-0044`): starts the creation of `name` in the project `crypt` on a
    /// thread of its own, so a slow hook never blocks the tick or the input loop (`ADR-0024`).
    /// Every refusal to start answers in the name field — never a flash nobody can tie to it —
    /// through [`UiState`](agentlemancer_ui::UiState)'s three narrow seams, each matching exactly this pending creation.
    pub(super) fn start_creation(&mut self, crypt: &CryptId, name: &str) {
        let words = self.ui.words();
        if self.creating_name().is_some() {
            let busy = Phrase::CreateBusy.display(words).to_owned();
            self.ui.refuse_creation(crypt, name, busy);
            return;
        }
        if self.sweep.running_project().is_some() {
            let busy = Phrase::CreateWhileSweeping.display(words).to_owned();
            self.ui.refuse_creation(crypt, name, busy);
            return;
        }
        let Some(wake) = self.wake.clone() else {
            self.ui.refuse_creation(
                crypt,
                name,
                "could not start the creation (the cockpit has no wake channel yet) — nothing \
                 was created"
                    .to_owned(),
            );
            return;
        };
        let job = crate::creation::CreationJob {
            crypt: crypt.clone(),
            project: crypt.as_path().to_path_buf(),
            name: name.to_owned(),
            template: self.creation.template.clone(),
            hide: self.hide.clone(),
        };
        if let Err(error) =
            self.creation
                .creations
                .start(job, std::sync::Arc::clone(&self.creation.runner), wake)
        {
            let sentence = format!(
                "could not start the creation ({}) — nothing was created",
                InertText::from_untrusted(&error.to_string()).as_str()
            );
            self.ui.refuse_creation(crypt, name, sentence);
        }
    }

    /// Settles one finished creation (`ADR-0044`). Git was asked for `Created` and
    /// `Failed`, so the world may have changed: the repo cache is cleared and the action
    /// generation advanced before anything is shown, and the next gather lists what git did. A
    /// refusal before the write changes neither. Only a clean exit 0 opens the Summon picker.
    pub(super) fn settle_creation(&mut self, finished: crate::creation::Finished) {
        use crate::creation::{CreationReport, Finished};
        self.creation.creations.finish();
        let Finished {
            crypt,
            name,
            report,
        } = finished;
        let action = Phrase::NewWorktreeAction.display(self.ui.words());
        match report {
            CreationReport::Refused { sentence } => {
                if !self.ui.refuse_creation(&crypt, &name, sentence.clone()) {
                    self.ui.report_progress(ActionOutcome::Failed {
                        action: action.to_owned(),
                        detail: sentence.clone(),
                    });
                    self.action_failures = vec![Notice::action_failed(action.to_owned(), sentence)];
                }
            }
            CreationReport::Created {
                target,
                line,
                compact,
                title,
            } => {
                self.after_creation_write();
                // The unknown title is said in every form — the compact one ahead of the case
                // words, where `wrap_footer`'s cut of a long branch name cannot take it — and a
                // notice carries the error.
                let (full, short, notices) = match &title {
                    Ok(_) => (
                        format!("{action}: {line}"),
                        format!("{action}: {compact}"),
                        Vec::new(),
                    ),
                    Err(error) => (
                        format!("{action}: {line}; tab title unknown: {error}"),
                        format!("{action} (tab title unknown): {compact}"),
                        vec![Notice {
                            severity: NoticeSeverity::Degraded,
                            scope: NoticeScope::Action,
                            summary: format!("{action}: its tab title is unknown"),
                            detail: error.clone(),
                        }],
                    ),
                };
                self.ui.report_progress(ActionOutcome::Done {
                    summary: FooterMessage::tiered(full, short),
                });
                self.action_failures = notices;
                let landing = SummonLanding {
                    chamber: ChamberId::new(target.clone()),
                    title: title.ok().flatten(),
                };
                // The flash precedes the picker, so the picker opens over the outcome line. A
                // field closed or replaced meanwhile opens none: the operator walked away.
                self.ui
                    .summon_after_creation(&crypt, &name, target, landing);
            }
            CreationReport::Failed { line, said } => {
                self.after_creation_write();
                self.ui.close_creation_field(&crypt, &name);
                self.ui.report_progress(ActionOutcome::Failed {
                    action: action.to_owned(),
                    detail: line.clone(),
                });
                let detail = if said.is_empty() {
                    String::new()
                } else {
                    let mut lines = vec!["what git and its hooks wrote:".to_owned()];
                    lines.extend(said.iter().map(|said| format!("  {said}")));
                    lines.join("\n")
                };
                self.action_failures = vec![Notice {
                    severity: NoticeSeverity::Degraded,
                    scope: NoticeScope::Action,
                    summary: format!("{action}: {line}"),
                    detail,
                }];
            }
        }
    }

    /// After git was asked to create a worktree: clears the repo cache through the call a removal
    /// attempt makes and advances the action generation once, so the next gather lists the new
    /// worktree (`ADR-0024`, `ADR-0044`).
    pub(super) fn after_creation_write(&mut self) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        runtime
            .repo_cache_invalidator
            .invalidate_after_worktree_remove_attempt();
        runtime
            .schedule
            .finish_action_batch(ActionBatch::WorktreeWritten);
    }

    /// Raises the post-Bury archive offer for a chamber D4/D5 just proved empty (`ADR-0020`).
    ///
    /// # Builder's contract
    ///
    /// Look up `chamber`'s own folder path (`chamber.as_path()`), re-probe D10's gate fresh via
    /// [`Self::archive_safety_probe`], and combine with [`agentlemancer_core::plan::archive_safety`].
    /// On [`agentlemancer_core::plan::ArchiveSafety::Safe`], construct the `Confirmation` directly
    /// (`ADR-0020`'s "new shape", D4 — this is the one `NeedsConfirm`-shaped value in the whole
    /// program that is never the return of a `plan()` call) with
    /// `ConfirmationReason::ArchiveWorktree { worktree: <basename> }`,
    /// `on_confirm: Intent::ArchiveWorktree { folder, detached_head: None, toplevel: None }`
    /// (both `None` here on purpose — [`Self::enrich`] re-attaches both fresh, from brand-new
    /// probes, immediately before `plan` ever runs at the confirmed seam; this offer-time
    /// `Confirmation` is a template, never itself planned), and
    /// `default: ConfirmationDefault::No` (D8), then `self.ui.arm_confirmation(...)`. On
    /// `Unsafe`, post a standing notice via [`Self::note`] naming
    /// [`agentlemancer_core::plan::ArchiveSafetyRefusal::full_in`] in `self.ui.words()`, and open no
    /// dialog at all (D10: "the dialog is not opened at all and a notice says why").
    pub(super) fn offer_archive(&mut self, chamber: &agentlemancer_core::domain::ChamberId) {
        let folder = chamber.as_path();
        let probe = self.archive_safety_probe(folder);
        match agentlemancer_core::plan::archive_safety(probe.as_ref()) {
            agentlemancer_core::plan::ArchiveSafety::Safe => {
                let worktree = folder
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.ui
                    .arm_confirmation(agentlemancer_core::plan::Confirmation {
                        on_confirm: Intent::ArchiveWorktree {
                            folder: folder.to_path_buf(),
                            detached_head: None,
                            toplevel: None,
                        },
                        reason: agentlemancer_core::plan::ConfirmationReason::ArchiveWorktree {
                            worktree,
                        },
                        default: agentlemancer_core::plan::ConfirmationDefault::No,
                    });
            }
            agentlemancer_core::plan::ArchiveSafety::Unsafe(refusal) => {
                let words = self.ui.words();
                self.note(degradation(
                    NoticeScope::Action,
                    &refusal.compact_in(words),
                    &refusal.full_in(words),
                ));
            }
        }
    }

    /// A3/D17(e): the Bury success line, replacing the generic `done(action, "saved")`
    /// `Command::SaveTracking` produces unconditionally — called by [`Self::settle_undo_slot`]
    /// only once a Bury is known to have actually landed.
    ///
    /// # Builder's contract
    ///
    /// `agentlemancer_core::plan::bury_done_summary(title, session, self.ui.words())` already
    /// produces the exact two-column pair (`ADR-0020`, D17e — it is a complete, self-describing
    /// sentence, "buried \"…\" · u to undo", never a clause to append an action prefix to).
    /// Return `ActionOutcome::Done { summary: agentlemancer_ui::FooterMessage { full, compact } }`
    /// built from that pair.
    pub(super) fn bury_success_outcome(
        &self,
        title: &str,
        session: &agentlemancer_core::domain::SessionId,
    ) -> ActionOutcome {
        let (full, compact) =
            agentlemancer_core::plan::bury_done_summary(title, session, self.ui.words());
        ActionOutcome::Done {
            summary: agentlemancer_ui::FooterMessage { full, compact },
        }
    }

    /// After a planned Bury ran — saved or not, the choice stands in memory and the Card leaves
    /// the list at the next install — moves a selection on a Buried Card's row to the next row
    /// ([`agentlemancer_ui::UiState::step_off_gone`]), so burying a run of agents is one key each. The
    /// rows are this tick's, which still draw every Card buried since it was installed.
    pub(super) fn step_off_buried(&mut self) {
        let rows = self.ui.list_rows(&self.ui_view());
        let tracking = &self.tracking;
        self.ui
            .step_off_gone(&rows, |card| tracking.is_buried(card));
    }

    /// After any batch that reached a removal write (`ADR-0043`): a requested removal's Bury is
    /// adopted into memory when its save was attempted — the house convention: the choice stands
    /// in this session and the failure is surfaced — with `tracking_unsaved` set only when the
    /// read-back showed `state.json` behind memory; and the one-step undo slot is cleared
    /// whatever the outcome, `ADR-0020`'s offer included (L21: a removal leaves nothing older for
    /// `u`). Nothing retries a failed save on its own.
    pub(super) fn adopt_removal(
        &mut self,
        commands: &[Command],
        report: Option<&crate::removal::RemovalReport>,
    ) {
        use crate::removal::{Bury, OnDisk};
        let reached_removal = commands.iter().any(|command| {
            matches!(
                command,
                Command::RemoveWorktree { .. }
                    | Command::RemoveRequestedWorktree { .. }
                    | Command::ForceRemoveWorktree { .. }
            )
        });
        let bury = match commands.first() {
            Some(Command::RemoveRequestedWorktree { removal }) => removal.bury(),
            Some(Command::ForceRemoveWorktree { force }) => force.removal().bury(),
            _ => None,
        };
        if let (Some(report), Some(bury)) = (report, bury) {
            let unsaved = match &report.bury {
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
                self.tracking = bury.clone();
                self.tracking_unsaved = unsaved;
            }
        }
        if reached_removal {
            self.undo = None;
        }
    }

    /// `Self::act`'s own post-batch bookkeeping for `Intent::Bury`/`Intent::Undo`
    /// (`ADR-0020`, D3/D4) — split out purely to keep `act` itself under clippy's line budget;
    /// no behaviour lives here that `act` did not already have inline.
    pub(super) fn settle_undo_slot(
        &mut self,
        bury_completion_facts: Option<(
            agentlemancer_core::domain::CardId,
            Option<agentlemancer_core::domain::Standing>,
            String,
        )>,
        is_undo: bool,
        hidden_crypt: Option<(agentlemancer_core::domain::CryptId, String)>,
        batch: &mut execute::Batch,
    ) {
        let landed = !batch
            .outcomes
            .first()
            .is_some_and(|outcome| matches!(outcome, ActionOutcome::Failed { .. }));
        if let Some((card, previous, title)) = bury_completion_facts {
            // No offer while any scope gate would refuse its Yes (`ADR-0043`): asked only for the
            // chamber the Bury emptied, so a Bury that empties nothing probes nothing.
            let scope_blocked = |chamber: &agentlemancer_core::domain::ChamberId| {
                let folder = chamber.as_path();
                agentlemancer_core::worktree_remove::scope_refusal(
                    folder,
                    &self.removal_facts(folder),
                    &self.derived.cards,
                )
                .is_some()
            };
            let completion = crate::bury::bury_completed(
                landed,
                card.clone(),
                previous.unwrap_or(agentlemancer_core::domain::Standing::Raised),
                &self.derived,
                &scope_blocked,
                &self.chamber_of,
            );
            if landed {
                // The Bury is saved: its row departs (a departure has no row of the model).
                self.ui.start_effect(
                    card.clone(),
                    agentlemancer_ui::EffectKind::Bury,
                    clock::now(),
                );
            }
            if let Some(undo) = completion.undo {
                self.undo = Some(undo);
            }
            if let Some(chamber) = completion.empties_chamber {
                self.offer_archive(&chamber);
            }
            if landed && let Some(outcome) = batch.outcomes.first_mut() {
                *outcome = self.bury_success_outcome(&title, &card.session);
            }
        }
        if let Some((crypt, title)) = hidden_crypt
            && landed
        {
            self.undo = Some(UndoCandidate::HideCrypt { crypt });
            // Like Bury's A3 line: the generic "saved" names no `u`, so the slot just earned
            // would be invisible.
            if let Some(outcome) = batch.outcomes.first_mut() {
                let (full, compact) =
                    agentlemancer_core::plan::hide_done_summary(&title, self.ui.words());
                *outcome = ActionOutcome::Done {
                    summary: agentlemancer_ui::FooterMessage { full, compact },
                };
            }
        }
        if is_undo && landed {
            // D3: "one `u` consumes it" — cleared only once the restore actually landed; a
            // failed `SaveTracking` on the way back leaves the slot exactly as it was, matching
            // the same "completed means persisted" discipline D4 states for Bury.
            self.undo = None;
        }
    }

    /// Spends a header-hide undo slot the moment the shell observes its mark gone (`ADR-0031`, R3;
    /// slice-4 review F-2): unhidden here, or by another process and reloaded. Membership alone
    /// cannot prove the remembered hide still owns a mark, so a later hide — `gentle project hide`
    /// above all — never revives the slot.
    pub(super) fn drop_stale_hide_slot(&mut self) {
        if let Some(UndoCandidate::HideCrypt { crypt }) = &self.undo
            && !self.tracking.crypts_hidden().contains(crypt)
        {
            self.undo = None;
        }
    }

    /// D10's gate, freshly probed for `folder` — `None` when the probe could not answer
    /// (unavailable, errored, timed out), which [`agentlemancer_core::plan::archive_safety`] reads
    /// as "cannot prove it is safe" (`ADR-0020`).
    pub(super) fn archive_safety_probe(
        &self,
        folder: &std::path::Path,
    ) -> Option<agentlemancer_core::domain::DetachedHeadFacts> {
        self.ports.repos.detached_head_facts(folder).ok()
    }

    /// D6's minting witness, freshly probed for `folder` — `git rev-parse --show-toplevel`'s own
    /// answer for exactly this folder, `None` when the probe could not answer at all (not a
    /// repository, unavailable, errored). **Not** `self.repo_root_for(folder)`: that walks
    /// ancestors and answers *a* repository root reachable from `folder`, which says nothing
    /// about whether `folder` **is** a worktree's own toplevel rather than merely a subdirectory
    /// inside one — `agentlemancer_core::plan::plan_archive_worktree` is the one place that
    /// distinguishes the two, by comparing this value against `folder` itself (`F14-I2`).
    pub(super) fn worktree_toplevel_probe(&self, folder: &std::path::Path) -> Option<PathBuf> {
        self.ports
            .repos
            .resolve(folder)
            .ok()
            .flatten()
            .map(|info| info.toplevel)
    }

    /// The fresh facts a removal is decided from (`ADR-0043`): the folder, the repository, the
    /// listing, D10's probe, the refs, the merge and own-work facts from git; this tick's panes
    /// and un-Carded agents; and the PR answer the detail pane would draw for the worktree's row
    /// (`PrAnswer::NotAsked` when no drawn row is that folder).
    pub(super) fn removal_facts(
        &self,
        folder: &Path,
    ) -> agentlemancer_core::worktree_remove::RemovalFacts {
        let mut facts = agentlemancer_system::worktree_probe::observe_removal(
            &self.ports.worktrees,
            &self.ports.repos,
            folder,
            agentlemancer_core::tick_schedule::ElapsedMillis::new(0),
        );
        self.complete_removal_facts(&mut facts, folder);
        facts.sweeping = self.sweep.running_project().map(str::to_owned);
        facts
    }

    /// The half of [`Self::removal_facts`] that is the shell's own: this tick's panes, un-Carded
    /// agents and Catalogs, the creation in flight, the PR answer the detail pane would draw for
    /// the worktree's row, and the physical forms. A sweep's survey and each row's turn call it on
    /// the git facts a thread read, so the two cannot drift (`ADR-0045`); `sweeping` is left to
    /// the caller — the sweep is the one deciding.
    pub(super) fn complete_removal_facts(
        &self,
        facts: &mut agentlemancer_core::worktree_remove::RemovalFacts,
        folder: &Path,
    ) {
        facts.panes.clone_from(&self.panes);
        facts.uncarded_agents.clone_from(&self.uncarded_agents);
        facts.catalogs.clone_from(&self.catalogs);
        facts.creating = self.creating_name();
        let github = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.facts.github.as_ref());
        if let Some(github) = github
            && let Some((crypt, chamber)) = self.derived.crypts.iter().find_map(|crypt| {
                crypt
                    .chambers
                    .iter()
                    .find(|chamber| chamber.id.as_path() == folder)
                    .map(|chamber| (&crypt.id, chamber))
            })
        {
            facts.pr = github.answer(crypt, chamber);
        }
        crate::removal::complete_facts(
            facts,
            folder,
            &self.derived.cards,
            &self.working_folder_pids,
            self.ports.fd_probe.as_ref(),
        );
    }
}
