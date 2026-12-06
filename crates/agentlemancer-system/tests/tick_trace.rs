//! The tick trace's JSON-lines shape (`ADR-0024`), through the production formatter itself.

use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::tick_schedule::{
    FrameOutcome, KeyTrace, ProbeCosts, SnapshotTrace, TickTraceRecord,
};
use agentlemancer_system::tick_trace::format_trace_line;

fn parsed(record: &TickTraceRecord, dropped: u64) -> serde_json::Value {
    let line = match format_trace_line(record, dropped) {
        Ok(line) => line,
        Err(error) => panic!("a trace record must format as JSON: {error}"),
    };
    assert!(!line.contains('\n'), "one record is one line: {line:?}");
    match serde_json::from_str(&line) {
        Ok(value) => value,
        Err(error) => panic!("the production formatter emitted invalid JSON: {error}: {line}"),
    }
}

#[test]
fn an_accepted_snapshot_line_names_every_probe_class_and_omission_counter() {
    let value = parsed(
        &TickTraceRecord::Snapshot(SnapshotTrace {
            started_at: Timestamp::new(123),
            gather_ms: 17,
            probes: ProbeCosts {
                wezterm_list_ms: 1,
                per_tty_ps_ms: 2,
                ttyless_ps_ms: 3,
                repo_git_ms: 4,
                screen_ms: 5,
                total_ms: 17,
            },
            coalesced_ticks: 6,
            dropped_as_stale: 7,
        }),
        8,
    );
    for field in [
        "gather_started_at",
        "gather_ms",
        "wezterm_list_ms",
        "per_tty_ps_ms",
        "ttyless_ps_ms",
        "repo_git_ms",
        "screen_ms",
        "coalesced_ticks",
        "dropped_as_stale",
        "dropped_records",
    ] {
        assert!(value.get(field).is_some(), "missing {field}: {value}");
    }
}

#[test]
fn key_lines_distinguish_a_frame_from_the_only_two_no_frame_outcomes() {
    let cases = [
        (FrameOutcome::drawn(4), "drawn"),
        (FrameOutcome::Quit, "quit"),
        (FrameOutcome::DrawFailed, "draw_failed"),
    ];
    for (outcome, label) in cases {
        let value = parsed(
            &TickTraceRecord::Key(KeyTrace {
                event_at: Timestamp::new(123),
                outcome,
            }),
            0,
        );
        assert_eq!(value["frame"], label);
    }
}
