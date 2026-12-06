//! The per-Card event history the four timing stats read beside the native sources (ADR-0049's
//! slice-2 addendum, ADR-0050's timing composition).
//!
//! [`TimingInputs`] owns, per Card, the Session's whole hook-event history as the composition reads
//! it: the events **sorted by their whole delivery key** (never appended — a pid-inverted line
//! delivered in a later chunk sorts before an earlier-delivered one of its run), the skipped lines
//! as a set, the count of lost generations and an incarnation number. A step that finds a file
//! replaced or truncated replaces the whole history and replays the Session from zero, so an
//! incremental history always equals the cold read of the same files.
//!
//! [`TimedReader`] wraps a Harness's reader for the ledger lane: the native step is the reader's;
//! when it completes, the history is advanced to its end (bounded steps, charged to
//! `content_bytes`) and the four stats are composed into the reading. A change heard only in the
//! event files recomposes from the kept native evidence — no native read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::LedgerReading;
use agentlemancer_core::ledger::timing::{
    DeliveryKey, HistoryGaps, TimingEvent, TimingEventKind, TimingFacts, TimingHistory, compose,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use agentlemancer_event_log::{DeliveredEvent, EventLog, EventLogError, SessionCursor};

/// One Card's history.
#[derive(Debug, Default)]
struct History {
    cursor: SessionCursor,
    /// Strictly ascending by [`DeliveryKey`].
    events: Vec<TimingEvent>,
    skipped: BTreeSet<(u64, u64)>,
    lost_generations: u64,
    incarnation: u64,
    complete: bool,
}

/// What one [`TimingInputs::advance`] step did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Advance {
    /// The history reaches the end of every event file.
    pub(crate) complete: bool,
    /// A file was replaced or truncated: the history was voided and the next steps replay it.
    pub(crate) restarted: bool,
    /// Content bytes read.
    pub(crate) bytes: u64,
}

/// The event histories of every Card the lane holds.
#[derive(Debug)]
pub(crate) struct TimingInputs {
    log: EventLog,
    sessions: BTreeMap<CardId, History>,
}

/// An event as the composition reads it (core never sees the wire event).
fn normalise(delivered: &DeliveredEvent) -> TimingEvent {
    let (generation, run_head, pid_offset, line) = delivered.order_key();
    let event = &delivered.event;
    let kind = match HarnessKind::from_wire(&event.program) {
        Some(HarnessKind::ClaudeCode) => match event.kind.as_str() {
            "PostToolUse" | "PostToolUseFailure" => TimingEventKind::ToolEnded {
                tool_use_id: event.tool_use_id.clone(),
                duration_ms: event.duration_ms,
                agent_id: event.agent_id.clone(),
            },
            _ => TimingEventKind::Other,
        },
        Some(HarnessKind::Opencode) => match event.kind.as_str() {
            "permission.asked" | "question.asked" => TimingEventKind::WaitOpened,
            _ => TimingEventKind::WaitClosed,
        },
        Some(HarnessKind::Omp) | None => TimingEventKind::Other,
    };
    TimingEvent {
        key: DeliveryKey {
            generation,
            run_head,
            pid_offset,
            line,
        },
        at: event.at,
        kind,
    }
}

impl TimingInputs {
    /// Histories read from the event files under `root` (nothing is created).
    pub(crate) fn new(root: PathBuf) -> Self {
        Self {
            log: EventLog::existing(root),
            sessions: BTreeMap::new(),
        }
    }

    /// One bounded step of `card`'s history: delivers each event at its sorted place (a duplicate
    /// is dropped), unions the skipped lines, takes the lost-generation count — or, on a
    /// `restarted` step, replaces the whole history with the cold one.
    ///
    /// omp's lines are not read for timing: its history is complete as it stands.
    ///
    /// # Errors
    ///
    /// The event log's own error (an unlistable root, an unreadable file).
    pub(crate) fn advance(&mut self, card: &CardId, budget: u64) -> Result<Advance, EventLogError> {
        let history = self.sessions.entry(card.clone()).or_default();
        if card.harness == HarnessKind::Omp {
            history.complete = true;
            return Ok(Advance {
                complete: true,
                restarted: false,
                bytes: 0,
            });
        }
        let read = self.log.read_session(
            card.harness.wire_name(),
            &card.session,
            &history.cursor,
            budget,
        )?;
        if read.restarted {
            let incarnation = history.incarnation + 1;
            *history = History {
                cursor: read.cursor,
                lost_generations: read.lost_generations,
                incarnation,
                ..History::default()
            };
            return Ok(Advance {
                complete: false,
                restarted: true,
                bytes: read.bytes,
            });
        }
        for delivered in &read.events {
            let event = normalise(delivered);
            if let Err(place) = history
                .events
                .binary_search_by(|held| held.key.cmp(&event.key))
            {
                history.events.insert(place, event);
            }
        }
        history.skipped.extend(read.skipped.iter().copied());
        history.lost_generations = read.lost_generations;
        history.cursor = read.cursor;
        history.complete = read.complete;
        Ok(Advance {
            complete: read.complete,
            restarted: false,
            bytes: read.bytes,
        })
    }

