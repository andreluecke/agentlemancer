//! D9's bounded production writer, exercised without timing assertions or sleeps.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, mpsc};

use agentlemancer_core::domain::Timestamp;
use agentlemancer_core::tick_schedule::{FrameOutcome, KeyTrace, TickTraceRecord, TraceShutdown};
use agentlemancer_system::tick_trace::{EnqueueOutcome, TickTraceWriter};

fn record() -> TickTraceRecord {
    TickTraceRecord::Key(KeyTrace {
        event_at: Timestamp::new(7),
        outcome: FrameOutcome::drawn(3),
    })
}

struct BlockingSink {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Write for BlockingSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let _ = self.entered.send(());
        match self.release.recv() {
            Ok(()) => match self.bytes.lock() {
                Ok(mut output) => {
                    output.extend_from_slice(bytes);
                    Ok(bytes.len())
                }
                Err(_) => Err(io::Error::other("fixture lock poisoned")),
            },
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "release disconnected",
            )),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailingSink(mpsc::Sender<()>);

impl Write for FailingSink {
    fn write(&mut self, _bytes: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(io::ErrorKind::StorageFull, "fixture full"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for FailingSink {
    fn drop(&mut self) {
        let _ = self.0.send(());
    }
}

#[derive(Clone)]
struct SharedSink(Arc<Mutex<Vec<u8>>>);

impl Write for SharedSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.0.lock() {
            Ok(mut output) => {
                output.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            Err(_) => Err(io::Error::other("fixture lock poisoned")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_full_queue_never_blocks_and_its_omissions_reach_the_next_queued_line() {
    let (entered, did_enter) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let mut writer = TickTraceWriter::with_sink(
        Box::new(BlockingSink {
            entered,
            release: blocked,
            bytes: Arc::clone(&bytes),
        }),
        1,
    );

    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert!(
        did_enter.recv().is_ok(),
        "the writer thread must own the blocked write"
    );
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::QueueFull);
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::QueueFull);
    assert!(release.send(()).is_ok());
    assert!(
        did_enter.recv().is_ok(),
        "the queued second write must begin"
    );
    assert!(release.send(()).is_ok());
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert!(
        did_enter.recv().is_ok(),
        "the post-omission write must begin"
    );
    assert!(release.send(()).is_ok());
    assert_eq!(writer.shutdown(), TraceShutdown::Drained);

    let output = match bytes.lock() {
        Ok(output) => String::from_utf8_lossy(&output).into_owned(),
        Err(error) => panic!("fixture lock must remain readable: {error:?}"),
    };
    let lines: Vec<serde_json::Value> = output
        .lines()
        .map(|line| match serde_json::from_str(line) {
            Ok(value) => value,
            Err(error) => panic!("writer emitted invalid JSON: {error}: {line}"),
        })
        .collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[2]["dropped_records"], 2);
}

#[test]
fn first_write_failure_is_surfaced_once_and_disables_later_enqueues() {
    let temp = match tempfile::TempDir::new() {
        Ok(temp) => temp,
        Err(error) => panic!("temp directory must be creatable: {error}"),
    };
    let Err(startup) = TickTraceWriter::open(temp.path(), 2) else {
        panic!("a directory must not be accepted as a trace file");
    };
    let (attempted, observed) = mpsc::channel();
    let mut writer = TickTraceWriter::with_sink(Box::new(FailingSink(attempted)), 2);
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert!(observed.recv().is_ok());
    let Some(write) = writer.take_diagnostic() else {
        panic!("the first write failure must be surfaced");
    };
    assert!(startup.to_string().starts_with("tick trace unavailable:"));
    assert!(write.to_string().starts_with("tick trace unavailable:"));
    assert_eq!(writer.take_diagnostic(), None);
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Disabled);
}

#[test]
fn shutdown_reports_drain_when_the_writer_confirms_completion() {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let mut writer = TickTraceWriter::with_sink(Box::new(SharedSink(Arc::clone(&bytes))), 2);
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert_eq!(writer.shutdown(), TraceShutdown::Drained);
    let Ok(output) = bytes.lock() else {
        panic!("fixture lock must remain readable");
    };
    assert!(
        !output.is_empty(),
        "completion means queued bytes were drained"
    );
}

#[test]
fn shutdown_reports_timeout_when_a_channel_controlled_sink_cannot_drain() {
    let (entered, did_enter) = mpsc::channel();
    let (release, blocked) = mpsc::channel();
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let mut writer = TickTraceWriter::with_sink(
        Box::new(BlockingSink {
            entered,
            release: blocked,
            bytes,
        }),
        1,
    );
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert!(did_enter.recv().is_ok());
    assert_eq!(writer.shutdown(), TraceShutdown::TimedOut);
    assert!(release.send(()).is_ok());
}

#[test]
fn an_absent_regular_file_is_created_and_receives_standalone_json_lines() {
    let temp = match tempfile::TempDir::new() {
        Ok(temp) => temp,
        Err(error) => panic!("temp directory must be creatable: {error}"),
    };
    let path = temp.path().join("tick.jsonl");
    let mut writer = match TickTraceWriter::open(&path, 2) {
        Ok(writer) => writer,
        Err(error) => panic!("a regular trace file must be creatable: {error}"),
    };
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert_eq!(writer.shutdown(), TraceShutdown::Drained);
    let output = match std::fs::read_to_string(&path) {
        Ok(output) => output,
        Err(error) => panic!("created trace must be readable: {error}"),
    };
    let lines: Vec<_> = output.lines().collect();
    assert_eq!(lines.len(), 1);
    assert!(serde_json::from_str::<serde_json::Value>(lines[0]).is_ok());
}

#[test]
fn an_existing_trace_is_appended_without_truncating_prior_lines() {
    let temp = match tempfile::TempDir::new() {
        Ok(temp) => temp,
        Err(error) => panic!("temp directory must be creatable: {error}"),
    };
    let path = temp.path().join("tick.jsonl");
    let prior = "{\"prior\":true}\n";
    if let Err(error) = std::fs::write(&path, prior) {
        panic!("existing trace must be seedable: {error}");
    }
    let mut writer = match TickTraceWriter::open(&path, 2) {
        Ok(writer) => writer,
        Err(error) => panic!("an existing regular trace must open: {error}"),
    };
    assert_eq!(writer.enqueue(record()), EnqueueOutcome::Queued);
    assert_eq!(writer.shutdown(), TraceShutdown::Drained);
    let output = match std::fs::read_to_string(&path) {
        Ok(output) => output,
        Err(error) => panic!("appended trace must be readable: {error}"),
    };
    assert!(
        output.starts_with(prior),
        "prior trace bytes were lost: {output}"
    );
    assert_eq!(output.lines().count(), 2);
}

#[test]
fn non_regular_targets_are_refused_without_creating_an_extra_file() {
    let temp = match tempfile::TempDir::new() {
        Ok(temp) => temp,
        Err(error) => panic!("temp directory must be creatable: {error}"),
    };
    assert!(TickTraceWriter::open(temp.path(), 2).is_err());
    let count = match std::fs::read_dir(temp.path()) {
        Ok(entries) => entries.count(),
        Err(error) => panic!("temporary directory must remain readable: {error}"),
    };
    assert_eq!(count, 0);
}

/// Arc 14, criterion 26 / Q18 seq 2: a snapshot line names the tick's one `list-clients` call —
/// its cost and the reading's arm — beside every field the line already carried (add-only).
#[test]
fn a_snapshot_line_names_the_list_clients_call_beside_every_existing_field() {
    use agentlemancer_core::ports::FocusReading;
    use agentlemancer_core::tick_schedule::{ProbeCosts, SnapshotTrace};
    use agentlemancer_system::tick_trace::{
        ListClientsTrace, format_snapshot_line, format_trace_line,
    };

    let snapshot = SnapshotTrace {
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
    };
    let parse = |line: Result<String, String>| -> serde_json::Value {
        let line = match line {
            Ok(line) => line,
            Err(error) => panic!("a snapshot line formats: {error}"),
        };
        match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => panic!("invalid JSON: {error}: {line}"),
        }
    };
    let plain = parse(format_trace_line(
        &TickTraceRecord::Snapshot(snapshot.clone()),
        8,
    ));
    let named = parse(format_snapshot_line(
        &snapshot,
        ListClientsTrace {
            millis: 11,
            reading: FocusReading::Unreachable,
        },
        8,
    ));
    let (Some(plain), Some(named_object)) = (plain.as_object(), named.as_object()) else {
        panic!("both lines are JSON objects: {plain} / {named}")
    };
    for (field, value) in plain {
        assert_eq!(
            named_object.get(field),
            Some(value),
            "{field} kept: {named}"
        );
    }
    assert_eq!(named["list_clients_ms"], 11, "{named}");
    assert_eq!(named["list_clients"], "Unreachable", "{named}");
    assert!(
        plain.get("list_clients").is_none(),
        "the existing door is unchanged"
    );
}

/// Arc 15 (`ADR-0032`): an accepted snapshot's line also names the two worktree lanes' costs,
/// beside every field the list-clients line already carried (add-only).
#[test]
fn a_snapshot_line_names_both_worktree_lanes_beside_every_existing_field() {
    use agentlemancer_core::ports::FocusReading;
    use agentlemancer_core::tick_schedule::{ProbeCosts, SnapshotTrace};
    use agentlemancer_system::tick_trace::{
        ListClientsTrace, WorktreeLaneTrace, format_snapshot_line, format_snapshot_line_with_lanes,
    };

    let snapshot = SnapshotTrace {
        started_at: Timestamp::new(123),
        gather_ms: 40,
        probes: ProbeCosts {
            wezterm_list_ms: 1,
            per_tty_ps_ms: 2,
            ttyless_ps_ms: 3,
            repo_git_ms: 4,
            screen_ms: 5,
            total_ms: 40,
        },
        coalesced_ticks: 0,
        dropped_as_stale: 0,
    };
    let list_clients = ListClientsTrace {
        millis: 9,
        reading: FocusReading::NoClients,
    };
    let parse = |line: Result<String, String>| -> serde_json::Value {
        let line = match line {
            Ok(line) => line,
            Err(error) => panic!("a snapshot line formats: {error}"),
        };
        match serde_json::from_str(&line) {
            Ok(value) => value,
            Err(error) => panic!("invalid JSON: {error}: {line}"),
        }
    };
    let without = parse(format_snapshot_line(&snapshot, list_clients, 0));
    let with = parse(format_snapshot_line_with_lanes(
        &snapshot,
        list_clients,
        WorktreeLaneTrace {
            per_project_git_ms: 14,
            worktree_facts_ms: 21,
        },
        0,
    ));
    let (Some(without), Some(with_object)) = (without.as_object(), with.as_object()) else {
        panic!("both lines are JSON objects")
    };
    for (field, value) in without {
        assert_eq!(with_object.get(field), Some(value), "{field} kept: {with}");
    }
    assert_eq!(with["per_project_git_ms"], 14, "{with}");
    assert_eq!(with["worktree_facts_ms"], 21, "{with}");
}
