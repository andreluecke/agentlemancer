//! Arc 20 slice 1, acceptance A3/A6 (D17): the lane's decisions — `LedgerDriver` and its
//! `AnswerGate` (`agentlemancer_core::ledger_driver`) — against the real
//! `LedgerBook`, with a scripted reader that returns what the test says and records what it was
//! asked.
//!
//! Class: *every state transition of a ledger entry has a settling answer that is always delivered,
//! whatever the totals say* (ADR-0050, "every transition is acknowledged"). The first
//! draft covered a heard change (the epoch) and not a rebuild: a rebuild over an unchanged transcript
//! larger than one chunk turned `Read` into `Stale` (the `Building` notice), and the identical
//! settling `Complete` — same reading, same epoch — was suppressed as "nothing new", so the entry
//! stayed `Stale` forever. The first regression for it installed a *different* reading and so never
//! met the suppression; every test here runs the driver.
//!
//! Everything is synchronous and deterministic: time is the `now` the test chooses, a "chunk" is one
//! scripted `InProgress`, and nothing sleeps.

#![expect(
    clippy::expect_used,
    reason = "a test's failed `expect` is its failure, named by its message"
)]

use std::collections::VecDeque;
use std::path::PathBuf;

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, LaneCommand, LaneEpoch, LedgerBook, LedgerDemand, LedgerFacts,
    LedgerReading, LedgerRequestId, LedgerShown, LedgerTarget, ReadProgress, SourceGeneration,
    Sourced, Usd, Validity,
};
use agentlemancer_core::ledger_driver::{AnswerGate, Driven, Idle, LedgerDriver, LedgerWake};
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

/// A reading of `turns` turns and a `cost`-nano-USD estimate: the same arguments are the same
/// reading, byte for byte (that is the point of the suppression under test).
fn reading(generation: u64, turns: u64, cost: u64) -> LedgerReading {
    let mut facts = LedgerFacts::pending();
    facts.turns = Sourced::new(Fact::Exact(turns), FactSource::Transcript);
    facts.cost = Sourced::new(
        Fact::Estimated(Usd::from_nanos(cost)),
        FactSource::PriceTable,
    );
    LedgerReading {
        generation: SourceGeneration::new(generation),
        coverage: Coverage {
            bytes: 3 << 20,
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
fn complete(r: &LedgerReading) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::Complete {
        reading: Box::new(r.clone()),
        cost: ReadCost::default(),
    })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the script's elements are `Result`s, and this builder makes one of them"
)]
fn chunk(r: &LedgerReading) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::InProgress {
        generation: r.generation,
        cost: ReadCost::default(),
        read: 1 << 20,
        total: Some(3 << 20),
    })
}

/// A scripted reader: one queue of outcomes, and a log of what the driver asked.
#[derive(Default)]
struct Script {
    steps: VecDeque<Result<LedgerStep, LedgerReadError>>,
    reads: u64,
    forgets: Vec<SessionId>,
}

impl LedgerReader for Script {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }
    fn read(&mut self, _request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        self.reads += 1;
        self.steps.pop_front().expect(
            "the driver read when the test scripted nothing: a read it should not have made",
        )
    }
    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        LedgerWatchPlan::default()
    }
    fn forget(&mut self, session: &SessionId) {
        self.forgets.push(session.clone());
    }
}

/// The shell in miniature: the real driver, the real book, the wakes applied exactly as
/// `run.rs`'s `on_ledger` applies them, and a demand counter.
struct Shell {
    driver: LedgerDriver,
    book: LedgerBook,
    reader: Script,
    now: u64,
    request: u64,
    /// Every wake the driver produced, in order.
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

    fn script(&mut self, steps: impl IntoIterator<Item = Result<LedgerStep, LedgerReadError>>) {
        self.reader.steps.extend(steps);
    }

