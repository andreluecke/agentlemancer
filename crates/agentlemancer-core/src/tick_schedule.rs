//! Pure scheduling decisions for the sidebar's subprocess-bound tick (`ADR-0024`).
//!
//! This module owns no thread, channel, clock, port, or snapshot fields. The imperative shell
//! supplies monotonic elapsed milliseconds and transports each [`GatherEnvelope`] as one value.

use crate::domain::Timestamp;
use crate::plan::Command;

/// Successful tty-less discovery samples are no older than this many monotonic milliseconds.
pub const DISCOVERY_INTERVAL_MILLIS: u64 = 5_000;

/// Successful repository answers are no older than this many monotonic milliseconds.
pub const REPO_CACHE_TTL_MILLIS: u64 = 10_000;

/// How long production shutdown waits for the trace writer's completion signal.
pub const TRACE_DRAIN_MILLIS: u64 = 500;

/// Monotonic elapsed time supplied by the shell, never a wall-clock timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ElapsedMillis(u64);

impl ElapsedMillis {
    /// Constructs one monotonic elapsed-time reading.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the underlying millisecond count.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// The generation of deliberate, potentially mutating action batches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ActionGeneration(u64);

impl ActionGeneration {
    /// The generation before any action batch has completed.
    pub const ZERO: Self = Self(0);

    /// Returns the underlying counter.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

/// Why the loop requests a gather.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatherCause {
    /// The sidebar has started and has no accepted snapshot yet.
    Startup,
    /// The periodic ticker fired.
    Tick,
    /// An event or tracking file changed.
    FilesChanged,
    /// A stale result was dropped and must be replaced immediately.
    StaleReplacement,
}

/// The immutable stamp attached when one gather is requested.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GatherRequest {
    id: GatherRequestId,
    generation: ActionGeneration,
    cause: GatherCause,
    coalesced_ticks: u64,
}

/// Run-local identity of one gather request and its provisional cache effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GatherRequestId(u64);

impl GatherRequestId {
    /// A request identity from its run-local counter value — for the pure consumers' tests; the scheduler
    /// is the only production source of one.
    #[must_use]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the underlying run-local counter.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }
}

impl GatherRequest {
    /// This run-local request's identity.
    #[must_use]
    pub const fn id(&self) -> GatherRequestId {
        self.id
    }

    /// The action generation current when this request was posted.
    #[must_use]
    pub const fn generation(&self) -> ActionGeneration {
        self.generation
    }

    /// Why this request was posted.
    #[must_use]
    pub const fn cause(&self) -> GatherCause {
        self.cause
    }

    /// Tick wakes folded into this request while its predecessor was in flight.
    #[must_use]
    pub const fn coalesced_ticks(&self) -> u64 {
        self.coalesced_ticks
    }
}

/// One complete gather result. `snapshot` is indivisible by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatherEnvelope<T> {
    /// The request whose generation this result carries.
    pub request: GatherRequest,
    /// Every fact gathered for one instant.
    pub snapshot: T,
}

/// What accepting one gather result tells the imperative shell to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GatherCompletion<T> {
    /// The generation still matches; publish this whole snapshot.
    Accepted {
        /// The indivisible snapshot to publish.
        snapshot: T,
        /// Tick wakes folded while the accepted gather was in flight.
        coalesced_ticks: u64,
        /// Stale results dropped since the previous accepted result.
        dropped_as_stale: u64,
        /// A coalesced follow-up request, when one is owed.
        next: Option<GatherRequest>,
        /// Commit the successful samples obtained by this accepted request.
        cache: GatherCacheAction,
    },
    /// The generation changed; preserve the current frame and post `replacement` immediately.
    DroppedStale {
        /// The replacement request already stamped with the current generation.
        replacement: GatherRequest,
        /// Discard the samples obtained by the stale request before running its replacement.
        cache: GatherCacheAction,
    },
}

