//! Arc 20 slice 1, acceptance A3 (L1.3): the ledger's facts and their quality
//! (`agentlemancer_core::ledger`), and the ledger's separation from every state.
//!
//! Two claims. (1) A negative, non-finite, overflowing or incomplete fact is never `Exact` —
//! wherever a number enters (`Usd::from_native`, `Span::from_native`), wherever two parts are
//! added (`Fact::plus`) and wherever a fact is derived from others (`cached`, `context_left`).
//! (2) A changing ledger leaves an identical activity world's state and attendance unchanged: the
//! same plain-data world reconciled before and after the ledger book installs different readings
//! derives the same states, reasons and seen marks. `done_seen` and `attendance_clears_done`
//! stay green beside this file unchanged.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test's failed `unwrap` or `expect` is its failure"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use agentlemancer_core::domain::{
    CardId, CardState, HarnessKind, PaneId, SessionId, SessionListing, TabId, TickId, Timestamp,
    TrackingState, WindowId,
};
use agentlemancer_core::events_fold::{
    DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness,
};
use agentlemancer_core::ledger::{
    CLAUDE_ASSUMED_WINDOW, ContextLeft, Coverage, Decimal, DropReason, Fact, FactError, FactSource,
    Installed, LaneCommand, LaneEpoch, LaneStep, LedgerAnswer, LedgerBook, LedgerDemand,
    LedgerFacts, LedgerReading, LedgerRequestId, LedgerSchedule, LedgerShown, LedgerTarget,
    Percent, Reason, SourceGeneration, Sourced, Span, StepOutcome, Tokens, Transition, Usd,
    Validity,
};
use agentlemancer_core::lineage::LineageResolution;
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, Evidence, FocusReading, HarnessObservation, HarnessReach, LedgerReadError,
    PaneObservation, Pid, ProcessObservation, SessionSignal, SignalSource, TtyName,
};
use agentlemancer_core::reconcile::{
    PortReach, Reach, Reached, Reconciled, TickSnapshot, TtyProcessReach, reconcile,
};
use agentlemancer_core::rules::RuleSet;
use agentlemancer_core::tick_schedule::{ElapsedMillis, SampleReach};

// ---- (1) never exact -----------------------------------------------------------------------------

#[test]
fn a3_a_negative_non_finite_or_overflowing_amount_is_refused_where_it_enters() {
    assert_eq!(Usd::from_native(-0.01), Err(FactError::Negative));
    assert_eq!(Usd::from_native(f64::NAN), Err(FactError::NotFinite));
    assert_eq!(Usd::from_native(f64::INFINITY), Err(FactError::NotFinite));
    assert_eq!(Usd::from_native(1e39), Err(FactError::Overflow));
    assert_eq!(
        Usd::from_native(0.0),
        Ok(Usd::ZERO),
        "a recorded zero is zero"
    );
    assert_eq!(Usd::from_native(-0.0), Ok(Usd::ZERO), "-0.0 is zero");
    assert_eq!(Span::from_native(-1.0), Err(FactError::Negative));
    assert_eq!(Span::from_native(f64::NAN), Err(FactError::NotFinite));
    assert_eq!(
        Span::from_native(f64::NEG_INFINITY),
        Err(FactError::NotFinite)
    );
    assert_eq!(Span::from_native(1e39), Err(FactError::Overflow));
}

#[test]
fn a3_the_decimal_bounds_are_refused_not_rounded_and_a_positive_amount_is_never_zero() {
    // D19: a decimal holds 128 bits of digits and at most 38 decimal places. A
    // value inside is kept to its digits; a value outside is refused — never rounded, never
    // clamped, and above all never turned into zero.
    let usd = |v: f64| Usd::from_native(v);
    assert_eq!(
        usd(1e38).map(Usd::text),
        Ok("1".to_owned() + &"0".repeat(38)),
        "the largest power of ten that fits is kept whole"
    );
    assert_eq!(usd(1e39), Err(FactError::Overflow), "one digit too many");
    assert_eq!(
        usd(1e-38).map(Usd::text),
        Ok(format!("0.{}1", "0".repeat(37))),
        "38 decimal places are kept"
    );
    assert_eq!(usd(1e-39), Err(FactError::Overflow), "one place too fine");
    // Literal boundary regressions from the review: a positive amount below every display unit.
    assert_eq!(usd(1e-10).map(Usd::text), Ok("0.0000000001".to_owned()));
    assert_eq!(Span::from_native(0.1).map(Span::text), Ok("0.1".to_owned()));
    for tiny in [1e-10, 0.1, 1e-38, 1e-39, 1e-300, f64::MIN_POSITIVE, 5e-324] {
        match (Usd::from_native(tiny), Span::from_native(tiny)) {
            (Ok(money), Ok(time)) => {
                assert!(
                    !money.decimal().is_zero(),
                    "{tiny}: a positive amount is never zero"
                );
                assert!(
                    !time.decimal().is_zero(),
                    "{tiny}: a positive amount is never zero"
                );
            }
            (Err(a), Err(b)) => {
                assert_eq!((a, b), (FactError::Overflow, FactError::Overflow), "{tiny}");
            }
            other => panic!("money and time read one number one way: {other:?}"),
        }
    }
    // A recorded zero is zero, and is the only zero.
    assert!(Usd::from_native(0.0).unwrap().decimal().is_zero());
    assert_eq!(Usd::ZERO.text(), "0");
}

