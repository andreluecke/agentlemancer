//! **T9.1 and the composition's pure cases** (Arc 21 slice 2; T9.1, ADR-0049):
//! the interval algebra of `agentlemancer_core::ledger::timing` and its `compose`, against values
//! worked out by hand — exact decimal text, never a double, never a bridged gap, never a rounded
//! figure, never a false `Exact`.
//!
//! This is the slice's named target (`cargo test -p agentlemancer-core --test ledger_timing`) and the
//! one acceptance file that fails by **compilation** until the coder creates the module it names:
//! a pure algebra has no surface but its own API. Everything it imports is the specified API,
//! signature for signature. No test here calls a reader, a lane or doctor;
//! the binary-level twins are `crates/agentlemancer/tests/timing_doctor.rs`'s `t9_1_*`.
//!
//! ```text
//! cargo test -p agentlemancer-core --test ledger_timing
//! ```
#![expect(
    clippy::expect_used,
    reason = "a test's failed `expect` is its failure, named by its message"
)]

use agentlemancer_core::domain::{HarnessKind, Timestamp};
use agentlemancer_core::ledger::timing::{
    DeliveryKey, Execution, ExecutionId, ExecutionSet, HistoryGaps, Interval, IntervalError,
    PendingTool, Proof, Standing, TimingEvent, TimingEventKind, TimingEvidence, TimingHistory,
    compose,
};
use agentlemancer_core::ledger::{
    Decimal, Fact, FactError, FactSource, Reason, Span, TimeComponent, TimingReason,
};

fn d(whole: u64) -> Decimal {
    Decimal::from_u64(whole)
}

/// A binary-exact fraction or a large float, as the recorded digits.
fn native(value: f64) -> Decimal {
    Decimal::from_native(value).expect("a representable test value")
}

fn iv(start: u64, end: u64) -> Interval {
    Interval::new(d(start), d(end)).expect("start <= end")
}

fn ms(n: u64) -> Span {
    Span::from_millis(n)
}

/// One execution whose busy is the length of its wall, both with `proof`.
fn exec(id: &str, start: u64, end: u64, proof: Proof) -> Execution {
    Execution {
        id: ExecutionId::new(id),
        wall: iv(start, end),
        wall_proof: proof,
        busy: ms(end - start),
        busy_proof: proof,
    }
}

fn set(executions: impl IntoIterator<Item = Execution>) -> ExecutionSet {
    let mut set = ExecutionSet::default();
    for execution in executions {
        set.insert(execution);
    }
    set
}

fn wall(set: &ExecutionSet) -> (Fact<Span>, Vec<TimingReason>) {
    let component = set.wall(FactSource::ToolParts);
    (component.fact, component.reasons)
}

fn busy(set: &ExecutionSet) -> (Fact<Span>, Vec<TimingReason>) {
    let component = set.busy(FactSource::ToolParts);
    (component.fact, component.reasons)
}

// ---- T9.1: the algebra ------------------------------------------------------------------------

#[test]
fn t9_1_two_parallel_executions_with_equal_endpoints_and_distinct_identities_each_add_busy() {
    let both = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#b", 0, 100, Proof::Native),
    ]);
    assert_eq!(
        wall(&both),
        (Fact::Exact(ms(100)), vec![]),
        "the union is one 100 ms"
    );
    assert_eq!(
        busy(&both),
        (Fact::Exact(ms(200)), vec![]),
        "the sum is two"
    );
}

#[test]
fn t9_1_one_identity_seen_twice_adds_once_and_two_different_accounts_of_it_are_lost() {
    let twice = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#a", 0, 100, Proof::Native),
    ]);
    assert_eq!(busy(&twice), (Fact::Exact(ms(100)), vec![]));
    assert_eq!(wall(&twice), (Fact::Exact(ms(100)), vec![]));

    // The same identity with different evidence is a conflict: neither account is used and the
    // identity is lost. With nothing else usable that is no evidence at all — `Unknown`, never a
    // `Partial(0)`; beside a usable execution it is `Partial` of that one.
    let conflicting = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#a", 0, 250, Proof::Native),
    ]);
    for (fact, reasons) in [busy(&conflicting), wall(&conflicting)] {
        assert_eq!(fact, Fact::Unknown(Reason::NotRecorded), "{fact:?}");
        assert_eq!(reasons, vec![TimingReason::NativeIntervalIncomplete]);
    }
    let beside = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#a", 0, 250, Proof::Native),
        exec("f#b", 300, 340, Proof::Native),
    ]);
    assert_eq!(
        busy(&beside),
        (
            Fact::Partial(ms(40)),
            vec![TimingReason::NativeIntervalIncomplete]
        )
    );
}

