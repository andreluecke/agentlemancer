//! Arc 20 slice 1, acceptance A6 (ADR-0050): the ledger lane through the **real
//! lane thread, channel, driver and `notify` watcher** over a scripted [`FakeLedgerReader`], and
//! — for the cases that are the shell's — through the real shell ([`Rig`]).
//!
//! Time moves only when a case stores a value in the lane's clock; the lane's clock waits for a
//! message rather than for real time, and [`Harness::settle`] asks the lane to answer once it has
//! applied everything sent before and has nothing left to do at this instant — so no case sleeps.
//! A read that must be *in flight* is held inside the fake's `read` and observed by the fake's own
//! announcement, never by a pause.
//!
//! Inline under `run` because the shell cases drive `Shell`'s private fields and methods.

#![expect(
    clippy::expect_used,
    clippy::unnecessary_wraps,
    reason = "a test's failed `expect` is its failure; the scripted reads return `Result`s as the port does"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use agentlemancer_core::domain::{CardId, HarnessKind, SessionId};
use agentlemancer_core::ledger::{
    Coverage, Fact, FactSource, Installed, LaneCommand, LedgerBook, LedgerDemand, LedgerFacts,
    LedgerReading, LedgerRequestId, LedgerShown, LedgerTarget, Reason, SourceGeneration, Sourced,
};
use agentlemancer_core::ledger_driver::LedgerWake;
use agentlemancer_core::ports::fakes::{FakeLedgerHandle, FakeLedgerReader};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerReaders, LedgerRequest, LedgerStep, LedgerWatchPlan,
    ReadCost, Retry,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use agentlemancer_ui::{KeyCode, KeyEvent, KeyModifiers};

use super::github_lane_tests::HANG_GUARD;
use super::preview_lane_tests::{Agent, Rig, card};
use crate::ledger_lane::{LedgerInput, LedgerLane};
use crate::poll::Wake;
use crate::preview_lane::LaneClock;

/// The reader set of a test lane.
fn readers_of(readers: Vec<Box<dyn LedgerReader>>) -> LedgerReaders {
    LedgerReaders::new(readers)
        .unwrap_or_else(|duplicate| panic!("one reader per Harness: {duplicate}"))
}

/// The lane's clock in a test: a number the test stores; no real waiting.
struct TestClock(Arc<AtomicU64>);

impl LaneClock for TestClock {
    fn now(&self) -> ElapsedMillis {
        ElapsedMillis::new(self.0.load(Ordering::SeqCst))
    }

    fn wait_for(&self, _deadline: ElapsedMillis) -> Option<Duration> {
        None
    }
}

fn reading(generation: u64, turns: u64) -> LedgerReading {
    let mut facts = LedgerFacts::pending();
    facts.turns = Sourced::new(Fact::Exact(turns), FactSource::Transcript);
    LedgerReading {
        generation: SourceGeneration::new(generation),
        coverage: Coverage {
            bytes: 100,
            lines: 3,
            files: 1,
        },
        prices: None,
        facts,
        timing: agentlemancer_core::ledger::TimingEvidence::default(),
        timing_revision: 0,
    }
}

fn complete(r: &LedgerReading) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::Complete {
        reading: Box::new(r.clone()),
        cost: ReadCost::default(),
    })
}

fn chunk(r: &LedgerReading) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::InProgress {
        generation: r.generation,
        cost: ReadCost::default(),
        read: 1 << 20,
        total: Some(3 << 20),
    })
}

fn target(card: &CardId) -> LedgerTarget {
    LedgerTarget {
        card: card.clone(),
        folder: PathBuf::from("/work/project"),
    }
}

fn demand(request: u64, selected: Option<&CardId>, shown: &[&CardId]) -> LaneCommand {
    LaneCommand::Demand(LedgerDemand {
        request: LedgerRequestId::new(request),
        selected: selected.map(target),
        shown: shown.iter().map(|c| target(c)).collect(),
    })
}

fn sessions_read(handle: &FakeLedgerHandle) -> Vec<String> {
    handle
        .requests()
        .iter()
        .map(|r: &LedgerRequest| r.session.as_str().to_owned())
        .collect()
}

/// The real lane over a fake reader, with the wake channel in the test's hand.
struct Harness {
    lane: LedgerLane,
    handle: FakeLedgerHandle,
    wakes: Receiver<Wake>,
    clock: Arc<AtomicU64>,
}

impl Harness {
    fn new() -> Self {
        let (reader, handle) = FakeLedgerReader::new();
        let (wake, wakes) = mpsc::channel();
        let clock = Arc::new(AtomicU64::new(0));
        let lane = LedgerLane::spawn(
            readers_of(vec![Box::new(reader)]),
            None,
            Box::new(TestClock(clock.clone())),
            wake,
        );
        Self {
            lane,
            handle,
            wakes,
            clock,
        }
    }

    fn send(&self, command: LaneCommand) {
        self.lane
            .send(command)
            .unwrap_or_else(|error| panic!("the lane is running: {error}"));
    }

    fn at(&self, millis: u64) {
        self.clock.store(millis, Ordering::SeqCst);
    }

    /// Waits until the lane has applied everything sent so far and has nothing due at this
    /// instant, then answers every wake it produced, in order.
    fn settle(&self) -> Vec<LedgerWake> {
        let (answer, answered) = mpsc::channel();
        self.lane
            .sender()
            .send(LedgerInput {
                command: None,
                settle: Some(answer),
            })
            .unwrap_or_else(|error| panic!("the lane is running: {error}"));
        answered
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|error| panic!("the ledger lane did not settle: {error}"));
        self.drain()
    }

    fn drain(&self) -> Vec<LedgerWake> {
        let mut out = Vec::new();
        while let Ok(wake) = self.wakes.try_recv() {
            if let Wake::Ledger(wake) = wake {
                out.push(*wake);
            }
        }
        out
    }

    /// Waits for a wake `pick` accepts (a filesystem event: a state, not a time).
    fn wait_for(&self, pick: impl Fn(&LedgerWake) -> bool) -> LedgerWake {
        loop {
            match self.wakes.recv_timeout(HANG_GUARD) {
                Ok(Wake::Ledger(wake)) if pick(&wake) => return *wake,
                Ok(_) => {}
                Err(error) => panic!("the awaited ledger wake never came: {error}"),
            }
        }
    }
}

/// The shell's side of a wake, as `on_ledger` applies it to the book: for tests that want the
/// book's reading of what the lane said without a shell.
fn apply(book: &mut LedgerBook, wake: LedgerWake) -> Option<Installed> {
    match wake {
        LedgerWake::Answer(answer) => Some(book.install(answer)),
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
        LedgerWake::WatchUnavailable(_) => None,
    }
}

fn turns(book: &LedgerBook, card: &CardId) -> String {
    match book.shown(card) {
        LedgerShown::Read { reading, .. } => format!("read {:?}", reading.facts.turns.fact),
        LedgerShown::Stale { reading, .. } => format!("stale {:?}", reading.facts.turns.fact),
        LedgerShown::Pending { .. } => "pending".to_owned(),
        LedgerShown::Failed { reason, .. } => format!("failed {reason:?}"),
        LedgerShown::NotDemanded => "not demanded".to_owned(),
    }
}

#[test]
fn a6_selected_demand_is_read_before_shown_demand() {
    let h = Harness::new();
    let (selected, shown) = (card("selected"), card("shown"));
    h.handle
        .script(&selected.session, [complete(&reading(1, 3))]);
    h.handle.script(&shown.session, [complete(&reading(1, 4))]);
    h.send(demand(1, Some(&selected), &[&shown]));
    let wakes = h.settle();
    assert_eq!(sessions_read(&h.handle), ["selected", "shown"]);
    assert_eq!(
        wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::Answer(_)))
            .count(),
        2
    );
}

#[test]
fn a_wider_demand_reads_the_selected_first_then_the_shown_and_leaves_unchanged_sources_unread() {
    // ADR-0050 Rule 2 as ADR-0052 amends it (I24): the selected Card, then the agent rows an
    // immersive M list draws, each Card with its own 250 ms bound and its watch.
    let h = Harness::new();
    let (selected, first, second, third) = (card("selected"), card("a"), card("b"), card("c"));
    let r = reading(1, 3);
    for found in [&selected, &first, &second, &third] {
        h.handle
            .script(&found.session, [complete(&r), complete(&r)]);
    }
    h.send(demand(1, Some(&selected), &[&first, &second, &third]));
    h.settle();
    assert_eq!(
        sessions_read(&h.handle),
        ["selected", "a", "b", "c"],
        "the selected first, then the shown in the order given"
    );
    // A renewal over unchanged, watched sources reads nothing.
    h.send(demand(2, Some(&selected), &[&first, &second, &third]));
    h.at(5_000);
    h.settle();
    assert_eq!(
        sessions_read(&h.handle).len(),
        4,
        "an unchanged demanded source is not read again"
    );
    // A shown Card whose source changed is read again, and only it.
    h.send(LaneCommand::Dirty {
        card: second.clone(),
        topology: false,
    });
    h.at(6_000);
    h.settle();
    assert_eq!(sessions_read(&h.handle), ["selected", "a", "b", "c", "b"]);
}

