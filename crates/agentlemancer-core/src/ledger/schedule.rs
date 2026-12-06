//! The lane's schedule (ADR-0050): which Card is read next, when, and under which
//! [`Validity`]. Pure, with time as data; the thread that runs it lives in the shell.
//!
//! **Rule Lc — a cycle is validated by when it began.** A *cycle* is the run of one Card's reads
//! from its first read after a settled one (a `Complete`, a `Failed`, or none yet) to the read that
//! settles it. Every read of a cycle carries the [`Validity`] stamped at its **first** read, so a
//! change heard after the cycle began drops the cycle's settling answer in the book (the bytes the
//! first chunks consumed were never proved against it) and the Card, dirtied since its cycle began,
//! is read again after [`REFRESH_MIN`] with no further event. A cycle abandoned undemanded (its
//! watch went with the demand, so a change may be unheard) restarts cold.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use super::{LaneEpoch, LedgerRequestId, Validity};
use crate::domain::CardId;
use crate::ports::Retry;
use crate::tick_schedule::ElapsedMillis;

/// The least time between the starts of two reads of one Card that are not part of one cycle: a
/// burst of appends is one refresh per interval (each refresh proves a bounded tail of what was consumed, Rule Jb).
pub const REFRESH_MIN: ElapsedMillis = ElapsedMillis::new(250);

/// One Card and the folder its Session was started in (the transcript's project directory is
/// derived from it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerTarget {
    /// The Card.
    pub card: CardId,
    /// The Session's folder.
    pub folder: PathBuf,
}

/// One demand: what the shell wants read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerDemand {
    /// This demand's id.
    pub request: LedgerRequestId,
    /// The first target: the open `I`'s subject, else the list's selected agent (`ADR-0053`: the
    /// overlay's own subject first, `ADR-0050` Rule 2).
    pub selected: Option<LedgerTarget>,
    /// The rest, in order: the list's selected agent when `I` shows another Card (Raised, Buried or
    /// Catalog-only), then — only in the immersive mode at band M or wider, **whatever overlay is
    /// open** — the agent rows the list last drew, top to bottom (`ADR-0050` Rule 2 as `ADR-0052`
    /// amends it, I24, and `ADR-0053`, I28).
    pub shown: Vec<LedgerTarget>,
}

/// What the shell and the watcher tell the lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneCommand {
    /// What is wanted now; every renewal is a new demand.
    Demand(LedgerDemand),
    /// The lane heard a change to the Card's sources (`topology`: a folder or file appeared,
    /// vanished or was renamed, so the watch plan is stale).
    Dirty {
        /// The Card whose source changed.
        card: CardId,
        /// Whether the set of places a source can be changed.
        topology: bool,
    },
    /// The Card's Session is no longer listed.
    Forget(CardId),
    /// Whether a watcher is running; without one every renewed demand re-reads.
    Watching(bool),
    /// End the lane after the read in flight.
    Shutdown,
}

/// What a `Dirty` command made the schedule do: the epoch it advanced to, for the wake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    /// The Card.
    pub card: CardId,
    /// The lane's epoch after this change.
    pub epoch: LaneEpoch,
}

/// The next thing the lane does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneStep {
    /// One read of one Card. `validity` is the **cycle's** stamp (Rule Lc). `restart`: the Card's
    /// previous cycle was abandoned undemanded — the driver calls `reader.forget` first.
    Read {
        /// The Card and its folder.
        target: LedgerTarget,
        /// The stamp of the cycle this read belongs to.
        validity: Validity,
        /// Whether to discard the Card's cursors first.
        restart: bool,
    },
    /// Nothing is due before this instant.
    WaitUntil(ElapsedMillis),
    /// Nothing is due.
    Idle,
    /// The lane was asked to end.
    Exit,
}

/// How a read ended, for the schedule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepOutcome {
    /// The cycle settled with a reading.
    Complete,
    /// The cycle is under way.
    InProgress,
    /// The cycle settled with an error.
    Failed(Retry),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// A cycle is open or abandoned: due at once.
    Now,
    /// Due, but not before `REFRESH_MIN` after the last read began.
    Gated,
}

/// One Card's place in the schedule. The flags are independent facts about it (a change heard, a
/// cycle abandoned, a demand renewed, a return after an absence, being in the current demand), each
/// deciding a different due-ness, so they are not one state.
#[derive(Debug, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts about one Card, each deciding a different due-ness"
)]
struct CardPlan {
    folder: PathBuf,
    newest_request: Option<LedgerRequestId>,
    last_read_start: Option<ElapsedMillis>,
    last: Option<StepOutcome>,
    /// The stamp of the open cycle.
    cycle: Option<Validity>,
    /// A change was heard since the cycle (or the last read) began.
    dirtied: bool,
    /// The cycle was left undemanded: its next read restarts cold.
    abandoned: bool,
    /// The Card was not in the previous demand and is in this one.
    reappeared: bool,
    /// A demand naming the Card arrived since its last read began.
    renewed: bool,
    /// Whether the previous demand named the Card.
    named: bool,
}

/// Rule Ls: which Card is read next.
#[derive(Debug, Default)]
pub struct LedgerSchedule {
    cards: BTreeMap<CardId, CardPlan>,
    /// The current demand's Cards: the selected first, then the shown, deduplicated.
    order: Vec<CardId>,
    epoch: LaneEpoch,
    watching_off: bool,
    shutdown: bool,
}