#[test]
fn t9_1_unsorted_touching_and_gapped_intervals_union_to_exactly_their_covered_time() {
    // [50,60], [0,10], [10,20] (touches), [30,40] — inserted unsorted: covered 20 + 10 + 10.
    let scattered = set([
        exec("f#d", 50, 60, Proof::Native),
        exec("f#a", 0, 10, Proof::Native),
        exec("f#b", 10, 20, Proof::Native),
        exec("f#c", 30, 40, Proof::Native),
    ]);
    assert_eq!(wall(&scattered), (Fact::Exact(ms(40)), vec![]));
    assert_eq!(busy(&scattered), (Fact::Exact(ms(40)), vec![]));
}

#[test]
fn t9_1_an_idle_gap_between_two_executions_is_never_bridged() {
    let apart = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#b", 900, 1000, Proof::Native),
    ]);
    assert_eq!(wall(&apart), (Fact::Exact(ms(200)), vec![]), "not 1000");
}

#[test]
fn t9_1_an_empty_complete_source_is_an_exact_zero_and_a_zero_length_interval_adds_nothing() {
    assert_eq!(
        wall(&ExecutionSet::default()),
        (Fact::Exact(Span::ZERO), vec![])
    );
    assert_eq!(
        busy(&ExecutionSet::default()),
        (Fact::Exact(Span::ZERO), vec![])
    );
    let point = set([exec("f#a", 5, 5, Proof::Native)]);
    assert_eq!(wall(&point), (Fact::Exact(Span::ZERO), vec![]));
}

#[test]
fn t9_1_a_fraction_keeps_its_digits_and_no_float_sum_ever_appears() {
    // 0.1 + 0.2 is 0.30000000000000004 in doubles; in exact decimals the union of [0, 0.1] and
    // [0.1, 0.3] is 0.3, and a busy of 1 + 0.4 is 1.4.
    let first = Interval::new(Decimal::ZERO, native(0.1)).expect("ordered");
    let second = Interval::new(native(0.1), native(0.3)).expect("ordered");
    let exact = set([
        Execution {
            id: ExecutionId::new("f#a"),
            wall: first,
            wall_proof: Proof::Native,
            busy: Span::from_native(1.0).expect("one"),
            busy_proof: Proof::Native,
        },
        Execution {
            id: ExecutionId::new("f#b"),
            wall: second,
            wall_proof: Proof::Native,
            busy: Span::from_native(0.4).expect("0.4"),
            busy_proof: Proof::Native,
        },
    ]);
    let (wall_fact, _) = wall(&exact);
    assert_eq!(
        wall_fact.value().map(|span| span.text()),
        Some("0.3".to_owned())
    );
    let (busy_fact, _) = busy(&exact);
    assert_eq!(
        busy_fact.value().map(|span| span.text()),
        Some("1.4".to_owned())
    );
    assert!(wall_fact.is_exact() && busy_fact.is_exact());

    let start = native(0.25);
    let moved = Interval::from_start(start, Span::from_native(0.5).expect("half")).expect("fits");
    assert_eq!(moved.length().text(), "0.5");
}

#[test]
fn t9_1_a_stamp_proof_makes_the_component_estimated_and_a_native_one_exact() {
    let mixed = set([
        exec("f#a", 0, 100, Proof::Native),
        exec("f#b", 200, 300, Proof::Stamps),
    ]);
    assert_eq!(wall(&mixed), (Fact::Estimated(ms(200)), vec![]));
    assert_eq!(busy(&mixed), (Fact::Estimated(ms(200)), vec![]));
}

