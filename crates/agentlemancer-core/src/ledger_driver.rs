//! The lane's decisions (ADR-0050): which read, which wake — with no thread, channel,
//! watcher or clock of its own, so the one thing that decides what the [`LedgerBook`] is told is
//! exercised by three callers: the shell's lane thread, the core regression tests with a scripted
//! reader that can be held inside `read`, and the desk instrument, which drives it in-process
//! over the real Claude reader.
//!
//! **Every state transition of an entry has an invalidation and a delivered acknowledgement**
//! (ADR-0050): a rebuild over an unchanged transcript turns `Read` into `Stale`, and the
//! identical settling answer — same reading, same epoch — must still reach the book. That is
//! [`AnswerGate::admit`]'s `owed`.
//!
//! [`LedgerBook`]: crate::ledger::LedgerBook

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::{CardId, HarnessKind};
use crate::ledger::{
    LaneCommand, LaneEpoch, LaneStep, LedgerAnswer, LedgerReading, LedgerSchedule,
    SourceGeneration, StepOutcome, Validity,
};
use crate::ports::{
    LEDGER_CHUNK_BYTES, LedgerReadError, LedgerReaderSet, LedgerRequest, LedgerStep,
    LedgerWatchPlan, ReadBudget, Retry,
};
use crate::tick_schedule::ElapsedMillis;

/// What the lane tells the shell. `Answer`, `Dirty` and `Building` are produced by the driver;
/// `WatchUnavailable` only by the shell's watcher.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "The shell boxes the whole wake (`Wake::Ledger`); this enum lives in short batches only."
)]
pub enum LedgerWake {
    /// A settled read.
    Answer(LedgerAnswer),
    /// The lane heard (or inferred) a change to the Card's sources. `epoch` is the lane's count
    /// of changes heard, this one included: it raises the entry's floor.
    Dirty {
        /// The Card whose source changed.
        card: CardId,
        /// When.
        at: ElapsedMillis,
        /// The lane's epoch after this change.
        epoch: LaneEpoch,
    },
    /// A rebuild began under a held reading (the cycle's first `InProgress`): the held reading is
    /// `last read` at once; no epoch advances.
    Building {
        /// The Card being re-proved.
        card: CardId,
        /// When.
        at: ElapsedMillis,
    },
    /// A first read of the Card is under way: the numbers its last chunk reported (I29). Sent at
    /// most once per read step, from numbers the step returned; nothing is read for it.
    Progress {
        /// The Card being read for the first time.
        card: CardId,
        /// The generation being built.
        generation: SourceGeneration,
        /// Bytes consumed so far in the file being read.
        read: u64,
        /// Bytes that file has now, or `None` when the reader has no byte size.
        total: Option<u64>,
    },
    /// The watcher cannot watch; the detail is foreign text.
    WatchUnavailable(String),
}

/// What was last sent for a Card.
#[derive(Debug)]
struct Sent {
    outcome: Result<LedgerReading, LedgerReadError>,
    epoch: LaneEpoch,
    /// A `Building` was sent since the last answer.
    owed: bool,
    /// An `Ok` reading was sent at some point since the Card was last forgotten.
    ever_ok: bool,
}

/// What the book has been told about each Card, and the one rule that decides whether a settled
/// read must be sent. Per Card: the last outcome sent (`Ok` reading or `Err`), the epoch it was
/// stamped at, and `owed` — a `Building` was sent since the last answer.
#[derive(Debug, Default)]
pub struct AnswerGate {
    sent: BTreeMap<CardId, Sent>,
}

impl AnswerGate {
    /// An empty gate: nothing was ever sent.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A cycle settled with `outcome`, begun under `validity`. **Sent (`true`) when anything may
    /// still be waiting for it**: nothing was ever sent for the Card; or the outcome differs from
    /// the last sent (an `Ok` reading unlike it, an `Err` unlike it, or one kind after the other);
    /// or `validity.epoch` is above the epoch of the last sent (a heard change is acknowledged by
    /// an answer begun after it, even with identical totals); or **`owed`** (a `Building` was sent
    /// and nothing has acknowledged it — identical reading, identical epoch included). Sending
    /// records the outcome and epoch and clears `owed`. A read that proves nothing to anyone is
    /// `false` and changes nothing.
    pub fn admit(
        &mut self,
        card: &CardId,
        validity: Validity,
        outcome: Result<&LedgerReading, &LedgerReadError>,
    ) -> bool {
        let send = self.sent.get(card).is_none_or(|sent| {
            let same = match (&sent.outcome, outcome) {
                (Ok(held), Ok(now)) => held == now,
                (Err(held), Err(now)) => held == now,
                _ => false,
            };
            !same || validity.epoch > sent.epoch || sent.owed
        });
        if send {
            let ever_ok = outcome.is_ok() || self.sent.get(card).is_some_and(|sent| sent.ever_ok);
            self.sent.insert(
                card.clone(),
                Sent {
                    outcome: match outcome {
                        Ok(reading) => Ok(reading.clone()),
                        Err(error) => Err(error.clone()),
                    },
                    epoch: validity.epoch,
                    owed: false,
                    ever_ok,
                },
            );
        }
        send
    }