/// What the worker must do with successful samples obtained by a completed gather.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatherCacheAction {
    /// Make this accepted request's provisional successful samples reusable.
    Commit(GatherRequestId),
    /// Forget this stale request's provisional samples before gathering its replacement.
    Discard(GatherRequestId),
}

/// Whether execution of an attempted command batch succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandBatchOutcome {
    /// Every attempted command succeeded.
    Succeeded,
    /// At least one attempted command failed, possibly after partial mutation.
    Failed,
}

/// One handled action at the generation boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionBatch<'a> {
    /// These commands were attempted, with one outcome for the whole batch.
    Attempted {
        /// The exact [`Command`] variants execution attempted.
        commands: &'a [Command],
        /// Success does not decide generation advancement, but remains explicit for the test.
        outcome: CommandBatchOutcome,
    },
    /// Planning refused before a mutating command was attempted.
    Refused,
    /// The user armed a confirmation but no command ran.
    ConfirmationArmed,
    /// Selection, navigation, or another UI-only operation.
    UiOnly,
    /// A worktree creation was attempted (`ADR-0044`): git was asked, so the world may have
    /// changed whatever the result — the next gather must list what git did.
    WorktreeWritten,
    /// A Spell's `summon` Step spawned (or tried to spawn) a pane outside `Shell::act`
    /// (`ADR-0057`): the world may have changed whatever the result.
    PaneSpawned,
}

/// The run-local one-in-flight gather state machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickSchedule {
    generation: ActionGeneration,
    next_request: u64,
    in_flight: Option<GatherRequest>,
    follow_up: bool,
    coalesced_ticks: u64,
    dropped_as_stale: u64,
}

impl Default for TickSchedule {
    fn default() -> Self {
        Self::new()
    }
}

impl TickSchedule {
    /// Constructs an idle schedule in generation zero.
    #[must_use]
    pub fn new() -> Self {
        Self {
            generation: ActionGeneration::ZERO,
            next_request: 0,
            in_flight: None,
            follow_up: false,
            coalesced_ticks: 0,
            dropped_as_stale: 0,
        }
    }

    /// Returns the current action generation.
    #[must_use]
    pub const fn generation(&self) -> ActionGeneration {
        self.generation
    }

    /// Requests a gather, or records one owed follow-up when another is already in flight.
    pub fn request(&mut self, cause: GatherCause) -> Option<GatherRequest> {
        let tick_wakes = u64::from(cause == GatherCause::Tick);
        self.request_batch(cause, tick_wakes)
    }

    /// Requests one gather for a drained wake batch while preserving every folded tick for
    /// coalescing diagnostics. `tick_wakes` is cardinality, not elapsed time.
    pub fn request_batch(&mut self, cause: GatherCause, tick_wakes: u64) -> Option<GatherRequest> {
        if self.in_flight.is_some() {
            // At most one gather is in flight (D4). Never start a second: record that a follow-up
            // is owed and fold every tick wake into its coalescing count, so N ticks arriving
            // while a gather is in flight cost exactly one more gather, never N and never zero.
            self.follow_up = true;
            self.coalesced_ticks = self.coalesced_ticks.saturating_add(tick_wakes);
            return None;
        }
        Some(self.mint(cause, 0))
    }

    /// Mints and records one gather request stamped with the current generation.
    ///
    /// The single minting site, shared by [`Self::request_batch`] and [`Self::complete`], so every
    /// request that exists — the initial one, a coalesced follow-up, a stale replacement — is
    /// written by the same code and can never carry a different generation than the schedule's own
    /// (D2, D3).
    fn mint(&mut self, cause: GatherCause, coalesced_ticks: u64) -> GatherRequest {
        let request = GatherRequest {
            id: GatherRequestId(self.next_request),
            generation: self.generation,
            cause,
            coalesced_ticks,
        };
        self.next_request = self.next_request.saturating_add(1);
        self.in_flight = Some(request);
        request
    }