impl LedgerSchedule {
    /// An empty schedule at epoch zero, a watcher assumed.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `Dirty` advances the lane epoch by one, sets the Card's dirtied flag and answers the new
    /// epoch; every other command answers `None`. A `Demand` that no longer names a Card with an
    /// open cycle marks that cycle abandoned; `Forget` clears the Card.
    pub fn on_command(&mut self, command: LaneCommand) -> Option<Heard> {
        match command {
            LaneCommand::Demand(demand) => {
                self.demand(&demand);
                None
            }
            LaneCommand::Dirty { card, .. } => {
                self.epoch = LaneEpoch::new(self.epoch.get().saturating_add(1));
                if let Some(plan) = self.cards.get_mut(&card) {
                    plan.dirtied = true;
                }
                Some(Heard {
                    card,
                    epoch: self.epoch,
                })
            }
            LaneCommand::Forget(card) => {
                self.cards.remove(&card);
                self.order.retain(|c| *c != card);
                None
            }
            LaneCommand::Watching(watching) => {
                self.watching_off = !watching;
                None
            }
            LaneCommand::Shutdown => {
                self.shutdown = true;
                None
            }
        }
    }

    fn demand(&mut self, demand: &LedgerDemand) {
        let targets: Vec<&LedgerTarget> = demand.selected.iter().chain(&demand.shown).collect();
        let ids: BTreeSet<&CardId> = targets.iter().map(|t| &t.card).collect();
        for (card, plan) in &mut self.cards {
            if !ids.contains(card) {
                if plan.cycle.is_some() && plan.named {
                    plan.abandoned = true;
                }
                plan.named = false;
            }
        }
        self.order.clear();
        for target in targets {
            if self.order.contains(&target.card) {
                continue;
            }
            self.order.push(target.card.clone());
            let plan = self.cards.entry(target.card.clone()).or_default();
            if !plan.named && plan.last_read_start.is_some() {
                plan.reappeared = true;
            }
            plan.named = true;
            plan.folder.clone_from(&target.folder);
            plan.newest_request = Some(demand.request);
            plan.renewed = true;
        }
    }

    /// Rule Ls: `Exit` after `Shutdown`. Else the selected target when due, then the shown targets
    /// in order; due = never read, demanded again after being absent from the previous demand
    /// (its source went unwatched meanwhile), dirtied since its cycle began, a cycle still
    /// `InProgress`, a `Retriable` failure under a renewed demand, or — only while
    /// `Watching(false)` — any renewed demand. A `Terminal` failure is due only when dirtied or
    /// demanded again. A restart and a cycle in progress are due at once; the rest only at or
    /// after [`REFRESH_MIN`] since the Card's last read began — otherwise `WaitUntil(that
    /// instant)` when nothing else is due. Nothing due → `Idle`.
    ///
    /// **Rule Lc**: the first `Read` of a cycle stamps `Validity { request: the newest request
    /// drained for the Card, epoch: the lane epoch now }` and clears the Card's dirtied flag;
    /// every later read of the same cycle returns that same stamp.
    pub fn next(&mut self, now: ElapsedMillis) -> LaneStep {
        if self.shutdown {
            return LaneStep::Exit;
        }
        let mut wait: Option<ElapsedMillis> = None;
        let mut chosen: Option<CardId> = None;
        for card in &self.order {
            let Some(plan) = self.cards.get(card) else {
                continue;
            };
            match self.due(plan) {
                None => {}
                Some(Why::Now) => {
                    chosen = Some(card.clone());
                    break;
                }
                Some(Why::Gated) => {
                    let at = plan.last_read_start.map_or(now, |start| {
                        ElapsedMillis::new(start.as_u64().saturating_add(REFRESH_MIN.as_u64()))
                    });
                    if at <= now {
                        chosen = Some(card.clone());
                        break;
                    }
                    wait = Some(wait.map_or(at, |w| w.min(at)));
                }
            }
        }
        let Some(card) = chosen else {
            return wait.map_or(LaneStep::Idle, LaneStep::WaitUntil);
        };
        let epoch = self.epoch;
        let Some(plan) = self.cards.get_mut(&card) else {
            return LaneStep::Idle;
        };
        let restart = plan.abandoned;
        if restart {
            plan.abandoned = false;
            plan.cycle = None;
        }
        let first = plan.cycle.is_none();
        let validity = *plan.cycle.get_or_insert_with(|| Validity {
            request: plan.newest_request.unwrap_or(LedgerRequestId::new(0)),
            epoch,
        });
        if first {
            // The first read of a cycle: the changes it is stamped after are acknowledged by it.
            plan.dirtied = false;
        }
        plan.renewed = false;
        plan.reappeared = false;
        plan.last_read_start = Some(now);
        LaneStep::Read {
            target: LedgerTarget {
                card,
                folder: plan.folder.clone(),
            },
            validity,
            restart,
        }
    }

    fn due(&self, plan: &CardPlan) -> Option<Why> {
        if plan.abandoned || plan.last == Some(StepOutcome::InProgress) {
            return Some(Why::Now);
        }
        let Some(last) = plan.last else {
            return Some(Why::Now);
        };
        let wanted = plan.dirtied
            || plan.reappeared
            || match last {
                StepOutcome::Complete => plan.renewed && self.watching_off,
                StepOutcome::Failed(Retry::Retriable) => plan.renewed,
                StepOutcome::Failed(Retry::Terminal) => false,
                StepOutcome::InProgress => true,
            };
        wanted.then_some(Why::Gated)
    }

    /// `Complete` and `Failed` settle the cycle; `InProgress` keeps it open (the next read of the
    /// Card is due at once and carries the same stamp).
    pub fn finished(&mut self, card: &CardId, outcome: StepOutcome, _now: ElapsedMillis) {
        let Some(plan) = self.cards.get_mut(card) else {
            return;
        };
        plan.last = Some(outcome);
        if outcome != StepOutcome::InProgress {
            plan.cycle = None;
        }
    }

    /// The lane epoch (the driver stamps nothing else with it).
    #[must_use]
    pub const fn epoch(&self) -> LaneEpoch {
        self.epoch
    }
}