#[test]
fn a3_a_native_amount_keeps_its_raw_digits_through_a_sum() {
    // The native spellings, verbatim: C7's checkpoint cost, M4's duration, C8's model time.
    let native = |text: &str| text.parse::<f64>().unwrap();
    let cost = Usd::from_native(native("0.37903409999999993")).unwrap();
    assert_eq!(
        cost.text(),
        "0.37903409999999993",
        "never the rounded 0.3790341"
    );
    assert_ne!(
        cost,
        Usd::from_nanos(379_034_100),
        "a quantized value is not the native one"
    );
    assert_eq!(
        Span::from_native(native("3266.990708991885")).map(Span::text),
        Ok("3266.990708991885".to_owned())
    );
    assert_eq!(
        Span::from_native(3435.0).map(Span::text),
        Ok("3435".to_owned()),
        "a whole recorded number reads as recorded, not as 3.4 s"
    );
    // An estimate is the exact decimal sum of the recorded digits and a price-table amount.
    let tail = Usd::from_nanos(13_006_000);
    assert_eq!(tail.text(), "0.013006");
    assert_eq!(
        cost.checked_add(tail).map(Usd::text),
        Some("0.39204009999999993".to_owned())
    );
    assert_eq!(
        Fact::Exact(cost).plus(Fact::Estimated(tail)),
        Fact::Estimated(cost.checked_add(tail).unwrap())
    );
    // Whole amounts, nano-USD and zero have one canonical spelling.
    assert_eq!(Usd::from_native(2.0).map(Usd::text), Ok("2".to_owned()));
    assert_eq!(Usd::from_native(2.0), Ok(Usd::from_nanos(2_000_000_000)));
    assert_eq!(Usd::from_nanos(1).text(), "0.000000001");
    assert_eq!(Usd::from_nanos(0), Usd::ZERO);
    assert_eq!(Decimal::from_u64(5).text(), "5");
    // The sum is checked: aligning scales or adding past 128 bits is `None`, never a wrap.
    let big = Usd::from_native(1e38).unwrap();
    let two = big.checked_add(big).unwrap();
    assert_eq!(two.text(), "2".to_owned() + &"0".repeat(38));
    assert!(two.checked_add(big).is_some(), "3e38 < 2^128");
    assert_eq!(
        two.checked_add(big).and_then(|s| s.checked_add(big)),
        None,
        "4e38 overflows"
    );
    let fine = Usd::from_native(1e-38).unwrap();
    assert_eq!(
        big.checked_add(fine),
        None,
        "38 whole digits and 38 places need 76 digits"
    );
}

#[test]
fn a3_a_refused_amount_is_an_unknown_fact_never_an_exact_one() {
    for refused in [
        Usd::from_native(-1.0),
        Usd::from_native(f64::NAN),
        Usd::from_native(1e39),
    ] {
        let fact = Fact::exact_from(refused);
        assert!(!fact.is_exact());
        assert_eq!(fact, Fact::Unknown(Reason::MalformedRecord));
    }
    assert_eq!(
        Fact::exact_from(Usd::from_native(1.5)),
        Fact::Exact(Usd::from_nanos(1_500_000_000))
    );
}