    /// Records one handled action, advancing once for an attempted batch containing a mutating
    /// [`Command`] whether that batch succeeded or failed.
    pub fn finish_action_batch(&mut self, batch: ActionBatch<'_>) {
        match batch {
            ActionBatch::Attempted { commands, .. } => {
                // Keyed on the `Command` variants themselves (D3/R53), never on the user's verb or
                // the batch's outcome: partial mutation is possible, so success and failure advance
                // identically, exactly once, after the whole batch. The mutating variants are
                // enumerated, not inferred; a zoom is one (`ADR-0033`) because it resizes the
                // tab, so a listing taken before it reports the old `is_zoomed` and widths.
                let advances = commands.iter().any(|command| {
                    matches!(
                        command,
                        Command::Spawn(_)
                            | Command::SpawnShell(_)
                            | Command::SpawnLanding(_)
                            | Command::MovePane { .. }
                            | Command::SetZoom { .. }
                            | Command::SignalAgent { .. }
                            | Command::SaveTracking(_)
                            | Command::RenameNative { .. }
                            | Command::RemoveWorktree { .. }
                            | Command::RemoveRequestedWorktree { .. }
                            | Command::ForceRemoveWorktree { .. }
                    )
                });
                if advances {
                    self.generation = ActionGeneration(self.generation.as_u64().saturating_add(1));
                }
            }
            ActionBatch::WorktreeWritten | ActionBatch::PaneSpawned => {
                self.generation = ActionGeneration(self.generation.as_u64().saturating_add(1));
            }
            ActionBatch::Refused | ActionBatch::ConfirmationArmed | ActionBatch::UiOnly => {
                // Planning refused, a confirmation was armed without a command, or the batch was
                // UI-only: none of these mutate the world and none advances the generation.
            }
        }
    }

    /// Accepts one whole result or drops it whole and returns an immediate replacement.
    pub fn complete<T>(&mut self, result: GatherEnvelope<T>) -> GatherCompletion<T> {
        if result.request.generation == self.generation {
            // The generation is unchanged: accept the envelope whole, clear the in-flight slot, and
            // issue exactly one fresh request when a follow-up was owed while the gather ran (its
            // coalesced ticks recorded on the accepted result for the trace, D9). No clock is read
            // anywhere on this path (D3): the decision is plain integer equality.
            //
            // A `StaleReplacement` accepted here carries tick wakes folded while its dropped
            // predecessor was in flight — the one class of ticks no accepted result has reported
            // (a dropped envelope emits no accepted record). They ride this request's own count and
            // are combined with the wakes folded while *this* request ran, so coalescing is never
            // lost across a stale drop. An ordinary follow-up carries that count only as a copy of
            // its preceding accepted result's (already reported), so it is never counted twice.
            self.in_flight = None;
            let coalesced = self
                .coalesced_ticks
                .saturating_add(unreported_inherited_ticks(&result.request));
            let dropped = self.dropped_as_stale;
            self.dropped_as_stale = 0;
            let next = if self.follow_up {
                self.follow_up = false;
                self.coalesced_ticks = 0;
                let cause = if coalesced > 0 {
                    GatherCause::Tick
                } else {
                    GatherCause::FilesChanged
                };
                Some(self.mint(cause, coalesced))
            } else {
                None
            };
            GatherCompletion::Accepted {
                snapshot: result.snapshot,
                coalesced_ticks: coalesced,
                dropped_as_stale: dropped,
                next,
                cache: GatherCacheAction::Commit(result.request.id),
            }
        } else {
            // The generation changed in flight: drop the envelope whole without looking further,
            // count it against the next accepted result, and hand back an already-stamped
            // replacement so the caller posts it immediately (A6). Ticks coalesced while the stale
            // gather ran are not lost — they ride the replacement's own count, joined with any
            // earlier unreported ticks that already rode this request when it was itself a stale
            // replacement, so a chain of stale drops keeps its whole coalescing total.
            self.dropped_as_stale = self.dropped_as_stale.saturating_add(1);
            let coalesced = self
                .coalesced_ticks
                .saturating_add(unreported_inherited_ticks(&result.request));
            self.follow_up = false;
            self.coalesced_ticks = 0;
            let replacement = self.mint(GatherCause::StaleReplacement, coalesced);
            GatherCompletion::DroppedStale {
                replacement,
                cache: GatherCacheAction::Discard(result.request.id),
            }
        }
    }
}