#[test]
fn t9_1_backwards_negative_and_overflowing_evidence_is_malformed_and_never_clamped() {
    assert_eq!(
        Interval::new(d(10), d(5)).err(),
        Some(IntervalError::Backwards)
    );
    assert_eq!(Span::from_native(-1.0).err(), Some(FactError::Negative));

    let mut malformed = set([exec("f#a", 0, 100, Proof::Native)]);
    malformed.malformed();
    assert_eq!(wall(&malformed).0, Fact::Unknown(Reason::MalformedRecord));
    assert_eq!(busy(&malformed).0, Fact::Unknown(Reason::MalformedRecord));

    // 3e38 + 3e38 passes the 128-bit bounds of the exact decimal: refused, not wrapped.
    let huge = Span::from_native(3.0e38).expect("fits 128 bits");
    assert_eq!(
        Interval::from_start(native(3.0e38), huge).err(),
        Some(IntervalError::Overflow)
    );

    // Four busy spans of 1e38 overflow their sum (3.4e38 is the ceiling) — the busy is unknown,
    // while the four equal walls still union to one exact 1e38.
    let big = Span::from_native(1.0e38).expect("fits");
    let wide = Interval::new(Decimal::ZERO, native(1.0e38)).expect("ordered");
    let four = set(["a", "b", "c", "d"].map(|id| Execution {
        id: ExecutionId::new(format!("f#{id}")),
        wall: wide,
        wall_proof: Proof::Native,
        busy: big,
        busy_proof: Proof::Native,
    }));
    assert_eq!(busy(&four).0, Fact::Unknown(Reason::MalformedRecord));
    assert!(wall(&four).0.is_exact(), "{:?}", wall(&four));
}

#[test]
fn t9_1_a_missing_endpoint_is_partial_with_its_reason_and_never_a_smaller_exact() {
    let mut lost = set([exec("f#a", 0, 100, Proof::Native)]);
    lost.lose(TimingReason::NativeIntervalIncomplete);
    lost.lose(TimingReason::NativeIntervalIncomplete);
    assert_eq!(
        wall(&lost),
        (
            Fact::Partial(ms(100)),
            vec![TimingReason::NativeIntervalIncomplete]
        ),
        "the value is what was read; the reason once, in order of first appearance"
    );
    assert_eq!(
        busy(&lost),
        (
            Fact::Partial(ms(100)),
            vec![TimingReason::NativeIntervalIncomplete]
        )
    );
}

// ---- the composition: delivery order, coverage, hook refinement --------------------------------

fn event(key: DeliveryKey, at: i64, kind: TimingEventKind) -> TimingEvent {
    TimingEvent {
        key,
        at: Timestamp::new(at),
        kind,
    }
}

fn key(generation: u64, run_head: u64, pid_offset: i64, line: u64) -> DeliveryKey {
    DeliveryKey {
        generation,
        run_head,
        pid_offset,
        line,
    }
}

/// An opencode Session with one turn `[500, 5000]` and no question parts.
fn opencode_evidence() -> TimingEvidence {
    TimingEvidence {
        turns_for_clipping: vec![iv(500, 5000)],
        history_from: Some(d(500)),
        ..TimingEvidence::default()
    }
}

fn waiting(
    evidence: &TimingEvidence,
    events: &[TimingEvent],
    gaps: HistoryGaps,
) -> (Fact<Span>, Vec<TimingReason>) {
    let facts = compose(
        evidence,
        &TimingHistory { events, gaps },
        HarnessKind::Opencode,
    );
    (facts.waiting.wall.fact, facts.waiting.wall.reasons)
}

/// A spawn run's pid-inverted pair, the shape of `event_log.rs`'s regression (physical lines
/// `[2, 1, 3]`): the ask is physically line 6, the reply line 5, and the key orders the pid offset
/// before the physical line, so the ask reads first.
fn inverted_pair() -> [TimingEvent; 3] {
    [
        event(key(0, 1, 0, 1), 100, TimingEventKind::Other),
        event(key(0, 5, -1, 6), 1000, TimingEventKind::WaitOpened),
        event(key(0, 5, 0, 5), 1600, TimingEventKind::WaitClosed),
    ]
}

