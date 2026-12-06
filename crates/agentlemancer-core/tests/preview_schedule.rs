//! The preview lane's schedule (R24, R30; step0 F-5, step0-r2 F-1), pure,
//! with time as data: the 500 ms deadline no command resets, identity apart from the permit, the
//! permit from the accepted tick only, and a queued `Stop` or `Shutdown` winning before any read.
//! The shell half — the same rules reaching a real lane through the shell — is
//! `crates/agentlemancer/src/preview_lane_tests.rs` (R37).

use agentlemancer_core::domain::{
    CardId, HarnessKind, InertText, PaneId, SessionId, TickId, VerifiedPane,
};
use agentlemancer_core::ports::MuxError;
use agentlemancer_core::preview::{
    PREVIEW_CADENCE_MILLIS, PREVIEW_PERMIT_MILLIS, PreviewCommand, PreviewFailure, PreviewIdentity,
    PreviewSchedule, PreviewStep, PreviewTarget, rows_of,
};
use agentlemancer_core::tick_schedule::ElapsedMillis;
use std::path::PathBuf;

fn card(session: &str) -> CardId {
    CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new(session.to_owned()),
    }
}

fn at(millis: u64) -> ElapsedMillis {
    ElapsedMillis::new(millis)
}

/// A target for `session`'s pane `pane`, verified by the tick accepted at `verified_at`.
fn target(session: &str, pane: u64, verified_at: u64) -> PreviewTarget {
    PreviewTarget {
        card: card(session),
        pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
        verified_at: at(verified_at),
    }
}

fn watch(session: &str, pane: u64, verified_at: u64) -> PreviewCommand {
    PreviewCommand::Watch(target(session, pane, verified_at))
}

/// Drives the schedule the way the lane does, every `step` ms from `from` to `to` inclusive:
/// the commands due at an instant are applied first, then every `Read` the schedule grants at
/// that instant completes at once. Returns each read's start and target.
fn drive(
    schedule: &mut PreviewSchedule,
    commands: &[(u64, PreviewCommand)],
    from: u64,
    to: u64,
    step: u64,
) -> Vec<(u64, PreviewTarget)> {
    let mut reads = Vec::new();
    let mut now = from;
    while now <= to {
        for (when, command) in commands {
            if *when == now {
                schedule.on_command(command.clone());
            }
        }
        while let PreviewStep::Read(read) = schedule.next(at(now)) {
            reads.push((now, read));
            schedule.finished();
        }
        now += step;
    }
    reads
}

fn assert_spaced(reads: &[(u64, PreviewTarget)]) {
    for pair in reads.windows(2) {
        assert!(
            pair[1].0 >= pair[0].0 + PREVIEW_CADENCE_MILLIS,
            "two read starts {} ms apart: {:?}",
            pair[1].0 - pair[0].0,
            reads.iter().map(|(start, _)| start).collect::<Vec<_>>()
        );
    }
}