/// The tick wakes `request` inherited from a dropped predecessor, which no accepted result has
/// reported yet.
///
/// Only a [`GatherCause::StaleReplacement`] carries such a count: it is minted with the wakes
/// folded while its dropped predecessor was in flight, and a dropped envelope emits no accepted
/// record, so they become payable exactly once, when the replacement itself is accepted — combined
/// with the wakes folded while the replacement ran. An ordinary follow-up's count is only a copy of
/// what its preceding accepted result already reported, so adding it again would double-count.
#[must_use]
fn unreported_inherited_ticks(request: &GatherRequest) -> u64 {
    if request.cause() == GatherCause::StaleReplacement {
        request.coalesced_ticks()
    } else {
        0
    }
}

/// Whether a successful observation was made by this gather or reused from an earlier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleReach {
    /// The underlying probe succeeded during this gather.
    Fresh,
    /// The value came from an earlier successful probe.
    Reused,
}

/// One successful sample and its honest freshness provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample<T> {
    /// The sampled rows or answer.
    pub value: T,
    /// Whether this gather obtained or reused it.
    pub reach: SampleReach,
}

/// The next operation required by a successful-sample cadence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CadenceDecision<T> {
    /// Call the underlying probe now.
    Probe,
    /// Reuse this prior successful answer.
    Reuse(Sample<T>),
}

/// A cache whose age starts only when an underlying probe succeeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuccessfulCadence<T> {
    interval_millis: u64,
    successful: Option<(ElapsedMillis, T)>,
}

impl<T: Clone> SuccessfulCadence<T> {
    /// Constructs an empty cadence with this freshness interval.
    #[must_use]
    pub fn new(interval_millis: u64) -> Self {
        Self {
            interval_millis,
            successful: None,
        }
    }

    /// Decides from injected monotonic elapsed time alone whether to probe or reuse.
    #[must_use]
    pub fn decide(&self, now: ElapsedMillis) -> CadenceDecision<T> {
        match &self.successful {
            None => CadenceDecision::Probe,
            Some((at, value)) => {
                let due_at = ElapsedMillis::new(at.as_u64().saturating_add(self.interval_millis));
                if now >= due_at {
                    CadenceDecision::Probe
                } else {
                    CadenceDecision::Reuse(Sample {
                        value: value.clone(),
                        reach: SampleReach::Reused,
                    })
                }
            }
        }
    }

    /// Records a successful probe and returns it marked fresh.
    pub fn record_success(&mut self, now: ElapsedMillis, value: T) -> Sample<T> {
        self.successful = Some((now, value.clone()));
        Sample {
            value,
            reach: SampleReach::Fresh,
        }
    }

    /// Keeps and returns the last successful rows as reused after a failed fresh attempt.
    #[must_use]
    pub fn record_failure(&self) -> Option<Sample<T>> {
        // A failure is never cached: `self.successful` is untouched, so a due probe stays due on
        // the next call. The previous successful rows, when any exist, stay available as `Reused`
        // (D5) rather than becoming an absence anybody could read as death.
        match &self.successful {
            Some((_, value)) => Some(Sample {
                value: value.clone(),
                reach: SampleReach::Reused,
            }),
            None => None,
        }
    }
}

/// Probe-class costs attached to a gather for diagnostics only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeCosts {
    /// Time spent listing `WezTerm` panes.
    pub wezterm_list_ms: u64,
    /// Time spent on per-tty process listings.
    pub per_tty_ps_ms: u64,
    /// Time spent on tty-less process discovery.
    pub ttyless_ps_ms: u64,
    /// Time spent resolving repository folders.
    pub repo_git_ms: u64,
    /// Time spent reading selected pane screens.
    pub screen_ms: u64,
    /// Time spent in the complete gather.
    pub total_ms: u64,
}