    /// What the history of `card` did not or could not cover.
    pub(crate) fn gaps(&self, card: &CardId) -> HistoryGaps {
        self.sessions
            .get(card)
            .map_or_else(HistoryGaps::default, |history| HistoryGaps {
                skipped_lines: history.skipped.len() as u64,
                missing_generations: history.lost_generations,
            })
    }

    /// The four stats of `reading`'s native evidence and `card`'s history. Meaningful only over a
    /// complete history ([`Advance::complete`]).
    pub(crate) fn compose(&self, card: &CardId, reading: &LedgerReading) -> TimingFacts {
        let events: &[TimingEvent] = self
            .sessions
            .get(card)
            .map_or(&[], |history| history.events.as_slice());
        compose(
            &reading.timing,
            &TimingHistory {
                events,
                gaps: self.gaps(card),
            },
            card.harness,
        )
    }

    /// Releases `card`'s history.
    pub(crate) fn release(&mut self, card: &CardId) {
        self.sessions.remove(card);
    }
}

/// What the lane tells the [`TimedReader`] about the native sources: the Cards whose native sources
/// changed (or may have: unwatched, a watch that failed) since the lane last read them, and whether
/// the watcher is gone altogether. The watcher and the lane mark; the [`TimedReader`] consumes.
///
/// A Card with no mark and a live watcher has a proved-unchanged native reading: only its event
/// files may have changed, and its timing recomposes from the kept native evidence. Every other
/// read validates the native sources (ADR-0050).
#[derive(Debug, Clone, Default)]
pub(crate) struct NativeDirty(Arc<Mutex<Marks>>);

#[derive(Debug, Default)]
struct Marks {
    cards: BTreeSet<CardId>,
    /// Nothing is watched any more: no read is proved unchanged.
    blind: bool,
}

impl NativeDirty {
    fn marks(&self) -> std::sync::MutexGuard<'_, Marks> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `card`'s native sources changed or are no longer watched.
    pub(crate) fn mark(&self, card: &CardId) {
        self.marks().cards.insert(card.clone());
    }

    /// Whether the watcher is gone (`true`) or watching again (`false`).
    pub(crate) fn set_blind(&self, blind: bool) {
        self.marks().blind = blind;
    }

    /// Takes `card`'s mark: `true` when its native sources must be read (a mark, or no watcher).
    fn take(&self, card: &CardId) -> bool {
        let mut marks = self.marks();
        marks.cards.remove(card) | marks.blind
    }

    fn release(&self, card: &CardId) {
        self.marks().cards.remove(card);
    }
}

/// What a held reading is: the native one and the last reading published from it.
struct Held {
    reading: LedgerReading,
    /// The last composed reading this Session answered, with its revision: a recomposition that
    /// changes nothing keeps it, so an unchanged Session is not a new answer (a renewed demand
    /// of a quiet Session must not refresh its reading's age).
    published: Option<LedgerReading>,
    /// The last native step's progress numbers, repeated while the history replays.
    progress: (u64, Option<u64>),
}

/// A reader that composes the four timing stats into every reading its inner reader completes, and
/// recomposes them — with no native read — when only the event files changed.
pub(crate) struct TimedReader {
    inner: Box<dyn LedgerReader>,
    inputs: TimingInputs,
    native_dirty: NativeDirty,
    held: BTreeMap<SessionId, Held>,
    /// The inner reader answered `InProgress` and has not completed since.
    mid_native: BTreeSet<SessionId>,
    revision: u64,
}