#[test]
fn a6_a_demand_renewed_before_the_lane_runs_is_read_once() {
    let h = Harness::new();
    let (blocker, other) = (card("blocker"), card("other"));
    h.handle
        .script(&blocker.session, [complete(&reading(1, 1))]);
    h.handle.script(&other.session, [complete(&reading(1, 2))]);
    let (release, entered) = h.handle.hold();
    h.send(demand(1, Some(&blocker), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the blocker's read is in flight");
    // While it is held, three renewals of one demand queue up behind it.
    for request in 2..=4 {
        h.send(demand(request, Some(&blocker), &[&other]));
    }
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    h.settle();
    let reads = sessions_read(&h.handle);
    assert_eq!(
        reads.iter().filter(|s| *s == "other").count(),
        1,
        "three renewals are one read: {reads:?}"
    );
    assert_eq!(
        reads.iter().filter(|s| *s == "blocker").count(),
        1,
        "a renewal alone re-reads nothing while the source is watched: {reads:?}"
    );
}

#[test]
fn a6_a_cold_backfill_is_chunked_and_a_new_selection_preempts_it() {
    let h = Harness::new();
    let (a, b) = (card("a"), card("b"));
    let (ra, rb) = (reading(1, 9), reading(1, 2));
    h.handle
        .script(&a.session, [chunk(&ra), chunk(&ra), complete(&ra)]);
    h.handle.script(&b.session, [complete(&rb)]);
    let (release, entered) = h.handle.hold();
    h.send(demand(1, Some(&a), &[]));
    entered.recv_timeout(HANG_GUARD).expect("a's first chunk");
    // The selection moves while a's first chunk is in flight.
    h.send(demand(2, Some(&b), &[&a]));
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    h.settle();
    assert_eq!(
        sessions_read(&h.handle),
        ["a", "b", "a", "a"],
        "the selected Card's step runs between two chunks of the other"
    );
}

#[test]
fn a6_shutdown_does_not_wait_for_a_held_read() {
    let h = Harness::new();
    let a = card("a");
    h.handle.script(&a.session, [complete(&reading(1, 1))]);
    let (release, entered) = h.handle.hold();
    h.send(demand(1, Some(&a), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the read is in flight");
    // Dropping the lane sends `Shutdown` and returns: nothing joins a thread that is mid-read.
    let Harness { lane, handle, .. } = h;
    drop(lane);
    // The held read is still held: nobody waited for it.
    assert_eq!(handle.requests().len(), 1);
    drop(release);
}

#[test]
fn a6_an_unchanged_total_after_a_change_is_still_answered_so_the_change_clears() {
    let h = Harness::new();
    let a = card("a");
    let same = reading(1, 3);
    h.handle
        .script(&a.session, [complete(&same), complete(&same)]);
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    h.send(demand(1, Some(&a), &[]));
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &a), "read Exact(3)");
    // A change is heard; the refresh interval passes; the same totals come back.
    h.send(LaneCommand::Dirty {
        card: a.clone(),
        topology: false,
    });
    h.at(1_000);
    let wakes = h.settle();
    assert!(
        wakes.iter().any(|w| matches!(w, LedgerWake::Dirty { .. })),
        "{wakes:?}"
    );
    assert!(
        wakes.iter().any(|w| matches!(w, LedgerWake::Answer(_))),
        "the lane answers though the reading equals the held one: {wakes:?}"
    );
    for wake in wakes {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &a), "read Exact(3)");
}

#[test]
fn a6_a_held_chunk_whose_source_is_replaced_never_installs_its_old_result() {
    let h = Harness::new();
    let a = card("a");
    let (old, new) = (reading(1, 3), reading(2, 4));
    h.handle.script(&a.session, [complete(&old)]);
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    h.send(demand(1, Some(&a), &[]));
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &a), "read Exact(3)");

    // A change is heard and the refresh begins: the read is held *mid-read* and will answer with
    // the old bytes' totals.
    h.handle
        .script(&a.session, [complete(&old), complete(&new)]);
    let (release, entered) = h.handle.hold();
    h.send(LaneCommand::Dirty {
        card: a.clone(),
        topology: false,
    });
    h.at(1_000);
    h.send(demand(2, Some(&a), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the refresh is in flight");
    // The source is replaced while the read is in flight: the replacement's `Dirty` arrives.
    h.send(LaneCommand::Dirty {
        card: a.clone(),
        topology: true,
    });
    h.at(2_000);
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    // Lane order: an answer begun before a change is sent before that change's `Dirty` is drained,
    // so the old result is installed and then made stale at once; it is never current once the
    // change is heard, and the replacement's own read is what installs next.
    let mut shown = Vec::new();
    for wake in h.settle() {
        let was_dirty = matches!(wake, LedgerWake::Dirty { .. });
        apply(&mut book, wake);
        if was_dirty {
            shown.push(turns(&book, &a));
        }
    }
    assert_eq!(
        shown.first().map(String::as_str),
        Some("stale Exact(3)"),
        "the old totals are stale from the moment the change is heard: {shown:?}"
    );
    assert_eq!(
        turns(&book, &a),
        "read Exact(4)",
        "the replacement's own read installs"
    );
}

#[test]
fn a6_a_dirty_burst_is_one_refresh_per_interval() {
    let h = Harness::new();
    let a = card("a");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, [complete(&r), complete(&r), complete(&r)]);
    h.send(demand(1, Some(&a), &[]));
    h.settle();
    assert_eq!(h.handle.requests().len(), 1);
    for _ in 0..5 {
        h.send(LaneCommand::Dirty {
            card: a.clone(),
            topology: false,
        });
    }
    h.at(1_000);
    h.settle();
    assert_eq!(h.handle.requests().len(), 2, "five changes, one refresh");
    for _ in 0..3 {
        h.send(LaneCommand::Dirty {
            card: a.clone(),
            topology: false,
        });
    }
    h.at(1_100);
    h.settle();
    assert_eq!(
        h.handle.requests().len(),
        2,
        "inside the interval nothing is read"
    );
    h.at(1_300);
    h.settle();
    assert_eq!(h.handle.requests().len(), 3, "the next interval reads once");
}

#[test]
fn a6_a_change_heard_between_the_chunks_of_a_cold_build_never_installs_the_cycle_and_schedules_a_verified_rebuild()
 {
    let h = Harness::new();
    let a = card("a");
    let (old, new) = (reading(1, 9), reading(2, 4));
    h.handle
        .script(&a.session, [chunk(&old), complete(&old), complete(&new)]);
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    let (release, entered) = h.handle.hold();
    h.send(demand(1, Some(&a), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("chunk 1 is in flight");
    // The replacement is heard between the chunks.
    h.send(LaneCommand::Dirty {
        card: a.clone(),
        topology: false,
    });
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(
        turns(&book, &a),
        "pending",
        "the cycle's settling answer is not installed"
    );
    // No further event: the lane schedules the verified pass by itself after the interval.
    h.at(5_000);
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(h.handle.requests().len(), 3);
    assert_eq!(turns(&book, &a), "read Exact(4)");
}

#[test]
fn a6_a_card_left_undemanded_mid_cycle_is_restarted_with_a_forget() {
    let h = Harness::new();
    let a = card("a");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, [chunk(&r), chunk(&r), complete(&r)]);
    let (release, entered) = h.handle.hold();
    h.send(demand(1, Some(&a), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("chunk 1 is in flight");
    h.send(demand(2, None, &[]));
    h.send(demand(3, Some(&a), &[]));
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    h.settle();
    assert_eq!(
        h.handle.forgets(),
        vec![a.session.clone()],
        "the reader forgets before the cold restart"
    );
}

#[test]
fn a6_a_source_error_mid_cycle_ends_it() {
    let h = Harness::new();
    let a = card("a");
    let r = reading(1, 3);
    h.handle.script(
        &a.session,
        [
            chunk(&r),
            Err(LedgerReadError::Unreadable {
                retry: Retry::Terminal,
            }),
            complete(&r),
        ],
    );
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    h.send(demand(1, Some(&a), &[]));
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(h.handle.requests().len(), 2, "the error ended the cycle");
    assert_eq!(turns(&book, &a), "failed UnreadableSource");
    // A terminal failure is not retried by a renewal; a heard change starts a new cycle.
    h.send(demand(2, Some(&a), &[]));
    h.settle();
    assert_eq!(h.handle.requests().len(), 2);
    h.send(LaneCommand::Dirty {
        card: a.clone(),
        topology: false,
    });
    h.at(1_000);
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &a), "read Exact(3)");
}

#[test]
fn a6_a_watcher_that_cannot_watch_is_said_once_and_renewed_demands_reread() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let missing = dir.path().join("never-created");
    let h = Harness::new();
    let a = card("a");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, [complete(&r), complete(&r), complete(&r)]);
    h.handle.set_watch_plan(
        &a.session,
        LedgerWatchPlan {
            dirs: vec![missing.clone()],
            sources: vec![missing],
            containers: Vec::new(),
        },
    );
    h.send(demand(1, Some(&a), &[]));
    let wakes = h.settle();
    assert_eq!(
        wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::WatchUnavailable(_)))
            .count(),
        1,
        "a watch that fails twice is said once: {wakes:?}"
    );
    // Without a watcher every renewed demand re-reads.
    h.send(demand(2, Some(&a), &[]));
    h.at(1_000);
    h.settle();
    assert_eq!(h.handle.requests().len(), 2);
    h.send(demand(3, Some(&a), &[]));
    h.at(2_000);
    let wakes = h.settle();
    assert_eq!(h.handle.requests().len(), 3);
    assert!(
        !wakes
            .iter()
            .any(|w| matches!(w, LedgerWake::WatchUnavailable(_))),
        "never said twice"
    );
}

/// A reader whose reads are the fake's and whose watch plan is made from the real tree, as the
/// Claude reader's is: the nearest existing directory of every place a source can appear.
struct TreePlanned {
    inner: FakeLedgerReader,
    project: PathBuf,
}

impl LedgerReader for TreePlanned {
    fn harness(&self) -> HarnessKind {
        self.inner.harness()
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        self.inner.read(request)
    }

    fn watch_plan(&self, _request: &LedgerRequest) -> LedgerWatchPlan {
        let session = self.project.join("s1");
        let subagents = session.join("subagents");
        LedgerWatchPlan {
            dirs: [&self.project, &session, &subagents]
                .into_iter()
                .filter(|dir| dir.is_dir())
                .cloned()
                .collect(),
            sources: vec![self.project.join("s1.jsonl"), session, subagents.clone()],
            containers: vec![subagents],
        }
    }

    fn forget(&mut self, session: &SessionId) {
        LedgerReader::forget(&mut self.inner, session);
    }
}