#[test]
fn t9_3_the_delivery_key_orders_the_pid_offset_before_the_physical_line() {
    let [_, ask, reply] = inverted_pair();
    assert!(
        ask.key.line > reply.key.line,
        "the ask is physically after the reply"
    );
    assert!(
        ask.key < reply.key,
        "the whole key is the order (ADR-0039), not the line"
    );
    assert!(key(0, 9, 7, 1) < key(1, 1, -7, 1), "generation first");
    assert!(key(0, 1, 7, 9) < key(0, 2, -7, 1), "run head before offset");
}

#[test]
fn t9_3_a_wait_edge_whose_ask_follows_its_reply_physically_is_read_in_key_order() {
    let events = inverted_pair();
    assert_eq!(
        waiting(&opencode_evidence(), &events, HistoryGaps::default()),
        (Fact::Estimated(ms(600)), vec![]),
        "ask at 1000 to reply at 1600 inside the turn, the history complete"
    );
}

#[test]
fn t9_3_a_second_ask_does_not_replace_the_open_one_and_the_next_non_ask_closes_the_first() {
    // Rule Ow: an ask stays open until a line that is not an ask closes it, so overlapping asks
    // wait from the FIRST opening (10) to the closing line (30), not from the second (20).
    let evidence = TimingEvidence {
        turns_for_clipping: vec![iv(0, 100)],
        history_from: Some(d(0)),
        ..TimingEvidence::default()
    };
    let events = [
        event(key(0, 1, 0, 1), 0, TimingEventKind::Other),
        event(key(0, 2, 0, 2), 10, TimingEventKind::WaitOpened),
        event(key(0, 3, 0, 3), 20, TimingEventKind::WaitOpened),
        event(key(0, 4, 0, 4), 30, TimingEventKind::WaitClosed),
    ];
    assert_eq!(
        waiting(&evidence, &events, HistoryGaps::default()),
        (Fact::Estimated(ms(20)), vec![]),
        "[10, 30], not [20, 30]"
    );
}

#[test]
fn t9_3_lost_event_history_in_the_middle_is_partial_never_a_complete_zero() {
    let events = inverted_pair();
    let evidence = opencode_evidence();
    for gaps in [
        HistoryGaps {
            skipped_lines: 1,
            missing_generations: 0,
        },
        HistoryGaps {
            skipped_lines: 0,
            missing_generations: 1,
        },
        HistoryGaps {
            skipped_lines: 3,
            missing_generations: 2,
        },
    ] {
        assert_eq!(
            waiting(&evidence, &events, gaps),
            (
                Fact::Partial(ms(600)),
                vec![TimingReason::MissingHookHistory]
            ),
            "{gaps:?}: the edges that were read, and why they are not all"
        );
    }
    // Nothing read at all, with a turn: unproved, not zero.
    let (fact, reasons) = waiting(&evidence, &[], HistoryGaps::default());
    assert!(matches!(fact, Fact::Partial(_)), "{fact:?}");
    assert_eq!(reasons, vec![TimingReason::MissingHookHistory]);
}

#[test]
fn t9_3_a_history_that_begins_after_a_turn_started_is_partial() {
    let late = [
        event(key(0, 1, 0, 1), 900, TimingEventKind::Other),
        event(key(0, 2, 0, 2), 1000, TimingEventKind::WaitOpened),
        event(key(0, 3, 0, 3), 1600, TimingEventKind::WaitClosed),
    ];
    assert_eq!(
        waiting(&opencode_evidence(), &late, HistoryGaps::default()),
        (
            Fact::Partial(ms(600)),
            vec![TimingReason::MissingHookHistory]
        ),
        "the first line (900) is after the turn's start (500)"
    );
}

fn tool_ended(id: &str, duration: u64, agent: Option<&str>) -> TimingEventKind {
    TimingEventKind::ToolEnded {
        tool_use_id: Some(id.to_owned()),
        duration_ms: Some(duration),
        agent_id: agent.map(str::to_owned),
    }
}

fn claude_tool(
    evidence: &TimingEvidence,
    events: &[TimingEvent],
) -> agentlemancer_core::ledger::BusyTime {
    compose(
        evidence,
        &TimingHistory {
            events,
            gaps: HistoryGaps::default(),
        },
        HarnessKind::ClaudeCode,
    )
    .tool
}

fn pending(id: &str) -> PendingTool {
    PendingTool {
        tool_use_id: id.to_owned(),
        agent: None,
        stamps: iv(1000, 11_000),
        result_at: d(11_000),
    }
}

