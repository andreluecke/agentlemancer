//! The interval algebra of the four timing stats and their composition (ADR-0049's
//! slice-2 addendum). Pure and memory-only: executions are intervals on the epoch-millisecond
//! line with exact decimal endpoints; a stat's **wall** is the union of its executions' intervals
//! (touching and overlapping merged, an idle gap never bridged) and its **busy** is the sum of
//! their lengths over distinct identities. No float arithmetic exists here: a native number
//! reaches this module as an exact [`Decimal`].

use std::cmp::Ordering;
use std::collections::BTreeMap;

use super::{
    BusyTime, Decimal, Fact, FactSource, Reason, Span, TimeComponent, TimingReason, WallTime,
};
use crate::domain::{HarnessKind, Timestamp};

/// An execution's identity: who it is, so one identity adds busy once and two add twice.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ExecutionId(String);

impl ExecutionId {
    /// The identity `id` (callers build it as `<file>#<record id>` or `<file>#job:<id>#<n>`).
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

/// Why an interval could not be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum IntervalError {
    /// The end is before the start.
    #[error("an end before its start")]
    Backwards,
    /// An endpoint is past the exact decimal's bounds.
    #[error("past the exact bounds")]
    Overflow,
}

/// A span on the epoch-millisecond line, `start <= end`, exact decimal endpoints. Its length is
/// computed once, checked, when it is made: an interval whose length the exact decimal cannot hold
/// does not exist, so no length is ever a guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interval {
    start: Decimal,
    end: Decimal,
    length: Span,
}

impl Interval {
    /// The interval `[start, end]`.
    ///
    /// # Errors
    ///
    /// [`IntervalError::Backwards`] when `end < start`; [`IntervalError::Overflow`] when
    /// `end - start` is past the exact decimal's bounds.
    pub fn new(start: Decimal, end: Decimal) -> Result<Self, IntervalError> {
        if end < start {
            return Err(IntervalError::Backwards);
        }
        let length = end
            .checked_sub(start)
            .and_then(|difference| Span::from_decimal(difference).ok())
            .ok_or(IntervalError::Overflow)?;
        Ok(Self { start, end, length })
    }

    /// `[start, start + duration]`, checked.
    ///
    /// # Errors
    ///
    /// [`IntervalError::Overflow`] when the end is past the exact decimal's bounds.
    pub fn from_start(start: Decimal, duration: Span) -> Result<Self, IntervalError> {
        let end = start
            .checked_add(duration.decimal())
            .ok_or(IntervalError::Overflow)?;
        Self::new(start, end)
    }

    /// The start.
    #[must_use]
    pub const fn start(self) -> Decimal {
        self.start
    }

    /// The end.
    #[must_use]
    pub const fn end(self) -> Decimal {
        self.end
    }

    /// `end - start`, exact.
    #[must_use]
    pub const fn length(self) -> Span {
        self.length
    }
}

/// How one execution's evidence was proved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    /// A native duration or stamp the Harness wrote for the event itself.
    Native,
    /// Paired stamps of two records.
    Stamps,
}

/// One execution: its identity, its wall interval and busy span, each with its proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Execution {
    /// Who it is.
    pub id: ExecutionId,
    /// The interval it occupied.
    pub wall: Interval,
    /// How the interval was proved.
    pub wall_proof: Proof,
    /// The span it adds to a busy sum.
    pub busy: Span,
    /// How the span was proved.
    pub busy_proof: Proof,
}

/// What a set may say before and beyond its executions: a **standing** that outranks every
/// interval in it. A reader sets it from the facts that already decide today's `Unknown`s; the
/// default is [`Standing::Observed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Standing {
    /// The reader read the source and counts what it found.
    #[default]
    Observed,
    /// Ownership of the Session's own work is unproved (Rules Ou, Fk, Mo). The carried
    /// [`Reason`] is the one today's owned facts carry for that miss.
    Unowned(Reason),
    /// The source cannot speak for this stat at all (an unsupported schema, an unreadable store).
    Unobserved(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Slot {
    Usable(Execution),
    /// The same identity with different evidence: neither account is used.
    Conflict,
}

/// The set a component is folded from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExecutionSet {
    entries: BTreeMap<ExecutionId, Slot>,
    standing: Standing,
    lost: Vec<TimingReason>,
    bounds: Vec<TimingReason>,
    malformed: bool,
}