#[test]
fn a6_the_watch_set_follows_sources_created_after_a_clean_reading() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let project = dir.path().join("projects").join("-w");
    std::fs::create_dir_all(&project).expect("the project folder");
    let session = project.join("s1");
    let subagents = session.join("subagents");
    let (inner, handle) = FakeLedgerReader::new();
    let (wake, wakes) = mpsc::channel();
    let clock = Arc::new(AtomicU64::new(0));
    let lane = LedgerLane::spawn(
        readers_of(vec![Box::new(TreePlanned {
            inner,
            project: project.clone(),
        })]),
        None,
        Box::new(TestClock(clock.clone())),
        wake,
    );
    let h = Harness {
        lane,
        handle,
        wakes,
        clock,
    };
    let a = card("s1");
    let r = reading(1, 1);
    h.handle
        .script(&a.session, (0..2).map(|_| complete(&r)).collect::<Vec<_>>());
    h.send(demand(1, Some(&a), &[]));
    h.settle();
    assert_eq!(
        h.handle.requests().len(),
        1,
        "a clean reading, no subagents"
    );

    // The Session's own folder appears: heard from the directory that exists, which re-plans and
    // so watches the new folder.
    std::fs::create_dir(&session).expect("the Session's folder");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    // The subagents folder appears inside the folder that was not watched when the demand began.
    std::fs::create_dir(&subagents).expect("the subagents folder");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    // A subagent transcript appears in a folder nothing in the demand mentions: heard.
    std::fs::write(subagents.join("agent-a.jsonl"), b"{}\n").expect("a subagent transcript");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    // It is deleted, and the folder with it: heard, and the plan falls back upward.
    std::fs::remove_file(subagents.join("agent-a.jsonl")).expect("removed");
    std::fs::remove_dir(&subagents).expect("removed");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    std::fs::remove_dir(&session).expect("removed");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
}

#[test]
fn a_watch_that_fails_once_is_planned_again_and_a_second_failure_ends_the_watching() {
    use crate::ledger_lane::Watch;
    let (commands, _inputs) = mpsc::channel();
    let mut watch = Watch::start(commands, None, crate::timing_input::NativeDirty::default());
    let dir = tempfile::tempdir().expect("a temp dir");
    let missing = dir.path().join("gone");
    let request = LedgerRequest {
        session: SessionId::new("s".to_owned()),
        folder: PathBuf::from("/w"),
        budget: agentlemancer_core::ports::ReadBudget::new(0),
    };
    let plan = |dirs: Vec<PathBuf>| LedgerWatchPlan {
        sources: dirs.clone(),
        dirs,
        containers: Vec::new(),
    };
    watch.arm(
        HarnessKind::ClaudeCode,
        &request,
        plan(vec![missing.clone()]),
    );
    assert_eq!(
        watch.take_failed().len(),
        1,
        "the first failure asks for a new plan"
    );
    assert_eq!(watch.take_unavailable(), None);
    watch.arm(
        HarnessKind::ClaudeCode,
        &request,
        plan(vec![dir.path().to_path_buf()]),
    );
    assert!(
        watch.take_failed().is_empty(),
        "the corrected plan is armed"
    );
    // Two failures in a row end it.
    watch.arm(
        HarnessKind::ClaudeCode,
        &request,
        plan(vec![missing.clone()]),
    );
    assert_eq!(watch.take_failed().len(), 1);
    watch.arm(HarnessKind::ClaudeCode, &request, plan(vec![missing]));
    assert!(watch.take_unavailable().is_some());
}

/// D17 through the thread, the channel and the clock: the lane's `Building`, then the identical
/// settling answer, must leave the book `Read` again.
fn rebuild_returns_to_read(configure: impl FnOnce(&Harness, &CardId), leave_and_return: bool) {
    let h = Harness::new();
    let a = card("a");
    let same = reading(1, 3);
    h.handle.script(&a.session, [complete(&same)]);
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    h.send(demand(1, Some(&a), &[]));
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &a), "read Exact(3)");
    configure(&h, &a);
    let mut request = 2;
    if leave_and_return {
        // The Card is deselected and reselected: its watch went, so it is read again.
        h.send(demand(request, None, &[]));
        h.settle();
        request += 1;
    }
    h.handle.script(&a.session, [chunk(&same), complete(&same)]);
    h.at(1_000);
    h.send(demand(request, Some(&a), &[]));
    let wakes = h.settle();
    assert!(
        wakes
            .iter()
            .any(|w| matches!(w, LedgerWake::Building { .. })),
        "a rebuild began under a held reading: {wakes:?}"
    );
    let mut seen = Vec::new();
    for wake in wakes {
        apply(&mut book, wake);
        seen.push(turns(&book, &a));
    }
    assert!(seen.contains(&"stale Exact(3)".to_owned()), "{seen:?}");
    assert_eq!(
        turns(&book, &a),
        "read Exact(3)",
        "the identical settlement is delivered, not suppressed as nothing new"
    );
}

#[test]
fn a6_an_unchanged_multi_chunk_verification_is_delivered_after_building() {
    rebuild_returns_to_read(|_, _| {}, true);
}

