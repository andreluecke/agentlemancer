//! Arc 20 slice 3, round-1 redraft (F-1), acceptance A2: **Rule Ar** — a read that discovers a
//! source is not published until the plan that holds it is armed (ADR-0050).
//!
//! Class: *the watch is armed before the bytes it covers are read — no gap* (`LedgerDriver::step`'s
//! contract, ADR-0050). A fork's ancestor is found **during** the read that needs it, so the
//! plan armed before that read cannot hold it; today the driver publishes that read's `Complete` at
//! once and the ancestor's bytes — read, and possibly changed since — are unwatched. Rule Ar: after a
//! `Complete`, the driver asks `watch_plan` again; a plan that differs from the armed one is armed,
//! the step settles as an `InProgress` (nothing published, not even a `Complete`), and the next step
//! — armed with the expanded plan — reads again, proving the bytes it consumed before the arming
//! (the cursors' own continuity rules). A plan still moving after `MAX_REARMS` (2) re-armings ends
//! the cycle as a retriable `Unreadable`, never as a reading.
//!
//! Every test runs the real driver and the real book; the reader is scripted only in what its
//! `watch_plan` says. Nothing sleeps: time is the `now` the test chooses.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneCommand, LedgerBook, LedgerDemand, LedgerFacts, LedgerReading,
    LedgerRequestId, LedgerTarget, SourceGeneration, Sourced,
};
use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver, LedgerWake};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;

/// Unwraps a step of a fixture or a read, failing the test with what the step answered.
trait Must<T> {
    fn must(self) -> T;
}

impl<T, E: std::fmt::Debug> Must<T> for Result<T, E> {
    fn must(self) -> T {
        match self {
            Ok(value) => value,
            Err(error) => panic!("a step of the test failed: {error:?}"),
        }
    }
}

type Log = Arc<Mutex<Vec<String>>>;

fn plan_of(sources: &[&str]) -> LedgerWatchPlan {
    LedgerWatchPlan {
        dirs: vec![PathBuf::from("/w")],
        sources: sources.iter().map(PathBuf::from).collect(),
        containers: Vec::new(),
    }
}

fn label(plan: &LedgerWatchPlan) -> String {
    let names: Vec<String> = plan
        .sources
        .iter()
        .map(|p| p.display().to_string())
        .collect();
    names.join("+")
}

/// What the reader's `watch_plan` answers after `reads` reads.
type PlanAfter = Box<dyn Fn(u64) -> LedgerWatchPlan + Send>;

/// A reader whose reads all complete with the same reading and whose plan is a function of how
/// many reads it has made — the discovery of an ancestor is "the plan grows once a read has been".
struct Discovering {
    reads: u64,
    progress_per_pass: u64,
    in_pass: u64,
    plan_after: PlanAfter,
    log: Log,
}

impl LedgerReader for Discovering {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }
    fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        self.reads += 1;
        self.log.lock().must().push(format!("read {}", self.reads));
        if self.in_pass < self.progress_per_pass {
            self.in_pass += 1;
            return Ok(LedgerStep::InProgress {
                generation: SourceGeneration::new(1),
                cost: ReadCost::default(),
                read: 1,
                total: Some(2),
            });
        }
        self.in_pass = 0;
        let mut facts = LedgerFacts::pending();
        facts.turns = Sourced::new(Fact::Exact(1), FactSource::Transcript);
        Ok(LedgerStep::Complete {
            reading: Box::new(LedgerReading {
                generation: SourceGeneration::new(1),
                coverage: Coverage {
                    bytes: 1,
                    lines: 1,
                    files: 1,
                },
                prices: None,
                facts,
                timing: agentlemancer_core::ledger::TimingEvidence::default(),
                timing_revision: 0,
            }),
            cost: ReadCost::default(),
        })
    }
    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        (self.plan_after)(self.reads)
    }
    fn forget(&mut self, _session: &SessionId) {}
}

struct Shell {
    driver: LedgerDriver,
    book: LedgerBook,
    reader: Discovering,
    log: Log,
    now: u64,
    wakes: Vec<LedgerWake>,
}

impl Shell {
    fn new(plan_after: PlanAfter) -> Self {
        Self::chunked(plan_after, 0)
    }

    /// Every pass is `progress` `InProgress` reads and then one `Complete`.
    fn chunked(plan_after: PlanAfter, progress: u64) -> Self {
        let log: Log = Arc::default();
        let mut shell = Self {
            driver: LedgerDriver::new(),
            book: LedgerBook::new(),
            reader: Discovering {
                reads: 0,
                progress_per_pass: progress,
                in_pass: 0,
                plan_after,
                log: Arc::clone(&log),
            },
            log,
            now: 0,
            wakes: Vec::new(),
        };
        let card = CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("fork".to_owned()),
        };
        shell.book.demand(card.clone(), LedgerRequestId::new(1));
        let mut wakes = Vec::new();
        shell.driver.command(
            LaneCommand::Demand(LedgerDemand {
                request: LedgerRequestId::new(1),
                selected: Some(LedgerTarget {
                    card,
                    folder: PathBuf::from("/work/project"),
                }),
                shown: Vec::new(),
            }),
            ElapsedMillis::new(0),
            &mut wakes,
        );
        shell.apply(wakes);
        shell
    }

    fn apply(&mut self, wakes: Vec<LedgerWake>) {
        for wake in wakes {
            match wake.clone() {
                LedgerWake::Answer(answer) => {
                    self.book.install(answer);
                }
                LedgerWake::Dirty { card, at, epoch } => self.book.dirty(&card, at, epoch),
                LedgerWake::Building { card, at } => self.book.building(&card, at),
                // Arc 20 slice 6 (I29, ADR-0054): applied as the shell's `on_ledger` does.
                LedgerWake::Progress {
                    card,
                    generation,
                    read,
                    total,
                } => self.book.note_progress(
                    &card,
                    agentlemancer_core::ledger::ReadProgress {
                        generation,
                        read,
                        total,
                    },
                ),
                LedgerWake::WatchUnavailable(_) => {}
            }
            self.wakes.push(wake);
        }
    }

    fn step(&mut self) -> Driven {
        let mut wakes = Vec::new();
        let now = ElapsedMillis::new(self.now);
        let log = Arc::clone(&self.log);
        let driven = self.driver.step(
            &mut self.reader,
            &mut || now,
            &mut |_harness, _request, plan| {
                log.lock().must().push(format!("arm {}", label(&plan)));
            },
            &mut wakes,
        );
        self.apply(wakes);
        driven
    }

    fn settle(&mut self) {
        for _ in 0..64 {
            match self.step() {
                Driven::Read => {}
                Driven::Idle(Idle::Until(at)) => self.now = at.as_u64(),
                Driven::Idle(Idle::Blocked) => return,
                Driven::Idle(Idle::Exit) => panic!("the lane exited"),
            }
        }
        panic!("the driver never went idle: it keeps reading");
    }

    fn answers(&self) -> Vec<&LedgerWake> {
        self.wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::Answer(_)))
            .collect()
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().must().clone()
    }
}