fn note(list: &mut Vec<TimingReason>, reason: TimingReason) {
    if !list.contains(&reason) {
        list.push(reason);
    }
}

impl ExecutionSet {
    /// A set whose standing is `Unowned(reason)`; later calls are accepted and outranked.
    #[must_use]
    pub fn unowned(reason: Reason) -> Self {
        Self {
            standing: Standing::Unowned(reason),
            ..Self::default()
        }
    }

    /// A set whose standing is `Unobserved(reason)`; later calls are accepted and outranked.
    #[must_use]
    pub fn unobserved(reason: Reason) -> Self {
        Self {
            standing: Standing::Unobserved(reason),
            ..Self::default()
        }
    }

    /// The standing.
    #[must_use]
    pub const fn standing(&self) -> Standing {
        self.standing
    }

    /// Inserts; a second insert of an identity with equal evidence is a no-op, with different
    /// evidence the identity is *conflicting*: neither account is used and it is recorded as lost
    /// with [`TimingReason::NativeIntervalIncomplete`].
    pub fn insert(&mut self, execution: Execution) {
        match self.entries.get(&execution.id) {
            None => {
                self.entries
                    .insert(execution.id.clone(), Slot::Usable(execution));
            }
            Some(Slot::Usable(held)) if *held == execution => {}
            Some(Slot::Conflict) => {}
            Some(Slot::Usable(_)) => {
                self.entries.insert(execution.id, Slot::Conflict);
                self.lose(TimingReason::NativeIntervalIncomplete);
            }
        }
    }

    /// An interval the source holds that this reader could not complete (a start without an end,
    /// a request without a duration). Reasons are kept in order of first appearance.
    pub fn lose(&mut self, reason: TimingReason) {
        note(&mut self.lost, reason);
    }

    /// A coverage limit the source declares: the value is a lower bound by its nature, even over
    /// no execution.
    pub fn bound(&mut self, reason: TimingReason) {
        note(&mut self.bounds, reason);
    }

    /// Invalid evidence reached this set (a negative duration, an end before its start, a number
    /// past the exact bounds): the components it would feed are unknown, never clamped.
    pub const fn malformed(&mut self) {
        self.malformed = true;
    }

    fn usable(&self) -> impl Iterator<Item = &Execution> {
        self.entries.values().filter_map(|slot| match slot {
            Slot::Usable(execution) => Some(execution),
            Slot::Conflict => None,
        })
    }

    /// The quality table, rows 1–4 and 5–7 around a computed value.
    fn component(
        &self,
        source: FactSource,
        value: Option<(Span, Proof)>,
        any_usable: bool,
    ) -> TimeComponent {
        let make = |fact: Fact<Span>, reasons: Vec<TimingReason>| TimeComponent {
            fact,
            source,
            reasons,
        };
        match self.standing {
            Standing::Unowned(reason) => {
                return make(Fact::Unknown(reason), vec![TimingReason::OwnershipUnproved]);
            }
            Standing::Unobserved(reason) => return make(Fact::Unknown(reason), Vec::new()),
            Standing::Observed => {}
        }
        let mut reasons = self.lost.clone();
        for bound in &self.bounds {
            note(&mut reasons, *bound);
        }
        let Some((value, proof)) = value else {
            return make(Fact::Unknown(Reason::MalformedRecord), Vec::new());
        };
        if self.malformed {
            return make(Fact::Unknown(Reason::MalformedRecord), Vec::new());
        }
        if !self.lost.is_empty() && !any_usable {
            return make(Fact::Unknown(Reason::NotRecorded), reasons);
        }
        if !self.lost.is_empty() || !self.bounds.is_empty() {
            return make(Fact::Partial(value), reasons);
        }
        match proof {
            Proof::Stamps => make(Fact::Estimated(value), Vec::new()),
            Proof::Native => make(Fact::Exact(value), Vec::new()),
        }
    }