#[test]
fn a3_an_incomplete_or_overflowing_sum_is_never_exact() {
    let exact = |n| Fact::Exact(Tokens::new(n));
    // Overflow.
    let overflow = exact(u64::MAX).plus(exact(1));
    assert!(!overflow.is_exact());
    assert_eq!(overflow, Fact::Unknown(Reason::MalformedRecord));
    // A missing part.
    for missing in [
        Fact::Unknown(Reason::NotRecorded),
        Fact::Pending,
        Fact::Stale,
        Fact::NotYetObserved,
    ] {
        let sum = exact(10).plus(missing.clone());
        assert!(!sum.is_exact(), "{missing:?} + exact is not exact");
        assert_eq!(sum.value(), None, "an incomplete total carries no number");
        let sum = missing.clone().plus(exact(10));
        assert!(!sum.is_exact(), "exact + {missing:?} is not exact");
    }
    assert_eq!(
        exact(10).plus(Fact::Unknown(Reason::PriceUnavailable)),
        Fact::Unknown(Reason::PriceUnavailable),
        "the missing part's reason is kept"
    );
    // An estimated part makes the whole estimated; a partial part, partial.
    assert_eq!(
        exact(10).plus(Fact::Estimated(Tokens::new(5))),
        Fact::Estimated(Tokens::new(15))
    );
    assert_eq!(
        Fact::Estimated(Tokens::new(5)).plus(Fact::Partial(Tokens::new(1))),
        Fact::Partial(Tokens::new(6))
    );
    // Exact parts make an exact whole, including recorded zeros.
    assert_eq!(exact(0).plus(exact(0)), exact(0));
    assert_eq!(
        Fact::Exact(Usd::from_nanos(379_034_100))
            .plus(Fact::Estimated(Usd::from_nanos(13_006_000))),
        Fact::Estimated(Usd::from_nanos(392_040_100))
    );
}

fn facts_with(input: Fact<Tokens>, read: Fact<Tokens>, write: Fact<Tokens>) -> LedgerFacts {
    let mut facts = LedgerFacts::pending();
    facts.input = Sourced::new(input, FactSource::Transcript);
    facts.cache_read = Sourced::new(read, FactSource::Transcript);
    facts.cache_write = Sourced::new(write, FactSource::Transcript);
    facts
}

#[test]
fn a3_the_cached_share_is_exact_only_from_exact_operands() {
    let t = |n| Fact::Exact(Tokens::new(n));
    let cached = facts_with(t(2), t(22_964), t(18_078)).cached();
    let ratio = cached
        .value()
        .copied()
        .expect("three exact operands give a share");
    assert!(cached.is_exact());
    assert_eq!(
        (ratio.part, ratio.whole),
        (Tokens::new(22_964), Tokens::new(41_044))
    );
    assert_eq!(ratio.percent(), Percent::Whole(56));
    // A missing operand is unknown, never a share of what is there.
    let missing = facts_with(Fact::Unknown(Reason::NotRecorded), t(22_964), t(18_078)).cached();
    assert_eq!(missing, Fact::Unknown(Reason::NotRecorded));
    // A recorded zero denominator is not applicable, never 0 % or 100 %.
    assert_eq!(facts_with(t(0), t(0), t(0)).cached(), Fact::NotApplicable);
    // An estimated operand makes the share an estimate.
    let estimated = facts_with(t(2), Fact::Estimated(Tokens::new(22_964)), t(18_078)).cached();
    assert!(matches!(estimated, Fact::Estimated(_)));
    // A nonzero share never rounds to an exact zero.
    let tiny = facts_with(t(1_000_000), t(1), t(0)).cached();
    assert_eq!(tiny.value().map(|r| r.percent()), Some(Percent::BelowOne));
}

#[test]
fn a3_context_left_is_assumed_for_claude_and_over_the_window_says_by_how_much() {
    let mut facts = LedgerFacts::pending();
    facts.window = Sourced::new(
        Fact::Assumed(CLAUDE_ASSUMED_WINDOW),
        FactSource::AssumedWindow,
    );
    facts.context_used = Sourced::new(Fact::Exact(Tokens::new(52_437)), FactSource::LatestRequest);
    match facts.context_left() {
        Fact::Assumed(ContextLeft::Within { left, percent }) => {
            assert_eq!(left, Tokens::new(947_563));
            assert_eq!(percent, Percent::Whole(95));
        }
        other => panic!("an exact numerator over the assumed window is assumed: {other:?}"),
    }
    facts.context_used = Sourced::new(
        Fact::Exact(Tokens::new(1_012_345)),
        FactSource::LatestRequest,
    );
    assert_eq!(
        facts.context_left(),
        Fact::Assumed(ContextLeft::Over {
            by: Tokens::new(12_345)
        })
    );
    facts.context_used = Sourced::new(Fact::Exact(Tokens::new(999_999)), FactSource::LatestRequest);
    assert_eq!(
        facts.context_left(),
        Fact::Assumed(ContextLeft::Within {
            left: Tokens::new(1),
            percent: Percent::BelowOne
        }),
        "one token left is not 0 %"
    );
    facts.context_used = Sourced::new(
        Fact::Unknown(Reason::NotRecorded),
        FactSource::LatestRequest,
    );
    assert_eq!(facts.context_left(), Fact::Unknown(Reason::NotRecorded));
    facts.window = Sourced::new(
        Fact::Unknown(Reason::WindowUnavailable),
        FactSource::NoReader,
    );
    facts.context_used = Sourced::new(Fact::Exact(Tokens::new(5)), FactSource::LatestRequest);
    assert_eq!(
        facts.context_left(),
        Fact::Unknown(Reason::WindowUnavailable),
        "a missing window is unknown, never another model's"
    );
}