#[test]
fn t9_5_a_matched_hook_duration_is_exact_busy_and_anchors_the_wall_at_the_result() {
    let evidence = TimingEvidence {
        pending_tools: vec![pending("A")],
        ..TimingEvidence::default()
    };
    let tool = claude_tool(
        &evidence,
        &[event(key(0, 1, 0, 1), 1, tool_ended("A", 1234, None))],
    );
    assert_eq!(tool.busy.fact, Fact::Exact(ms(1234)));
    assert_eq!(
        tool.wall.fact,
        Fact::Estimated(ms(1234)),
        "[9766, 11000] from the result"
    );
    // No hook: both by the transcript's stamps.
    let none = claude_tool(&evidence, &[]);
    assert_eq!(none.busy.fact, Fact::Estimated(ms(10_000)));
    assert_eq!(none.wall.fact, Fact::Estimated(ms(10_000)));
}

#[test]
fn t9_5_a_conflicting_or_foreign_hook_leaves_the_stamps() {
    let evidence = TimingEvidence {
        pending_tools: vec![pending("A")],
        ..TimingEvidence::default()
    };
    let conflicting = claude_tool(
        &evidence,
        &[
            event(key(0, 1, 0, 1), 1, tool_ended("A", 1234, None)),
            event(key(0, 2, 0, 2), 2, tool_ended("A", 4321, None)),
        ],
    );
    assert_eq!(conflicting.busy.fact, Fact::Estimated(ms(10_000)));
    let foreign = claude_tool(
        &evidence,
        &[event(
            key(0, 1, 0, 1),
            1,
            tool_ended("A", 1234, Some("anotheragent0000")),
        )],
    );
    assert_eq!(foreign.busy.fact, Fact::Estimated(ms(10_000)));
    let duplicate = claude_tool(
        &evidence,
        &[
            event(key(0, 1, 0, 1), 1, tool_ended("A", 1234, None)),
            event(key(0, 2, 0, 2), 2, tool_ended("A", 1234, None)),
        ],
    );
    assert_eq!(
        duplicate.busy.fact,
        Fact::Exact(ms(1234)),
        "an identical duplicate is one execution"
    );
}

#[test]
fn t9_5_a_launch_is_timed_to_its_notification_and_its_own_hook_never_refines_it() {
    // A launch (the call returned a stub at once; the shell ran to its notification): the reader
    // hands it as a stamp-proved execution `[0, 5000]`, never as a pending tool. Its hook says 3 ms
    // (D1: the launch call's own duration); a foreground tool beside it is refined as usual.
    let launch = exec("main#L", 0, 5000, Proof::Stamps);
    let evidence = TimingEvidence {
        tool: set([launch]),
        pending_tools: vec![pending("A")],
        ..TimingEvidence::default()
    };
    let tool = claude_tool(
        &evidence,
        &[
            event(key(0, 1, 0, 1), 1, tool_ended("L", 3, None)),
            event(key(0, 2, 0, 2), 2, tool_ended("A", 1234, None)),
        ],
    );
    assert_eq!(
        tool.wall.fact,
        Fact::Estimated(ms(6234)),
        "[0, 5000] ∪ [9766, 11000]"
    );
    assert_eq!(
        tool.busy.fact,
        Fact::Estimated(ms(6234)),
        "5000 from stamps + 1234 exact: never a false exact, never 3 + 1234"
    );
}

// ---- standing and absence: the uncertainty contract ---------------------------------------------

/// Both components of `set`, as `(fact, reasons)`.
fn both(set: &ExecutionSet) -> [(Fact<Span>, Vec<TimingReason>); 2] {
    [wall(set), busy(set)]
}