#[test]
fn a6_the_same_after_a_deselect_and_reselect() {
    let h = Harness::new();
    let a = card("a");
    let same = reading(1, 3);
    h.handle.script(&a.session, [complete(&same)]);
    let mut book = LedgerBook::new();
    book.demand(a.clone(), LedgerRequestId::new(1));
    h.send(demand(1, Some(&a), &[]));
    for wake in h.settle() {
        apply(&mut book, wake);
    }
    // The cycle itself is abandoned: deselected between its chunks, then reselected.
    h.send(demand(2, None, &[]));
    h.settle();
    let (release, entered) = h.handle.hold();
    h.handle
        .script(&a.session, [chunk(&same), chunk(&same), complete(&same)]);
    h.at(1_000);
    h.send(demand(3, Some(&a), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the first chunk is in flight");
    h.send(demand(4, None, &[]));
    h.send(demand(5, Some(&a), &[]));
    h.handle.unhold();
    release.send(()).expect("the held read is waiting");
    let wakes = h.settle();
    assert_eq!(
        wakes
            .iter()
            .filter(|w| matches!(w, LedgerWake::Building { .. }))
            .count(),
        1,
        "a restarted cycle over an entry that is already stale sends no second Building"
    );
    for wake in wakes {
        apply(&mut book, wake);
    }
    assert_eq!(h.handle.forgets(), vec![a.session.clone()]);
    assert_eq!(turns(&book, &a), "read Exact(3)");
}

#[test]
fn a6_the_same_with_watching_false() {
    rebuild_returns_to_read(|h, _| h.send(LaneCommand::Watching(false)), false);
}

// ---- the shell's cases ------------------------------------------------------------------------

/// The shell over two live agents with the production preview lane and a ledger lane over a fake
/// reader.
fn shell_rig(lane: impl FnOnce(mpsc::Sender<Wake>) -> LedgerLane) -> Rig {
    let mut rig = Rig::new(&[Agent::live("a", 5), Agent::live("b", 6)]);
    let wake = rig.sender.clone();
    if let Some(runtime) = rig.shell.runtime.as_mut() {
        runtime.cockpit.ledger = Some(lane(wake));
    }
    rig.tick();
    rig
}

fn the_book(rig: &Rig) -> &LedgerBook {
    rig.shell
        .runtime
        .as_ref()
        .map(|runtime| runtime.cockpit.facts.ledger())
        .expect("the rig has a runtime")
}

fn settle_ledger(rig: &mut Rig) {
    let lane_sender = rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.ledger.as_ref())
        .map(LedgerLane::sender)
        .expect("the rig has a ledger lane");
    let (answer, answered) = mpsc::channel();
    lane_sender
        .send(LedgerInput {
            command: None,
            settle: Some(answer),
        })
        .expect("the lane is running");
    answered
        .recv_timeout(HANG_GUARD)
        .expect("the ledger lane settles");
    while let Ok(wake) = rig.wakes.try_recv() {
        rig.serve(wake);
    }
}

fn fake_lane() -> (
    FakeLedgerHandle,
    impl FnOnce(mpsc::Sender<Wake>) -> LedgerLane,
) {
    let (reader, handle) = FakeLedgerReader::new();
    let clock = Arc::new(AtomicU64::new(0));
    (handle, move |wake| {
        LedgerLane::spawn(
            readers_of(vec![Box::new(reader)]),
            None,
            Box::new(TestClock(clock)),
            wake,
        )
    })
}

#[test]
fn a6_an_answer_of_an_older_generation_request_or_epoch_is_dropped() {
    let (handle, lane) = fake_lane();
    drop(handle);
    let mut rig = shell_rig(lane);
    let a = card("a");
    let serve = |rig: &mut Rig, wake: LedgerWake| rig.serve(Wake::Ledger(Box::new(wake)));
    let answer = |request: u64, epoch: u64, r: &LedgerReading| {
        LedgerWake::Answer(agentlemancer_core::ledger::LedgerAnswer {
            card: card("a"),
            validity: agentlemancer_core::ledger::Validity {
                request: LedgerRequestId::new(request),
                epoch: agentlemancer_core::ledger::LaneEpoch::new(epoch),
            },
            at: ElapsedMillis::new(1),
            outcome: Ok(r.clone()),
        })
    };
    // demand(1), demand(2), answer(1): nothing changed, the read is true.
    if let Some(runtime) = rig.shell.runtime.as_mut() {
        let book = runtime
            .cockpit
            .facts
            .ledger
            .get_or_insert_with(LedgerBook::new);
        book.demand(a.clone(), LedgerRequestId::new(1));
        book.demand(a.clone(), LedgerRequestId::new(2));
    }
    serve(&mut rig, answer(1, 0, &reading(2, 3)));
    assert_eq!(turns(the_book(&rig), &a), "read Exact(3)");
    // An older generation is dropped.
    serve(&mut rig, answer(1, 0, &reading(1, 9)));
    assert_eq!(turns(the_book(&rig), &a), "read Exact(3)");
    // A change heard: stale at once; an answer begun before it is dropped, one after it installs.
    serve(
        &mut rig,
        LedgerWake::Dirty {
            card: a.clone(),
            at: ElapsedMillis::new(5),
            epoch: agentlemancer_core::ledger::LaneEpoch::new(1),
        },
    );
    assert_eq!(turns(the_book(&rig), &a), "stale Exact(3)");
    serve(&mut rig, answer(1, 0, &reading(2, 8)));
    assert_eq!(turns(the_book(&rig), &a), "stale Exact(3)");
    serve(&mut rig, answer(1, 1, &reading(2, 4)));
    assert_eq!(turns(the_book(&rig), &a), "read Exact(4)");
}

#[test]
fn a6_a_failure_and_its_recovery_raise_one_notice_each_and_nothing_else() {
    let (_handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    let a = card("a");
    let notices = |rig: &Rig| {
        rig.shell
            .standing
            .iter()
            .filter(|n| n.summary.starts_with("ledger source"))
            .map(|n| n.summary.clone())
            .collect::<Vec<_>>()
    };
    if let Some(runtime) = rig.shell.runtime.as_mut() {
        runtime
            .cockpit
            .facts
            .ledger
            .get_or_insert_with(LedgerBook::new)
            .demand(a.clone(), LedgerRequestId::new(1));
    }
    let answer = |generation: u64, outcome: Result<LedgerReading, LedgerReadError>| {
        Wake::Ledger(Box::new(LedgerWake::Answer(
            agentlemancer_core::ledger::LedgerAnswer {
                card: card("a"),
                validity: agentlemancer_core::ledger::Validity {
                    request: LedgerRequestId::new(1),
                    epoch: agentlemancer_core::ledger::LaneEpoch::ZERO,
                },
                at: ElapsedMillis::new(generation),
                outcome,
            },
        )))
    };
    let bad = || Err(LedgerReadError::Malformed { line: 4 });
    rig.serve(answer(1, bad()));
    rig.serve(answer(1, bad()));
    assert_eq!(
        notices(&rig),
        ["ledger source failed"],
        "a repeated failure raises no second notice"
    );
    rig.serve(answer(2, Ok(reading(2, 3))));
    assert_eq!(
        notices(&rig),
        ["ledger source failed", "ledger source read again"]
    );
    assert_eq!(rig.shell.derived.cards.len(), 2, "no Card was touched");
}

#[test]
fn a_row_read_only_because_it_is_drawn_fails_without_a_notice() {
    use super::is_quiet_ledger_card;
    let (selected, subject, drawn, unsent) = (card("a"), card("i"), card("b"), card("x"));
    let sent = [target(&selected), target(&subject), target(&drawn)];
    let quiet =
        |found: &CardId| is_quiet_ledger_card(found, (Some(&selected), Some(&subject)), &sent);
    assert!(
        !quiet(&selected),
        "the selected agent's failure is a notice"
    );
    assert!(
        !quiet(&subject),
        "the open `I`'s subject's failure is a notice"
    );
    assert!(
        quiet(&drawn),
        "a row read only because it is drawn fails quietly"
    );
    assert!(
        !quiet(&unsent),
        "a Card nobody demanded through the shell keeps today's notice"
    );
}

#[test]
fn a6_input_is_answered_while_a_backfill_holds() {
    let (handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    let a = card("a");
    handle.script(&a.session, [complete(&reading(1, 3))]);
    let (release, entered) = handle.hold();
    // Selecting the agent demands its ledger: the read is in flight and stays held.
    rig.select("a");
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the selected agent's read is in flight");
    // Keys are answered by the shell's loop while the lane holds.
    let before = rig.shell.ui.selection().cloned();
    rig.key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
    rig.key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    assert_eq!(rig.shell.ui.selection().cloned(), before);
    rig.key(KeyEvent::new(KeyCode::Char('I'), KeyModifiers::NONE));
    assert!(
        rig.text().contains("ledger: Claude Code transcript"),
        "the info overlay answers with the ledger pending: {}",
        rig.text()
    );
    assert!(rig.text().contains("pending"), "{}", rig.text());
    handle.unhold();
    release.send(()).expect("the held read is waiting");
    settle_ledger(&mut rig);
    assert!(
        rig.text().contains("turns: 3 · exact"),
        "the read installed: {}",
        rig.text()
    );
}

#[test]
fn a6_a_lane_failure_leaves_catalog_and_state_untouched() {
    let mut rig = shell_rig(|_wake| LedgerLane::spawn_with(|_inputs| {}));
    let derived = rig.shell.derived.clone();
    let tracking = rig.shell.tracking.clone();
    let state_file = rig.shell.store.state_path().to_path_buf();
    let state_bytes = std::fs::read(&state_file).ok();
    rig.select("a");
    rig.nudge();
    rig.nudge();
    let stopped = rig
        .shell
        .standing
        .iter()
        .filter(|n| n.summary == "ledger stopped")
        .count();
    assert_eq!(stopped, 1, "the notice is said once");
    assert_eq!(rig.shell.derived.cards, derived.cards);
    assert_eq!(rig.shell.tracking, tracking);
    assert_eq!(std::fs::read(&state_file).ok(), state_bytes);
    // A Card demanded after the loss is unknown at once, never pending forever.
    assert!(
        matches!(
            the_book(&rig).shown(&card("a")),
            LedgerShown::Failed {
                reason: Reason::UnreadableSource,
                ..
            }
        ),
        "{:?}",
        the_book(&rig).shown(&card("a"))
    );
}

#[test]
fn a6_a_lane_that_ends_leaves_no_reading_current() {
    let (handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    let a = card("a");
    handle.script(&a.session, [complete(&reading(1, 3))]);
    rig.select("a");
    settle_ledger(&mut rig);
    assert_eq!(turns(the_book(&rig), &a), "read Exact(3)");
    // The lane ends behind the shell's back.
    if let Some(runtime) = rig.shell.runtime.as_ref()
        && let Some(lane) = &runtime.cockpit.ledger
    {
        lane.send(LaneCommand::Shutdown)
            .expect("the lane is running");
    }
    let started = std::time::Instant::now();
    while !rig
        .shell
        .runtime
        .as_ref()
        .and_then(|runtime| runtime.cockpit.ledger.as_ref())
        .is_some_and(LedgerLane::is_finished)
    {
        assert!(started.elapsed() < HANG_GUARD, "the lane ends");
        std::thread::yield_now();
    }
    rig.nudge();
    assert_eq!(
        turns(the_book(&rig), &a),
        "stale Exact(3)",
        "a held reading nobody keeps current is stale"
    );
}

// ---- one lane, several Harnesses (ADR-0050) -----------------------------------------------------

/// A lane over a Claude Code fake and an opencode fake, one handle each.
struct TwoHarnesses {
    lane: LedgerLane,
    claude: FakeLedgerHandle,
    opencode: FakeLedgerHandle,
    wakes: Receiver<Wake>,
}

impl TwoHarnesses {
    fn new() -> Self {
        let (claude_reader, claude) = FakeLedgerReader::new();
        let (opencode_reader, opencode) = FakeLedgerReader::speaking_for(HarnessKind::Opencode);
        let (wake, wakes) = mpsc::channel();
        let lane = LedgerLane::spawn(
            readers_of(vec![Box::new(claude_reader), Box::new(opencode_reader)]),
            None,
            Box::new(TestClock(Arc::new(AtomicU64::new(0)))),
            wake,
        );
        Self {
            lane,
            claude,
            opencode,
            wakes,
        }
    }

    fn settle(&self) -> Vec<LedgerWake> {
        let (answer, answered) = mpsc::channel();
        self.lane
            .sender()
            .send(LedgerInput {
                command: None,
                settle: Some(answer),
            })
            .unwrap_or_else(|error| panic!("the lane is running: {error}"));
        answered
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|error| panic!("the ledger lane did not settle: {error}"));
        let mut out = Vec::new();
        while let Ok(Wake::Ledger(wake)) = self.wakes.try_recv() {
            out.push(*wake);
        }
        out
    }
}

fn opencode_card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Opencode,
        session: SessionId::new(session.to_owned()),
    }
}

fn answered(wakes: &[LedgerWake]) -> Vec<&CardId> {
    wakes
        .iter()
        .filter_map(|wake| match wake {
            LedgerWake::Answer(answer) => Some(&answer.card),
            _ => None,
        })
        .collect()
}

#[test]
fn a_selected_opencode_card_is_read_before_a_shown_claude_card_each_by_its_own_reader() {
    let rig = TwoHarnesses::new();
    let (oc, cc) = (opencode_card("oc1"), card("cc1"));
    rig.opencode.script(&oc.session, [complete(&reading(1, 5))]);
    rig.claude.script(&cc.session, [complete(&reading(1, 6))]);
    rig.lane
        .send(demand(1, Some(&oc), &[&cc]))
        .expect("the lane is running");
    let wakes = rig.settle();
    assert_eq!(
        answered(&wakes),
        [&oc, &cc],
        "selected first, across Harnesses"
    );
    assert_eq!(sessions_read(&rig.opencode), ["oc1"]);
    assert_eq!(sessions_read(&rig.claude), ["cc1"]);
}

#[test]
fn a_card_is_watched_under_its_own_harness() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (dir.path().join("a"), dir.path().join("b"));
    std::fs::create_dir_all(&a).expect("a");
    std::fs::create_dir_all(&b).expect("b");
    let (a_source, b_source) = (a.join("source"), b.join("source"));
    std::fs::write(&a_source, "0").expect("a source");
    std::fs::write(&b_source, "0").expect("b source");
    let rig = TwoHarnesses::new();
    let (oc, cc) = (opencode_card("same"), card("same"));
    // The same Session id under two Harnesses: only the Card's Harness tells them apart.
    rig.opencode.set_watch_plan(
        &oc.session,
        LedgerWatchPlan {
            dirs: vec![a.clone()],
            sources: vec![a_source.clone()],
            containers: Vec::new(),
        },
    );
    rig.claude.set_watch_plan(
        &cc.session,
        LedgerWatchPlan {
            dirs: vec![b.clone()],
            sources: vec![b_source],
            containers: Vec::new(),
        },
    );
    rig.opencode.script(&oc.session, [complete(&reading(1, 1))]);
    rig.claude.script(&cc.session, [complete(&reading(1, 2))]);
    rig.lane
        .send(demand(1, Some(&oc), &[&cc]))
        .expect("the lane is running");
    rig.settle();
    std::fs::write(&a_source, "changed").expect("a change to the opencode source");
    loop {
        match rig.wakes.recv_timeout(HANG_GUARD) {
            Ok(Wake::Ledger(wake)) => {
                if let LedgerWake::Dirty { card, .. } = *wake {
                    assert_eq!(
                        card, oc,
                        "the change is the opencode Card's, never the Claude one's"
                    );
                    return;
                }
            }
            Ok(_) => {}
            Err(error) => panic!("the change was never heard: {error}"),
        }
    }
}