// ---- (2) the ledger never touches a state ----------------------------------------------------------

const NOW: i64 = 1_000_000_000;
const PROJ: &str = "/w/proj";

fn claude(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn event(id: &CardId, kind: &str, at: i64, position: u64) -> HookEvent {
    HookEvent {
        harness: HookHarness::Known(id.harness),
        session: id.session.clone(),
        kind: HookEventKind::from_wire(kind),
        cwd: PathBuf::from(PROJ),
        pane: Some(PaneId::new(1)),
        at: Timestamp::new(at),
        position: DeliveryIndex::new(position),
        note: None,
        tool: None,
        aborted: false,
        level: None,
    }
}

/// One live Claude Code Session `s1` on pane 1, with a finished turn nobody has looked at.
struct World {
    events: FoldedEvents,
    tracking: TrackingState,
    attended: Vec<CardId>,
}

impl World {
    fn done() -> Self {
        let id = claude("s1");
        let mut events = FoldedEvents::new();
        events.absorb(event(&id, "UserPromptSubmit", NOW - 30_000, 1));
        events.absorb(event(&id, "Stop", NOW - 5_000, 2));
        Self {
            events,
            tracking: TrackingState::default(),
            attended: Vec::new(),
        }
    }

    fn snapshot(&self) -> TickSnapshot {
        let id = claude("s1");
        TickSnapshot {
            tick: TickId::new(7),
            now: Timestamp::new(NOW),
            panes: vec![PaneObservation {
                pane: PaneId::new(1),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from(PROJ)),
                tty: Some(TtyName::new("ttys001".to_owned())),
                tab_title: None,
                is_active: false,
                is_zoomed: false,
                pane_title: None,
            }],
            panes_reach: PortReach::Read,
            processes: vec![ProcessObservation {
                pid: Pid::new(4242),
                tty: Some(TtyName::new("ttys001".to_owned())),
                command: "claude".to_owned(),
                args: "claude".to_owned(),
                harness: Some(HarnessKind::ClaudeCode),
                forwards_sessions: false,
                names_session: None,
            }],
            processes_reach: PortReach::Read,
            tty_processes_reach: TtyProcessReach::EveryTtyAnswered,
            ttyless_processes_reach: SampleReach::Fresh,
            programs: vec![HarnessObservation {
                harness: HarnessKind::ClaudeCode,
                at: Timestamp::new(NOW),
                reach: HarnessReach::Read,
                sessions: vec![SessionListing {
                    id: id.clone(),
                    title: "s1".to_owned(),
                    title_is_derived: false,
                    folder: PathBuf::from(PROJ),
                    last_active: Some(Timestamp::new(NOW)),
                }],
                signals: vec![SessionSignal {
                    session: id.session.clone(),
                    source: SignalSource::StatusFile,
                    observed_at: Some(Timestamp::new(NOW - 1_000)),
                    evidence: Evidence::Process {
                        pid: Pid::new(4242),
                    },
                }],
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            }],
            repos: Vec::new(),
            spawns: Vec::new(),
            home: None,
            lineage: LineageResolution::default(),
            screens: Vec::new(),
            focus: FocusReading::NoClients,
            attended: self
                .attended
                .iter()
                .map(|card| Reached {
                    card: card.clone(),
                    by: Reach::Jump,
                })
                .collect(),
            delivery_watermark: Some(BTreeMap::new()),
            plain_folders: BTreeMap::new(),
            crypts: Vec::new(),
        }
    }

    fn tick(&mut self) -> Reconciled {
        let outcome = reconcile(
            &self.snapshot(),
            &self.events,
            self.tracking.clone(),
            &RuleSet::new(Vec::new()),
        );
        self.tracking = outcome.tracking.clone();
        outcome
    }
}

/// What a state test compares: every Card's state and reason, and the seen marks.
fn states(outcome: &Reconciled) -> Vec<(CardId, CardState, String)> {
    outcome
        .derived
        .cards
        .iter()
        .map(|card| (card.id.clone(), card.state, format!("{:?}", card.reason)))
        .collect()
}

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
            bytes: 1_000 * generation,
            lines: 10 * generation,
            files: 1,
        },
        prices: None,
        facts,
        timing: agentlemancer_core::ledger::TimingEvidence::default(),
        timing_revision: 0,
    }
}