#[test]
fn five_selection_changes_inside_400_ms_start_one_read_per_window_and_it_names_the_latest() {
    // A read of the previous selection has just started at t = 0; the operator then moves the
    // selection five times in 400 ms. No command resets the deadline, so nothing starts before
    // t = 500, and what starts then is the latest selection, not any of the ones passed over.
    let mut schedule = PreviewSchedule::new();
    let mut commands = Vec::new();
    for (index, when) in [0_u64, 100, 200, 300, 400].into_iter().enumerate() {
        let pane = 10 + u64::try_from(index).unwrap_or(0);
        commands.push((when, watch(&format!("s{index}"), pane, 0)));
    }
    // The read of `before` is granted before the first of the five arrives.
    schedule.on_command(watch("before", 1, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    schedule.finished();
    let reads = drive(&mut schedule, &commands, 0, 1_400, 50);

    assert_spaced(&reads);
    let Some((first, read)) = reads.first() else {
        panic!("the latest selection is read");
    };
    assert_eq!(
        *first, 500,
        "the first read for a new target waits at most 500 ms"
    );
    assert_eq!(read.identity(), target("s4", 14, 0).identity());
    assert!(
        reads.iter().all(|(_, read)| read.card == card("s4")),
        "no passed-over selection is ever read: {reads:?}"
    );
}

#[test]
fn a_tick_renewing_the_same_target_every_second_reads_every_500_ms_and_never_more() {
    let mut schedule = PreviewSchedule::new();
    let commands: Vec<(u64, PreviewCommand)> = (0..=5)
        .map(|second| (second * 1_000, watch("a", 7, second * 1_000)))
        .collect();
    let reads = drive(&mut schedule, &commands, 0, 5_000, 50);

    assert_spaced(&reads);
    let starts: Vec<u64> = reads.iter().map(|(start, _)| *start).collect();
    assert_eq!(starts, (0..=10).map(|half| half * 500).collect::<Vec<_>>());
}

#[test]
fn commands_queued_behind_a_read_in_flight_are_all_applied_before_the_next_and_stop_wins() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("old", 3, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    // While the read is in flight nothing else starts, whatever arrives.
    schedule.on_command(watch("old", 3, 0));
    schedule.on_command(watch("old", 3, 1_000));
    schedule.on_command(PreviewCommand::Stop);
    assert_eq!(schedule.next(at(600)), PreviewStep::Idle);
    schedule.finished();
    assert_eq!(
        schedule.next(at(600)),
        PreviewStep::Idle,
        "no read after Stop"
    );
    assert_eq!(schedule.next(at(2_000)), PreviewStep::Idle);
}

#[test]
fn a_read_in_flight_blocks_every_other_start() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    schedule.on_command(watch("b", 4, 0));
    assert_eq!(
        schedule.next(at(900)),
        PreviewStep::Idle,
        "never two reads in flight"
    );
    schedule.finished();
    assert!(matches!(
        schedule.next(at(900)),
        PreviewStep::Read(read) if read.card == card("b")
    ));
}

#[test]
fn shutdown_behind_queued_watches_exits_and_nothing_after_it_revives_the_lane() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    schedule.on_command(watch("b", 4, 0));
    schedule.on_command(PreviewCommand::Shutdown);
    schedule.on_command(watch("c", 5, 0));
    assert_eq!(schedule.next(at(0)), PreviewStep::Exit);
}

#[test]
fn a_selection_change_waits_for_the_deadline_of_the_previous_read() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    schedule.finished();
    schedule.on_command(watch("b", 4, 0));
    assert_eq!(schedule.next(at(120)), PreviewStep::WaitUntil(at(500)));
}

#[test]
fn a_pane_verified_by_a_tick_2500_ms_old_is_not_read() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    assert_eq!(PREVIEW_PERMIT_MILLIS, 2_500);
    assert_eq!(schedule.next(at(2_500)), PreviewStep::Idle);
    // The control: one millisecond younger is read.
    let mut fresh = PreviewSchedule::new();
    fresh.on_command(watch("a", 3, 1));
    assert!(matches!(fresh.next(at(2_500)), PreviewStep::Read(_)));
}

#[test]
fn a_stale_pane_is_resumed_only_by_a_watch_from_a_newer_tick() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    schedule.finished();
    // The gather stalls: from t = 2500 nothing is read.
    assert_eq!(schedule.next(at(3_000)), PreviewStep::Idle);

    // The same identity re-sent with the same permit (a reopened overlay, a resize) …
    schedule.on_command(watch("a", 3, 0));
    assert_eq!(schedule.next(at(3_100)), PreviewStep::Idle);
    // … or an older one, can never extend freshness.
    schedule.on_command(watch("a", 3, 0));
    schedule.on_command(PreviewCommand::Watch(PreviewTarget {
        verified_at: at(0),
        ..target("a", 3, 0)
    }));
    assert_eq!(schedule.next(at(3_150)), PreviewStep::Idle);

    // A selection change without a tick carries the same stale permit: still nothing.
    schedule.on_command(watch("b", 4, 0));
    assert_eq!(schedule.next(at(3_200)), PreviewStep::Idle);

    // A tick accepted at t = 3500 verifies the pane again: reading resumes.
    schedule.on_command(watch("b", 4, 3_500));
    assert!(matches!(
        schedule.next(at(3_500)),
        PreviewStep::Read(read) if read.card == card("b")
    ));
}