#[test]
fn t9_1_an_unowned_set_is_unknown_whatever_it_holds_and_carries_the_ownership_reason() {
    // Row 1 outranks every row below it: a fork's set that also holds executions, a lost interval,
    // a bound and malformed evidence still reads `Unknown(reason)` with `ownership unproved`.
    let mut unowned = ExecutionSet::unowned(Reason::NotRecorded);
    unowned.insert(exec("f#a", 0, 100, Proof::Native));
    unowned.lose(TimingReason::NativeIntervalIncomplete);
    unowned.bound(TimingReason::PermissionWaitsUnobserved);
    unowned.malformed();
    for (fact, reasons) in both(&unowned) {
        assert_eq!(fact, Fact::Unknown(Reason::NotRecorded), "{fact:?}");
        assert_eq!(reasons, vec![TimingReason::OwnershipUnproved]);
    }
    // The reason the miss maps to survives (opencode's `NotProved` is `UnsupportedFormat`).
    let opencode = ExecutionSet::unowned(Reason::UnsupportedFormat);
    assert_eq!(
        wall(&opencode),
        (
            Fact::Unknown(Reason::UnsupportedFormat),
            vec![TimingReason::OwnershipUnproved]
        ),
        "an empty unowned set is not an exact zero"
    );
    assert_eq!(
        opencode.standing(),
        Standing::Unowned(Reason::UnsupportedFormat)
    );
    assert_eq!(ExecutionSet::default().standing(), Standing::Observed);
}

#[test]
fn t9_1_an_unobserved_set_is_unknown_with_the_sources_reason_and_no_reason_word() {
    let mut unobserved = ExecutionSet::unobserved(Reason::UnsupportedFormat);
    unobserved.insert(exec("f#a", 0, 100, Proof::Stamps));
    unobserved.lose(TimingReason::MissingHookHistory);
    for (fact, reasons) in both(&unobserved) {
        assert_eq!(fact, Fact::Unknown(Reason::UnsupportedFormat), "{fact:?}");
        assert_eq!(reasons, []);
    }
    // Unowned outranks unobserved only by construction order: each is its own constructor, and
    // neither is ever `Partial` or `Exact(0)`.
    assert!(matches!(
        both(&ExecutionSet::unobserved(Reason::UnreadableSource))[0].0,
        Fact::Unknown(Reason::UnreadableSource)
    ));
}

#[test]
fn t9_1_lost_evidence_with_nothing_usable_is_unknown_never_a_partial_zero() {
    let mut nothing = ExecutionSet::default();
    nothing.lose(TimingReason::NativeIntervalIncomplete);
    nothing.lose(TimingReason::AdvisorIntervalUnavailable);
    for (fact, reasons) in both(&nothing) {
        assert_eq!(fact, Fact::Unknown(Reason::NotRecorded), "{fact:?}");
        assert_eq!(
            reasons,
            vec![
                TimingReason::NativeIntervalIncomplete,
                TimingReason::AdvisorIntervalUnavailable
            ],
            "every lost reason, in order of first appearance"
        );
    }
    // A bound beside nothing usable and a loss is still no evidence: row 4 before row 5.
    nothing.bound(TimingReason::PermissionWaitsUnobserved);
    assert_eq!(
        wall(&nothing).0,
        Fact::Unknown(Reason::NotRecorded),
        "{:?}",
        wall(&nothing)
    );
}

#[test]
fn t9_1_a_bound_alone_is_a_partial_zero_and_a_bound_beside_executions_keeps_their_value() {
    // omp's waiting with no `ask`: the source declares it cannot see approvals, so zero is a lower
    // bound, not a complete zero.
    let mut waiting = ExecutionSet::default();
    waiting.bound(TimingReason::PermissionWaitsUnobserved);
    for (fact, reasons) in both(&waiting) {
        assert_eq!(fact, Fact::Partial(Span::ZERO), "{fact:?}");
        assert_eq!(reasons, vec![TimingReason::PermissionWaitsUnobserved]);
    }
    let mut asked = set([exec("f#ask", 100, 400, Proof::Native)]);
    asked.bound(TimingReason::PermissionWaitsUnobserved);
    assert_eq!(
        wall(&asked),
        (
            Fact::Partial(ms(300)),
            vec![TimingReason::PermissionWaitsUnobserved]
        )
    );
}