#[test]
fn a3_a_changing_ledger_leaves_an_identical_world_s_state_and_attendance_unchanged() {
    let id = claude("s1");
    let mut world = World::done();
    let before = world.tick();
    assert_eq!(
        before
            .derived
            .cards
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.state),
        Some(CardState::Done),
        "the control: a finished turn nobody looked at"
    );
    let seen_before = world.tracking.seen_marks().clone();
    let tracked_before = world.tracking.tracked();

    // The ledger moves: a first reading, a larger one, a failure, a recovery — every kind of
    // installation the shell makes, none of which is attendance.
    let mut book = LedgerBook::new();
    book.demand(id.clone(), LedgerRequestId::new(1));
    let answers = [
        Ok(reading(1, 3, 1_000)),
        Ok(reading(1, 9, 5_000_000)),
        Err(LedgerReadError::Malformed { line: 12 }),
        Ok(reading(2, 10, 6_000_000)),
    ];
    for (n, outcome) in answers.into_iter().enumerate() {
        let request = LedgerRequestId::new(n as u64 + 1);
        book.demand(id.clone(), request);
        book.install(LedgerAnswer {
            card: id.clone(),
            validity: Validity {
                request,
                epoch: LaneEpoch::new(0),
            },
            at: ElapsedMillis::new(1_000 * (n as u64 + 1)),
            outcome,
        });
        let after = world.tick();
        assert_eq!(states(&after), states(&before), "after ledger answer {n}");
        assert_eq!(
            world.tracking.seen_marks(),
            &seen_before,
            "a ledger answer is never attendance (answer {n})"
        );
        assert_eq!(
            world.tracking.tracked(),
            tracked_before,
            "answer {n} tracked nothing"
        );
    }
    assert!(
        book.get(&id).is_some(),
        "the control: the book did install them"
    );

    // Attendance is still what clears Done: a Jump, with the ledger exactly as it was.
    world.attended = vec![id.clone()];
    let jumped = world.tick();
    assert_eq!(
        jumped
            .derived
            .cards
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.state),
        Some(CardState::Idle)
    );
}

// ---- (3) the book: one validity epoch for demand, invalidation, acknowledgement and failure -------
//
// ADR-0049: an entry's floor is `Validity { request, epoch }` — `request` set when the entry
// is created (a renewal does not raise it), `epoch` raised by every source change the lane heard.
// An answer carries what it was begun under; it installs only at or above both floors.

fn answer(
    card: &CardId,
    request: u64,
    epoch: u64,
    outcome: Result<LedgerReading, LedgerReadError>,
) -> LedgerAnswer {
    LedgerAnswer {
        card: card.clone(),
        validity: Validity {
            request: LedgerRequestId::new(request),
            epoch: LaneEpoch::new(epoch),
        },
        at: ElapsedMillis::new(1_000 * request + epoch),
        outcome,
    }
}

fn turns_of(book: &LedgerBook, card: &CardId) -> Option<Fact<u64>> {
    match book.shown(card) {
        LedgerShown::Read { reading, .. } | LedgerShown::Stale { reading, .. } => {
            Some(reading.facts.turns.fact.clone())
        }
        _ => None,
    }
}

#[test]
fn a3_a_renewed_demand_is_not_an_invalidation_and_a_recreated_entry_rejects_older_answers() {
    let id = claude("s1");
    let mut book = LedgerBook::new();
    // demand(1), demand(2): the answer begun under request 1 is a true reading — nothing changed.
    book.demand(id.clone(), LedgerRequestId::new(1));
    book.demand(id.clone(), LedgerRequestId::new(2));
    assert!(matches!(
        book.install(answer(&id, 1, 0, Ok(reading(1, 3, 1_000)))),
        Installed::Accepted(None)
    ));
    // The Session leaves the list and returns: a new entry whose floor is its new demand. A read
    // begun before the departure cannot be installed into it.
    book.retain_listed(|_| false);
    assert_eq!(book.shown(&id), LedgerShown::NotDemanded);
    assert!(matches!(
        book.install(answer(&id, 2, 0, Ok(reading(1, 3, 1_000)))),
        Installed::Dropped(DropReason::NotDemanded)
    ));
    book.demand(id.clone(), LedgerRequestId::new(5));
    assert!(matches!(
        book.install(answer(&id, 4, 0, Ok(reading(1, 3, 1_000)))),
        Installed::Dropped(DropReason::OlderRequest)
    ));
    assert!(matches!(
        book.shown(&id),
        LedgerShown::Pending { last: None }
    ));
    assert!(matches!(
        book.install(answer(&id, 5, 0, Ok(reading(1, 3, 1_000)))),
        Installed::Accepted(None)
    ));
}