    /// One accepted tick's demand: `selected` (or nothing), a new request id, the book's `demand`.
    fn demand(&mut self, selected: Option<&CardId>) {
        self.request += 1;
        let target = selected.map(|card| LedgerTarget {
            card: card.clone(),
            folder: PathBuf::from("/work/project"),
        });
        if let Some(card) = selected {
            self.book
                .demand(card.clone(), LedgerRequestId::new(self.request));
        }
        self.command(LaneCommand::Demand(LedgerDemand {
            request: LedgerRequestId::new(self.request),
            selected: target,
            shown: Vec::new(),
        }));
    }

    fn command(&mut self, command: LaneCommand) {
        let mut wakes = Vec::new();
        self.driver
            .command(command, ElapsedMillis::new(self.now), &mut wakes);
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
                // Arc 20 slice 6 (I29, ADR-0054): applied as the shell's `on_ledger` does.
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

    /// One driver decision. Returns what it did.
    fn step(&mut self) -> Driven {
        let mut wakes = Vec::new();
        let now = ElapsedMillis::new(self.now);
        let driven = self.driver.step(
            &mut self.reader,
            &mut || now,
            &mut |_harness, _request, _plan| {},
            &mut wakes,
        );
        self.apply(wakes);
        driven
    }

    /// Steps until the driver has nothing due, advancing the test clock to the instant a gated step
    /// names (a refresh is held back `REFRESH_MIN`): no sleep, the clock is data.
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

    fn shown_turns(&self, card: &CardId) -> String {
        match self.book.shown(card) {
            LedgerShown::Read { reading, .. } => format!("read {:?}", reading.facts.turns.fact),
            LedgerShown::Stale { reading, .. } => format!("stale {:?}", reading.facts.turns.fact),
            LedgerShown::Pending { .. } => "pending".to_owned(),
            LedgerShown::Failed { reason, .. } => format!("failed {reason:?}"),
            LedgerShown::NotDemanded => "not demanded".to_owned(),
        }
    }

    fn building_wakes(&self) -> usize {
        self.wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::Building { .. }))
            .count()
    }

    fn answer_wakes(&self) -> usize {
        self.wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::Answer(_)))
            .count()
    }
}

/// A Card read once to `Read`, turns 3, the reader's script empty.
fn settled(card: &CardId) -> Shell {
    let mut shell = Shell::new();
    shell.script([complete(&reading(1, 3, 1_000))]);
    shell.demand(Some(card));
    shell.settle();
    assert_eq!(shell.shown_turns(card), "read Exact(3)");
    shell
}

#[test]
fn driver_a_rebuild_over_an_unchanged_multi_chunk_transcript_returns_to_read() {
    // The critic's literal simulation: a clean transcript larger than one chunk, re-demanded after
    // the Card was deselected. Its watch went with the demand, so it is read again; the read is
    // two chunks (a verification pass over 3 MiB); nothing changed, so the answer is the same
    // reading at the same epoch.
    let card = claude("s1");
    let mut shell = settled(&card);
    shell.demand(None);
    shell.settle();
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "nobody demanding a Card does not touch its entry"
    );
    let same = reading(1, 3, 1_000);
    shell.script([chunk(&same), complete(&same)]);
    shell.demand(Some(&card));

    // First chunk: the held reading no longer describes a source that is being re-proved.
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.building_wakes(),
        1,
        "a rebuild began under a held reading"
    );
    assert_eq!(shell.shown_turns(&card), "stale Exact(3)");
    assert!(
        shell.driver_owes(&card),
        "and the entry now owes an acknowledgement"
    );

    // Second chunk settles the cycle with the identical reading at the identical epoch. It must
    // reach the book: the entry is `Read` again, whatever the totals say.
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "an identical settlement after a Building is delivered, not suppressed as nothing new"
    );
    assert!(!shell.driver_owes(&card));
    assert_eq!(
        shell.answer_wakes(),
        2,
        "the first answer and the settlement"
    );
}