#[test]
fn t9_1_the_precedence_is_standing_then_malformed_then_lost_then_stamps_then_exact() {
    // malformed outranks lost, a bound and stamps.
    let mut bad = set([exec("f#a", 0, 100, Proof::Stamps)]);
    bad.lose(TimingReason::NativeIntervalIncomplete);
    bad.bound(TimingReason::MissingHookHistory);
    bad.malformed();
    assert_eq!(wall(&bad).0, Fact::Unknown(Reason::MalformedRecord));
    // lost beside a usable execution outranks stamps.
    let mut lost = set([exec("f#a", 0, 100, Proof::Stamps)]);
    lost.lose(TimingReason::NativeIntervalIncomplete);
    assert_eq!(wall(&lost).0, Fact::Partial(ms(100)));
    // stamps outrank exact, and an empty complete set is the exact zero.
    assert_eq!(
        wall(&set([
            exec("f#a", 0, 100, Proof::Native),
            exec("f#b", 200, 300, Proof::Stamps)
        ]))
        .0,
        Fact::Estimated(ms(200))
    );
    assert_eq!(wall(&ExecutionSet::default()).0, Fact::Exact(Span::ZERO));
}

/// A composed evidence whose four sets are all `unowned(reason)`.
fn unowned_evidence(reason: Reason) -> TimingEvidence {
    TimingEvidence {
        turn: ExecutionSet::unowned(reason),
        model_wall: ExecutionSet::unowned(reason),
        tool: ExecutionSet::unowned(reason),
        waiting: ExecutionSet::unowned(reason),
        ..TimingEvidence::default()
    }
}

#[test]
fn t9_3_an_unowned_stat_stays_unknown_through_compose_whatever_the_history_and_the_pending_tools_say()
 {
    // The composition never decides ownership and never overrides it: gaps, a late first line,
    // matched hook durations, clipping turns and a `model_busy` override must not turn an
    // `Unknown(ownership unproved)` into a `Partial`, an `Estimated` or an `Exact(0)`.
    let mut evidence = unowned_evidence(Reason::UnsupportedFormat);
    evidence.turns_for_clipping = vec![iv(500, 5000)];
    evidence.history_from = Some(d(500));
    evidence.pending_tools = vec![pending("A")];
    evidence.model_busy = Some(TimeComponent {
        fact: Fact::Exact(ms(9999)),
        source: FactSource::Checkpoint,
        reasons: vec![],
    });
    let events = [
        event(key(0, 1, 0, 1), 900, TimingEventKind::Other),
        event(key(0, 2, 0, 2), 1000, TimingEventKind::WaitOpened),
        event(key(0, 3, 0, 3), 1600, TimingEventKind::WaitClosed),
        event(key(0, 4, 0, 4), 1700, tool_ended("A", 1234, None)),
    ];
    for harness in [
        HarnessKind::ClaudeCode,
        HarnessKind::Opencode,
        HarnessKind::Omp,
    ] {
        for gaps in [
            HistoryGaps::default(),
            HistoryGaps {
                skipped_lines: 2,
                missing_generations: 1,
            },
        ] {
            let facts = compose(
                &evidence,
                &TimingHistory {
                    events: &events,
                    gaps,
                },
                harness,
            );
            let components = [
                &facts.turn.wall,
                &facts.model.wall,
                &facts.model.busy,
                &facts.tool.wall,
                &facts.tool.busy,
                &facts.waiting.wall,
            ];
            for component in components {
                assert_eq!(
                    component.fact,
                    Fact::Unknown(Reason::UnsupportedFormat),
                    "{harness:?} {gaps:?}: {component:?}"
                );
                assert_eq!(component.reasons, vec![TimingReason::OwnershipUnproved]);
            }
        }
    }
}

#[test]
fn t9_3_an_unobserved_stat_stays_unknown_beside_an_observed_one_in_the_same_evidence() {
    // Standing is per set: an unobserved waiting does not turn the Session's tool time unknown.
    let evidence = TimingEvidence {
        waiting: ExecutionSet::unobserved(Reason::UnreadableSource),
        tool: set([exec("f#a", 0, 100, Proof::Native)]),
        ..TimingEvidence::default()
    };
    let facts = compose(
        &evidence,
        &TimingHistory {
            events: &[],
            gaps: HistoryGaps::default(),
        },
        HarnessKind::Omp,
    );
    assert_eq!(
        facts.waiting.wall.fact,
        Fact::Unknown(Reason::UnreadableSource)
    );
    assert_eq!(facts.waiting.wall.reasons, []);
    assert_eq!(facts.tool.wall.fact, Fact::Exact(ms(100)));
}