#[test]
fn a3_a_source_change_makes_the_current_facts_stale_at_once_and_only_a_later_read_clears_it() {
    let id = claude("s1");
    let mut book = LedgerBook::new();
    book.demand(id.clone(), LedgerRequestId::new(1));
    book.install(answer(&id, 1, 0, Ok(reading(1, 3, 1_000))));
    assert!(matches!(book.shown(&id), LedgerShown::Read { .. }));
    // The lane heard a change at epoch 1: immediately stale, with no freshness bound to wait out;
    // the held reading is the last read, not the current facts.
    book.dirty(&id, ElapsedMillis::new(2_000), LaneEpoch::new(1));
    match book.shown(&id) {
        LedgerShown::Stale { reading, since, .. } => {
            assert_eq!(reading.facts.turns.fact, Fact::Exact(3));
            assert_eq!(since, ElapsedMillis::new(2_000));
        }
        other => panic!("a heard change is Stale at once, found {other:?}"),
    }
    // A read begun before the change (epoch 0) arrives late: dropped, still stale.
    assert!(matches!(
        book.install(answer(&id, 1, 0, Ok(reading(1, 4, 2_000)))),
        Installed::Dropped(DropReason::OlderEpoch)
    ));
    assert!(matches!(book.shown(&id), LedgerShown::Stale { .. }));
    // The read begun after it acknowledges the change even when the totals are identical.
    assert!(matches!(
        book.install(answer(&id, 1, 1, Ok(reading(1, 3, 1_000)))),
        Installed::Accepted(None)
    ));
    assert!(
        matches!(book.shown(&id), LedgerShown::Read { .. }),
        "an unchanged total after a change clears the change"
    );
    // Changes heard in a row: the floor is the highest epoch, whatever order they arrive in.
    book.dirty(&id, ElapsedMillis::new(3_000), LaneEpoch::new(3));
    book.dirty(&id, ElapsedMillis::new(3_500), LaneEpoch::new(2));
    assert!(matches!(
        book.install(answer(&id, 1, 2, Ok(reading(1, 5, 3_000)))),
        Installed::Dropped(DropReason::OlderEpoch)
    ));
    assert!(matches!(
        book.install(answer(&id, 1, 3, Ok(reading(1, 5, 3_000)))),
        Installed::Accepted(None)
    ));
    assert_eq!(turns_of(&book, &id), Some(Fact::Exact(5)));
    // A change heard for a Card nobody demanded creates nothing.
    let other = claude("s2");
    book.dirty(&other, ElapsedMillis::new(4_000), LaneEpoch::new(9));
    assert_eq!(book.shown(&other), LedgerShown::NotDemanded);
}

#[test]
fn a3_a_failure_is_unknown_at_once_keeps_the_last_read_and_recovers_only_by_a_newer_answer() {
    let id = claude("s1");
    let mut book = LedgerBook::new();
    book.demand(id.clone(), LedgerRequestId::new(1));
    book.install(answer(&id, 1, 0, Ok(reading(2, 3, 1_000))));
    let failed = book.install(answer(
        &id,
        1,
        0,
        Err(LedgerReadError::Malformed { line: 12 }),
    ));
    assert!(matches!(
        failed,
        Installed::Accepted(Some(Transition::Failed(Reason::MalformedRecord)))
    ));
    match book.shown(&id) {
        LedgerShown::Failed { reason, last } => {
            assert_eq!(reason, Reason::MalformedRecord);
            assert_eq!(
                last.map(|(held, _)| held.facts.turns.fact.clone()),
                Some(Fact::Exact(3)),
                "the last reading is kept, under `last read`, never as the current facts"
            );
        }
        other => panic!("a failure is Failed at once, found {other:?}"),
    }
    // The same failure again is no new transition (no notice per tick).
    assert!(matches!(
        book.install(answer(
            &id,
            1,
            0,
            Err(LedgerReadError::Malformed { line: 12 })
        )),
        Installed::Accepted(None)
    ));
    // A read of an older generation cannot recover it; a compatible newer one does, once.
    assert!(matches!(
        book.install(answer(&id, 1, 0, Ok(reading(1, 9, 9_000)))),
        Installed::Dropped(DropReason::OlderGeneration)
    ));
    assert!(matches!(
        book.install(answer(&id, 1, 0, Ok(reading(3, 4, 2_000)))),
        Installed::Accepted(Some(Transition::Recovered))
    ));
    assert_eq!(turns_of(&book, &id), Some(Fact::Exact(4)));
    // An error answer begun before a heard change is dropped like any other.
    book.dirty(&id, ElapsedMillis::new(9_000), LaneEpoch::new(4));
    assert!(matches!(
        book.install(answer(&id, 1, 3, Err(LedgerReadError::Absent))),
        Installed::Dropped(DropReason::OlderEpoch)
    ));
}