#[test]
fn an_opencode_build_of_ten_steps_never_holds_up_a_selected_claude_card() {
    let rig = TwoHarnesses::new();
    let (oc, cc) = (opencode_card("big"), card("cc1"));
    let r = reading(1, 9);
    let mut steps: Vec<_> = (0..10).map(|_| chunk(&r)).collect();
    steps.push(complete(&r));
    rig.opencode.script(&oc.session, steps);
    rig.claude.script(&cc.session, [complete(&reading(1, 2))]);
    let (release, entered) = rig.opencode.hold();
    rig.lane
        .send(demand(1, Some(&oc), &[]))
        .expect("the lane is running");
    entered.recv_timeout(HANG_GUARD).expect("the first step");
    // A Claude Card is selected while the opencode build is in flight.
    rig.lane
        .send(demand(2, Some(&cc), &[&oc]))
        .expect("the lane is running");
    rig.opencode.unhold();
    release.send(()).expect("the held step is waiting");
    let wakes = rig.settle();
    assert_eq!(
        answered(&wakes),
        [&cc, &oc],
        "the Claude Card is answered first; the opencode Card is pending until its Complete"
    );
    assert_eq!(
        sessions_read(&rig.opencode).len(),
        11,
        "ten steps of progress and the Complete"
    );
    let last = wakes
        .iter()
        .rev()
        .find_map(|wake| match wake {
            LedgerWake::Answer(answer) if answer.card == oc => Some(answer),
            _ => None,
        })
        .expect("the opencode Card's answer");
    assert!(last.outcome.is_ok(), "the Complete is delivered");
}

// ---- one lane, three Harnesses (slice 3, A2) ----------------------------------------------------

/// A lane over a Claude Code, an opencode and an omp fake, one handle each.
struct ThreeHarnesses {
    lane: LedgerLane,
    claude: FakeLedgerHandle,
    opencode: FakeLedgerHandle,
    omp: FakeLedgerHandle,
    wakes: Receiver<Wake>,
    clock: Arc<AtomicU64>,
}

impl ThreeHarnesses {
    fn new() -> Self {
        let (claude_reader, claude) = FakeLedgerReader::new();
        let (opencode_reader, opencode) = FakeLedgerReader::speaking_for(HarnessKind::Opencode);
        let (omp_reader, omp) = FakeLedgerReader::speaking_for(HarnessKind::Omp);
        let (wake, wakes) = mpsc::channel();
        let clock = Arc::new(AtomicU64::new(0));
        let lane = LedgerLane::spawn(
            readers_of(vec![
                Box::new(claude_reader),
                Box::new(opencode_reader),
                Box::new(omp_reader),
            ]),
            None,
            Box::new(TestClock(clock.clone())),
            wake,
        );
        Self {
            lane,
            claude,
            opencode,
            omp,
            wakes,
            clock,
        }
    }

    fn at(&self, millis: u64) {
        self.clock.store(millis, Ordering::SeqCst);
    }

    fn send(&self, command: LaneCommand) {
        self.lane
            .send(command)
            .unwrap_or_else(|error| panic!("the lane is running: {error}"));
    }

    fn settle(&self) -> Vec<LedgerWake> {
        let (answer, answered) = mpsc::channel();
        self.lane
            .sender()
            .send(LedgerInput {
                command: None,
                settle: Some(answer),
            })
            .unwrap_or_else(|error| panic!("the lane is running: {error}"));
        answered
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|error| panic!("the ledger lane did not settle: {error}"));
        let mut out = Vec::new();
        while let Ok(Wake::Ledger(wake)) = self.wakes.try_recv() {
            out.push(*wake);
        }
        out
    }
}

fn omp_card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::Omp,
        session: SessionId::new(session.to_owned()),
    }
}

#[test]
fn three_readers_one_lane_selected_first_across_every_harness_each_read_by_its_own() {
    let rig = ThreeHarnesses::new();
    let (om, cc, oc) = (omp_card("om1"), card("cc1"), opencode_card("oc1"));
    rig.omp.script(&om.session, [complete(&reading(1, 7))]);
    rig.claude.script(&cc.session, [complete(&reading(1, 6))]);
    rig.opencode.script(&oc.session, [complete(&reading(1, 5))]);
    rig.send(demand(1, Some(&om), &[&cc, &oc]));
    let wakes = rig.settle();
    assert_eq!(answered(&wakes), [&om, &cc, &oc]);
    assert_eq!(sessions_read(&rig.omp), ["om1"]);
    assert_eq!(sessions_read(&rig.claude), ["cc1"]);
    assert_eq!(sessions_read(&rig.opencode), ["oc1"]);
}

#[test]
fn a_superseding_demand_moves_the_selection_across_harnesses_and_a_renewed_one_is_read_once() {
    let rig = ThreeHarnesses::new();
    let (om, cc, oc) = (omp_card("om1"), card("cc1"), opencode_card("oc1"));
    let blocker = card("blocker");
    for (handle, card) in [(&rig.omp, &om), (&rig.claude, &cc), (&rig.opencode, &oc)] {
        handle.script(
            &card.session,
            [complete(&reading(1, 1)), complete(&reading(1, 1))],
        );
    }
    rig.claude
        .script(&blocker.session, [complete(&reading(1, 2))]);
    // The lane is busy with a held read, so the three demands below queue before it runs on: a
    // thread that is merely spawned could take the first of them before the others are sent.
    let (release, entered) = rig.claude.hold();
    rig.send(demand(1, Some(&blocker), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the blocker's read is in flight");
    // Three demands queued behind it are one: the newest (the opencode Card selected).
    rig.send(demand(2, Some(&om), &[&cc, &oc]));
    rig.send(demand(3, Some(&cc), &[&om, &oc]));
    rig.send(demand(4, Some(&oc), &[&om, &cc]));
    rig.claude.unhold();
    release.send(()).expect("the held read is waiting");
    let wakes = rig.settle();
    let first: Vec<&CardId> = answered(&wakes)
        .into_iter()
        .filter(|answered| **answered != blocker)
        .collect();
    assert_eq!(
        first.first().copied(),
        Some(&oc),
        "the newest selection first"
    );
    assert_eq!(first.len(), 3, "each Card answered once: {first:?}");
    for (handle, card) in [(&rig.omp, &om), (&rig.claude, &cc), (&rig.opencode, &oc)] {
        let reads = sessions_read(handle);
        assert_eq!(
            reads
                .iter()
                .filter(|s| **s == card.session.as_str())
                .count(),
            1,
            "coalesced per Card: {reads:?}"
        );
    }
}

#[test]
fn an_omp_build_of_ten_steps_never_holds_up_a_selected_claude_or_opencode_card() {
    let rig = ThreeHarnesses::new();
    let (om, cc, oc) = (omp_card("big"), card("cc1"), opencode_card("oc1"));
    let r = reading(1, 9);
    let mut steps: Vec<_> = (0..10).map(|_| chunk(&r)).collect();
    steps.push(complete(&r));
    rig.omp.script(&om.session, steps);
    rig.claude.script(&cc.session, [complete(&reading(1, 2))]);
    rig.opencode.script(&oc.session, [complete(&reading(1, 3))]);
    let (release, entered) = rig.omp.hold();
    rig.send(demand(1, Some(&om), &[]));
    entered
        .recv_timeout(HANG_GUARD)
        .expect("the first omp step");
    rig.send(demand(2, Some(&cc), &[&om, &oc]));
    rig.omp.unhold();
    release.send(()).expect("the held step is waiting");
    let wakes = rig.settle();
    let order = answered(&wakes);
    assert_eq!(order.first().copied(), Some(&cc), "{order:?}");
    assert!(
        order.contains(&&oc),
        "the opencode Card is answered: {order:?}"
    );
    assert_eq!(
        sessions_read(&rig.omp).len(),
        11,
        "ten steps and the Complete"
    );
}

#[test]
fn shutdown_during_a_cold_multi_chunk_omp_scan_waits_for_at_most_the_chunk_in_flight() {
    let rig = ThreeHarnesses::new();
    let om = omp_card("big");
    let r = reading(1, 9);
    let mut steps: Vec<_> = (0..50).map(|_| chunk(&r)).collect();
    steps.push(complete(&r));
    rig.omp.script(&om.session, steps);
    let (release, entered) = rig.omp.hold();
    rig.send(demand(1, Some(&om), &[]));
    entered.recv_timeout(HANG_GUARD).expect("the first chunk");
    rig.send(LaneCommand::Shutdown);
    rig.omp.unhold();
    release.send(()).expect("the held chunk is waiting");
    let started = std::time::Instant::now();
    while !rig.lane.is_finished() {
        assert!(started.elapsed() < HANG_GUARD, "the lane ends");
        std::thread::yield_now();
    }
    assert!(
        rig.omp.requests().len() <= 2,
        "the scan was not run to its end: {} reads",
        rig.omp.requests().len()
    );
}

#[test]
fn a_retriable_failure_then_recovery_and_a_terminal_one_are_told_apart_by_variant() {
    let rig = ThreeHarnesses::new();
    let om = omp_card("om1");
    let ok = reading(1, 4);
    rig.omp.script(
        &om.session,
        [
            Err(LedgerReadError::Unreadable {
                retry: Retry::Retriable,
            }),
            complete(&ok),
            Err(LedgerReadError::Malformed { line: 9 }),
        ],
    );
    let mut book = LedgerBook::new();
    book.demand(om.clone(), LedgerRequestId::new(1));
    rig.send(demand(1, Some(&om), &[]));
    let mut transitions = Vec::new();
    for wake in rig.settle() {
        if let Some(Installed::Accepted(Some(transition))) = apply(&mut book, wake) {
            transitions.push(transition);
        }
    }
    assert_eq!(
        transitions,
        [agentlemancer_core::ledger::Transition::Failed(
            Reason::UnreadableSource
        )],
        "a retriable failure is one transition"
    );
    // A heard change reads again: recovery, one transition.
    rig.at(1_000);
    rig.send(LaneCommand::Dirty {
        card: om.clone(),
        topology: false,
    });
    let mut recovered = Vec::new();
    for wake in rig.settle() {
        if let Some(Installed::Accepted(Some(transition))) = apply(&mut book, wake) {
            recovered.push(transition);
        }
    }
    assert_eq!(
        recovered,
        [agentlemancer_core::ledger::Transition::Recovered]
    );
    assert_eq!(turns(&book, &om), "read Exact(4)");
    // A terminal failure of the same Session, then.
    rig.at(2_000);
    rig.send(LaneCommand::Dirty {
        card: om.clone(),
        topology: false,
    });
    for wake in rig.settle() {
        apply(&mut book, wake);
    }
    assert_eq!(turns(&book, &om), "failed MalformedRecord");
}

#[test]
fn the_lane_boundary_names_each_failure_by_variant() {
    use crate::ledger_lane::LaneError;
    let reader = |error| LaneError::reader(HarnessKind::Omp, error);
    assert_eq!(
        reader(LedgerReadError::Unreadable {
            retry: Retry::Retriable
        })
        .retry(),
        Retry::Retriable
    );
    assert_eq!(reader(LedgerReadError::Absent).retry(), Retry::Retriable);
    assert_eq!(
        reader(LedgerReadError::Malformed { line: 3 }).retry(),
        Retry::Terminal
    );
    assert_eq!(LaneError::Ended.retry(), Retry::Terminal);
    // Words are fixed: a foreign path or the platform's own text is never part of them.
    let folder = LaneError::WatchFolder {
        path: PathBuf::from("/x/\u{1b}[31mred"),
    };
    assert_eq!(
        folder.to_string(),
        "a ledger source folder could not be watched"
    );
    assert_eq!(
        LaneError::WatchStart {
            detail: "\u{1b}[31mno inotify".to_owned()
        }
        .to_string(),
        "the ledger watcher could not start"
    );
    assert_eq!(
        reader(LedgerReadError::Absent).to_string(),
        "the Omp ledger reader failed"
    );
}

/// A reader that opens its source read-write and closes it at every read: the event a read-only
/// SQLite connection raises on `-wal` and `-shm`.
struct RwOpener {
    paths: std::collections::BTreeMap<SessionId, PathBuf>,
}

impl LedgerReader for RwOpener {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let path = self.paths.get(&request.session).expect("a known Session");
        let _opened = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .expect("the source");
        complete(&reading(1, 1))
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        let path = self.paths.get(&request.session).expect("a known Session");
        LedgerWatchPlan {
            dirs: path.parent().map(PathBuf::from).into_iter().collect(),
            sources: vec![path.clone()],
            containers: Vec::new(),
        }
    }

    fn forget(&mut self, _session: &SessionId) {}
}

/// Collects wakes into `heard` until `until` accepts one.
fn take(wakes: &Receiver<Wake>, heard: &mut Vec<LedgerWake>, until: &dyn Fn(&LedgerWake) -> bool) {
    loop {
        match wakes.recv_timeout(HANG_GUARD) {
            Ok(Wake::Ledger(wake)) => {
                let stop = until(&wake);
                heard.push(*wake);
                if stop {
                    return;
                }
            }
            Ok(_) => {}
            Err(error) => panic!("the awaited wake never came: {error}"),
        }
    }
}

#[test]
fn a_read_that_opens_and_closes_its_own_source_for_writing_never_dirties_it_and_a_real_append_does()
{
    // Rule Lw (ADR-0050): the lane's own read raised IN_CLOSE_WRITE on `-wal` and
    // dirtied the reading it had just made, forever.
    let dir = tempfile::tempdir().expect("a temp dir");
    let (a, b) = (card("a"), card("b"));
    let mut paths = std::collections::BTreeMap::new();
    for (card, name) in [(&a, "a"), (&b, "b")] {
        let folder = dir.path().join(name);
        std::fs::create_dir_all(&folder).expect("a folder");
        let path = folder.join("source");
        std::fs::write(&path, "0").expect("a source");
        paths.insert(card.session.clone(), path);
    }
    let (wake, wakes) = mpsc::channel();
    let lane = LedgerLane::spawn(
        readers_of(vec![Box::new(RwOpener {
            paths: paths.clone(),
        })]),
        None,
        Box::new(TestClock(Arc::new(AtomicU64::new(0)))),
        wake,
    );
    lane.send(demand(1, Some(&a), &[&b]))
        .expect("the lane is running");
    let (answer, answered_now) = mpsc::channel();
    lane.sender()
        .send(LedgerInput {
            command: None,
            settle: Some(answer),
        })
        .expect("the lane is running");
    answered_now
        .recv_timeout(HANG_GUARD)
        .expect("the lane settles");

    let mut heard: Vec<LedgerWake> = Vec::new();
    // B's own change is the barrier: the kernel queues events in order, so once B's append is
    // heard every event A's read raised before it has been delivered — or was dropped.
    let append = |path: &PathBuf| {
        use std::io::Write as _;
        std::fs::OpenOptions::new()
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(b"1"))
            .expect("an append");
    };
    append(&paths[&b.session]);
    take(
        &wakes,
        &mut heard,
        &|wake| matches!(wake, LedgerWake::Dirty { card, .. } if *card == b),
    );
    assert!(
        !heard
            .iter()
            .any(|wake| matches!(wake, LedgerWake::Dirty { card, .. } if *card == a)),
        "A's own read dirtied A: {heard:?}"
    );
    // And a real append to A's source is heard.
    append(&paths[&a.session]);
    take(
        &wakes,
        &mut heard,
        &|wake| matches!(wake, LedgerWake::Dirty { card, .. } if *card == a),
    );
}