#[test]
fn rule_ar_a_read_that_discovers_an_ancestor_is_published_only_after_the_expanded_plan_was_armed() {
    // Before the first read the plan names the main transcript; once a read has been it also names
    // the parent it found.
    let mut shell = Shell::new(Box::new(|reads| {
        if reads == 0 {
            plan_of(&["/p/fork.jsonl"])
        } else {
            plan_of(&["/p/fork.jsonl", "/p/parent.jsonl"])
        }
    }));

    assert_eq!(shell.step(), Driven::Read);
    assert!(
        shell.answers().is_empty(),
        "a Complete whose plan grew during the read is not a reading yet: nothing was watching the \
         parent's bytes it consumed"
    );
    assert_eq!(
        shell.log(),
        [
            "arm /p/fork.jsonl",
            "read 1",
            "arm /p/fork.jsonl+/p/parent.jsonl",
        ],
        "the expanded plan is armed at once, before anything else is read"
    );

    shell.settle();
    assert_eq!(
        shell.log(),
        [
            "arm /p/fork.jsonl",
            "read 1",
            "arm /p/fork.jsonl+/p/parent.jsonl",
            "arm /p/fork.jsonl+/p/parent.jsonl",
            "read 2",
        ],
        "the next step arms the plan the first read ended with, then reads again, whose plan is \
         stable"
    );
    let answers = shell.answers();
    assert_eq!(answers.len(), 1, "exactly one answer, from the second read");
    assert!(
        matches!(answers[0], LedgerWake::Answer(a) if a.outcome.is_ok()),
        "and it is a reading"
    );
}

#[test]
fn rule_ar_a_plan_that_did_not_change_is_published_by_one_read_with_one_arming() {
    let mut shell = Shell::new(Box::new(|_| plan_of(&["/p/main.jsonl"])));
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(shell.answers().len(), 1, "a stable plan answers at once");
    assert_eq!(
        shell.log(),
        ["arm /p/main.jsonl", "read 1"],
        "no second arming and no second read for a plan that held"
    );
    shell.settle();
    assert_eq!(
        shell.reader.reads, 1,
        "nothing more is read: nothing changed"
    );
}

#[test]
fn rule_ar_a_plan_that_never_settles_ends_as_a_retriable_failure_after_three_reads() {
    // Every read finds one more source: a plan that cannot settle (a source created and removed
    // between reads, say).
    let mut shell = Shell::new(Box::new(|reads| {
        let names: Vec<String> = (0..=reads).map(|n| format!("/p/{n}.jsonl")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        plan_of(&refs)
    }));
    shell.settle();
    assert_eq!(
        shell.reader.reads, 3,
        "the first read and MAX_REARMS (2) re-reads, no more"
    );
    let answers = shell.answers();
    assert_eq!(answers.len(), 1, "the cycle ends in one answer");
    match answers[0] {
        LedgerWake::Answer(answer) => assert_eq!(
            answer.outcome,
            Err(LedgerReadError::Unreadable {
                retry: Retry::Retriable
            }),
            "never a reading over bytes the plan could not hold, and retriable so the next demand \
             tries again"
        ),
        other => panic!("not an answer: {other:?}"),
    }
}

#[test]
fn rule_ar_a_discovery_during_a_chunk_withholds_the_complete_of_the_pass_it_started_in() {
    // Pass 1: a chunk (which finds the parent and so grows the plan) and a Complete whose pre-read plan
    // already holds the parent — but the parent's bytes were read by the chunk, before its arming. That
    // Complete is not a reading; pass 2 (a chunk and a Complete over the armed plan) is.
    let mut shell = Shell::chunked(
        Box::new(|reads| {
            if reads == 0 {
                plan_of(&["/p/fork.jsonl"])
            } else {
                plan_of(&["/p/fork.jsonl", "/p/parent.jsonl"])
            }
        }),
        1,
    );
    shell.settle();
    assert_eq!(
        shell.reader.reads, 4,
        "two passes of a chunk and a Complete: the first pass's Complete is withheld"
    );
    let answers = shell.answers();
    assert_eq!(answers.len(), 1, "one reading, from the second pass");
    assert!(matches!(answers[0], LedgerWake::Answer(a) if a.outcome.is_ok()));
    assert_eq!(
        shell.log().last().map(String::as_str),
        Some("read 4"),
        "published by the last read of the second pass"
    );
}
