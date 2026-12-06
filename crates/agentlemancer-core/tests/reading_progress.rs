//! Arc 20 slice 6, acceptance A7 (ruling I29; ADR-0054
//! decision 8, ADR-0050's slice-6 amendment): a first read's progress, from the reader's own
//! `InProgress { read, total }`, through the real `LedgerDriver` into the real `LedgerBook`.
//!
//! - the lane sends one `LedgerWake::Progress` per `InProgress` step of a first read, with the
//!   step's own numbers, and reads nothing more for it;
//! - a refresh under a held reading sends none;
//! - the book answers a percent only for a first read whose generation and total stayed the same,
//!   floor, 100 only at the end; `reading` with no number otherwise; nothing once installed or
//!   failed.
//!
//! Synchronous and deterministic: a chunk is one scripted step, time is the test's `now`.
//!
//! This file imports the slice's new API (`LedgerStep::InProgress`'s `total: Option<u64>`,
//! `LedgerWake::Progress`, `ReadProgress`, `Progress`, `LedgerBook::note_progress`,
//! `LedgerBook::progress`): it compiles once they exist.

#![expect(
    clippy::expect_used,
    reason = "a test's failed `expect` is its failure, named by its message"
)]

use std::collections::VecDeque;
use std::path::PathBuf;

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneCommand, LedgerBook, LedgerDemand, LedgerFacts, LedgerReading,
    LedgerRequestId, LedgerShown, LedgerTarget, Progress, ReadProgress, SourceGeneration, Sourced,
};
use agentlemancer_core::ledger_driver::{Driven, Idle, LedgerDriver, LedgerWake};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn reading(generation: u64) -> LedgerReading {
    let mut facts = LedgerFacts::pending();
    facts.turns = Sourced::new(Fact::Exact(4), FactSource::Transcript);
    LedgerReading {
        generation: SourceGeneration::new(generation),
        coverage: Coverage {
            bytes: 1_000,
            lines: 10,
            files: 1,
        },
        prices: None,
        facts,
        timing: agentlemancer_core::ledger::TimingEvidence::default(),
        timing_revision: 0,
    }
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the script's elements are `Result`s, and this builder makes one of them"
)]
fn complete(generation: u64) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::Complete {
        reading: Box::new(reading(generation)),
        cost: ReadCost::default(),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the script's elements are `Result`s, and this builder makes one of them"
)]
fn chunk(generation: u64, read: u64, total: Option<u64>) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::InProgress {
        generation: SourceGeneration::new(generation),
        cost: ReadCost {
            content_bytes: read,
            ..ReadCost::default()
        },
        read,
        total,
    })
}

/// A scripted reader that counts its reads, opens and plans.
#[derive(Default)]
struct Script {
    steps: VecDeque<Result<LedgerStep, LedgerReadError>>,
    reads: u64,
}

impl LedgerReader for Script {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }
    fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        self.reads += 1;
        self.steps
            .pop_front()
            .expect("the driver read when the test scripted nothing: a read made for progress")
    }
    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        LedgerWatchPlan::default()
    }
    fn forget(&mut self, _session: &SessionId) {}
}

/// The shell in miniature: the real driver and book, the wakes applied as `on_ledger` applies them.
struct Shell {
    driver: LedgerDriver,
    book: LedgerBook,
    reader: Script,
    now: u64,
    request: u64,
    wakes: Vec<LedgerWake>,
}

impl Shell {
    fn new() -> Self {
        Self {
            driver: LedgerDriver::new(),
            book: LedgerBook::new(),
            reader: Script::default(),
            now: 0,
            request: 0,
            wakes: Vec::new(),
        }
    }

    fn demand(&mut self, selected: Option<&CardId>) {
        self.request += 1;
        if let Some(card) = selected {
            self.book
                .demand(card.clone(), LedgerRequestId::new(self.request));
        }
        let mut wakes = Vec::new();
        self.driver.command(
            LaneCommand::Demand(LedgerDemand {
                request: LedgerRequestId::new(self.request),
                selected: selected.map(|card| LedgerTarget {
                    card: card.clone(),
                    folder: PathBuf::from("/work/project"),
                }),
                shown: Vec::new(),
            }),
            ElapsedMillis::new(self.now),
            &mut wakes,
        );
        self.apply(wakes);
    }