#[test]
fn the_real_omp_and_claude_readers_share_one_lane() {
    use agentlemancer_agents::claude_code::ClaudeLedgerReader;
    use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};

    let dir = tempfile::tempdir().expect("a temp dir");
    // Constructed: one omp Session (title slot, header, a human prompt and a request) and one
    // Claude Code transcript (a typed prompt).
    let agent = dir.path().join("agent");
    let omp_id = "0c0c0c0c-0000-7000-8000-000000000001";
    let slug = agent.join("sessions").join("-w");
    std::fs::create_dir_all(&slug).expect("the slug folder");
    let lines = [
        r#"{"type":"title","v":1,"title":"","updatedAt":"2026-02-01T00:00:00.000Z","pad":"          "}"#.to_owned(),
        format!(r#"{{"type":"session","version":3,"id":"{omp_id}","timestamp":"2026-02-01T00:00:00.000Z","cwd":"/w"}}"#),
        r#"{"type":"message","id":"a0000001","parentId":null,"timestamp":"2026-02-01T00:00:01.000Z","message":{"role":"user","content":[{"type":"text","text":"x"}],"attribution":"user"}}"#.to_owned(),
    ];
    std::fs::write(
        slug.join(format!("2026-02-01T00-00-00-000Z_{omp_id}.jsonl")),
        lines.join("\n") + "\n",
    )
    .expect("the omp session");
    let claude_home = dir.path().join("claude");
    let claude_id = "11111111-2222-4333-8444-555555555555";
    let project = claude_home.join("projects").join("-w");
    std::fs::create_dir_all(&project).expect("the project folder");
    std::fs::write(
        project.join(format!("{claude_id}.jsonl")),
        format!(
            "{{\"type\":\"user\",\"sessionId\":\"{claude_id}\",\"uuid\":\"u1\",\"isSidechain\":false,\"origin\":{{\"kind\":\"human\"}},\"promptSource\":\"typed\",\"message\":{{\"role\":\"user\",\"content\":\"hi\"}}}}\n"
        ),
    )
    .expect("the transcript");

    let (wake, wakes) = mpsc::channel();
    let lane = LedgerLane::spawn(
        readers_of(vec![
            Box::new(ClaudeLedgerReader::new(claude_home)),
            Box::new(OmpLedgerReader::new(OmpLedgerRoots { agent_dir: agent })),
        ]),
        None,
        Box::new(TestClock(Arc::new(AtomicU64::new(0)))),
        wake,
    );
    let (om, cc) = (omp_card(omp_id), card(claude_id));
    lane.send(demand(1, Some(&om), &[&cc]))
        .expect("the lane is running");
    let (answer, answered_now) = mpsc::channel();
    lane.sender()
        .send(LedgerInput {
            command: None,
            settle: Some(answer),
        })
        .expect("the lane is running");
    answered_now
        .recv_timeout(HANG_GUARD)
        .expect("the lane settles");
    let mut turns_of = std::collections::BTreeMap::new();
    while let Ok(Wake::Ledger(wake)) = wakes.try_recv() {
        if let LedgerWake::Answer(answer) = *wake {
            let reading = answer.outcome.expect("both Sessions read");
            turns_of.insert(answer.card.harness, reading.facts.turns.fact);
        }
    }
    assert_eq!(turns_of.get(&HarnessKind::Omp), Some(&Fact::Exact(1)));
    assert_eq!(
        turns_of.get(&HarnessKind::ClaudeCode),
        Some(&Fact::Exact(1))
    );
}

/// A fork and the ancestor it names, built under a private root for one real reader.
struct ForkEstate {
    reader: Box<dyn LedgerReader>,
    fork: CardId,
    folder: &'static str,
    ancestor: Ancestor,
}

/// The ancestor a fork names.
struct Ancestor {
    /// Where its transcript is (or would be).
    parent: PathBuf,
    /// Its bytes, for the case where it appears later.
    parent_bytes: Vec<u8>,
}

/// Claude Code's live fork `9dea9fe7` and its parent `db76f45b` (committed cut of a real run).
fn claude_fork_estate(root: &std::path::Path, with_parent: bool) -> ForkEstate {
    use agentlemancer_agents::claude_code::{ClaudeLedgerReader, project_dir_name};
    const FOLDER: &str = "/work/project-c570b666";
    const PARENT: &str = "db76f45b-540d-48a3-a8b3-b9ce0809fffc";
    const FORK: &str = "9dea9fe7-cebc-4cdc-9639-956df669a82e";
    let slug = project_dir_name(std::path::Path::new(FOLDER));
    let native = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/claude-ledger-live/projects")
        .join(&slug);
    let home = root.join("claude");
    let project = home.join("projects").join(&slug);
    std::fs::create_dir_all(&project).expect("the project folder");
    std::fs::copy(
        native.join(format!("{FORK}.jsonl")),
        project.join(format!("{FORK}.jsonl")),
    )
    .expect("the fork");
    let parent = project.join(format!("{PARENT}.jsonl"));
    let parent_bytes = std::fs::read(native.join(format!("{PARENT}.jsonl"))).expect("the parent");
    if with_parent {
        std::fs::write(&parent, &parent_bytes).expect("the parent");
    }
    ForkEstate {
        reader: Box::new(ClaudeLedgerReader::new(home)),
        fork: card(FORK),
        folder: FOLDER,
        ancestor: Ancestor {
            parent,
            parent_bytes,
        },
    }
}

