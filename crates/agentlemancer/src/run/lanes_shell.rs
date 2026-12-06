//! The shell's lanes (design R34, R40): the preview lane, the `gh` lane and the ledger lane
//! (`ADR-0050`, `ADR-0053`) — each told what the frame shows, with the authority the frame has,
//! and each answer kept only while it is still its target's. Inline under `run` because it drives
//! `Shell`'s private fields.

use agentlemancer_core::preview::PreviewCommand;
use agentlemancer_ui::NoticeScope;

use super::{
    Authority, Shell, degradation, elapsed_now, github_stopped, is_quiet_ledger_card,
    ledger_failed, ledger_stopped, preview_stopped,
};

impl Shell {
    /// Keeps a preview reading only when it names the target the lane was last sent:
    /// a late reading for a target the shell has left is dropped on arrival. A gone lane's
    /// `preview stopped` stands.
    pub(super) fn on_previewed(&mut self, reading: agentlemancer_core::preview::PreviewReading) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let cockpit = &mut runtime.cockpit;
        let current = cockpit
            .sent
            .as_ref()
            .is_some_and(|sent| sent.identity() == reading.identity());
        if current && !cockpit.preview_gone {
            cockpit.facts.preview = Some(reading);
        }
    }

    /// Keeps the answers of one `gh` lane round that are still their worktree's (R46): an answer
    /// asked under an older epoch, or for a branch its worktree is no longer listed on, is
    /// discarded on arrival. A gone lane's `Unknown — the GitHub lane stopped` stands.
    pub(super) fn on_github(&mut self, round: agentlemancer_core::github::GhRound) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        if runtime.cockpit.github_gone {
            return;
        }
        let facts = &mut runtime.cockpit.facts;
        // No tick observed yet: no answer can be its worktree's current one.
        let Some(epochs) = facts.epochs.as_ref() else {
            return;
        };
        let github = facts
            .github
            .get_or_insert_with(agentlemancer_core::github::GithubFacts::default);
        github.accept(round, &self.derived, epochs.map());
    }

    /// Tells the lanes what `frame` shows (design R40) — the preview lane
    /// ([`Self::reconcile_preview`]) and the `gh` lane ([`Self::reconcile_github`]) — with
    /// `authority`: a drawn frame may authorise and withdraw, a frame not (yet) drawn may only
    /// withdraw. Whatever woke the shell, each lane's thread is checked first (R34). `true` when a
    /// fact the frame draws changed here (a lane seen gone), so the frame is drawn again.
    pub(super) fn reconcile_lanes(
        &mut self,
        frame: &agentlemancer_ui::FrameLayout,
        authority: Authority,
    ) -> bool {
        let preview = self.reconcile_preview(frame, authority);
        let github = self.reconcile_github(frame, authority);
        let ledger = self.reconcile_ledger(authority);
        preview || github || ledger
    }

    /// The ledger half of [`Self::reconcile_lanes`] (ADR-0050): the Sessions the
    /// frame shows a ledger for — the open info overlay's subject first, whether Raised, Buried or
    /// Catalog-only, then the selected agent and the list's drawn agent rows, which an overlay does
    /// not take from the demand (ADR-0053), **not** filtered by this tick's Cards — are demanded
    /// whenever that set differs from the last one sent, and renewed on every accepted tick (a
    /// renewal for an entry that exists changes nothing in the book). A drawn frame may demand; a
    /// frame not yet drawn may only narrow the demand; a draw that failed sends nothing. On every
    /// accepted tick the book drops the entries of Sessions no longer listed and the lane forgets
    /// their cursors.
    ///
    /// A lane that has ended by any exit is never sent to again: every held reading is `Stale`,
    /// every unread entry `Failed(unreadable source)`, said once. A ledger failure touches nothing
    /// else: no Card, no state, no seen mark and no `state.json`. `true` when that changed what
    /// the frame draws.
    pub(super) fn reconcile_ledger(&mut self, authority: Authority) -> bool {
        use agentlemancer_core::ledger::{LaneCommand, LedgerBook, LedgerDemand, LedgerTarget};
        let wanted: Vec<LedgerTarget> = match authority {
            Authority::NotDrawn => Vec::new(),
            Authority::Drawn | Authority::Withdraw => {
                agentlemancer_ui::render::ledger_targets(&self.ui_view(), &self.ui)
                    .into_iter()
                    .filter(|target| crate::ledger_lane::commissioned(target.card.harness))
                    .collect()
            }
        };
        let now = elapsed_now(self.runtime.as_ref());
        let (derived, catalog) = (&self.derived, &self.catalog);
        let Some(runtime) = self.runtime.as_mut() else {
            return false;
        };
        let cockpit = &mut runtime.cockpit;
        let Some(lane) = &cockpit.ledger else {
            return false;
        };
        let mut gone = cockpit.ledger_gone || lane.is_finished();
        let book = cockpit.facts.ledger.get_or_insert_with(LedgerBook::new);
        let tick = cockpit.facts.accepted_at;
        let renew = authority == Authority::Drawn && tick != cockpit.ledger_renewed_at;
        if renew {
            // The Session is still listed when the Catalog names it or a Card exists: a Buried or
            // Dead Session stays listed.
            let dropped = book.retain_listed(|card| {
                derived.cards.iter().any(|c| c.id == *card) || catalog.lists(card)
            });
            if !gone {
                for card in dropped {
                    gone |= lane.send(LaneCommand::Forget(card)).is_err();
                }
            }
        }
        // A drawn frame demands what it shows; an undrawn one may only keep what was sent.
        let granted: Vec<LedgerTarget> = match authority {
            Authority::Drawn => wanted,
            Authority::Withdraw => wanted
                .into_iter()
                .filter(|target| {
                    cockpit
                        .ledger_sent
                        .as_ref()
                        .is_some_and(|sent| sent.iter().any(|s| s.card == target.card))
                })
                .collect(),
            Authority::NotDrawn => Vec::new(),
        };
        let changed = cockpit.ledger_sent.as_deref().unwrap_or(&[]) != granted.as_slice();
        let send = match authority {
            Authority::Drawn => changed || (renew && !granted.is_empty()),
            // Undrawn, `granted` is a subset of what was sent: only a narrowing is a change.
            Authority::Withdraw => changed,
            Authority::NotDrawn => false,
        };
        if renew {
            cockpit.ledger_renewed_at = tick;
        }
        if send {
            cockpit.ledger_request = cockpit.ledger_request.next();
            for target in &granted {
                book.demand(target.card.clone(), cockpit.ledger_request);
            }
            if !gone {
                let mut targets = granted.iter().cloned();
                let demand = LedgerDemand {
                    request: cockpit.ledger_request,
                    selected: targets.next(),
                    shown: targets.collect(),
                };
                gone |= lane.send(LaneCommand::Demand(demand)).is_err();
            }
            cockpit.ledger_sent = Some(granted);
        }
        if !gone || cockpit.ledger_gone {
            return false;
        }
        cockpit.ledger_gone = true;
        if let Some(at) = now {
            book.lane_lost(at);
        }
        self.note(ledger_stopped());
        true
    }

    /// Applies one ledger lane wake to the book exactly as the lane produced it
    /// (ADR-0050): an answer through Rule Li — its health transition, and only that, raises
    /// a notice — a heard change, a rebuild that began, or a watcher that cannot watch (said
    /// once). Nothing here touches a Card, a state, a seen mark or `tracking`.
    pub(super) fn on_ledger(&mut self, wake: agentlemancer_core::ledger_driver::LedgerWake) {
        use agentlemancer_core::ledger::{Installed, LedgerBook, Transition};
        use agentlemancer_core::ledger_driver::LedgerWake;
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        if runtime.cockpit.ledger_gone {
            return;
        }
        let cockpit = &mut runtime.cockpit;
        let book = cockpit.facts.ledger.get_or_insert_with(LedgerBook::new);
        let quiet = |card: &agentlemancer_core::domain::CardId| {
            let subject = match self.ui.overlay() {
                agentlemancer_ui::Overlay::Info {
                    subject:
                        agentlemancer_ui::InfoSubject::Card(id)
                        | agentlemancer_ui::InfoSubject::Finder(agentlemancer_ui::FinderPick::Session(id)),
                    ..
                } => Some(id),
                _ => None,
            };
            let selected = self.ui.selection().and_then(|selection| selection.card());
            is_quiet_ledger_card(
                card,
                (selected, subject),
                cockpit.ledger_sent.as_deref().unwrap_or(&[]),
            )
        };
        let notice = match wake {
            LedgerWake::Answer(answer) => {
                let card = answer.card.clone();
                let attended = !quiet(&card);
                // A failed answer is the lane boundary's `Reader` failure: the notice's words
                // follow its variant and whether repeating may help, never its text.
                let failure = answer.outcome.as_ref().err().map(|error| {
                    crate::ledger_lane::LaneError::reader(card.harness, error.clone())
                });
                match book.install(answer) {
                    Installed::Accepted(Some(Transition::Failed(reason))) => attended.then(|| {
                        ledger_failed(&self.derived, &card, Some((reason, failure.as_ref())))
                    }),
                    Installed::Accepted(Some(Transition::Recovered)) => {
                        attended.then(|| ledger_failed(&self.derived, &card, None))
                    }
                    Installed::Accepted(None) | Installed::Dropped(_) => None,
                }
            }
            LedgerWake::Dirty { card, at, epoch } => {
                book.dirty(&card, at, epoch);
                None
            }
            LedgerWake::Building { card, at } => {
                book.building(&card, at);
                None
            }
            LedgerWake::Progress {
                card,
                generation,
                read,
                total,
            } => {
                book.note_progress(
                    &card,
                    agentlemancer_core::ledger::ReadProgress {
                        generation,
                        read,
                        total,
                    },
                );
                None
            }
            LedgerWake::WatchUnavailable(detail) => {
                // Said once: the lane sends it once, and a standing notice is never repeated.
                if self
                    .standing
                    .iter()
                    .any(|notice| notice.summary == "ledger watcher unavailable")
                {
                    None
                } else {
                    Some(degradation(
                        NoticeScope::LedgerLane,
                        "ledger watcher unavailable",
                        &format!(
                            "the ledger sources cannot be watched, so a renewed demand reads them again: {}",
                            agentlemancer_core::domain::InertText::from_untrusted(&detail).as_str()
                        ),
                    ))
                }
            }
        };
        if let Some(notice) = notice {
            self.note(notice);
        }
    }

    /// The `gh` half of [`Self::reconcile_lanes`] (R15, R23, R40; Arc 17 R9): the PR planner
    /// names the branches of the worktree rows this frame draws and of the `PR:` line it draws,
    /// with their tips and epochs, and the lane hears an `Ask` whenever that **value** differs
    /// from the last one sent — so a commit or a moved remote-tracking ref reaches it with the
    /// drawn branch set unchanged.
    ///
    /// A lane that has ended by any exit, or that can no longer be sent to, is never sent to
    /// again: every asked branch reads `Unknown — the GitHub lane stopped`, and that is said once
    /// (R34). `true` when that changed what the frame draws.
    pub(super) fn reconcile_github(
        &mut self,
        frame: &agentlemancer_ui::FrameLayout,
        authority: Authority,
    ) -> bool {
        // A frame that did not reach the terminal draws no `PR:` line: the empty ask.
        let ask = match authority {
            Authority::NotDrawn => agentlemancer_core::github::GhAsk::default(),
            Authority::Drawn | Authority::Withdraw => {
                agentlemancer_ui::render::planned_pr_rows(&self.ui_view(), &self.ui, frame)
            }
        };
        let Some(runtime) = self.runtime.as_mut() else {
            return false;
        };
        let cockpit = &mut runtime.cockpit;
        let Some(lane) = &cockpit.github else {
            return false;
        };
        let mut gone = cockpit.github_gone || lane.is_finished();
        // Undrawn, only an empty ask (nothing is drawn to ask about) may be sent: a withdrawal.
        let may_send = match authority {
            Authority::Drawn => true,
            Authority::Withdraw | Authority::NotDrawn => ask.repos.is_empty(),
        };
        if !gone && may_send && cockpit.github_sent.as_ref() != Some(&ask) {
            if !lane.send(ask.clone()) {
                gone = true;
            }
            cockpit.github_sent = Some(ask.clone());
        }
        if !gone {
            return false;
        }
        let mut changed = false;
        for repo in &ask.repos {
            for branch in &repo.branches {
                let key = agentlemancer_core::github::AnswerKey {
                    crypt: repo.crypt.clone(),
                    chamber: branch.chamber.clone(),
                    branch: branch.branch.clone(),
                };
                let stopped = (
                    agentlemancer_core::github::PrAnswer::Unknown(
                        agentlemancer_core::github::GhUnknown::LaneStopped,
                    ),
                    branch.epoch,
                );
                let github = cockpit
                    .facts
                    .github
                    .get_or_insert_with(agentlemancer_core::github::GithubFacts::default);
                if github.answers.get(&key) != Some(&stopped) {
                    github.answers.insert(key, stopped);
                    changed = true;
                }
            }
        }
        if !cockpit.github_gone {
            cockpit.github_gone = true;
            self.note(github_stopped());
            changed = true;
        }
        changed
    }

    /// The preview half of [`Self::reconcile_lanes`]: from the frame's one geometry (through
    /// [`agentlemancer_ui::render::preview_target`]) the planner names the preview target, if any, and
    /// the lane hears only of a change — another target is a `Watch`, the same one a `Watch` only
    /// with a newer permit (an accepted tick, R30), none after some a `Stop`.
    ///
    /// First, whatever woke the shell, the lane's thread is checked (R34): a lane that has ended
    /// by any exit — or that can no longer be sent to — is never sent to again, the selected
    /// agent's preview reads `preview stopped — restart agentlemancer`, and that is said once. `true`
    /// when that notice was raised.
    pub(super) fn reconcile_preview(
        &mut self,
        frame: &agentlemancer_ui::FrameLayout,
        authority: Authority,
    ) -> bool {
        // A frame that did not reach the terminal shows nothing: no target at all.
        let target = match authority {
            Authority::NotDrawn => None,
            Authority::Drawn | Authority::Withdraw => {
                agentlemancer_ui::render::preview_target(&self.ui_view(), frame)
            }
        };
        let now = elapsed_now(self.runtime.as_ref());
        let Some(runtime) = self.runtime.as_mut() else {
            return false;
        };
        let cockpit = &mut runtime.cockpit;
        let Some(lane) = &cockpit.preview else {
            return false;
        };
        let mut gone = cockpit.preview_gone || lane.is_finished();
        if !gone {
            // Undrawn, a target is never granted or renewed: another target than the one sent
            // only withdraws the old one (`Stop`); the drawn frame then decides.
            let granted = match authority {
                Authority::Drawn => target.clone(),
                Authority::Withdraw => target.clone().filter(|target| {
                    cockpit
                        .sent
                        .as_ref()
                        .is_some_and(|sent| sent.identity() == target.identity())
                }),
                Authority::NotDrawn => None,
            };
            let command = match (&cockpit.sent, &granted) {
                (None, None) => None,
                (Some(_), None) => Some(PreviewCommand::Stop),
                (Some(sent), Some(target))
                    if sent.identity() == target.identity()
                        && (target.verified_at <= sent.verified_at
                            || authority != Authority::Drawn) =>
                {
                    None
                }
                (Some(_) | None, Some(target)) => Some(PreviewCommand::Watch(target.clone())),
            };
            if let Some(command) = command {
                if !lane.send(command) {
                    gone = true;
                }
                let renamed = matches!(
                    (&cockpit.sent, &target),
                    (Some(sent), Some(target)) if sent.identity() != target.identity()
                );
                if renamed {
                    cockpit.facts.preview = None;
                }
                cockpit.sent.clone_from(&granted);
            }
        }
        if !gone {
            return false;
        }
        if let Some(target) = &target {
            cockpit.facts.preview = Some(agentlemancer_core::preview::PreviewReading::Failed {
                card: target.card.clone(),
                pane: target.pane.pane(),
                at: now.unwrap_or(target.verified_at),
                why: agentlemancer_core::preview::PreviewFailure::LaneStopped,
            });
            cockpit.sent = Some(target.clone());
        }
        if !cockpit.preview_gone {
            cockpit.preview_gone = true;
            self.note(preview_stopped());
            return true;
        }
        false
    }

    /// After a wake, before its frame is drawn: lays out the current state's frame at `size`
    /// (design R22) and lets the lanes **withdraw** what that frame no longer shows (R40) — a
    /// preview `Stop`, an empty PR ask — and observes a lane that has ended (R34). It grants
    /// nothing: a new permit comes only from the frame actually drawn
    /// ([`Self::draw_then_reconcile`]), which the run loop does after every wake.
    pub(super) fn plan_lanes(&mut self, size: (u16, u16)) {
        let frame = agentlemancer_ui::render::frame_at(&self.ui_view(), &self.ui, size.0, size.1);
        self.reconcile_lanes(&frame, Authority::Withdraw);
    }
}