#[test]
fn driver_the_same_after_a_deselect_and_reselect() {
    // The cycle itself is abandoned: the Card is deselected between its chunks (its watch goes),
    // reselected, and the next cycle restarts cold — `forget` first. The entry was already stale
    // (the first Building); the restart tells the book nothing new, and its settlement is still
    // delivered.
    let card = claude("s1");
    let mut shell = settled(&card);
    let same = reading(1, 3, 1_000);
    shell.demand(None);
    shell.settle();
    shell.script([chunk(&same)]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(shell.shown_turns(&card), "stale Exact(3)");
    assert_eq!(shell.building_wakes(), 1);

    // Deselected mid-cycle, reselected: the cycle restarts.
    shell.demand(None);
    shell.settle();
    shell.script([chunk(&same), complete(&same)]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.reader.forgets,
        vec![SessionId::new("s1".to_owned())],
        "an abandoned cycle restarts from nothing: the reader forgets first"
    );
    assert_eq!(
        shell.building_wakes(),
        1,
        "a restarted cycle over an entry that is already stale sends no second Building"
    );
    assert_eq!(shell.shown_turns(&card), "stale Exact(3)");
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "the restart cycle's identical settlement is delivered"
    );
}

#[test]
fn driver_the_same_under_watching_false_renewal() {
    // No watcher: every renewed demand re-reads. A single-chunk re-read of an unchanged source
    // proves nothing to anyone and sends nothing (the entry is still `Read`); a multi-chunk one
    // turns the entry stale by its Building and its identical settlement must clear that.
    let card = claude("s1");
    let mut shell = settled(&card);
    shell.command(LaneCommand::Watching(false));
    let same = reading(1, 3, 1_000);

    shell.script([complete(&same)]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    let answers = shell.answer_wakes();
    shell.settle();
    assert_eq!(
        shell.reader.reads, 2,
        "a renewed demand re-reads without a watcher"
    );
    assert_eq!(
        shell.answer_wakes(),
        answers,
        "an identical single-chunk re-read sends nothing"
    );
    assert_eq!(shell.shown_turns(&card), "read Exact(3)");

    shell.script([chunk(&same), complete(&same)]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    assert_eq!(shell.shown_turns(&card), "stale Exact(3)");
    shell.settle();
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "the renewed multi-chunk re-read's identical settlement is delivered"
    );
}

#[test]
fn driver_every_transition_of_the_entry_has_a_delivered_settlement() {
    // Every transition, row by row, each ending with the same totals the entry held.
    let card = claude("s1");
    let same = reading(1, 3, 1_000);

    // A heard change (the epoch): the identical settlement acknowledges it.
    let mut shell = settled(&card);
    shell.script([complete(&same)]);
    shell.command(LaneCommand::Dirty {
        card: card.clone(),
        topology: false,
    });
    assert_eq!(shell.shown_turns(&card), "stale Exact(3)", "stale at once");
    shell.now += 1_000;
    shell.settle();
    assert_eq!(shell.shown_turns(&card), "read Exact(3)", "dirty row");

    // A change heard *during* a multi-chunk cycle drops that cycle's settlement; the next cycle,
    // stamped after the change, is delivered even with identical totals.
    let mut shell = settled(&card);
    shell.script([chunk(&same)]);
    shell.command(LaneCommand::Dirty {
        card: card.clone(),
        topology: false,
    });
    shell.now += 1_000;
    assert_eq!(shell.step(), Driven::Read);
    shell.command(LaneCommand::Dirty {
        card: card.clone(),
        topology: false,
    });
    shell.script([complete(&same), complete(&same)]);
    shell.settle();
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "dirty during a cycle row"
    );

    // An error, then the same totals again: the recovery is a different outcome from the last
    // sent, so it is delivered; a repeated identical error is not (the entry is already failed).
    let mut shell = settled(&card);
    shell.script([Err(LedgerReadError::Unreadable {
        retry: Retry::Retriable,
    })]);
    shell.command(LaneCommand::Dirty {
        card: card.clone(),
        topology: false,
    });
    shell.now += 1_000;
    shell.settle();
    assert!(shell.shown_turns(&card).starts_with("failed"), "failed row");
    let answers = shell.answer_wakes();
    shell.script([Err(LedgerReadError::Unreadable {
        retry: Retry::Retriable,
    })]);
    shell.demand(Some(&card));
    shell.now += 1_000;
    shell.settle();
    assert_eq!(
        shell.answer_wakes(),
        answers,
        "the same error again tells the book nothing"
    );
    shell.script([complete(&same)]);
    shell.command(LaneCommand::Dirty {
        card: card.clone(),
        topology: false,
    });
    shell.now += 1_000;
    shell.settle();
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "recovery to the totals held before the error"
    );

    // A Card the book forgot and the lane forgot (the Session left the list and returned): its
    // first answer is sent, though the reading equals the one sent before.
    let mut shell = settled(&card);
    shell.command(LaneCommand::Forget(card.clone()));
    shell.book.retain_listed(|_| false);
    shell.script([complete(&same)]);
    shell.demand(Some(&card));
    shell.settle();
    assert_eq!(
        shell.shown_turns(&card),
        "read Exact(3)",
        "absent → Pending → Read row"
    );
}