/// omp's native fork `O2` and its parent `O1`, each cut to its first lines.
fn omp_fork_estate(root: &std::path::Path, with_parent: bool) -> ForkEstate {
    use agentlemancer_agents::omp::{OmpLedgerReader, OmpLedgerRoots};
    const SLUG: &str = "-work-project-59cf08a9";
    const O1_FILE: &str = "2026-01-25T09-44-04-755Z_019bf48a-0593-72b1-867d-b3cf18bdbd00.jsonl";
    const O2: &str = "019bf833-3ed3-77ff-895f-6e4562ecbb36";
    const O2_FILE: &str = "2026-01-26T02-47-46-643Z_019bf833-3ed3-77ff-895f-6e4562ecbb36.jsonl";
    let native = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agentlemancer-agents/tests/fixtures/omp-ledger/sessions")
        .join(SLUG);
    let cut = |file: &str, lines: usize| -> Vec<u8> {
        std::fs::read(native.join(file))
            .expect("a native session")
            .split_inclusive(|b| *b == b'\n')
            .take(lines)
            .flatten()
            .copied()
            .collect()
    };
    let agent = root.join("agent");
    let slug = agent.join("sessions").join(SLUG);
    std::fs::create_dir_all(&slug).expect("the slug folder");
    std::fs::write(slug.join(O2_FILE), cut(O2_FILE, 12)).expect("the fork");
    let parent = slug.join(O1_FILE);
    let parent_bytes = cut(O1_FILE, 20);
    if with_parent {
        std::fs::write(&parent, &parent_bytes).expect("the parent");
    }
    ForkEstate {
        reader: Box::new(OmpLedgerReader::new(OmpLedgerRoots { agent_dir: agent })),
        fork: omp_card(O2),
        folder: "/work/project-59cf08a9",
        ancestor: Ancestor {
            parent,
            parent_bytes,
        },
    }
}

/// Rule Ar at the lane (ADR-0050, round-2 F-1): a fork read cold has its ancestor armed
/// before the reading is published, so what then happens to the ancestor is heard as a change of
/// the fork's Card. `change` runs after the lane has settled on the cold read; the fork's `Dirty`
/// is awaited (bounded by [`HANG_GUARD`]).
fn ancestor_change_is_heard(
    make: fn(&std::path::Path, bool) -> ForkEstate,
    with_parent: bool,
    change: impl FnOnce(&Ancestor),
) {
    let dir = tempfile::tempdir().expect("a temp dir");
    let estate = make(dir.path(), with_parent);
    let (wake, wakes) = mpsc::channel();
    let ForkEstate {
        reader,
        fork,
        folder,
        ancestor,
    } = estate;
    let lane = LedgerLane::spawn(
        readers_of(vec![reader]),
        None,
        Box::new(TestClock(Arc::new(AtomicU64::new(0)))),
        wake,
    );
    lane.send(LaneCommand::Demand(LedgerDemand {
        request: LedgerRequestId::new(1),
        selected: Some(LedgerTarget {
            card: fork.clone(),
            folder: PathBuf::from(folder),
        }),
        shown: Vec::new(),
    }))
    .expect("the lane is running");
    let (answer, answered_now) = mpsc::channel();
    lane.sender()
        .send(LedgerInput {
            command: None,
            settle: Some(answer),
        })
        .expect("the lane is running");
    answered_now
        .recv_timeout(HANG_GUARD)
        .expect("the lane settles");
    let mut heard: Vec<LedgerWake> = Vec::new();
    while let Ok(Wake::Ledger(wake)) = wakes.try_recv() {
        heard.push(*wake);
    }
    assert!(
        heard
            .iter()
            .any(|w| matches!(w, LedgerWake::Answer(a) if a.card == fork && a.outcome.is_ok())),
        "the cold fork was read: {heard:?}"
    );
    change(&ancestor);
    take(
        &wakes,
        &mut heard,
        &|wake| matches!(wake, LedgerWake::Dirty { card, .. } if *card == fork),
    );
}

fn every_change_to_a_forks_ancestor_is_heard(make: fn(&std::path::Path, bool) -> ForkEstate) {
    use std::io::Write as _;
    ancestor_change_is_heard(make, true, |ancestor| {
        std::fs::OpenOptions::new()
            .append(true)
            .open(&ancestor.parent)
            .and_then(|mut file| file.write_all(b"\n"))
            .expect("an append to the ancestor");
    });
    ancestor_change_is_heard(make, true, |ancestor| {
        std::fs::remove_file(&ancestor.parent).expect("the ancestor removed");
    });
    ancestor_change_is_heard(make, false, |ancestor| {
        std::fs::write(&ancestor.parent, &ancestor.parent_bytes).expect("the ancestor appears");
    });
}

#[test]
fn a_cold_claude_forks_ancestor_is_heard_when_it_changes_is_removed_or_appears() {
    every_change_to_a_forks_ancestor_is_heard(claude_fork_estate);
}

#[test]
fn a_cold_omp_forks_ancestor_is_heard_when_it_changes_is_removed_or_appears() {
    every_change_to_a_forks_ancestor_is_heard(omp_fork_estate);
}

/// `make`'s estate, its ancestor moved to a folder beside the fork's own that exists before the
/// lane starts and is empty: the locator searches it, so a parent created there is the fork's
/// ancestor (round-3 F-3: only the fork's own folder was watched).
fn in_a_sibling_folder(
    make: fn(&std::path::Path, bool) -> ForkEstate,
    root: &std::path::Path,
    with_parent: bool,
    siblings_of: &std::path::Path,
    sibling: &str,
) -> ForkEstate {
    let mut estate = make(root, with_parent);
    let sibling = siblings_of.join(sibling);
    std::fs::create_dir_all(&sibling).expect("the sibling folder");
    let name = estate.ancestor.parent.file_name().expect("a file name");
    let moved = sibling.join(name);
    if with_parent {
        std::fs::rename(&estate.ancestor.parent, &moved).expect("the ancestor moved");
    }
    estate.ancestor.parent = moved;
    estate
}

fn claude_sibling_estate(root: &std::path::Path, with_parent: bool) -> ForkEstate {
    in_a_sibling_folder(
        claude_fork_estate,
        root,
        with_parent,
        &root.join("claude/projects"),
        "-work-another-project",
    )
}

fn omp_sibling_estate(root: &std::path::Path, with_parent: bool) -> ForkEstate {
    in_a_sibling_folder(
        omp_fork_estate,
        root,
        with_parent,
        &root.join("agent/sessions"),
        "-work-another-slug",
    )
}

#[test]
fn a_claude_ancestor_created_in_an_existing_sibling_project_is_heard() {
    ancestor_change_is_heard(claude_sibling_estate, false, |ancestor| {
        std::fs::write(&ancestor.parent, &ancestor.parent_bytes).expect("the ancestor appears");
    });
}

#[test]
fn an_omp_ancestor_created_in_an_existing_sibling_slug_is_heard() {
    ancestor_change_is_heard(omp_sibling_estate, false, |ancestor| {
        std::fs::write(&ancestor.parent, &ancestor.parent_bytes).expect("the ancestor appears");
    });
}

#[test]
fn an_ancestor_that_lives_in_a_sibling_folder_is_heard_when_it_changes() {
    use std::io::Write as _;
    for make in [claude_sibling_estate, omp_sibling_estate] {
        ancestor_change_is_heard(make, true, |ancestor| {
            std::fs::OpenOptions::new()
                .append(true)
                .open(&ancestor.parent)
                .and_then(|mut file| file.write_all(b"\n"))
                .expect("an append to the ancestor");
        });
    }
}

// ---- A7 (I29): a first read's progress, through the real lane, channel, shell and frame -------

fn progress(generation: u64, read: u64, total: Option<u64>) -> Result<LedgerStep, LedgerReadError> {
    Ok(LedgerStep::InProgress {
        generation: SourceGeneration::new(generation),
        cost: ReadCost::default(),
        read,
        total,
    })
}