    /// Union of walls (touching and overlapping merged, sorted once), checked.
    #[must_use]
    pub fn wall(&self, source: FactSource) -> TimeComponent {
        let mut intervals: Vec<Interval> = self.usable().map(|e| e.wall).collect();
        let any = !intervals.is_empty();
        let proof = if self.usable().any(|e| e.wall_proof == Proof::Stamps) {
            Proof::Stamps
        } else {
            Proof::Native
        };
        intervals.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
        let mut total = Some(Decimal::ZERO);
        let mut current: Option<Interval> = None;
        let close = |total: &mut Option<Decimal>, run: Interval| {
            *total = total.and_then(|t| t.checked_add(run.length().decimal()));
        };
        for next in intervals {
            current = match current {
                None => Some(next),
                Some(run) if next.start <= run.end => {
                    let end = match next.end.cmp(&run.end) {
                        Ordering::Greater => next.end,
                        _ => run.end,
                    };
                    // A merged run whose length is past the exact bounds is a lost total.
                    if let Ok(merged) = Interval::new(run.start, end) {
                        Some(merged)
                    } else {
                        total = None;
                        Some(next)
                    }
                }
                Some(run) => {
                    close(&mut total, run);
                    Some(next)
                }
            };
        }
        if let Some(run) = current {
            close(&mut total, run);
        }
        let value = total
            .and_then(|t| Span::from_decimal(t).ok())
            .map(|s| (s, proof));
        self.component(source, value, any)
    }

    /// Σ busy over distinct identities, checked; an overflow is `Unknown(MalformedRecord)`.
    #[must_use]
    pub fn busy(&self, source: FactSource) -> TimeComponent {
        let any = self.usable().next().is_some();
        let proof = if self.usable().any(|e| e.busy_proof == Proof::Stamps) {
            Proof::Stamps
        } else {
            Proof::Native
        };
        let mut sum = Some(Decimal::ZERO);
        for execution in self.usable() {
            sum = sum.and_then(|s| s.checked_add(execution.busy.decimal()));
        }
        let value = sum
            .and_then(|s| Span::from_decimal(s).ok())
            .map(|s| (s, proof));
        self.component(source, value, any)
    }
}

/// The source of each stat's [`FactSource`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EvidenceSources {
    /// The turn wall's.
    pub turn: FactSource,
    /// The model wall's (and busy's, unless `model_busy` carries its own).
    pub model: FactSource,
    /// The tool wall's and busy's before any hook refinement.
    pub tool: FactSource,
    /// The waiting wall's.
    pub waiting: FactSource,
}

impl Default for EvidenceSources {
    fn default() -> Self {
        Self {
            turn: FactSource::NoReader,
            model: FactSource::NoReader,
            tool: FactSource::NoReader,
            waiting: FactSource::NoReader,
        }
    }
}

/// A Claude Code foreground execution proved by stamps that a hook may refine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTool {
    /// The `tool_use` id.
    pub tool_use_id: String,
    /// The subagent file's agent id when the tool ran inside one.
    pub agent: Option<String>,
    /// `[tool_use.timestamp, tool_result.timestamp]`.
    pub stamps: Interval,
    /// The `tool_result` record's stamp, where a hook's duration ends.
    pub result_at: Decimal,
}

/// What a reader hands the composition: per stat, the native executions and losses it proved,
/// plus the opencode turns (for clipping) and the Claude tool executions awaiting hook durations.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TimingEvidence {
    /// The turns' segments.
    pub turn: ExecutionSet,
    /// The model requests.
    pub model_wall: ExecutionSet,
    /// A busy that replaces the sum of `model_wall` (Claude's whole-tree checkpoint).
    pub model_busy: Option<TimeComponent>,
    /// The tool executions.
    pub tool: ExecutionSet,
    /// The waits the transcript or database itself records.
    pub waiting: ExecutionSet,
    /// Claude: stamp-proved executions a hook may refine.
    pub pending_tools: Vec<PendingTool>,
    /// opencode: the turns an ask edge is clipped to (Rule Ow).
    pub turns_for_clipping: Vec<Interval>,
    /// opencode: the first turn's start (coverage, Rule Ow).
    pub history_from: Option<Decimal>,
    /// The source of each stat.
    pub sources: EvidenceSources,
}

/// `DeliveredEvent::order_key()` whole, in its own comparison order — `(generation, run head line,
/// pid offset, physical line)` (ADR-0039). The derived `Ord` **is** the order: nothing compares a
/// field alone, and the pid offset (signed) sits before the physical line, so a spawn run's
/// pid-inverted lines read in their true order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct DeliveryKey {
    /// The file generation.
    pub generation: u64,
    /// The physical line of the spawn run's head.
    pub run_head: u64,
    /// The pid's offset within its run.
    pub pid_offset: i64,
    /// The physical line.
    pub line: u64,
}