#[test]
fn a3_a_lost_lane_never_leaves_a_reading_current() {
    let (a, b, c) = (claude("a"), claude("b"), claude("c"));
    let mut book = LedgerBook::new();
    for (card, request) in [(&a, 1), (&b, 2), (&c, 3)] {
        book.demand(card.clone(), LedgerRequestId::new(request));
    }
    book.install(answer(&a, 1, 0, Ok(reading(1, 3, 1_000))));
    book.install(answer(&b, 2, 0, Err(LedgerReadError::Absent)));
    // `a` was read, `b` failed, `c` was never read: the lane ends.
    book.lane_lost(ElapsedMillis::new(7_000));
    assert!(
        matches!(book.shown(&a), LedgerShown::Stale { since, .. } if since == ElapsedMillis::new(7_000)),
        "a held reading nobody keeps current is stale, not current"
    );
    assert!(matches!(
        book.shown(&b),
        LedgerShown::Failed {
            reason: Reason::NotRecorded,
            ..
        }
    ));
    assert!(
        matches!(
            book.shown(&c),
            LedgerShown::Failed {
                reason: Reason::UnreadableSource,
                last: None
            }
        ),
        "a Card that will never be read is unknown, not pending forever"
    );
    // A Card demanded after the loss is unknown at once.
    let d = claude("d");
    book.demand(d.clone(), LedgerRequestId::new(9));
    assert!(matches!(
        book.shown(&d),
        LedgerShown::Failed {
            reason: Reason::UnreadableSource,
            last: None
        }
    ));
}

// ---- (4) Rule Lc: a cycle's answer is begun when the cycle began ----------------------------------
//
// Rule Lc (D12, ADR-0050). A cold build or a chunked verification is several reads; the bytes
// the first chunks consumed are proved only by a *later* pass. A change heard after the cycle began
// cannot be acknowledged by the cycle's last chunk: every read of a cycle carries the Validity
// stamped when it began, so the book drops the settling answer and the schedule starts the next
// cycle — a full continuity pass.

fn target(card: &CardId) -> LedgerTarget {
    LedgerTarget {
        card: card.clone(),
        folder: PathBuf::from("/work/project"),
    }
}

fn demand(request: u64, selected: Option<&CardId>) -> LaneCommand {
    LaneCommand::Demand(LedgerDemand {
        request: LedgerRequestId::new(request),
        selected: selected.map(target),
        shown: Vec::new(),
    })
}

fn at(ms: u64) -> ElapsedMillis {
    ElapsedMillis::new(ms)
}

#[test]
fn lane_cycle_every_read_of_a_cycle_carries_the_validity_stamped_when_it_began() {
    let card = claude("s1");
    let mut schedule = LedgerSchedule::new();
    assert_eq!(schedule.on_command(demand(1, Some(&card))), None);
    let LaneStep::Read {
        validity: first,
        restart,
        ..
    } = schedule.next(at(0))
    else {
        panic!("a demanded Card never read is due at once");
    };
    assert_eq!(
        first,
        Validity {
            request: LedgerRequestId::new(1),
            epoch: LaneEpoch::new(0)
        }
    );
    assert!(!restart, "a first cycle continues no earlier one");
    schedule.finished(&card, StepOutcome::InProgress, at(1));
    // A change is heard between two chunks of the build.
    let heard = schedule
        .on_command(LaneCommand::Dirty {
            card: card.clone(),
            topology: false,
        })
        .expect("a heard change advances the lane epoch");
    assert_eq!(heard.epoch, LaneEpoch::new(1));
    assert_eq!(schedule.epoch(), LaneEpoch::new(1));
    // The next chunk is the same cycle: stamped with the epoch the cycle *began* under, not the
    // newer one — the chunks before it were not proved against the change.
    let LaneStep::Read {
        validity: second, ..
    } = schedule.next(at(2))
    else {
        panic!("a build in progress is due at once");
    };
    assert_eq!(
        second, first,
        "a chunk of a cycle never takes the newer epoch"
    );
    schedule.finished(&card, StepOutcome::Complete, at(3));

    // The settling answer, run through the book that heard the same change, is dropped: mixed
    // totals never become current, and the held reading stays stale.
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.dirty(&card, at(1), heard.epoch);
    assert!(matches!(
        book.install(answer(&card, 1, 0, Ok(reading(1, 9, 9_000)))),
        Installed::Dropped(DropReason::OlderEpoch)
    ));
    assert!(matches!(
        book.shown(&card),
        LedgerShown::Pending { last: None }
    ));

    // And the Card is not settled: a refresh is scheduled — a new cycle, begun under the epoch
    // that includes the change, after the refresh interval.
    assert!(
        matches!(schedule.next(at(4)), LaneStep::WaitUntil(_)),
        "dirtied since its cycle began: due again, gated by the refresh interval"
    );
    let LaneStep::Read {
        validity: refresh,
        restart,
        ..
    } = schedule.next(at(10_000))
    else {
        panic!("the refresh is scheduled without any further event");
    };
    assert_eq!(
        refresh,
        Validity {
            request: LedgerRequestId::new(1),
            epoch: heard.epoch
        }
    );
    assert!(
        !restart,
        "the refresh is the continuity pass over the consumed prefix, not a cold restart"
    );
    schedule.finished(&card, StepOutcome::Complete, at(10_001));
    assert!(
        matches!(
            book.install(answer(&card, 1, 1, Ok(reading(2, 9, 9_000)))),
            Installed::Accepted(None)
        ),
        "the pass begun after the change installs"
    );
    assert!(matches!(book.shown(&card), LedgerShown::Read { .. }));
    // Nothing heard since: nothing is due.
    assert_eq!(schedule.next(at(20_000)), LaneStep::Idle);
}