    fn apply(&mut self, wakes: Vec<LedgerWake>) {
        for wake in wakes {
            match wake.clone() {
                LedgerWake::Answer(answer) => {
                    self.book.install(answer);
                }
                LedgerWake::Dirty { card, at, epoch } => self.book.dirty(&card, at, epoch),
                LedgerWake::Building { card, at } => self.book.building(&card, at),
                LedgerWake::Progress {
                    card,
                    generation,
                    read,
                    total,
                } => self.book.note_progress(
                    &card,
                    ReadProgress {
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
        let driven = self
            .driver
            .step(&mut self.reader, &mut || now, &mut |_, _, _| {}, &mut wakes);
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
        panic!("the driver never went idle");
    }

    fn progress_wakes(&self) -> Vec<(u64, Option<u64>)> {
        self.wakes
            .iter()
            .filter_map(|wake| match wake {
                LedgerWake::Progress { read, total, .. } => Some((*read, *total)),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn a7_a_first_read_sends_its_progress_once_per_chunk_and_reads_nothing_more() {
    let card = claude("first");
    let mut shell = Shell::new();
    let total = Some(1_000);
    shell.reader.steps.extend([
        chunk(1, 0, total),
        chunk(1, 10, total),
        chunk(1, 380, total),
        chunk(1, 999, total),
        chunk(1, 1_000, total),
        complete(1),
    ]);
    shell.demand(Some(&card));
    assert_eq!(
        shell.book.progress(&card),
        None,
        "nothing read yet: no progress"
    );
    let expected = [
        Progress::Percent(0),
        Progress::Percent(1),
        Progress::Percent(38),
        Progress::Percent(99),
        Progress::Percent(100),
    ];
    for (n, want) in expected.iter().enumerate() {
        assert_eq!(shell.step(), Driven::Read);
        assert_eq!(shell.book.progress(&card), Some(*want), "after chunk {n}");
        assert!(matches!(
            shell.book.shown(&card),
            LedgerShown::Pending { last: None }
        ));
    }
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.book.progress(&card),
        None,
        "the reading is held: the vitals"
    );
    assert!(matches!(shell.book.shown(&card), LedgerShown::Read { .. }));
    shell.settle();
    assert_eq!(
        shell.progress_wakes(),
        vec![
            (0, total),
            (10, total),
            (380, total),
            (999, total),
            (1_000, total)
        ],
        "one progress per chunk, with the chunk's own numbers"
    );
    assert_eq!(
        shell.reader.reads, 6,
        "five chunks and the completion: no read for progress"
    );
}

#[test]
fn a7_a_refresh_under_a_held_reading_sends_no_progress() {
    let card = claude("held");
    let mut shell = Shell::new();
    shell.reader.steps.push_back(complete(1));
    shell.demand(Some(&card));
    shell.settle();
    assert!(matches!(shell.book.shown(&card), LedgerShown::Read { .. }));
    // Deselected and selected again: a rebuild of two chunks under the held reading.
    shell.demand(None);
    shell.settle();
    shell.reader.steps.extend([
        chunk(1, 300, Some(1_000)),
        chunk(1, 600, Some(1_000)),
        complete(1),
    ]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.book.progress(&card),
        None,
        "a refresh shows the held facts"
    );
    shell.settle();
    assert!(
        shell.progress_wakes().is_empty(),
        "only a first read sends progress"
    );
}

#[test]
fn a7_the_book_shows_a_percent_only_for_a_first_read_with_a_steady_total() {
    let card = claude("book");
    let generation = SourceGeneration::new(3);
    let at = |read: u64, total: Option<u64>| ReadProgress {
        generation,
        read,
        total,
    };
    // No entry: nothing.
    let mut book = LedgerBook::new();
    book.note_progress(&card, at(1, Some(2)));
    assert_eq!(
        book.progress(&card),
        None,
        "an undemanded Card shows no progress"
    );
    // No total.
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(500, None));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    // A total that changes under the read.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(100, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Percent(10)));
    book.note_progress(&card, at(200, Some(1_200)));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    book.note_progress(&card, at(300, Some(1_000)));
    assert_eq!(
        book.progress(&card),
        Some(Progress::Unmeasured),
        "once unmeasurable, never a number again during that read"
    );
    // Another generation.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(100, Some(1_000)));
    book.note_progress(
        &card,
        ReadProgress {
            generation: SourceGeneration::new(4),
            read: 150,
            total: Some(1_000),
        },
    );
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    // A zero total and a read beyond the total.
    for (read, total) in [(0, Some(0)), (1_001, Some(1_000))] {
        let mut book = LedgerBook::new();
        book.demand(card.clone(), LedgerRequestId::new(1));
        book.note_progress(&card, at(read, total));
        assert_eq!(
            book.progress(&card),
            Some(Progress::Unmeasured),
            "{read} of {total:?}"
        );
    }
    // Floor: 99.9 % is 99, only the end is 100; huge numbers do not overflow.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(999, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Percent(99)));
    book.note_progress(&card, at(u64::MAX - 1, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(u64::MAX / 2, Some(u64::MAX)));
    assert_eq!(book.progress(&card), Some(Progress::Percent(49)));
}

#[test]
fn a7_a_read_that_moves_between_sources_never_shows_a_made_up_percentage() {
    // D14: a multi-source reader (Claude Code's main file, then an ancestor or a subagent file; omp's
    // group and its ancestor) reports the numbers of the source it is reading now, so its steps are
    // one series only while it stays in one source. The book takes only a series whose generation and
    // total are steady and whose `read` never goes back; a switch of source is either (the totals
    // differ, or the read starts again), and the read says `reading` with no number from there on.
    let card = claude("sources");
    let generation = SourceGeneration::new(3);
    let at = |read: u64, total: u64| ReadProgress {
        generation,
        read,
        total: Some(total),
    };
    // The main file (1 000 bytes) read whole, then an ancestor of another size.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(400, 1_000));
    book.note_progress(&card, at(1_000, 1_000));
    assert_eq!(book.progress(&card), Some(Progress::Percent(100)));
    book.note_progress(&card, at(0, 5_000));
    assert_eq!(
        book.progress(&card),
        Some(Progress::Unmeasured),
        "the ancestor's own total"
    );
    book.note_progress(&card, at(2_500, 5_000));
    assert_eq!(
        book.progress(&card),
        Some(Progress::Unmeasured),
        "sticky until the read ends"
    );
    // Two sources of one size: the read starts again, which a percentage cannot be.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(1_000, 1_000));
    assert_eq!(book.progress(&card), Some(Progress::Percent(100)));
    book.note_progress(&card, at(0, 1_000));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    // An unchanged `read` (a pass that spent its budget before a chunk) is still one series.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(&card, at(500, 1_000));
    book.note_progress(&card, at(500, 1_000));
    assert_eq!(book.progress(&card), Some(Progress::Percent(50)));
}

#[test]
fn a7_a_failed_first_read_shows_no_percentage() {
    let card = claude("failed");
    let mut shell = Shell::new();
    shell.reader.steps.extend([
        chunk(1, 380, Some(1_000)),
        Err(LedgerReadError::Unreadable {
            retry: Retry::Terminal,
        }),
    ]);
    shell.demand(Some(&card));
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(shell.book.progress(&card), Some(Progress::Percent(38)));
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.book.progress(&card),
        None,
        "never a frozen percentage"
    );
    assert!(matches!(
        shell.book.shown(&card),
        LedgerShown::Failed { .. }
    ));
    // A progress arriving for a failed entry is ignored.
    shell.book.note_progress(
        &card,
        ReadProgress {
            generation: SourceGeneration::new(1),
            read: 1,
            total: Some(2),
        },
    );
    assert_eq!(shell.book.progress(&card), None);
}

#[test]
fn a7_an_install_ends_the_progress() {
    let card = claude("lost");
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(
        &card,
        ReadProgress {
            generation: SourceGeneration::new(1),
            read: 1,
            total: Some(4),
        },
    );
    assert_eq!(book.progress(&card), Some(Progress::Percent(25)));
    book.lane_lost(ElapsedMillis::new(5));
    assert_eq!(
        book.progress(&card),
        None,
        "a lost lane ends it: the entry failed"
    );
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.note_progress(
        &card,
        ReadProgress {
            generation: SourceGeneration::new(1),
            read: 1,
            total: Some(4),
        },
    );
    book.retain_listed(|_| false);
    assert_eq!(book.progress(&card), None, "a dropped entry takes it along");
}