impl TimedReader {
    /// Wraps `inner`, reading histories from the event files under `events_root`.
    pub(crate) fn new(
        inner: Box<dyn LedgerReader>,
        events_root: PathBuf,
        native_dirty: NativeDirty,
    ) -> Self {
        Self {
            inner,
            inputs: TimingInputs::new(events_root),
            native_dirty,
            held: BTreeMap::new(),
            mid_native: BTreeSet::new(),
            revision: 0,
        }
    }

    fn card(&self, session: &SessionId) -> CardId {
        CardId {
            harness: self.inner.harness(),
            session: session.clone(),
        }
    }

    fn event_error(error: &EventLogError) -> LedgerReadError {
        LedgerReadError::Unreadable {
            retry: if error.retriable() {
                Retry::Retriable
            } else {
                Retry::Terminal
            },
        }
    }

    /// The held native reading of `session` with the four stats composed over its history: the
    /// reading last published when that is what this is (an unchanged Session is no new answer),
    /// else a newer revision.
    fn compose(&mut self, card: &CardId, session: &SessionId) -> Option<LedgerReading> {
        let held = self.held.get_mut(session)?;
        let facts = self.inputs.compose(card, &held.reading);
        let mut reading = held.reading.clone();
        reading.facts.turn_time = facts.turn;
        reading.facts.model_time = facts.model;
        reading.facts.tool_time = facts.tool;
        reading.facts.waiting_time = facts.waiting;
        reading.timing_revision = held
            .published
            .as_ref()
            .map_or(0, |last| last.timing_revision);
        if held.published.as_ref() != Some(&reading) {
            self.revision += 1;
            reading.timing_revision = self.revision;
            held.published = Some(reading.clone());
        }
        Some(reading)
    }
}