/// One accepted gather's trace payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotTrace {
    /// Wall-clock stamp at gather start, used only for diagnostic correlation.
    pub started_at: Timestamp,
    /// Complete gather duration.
    pub gather_ms: u64,
    /// Durations split by probe class.
    pub probes: ProbeCosts,
    /// Tick wakes coalesced while this gather was in flight.
    pub coalesced_ticks: u64,
    /// Stale results omitted since the preceding accepted snapshot.
    pub dropped_as_stale: u64,
}

/// How one handled key event reached, or failed to reach, its next frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameOutcome {
    /// The first redraw attempt after handling succeeded.
    Drawn {
        /// Injected event-to-frame elapsed milliseconds.
        event_to_frame_ms: u64,
    },
    /// Handling quit before a redraw could occur.
    Quit,
    /// The first redraw attempt failed.
    DrawFailed,
}

impl FrameOutcome {
    /// Constructs a successful redraw outcome.
    #[must_use]
    pub const fn drawn(event_to_frame_ms: u64) -> Self {
        Self::Drawn { event_to_frame_ms }
    }
}

/// One key event's trace payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTrace {
    /// Wall-clock event stamp, used only for diagnostic correlation.
    pub event_at: Timestamp,
    /// How this event reached or failed to reach its next frame.
    pub outcome: FrameOutcome,
}

/// One handled key's wall-clock correlation stamp and injected monotonic start reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandledKey {
    /// Wall-clock stamp retained only for the diagnostic record.
    pub event_at: Timestamp,
    /// Monotonic elapsed reading used to calculate event-to-frame duration.
    pub handled_at: ElapsedMillis,
}

/// One record offered to the bounded trace writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickTraceRecord {
    /// One accepted snapshot; stale snapshots never mint this record.
    Snapshot(SnapshotTrace),
    /// One handled key event.
    Key(KeyTrace),
}

/// Tracks every key in one drained batch until the first redraw attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameBatch {
    keys: Vec<HandledKey>,
}

impl FrameBatch {
    /// Starts a batch containing every handled key's correlation and monotonic stamps.
    #[must_use]
    pub fn new(keys: Vec<HandledKey>) -> Self {
        Self { keys }
    }

    /// Ends every key at one successful redraw endpoint.
    #[must_use]
    pub fn redrawn(self, endpoint: ElapsedMillis) -> Vec<TickTraceRecord> {
        self.keys
            .into_iter()
            .map(|key| {
                TickTraceRecord::Key(KeyTrace {
                    event_at: key.event_at,
                    outcome: FrameOutcome::Drawn {
                        event_to_frame_ms: endpoint
                            .as_u64()
                            .saturating_sub(key.handled_at.as_u64()),
                    },
                })
            })
            .collect()
    }

    /// Ends every key with the typed quit outcome.
    #[must_use]
    pub fn quit(self) -> Vec<TickTraceRecord> {
        self.keys
            .into_iter()
            .map(|key| {
                TickTraceRecord::Key(KeyTrace {
                    event_at: key.event_at,
                    outcome: FrameOutcome::Quit,
                })
            })
            .collect()
    }

    /// Ends every key with the typed draw-failure outcome.
    #[must_use]
    pub fn draw_failed(self) -> Vec<TickTraceRecord> {
        self.keys
            .into_iter()
            .map(|key| {
                TickTraceRecord::Key(KeyTrace {
                    event_at: key.event_at,
                    outcome: FrameOutcome::DrawFailed,
                })
            })
            .collect()
    }
}

/// The result of the trace writer's bounded shutdown wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TraceShutdown {
    /// The writer confirmed that every queued record was drained.
    Drained,
    /// No completion arrived inside the production bound; the writer was detached.
    TimedOut,
}

/// Decides shutdown from an injected completion observation, without waiting in a test.
#[must_use]
pub fn trace_shutdown(completed: bool) -> TraceShutdown {
    if completed {
        TraceShutdown::Drained
    } else {
        TraceShutdown::TimedOut
    }
}