    /// A read of the Card returned `InProgress`. `true` — the lane sends `Building` — when the last
    /// sent was an `Ok` reading (the book may hold one as `Read`) **and nothing is already owed**
    /// (a second chunk, or a restarted cycle over an entry that is already `Stale`, tells the book
    /// nothing new); it sets `owed`. After an `Err`, or with nothing sent, `false`.
    pub fn building(&mut self, card: &CardId) -> bool {
        match self.sent.get_mut(card) {
            Some(sent) if sent.outcome.is_ok() && !sent.owed => {
                sent.owed = true;
                true
            }
            _ => false,
        }
    }

    /// Whether no `Ok` reading was ever sent for the Card since it was last forgotten (nothing
    /// sent, or only `Err`s): its next read is a first read, which has nothing to show yet. A
    /// refresh that fails after a success does not make the next read a first read again
    /// (ADR-0054).
    #[must_use]
    pub fn first_read(&self, card: &CardId) -> bool {
        self.sent.get(card).is_none_or(|sent| !sent.ever_ok)
    }

    /// The Card left the Catalog and the Cards: drops its record (the book dropped its entry).
    pub fn forget(&mut self, card: &CardId) {
        self.sent.remove(card);
    }

    /// Whether a `Building` was sent for the Card that no answer has acknowledged.
    #[must_use]
    pub fn owes(&self, card: &CardId) -> bool {
        self.sent.get(card).is_some_and(|sent| sent.owed)
    }
}

/// What the lane has to wait for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Nothing is due: block for the next command.
    Blocked,
    /// Nothing is due before this instant.
    Until(ElapsedMillis),
    /// The lane was asked to end.
    Exit,
}

/// What one [`LedgerDriver::step`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Driven {
    /// One read was made; decide again.
    Read,
    /// Nothing to read.
    Idle(Idle),
}

/// The most passes a Card's reading is withheld for because its watch plan grew during the pass
/// (Rule Ar, ADR-0050): a plan that moves in the pass after that too ends the cycle as a
/// retriable failure rather than as a reading.
pub const MAX_REARMS: u8 = 2;

/// Whether two watch plans name the same directories, sources and containers, as sets (the readers
/// sort only some of the three, so order and duplicates are not a difference).
#[must_use]
pub fn same_plan(a: &LedgerWatchPlan, b: &LedgerWatchPlan) -> bool {
    fn set(paths: &[std::path::PathBuf]) -> BTreeSet<&std::path::PathBuf> {
        paths.iter().collect()
    }
    set(&a.dirs) == set(&b.dirs)
        && set(&a.sources) == set(&b.sources)
        && set(&a.containers) == set(&b.containers)
}

/// Rule Ar's per-Card record: a plan grew during the cycle's reads since its last publication, and
/// how many `Complete`s were withheld for it.
#[derive(Debug, Default, Clone, Copy)]
struct Discovery {
    discovered: bool,
    rearms: u8,
}

/// [`LedgerSchedule`] and an [`AnswerGate`]: everything the lane decides.
#[derive(Debug, Default)]
pub struct LedgerDriver {
    schedule: LedgerSchedule,
    gate: AnswerGate,
    discovery: BTreeMap<CardId, Discovery>,
}

impl LedgerDriver {
    /// A driver with nothing demanded.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one command at `now`: [`LedgerSchedule::on_command`]; a `Dirty` pushes
    /// [`LedgerWake::Dirty`]; `Forget` also drops the gate's record.
    pub fn command(
        &mut self,
        command: LaneCommand,
        now: ElapsedMillis,
        wakes: &mut Vec<LedgerWake>,
    ) {
        let forgotten = match &command {
            LaneCommand::Forget(card) => Some(card.clone()),
            _ => None,
        };
        if let Some(heard) = self.schedule.on_command(command) {
            wakes.push(LedgerWake::Dirty {
                card: heard.card,
                at: now,
                epoch: heard.epoch,
            });
        }
        if let Some(card) = forgotten {
            self.gate.forget(&card);
            self.discovery.remove(&card);
        }
    }