impl LedgerReader for TimedReader {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let card = self.card(&request.session);
        // The Card is marked clean before a native read: a change during it marks it again.
        let heard = self.native_dirty.take(&card);
        let native = heard
            || !self.held.contains_key(&request.session)
            || self.mid_native.contains(&request.session);
        let mut cost = ReadCost::default();
        if native {
            let step = match self.inner.read(request) {
                Ok(step) => step,
                Err(error) => {
                    self.mid_native.remove(&request.session);
                    self.native_dirty.mark(&card);
                    return Err(error);
                }
            };
            match step {
                LedgerStep::InProgress {
                    generation,
                    cost,
                    read,
                    total,
                } => {
                    self.mid_native.insert(request.session.clone());
                    if let Some(held) = self.held.get_mut(&request.session) {
                        held.progress = (read, total);
                    }
                    return Ok(LedgerStep::InProgress {
                        generation,
                        cost,
                        read,
                        total,
                    });
                }
                LedgerStep::Complete {
                    reading,
                    cost: spent,
                } => {
                    self.mid_native.remove(&request.session);
                    cost = spent;
                    let progress = (reading.coverage.bytes, Some(reading.coverage.bytes));
                    let published = self
                        .held
                        .remove(&request.session)
                        .and_then(|held| held.published);
                    self.held.insert(
                        request.session.clone(),
                        Held {
                            reading: *reading,
                            published,
                            progress,
                        },
                    );
                }
            }
        }
        // The history, to its end, within what the native step left of the step's budget: a step
        // never reads more than `request.budget`, native and history together.
        let spent_native = cost
            .content_bytes
            .saturating_add(cost.verification_bytes)
            .saturating_add(cost.ownership_bytes);
        let remaining = request.budget.get().saturating_sub(spent_native);
        let advance = if remaining == 0 {
            Advance {
                complete: false,
                restarted: false,
                bytes: 0,
            }
        } else {
            match self.inputs.advance(&card, remaining) {
                Ok(advance) => advance,
                Err(error) => {
                    self.native_dirty.mark(&card);
                    return Err(Self::event_error(&error));
                }
            }
        };
        cost.content_bytes += advance.bytes;
        let Some(held) = self.held.get_mut(&request.session) else {
            return Err(LedgerReadError::Absent);
        };
        if !advance.complete {
            return Ok(LedgerStep::InProgress {
                generation: held.reading.generation,
                cost,
                read: held.progress.0,
                total: held.progress.1,
            });
        }
        let Some(reading) = self.compose(&card, &request.session) else {
            return Err(LedgerReadError::Absent);
        };
        Ok(LedgerStep::Complete {
            reading: Box::new(reading),
            cost,
        })
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        self.inner.watch_plan(request)
    }

    fn forget(&mut self, session: &SessionId) {
        let card = self.card(session);
        LedgerReader::forget(self.inner.as_mut(), session);
        self.held.remove(session);
        self.mid_native.remove(session);
        self.inputs.release(&card);
        self.native_dirty.release(&card);
    }
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use super::*;
    use agentlemancer_core::ledger::timing::{Interval, TimingEvidence};
    use agentlemancer_core::ledger::{
        Coverage, Decimal, Fact, LedgerFacts, SourceGeneration, Span,
    };

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::Opencode,
            session: SessionId::new("s".to_owned()),
        }
    }

    fn line(kind: &str, pid: u32, at: i64) -> String {
        format!(
            r#"{{"v":1,"program":"opencode","session":"s","kind":"{kind}","cwd":"/w","pane":null,"at":{at},"pid":{pid}}}"#
        )
    }

    fn write(root: &std::path::Path, name: &str, lines: &[String]) {
        std::fs::write(root.join(name), lines.join("\n") + "\n").unwrap();
    }

    /// One opencode Session with a single turn `[100, 100000]` and no question parts.
    fn reading() -> LedgerReading {
        LedgerReading {
            generation: SourceGeneration::new(1),
            coverage: Coverage {
                bytes: 0,
                lines: 0,
                files: 0,
            },
            prices: None,
            facts: LedgerFacts::pending(),
            timing: TimingEvidence {
                turns_for_clipping: vec![
                    Interval::new(Decimal::from_u64(100), Decimal::from_u64(100_000)).unwrap(),
                ],
                history_from: Some(Decimal::from_u64(100)),
                ..TimingEvidence::default()
            },
            timing_revision: 0,
        }
    }

    fn waiting(inputs: &TimingInputs) -> Fact<Span> {
        inputs.compose(&card(), &reading()).waiting.wall.fact
    }

    fn drain(inputs: &mut TimingInputs, budget: u64) {
        for _ in 0..10_000 {
            if inputs.advance(&card(), budget).unwrap().complete {
                return;
            }
        }
        panic!("never completed");
    }

    fn estate() -> (tempfile::TempDir, TimingInputs) {
        let dir = tempfile::tempdir().unwrap();
        let inputs = TimingInputs::new(dir.path().to_path_buf());
        (dir, inputs)
    }

    /// A wait of 600 ms whose lines a spawn run delivers pid-inverted (physical order ask-last).
    fn waits() -> Vec<String> {
        vec![
            line("session.status", 10, 100),
            line("question.asked", 12, 1_000),
            line("session.status", 11, 1_001),
            line("question.replied", 13, 1_600),
            line("session.idle", 20, 2_000),
        ]
    }

    #[test]
    fn the_same_lines_in_every_split_compose_to_the_one_shot_facts() {
        let (dir, mut one) = estate();
        write(dir.path(), "opencode-s.jsonl", &waits());
        drain(&mut one, u64::MAX);
        let whole = waiting(&one);
        assert!(matches!(whole, Fact::Estimated(_)), "{whole:?}");
        for budget in [1, 40, 200] {
            let mut split = TimingInputs::new(dir.path().to_path_buf());
            drain(&mut split, budget);
            assert_eq!(waiting(&split), whole, "budget {budget}");
            assert_eq!(split.gaps(&card()), one.gaps(&card()));
        }
    }

    #[test]
    fn a_duplicate_delivery_adds_nothing() {
        let (dir, mut inputs) = estate();
        write(dir.path(), "opencode-s.jsonl", &waits());
        drain(&mut inputs, u64::MAX);
        let before = inputs.sessions[&card()].events.len();
        // A restart replays the same lines: the history is rebuilt, never doubled.
        std::fs::write(
            dir.path().join("opencode-s.jsonl"),
            waits().join("\n") + "\n",
        )
        .unwrap();
        drain(&mut inputs, u64::MAX);
        assert_eq!(inputs.sessions[&card()].events.len(), before);
    }

    #[test]
    fn a_replacement_voids_the_history_and_the_replay_equals_a_cold_read() {
        let (dir, mut inputs) = estate();
        write(dir.path(), "opencode-s.jsonl", &waits());
        drain(&mut inputs, u64::MAX);
        let swap = dir.path().join("swap.tmp");
        std::fs::write(&swap, line("session.idle", 1, 5) + "\n").unwrap();
        std::fs::rename(&swap, dir.path().join("opencode-s.jsonl")).unwrap();
        let step = inputs.advance(&card(), u64::MAX).unwrap();
        assert!(step.restarted && !step.complete);
        assert_eq!(inputs.sessions[&card()].incarnation, 1);
        assert!(
            inputs.sessions[&card()].events.is_empty(),
            "nothing composes over a void history"
        );
        drain(&mut inputs, u64::MAX);
        let (cold_dir, mut cold) = estate();
        write(
            cold_dir.path(),
            "opencode-s.jsonl",
            &[line("session.idle", 1, 5)],
        );
        drain(&mut cold, u64::MAX);
        assert_eq!(waiting(&inputs), waiting(&cold));
        assert_eq!(inputs.gaps(&card()), cold.gaps(&card()));
    }

    #[test]
    fn a_step_never_reads_more_than_its_budget_native_and_history_together() {
        use agentlemancer_core::ports::ReadBudget;
        use agentlemancer_core::ports::fakes::FakeLedgerReader;

        let (dir, _) = estate();
        write(dir.path(), "opencode-s.jsonl", &waits());
        let (fake, handle) = FakeLedgerReader::speaking_for(HarnessKind::Opencode);
        let session = SessionId::new("s".to_owned());
        handle.script(
            &session,
            [Ok(LedgerStep::Complete {
                reading: Box::new(reading()),
                cost: ReadCost {
                    content_bytes: 100,
                    ..ReadCost::default()
                },
            })],
        );
        let mut timed = TimedReader::new(
            Box::new(fake),
            dir.path().to_path_buf(),
            NativeDirty::default(),
        );
        let request = LedgerRequest {
            session,
            folder: PathBuf::from("/w"),
            budget: ReadBudget::new(100),
        };
        // The native step spent the whole budget: the history waits for the next step.
        let LedgerStep::InProgress { cost, .. } = timed.read(&request).unwrap() else {
            panic!("the history cannot have been read in a spent budget");
        };
        assert_eq!(cost.content_bytes, 100);
        for _ in 0..1_000 {
            match timed.read(&request).unwrap() {
                LedgerStep::InProgress { cost, .. } => assert!(cost.content_bytes <= 100),
                LedgerStep::Complete { cost, .. } => {
                    assert!(cost.content_bytes <= 100);
                    assert_eq!(handle.requests().len(), 1, "no second native read");
                    return;
                }
            }
        }
        panic!("never completed");
    }

    #[test]
    fn an_unchanged_session_read_again_answers_an_equal_reading_and_a_change_a_newer_one() {
        use agentlemancer_core::ports::ReadBudget;
        use agentlemancer_core::ports::fakes::FakeLedgerReader;

        let (dir, _) = estate();
        write(dir.path(), "opencode-s.jsonl", &waits());
        let (fake, handle) = FakeLedgerReader::speaking_for(HarnessKind::Opencode);
        let session = SessionId::new("s".to_owned());
        let native = || {
            Ok(LedgerStep::Complete {
                reading: Box::new(reading()),
                cost: ReadCost::default(),
            })
        };
        handle.script(&session, [native(), native()]);
        let dirty = NativeDirty::default();
        let mut timed = TimedReader::new(Box::new(fake), dir.path().to_path_buf(), dirty.clone());
        let request = LedgerRequest {
            session,
            folder: PathBuf::from("/w"),
            budget: ReadBudget::new(1 << 20),
        };
        let complete = |timed: &mut TimedReader| loop {
            if let LedgerStep::Complete { reading, .. } = timed.read(&request).unwrap() {
                return *reading;
            }
        };
        let first = complete(&mut timed);
        // The native sources are read again (a Card watched anew) and say the same: the answer
        // is the one already given, so the gate sends nothing and the reading's age holds.
        dirty.mark(&card());
        let again = complete(&mut timed);
        assert_eq!(handle.requests().len(), 2, "the native sources were read");
        assert_eq!(again, first);
        // A line that changes the composed facts is a newer reading.
        let mut lines = waits();
        lines.push(line("question.asked", 21, 2_100));
        write(dir.path(), "opencode-s.jsonl", &lines);
        let changed = complete(&mut timed);
        assert_ne!(changed, first);
        assert!(changed.timing_revision > first.timing_revision);
    }
}