#[test]
fn a_renewal_keeps_the_later_permit_of_the_two() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 1_000));
    // A late `Watch` from an older tick arrives after the newer one: the newer permit stands.
    schedule.on_command(watch("a", 3, 0));
    assert!(matches!(schedule.next(at(3_000)), PreviewStep::Read(_)));
}

#[test]
fn stop_drops_the_target_and_a_new_watch_reads_again_on_the_same_deadline() {
    let mut schedule = PreviewSchedule::new();
    schedule.on_command(watch("a", 3, 0));
    assert!(matches!(schedule.next(at(0)), PreviewStep::Read(_)));
    schedule.finished();
    schedule.on_command(PreviewCommand::Stop);
    assert_eq!(schedule.next(at(800)), PreviewStep::Idle);
    schedule.on_command(watch("a", 3, 800));
    assert!(matches!(schedule.next(at(800)), PreviewStep::Read(_)));
}

#[test]
fn a_target_is_its_identity_and_a_reading_is_drawn_only_for_its_own() {
    let one = target("a", 3, 0);
    let renewed = target("a", 3, 2_000);
    assert_eq!(
        one.identity(),
        renewed.identity(),
        "a permit is not identity"
    );
    assert_ne!(one.identity(), target("a", 4, 0).identity());
    assert_ne!(one.identity(), target("b", 3, 0).identity());
    assert_eq!(
        one.identity(),
        PreviewIdentity {
            card: card("a"),
            pane: PaneId::new(3)
        }
    );
}

#[test]
fn every_row_of_a_read_is_its_own_inert_value() {
    let rows = rows_of("one\ntwo \u{1b}[31mred\u{1b}[0m\n\u{202e}three\n");
    assert_eq!(rows.len(), 3, "the closing newline is not a row");
    assert_eq!(rows[0], "one");
    assert!(
        rows.iter()
            .all(|row| !row.as_str().chars().any(|ch| ch.is_control() && ch != '\t')),
        "no control character survives a row: {rows:?}"
    );
    assert!(rows[2].as_str().starts_with("<U+202E>"));
    assert_eq!(rows_of(""), Vec::<InertText>::new());
    assert_eq!(
        rows_of("\n\n").len(),
        2,
        "blank rows of the screen are rows"
    );
}

#[test]
fn a_failed_read_keeps_no_byte_of_the_mux_error() {
    let argv = vec!["cli".to_owned(), "get-text".to_owned()];
    let cases = [
        (
            MuxError::CommandFailed {
                argv: argv.clone(),
                stderr: "2026-10-16T12:00:00Z ERROR no such pane".to_owned(),
            },
            PreviewFailure::NotReadable,
        ),
        (
            MuxError::Timeout {
                argv: argv.clone(),
                after_millis: 2_000,
            },
            PreviewFailure::TimedOut,
        ),
        (
            MuxError::Unavailable {
                bin: PathBuf::from("/usr/bin/wezterm"),
                source: std::io::Error::new(std::io::ErrorKind::NotFound, "gone"),
            },
            PreviewFailure::MuxUnavailable,
        ),
        (
            MuxError::Unparseable {
                argv,
                expected: "text".to_owned(),
                found: "bytes".to_owned(),
            },
            PreviewFailure::NotText,
        ),
    ];
    for (error, expected) in &cases {
        assert_eq!(PreviewFailure::of(error), *expected, "{error}");
    }
}