    /// One decision, at most one read. `schedule.next(clock())` → `Exit`/`Idle`/`WaitUntil(t)`
    /// return [`Driven::Idle`]; a `Read` → the target's reader is `readers.reader_for(harness)`
    /// (none: the read is recorded as a terminal failure and **no wake is sent** — the shell never
    /// demands an uncommissioned Harness, so no answer is invented); if `restart`,
    /// `reader.forget` first (a cold start);
    /// `arm(harness, &request, reader.watch_plan(&request))` (the shell arms its watch **before** the
    /// bytes it covers are read: a change after the arming is heard, one before it is in the
    /// read — no gap); then one `reader.read`, `schedule.finished`, and:
    ///
    /// - `Complete` → the gate decides whether an `Answer` is sent — **Rule Ar**: after every `Ok`
    ///   read the driver asks `watch_plan` again and arms a plan that grew (a fork's ancestor is
    ///   named by the bytes just read) at once; a `Complete` of a pass in which a plan grew is
    ///   withheld (an `InProgress`: those bytes were read before they were armed) and the next
    ///   pass, armed with them, proves them again; the third withheld in a row is a retriable
    ///   `Unreadable` ([`MAX_REARMS`]);
    /// - `InProgress` → the gate decides whether a `Building` is sent;
    /// - `Err(e)` → `StepOutcome::Failed(e.retry())`; the gate decides whether an `Answer`
    ///   carrying the error is sent.
    ///
    /// `validity` is the **cycle's** stamp (Rule Lc): the same for every read of one cycle. An
    /// answer stamped before a change heard meanwhile is still sent: the book drops it.
    #[expect(
        clippy::too_many_lines,
        reason = "one read's whole settlement: discovery, progress, the gate"
    )]
    pub fn step(
        &mut self,
        readers: &mut dyn LedgerReaderSet,
        clock: &mut dyn FnMut() -> ElapsedMillis,
        arm: &mut dyn FnMut(HarnessKind, &LedgerRequest, LedgerWatchPlan),
        wakes: &mut Vec<LedgerWake>,
    ) -> Driven {
        let now = clock();
        let (target, validity, restart) = match self.schedule.next(now) {
            LaneStep::Exit => return Driven::Idle(Idle::Exit),
            LaneStep::Idle => return Driven::Idle(Idle::Blocked),
            LaneStep::WaitUntil(at) => return Driven::Idle(Idle::Until(at)),
            LaneStep::Read {
                target,
                validity,
                restart,
            } => (target, validity, restart),
        };
        let harness = target.card.harness;
        let Some(reader) = readers.reader_for(harness) else {
            let at = clock();
            self.schedule
                .finished(&target.card, StepOutcome::Failed(Retry::Terminal), at);
            return Driven::Read;
        };
        if restart {
            reader.forget(&target.card.session);
            self.discovery.remove(&target.card);
        }
        let request = LedgerRequest {
            session: target.card.session.clone(),
            folder: target.folder,
            budget: ReadBudget::new(LEDGER_CHUNK_BYTES),
        };
        let armed = reader.watch_plan(&request);
        arm(harness, &request, armed.clone());
        let result = reader.read(&request);
        // Rule Ar: a source found during the read is armed before anything else is read or sent.
        let grew = if result.is_ok() {
            let after = reader.watch_plan(&request);
            let grew = !same_plan(&armed, &after);
            if grew {
                arm(harness, &request, after);
            }
            grew
        } else {
            false
        };
        let at = clock();
        let card = target.card;
        let record = self.discovery.entry(card.clone()).or_default();
        record.discovered |= grew;
        // What the read settles as, Rule Ar applied: a reading, a failure, or — a chunk, or the
        // `Complete` of a pass whose plan grew, whose bytes were read before they were armed —
        // progress toward the next pass.
        let held = *record;
        let settled: Result<Option<LedgerReading>, LedgerReadError> = match result {
            Ok(LedgerStep::Complete { reading, .. }) if !held.discovered => Ok(Some(*reading)),
            Ok(LedgerStep::Complete { .. }) if held.rearms < MAX_REARMS => {
                *record = Discovery {
                    discovered: false,
                    rearms: held.rearms + 1,
                };
                Ok(None)
            }
            // A plan that moved in three passes in a row never settled: never a reading.
            Ok(LedgerStep::Complete { .. }) => Err(LedgerReadError::Unreadable {
                retry: Retry::Retriable,
            }),
            Ok(LedgerStep::InProgress {
                generation,
                read,
                total,
                ..
            }) => {
                if self.gate.first_read(&card) {
                    wakes.push(LedgerWake::Progress {
                        card: card.clone(),
                        generation,
                        read,
                        total,
                    });
                }
                Ok(None)
            }
            Err(error) => Err(error),
        };
        match settled {
            Ok(None) => {
                self.schedule.finished(&card, StepOutcome::InProgress, at);
                if self.gate.building(&card) {
                    wakes.push(LedgerWake::Building { card, at });
                }
            }
            Ok(Some(reading)) => {
                self.discovery.remove(&card);
                self.schedule.finished(&card, StepOutcome::Complete, at);
                if self.gate.admit(&card, validity, Ok(&reading)) {
                    wakes.push(LedgerWake::Answer(LedgerAnswer {
                        card,
                        validity,
                        at,
                        outcome: Ok(reading),
                    }));
                }
            }
            Err(error) => {
                self.discovery.remove(&card);
                self.schedule
                    .finished(&card, StepOutcome::Failed(error.retry()), at);
                if self.gate.admit(&card, validity, Err(&error)) {
                    wakes.push(LedgerWake::Answer(LedgerAnswer {
                        card,
                        validity,
                        at,
                        outcome: Err(error),
                    }));
                }
            }
        }
        Driven::Read
    }

    /// The gate, read-only: the tests and the desk instrument ask `owes(card)`.
    #[must_use]
    pub const fn gate(&self) -> &AnswerGate {
        &self.gate
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test's failed `expect` is its failure, named by its message"
    )]

    use std::path::PathBuf;

    use super::*;
    use crate::domain::SessionId;
    use crate::ledger::{LaneCommand, LedgerDemand, LedgerRequestId, LedgerTarget};
    use crate::ports::LedgerReaders;

    #[test]
    fn a_target_with_no_reader_is_a_terminal_failure_and_sends_no_wake() {
        let card = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("s1".to_owned()),
        };
        let mut driver = LedgerDriver::new();
        let mut wakes = Vec::new();
        driver.command(
            LaneCommand::Demand(LedgerDemand {
                request: LedgerRequestId::new(1),
                selected: Some(LedgerTarget {
                    card: card.clone(),
                    folder: PathBuf::from("/w"),
                }),
                shown: Vec::new(),
            }),
            ElapsedMillis::new(0),
            &mut wakes,
        );
        let mut readers = LedgerReaders::new(Vec::new()).expect("an empty set");
        let mut armed = 0;
        let mut now = 0;
        let outcome = driver.step(
            &mut readers,
            &mut || {
                now += 1;
                ElapsedMillis::new(now)
            },
            &mut |_, _, _| armed += 1,
            &mut wakes,
        );
        assert_eq!(outcome, Driven::Read, "the decision was taken");
        assert!(
            wakes.is_empty(),
            "no answer is invented for an uncommissioned Harness"
        );
        assert_eq!(armed, 0, "nothing is watched for it");
    }

    #[test]
    fn a_failed_refresh_does_not_make_the_next_read_a_first_read_again() {
        use crate::ledger::{Coverage, LedgerFacts};
        let card = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        };
        let reading = LedgerReading {
            generation: SourceGeneration::new(1),
            coverage: Coverage {
                bytes: 1,
                lines: 1,
                files: 1,
            },
            prices: None,
            facts: LedgerFacts::pending(),
            timing: crate::ledger::TimingEvidence::default(),
            timing_revision: 0,
        };
        let failure = LedgerReadError::Malformed { line: 3 };
        let at = |epoch: u64| Validity {
            request: LedgerRequestId::new(1),
            epoch: LaneEpoch::new(epoch),
        };
        let mut gate = AnswerGate::new();
        assert!(gate.first_read(&card), "nothing sent: a first read");
        // A first read that fails is still a first read: nothing was ever held.
        assert!(gate.admit(&card, at(0), Err(&failure)));
        assert!(gate.first_read(&card), "a failure holds nothing");
        assert!(gate.admit(&card, at(1), Ok(&reading)));
        assert!(
            !gate.first_read(&card),
            "a held reading ends the first read"
        );
        // The book keeps the last read through a failed refresh (ADR-0054): so does the gate.
        assert!(gate.admit(&card, at(2), Err(&failure)));
        assert!(
            !gate.first_read(&card),
            "a refresh that failed after a success is not a first read"
        );
        gate.forget(&card);
        assert!(gate.first_read(&card), "a forgotten Card starts over");
    }
}