/// What an event means to the composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimingEventKind {
    /// A Claude Code `PostToolUse`/`PostToolUseFailure`.
    ToolEnded {
        /// The `tool_use_id`.
        tool_use_id: Option<String>,
        /// Its `duration_ms`.
        duration_ms: Option<u64>,
        /// The subagent's `agent_id`.
        agent_id: Option<String>,
    },
    /// opencode's `permission.asked` / `question.asked`.
    WaitOpened,
    /// An opencode line that answers or ends an ask.
    WaitClosed,
    /// Any other line.
    Other,
}

/// Normalised event-log input (core never sees `HookEventV1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimingEvent {
    /// Its place in the Session's history.
    pub key: DeliveryKey,
    /// The reporter's stamp: elapsed-time evidence only, never an order key.
    pub at: Timestamp,
    /// What it means.
    pub kind: TimingEventKind,
}

/// What the history did not or could not cover.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryGaps {
    /// Lines consumed that are not events.
    pub skipped_lines: u64,
    /// Generations known lost.
    pub missing_generations: u64,
}

impl HistoryGaps {
    /// Whether nothing was skipped or lost.
    #[must_use]
    pub const fn is_clean(self) -> bool {
        self.skipped_lines == 0 && self.missing_generations == 0
    }
}

/// A Session's whole event history: `events` strictly ascending by `key` (the caller sorts and
/// deduplicates; [`compose`] folds in that order and never re-sorts).
#[derive(Debug, Clone, Copy)]
pub struct TimingHistory<'a> {
    /// The events.
    pub events: &'a [TimingEvent],
    /// What is missing.
    pub gaps: HistoryGaps,
}

/// The four stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimingFacts {
    /// Turn wall.
    pub turn: WallTime,
    /// Model wall and busy.
    pub model: BusyTime,
    /// Tool wall and busy.
    pub tool: BusyTime,
    /// Waiting wall.
    pub waiting: WallTime,
}

fn millis(at: Timestamp) -> Option<Decimal> {
    u64::try_from(at.as_millis()).ok().map(Decimal::from_u64)
}

/// Rule Cu's hook refinement over a copy of the tool set. Returns the working set and the
/// source.
fn refine_tools(
    evidence: &TimingEvidence,
    history: &TimingHistory<'_>,
) -> (ExecutionSet, FactSource, FactSource) {
    let mut set = evidence.tool.clone();
    if evidence.pending_tools.is_empty() {
        return (set, evidence.sources.tool, evidence.sources.tool);
    }
    let mut matched = 0_usize;
    for pending in &evidence.pending_tools {
        let mut duration: Option<u64> = None;
        let mut agreeing = !pending.tool_use_id.is_empty();
        if agreeing {
            for event in history.events {
                let TimingEventKind::ToolEnded {
                    tool_use_id: Some(id),
                    duration_ms,
                    agent_id,
                } = &event.kind
                else {
                    continue;
                };
                if *id != pending.tool_use_id {
                    continue;
                }
                let compatible = match (agent_id, &pending.agent) {
                    (None, _) => true,
                    (Some(seen), Some(owner)) => seen == owner,
                    (Some(_), None) => false,
                };
                let Some(ms) = duration_ms else { continue };
                if !compatible {
                    continue;
                }
                match duration {
                    None => duration = Some(*ms),
                    Some(held) if held == *ms => {}
                    Some(_) => agreeing = false,
                }
            }
        }
        let id = ExecutionId::new(format!("tool_use:{}", pending.tool_use_id));
        let hooked = duration.filter(|_| agreeing).and_then(|ms| {
            let span = Span::from_millis(ms);
            let start = pending.result_at.checked_sub(span.decimal())?;
            Some((Interval::new(start, pending.result_at).ok()?, span))
        });
        match hooked {
            Some((wall, busy)) => {
                matched += 1;
                set.insert(Execution {
                    id,
                    wall,
                    wall_proof: Proof::Stamps,
                    busy,
                    busy_proof: Proof::Native,
                });
            }
            None => set.insert(Execution {
                id,
                wall: pending.stamps,
                wall_proof: Proof::Stamps,
                busy: pending.stamps.length(),
                busy_proof: Proof::Stamps,
            }),
        }
    }
    // The wall is placed by stamps even where a hook gave the length; the busy is the hooks'
    // alone only when every counted execution was hook-matched.
    let (wall, busy) = if matched == 0 {
        (evidence.sources.tool, evidence.sources.tool)
    } else if matched == evidence.pending_tools.len() && evidence.tool.entries.is_empty() {
        (FactSource::ToolStampsAndHooks, FactSource::HookDurations)
    } else {
        (
            FactSource::ToolStampsAndHooks,
            FactSource::ToolStampsAndHooks,
        )
    };
    (set, wall, busy)
}