/// Whether the frame says `reading` followed by a number (`reading 38%`).
fn says_reading_number(text: &str) -> bool {
    text.match_indices("reading ")
        .any(|(at, word)| text[at + word.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

/// Serves every wake the lane has sent so far to the shell.
fn serve_pending(rig: &mut Rig) {
    while let Ok(wake) = rig.wakes.try_recv() {
        rig.serve(wake);
    }
}

fn presented(rig: &mut Rig, mode: agentlemancer_ui::ThemeMode) {
    rig.shell.ui.set_mode(mode);
    rig.nudge();
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "one first read walked through every step, both presentations"
)]
fn a7_a_first_read_shows_reading_and_its_percent_then_the_vitals_in_both_presentations() {
    for mode in [
        agentlemancer_ui::ThemeMode::Plain,
        agentlemancer_ui::ThemeMode::Immersive,
    ] {
        let (reader, handle) = FakeLedgerReader::new();
        let clock = Arc::new(AtomicU64::new(0));
        let lane_clock = clock.clone();
        let mut rig = shell_rig(move |wake| {
            LedgerLane::spawn(
                readers_of(vec![Box::new(reader)]),
                None,
                Box::new(TestClock(lane_clock)),
                wake,
            )
        });
        presented(&mut rig, mode);
        let a = card("a");
        handle.script(
            &a.session,
            [
                progress(1, 0, Some(1_000)),
                progress(1, 380, Some(1_000)),
                progress(1, 1_000, Some(1_000)),
                complete(&reading(1, 3)),
            ],
        );
        let (release, entered) = handle.hold();
        rig.select("a");
        entered
            .recv_timeout(HANG_GUARD)
            .expect("the first chunk is in flight");
        assert!(
            !says_reading_number(&rig.text()),
            "nothing is shown before the read reports ({mode:?}): {}",
            rig.text()
        );
        for words in ["reading 0%", "reading 38%", "reading 100%"] {
            release.send(()).expect("the held read is waiting");
            entered
                .recv_timeout(HANG_GUARD)
                .expect("the next read is in flight");
            serve_pending(&mut rig);
            let text = rig.text();
            assert!(
                text.contains(words),
                "{words:?} on the rendered surface ({mode:?}): {text}"
            );
            rig.key(KeyEvent::new(KeyCode::Char('I'), KeyModifiers::NONE));
            assert!(
                rig.text().contains(words),
                "{words:?} in `I` ({mode:?}): {}",
                rig.text()
            );
            rig.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        }
        handle.unhold();
        release.send(()).expect("the held read is waiting");
        settle_ledger(&mut rig);
        let text = rig.text();
        assert!(
            !text.contains("reading"),
            "once the read is held the vitals replace the progress ({mode:?}): {text}"
        );
        assert_eq!(
            sessions_read(&handle)
                .iter()
                .filter(|session| *session == "a")
                .count(),
            4,
            "the reader was called once per scripted step: nothing is read for progress"
        );

        // A refresh under a held reading shows the held vitals, never `reading`.
        handle.script(
            &a.session,
            [progress(1, 10, Some(2_000)), complete(&reading(1, 4))],
        );
        let (release, entered) = handle.hold();
        rig.shell
            .ui
            .select(agentlemancer_ui::Selection::Card(a.clone()));
        if let Some(lane) = rig
            .shell
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.cockpit.ledger.as_ref())
        {
            clock.store(1_000, Ordering::SeqCst);
            lane.send(LaneCommand::Dirty {
                card: a.clone(),
                topology: false,
            })
            .expect("the lane is running");
        }
        entered
            .recv_timeout(HANG_GUARD)
            .expect("the refresh's read is in flight");
        serve_pending(&mut rig);
        assert!(
            !rig.text().contains("reading"),
            "a refresh never shows `reading` ({mode:?}): {}",
            rig.text()
        );
        handle.unhold();
        release.send(()).expect("the held read is waiting");
        settle_ledger(&mut rig);
        assert!(!rig.text().contains("reading"), "{}", rig.text());
    }
}

#[test]
fn a7_a_first_read_that_moves_between_sources_says_reading_with_no_number() {
    let (handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    presented(&mut rig, agentlemancer_ui::ThemeMode::Immersive);
    let a = card("a");
    handle.script(
        &a.session,
        [
            progress(1, 100, Some(1_000)),
            progress(1, 200, Some(2_000)),
            complete(&reading(1, 3)),
        ],
    );
    let (release, entered) = handle.hold();
    rig.select("a");
    entered.recv_timeout(HANG_GUARD).expect("the first chunk");
    release.send(()).expect("the held read is waiting");
    entered.recv_timeout(HANG_GUARD).expect("the second chunk");
    serve_pending(&mut rig);
    assert!(rig.text().contains("reading 10%"), "{}", rig.text());
    release.send(()).expect("the held read is waiting");
    entered.recv_timeout(HANG_GUARD).expect("the completion");
    serve_pending(&mut rig);
    let text = rig.text();
    assert!(
        text.contains("reading") && !says_reading_number(&text),
        "a total that changed under the read is `reading` with no number: {text}"
    );
    handle.unhold();
    release.send(()).expect("the held read is waiting");
    settle_ledger(&mut rig);
}

#[test]
fn a7_a_failed_first_read_shows_unknown_and_its_notice_never_a_frozen_percentage() {
    let (handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    presented(&mut rig, agentlemancer_ui::ThemeMode::Immersive);
    let a = card("a");
    handle.script(
        &a.session,
        [
            progress(1, 380, Some(1_000)),
            Err(LedgerReadError::Malformed { line: 4 }),
        ],
    );
    let (release, entered) = handle.hold();
    rig.select("a");
    entered.recv_timeout(HANG_GUARD).expect("the first chunk");
    release.send(()).expect("the held read is waiting");
    entered.recv_timeout(HANG_GUARD).expect("the failing read");
    serve_pending(&mut rig);
    assert!(rig.text().contains("reading 38%"), "{}", rig.text());
    handle.unhold();
    release.send(()).expect("the held read is waiting");
    settle_ledger(&mut rig);
    assert!(
        !rig.text().contains("reading"),
        "a failed first read freezes no percentage: {}",
        rig.text()
    );
    assert!(
        rig.shell
            .standing
            .iter()
            .any(|notice| notice.summary == "ledger source failed"),
        "the failure's notice is raised: {:?}",
        rig.shell.standing
    );
}

#[test]
fn a7_an_undemanded_card_is_never_read_for_progress_and_shows_none() {
    let (handle, lane) = fake_lane();
    let mut rig = shell_rig(lane);
    presented(&mut rig, agentlemancer_ui::ThemeMode::Plain);
    let (a, b) = (card("a"), card("b"));
    handle.script(
        &a.session,
        [progress(1, 380, Some(1_000)), complete(&reading(1, 3))],
    );
    handle.script(
        &b.session,
        [progress(1, 500, Some(1_000)), complete(&reading(1, 2))],
    );
    rig.select("a");
    settle_ledger(&mut rig);
    assert!(
        sessions_read(&handle).iter().all(|session| session == "a"),
        "plain demands the selected Card only: {:?}",
        sessions_read(&handle)
    );
    assert!(!rig.text().contains("reading 50%"), "{}", rig.text());
}

// ---- the timing wrapper on the real lane: native reads only when something proves a need --------

impl Harness {
    /// The real lane with every reader wrapped in the timing composition over `events_root`.
    fn with_events(events_root: PathBuf) -> Self {
        let (reader, handle) = FakeLedgerReader::new();
        let (wake, wakes) = mpsc::channel();
        let clock = Arc::new(AtomicU64::new(0));
        let lane = LedgerLane::spawn(
            readers_of(vec![Box::new(reader)]),
            Some(events_root),
            Box::new(TestClock(clock.clone())),
            wake,
        );
        Self {
            lane,
            handle,
            wakes,
            clock,
        }
    }
}

/// A watch plan over `dir` for a Session whose only source is `dir/s.jsonl`.
fn plan_over(dir: &std::path::Path) -> LedgerWatchPlan {
    LedgerWatchPlan {
        dirs: vec![dir.to_path_buf()],
        sources: vec![dir.join("s.jsonl")],
        containers: Vec::new(),
    }
}

fn a_hook_line(session: &str, at: i64) -> String {
    format!(
        "{{\"v\":1,\"program\":\"{}\",\"session\":\"{session}\",\"kind\":\"PostToolUse\",\"cwd\":\"/w\",\"pane\":null,\"at\":{at},\"pid\":1,\"tool_use_id\":\"t{at}\",\"duration_ms\":5}}\n",
        HarnessKind::ClaudeCode.wire_name()
    )
}

fn answers(wakes: &[LedgerWake]) -> usize {
    wakes
        .iter()
        .filter(|w| matches!(w, LedgerWake::Answer(_)))
        .count()
}

#[test]
fn timing_an_event_only_change_recomposes_and_a_native_change_reads_the_native_sources() {
    let native = tempfile::tempdir().expect("a temp dir");
    let events = tempfile::tempdir().expect("a temp dir");
    let h = Harness::with_events(events.path().to_path_buf());
    let a = card("s");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, (0..3).map(|_| complete(&r)).collect::<Vec<_>>());
    h.handle
        .set_watch_plan(&a.session, plan_over(native.path()));
    h.send(demand(1, Some(&a), &[]));
    h.settle();
    assert_eq!(h.handle.requests().len(), 1, "the first read is native");

    // A hook event for the Card: only the event history changed.
    let log = agentlemancer_event_log::EventLog::existing(events.path().to_path_buf());
    let file = log.event_file(HarnessKind::ClaudeCode.wire_name(), &a.session);
    std::fs::write(&file, a_hook_line("s", 1)).expect("an event line");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    h.at(10_000);
    let wakes = h.settle();
    assert!(
        answers(&wakes) >= 1,
        "the composition is answered again: {wakes:?}"
    );
    assert_eq!(
        h.handle.requests().len(),
        1,
        "an event-only change reads no native content"
    );

    // The same again, then a native change: only the latter reads the native sources.
    std::fs::write(&file, [a_hook_line("s", 1), a_hook_line("s", 2)].concat()).expect("a line");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    h.at(20_000);
    h.settle();
    assert_eq!(h.handle.requests().len(), 1, "still no native read");
    std::fs::write(native.path().join("s.jsonl"), b"{}\n").expect("a native change");
    h.wait_for(|w| matches!(w, LedgerWake::Dirty { .. }));
    h.at(30_000);
    h.settle();
    assert_eq!(
        h.handle.requests().len(),
        2,
        "a heard native change validates the native sources"
    );
}

#[test]
fn timing_a_card_deselected_and_selected_again_reads_the_native_sources_again() {
    let native = tempfile::tempdir().expect("a temp dir");
    let events = tempfile::tempdir().expect("a temp dir");
    let h = Harness::with_events(events.path().to_path_buf());
    let a = card("s");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, (0..3).map(|_| complete(&r)).collect::<Vec<_>>());
    h.handle
        .set_watch_plan(&a.session, plan_over(native.path()));
    h.send(demand(1, Some(&a), &[]));
    h.settle();
    assert_eq!(h.handle.requests().len(), 1);
    // Nobody is demanded: the Card is unwatched, so a change to its sources goes unheard.
    h.send(demand(2, None, &[]));
    h.at(5_000);
    h.settle();
    std::fs::write(native.path().join("s.jsonl"), b"{}\n").expect("an unheard change");
    h.send(demand(3, Some(&a), &[]));
    h.at(10_000);
    h.settle();
    assert_eq!(
        h.handle.requests().len(),
        2,
        "a reselected Card is validated, not served from the kept reading"
    );
}

#[test]
fn timing_without_a_watcher_every_renewed_demand_reads_the_native_sources() {
    let events = tempfile::tempdir().expect("a temp dir");
    let missing = events.path().join("never-created");
    let h = Harness::with_events(events.path().to_path_buf());
    let a = card("s");
    let r = reading(1, 3);
    h.handle
        .script(&a.session, (0..3).map(|_| complete(&r)).collect::<Vec<_>>());
    h.handle.set_watch_plan(
        &a.session,
        LedgerWatchPlan {
            dirs: vec![missing.clone()],
            sources: vec![missing],
            containers: Vec::new(),
        },
    );
    h.send(demand(1, Some(&a), &[]));
    let wakes = h.settle();
    assert!(
        wakes
            .iter()
            .any(|w| matches!(w, LedgerWake::WatchUnavailable(_))),
        "{wakes:?}"
    );
    h.send(demand(2, Some(&a), &[]));
    h.at(1_000);
    h.settle();
    h.send(demand(3, Some(&a), &[]));
    h.at(2_000);
    h.settle();
    assert_eq!(
        h.handle.requests().len(),
        3,
        "nothing proves the native sources unchanged without a watcher"
    );
}
