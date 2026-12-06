//! Bounded, dedicated-thread JSON-lines writer for opt-in tick diagnostics (`ADR-0024`).

use std::io::Write;
use std::path::Path;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError};
use std::thread;
use std::time::Duration;

use agentlemancer_core::ports::FocusReading;
use agentlemancer_core::tick_schedule::{
    FrameOutcome, SnapshotTrace, TRACE_DRAIN_MILLIS, TickTraceRecord, TraceShutdown, trace_shutdown,
};

/// The single diagnostic class used when tracing cannot start or its first write fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("tick trace unavailable: {detail}")]
pub struct TraceDiagnostic {
    /// The filesystem or writer's own reason.
    pub detail: String,
}

/// The observable result of one nonblocking enqueue attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    /// The record was queued and will earn one line if the writer succeeds.
    Queued,
    /// The bounded queue was full; the omission is carried into a later queued record.
    QueueFull,
    /// Tracing had already been disabled after its one surfaced failure.
    Disabled,
}

/// The tick's one `wezterm cli list-clients` crossing (`ADR-0029`, criterion 26, Q18 seq 2), as a
/// snapshot line names it: what the call cost and which of the five readings it produced.
///
/// Carried **beside** core's [`SnapshotTrace`] rather than inside its `ProbeCosts`: that schema's
/// literals are pinned, and the trace format is add-only, so the focus call joins the line as two
/// new fields (`list_clients_ms`, `list_clients`) while every existing field keeps its name and
/// meaning. Only snapshot lines carry it — a key line has no gather behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListClientsTrace {
    /// Wall milliseconds the one `list-clients` call took, measured around the call itself.
    pub millis: u64,
    /// The reading that call produced; the line names its arm, never the pane it may carry.
    pub reading: FocusReading,
}

/// The two worktree lanes' cost in one gather (`ADR-0032`), carried beside [`SnapshotTrace`] for
/// the same reason [`ListClientsTrace`] is: the trace format is add-only, so the lanes join the
/// snapshot line as two new fields (`per_project_git_ms`, `worktree_facts_ms`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WorktreeLaneTrace {
    /// The refs lane (and sticky bare-hub reads): wall milliseconds.
    pub per_project_git_ms: u64,
    /// Row metadata and the fact lane: wall milliseconds.
    pub worktree_facts_ms: u64,
}

/// A running trace writer and its UI-thread-side bounded sender.
///
/// The UI thread performs no file I/O here: it only enqueues into the bounded channel, and every
/// `serde_json` line is formatted and written by the dedicated writer thread this type owns. The
/// one surfaced failure — a startup validation/open failure, or the writer's first write failure —
/// is routed through the same [`TraceDiagnostic`] class and returned exactly once by
/// [`Self::take_diagnostic`]; after that, enqueues report [`EnqueueOutcome::Disabled`].
pub struct TickTraceWriter {
    sender: Option<SyncSender<QueuedTrace>>,
    completion: Receiver<()>,
    failures: Receiver<TraceDiagnostic>,
    dropped: u64,
    diagnostic: Option<TraceDiagnostic>,
}

/// One successfully queued record with omissions accumulated before that enqueue.
struct QueuedTrace {
    record: TickTraceRecord,
    dropped_records: u64,
    list_clients: Option<ListClientsTrace>,
    worktrees: Option<WorktreeLaneTrace>,
}

/// Validates that `path` names a regular file, or can create one when opened.
///
/// A path that already exists and is not a regular file (a directory above all) is refused
/// without touching the target, so every non-regular target is rejected before anything is
/// created or written. A path that does not exist is left to the open call to create.
fn validate_regular_file_target(path: &Path) -> Result<(), TraceDiagnostic> {
    match std::fs::metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(_) => Err(TraceDiagnostic {
            detail: format!("{} is not a regular file", path.display()),
        }),
        Err(_) => Ok(()),
    }
}

impl TickTraceWriter {
    /// Validates and opens a regular-file target, then starts its dedicated writer thread.
    ///
    /// # Errors
    ///
    /// Returns the trace diagnostic to surface once when the target is non-regular, cannot be
    /// created, or cannot be opened. No writer is started on error.
    pub fn open(path: &Path, capacity: usize) -> Result<Self, TraceDiagnostic> {
        validate_regular_file_target(path)?;
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .map_err(|error| TraceDiagnostic {
                detail: error.to_string(),
            })?;
        Ok(Self::with_sink(Box::new(file), capacity))
    }

