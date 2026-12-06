#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use super::*;

fn d(n: u64) -> Decimal {
    Decimal::from_u64(n)
}

fn exec(id: &str, start: u64, end: u64, proof: Proof) -> Execution {
    Execution {
        id: ExecutionId::new(id),
        wall: Interval::new(d(start), d(end)).unwrap(),
        wall_proof: proof,
        busy: Span::from_millis(end - start),
        busy_proof: proof,
    }
}

#[test]
fn union_merges_touching_and_overlapping_and_never_bridges_a_gap() {
    let mut set = ExecutionSet::default();
    for e in [
        exec("a", 0, 10, Proof::Native),
        exec("b", 10, 20, Proof::Native),
        exec("c", 15, 30, Proof::Native),
        exec("d", 100, 110, Proof::Native),
    ] {
        set.insert(e);
    }
    assert_eq!(
        set.wall(FactSource::ToolParts).fact,
        Fact::Exact(Span::from_millis(40))
    );
    assert_eq!(
        set.busy(FactSource::ToolParts).fact,
        Fact::Exact(Span::from_millis(45))
    );
}

#[test]
fn decimal_order_and_subtraction_are_exact() {
    let tenth = Decimal::from_native(0.1).unwrap();
    assert!(tenth < d(1));
    assert_eq!(d(1).checked_sub(tenth).unwrap().text(), "0.9");
    assert!(tenth.checked_sub(d(1)).is_none());
}

#[test]
fn a_standing_outranks_the_contents() {
    let mut set = ExecutionSet::unowned(Reason::NotRecorded);
    set.insert(exec("a", 0, 10, Proof::Native));
    let c = set.wall(FactSource::TurnRecords);
    assert_eq!(c.fact, Fact::Unknown(Reason::NotRecorded));
    assert_eq!(c.reasons, vec![TimingReason::OwnershipUnproved]);
}

#[test]
fn a_launch_beside_a_hook_matched_tool_reads_mixed() {
    let mut evidence = TimingEvidence::default();
    evidence.pending_tools.push(PendingTool {
        tool_use_id: "A".to_owned(),
        agent: None,
        stamps: Interval::new(d(0), d(100)).unwrap(),
        result_at: d(100),
    });
    let events = [TimingEvent {
        key: DeliveryKey {
            generation: 0,
            run_head: 1,
            pid_offset: 0,
            line: 1,
        },
        at: Timestamp::new(1),
        kind: TimingEventKind::ToolEnded {
            tool_use_id: Some("A".to_owned()),
            duration_ms: Some(40),
            agent_id: None,
        },
    }];
    let facts = compose(
        &evidence,
        &TimingHistory {
            events: &events,
            gaps: HistoryGaps::default(),
        },
        HarnessKind::ClaudeCode,
    );
    assert_eq!(facts.tool.busy.fact, Fact::Exact(Span::from_millis(40)));
    assert_eq!(facts.tool.busy.source, FactSource::HookDurations);
    assert_eq!(facts.tool.wall.source, FactSource::ToolStampsAndHooks);
    assert_eq!(facts.tool.wall.fact, Fact::Estimated(Span::from_millis(40)));
}

#[test]
fn a_difference_the_decimal_cannot_hold_is_no_interval_never_a_zero() {
    // 0.1 and u128::MAX are each representable and ordered, but their mixed-scale difference is not.
    let tenth = Decimal::from_scaled(1, 1).unwrap();
    let huge = Decimal::from_scaled(u128::MAX, 0).unwrap();
    assert_eq!(
        Interval::new(tenth, huge).err(),
        Some(IntervalError::Overflow)
    );
    // The same through a duration: the end is out of bounds the other way.
    assert_eq!(
        Interval::from_start(huge, Span::from_native(0.5).unwrap()).err(),
        Some(IntervalError::Overflow)
    );
    // An interval that exists has its exact length.
    let half = Decimal::from_scaled(5, 1).unwrap();
    assert_eq!(Interval::new(tenth, half).unwrap().length().text(), "0.4");
}