#[test]
fn lane_cycle_a_change_heard_while_nothing_was_running_is_the_next_cycle_s_not_this_one_s() {
    // The control: a Dirty that precedes a cycle's first read is acknowledged by it.
    let card = claude("s1");
    let mut schedule = LedgerSchedule::new();
    schedule.on_command(demand(1, Some(&card)));
    let LaneStep::Read { .. } = schedule.next(at(0)) else {
        panic!("due at once");
    };
    schedule.finished(&card, StepOutcome::Complete, at(1));
    let heard = schedule
        .on_command(LaneCommand::Dirty {
            card: card.clone(),
            topology: false,
        })
        .expect("epoch advanced");
    let LaneStep::Read { validity, .. } = schedule.next(at(10_000)) else {
        panic!("dirtied: due after the interval");
    };
    assert_eq!(validity.epoch, heard.epoch, "begun after the change");
    schedule.finished(&card, StepOutcome::Complete, at(10_001));
    assert_eq!(
        schedule.next(at(20_000)),
        LaneStep::Idle,
        "its answer acknowledges the change; nothing else is due"
    );
}

#[test]
fn lane_cycle_a_cycle_left_undemanded_is_restarted_not_continued() {
    // A Card that stops being demanded loses its watch (the plan is the union over demanded
    // targets): a build it left half-done may have missed a change nobody heard. Its next cycle
    // is a cold restart (`restart`), under the new demand's stamp.
    let card = claude("s1");
    let mut schedule = LedgerSchedule::new();
    schedule.on_command(demand(1, Some(&card)));
    let LaneStep::Read { .. } = schedule.next(at(0)) else {
        panic!("due at once");
    };
    schedule.finished(&card, StepOutcome::InProgress, at(1));
    schedule.on_command(demand(2, None));
    assert_eq!(schedule.next(at(2)), LaneStep::Idle, "nothing is demanded");
    schedule.on_command(demand(3, Some(&card)));
    let LaneStep::Read {
        validity, restart, ..
    } = schedule.next(at(3))
    else {
        panic!("a build left unfinished is due again once demanded");
    };
    assert!(restart, "an abandoned cycle restarts from nothing");
    assert_eq!(validity.request, LedgerRequestId::new(3));
}

#[test]
fn a3_a_rebuild_notice_stales_the_held_reading_without_raising_the_floor() {
    // `building`: the lane tells the book a rebuild began, so the held reading is
    // `last read` at once — but no source changed, so the cycle's own answer installs.
    let card = claude("s1");
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    book.install(answer(&card, 1, 0, Ok(reading(1, 3, 1_000))));
    book.building(&card, at(5_000));
    match book.shown(&card) {
        LedgerShown::Stale { reading, since, .. } => {
            assert_eq!(reading.facts.turns.fact, Fact::Exact(3));
            assert_eq!(since, at(5_000));
        }
        other => panic!("a rebuild under way leaves the held reading stale, found {other:?}"),
    }
    assert!(
        matches!(
            book.install(answer(&card, 1, 0, Ok(reading(2, 4, 2_000)))),
            Installed::Accepted(None)
        ),
        "the rebuild's own answer is begun at the floor and installs"
    );
    assert!(matches!(book.shown(&card), LedgerShown::Read { .. }));
    // A Pending or Failed entry has nothing to stale.
    let other = claude("s2");
    book.demand(other.clone(), LedgerRequestId::new(2));
    book.building(&other, at(6_000));
    assert!(matches!(
        book.shown(&other),
        LedgerShown::Pending { last: None }
    ));
}