    /// Starts the same bounded writer over an injected sink.
    ///
    /// This is the controllable boundary for first-write-failure tests; production calls
    /// [`Self::open`] and therefore still enforces the regular-file rule.
    #[must_use]
    pub fn with_sink(sink: Box<dyn Write + Send>, capacity: usize) -> Self {
        let (queue_tx, queue_rx) = std::sync::mpsc::sync_channel::<QueuedTrace>(capacity);
        let (failure_tx, failure_rx) = std::sync::mpsc::channel();
        let (completion_tx, completion_rx) = std::sync::mpsc::channel();

        thread::spawn(move || {
            let mut sink = Some(sink);
            let mut disabled = false;
            // After a disabled write the loop stays alive in a discard-only state, so completion
            // is signalled only when the sender itself has been dropped: a record successfully
            // queued after the failure is received and discarded rather than silently never
            // delivered while `Drained` is still claimed.
            while let Ok(item) = queue_rx.recv() {
                if disabled {
                    continue;
                }
                let line = match trace_line(
                    &item.record,
                    item.dropped_records,
                    item.list_clients,
                    item.worktrees,
                ) {
                    Ok(line) => line,
                    Err(detail) => {
                        let _ = failure_tx.send(TraceDiagnostic { detail });
                        disabled = true;
                        sink = None;
                        continue;
                    }
                };
                let mut bytes = line.into_bytes();
                bytes.push(b'\n');
                if let Some(sink_ref) = sink.as_mut()
                    && let Err(error) = sink_ref.write_all(&bytes)
                {
                    let _ = failure_tx.send(TraceDiagnostic {
                        detail: error.to_string(),
                    });
                    disabled = true;
                    sink = None;
                }
            }
            drop(sink);
            let _ = completion_tx.send(());
        });

        Self {
            sender: Some(queue_tx),
            completion: completion_rx,
            failures: failure_rx,
            dropped: 0,
            diagnostic: None,
        }
    }

    /// Makes exactly one nonblocking attempt to queue one record.
    pub fn enqueue(&mut self, record: TickTraceRecord) -> EnqueueOutcome {
        self.enqueue_queued(record, None, None)
    }

    /// Makes exactly one nonblocking attempt to queue one accepted snapshot's record together
    /// with the tick's one `list-clients` crossing, so the line names that call by name.
    pub fn enqueue_snapshot(
        &mut self,
        snapshot: SnapshotTrace,
        list_clients: ListClientsTrace,
        worktrees: WorktreeLaneTrace,
    ) -> EnqueueOutcome {
        self.enqueue_queued(
            TickTraceRecord::Snapshot(snapshot),
            Some(list_clients),
            Some(worktrees),
        )
    }

    /// The one enqueue body both public doors share.
    fn enqueue_queued(
        &mut self,
        record: TickTraceRecord,
        list_clients: Option<ListClientsTrace>,
        worktrees: Option<WorktreeLaneTrace>,
    ) -> EnqueueOutcome {
        if self.diagnostic.is_some() {
            // The one failure was surfaced; tracing is disabled and stays disabled.
            return EnqueueOutcome::Disabled;
        }
        let dropped = self.dropped;
        let Some(sender) = self.sender.as_ref() else {
            return EnqueueOutcome::Disabled;
        };
        match sender.try_send(QueuedTrace {
            record,
            dropped_records: dropped,
            list_clients,
            worktrees,
        }) {
            Ok(()) => {
                // The omissions accumulated while the queue was full ride this record's line;
                // nothing was silently dropped.
                self.dropped = 0;
                EnqueueOutcome::Queued
            }
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
                // One nonblocking attempt, never a retry: the record is accounted, never lost
                // without a trace.
                self.dropped = self.dropped.saturating_add(1);
                EnqueueOutcome::QueueFull
            }
        }
    }

    /// Takes the one startup/write diagnostic, if one has not already been surfaced.
    pub fn take_diagnostic(&mut self) -> Option<TraceDiagnostic> {
        if self.diagnostic.is_some() {
            return None;
        }
        match self.failures.try_recv() {
            Ok(diagnostic) => {
                self.diagnostic = Some(diagnostic.clone());
                Some(diagnostic)
            }
            Err(_) => None,
        }
    }

    /// Requests a drain and waits at most the fixed production bound before detaching.
    #[must_use]
    pub fn shutdown(self) -> TraceShutdown {
        // Closing the channel is the writer's "drain and stop" signal: its receive loop ends once
        // every queued record has been written or discarded and no further send can arrive.
        drop(self.sender);
        let completed = self
            .completion
            .recv_timeout(Duration::from_millis(TRACE_DRAIN_MILLIS))
            .is_ok();
        // Best effort by ruling (D9): the all-records-drained guarantee holds only when the
        // completion actually arrived; a writer blocked on a dead sink is detached instead of
        // being waited on forever. The decision is the core schedule's, not this shell's.
        trace_shutdown(completed)
    }
}

/// Formats one trace record as one JSON value, with no trailing newline.
///
/// `dropped_records` is the queue-full count accumulated before this successfully queued record,
/// folded into the line's own `dropped_records` field so no omission is ever silent.
///
/// # Errors
///
/// Returns serialization's own message if a future record shape cannot be represented as JSON.
pub fn format_trace_line(record: &TickTraceRecord, dropped_records: u64) -> Result<String, String> {
    trace_line(record, dropped_records, None, None)
}