/// Rule Ow's ask edges and coverage over a copy of the waiting set (opencode).
fn edge_waiting(evidence: &TimingEvidence, history: &TimingHistory<'_>) -> ExecutionSet {
    let mut set = evidence.waiting.clone();
    if set.standing != Standing::Observed {
        return set;
    }
    let mut open: Option<(DeliveryKey, Decimal)> = None;
    let close_edge = |set: &mut ExecutionSet, key: DeliveryKey, from: Decimal, to: Decimal| {
        let Some(turn) = evidence
            .turns_for_clipping
            .iter()
            .find(|turn| turn.start() <= from && from <= turn.end())
        else {
            return;
        };
        let end = if to < turn.end() { to } else { turn.end() };
        match Interval::new(from, end) {
            Ok(wall) => set.insert(Execution {
                id: ExecutionId::new(format!(
                    "edge#{}.{}.{}.{}",
                    key.generation, key.run_head, key.pid_offset, key.line
                )),
                wall,
                wall_proof: Proof::Stamps,
                busy: wall.length(),
                busy_proof: Proof::Stamps,
            }),
            Err(_) => set.malformed(),
        }
    };
    for event in history.events {
        let Some(at) = millis(event.at) else {
            set.malformed();
            continue;
        };
        match (&event.kind, open) {
            (TimingEventKind::WaitOpened, None) => open = Some((event.key, at)),
            (TimingEventKind::WaitOpened, Some(_)) | (_, None) => {}
            (_, Some((key, from))) => {
                close_edge(&mut set, key, from, at);
                open = None;
            }
        }
    }
    if open.is_some() {
        // An ask no later line answered: the interval is not known to have ended.
        set.lose(TimingReason::NativeIntervalIncomplete);
    }
    let first = history.events.first().and_then(|e| millis(e.at));
    let late = match (first, evidence.history_from) {
        (Some(first), Some(from)) => from < first,
        _ => false,
    };
    if history.events.is_empty() || !history.gaps.is_clean() || late {
        set.bound(TimingReason::MissingHookHistory);
    }
    set
}

/// The four stats from native evidence and the Session's event history, in delivery order.
///
/// A set's standing is decided first: an `Unowned` or `Unobserved` stat is emitted as the set's
/// own `Unknown` and nothing below touches it — no hook refinement, no clipping, no coverage
/// bound. Pure, deterministic and independent of call boundaries.
#[must_use]
pub fn compose(
    evidence: &TimingEvidence,
    history: &TimingHistory<'_>,
    harness: HarnessKind,
) -> TimingFacts {
    debug_assert!(
        history.events.windows(2).all(|w| w[0].key < w[1].key),
        "the history is strictly ascending by key"
    );
    let sources = evidence.sources;
    let turn = WallTime {
        wall: evidence.turn.wall(sources.turn),
    };
    let model_wall = evidence.model_wall.wall(sources.model);
    let model_busy = match &evidence.model_busy {
        Some(busy) if evidence.model_wall.standing() == Standing::Observed => busy.clone(),
        _ => evidence.model_wall.busy(sources.model),
    };
    let tool = if evidence.tool.standing() == Standing::Observed {
        let (set, wall, busy) = refine_tools(evidence, history);
        BusyTime {
            wall: set.wall(wall),
            busy: set.busy(busy),
        }
    } else {
        BusyTime {
            wall: evidence.tool.wall(sources.tool),
            busy: evidence.tool.busy(sources.tool),
        }
    };
    let waiting = match harness {
        HarnessKind::Opencode => edge_waiting(evidence, history).wall(sources.waiting),
        HarnessKind::ClaudeCode | HarnessKind::Omp => evidence.waiting.wall(sources.waiting),
    };
    TimingFacts {
        turn,
        model: BusyTime {
            wall: model_wall,
            busy: model_busy,
        },
        tool,
        waiting: WallTime { wall: waiting },
    }
}

#[cfg(test)]
mod tests;