#[test]
fn gate_a_second_chunk_or_a_restarted_cycle_sends_no_second_building() {
    let card = claude("s1");
    let r = reading(1, 3, 1_000);
    let v = Validity {
        request: LedgerRequestId::new(1),
        epoch: LaneEpoch::new(0),
    };
    let mut gate = AnswerGate::new();
    assert!(
        !gate.building(&card),
        "nothing sent: the book holds no reading to stale"
    );
    assert!(gate.admit(&card, v, Ok(&r)), "the first answer is sent");
    assert!(
        !gate.admit(&card, v, Ok(&r)),
        "the same reading at the same epoch proves nothing"
    );
    assert!(!gate.owes(&card));
    assert!(gate.building(&card), "a rebuild began under a held reading");
    assert!(gate.owes(&card));
    assert!(
        !gate.building(&card),
        "a second chunk tells the book nothing new"
    );
    assert!(
        gate.admit(&card, v, Ok(&r)),
        "an acknowledgement owed is delivered: identical reading, identical epoch"
    );
    assert!(!gate.owes(&card));
    assert!(!gate.admit(&card, v, Ok(&r)));
    // Newer epoch alone is an acknowledgement too.
    let later = Validity {
        epoch: LaneEpoch::new(1),
        ..v
    };
    assert!(gate.admit(&card, later, Ok(&r)));
}

#[test]
fn gate_forget_clears_the_record_and_the_next_answer_is_sent() {
    let card = claude("s1");
    let r = reading(1, 3, 1_000);
    let v = Validity {
        request: LedgerRequestId::new(1),
        epoch: LaneEpoch::new(0),
    };
    let mut gate = AnswerGate::new();
    assert!(gate.admit(&card, v, Ok(&r)));
    assert!(gate.building(&card));
    gate.forget(&card);
    assert!(!gate.owes(&card), "forgotten: nothing owed");
    assert!(
        !gate.building(&card),
        "forgotten: nothing sent, so no held reading to stale"
    );
    assert!(
        gate.admit(&card, v, Ok(&r)),
        "after a forget the same reading is sent again"
    );

    // Errors: the same error at the same epoch is nothing new; a different one, or the other kind,
    // is.
    let other = claude("s2");
    let absent = LedgerReadError::Absent;
    let terminal = LedgerReadError::Unreadable {
        retry: Retry::Terminal,
    };
    assert!(gate.admit(&other, v, Err(&absent)));
    assert!(!gate.admit(&other, v, Err(&absent)));
    assert!(
        gate.admit(&other, v, Err(&terminal)),
        "a different error is sent"
    );
    assert!(gate.admit(&other, v, Ok(&r)), "an Ok after an Err is sent");
}

impl Shell {
    /// Whether the driver's gate owes the Card an acknowledgement (test-side view through the
    /// public `AnswerGate` the driver exposes).
    fn driver_owes(&self, card: &CardId) -> bool {
        self.driver.gate().owes(card)
    }
}