/// [`format_trace_line`] for one accepted snapshot whose gather made the tick's `list-clients`
/// call: the same line, plus `list_clients_ms` and `list_clients` (the reading's arm).
///
/// # Errors
///
/// Returns serialization's own message if a future record shape cannot be represented as JSON.
pub fn format_snapshot_line(
    snapshot: &SnapshotTrace,
    list_clients: ListClientsTrace,
    dropped_records: u64,
) -> Result<String, String> {
    trace_line(
        &TickTraceRecord::Snapshot(snapshot.clone()),
        dropped_records,
        Some(list_clients),
        None,
    )
}

/// [`format_snapshot_line`] plus the worktree lanes' two cost fields (`ADR-0032`) — the line the
/// writer thread writes for every accepted snapshot.
///
/// # Errors
///
/// Returns serialization's own message if a future record shape cannot be represented as JSON.
pub fn format_snapshot_line_with_lanes(
    snapshot: &SnapshotTrace,
    list_clients: ListClientsTrace,
    worktrees: WorktreeLaneTrace,
    dropped_records: u64,
) -> Result<String, String> {
    trace_line(
        &TickTraceRecord::Snapshot(snapshot.clone()),
        dropped_records,
        Some(list_clients),
        Some(worktrees),
    )
}

/// The one formatter both public doors and the writer thread share.
fn trace_line(
    record: &TickTraceRecord,
    dropped_records: u64,
    list_clients: Option<ListClientsTrace>,
    worktrees: Option<WorktreeLaneTrace>,
) -> Result<String, String> {
    let mut value = trace_value(record, dropped_records);
    if let (TickTraceRecord::Snapshot(_), Some(worktrees), Some(object)) =
        (record, worktrees, value.as_object_mut())
    {
        object.insert(
            "per_project_git_ms".to_owned(),
            serde_json::json!(worktrees.per_project_git_ms),
        );
        object.insert(
            "worktree_facts_ms".to_owned(),
            serde_json::json!(worktrees.worktree_facts_ms),
        );
    }
    if let (TickTraceRecord::Snapshot(_), Some(list_clients), Some(object)) =
        (record, list_clients, value.as_object_mut())
    {
        // Add-only (`ADR-0024`'s format is a diagnostic door, not a schema to reshape): the
        // existing fields are built exactly as before and these two join them.
        object.insert(
            "list_clients_ms".to_owned(),
            serde_json::json!(list_clients.millis),
        );
        object.insert(
            "list_clients".to_owned(),
            serde_json::json!(focus_arm(list_clients.reading)),
        );
    }
    serde_json::to_string(&value).map_err(|error| error.to_string())
}

/// The arm name of one [`FocusReading`], exactly as the variant is spelled — the same words
/// `gentle doctor`'s `== Focus (list-clients) ==` section prints. Exhaustive, no `_` arm.
const fn focus_arm(reading: FocusReading) -> &'static str {
    match reading {
        FocusReading::Known(_) => "Known",
        FocusReading::NoClients => "NoClients",
        FocusReading::NoFocusField => "NoFocusField",
        FocusReading::Ambiguous => "Ambiguous",
        FocusReading::Unreachable => "Unreachable",
    }
}

/// Builds one record's JSON value in the diagnostic register D9 names.
///
/// The core schedule types deliberately carry no serialization (`agentlemancer-core` has no `serde`),
/// so the value is spelled out here rather than derived: every field D9 documents appears under
/// its own name, and `dropped_records` rides every line.
fn trace_value(record: &TickTraceRecord, dropped_records: u64) -> serde_json::Value {
    match record {
        TickTraceRecord::Snapshot(snapshot) => serde_json::json!({
            "gather_started_at": snapshot.started_at.as_millis(),
            "gather_ms": snapshot.gather_ms,
            "wezterm_list_ms": snapshot.probes.wezterm_list_ms,
            "per_tty_ps_ms": snapshot.probes.per_tty_ps_ms,
            "ttyless_ps_ms": snapshot.probes.ttyless_ps_ms,
            "repo_git_ms": snapshot.probes.repo_git_ms,
            "screen_ms": snapshot.probes.screen_ms,
            "coalesced_ticks": snapshot.coalesced_ticks,
            "dropped_as_stale": snapshot.dropped_as_stale,
            "dropped_records": dropped_records,
        }),
        TickTraceRecord::Key(key) => {
            let mut object = serde_json::Map::new();
            object.insert(
                "event_at".to_owned(),
                serde_json::json!(key.event_at.as_millis()),
            );
            let (frame, event_to_frame_ms) = match key.outcome {
                FrameOutcome::Drawn { event_to_frame_ms } => ("drawn", Some(event_to_frame_ms)),
                FrameOutcome::Quit => ("quit", None),
                FrameOutcome::DrawFailed => ("draw_failed", None),
            };
            object.insert("frame".to_owned(), serde_json::json!(frame));
            if let Some(event_to_frame_ms) = event_to_frame_ms {
                object.insert(
                    "event_to_frame_ms".to_owned(),
                    serde_json::json!(event_to_frame_ms),
                );
            }
            object.insert(
                "dropped_records".to_owned(),
                serde_json::json!(dropped_records),
            );
            serde_json::Value::Object(object)
        }
    }
}
