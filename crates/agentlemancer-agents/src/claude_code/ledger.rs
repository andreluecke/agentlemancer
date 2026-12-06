//! The Claude Code ledger reader (ADR-0049): a [`LedgerReader`] over a Session's
//! main transcript and its subagents' transcripts, folding turns, tool calls, usage deduplicated
//! per message, the `cost-state` checkpoint with an estimated tail, the latest request's model and
//! context, and the harness's own timing records.
//!
//! **Rule Fk — a fork never adds its ancestor's work.** The Sessions the main transcript names in its
//! first records (`session_id`, the Catalog's own Lineage candidate generator) are read for their record
//! uuids; the one that holds this Session's first record is its ancestor, and a record whose uuid it
//! holds is the ancestor's, never this Session's own. Every `cost-state` of such a Session is an
//! *inherited* checkpoint (the ancestor's total plus its own), and a named Session that is gone,
//! unreadable or ambiguous leaves every own-scope fact `unknown`.
//!
//! The fold keeps aggregates, id sets, the per-id usage map and per-message fragment stamps —
//! never record text. Claude's context window is **assumed** 1,000,000 tokens for every model
//! ([`CLAUDE_ASSUMED_WINDOW`]); Claude Code is the ground truth.
//!
//! **Rule Op (operands).** Every counted number and identity a fact is built from: absent or `null`
//! → *absent* (the fact reads `not recorded`); of the wrong JSON type → the whole reading is
//! `Malformed { line }`; a number that is not an unsigned 64-bit integer → *refused* (the fact
//! reads `malformed record`); otherwise the value, every sum checked. **Rule St** reads the
//! containers by the same three outcomes. **Rule Mk** reads the marker set (`isSidechain`,
//! `isMeta`, `isCompactSummary`, `isApiErrorMessage`), `type` and `sessionId` of *every* record
//! before any ownership or classification shortcut.

#![expect(
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    reason = "The fold's flags are independent facts, each feeding a different fact; the two folds and the reading are each one pass over the records, in the order the design states them."
)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use agentlemancer_core::calendar::days_from_civil;
use agentlemancer_core::domain::{HarnessKind, SessionId};
use agentlemancer_core::ledger::timing::{EvidenceSources, ExecutionSet, TimingEvidence};
use agentlemancer_core::ledger::{
    AncestorMiss, BusyTime, CLAUDE_ASSUMED_WINDOW, Checkpoint, CheckpointScope, Coverage, Fact,
    FactError, FactSource, LedgerFacts, LedgerReading, ModelName, OwnershipMiss, Reason,
    SourceGeneration, Sourced, Span, TimeComponent, Tokens, Usd, WallTime,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use serde_json::Value;

use super::{LINEAGE_CANDIDATE_RECORDS, TRANSCRIPTS_DIR_NAME, named_predecessor};

mod timing;
use crate::ledger_jsonl::{
    Continuity, ContinuityProof, JsonlCursor, LineEvent, RealFs, SourceError, SourceFs, SourceMeta,
};
use crate::prices::{PRICE_TABLE_VERSION, PriceError, claude_message_price};
use timing::{FileTiming, MainTiming};

/// How every Claude Code transcript's continuity is proved: P2 (append-only) is proved natively on
/// 2.1.303 and 2.1.312, so Rule Jb's bounded check applies (ADR-0050, 2026-10-29).
const CLAUDE_CONTINUITY: ContinuityProof = ContinuityProof::BoundedTail;

// ---- Rule Op and Rule St ---------------------------------------------------------------------

/// A wrong JSON type: the field that had it.
type Check<T> = Result<T, &'static str>;

/// One counted operand under Rule Op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    Value(u64),
    Absent,
    Refused,
}

fn operand(object: &Value, key: &'static str) -> Check<Operand> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(Operand::Absent),
        Some(Value::Number(n)) => Ok(n.as_u64().map_or(Operand::Refused, Operand::Value)),
        Some(_) => Err(key),
    }
}

/// A checkpoint's own counters are read leniently: a wrong type there is a refused number.
fn lenient(object: &Value, key: &'static str) -> Operand {
    operand(object, key).unwrap_or(Operand::Refused)
}

fn identity(object: &Value, key: &'static str) -> Check<Option<String>> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(key),
    }
}

fn flag(object: &Value, key: &'static str) -> Check<bool> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(key),
    }
}

/// A container that must be an object when present: `Ok(None)` absent or null.
fn object_of<'a>(parent: &'a Value, key: &'static str) -> Check<Option<&'a Value>> {
    match parent.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(object @ Value::Object(_)) => Ok(Some(object)),
        Some(_) => Err(key),
    }
}

/// A checked running total with the reasons it may be unknown. `malformed record` outranks
/// `not recorded`.
#[derive(Debug, Clone, Copy, Default)]
struct Sum {
    total: u64,
    absent: bool,
    refused: bool,
}

impl Sum {
    fn add(&mut self, operand: Operand) {
        match operand {
            Operand::Value(v) => match self.total.checked_add(v) {
                Some(total) => self.total = total,
                None => self.refused = true,
            },
            Operand::Absent => self.absent = true,
            Operand::Refused => self.refused = true,
        }
    }

    fn mark_absent(&mut self) {
        self.absent = true;
    }

    fn count(self) -> Result<u64, Reason> {
        if self.refused {
            Err(Reason::MalformedRecord)
        } else if self.absent {
            Err(Reason::NotRecorded)
        } else {
            Ok(self.total)
        }
    }
}

/// Rule Mk: the complete marker set of one record, validated whole.
#[derive(Debug, Clone, Copy)]
struct Markers {
    sidechain: bool,
    meta: bool,
    compact_summary: bool,
    api_error: bool,
}

/// Rule Mk. Reads the four booleans, `type` and `sessionId` with no short-circuit between them.
fn markers(record: &Value) -> Check<Markers> {
    let sidechain = flag(record, "isSidechain")?;
    let meta = flag(record, "isMeta")?;
    let compact_summary = flag(record, "isCompactSummary")?;
    let api_error = flag(record, "isApiErrorMessage")?;
    kind_of(record)?;
    identity(record, "sessionId")?;
    Ok(Markers {
        sidechain,
        meta,
        compact_summary,
        api_error,
    })
}

/// The record's `type`; `""` when absent (not a recognised record).
fn kind_of(record: &Value) -> Check<&str> {
    match record.get("type") {
        None | Some(Value::Null) => Ok(""),
        Some(Value::String(kind)) => Ok(kind.as_str()),
        Some(_) => Err("type"),
    }
}

/// The parsing boundary's error (private): mapped to `Malformed { line }` by variant.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum ClaudeRecordError {
    #[error("line {line} is not a JSON object")]
    NotJson { line: u64 },
    #[error("line {line} is longer than the reader's bound")]
    Overlong { line: u64 },
    #[error("line {line}: {field} has the wrong type")]
    WrongType { line: u64, field: &'static str },
}

impl ClaudeRecordError {
    /// The reader boundary's error: a main transcript's own line, or `0` for a subagent's.
    const fn at(&self, main: bool) -> LedgerReadError {
        let line = match self {
            Self::NotJson { line } | Self::Overlong { line } | Self::WrongType { line, .. } => {
                *line
            }
        };
        LedgerReadError::Malformed {
            line: if main { line } else { 0 },
        }
    }
}

fn wrong(line: u64) -> impl Fn(&'static str) -> ClaudeRecordError {
    move |field| ClaudeRecordError::WrongType { line, field }
}

// ---- usage and price -------------------------------------------------------------------------

fn usage_operands(usage: &Value) -> Check<[Operand; 4]> {
    Ok([
        operand(usage, "input_tokens")?,
        operand(usage, "output_tokens")?,
        operand(usage, "cache_read_input_tokens")?,
        operand(usage, "cache_creation_input_tokens")?,
    ])
}

fn thinking_operand(usage: &Value) -> Check<Operand> {
    match object_of(usage, "output_tokens_details")? {
        None => Ok(Operand::Absent),
        Some(details) => operand(details, "thinking_tokens"),
    }
}

/// One message fragment's usage, with its price decided once: the operands' own reasons first
/// (`malformed record` before `not recorded`), then `price unavailable`.
#[derive(Debug, Clone)]
struct Usage {
    ops: [Operand; 4],
    thinking: Operand,
    price: Result<u64, Reason>,
}

impl Usage {
    fn read(model: Option<&str>, usage: &Value) -> Check<Self> {
        let ops = usage_operands(usage)?;
        let thinking = thinking_operand(usage)?;
        let price = if ops.contains(&Operand::Refused) {
            Err(Reason::MalformedRecord)
        } else if ops.contains(&Operand::Absent) {
            Err(Reason::NotRecorded)
        } else {
            match model {
                None => Err(Reason::NotRecorded),
                Some(model) => claude_message_price(model, usage).map_err(|e| match e {
                    PriceError::Unavailable => Reason::PriceUnavailable,
                    PriceError::Overflow => Reason::MalformedRecord,
                }),
            }
        };
        Ok(Self {
            ops,
            thinking,
            price,
        })
    }
}

/// What one assistant record says about usage under Rule Op and Rule St.
enum Request {
    /// An API error or `<synthetic>`: not a request record.
    Ignored,
    /// No `message` at all: whether it was a request is not recorded.
    Missing,
    Found(Candidate),
}

struct Candidate {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
    sidechain: bool,
}

fn candidate(record: &Value, mk: Markers) -> Check<Request> {
    if mk.api_error {
        return Ok(Request::Ignored);
    }
    let Some(message) = object_of(record, "message")? else {
        return Ok(Request::Missing);
    };
    let model = match message.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(model)) if model == "<synthetic>" => return Ok(Request::Ignored),
        Some(Value::String(model)) => Some(model.clone()),
        Some(_) => return Err("model"),
    };
    let usage = match object_of(message, "usage")? {
        None => None,
        Some(usage) => Some(Usage::read(model.as_deref(), usage)?),
    };
    Ok(Request::Found(Candidate {
        id: identity(message, "id")?,
        model,
        usage,
        sidechain: mk.sidechain,
    }))
}

/// The `tool_use` ids of one record.
enum Tools {
    /// `None` entries are blocks that name no id.
    Ids(Vec<Option<String>>),
    /// The structure that holds them is not recorded.
    Missing,
}

fn tool_uses(record: &Value) -> Check<Tools> {
    let Some(message) = object_of(record, "message")? else {
        return Ok(Tools::Missing);
    };
    match message.get("content") {
        None | Some(Value::Null) => Ok(Tools::Missing),
        Some(Value::String(_)) => Ok(Tools::Ids(Vec::new())),
        Some(Value::Array(blocks)) => {
            let (mut ids, mut gap) = (Vec::new(), false);
            for block in blocks {
                if !block.is_object() {
                    return Err("content");
                }
                match block.get("type") {
                    None | Some(Value::Null) => gap = true,
                    Some(Value::String(kind)) if kind == "tool_use" => {
                        ids.push(identity(block, "id")?);
                    }
                    Some(Value::String(_)) => {}
                    Some(_) => return Err("type"),
                }
            }
            Ok(if gap { Tools::Missing } else { Tools::Ids(ids) })
        }
        Some(_) => Err("content"),
    }
}

// ---- turns -----------------------------------------------------------------------------------

const NOT_TURNS: [&str; 10] = [
    "<command-name>",
    "<command-message>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "<task-notification>",
    "[Request interrupted by user",
];

enum TurnClass {
    Turn,
    NotATurn,
    Unmarked,
    /// A structure the classification needs is not recorded (Rule St).
    Missing,
}

/// Turns (ADR-0049) and Rule St.
fn classify(record: &Value, mk: Markers) -> Check<TurnClass> {
    if mk.sidechain || mk.meta || mk.compact_summary {
        return Ok(TurnClass::NotATurn);
    }
    if let Some(origin) = object_of(record, "origin")? {
        return match origin.get("kind") {
            Some(Value::String(kind)) => Ok(if kind == "human" {
                TurnClass::Turn
            } else {
                TurnClass::NotATurn
            }),
            None | Some(Value::Null) => Ok(TurnClass::Missing),
            Some(_) => Err("kind"),
        };
    }
    match record.get("promptSource") {
        None | Some(Value::Null) => {}
        Some(Value::String(source)) => {
            return Ok(if matches!(source.as_str(), "typed" | "sdk") {
                TurnClass::Turn
            } else {
                TurnClass::NotATurn
            });
        }
        Some(_) => return Err("promptSource"),
    }
    let Some(message) = object_of(record, "message")? else {
        return Ok(TurnClass::Missing);
    };
    let text = match message.get("content") {
        None | Some(Value::Null) => return Ok(TurnClass::Missing),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut kinds: Vec<Option<&str>> = Vec::new();
            let mut text = String::new();
            for block in blocks {
                if !block.is_object() {
                    return Err("content");
                }
                let kind = match block.get("type") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(kind)) => Some(kind.as_str()),
                    Some(_) => return Err("type"),
                };
                if kind == Some("text") {
                    match block.get("text") {
                        None | Some(Value::Null) => {}
                        Some(Value::String(piece)) => text.push_str(piece),
                        Some(_) => return Err("text"),
                    }
                }
                kinds.push(kind);
            }
            if kinds.iter().any(Option::is_none) {
                return Ok(TurnClass::Missing);
            }
            if kinds.iter().all(|kind| *kind == Some("tool_result")) {
                return Ok(TurnClass::NotATurn);
            }
            text
        }
        Some(_) => return Err("content"),
    };
    Ok(
        if text.starts_with('/') || NOT_TURNS.iter().any(|prefix| text.starts_with(prefix)) {
            TurnClass::NotATurn
        } else {
            TurnClass::Unmarked
        },
    )
}

// ---- timestamps ------------------------------------------------------------------------------

/// `YYYY-MM-DDTHH:MM:SS[.f{1,9}]Z` as nanoseconds since the epoch; anything else is `None`.
fn parse_stamp(text: &str) -> Option<i128> {
    let b = text.as_bytes();
    if b.len() < 20 || !text.ends_with('Z') || !text.is_ascii() {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        if part.bytes().all(|c| c.is_ascii_digit()) {
            part.parse().ok()
        } else {
            None
        }
    };
    if b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut nanos: i128 = 0;
    let fraction = &text[19..text.len() - 1];
    if !fraction.is_empty() {
        let digits = fraction.strip_prefix('.')?;
        if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let value: i128 = digits.parse().ok()?;
        nanos = value * 10_i128.pow(u32::try_from(9 - digits.len()).ok()?);
    }
    let days = i128::from(days_from_civil(year, month, day));
    Some(
        ((days * 86_400 + i128::from(hour * 3_600 + minute * 60 + second)) * 1_000_000_000) + nanos,
    )
}

fn stamp_of(record: &Value) -> Option<i128> {
    record
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_stamp)
}

// ---- the main transcript's fold --------------------------------------------------------------

/// One main-transcript message: its last fragment's model and usage, its first and last line.
struct Message {
    model: Option<String>,
    usage: Option<Usage>,
    first: u64,
    last: u64,
    /// The record uuid of each fragment (Rule Fk: whose side of a fork each is on).
    uuids: Vec<Option<String>>,
}

/// The last own `cost-state` record, reduced to what the facts need.
struct CheckpointRec {
    line: u64,
    start_is_number: bool,
    known_model_cost: bool,
    numbers_ok: bool,
    cost: Fact<Usd>,
    model_time: Fact<Span>,
    tool_time: Fact<Span>,
    /// `modelUsage` is an object whose every entry is an object.
    usage_ok: bool,
    /// Σ over `modelUsage` entries: input, output, cache read, cache write, thinking.
    sums: [Sum; 5],
}

impl CheckpointRec {
    fn read(line: u64, record: &Value) -> Self {
        let number = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0)
        };
        let amount = |key: &str| number(key).ok_or(FactError::NotFinite);
        let cost = Fact::exact_from(amount("totalCostUSD").and_then(Usd::from_native));
        let model_time = Fact::exact_from(amount("totalAPIDuration").and_then(Span::from_native));
        let tool_time = Fact::exact_from(amount("totalToolDuration").and_then(Span::from_native));
        let numbers_ok = ["totalCostUSD", "totalAPIDuration", "totalToolDuration"]
            .iter()
            .all(|key| number(key).is_some());
        let models = record.get("modelUsage").and_then(Value::as_object);
        let usage_ok = models.is_some_and(|usage| usage.values().all(Value::is_object));
        let mut sums = [Sum::default(); 5];
        if usage_ok && let Some(models) = models {
            for per_model in models.values() {
                for (sum, key) in sums.iter_mut().zip([
                    "inputTokens",
                    "outputTokens",
                    "cacheReadInputTokens",
                    "cacheCreationInputTokens",
                    "thinkingTokens",
                ]) {
                    sum.add(lenient(per_model, key));
                }
            }
        }
        Self {
            line,
            start_is_number: record.get("startTime").is_some_and(Value::is_number),
            known_model_cost: record
                .get("hasUnknownModelCost")
                .and_then(Value::as_bool)
                .is_some_and(|unknown| !unknown),
            numbers_ok,
            cost,
            model_time,
            tool_time,
            usage_ok,
            sums,
        }
    }
}

/// A checkpoint's recorded `startTime` (absent when the record has none): every own checkpoint
/// must carry the same one, the proof that they are cumulative.
#[derive(Debug, Clone, PartialEq)]
struct StartTime(Option<Value>);

/// The latest own, non-sidechain request record.
struct Latest {
    line: u64,
    model: Option<String>,
    usage: Option<Usage>,
}

struct MainFold {
    stem: String,
    error: Option<ClaudeRecordError>,
    turns: BTreeSet<String>,
    turn_uuid_missing: bool,
    turn_gap: bool,
    unmarked: bool,
    ownerless: bool,
    /// Every `tool_use` id and the record uuid of each record that carries it (Rule Fk).
    tools: BTreeMap<String, BTreeSet<Option<String>>>,
    tool_id_missing: bool,
    tools_gap: bool,
    usage_gap: bool,
    identityless_usage: bool,
    messages: BTreeMap<String, Message>,
    /// The uuid of the first record that has one (Lineage's first clause: the ancestor test).
    first_uuid: Option<String>,
    /// The Sessions the first `LINEAGE_CANDIDATE_RECORDS` records name (Rule Fk candidates).
    candidates: BTreeSet<String>,
    /// An own assistant record with no uuid (a counted record with no identity).
    assistant_without_uuid: bool,
    /// The turn events of the main transcript (Rules Cs and Ta decide at the fold's end).
    turn_events: MainTiming,
    /// Requests, tools, results and notifications of this file (Rules Cm and Cu).
    file: FileTiming,
    /// An own `turn_duration` record with no uuid (a counted record with no identity).
    turn_duration_without_uuid: bool,
    checkpoint: Option<CheckpointRec>,
    first_start: Option<StartTime>,
    start_times_equal: bool,
    /// The newest own record's stamp, and the stamps around the last checkpoint.
    last_stamp: Option<i128>,
    before_checkpoint: Option<i128>,
    after_checkpoint: Option<i128>,
    compact: Option<u64>,
    latest: Option<Latest>,
}

impl MainFold {
    fn new(stem: &str) -> Self {
        Self {
            stem: stem.to_owned(),
            error: None,
            turns: BTreeSet::new(),
            turn_uuid_missing: false,
            turn_gap: false,
            unmarked: false,
            ownerless: false,
            tools: BTreeMap::new(),
            tool_id_missing: false,
            tools_gap: false,
            usage_gap: false,
            identityless_usage: false,
            messages: BTreeMap::new(),
            first_uuid: None,
            candidates: BTreeSet::new(),
            assistant_without_uuid: false,
            turn_events: MainTiming::default(),
            file: FileTiming::default(),
            turn_duration_without_uuid: false,
            checkpoint: None,
            first_start: None,
            start_times_equal: true,
            last_stamp: None,
            before_checkpoint: None,
            after_checkpoint: None,
            compact: None,
            latest: None,
        }
    }

    fn event(&mut self, event: LineEvent<'_>) {
        match event {
            LineEvent::Reset => *self = Self::new(&self.stem.clone()),
            LineEvent::Overlong { number } => {
                self.error
                    .get_or_insert(ClaudeRecordError::Overlong { line: number });
            }
            LineEvent::Line { number, bytes } => {
                if self.error.is_some() {
                    return;
                }
                match serde_json::from_slice::<Value>(bytes) {
                    Ok(record) if record.is_object() => {
                        if let Err(error) = self.record(number, &record) {
                            self.error = Some(error);
                        }
                    }
                    _ => self.error = Some(ClaudeRecordError::NotJson { line: number }),
                }
            }
        }
    }

    fn record(&mut self, line: u64, record: &Value) -> Result<(), ClaudeRecordError> {
        let bad = wrong(line);
        let kind = kind_of(record).map_err(&bad)?;
        let mk = markers(record).map_err(&bad)?;
        let owned = identity(record, "sessionId")
            .map_err(&bad)?
            .map(|id| id == self.stem);
        let uuid = record.get("uuid").and_then(Value::as_str);
        if self.first_uuid.is_none()
            && let Some(uuid) = uuid
        {
            self.first_uuid = Some(uuid.to_owned());
        }
        if line <= LINEAGE_CANDIDATE_RECORDS as u64
            && let Some(named) = named_predecessor(record, &self.stem)
        {
            self.candidates.insert(named);
        }
        let stamp = if owned == Some(true) {
            stamp_of(record)
        } else {
            None
        };
        if owned == Some(true) && kind == "cost-state" {
            // The stamps around the checkpoint: the last own stamp before it, and (below) the
            // first one after it.
            self.before_checkpoint = self.last_stamp;
            self.after_checkpoint = None;
        } else if let Some(at) = stamp
            && self.checkpoint.is_some()
            && self.after_checkpoint.is_none()
        {
            self.after_checkpoint = Some(at);
        }
        if let Some(at) = stamp {
            self.last_stamp = Some(at);
        }
        let class = if kind == "user" && owned == Some(true) {
            Some(classify(record, mk).map_err(&bad)?)
        } else {
            None
        };
        if owned == Some(true) {
            self.file.record(kind, record, stamp);
            self.turn_events
                .record(kind, record, mk, class.as_ref(), stamp, uuid);
        }
        match kind {
            "user" | "assistant" if owned.is_none() => self.ownerless = true,
            "user" if owned == Some(true) => match class.as_ref().unwrap_or(&TurnClass::NotATurn) {
                TurnClass::Turn => match identity(record, "uuid").map_err(&bad)? {
                    Some(uuid) => {
                        self.turns.insert(uuid);
                    }
                    None => self.turn_uuid_missing = true,
                },
                TurnClass::NotATurn => {}
                TurnClass::Unmarked => self.unmarked = true,
                TurnClass::Missing => self.turn_gap = true,
            },
            "assistant" if owned == Some(true) => {
                self.assistant_without_uuid |= uuid.is_none();
                self.assistant(line, record, mk, uuid).map_err(&bad)?;
            }
            "cost-state" if owned == Some(true) => {
                let start = StartTime(record.get("startTime").cloned());
                match &self.first_start {
                    None => self.first_start = Some(start),
                    Some(first) if *first != start => self.start_times_equal = false,
                    Some(_) => {}
                }
                self.checkpoint = Some(CheckpointRec::read(line, record));
            }
            "system" if owned == Some(true) => {
                match record.get("subtype").and_then(Value::as_str) {
                    Some("compact_boundary") => self.compact = Some(line),
                    Some("turn_duration") => {
                        operand(record, "durationMs").map_err(&bad)?;
                        self.turn_duration_without_uuid |= uuid.is_none();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn assistant(
        &mut self,
        line: u64,
        record: &Value,
        mk: Markers,
        uuid: Option<&str>,
    ) -> Check<()> {
        let uuid = uuid.map(str::to_owned);
        match tool_uses(record)? {
            Tools::Ids(ids) => {
                for id in ids {
                    match id {
                        Some(id) => {
                            self.tools.entry(id).or_default().insert(uuid.clone());
                        }
                        None => self.tool_id_missing = true,
                    }
                }
            }
            Tools::Missing => self.tools_gap |= !mk.api_error,
        }
        let found = match candidate(record, mk)? {
            Request::Ignored => return Ok(()),
            Request::Missing => {
                self.usage_gap = true;
                return Ok(());
            }
            Request::Found(found) => found,
        };
        match found.id {
            None => self.identityless_usage = true,
            Some(id) => {
                let (model, usage) = (found.model.clone(), found.usage.clone());
                self.messages
                    .entry(id)
                    .and_modify(|entry| {
                        entry.model.clone_from(&model);
                        entry.usage.clone_from(&usage);
                        entry.last = line;
                        entry.uuids.push(uuid.clone());
                    })
                    .or_insert(Message {
                        model,
                        usage,
                        first: line,
                        last: line,
                        uuids: vec![uuid.clone()],
                    });
            }
        }
        if !found.sidechain {
            self.latest = Some(Latest {
                line,
                model: found.model,
                usage: found.usage,
            });
        }
        Ok(())
    }
}

// ---- a subagent transcript's fold ------------------------------------------------------------

/// One subagent message: the last fragment's parts and the extremes of every fragment's stamp.
struct SubMessage {
    model: Option<String>,
    usage: Option<Usage>,
    earliest: Option<i128>,
    latest: Option<i128>,
    unstamped: bool,
}

struct SubFold {
    stem: String,
    /// The path under `subagents/`, the file's identity in timing evidence.
    key: String,
    /// The agent id (`agent-<id>.jsonl`): what a hook's `agent_id` names.
    agent: String,
    /// Requests, tools, results and notifications of this file (Rules Cm and Cu).
    file: FileTiming,
    error: Option<ClaudeRecordError>,
    ownerless: bool,
    tools: BTreeSet<String>,
    tool_id_missing: bool,
    tools_gap: bool,
    usage_gap: bool,
    identityless_usage: bool,
    seen: BTreeMap<String, SubMessage>,
}

impl SubFold {
    fn new(stem: &str, key: &str) -> Self {
        let file_name = key.rsplit('/').next().unwrap_or(key);
        let agent = file_name
            .strip_suffix(".jsonl")
            .unwrap_or(file_name)
            .strip_prefix("agent-")
            .unwrap_or(file_name)
            .to_owned();
        Self {
            stem: stem.to_owned(),
            key: key.to_owned(),
            agent,
            file: FileTiming::default(),
            error: None,
            ownerless: false,
            tools: BTreeSet::new(),
            tool_id_missing: false,
            tools_gap: false,
            usage_gap: false,
            identityless_usage: false,
            seen: BTreeMap::new(),
        }
    }

    fn event(&mut self, event: LineEvent<'_>) {
        match event {
            LineEvent::Reset => *self = Self::new(&self.stem.clone(), &self.key.clone()),
            LineEvent::Overlong { number } => {
                self.error
                    .get_or_insert(ClaudeRecordError::Overlong { line: number });
            }
            LineEvent::Line { number, bytes } => {
                if self.error.is_some() {
                    return;
                }
                match serde_json::from_slice::<Value>(bytes) {
                    Ok(record) if record.is_object() => {
                        if let Err(error) = self.record(&record).map_err(wrong(number)) {
                            self.error = Some(error);
                        }
                    }
                    _ => self.error = Some(ClaudeRecordError::NotJson { line: number }),
                }
            }
        }
    }

    fn record(&mut self, record: &Value) -> Check<()> {
        let mk = markers(record)?;
        let owned = identity(record, "sessionId")?.map(|id| id == self.stem);
        let kind = kind_of(record)?;
        if owned == Some(true) {
            self.file.record(kind, record, stamp_of(record));
        }
        if kind != "assistant" {
            return Ok(());
        }
        match owned {
            None => {
                self.ownerless = true;
                return Ok(());
            }
            Some(false) => return Ok(()),
            Some(true) => {}
        }
        match tool_uses(record)? {
            Tools::Ids(ids) => {
                for id in ids {
                    match id {
                        Some(id) => {
                            self.tools.insert(id);
                        }
                        None => self.tool_id_missing = true,
                    }
                }
            }
            Tools::Missing => self.tools_gap |= !mk.api_error,
        }
        let found = match candidate(record, mk)? {
            Request::Ignored => return Ok(()),
            Request::Missing => {
                self.usage_gap = true;
                return Ok(());
            }
            Request::Found(found) => found,
        };
        match found.id {
            None => self.identityless_usage = true,
            Some(id) => {
                let entry = self.seen.entry(id).or_insert(SubMessage {
                    model: None,
                    usage: None,
                    earliest: None,
                    latest: None,
                    unstamped: false,
                });
                entry.model = found.model;
                entry.usage = found.usage;
                match stamp_of(record) {
                    Some(at) => {
                        entry.earliest = Some(entry.earliest.map_or(at, |e| e.min(at)));
                        entry.latest = Some(entry.latest.map_or(at, |l| l.max(at)));
                    }
                    None => entry.unstamped = true,
                }
            }
        }
        Ok(())
    }
}

// ---- an ancestor transcript's fold (Rule Fk) -------------------------------------------------

/// The record uuids of a candidate ancestor's transcript, and whether it could be read whole.
#[derive(Default)]
struct UuidFold {
    uuids: BTreeSet<String>,
    /// A line that is not a JSON object, an overlong line, or a `uuid` of another type than
    /// string, absent or null: the set cannot answer.
    unreadable: bool,
}

impl UuidFold {
    fn event(&mut self, event: LineEvent<'_>) {
        match event {
            LineEvent::Reset => *self = Self::default(),
            LineEvent::Overlong { .. } => self.unreadable = true,
            LineEvent::Line { bytes, .. } => {
                if self.unreadable {
                    return;
                }
                match serde_json::from_slice::<Value>(bytes) {
                    Ok(record) if record.is_object() => match record.get("uuid") {
                        None | Some(Value::Null) => {}
                        Some(Value::String(uuid)) => {
                            self.uuids.insert(uuid.clone());
                        }
                        Some(_) => self.unreadable = true,
                    },
                    _ => self.unreadable = true,
                }
            }
        }
    }
}

/// Whose records are the Session's own (Rule Fk).
enum Ancestry<'a> {
    /// No ancestor: every record of the Session's `sessionId` is its own (the ordinary case).
    Alone,
    /// A proved ancestor: a record whose uuid is in this set is the ancestor's.
    Shared(&'a BTreeSet<String>),
    /// Undecidable: every own-scope fact is unknown.
    Miss(AncestorMiss),
}

// ---- the facts -------------------------------------------------------------------------------

/// Whose spend a subagent message is, relative to the last checkpoint.
enum Attribution {
    Covered,
    Tail,
    Unattributed,
}

fn count_fact(count: Result<u64, Reason>, estimated: bool, source: FactSource) -> Sourced<Tokens> {
    let fact = match count {
        Ok(n) if estimated => Fact::Estimated(Tokens::new(n)),
        Ok(n) => Fact::Exact(Tokens::new(n)),
        Err(reason) => Fact::Unknown(reason),
    };
    Sourced::new(fact, source)
}

/// The worse of two cost reasons: `malformed record`, then `not recorded`, then the rest; the
/// first of equal rank is kept.
fn worse(held: Reason, other: Reason) -> Reason {
    let rank = |r: Reason| match r {
        Reason::MalformedRecord => 3,
        Reason::NotRecorded => 2,
        _ => 1,
    };
    if rank(held) >= rank(other) {
        held
    } else {
        other
    }
}

/// Whose spend a subagent message is, relative to the checkpoint at line `k` (ADR-0049): covered
/// when its latest stamp precedes the main file's last timestamped record before the checkpoint,
/// tail when its earliest follows the first one after it, unattributed otherwise.
fn sub_attribution(k: Option<u64>, main: &MainFold, message: &SubMessage) -> Attribution {
    match k {
        None => Attribution::Tail,
        Some(_) => match (
            message.unstamped,
            message.earliest,
            message.latest,
            main.before_checkpoint,
            main.after_checkpoint,
        ) {
            (false, _, Some(latest), Some(before), _) if latest < before => Attribution::Covered,
            (false, Some(earliest), _, _, Some(after)) if earliest > after => Attribution::Tail,
            _ => Attribution::Unattributed,
        },
    }
}

/// Folds the retained state of a Session's sources into one reading's facts (ADR-0049).
fn facts_of(
    main: &MainFold,
    subs: &[&SubFold],
    ancestry: &Ancestry<'_>,
) -> (LedgerFacts, Option<String>, TimingEvidence) {
    // Rule Fk: a fork's `cost-state` is the ancestor's total plus its own, so no checkpoint is the
    // Session's own spend and spend is computed from its own records alone.
    let inherited = !matches!(ancestry, Ancestry::Alone);
    let shared = match ancestry {
        Ancestry::Shared(set) => Some(*set),
        Ancestry::Alone | Ancestry::Miss(_) => None,
    };
    let copied =
        |uuid: Option<&str>| shared.is_some_and(|set| uuid.is_some_and(|u| set.contains(u)));
    let own_message =
        |m: &Message| !(shared.is_some() && m.uuids.iter().all(|u| copied(u.as_deref())));
    let ambiguous = shared.is_some()
        && main.messages.values().any(|m| {
            m.uuids.iter().any(|u| copied(u.as_deref()))
                && m.uuids.iter().any(|u| !copied(u.as_deref()))
        });
    let no_identity = shared.is_some()
        && (main.turn_uuid_missing
            || main.assistant_without_uuid
            || main.turn_duration_without_uuid);
    let miss = match ancestry {
        Ancestry::Miss(miss) => Some(*miss),
        Ancestry::Shared(_) if ambiguous => Some(AncestorMiss::Ambiguous),
        Ancestry::Shared(_) if no_identity => Some(AncestorMiss::NoIdentity),
        Ancestry::Alone | Ancestry::Shared(_) => None,
    };
    let k = if inherited {
        None
    } else {
        main.checkpoint.as_ref().map(|c| c.line)
    };
    let main_ids: BTreeSet<&String> = main
        .messages
        .iter()
        .filter(|(_, m)| own_message(m))
        .map(|(id, _)| id)
        .collect();
    let flag_any = |pick: fn(&SubFold) -> bool, own: bool| own || subs.iter().any(|s| pick(s));
    let ownerless = flag_any(|s| s.ownerless, main.ownerless);
    let identityless_usage = flag_any(|s| s.identityless_usage, main.identityless_usage);
    let usage_gap = flag_any(|s| s.usage_gap, main.usage_gap);
    let tools_gap = flag_any(|s| s.tools_gap, main.tools_gap);
    let tool_id_missing = flag_any(|s| s.tool_id_missing, main.tool_id_missing);
    let mut tools: BTreeSet<&String> = main
        .tools
        .iter()
        .filter(|(_, uuids)| uuids.iter().any(|u| !copied(u.as_deref())))
        .map(|(id, _)| id)
        .collect();
    for sub in subs {
        tools.extend(sub.tools.iter());
    }

    // The tail: main messages first seen after the checkpoint (all, with none), then the
    // subagent messages attributed to it.
    let mut tail: Vec<Option<&Usage>> = main
        .messages
        .values()
        .filter(|m| own_message(m))
        .filter(|m| k.is_none_or(|k| m.first > k))
        .map(|m| m.usage.as_ref())
        .collect();
    let (mut from_subagents, mut unattributed) = (false, false);
    let mut counted: BTreeSet<&String> = BTreeSet::new();
    for sub in subs {
        for (id, message) in &sub.seen {
            if main_ids.contains(id) || !counted.insert(id) {
                continue;
            }
            let attribution = sub_attribution(k, main, message);
            match attribution {
                Attribution::Covered => {}
                Attribution::Tail => {
                    from_subagents = true;
                    tail.push(message.usage.as_ref());
                }
                Attribution::Unattributed => unattributed = true,
            }
        }
    }

    let proved = main.checkpoint.as_ref().filter(|_| !inherited).map(|c| {
        let straddles = main
            .messages
            .values()
            .any(|m| m.first < c.line && m.last > c.line);
        c.start_is_number
            && main.start_times_equal
            && c.known_model_cost
            && !straddles
            && c.numbers_ok
            && c.usage_ok
    });
    // The time busy needs less than the cost does: the checkpoint is cumulative (own, numeric
    // equal start times, numbers present) and no message straddles it; whether the model had a
    // price is the cost's business, not the clock's (D1's LOCAL model has none).
    let time_proved = main
        .checkpoint
        .as_ref()
        .filter(|_| !inherited)
        .is_some_and(|c| {
            c.start_is_number
                && main.start_times_equal
                && c.numbers_ok
                && !main
                    .messages
                    .values()
                    .any(|m| m.first < c.line && m.last > c.line)
        });
    let unrecorded = ownerless || identityless_usage || usage_gap;
    let has_subagents = !subs.is_empty();
    let source = if has_subagents {
        FactSource::TranscriptAndSubagents
    } else {
        FactSource::Transcript
    };
    let token_source = match proved {
        Some(true) if tail.is_empty() => FactSource::Checkpoint,
        Some(true) => FactSource::CheckpointAndTail,
        _ => source,
    };

    let all_unknown = proved == Some(false) || (proved == Some(true) && unattributed) || unrecorded;
    let (input, output, cache_read, cache_write, reasoning, cost, prices): (
        _,
        _,
        _,
        _,
        _,
        _,
        Option<String>,
    );
    if all_unknown {
        let unknown = Err(Reason::NotRecorded);
        input = count_fact(unknown, false, token_source);
        output = count_fact(unknown, false, token_source);
        cache_read = count_fact(unknown, false, token_source);
        cache_write = count_fact(unknown, false, token_source);
        reasoning = count_fact(unknown, false, token_source);
        cost = Sourced::new(Fact::Unknown(Reason::NotRecorded), FactSource::PriceTable);
        prices = None;
    } else {
        let mut totals = [Sum::default(); 4];
        let mut thinking = Sum::default();
        if proved == Some(true)
            && let Some(c) = &main.checkpoint
        {
            for (sum, held) in totals.iter_mut().zip(&c.sums) {
                *sum = *held;
            }
            thinking = c.sums[4];
        }
        for usage in &tail {
            match usage {
                None => {
                    for sum in &mut totals {
                        sum.mark_absent();
                    }
                    thinking.mark_absent();
                }
                Some(usage) => {
                    for (sum, op) in totals.iter_mut().zip(usage.ops) {
                        sum.add(op);
                    }
                    thinking.add(usage.thinking);
                }
            }
        }
        input = count_fact(totals[0].count(), from_subagents, token_source);
        output = count_fact(totals[1].count(), from_subagents, token_source);
        cache_read = count_fact(totals[2].count(), from_subagents, token_source);
        cache_write = count_fact(totals[3].count(), from_subagents, token_source);
        reasoning = count_fact(thinking.count(), from_subagents, token_source);

        let mut price_state: Result<(), Reason> = Ok(());
        let mut total = Some(Usd::ZERO);
        for usage in &tail {
            match usage.map_or(Err(Reason::NotRecorded), |u| u.price) {
                Ok(nanos) => total = total.and_then(|t| t.checked_add(Usd::from_nanos(nanos))),
                Err(reason) => {
                    price_state = Err(match price_state {
                        Err(held) => worse(held, reason),
                        Ok(()) => reason,
                    });
                }
            }
        }
        let checkpoint = main.checkpoint.as_ref().filter(|_| !inherited);
        let (fact, fact_source) = match (price_state, total, checkpoint) {
            (Err(reason), _, _) => (Fact::Unknown(reason), FactSource::PriceTable),
            (Ok(()), None, _) => (
                Fact::Unknown(Reason::MalformedRecord),
                FactSource::PriceTable,
            ),
            (Ok(()), Some(_), Some(c)) if tail.is_empty() => {
                (c.cost.clone(), FactSource::Checkpoint)
            }
            (Ok(()), Some(tail_total), Some(c)) => (
                match c.cost.value().and_then(|held| held.checked_add(tail_total)) {
                    Some(sum) => Fact::Estimated(sum),
                    None => Fact::Unknown(Reason::MalformedRecord),
                },
                FactSource::CheckpointAndPriceTable,
            ),
            (Ok(()), Some(tail_total), None) => {
                (Fact::Estimated(tail_total), FactSource::PriceTable)
            }
        };
        cost = Sourced::new(fact, fact_source);
        prices = (!tail.is_empty()).then(|| PRICE_TABLE_VERSION.to_owned());
    }

    // Context and model: the latest request, unless a compaction came after it.
    let latest = main
        .latest
        .as_ref()
        .filter(|l| main.compact.is_none_or(|c| l.line > c));
    let context_used = match latest {
        None => Err(Reason::NotRecorded),
        Some(latest) => match &latest.usage {
            None => Err(Reason::NotRecorded),
            Some(usage) => {
                let mut sum = Sum::default();
                sum.add(usage.ops[0]);
                sum.add(usage.ops[2]);
                sum.add(usage.ops[3]);
                sum.count()
            }
        },
    };
    let context_used = Sourced::new(
        match context_used {
            Ok(n) => Fact::Exact(Tokens::new(n)),
            Err(reason) => Fact::Unknown(reason),
        },
        FactSource::LatestRequest,
    );
    let model = Sourced::new(
        latest
            .and_then(|l| l.model.clone())
            .map_or(Fact::Unknown(Reason::NotRecorded), |model| {
                Fact::Exact(ModelName {
                    provider: None,
                    model,
                })
            }),
        FactSource::LatestRequest,
    );

    // Timing (ADR-0049's Arc 21 slice-2 addendum): the evidence the composition turns into the
    // four stats.
    let timing = timing_evidence(
        main,
        subs,
        &TimingBasis {
            miss: miss.is_some(),
            ownerless,
            copied: &copied,
            own_message: &own_message,
            k,
            proved: time_proved,
            clean: tail_is_empty_of_unattributed(unattributed, unrecorded),
            checkpoint: main.checkpoint.as_ref().filter(|_| !inherited),
        },
    );
    let turns = if main.unmarked {
        Fact::Unknown(Reason::UnsupportedFormat)
    } else if main.turn_uuid_missing || main.turn_gap || ownerless {
        Fact::Unknown(Reason::NotRecorded)
    } else {
        Fact::Exact(
            main.turns
                .iter()
                .filter(|uuid| !copied(Some(uuid.as_str())))
                .count() as u64,
        )
    };
    let tool_calls = if tool_id_missing || tools_gap || ownerless {
        Fact::Unknown(Reason::NotRecorded)
    } else {
        Fact::Exact(tools.len() as u64)
    };

    let mut facts = LedgerFacts {
        turns: Sourced::new(turns, FactSource::Transcript),
        tool_calls: Sourced::new(tool_calls, source),
        input,
        output,
        cache_read,
        cache_write,
        reasoning,
        context_used,
        window: Sourced::new(
            Fact::Assumed(CLAUDE_ASSUMED_WINDOW),
            FactSource::AssumedWindow,
        ),
        cost,
        checkpoint: main.checkpoint.as_ref().map(|c| Checkpoint {
            line: c.line,
            cost: c.cost.clone(),
            model_time: c.model_time.clone(),
            tool_time: c.tool_time.clone(),
            scope: if inherited {
                CheckpointScope::Inherited
            } else {
                CheckpointScope::Own
            },
        }),
        model,
        model_time: BusyTime::pending(),
        tool_time: BusyTime::pending(),
        turn_time: WallTime::pending(),
        waiting_time: WallTime::pending(),
        window_miss: None,
        window_note: None,
        ownership_miss: None,
    };
    let Some(miss) = miss else {
        return (facts, prices, timing);
    };
    // Undecidable (Rule Fk item 7): every own-scope fact unknown, the conversation still read.
    let reason = if miss == AncestorMiss::Unreadable {
        Reason::UnreadableSource
    } else {
        Reason::NotRecorded
    };
    let tokens = |sourced: &mut Sourced<Tokens>| sourced.fact = Fact::Unknown(reason);
    facts.turns.fact = Fact::Unknown(reason);
    facts.tool_calls.fact = Fact::Unknown(reason);
    for each in [
        &mut facts.input,
        &mut facts.output,
        &mut facts.cache_read,
        &mut facts.cache_write,
        &mut facts.reasoning,
    ] {
        tokens(each);
    }
    facts.cost.fact = Fact::Unknown(reason);
    facts.cost.source = FactSource::PriceTable;
    facts.ownership_miss = Some(OwnershipMiss::Ancestor(miss));
    (facts, None, timing)
}

/// `true` when nothing is unattributed or unrecorded (a name for the checkpoint gate's clause).
const fn tail_is_empty_of_unattributed(unattributed: bool, unrecorded: bool) -> bool {
    !unattributed && !unrecorded
}

/// What `facts_of` knows that the timing evidence needs.
struct TimingBasis<'a> {
    /// Rule Fk's undecidable ancestry: every stat is unowned.
    miss: bool,
    /// A `user`/`assistant` record whose ownership cannot be decided: every stat is unowned.
    ownerless: bool,
    copied: &'a dyn Fn(Option<&str>) -> bool,
    own_message: &'a dyn Fn(&Message) -> bool,
    /// The own checkpoint's line, when there is one.
    k: Option<u64>,
    /// The checkpoint is proved (own, numeric equal start times, a known model cost, no straddling
    /// message, numbers and usage ok).
    proved: bool,
    /// Nothing is unattributed and nothing is unrecorded.
    clean: bool,
    /// The own checkpoint.
    checkpoint: Option<&'a CheckpointRec>,
}

/// The four sets (Rules Ta, Cw, Cm, Cu) and, when the whole tree is covered, the checkpoint as the
/// model's busy (Rule Cm).
fn timing_evidence(main: &MainFold, subs: &[&SubFold], basis: &TimingBasis<'_>) -> TimingEvidence {
    let mut evidence = TimingEvidence {
        sources: EvidenceSources {
            turn: FactSource::TurnRecords,
            model: FactSource::RequestStamps,
            tool: FactSource::ToolStamps,
            waiting: FactSource::TurnRecords,
        },
        ..TimingEvidence::default()
    };
    if basis.miss || basis.ownerless {
        evidence.turn = ExecutionSet::unowned(Reason::NotRecorded);
        evidence.model_wall = ExecutionSet::unowned(Reason::NotRecorded);
        evidence.tool = ExecutionSet::unowned(Reason::NotRecorded);
        evidence.waiting = ExecutionSet::unowned(Reason::NotRecorded);
        return evidence;
    }
    timing::turns(
        &main.turn_events,
        basis.copied,
        &mut evidence.turn,
        &mut evidence.waiting,
    );
    // Rule Cu: the main file's, then every subagent file's.
    main.file.tools(
        "main",
        None,
        basis.copied,
        &mut evidence.tool,
        &mut evidence.pending_tools,
    );
    for sub in subs {
        sub.file.tools(
            &sub.key,
            Some(&sub.agent),
            &|_| false,
            &mut evidence.tool,
            &mut evidence.pending_tools,
        );
    }
    // Rule Cm: requests of every file (a request id written in two files is one identity).
    let message_copied = |id: &str| {
        main.messages
            .get(id)
            .is_some_and(|message| !(basis.own_message)(message))
    };
    let main_requests = main.file.models(
        "main",
        &|block| !block.messages.is_empty() && block.messages.iter().all(|id| message_copied(id)),
        &message_copied,
        &mut evidence.model_wall,
    );
    let mut requests = main_requests;
    for sub in subs {
        requests.extend(sub.file.models(
            &sub.key,
            &|_| false,
            &|_| false,
            &mut evidence.model_wall,
        ));
    }
    evidence.model_busy = checkpoint_busy(main, subs, basis, &requests);
    evidence
}

/// Rule Cm's busy from the checkpoint: `totalAPIDuration` when it covers the whole tree and
/// nothing follows it (exact), plus the tail requests' intervals when something does (estimated);
/// `None` — the sum of the requests — in every other case (the checkpoint stays an inspectable
/// fact).
fn checkpoint_busy(
    main: &MainFold,
    subs: &[&SubFold],
    basis: &TimingBasis<'_>,
    requests: &[timing::RequestEntry],
) -> Option<TimeComponent> {
    let checkpoint = basis.checkpoint.filter(|_| basis.proved && basis.clean)?;
    let total = *checkpoint.model_time.value()?;
    if requests.is_empty()
        || requests
            .iter()
            .any(|(_, messages, run)| messages.is_none() || run.is_none())
    {
        return None;
    }
    let mut tail_sum = Some(Span::ZERO);
    let mut tail = false;
    for (_, messages, run) in requests {
        let (Some(messages), Some(run)) = (messages, run) else {
            return None;
        };
        let mut worst = Attribution::Covered;
        for id in messages {
            let found = if let Some(message) = main.messages.get(id) {
                Some(if basis.k.is_some_and(|k| message.first > k) {
                    Attribution::Tail
                } else {
                    Attribution::Covered
                })
            } else {
                subs.iter()
                    .find_map(|sub| sub.seen.get(id))
                    .map(|message| sub_attribution(basis.k, main, message))
            };
            match found {
                Some(Attribution::Covered) => {}
                Some(Attribution::Tail) => {
                    if !matches!(worst, Attribution::Unattributed) {
                        worst = Attribution::Tail;
                    }
                }
                Some(Attribution::Unattributed) | None => worst = Attribution::Unattributed,
            }
        }
        match worst {
            Attribution::Covered => {}
            Attribution::Unattributed => return None,
            Attribution::Tail => {
                tail = true;
                tail_sum = tail_sum.and_then(|sum| sum.checked_add(run.busy));
            }
        }
    }
    if !tail {
        return Some(TimeComponent::new(
            Fact::Exact(total),
            FactSource::Checkpoint,
        ));
    }
    let sum = total.checked_add(tail_sum?)?;
    Some(TimeComponent::new(
        Fact::Estimated(sum),
        FactSource::CheckpointAndTail,
    ))
}

// ---- the reader ------------------------------------------------------------------------------

/// One file's cursor and the fold over what it has handed.
struct Source<F> {
    path: PathBuf,
    cursor: JsonlCursor,
    fold: F,
    /// This source reached the end it was asked to in the pass under way.
    settled: bool,
}

/// One ancestor transcript's uuid set and the cursor that keeps it, **shared by every Session the
/// reader serves** (Rule Fp): a fork's ancestor is proved once per reader, then by a bounded check
/// per read — never read whole again for each fork read, a second fork, or a renewed demand.
struct Proof {
    path: PathBuf,
    cursor: JsonlCursor,
    fold: UuidFold,
    /// Which build of the uuid set this is: a reader-wide number, new whenever the cursor starts
    /// (`Fresh`) or restarts (`Rebuild`) the build — a change to what the set excludes that a
    /// Session which folded an earlier one must hear as a new generation.
    epoch: u64,
}

/// One candidate ancestor of one Session: where its transcript is and which build of its uuid set
/// the Session last folded.
struct AncestorSlot {
    /// The transcript the shared proof ([`ClaudeLedgerReader::proofs`]) is keyed by. `None`: no
    /// file anywhere (`Gone`), or the file could not be read (`failed`).
    path: Option<PathBuf>,
    /// The epoch of the proof this Session last folded; `None` before it folded any.
    epoch: Option<u64>,
    /// Opening or reading the file failed in the pass under way.
    failed: bool,
    /// This candidate was decided in the pass under way.
    settled: bool,
}

/// What the reader holds for one Session.
struct SessionSources {
    main: Option<Source<MainFold>>,
    /// The Sessions the main transcript names (Rule Fk candidates), each with what the last pass
    /// found of it.
    ancestors: BTreeMap<String, AncestorSlot>,
    subs: BTreeMap<OsString, Source<SubFold>>,
    generation: SourceGeneration,
    /// The last read answered `InProgress`: the next one continues that pass.
    mid_pass: bool,
    /// A reading of the current build was answered: a change to what the candidate ancestors
    /// exclude is then a non-monotonic change to it. Before that the build is still under way and
    /// the main transcript's own bump covers it.
    completed: bool,
}

/// The Claude Code [`LedgerReader`].
pub struct ClaudeLedgerReader {
    claude_home: PathBuf,
    fs: Box<dyn SourceFs>,
    counter: u64,
    sessions: BTreeMap<SessionId, SessionSources>,
    /// One proof per ancestor transcript, keyed by its path (Rule Fp).
    proofs: BTreeMap<PathBuf, Proof>,
    /// The last [`Proof::epoch`] given out.
    proof_epoch: u64,
}

impl ClaudeLedgerReader {
    /// A reader over `<claude_home>/projects`, reading through `std::fs`.
    #[must_use]
    pub fn new(claude_home: PathBuf) -> Self {
        Self::with_fs(claude_home, Box::new(RealFs))
    }

    /// A reader reading through `fs` (a counting source for the desk instrument).
    #[must_use]
    pub fn with_fs(claude_home: PathBuf, fs: Box<dyn SourceFs>) -> Self {
        Self {
            claude_home,
            fs,
            counter: 0,
            sessions: BTreeMap::new(),
            proofs: BTreeMap::new(),
            proof_epoch: 0,
        }
    }

    fn projects(&self) -> PathBuf {
        self.claude_home.join(TRANSCRIPTS_DIR_NAME)
    }

    /// Drops every proof no Session's candidate names any more: the reader keeps a proof only
    /// while some Session it serves can use it.
    fn drop_unshared_proofs(&mut self) {
        let held: BTreeSet<&PathBuf> = self
            .sessions
            .values()
            .flat_map(|held| held.ancestors.values())
            .filter_map(|slot| slot.path.as_ref())
            .collect();
        self.proofs.retain(|path, _| held.contains(path));
    }

    /// Where the main transcript is, or would be (see [`locate_transcript`]).
    fn locate_main(&self, request: &LedgerRequest) -> Result<Option<PathBuf>, LedgerReadError> {
        locate_transcript(
            &*self.fs,
            &self.projects(),
            request.session.as_str(),
            &request.folder,
        )
        .map_err(source_error)
    }
}

/// Where Session `session`'s transcript is, or would be: `projects/<project dir>/<session>.jsonl`;
/// when absent there, the first `projects/*/<session>.jsonl` by sorted dir name. `Ok(None)` when no
/// project holds one. Metadata only, re-made on every call.
fn locate_transcript(
    fs: &dyn SourceFs,
    projects: &Path,
    session: &str,
    folder: &Path,
) -> Result<Option<PathBuf>, SourceError> {
    let file = format!("{session}.jsonl");
    let canonical = projects.join(super::project_dir_name(folder)).join(&file);
    match fs.metadata(&canonical) {
        Ok(_) => return Ok(Some(canonical)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(SourceError::from_io(&e)),
    }
    let mut names = match fs.read_dir(projects) {
        Ok(names) => names,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SourceError::from_io(&e)),
    };
    names.sort();
    Ok(names
        .into_iter()
        .map(|name| projects.join(name).join(&file))
        .find(|path| fs.metadata(path).is_ok()))
}

/// Every `projects/<name>/<session>.jsonl` the locator could find, existing or not: one per entry
/// of `projects/`. Listing only.
fn candidate_files(fs: &dyn SourceFs, projects: &Path, session: &str) -> Vec<PathBuf> {
    let file = format!("{session}.jsonl");
    fs.read_dir(projects)
        .map(|names| {
            names
                .into_iter()
                .map(|name| projects.join(name).join(&file))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `name` is one plain path component (a Session id a foreign record names must not walk
/// out of `projects/`).
fn plain_component(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(std::path::Component::Normal(only)), None) if only == std::ffi::OsStr::new(name)
    )
}

/// The reader boundary's error for a source's: structural, by variant.
fn source_error(error: SourceError) -> LedgerReadError {
    match error {
        SourceError::Absent => LedgerReadError::Absent,
        SourceError::NotAFile => LedgerReadError::Unreadable {
            retry: Retry::Terminal,
        },
        SourceError::Unreadable { retry, .. } => LedgerReadError::Unreadable { retry },
    }
}

fn session_folder(main: &Path) -> PathBuf {
    main.with_extension("")
}

fn subagent_dir(main: &Path) -> PathBuf {
    session_folder(main).join("subagents")
}

/// The nearest existing ancestor directory of `path` (itself, when it is one).
fn nearest_directory(fs: &dyn SourceFs, path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|candidate| fs.metadata(candidate).is_ok_and(|meta| !meta.is_file))
        .map(Path::to_path_buf)
}

impl LedgerReader for ClaudeLedgerReader {
    fn harness(&self) -> HarnessKind {
        HarnessKind::ClaudeCode
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let session = request.session.clone();
        let held = self
            .sessions
            .get(&session)
            .and_then(|s| s.main.as_ref())
            .map(|source| source.path.clone());
        let located = if let Some(path) = held {
            path
        } else {
            let Some(path) = self.locate_main(request)? else {
                self.sessions.remove(&session);
                return Err(LedgerReadError::Absent);
            };
            path
        };
        let projects = self.projects();
        let Self {
            fs,
            counter,
            sessions,
            proofs,
            proof_epoch,
            ..
        } = self;
        let fs: &dyn SourceFs = &**fs;
        let sources = sessions
            .entry(session.clone())
            .or_insert_with(|| SessionSources {
                main: None,
                ancestors: BTreeMap::new(),
                subs: BTreeMap::new(),
                generation: SourceGeneration::new(0),
                mid_pass: false,
                completed: false,
            });
        let mut shared = Shared {
            proofs,
            epoch: proof_epoch,
        };
        let outcome = read_session(
            fs,
            &projects,
            sources,
            &mut shared,
            request,
            &located,
            counter,
        );
        if matches!(outcome, Err(Failure::Source { discard: true, .. })) {
            sessions.remove(&session);
            let held: BTreeSet<&PathBuf> = sessions
                .values()
                .flat_map(|held| held.ancestors.values())
                .filter_map(|slot| slot.path.as_ref())
                .collect();
            proofs.retain(|path, _| held.contains(path));
        }
        outcome.map_err(|failure| match failure {
            Failure::Source { error, .. } | Failure::Record(error) => error,
        })
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        let main = match self.locate_main(request) {
            Ok(Some(path)) => Some(path),
            Ok(None) | Err(_) => None,
        };
        let fs: &dyn SourceFs = &*self.fs;
        let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
        let mut add = |path: &Path| {
            if let Some(dir) = nearest_directory(fs, path) {
                dirs.insert(dir);
            }
        };
        let main = main.unwrap_or_else(|| {
            self.projects()
                .join(super::project_dir_name(&request.folder))
                .join(format!("{}.jsonl", request.session.as_str()))
        });
        if let Some(parent) = main.parent() {
            add(parent);
        }
        add(&session_folder(&main));
        add(&subagent_dir(&main));
        let mut nested = Vec::new();
        folders_under(fs, &subagent_dir(&main), SUBAGENT_DEPTH, &mut nested);
        for folder in &nested {
            add(folder);
        }
        let mut sources = vec![main.clone(), session_folder(&main), subagent_dir(&main)];
        // The locator searches every `projects/*/` for a transcript that is not at its canonical
        // place, so one that is absent is heard wherever it appears: each existing project folder
        // is watched and its `<id>.jsonl` is a source (Rule Ar's prospective sources; a project
        // that appears later is an event on `projects/` itself).
        let mut absent: Vec<&str> = Vec::new();
        if fs.metadata(&main).is_err() {
            absent.push(request.session.as_str());
        }
        // Rule Fk: every candidate ancestor's transcript is a source — where it was found, or where
        // it would canonically be or be found (a Session that appears later is heard).
        if let Some(held) = self.sessions.get(&request.session) {
            for (id, slot) in &held.ancestors {
                let path = match &slot.path {
                    Some(path) => path.clone(),
                    None if plain_component(id) => {
                        absent.push(id.as_str());
                        self.projects()
                            .join(super::project_dir_name(&request.folder))
                            .join(format!("{id}.jsonl"))
                    }
                    None => continue,
                };
                if let Some(parent) = path.parent() {
                    add(parent);
                }
                sources.push(path);
            }
        }
        if !absent.is_empty() {
            add(&self.projects());
        }
        for id in absent {
            for file in candidate_files(fs, &self.projects(), id) {
                if let Some(parent) = file.parent() {
                    add(parent);
                }
                sources.push(file);
            }
        }
        LedgerWatchPlan {
            dirs: dirs.into_iter().collect(),
            sources,
            containers: {
                let mut containers: Vec<PathBuf> =
                    std::iter::once(subagent_dir(&main)).chain(nested).collect();
                containers.sort();
                containers.dedup();
                containers
            },
        }
    }

    fn forget(&mut self, session: &SessionId) {
        self.sessions.remove(session);
        self.drop_unshared_proofs();
    }
}

/// Why a read did not complete: a source failure (whose cursor is gone) or a record's.
enum Failure {
    Source {
        error: LedgerReadError,
        /// The whole Session's state is dropped (the main transcript's source failed).
        discard: bool,
    },
    Record(LedgerReadError),
}

/// One bounded step over a Session's sources. A *pass* is the run of `InProgress` answers from a
/// cold or refreshing start to the answer that settles it (a reading or an error); the sources a
/// pass has finished are not stepped again within it.
fn read_session(
    fs: &dyn SourceFs,
    projects: &Path,
    sources: &mut SessionSources,
    shared: &mut Shared<'_>,
    request: &LedgerRequest,
    main_path: &Path,
    counter: &mut u64,
) -> Result<LedgerStep, Failure> {
    if !sources.mid_pass {
        if let Some(main) = &mut sources.main {
            main.settled = false;
        }
        for source in sources.subs.values_mut() {
            source.settled = false;
        }
        for slot in sources.ancestors.values_mut() {
            slot.settled = false;
            slot.failed = false;
        }
    }
    sources.mid_pass = true;
    let outcome = read_pass_step(fs, projects, sources, shared, request, main_path, counter);
    if !matches!(outcome, Ok(LedgerStep::InProgress { .. })) {
        sources.mid_pass = false;
    }
    outcome
}

fn read_pass_step(
    fs: &dyn SourceFs,
    projects: &Path,
    sources: &mut SessionSources,
    shared: &mut Shared<'_>,
    request: &LedgerRequest,
    main_path: &Path,
    counter: &mut u64,
) -> Result<LedgerStep, Failure> {
    let mut left = request.budget.get();
    let mut cost = ReadCost::default();
    let mut bump = false;
    let session_id = request.session.as_str();

    // The main transcript first, unless this pass finished it already (see the subagent loop).
    let main = sources.main.get_or_insert_with(|| Source {
        path: main_path.to_path_buf(),
        cursor: JsonlCursor::new(CLAUDE_CONTINUITY),
        fold: MainFold::new(session_id),
        settled: false,
    });
    let main_done;
    let (mut read, mut total);
    if main.settled {
        main_done = true;
        read = main.cursor.read_to();
        total = read;
    } else {
        let report = {
            let Source {
                path, cursor, fold, ..
            } = main;
            cursor.step(fs, path, left, &mut |event| fold.event(event))
        }
        .map_err(|error| Failure::Source {
            error: source_error(error),
            discard: true,
        })?;
        let rebuilt = matches!(report.continuity, Continuity::Fresh | Continuity::Rebuild);
        bump |= rebuilt;
        if rebuilt {
            sources.completed = false;
        }
        left = left.saturating_sub(report.cost.content_bytes + report.cost.verification_bytes);
        cost.content_bytes += report.cost.content_bytes;
        cost.verification_bytes += report.cost.verification_bytes;
        // A held error is the file's only once its prefix is proved (or the build that produced it
        // is the one under way): while a re-proof is unfinished it may describe bytes that are gone.
        if let Some(error) = &main.fold.error
            && (report.done || !main.cursor.verifying())
        {
            let error = error.at(true);
            finish_generation(sources, counter, bump);
            return Err(Failure::Record(error));
        }
        main.settled = report.done;
        main_done = report.done;
        (read, total) = (report.read_to, report.len);
    }
    let mut all_done = main_done;

    // Rule Fk: the Sessions the main transcript names, located and read for their record uuids.
    let mut ancestors_done = false;
    if main_done {
        let candidates: Vec<String> = main.fold.candidates.iter().cloned().collect();
        let mut spend = Spend {
            left: &mut left,
            cost: &mut cost,
            bump: &mut bump,
            armed: sources.completed,
        };
        match step_ancestors(
            fs,
            projects,
            &request.folder,
            (&mut sources.ancestors, &mut *shared),
            &candidates,
            &mut spend,
        ) {
            AncestorProgress::Done => ancestors_done = true,
            AncestorProgress::Budget => {}
            AncestorProgress::Partial { read: r, total: t } => (read, total) = (r, t),
        }
    }
    all_done &= ancestors_done;

    if ancestors_done {
        // Subagent transcripts: the listing is made every read; a vanished file shrinks the totals.
        let dir = subagent_dir(&main.path);
        let mut names: Vec<OsString> = match transcripts_under(fs, &dir) {
            Ok(names) => names,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                return Err(Failure::Source {
                    error: source_error(SourceError::from_io(&e)),
                    discard: false,
                });
            }
        };
        names.sort();
        let before = sources.subs.len();
        sources.subs.retain(|name, _| names.contains(name));
        bump |= sources.subs.len() != before;
        for name in names {
            // Finished earlier in this pass: stepping it again would re-prove its whole prefix,
            // which at a shared-budget boundary spends every byte and never reaches the next
            // source. What changed since is heard (Rule Lc) and the next pass verifies it.
            if sources.subs.get(&name).is_some_and(|s| s.settled) {
                continue;
            }
            if left == 0 {
                all_done = false;
                break;
            }
            let path = dir.join(&name);
            let source = sources.subs.entry(name.clone()).or_insert_with(|| Source {
                path: path.clone(),
                cursor: JsonlCursor::new(CLAUDE_CONTINUITY),
                fold: SubFold::new(session_id, &name.to_string_lossy()),
                settled: false,
            });
            let advanced = {
                let Source {
                    path, cursor, fold, ..
                } = source;
                cursor.step(fs, path, left, &mut |event| fold.event(event))
            };
            let report = match advanced {
                Ok(report) => report,
                Err(SourceError::Absent) => {
                    // Vanished between the listing and the open: the totals shrink.
                    sources.subs.remove(&name);
                    bump = true;
                    all_done = false;
                    continue;
                }
                Err(error) => {
                    sources.subs.remove(&name);
                    bump = true;
                    finish_generation(sources, counter, bump);
                    return Err(Failure::Source {
                        error: source_error(error),
                        discard: false,
                    });
                }
            };
            // A rebuilt subagent file shrinks or replaces totals; a newly appeared one does not.
            bump |= report.continuity == Continuity::Rebuild;
            left = left.saturating_sub(report.cost.content_bytes + report.cost.verification_bytes);
            cost.content_bytes += report.cost.content_bytes;
            cost.verification_bytes += report.cost.verification_bytes;
            if let Some(error) = &source.fold.error
                && (report.done || !source.cursor.verifying())
            {
                let error = error.at(false);
                finish_generation(sources, counter, bump);
                return Err(Failure::Record(error));
            }
            source.settled = report.done;
            if !report.done {
                all_done = false;
                (read, total) = (report.read_to, report.len);
                break;
            }
        }
    }
    finish_generation(sources, counter, bump);

    if all_done {
        // Re-stamp every path before answering: a file replaced since its cursor began is doubt,
        // and the replaced generation never answers.
        let mut doubt = false;
        let stamp = |path: &Path| -> Option<SourceMeta> { fs.metadata(path).ok() };
        if let Some(main) = &sources.main
            && !same_file(stamp(&main.path), main.cursor.ident())
        {
            doubt = true;
            sources.main = None;
        }
        let stale: Vec<OsString> = sources
            .subs
            .iter()
            .filter(|(_, s)| !same_file(stamp(&s.path), s.cursor.ident()))
            .map(|(name, _)| name.clone())
            .collect();
        for name in &stale {
            sources.subs.remove(name);
        }
        // A proof is shared: a replaced file drops it for every Session (the next pass starts it
        // again), and a proof another Session's pass rebuilt, or dropped, since this one folded it
        // is a change to what this reading excludes — read the pass again before answering.
        let mut stale_ancestors = false;
        for slot in sources.ancestors.values_mut() {
            let Some(path) = &slot.path else { continue };
            match shared.proofs.get(path) {
                Some(proof) if same_file(stamp(&proof.path), proof.cursor.ident()) => {
                    if slot.epoch != Some(proof.epoch) {
                        slot.epoch = Some(proof.epoch);
                        stale_ancestors = true;
                    }
                }
                Some(_) => {
                    shared.proofs.remove(path);
                    // The proof is gone: this pass must read the transcript again, or the slot
                    // stays settled over nothing and the pass never completes.
                    slot.settled = false;
                    stale_ancestors = true;
                }
                None => {
                    slot.settled = false;
                    stale_ancestors = true;
                }
            }
        }
        if doubt || !stale.is_empty() || stale_ancestors {
            finish_generation(sources, counter, true);
            return Ok(LedgerStep::InProgress {
                generation: sources.generation,
                cost,
                read,
                total: Some(total),
            });
        }
    }

    if !all_done {
        return Ok(LedgerStep::InProgress {
            generation: sources.generation,
            cost,
            read,
            total: Some(total),
        });
    }
    let Some(main) = &sources.main else {
        return Err(Failure::Source {
            error: LedgerReadError::Absent,
            discard: true,
        });
    };
    let subs: Vec<&SubFold> = sources.subs.values().map(|s| &s.fold).collect();
    let ancestry = ancestry_of(&main.fold, &sources.ancestors, shared.proofs);
    let (facts, prices, timing) = facts_of(&main.fold, &subs, &ancestry);
    let ancestor_files = sources
        .ancestors
        .values()
        .filter(|slot| slot.path.is_some())
        .count();
    let reading = LedgerReading {
        generation: sources.generation,
        coverage: Coverage {
            bytes: main.cursor.offset(),
            lines: main.cursor.lines(),
            files: u32::try_from(1 + ancestor_files + sources.subs.len()).unwrap_or(u32::MAX),
        },
        prices,
        facts,
        timing,
        timing_revision: 0,
    };
    sources.completed = true;
    Ok(LedgerStep::Complete {
        reading: Box::new(reading),
        cost,
    })
}

/// How deep under `subagents/` a transcript is looked for (Claude Code's workflow agents live in
/// `subagents/workflows/<run>/`).
const SUBAGENT_DEPTH: usize = 6;

/// Every `*.jsonl` under `dir`, as the path relative to it (`/`-joined), sorted. A missing `dir` is
/// `NotFound`; a folder below the top that has vanished is skipped, but any other failure to stat or
/// list one is returned: a tree that was not read must never read as a smaller complete tree.
fn transcripts_under(fs: &dyn SourceFs, dir: &Path) -> io::Result<Vec<OsString>> {
    fn walk(
        fs: &dyn SourceFs,
        dir: &Path,
        prefix: &str,
        depth: usize,
        top: bool,
        found: &mut Vec<OsString>,
    ) -> io::Result<()> {
        let names = match fs.read_dir(dir) {
            Ok(names) => names,
            Err(e) if !top && e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        for name in names {
            let text = name.to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                text.clone()
            } else {
                format!("{prefix}/{text}")
            };
            if Path::new(&text)
                .extension()
                .is_some_and(|extension| extension == "jsonl")
            {
                found.push(OsString::from(relative));
            } else if depth > 0 {
                match fs.metadata(&dir.join(&name)) {
                    Ok(meta) if !meta.is_file => {
                        walk(fs, &dir.join(&name), &relative, depth - 1, false, found)?;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(fs, dir, "", SUBAGENT_DEPTH, true, &mut found)?;
    found.sort();
    Ok(found)
}

/// Every folder under `dir` (existing), for the watch plan.
fn folders_under(fs: &dyn SourceFs, dir: &Path, depth: usize, found: &mut Vec<PathBuf>) {
    let Ok(names) = fs.read_dir(dir) else { return };
    for name in names {
        let path = dir.join(&name);
        if depth > 0 && fs.metadata(&path).is_ok_and(|meta| !meta.is_file) {
            found.push(path.clone());
            folders_under(fs, &path, depth - 1, found);
        }
    }
}

/// What every Session the reader serves shares: the ancestor proofs (Rule Fp) and the counter their
/// epochs come from.
struct Shared<'a> {
    proofs: &'a mut BTreeMap<PathBuf, Proof>,
    epoch: &'a mut u64,
}

/// What one pass has left to spend and what it has decided so far.
struct Spend<'a> {
    left: &'a mut u64,
    cost: &'a mut ReadCost,
    bump: &'a mut bool,
    /// A reading of this build was answered (a change now is a change to an installed reading).
    armed: bool,
}

/// Where stepping the candidate ancestors stopped.
enum AncestorProgress {
    /// Every candidate is decided: located and read, or without a file, or unreadable.
    Done,
    /// The budget ended at a candidate's boundary.
    Budget,
    /// A candidate's file is part-read.
    Partial { read: u64, total: u64 },
}

/// Locates and steps each candidate ancestor (Rule Fk items 2 and 3). A candidate with no file is
/// `Gone`; one whose file cannot be read this pass is `failed` (and read again next pass); a
/// transcript that appears, vanishes or is rebuilt changes non-monotonically what a reading
/// excludes, so it starts a new generation.
fn step_ancestors(
    fs: &dyn SourceFs,
    projects: &Path,
    folder: &Path,
    (ancestors, shared): (&mut BTreeMap<String, AncestorSlot>, &mut Shared<'_>),
    candidates: &[String],
    spend: &mut Spend<'_>,
) -> AncestorProgress {
    // A rebuilt main transcript may name other Sessions: slots of the Sessions it no longer names go.
    let before = ancestors.len();
    ancestors.retain(|id, _| candidates.contains(id));
    *spend.bump |= spend.armed && ancestors.len() != before;
    for id in candidates {
        let slot = ancestors.entry(id.clone()).or_insert(AncestorSlot {
            path: None,
            epoch: None,
            failed: false,
            settled: false,
        });
        if slot.settled {
            continue;
        }
        let located = if plain_component(id) {
            locate_transcript(fs, projects, id, folder)
        } else {
            Ok(None)
        };
        let path = match located {
            Ok(Some(path)) => path,
            Ok(None) => {
                *spend.bump |= slot.path.take().is_some() && spend.armed;
                slot.settled = true;
                continue;
            }
            Err(_) => {
                *spend.bump |= spend.armed;
                slot.path = None;
                slot.failed = true;
                slot.settled = true;
                continue;
            }
        };
        if *spend.left == 0 {
            return AncestorProgress::Budget;
        }
        if slot.path.as_ref().is_some_and(|held| *held != path) {
            slot.path = None;
        }
        if slot.path.is_none() {
            *spend.bump |= spend.armed;
            slot.epoch = None;
        }
        slot.path = Some(path.clone());
        let proof = shared.proofs.entry(path.clone()).or_insert_with(|| {
            *shared.epoch += 1;
            Proof {
                path: path.clone(),
                cursor: JsonlCursor::new(CLAUDE_CONTINUITY),
                fold: UuidFold::default(),
                epoch: *shared.epoch,
            }
        });
        let advanced = {
            let Proof {
                path, cursor, fold, ..
            } = proof;
            cursor.step(fs, path, *spend.left, &mut |event| fold.event(event))
        };
        match advanced {
            Ok(report) => {
                if matches!(report.continuity, Continuity::Fresh | Continuity::Rebuild) {
                    *shared.epoch += 1;
                    proof.epoch = *shared.epoch;
                }
                // A build another Session (or an earlier pass) folded is heard here: the set this
                // Session excludes by changed under it.
                if slot.epoch.is_some_and(|folded| folded != proof.epoch) {
                    *spend.bump = true;
                }
                slot.epoch = Some(proof.epoch);
                // Every byte stepped through an ancestor's cursor is ownership (Rule Fp): never the
                // Session's content, never its continuity verification.
                let used = report.cost.content_bytes + report.cost.verification_bytes;
                *spend.left = spend.left.saturating_sub(used);
                spend.cost.ownership_bytes += used;
                slot.settled = report.done;
                if !report.done {
                    return AncestorProgress::Partial {
                        read: report.read_to,
                        total: report.len,
                    };
                }
            }
            Err(error) => {
                // Vanished between the listing and the open, or unreadable: its cursor is gone,
                // for every Session that shared it.
                shared.proofs.remove(&path);
                *spend.bump |= spend.armed;
                slot.path = None;
                slot.failed = error != SourceError::Absent;
                slot.settled = true;
            }
        }
    }
    AncestorProgress::Done
}

/// Who the Session's ancestor is (Rule Fk item 4), from the main fold and what the candidates'
/// slots hold: decided only when every candidate was read.
fn ancestry_of<'a>(
    main: &MainFold,
    ancestors: &BTreeMap<String, AncestorSlot>,
    proofs: &'a BTreeMap<PathBuf, Proof>,
) -> Ancestry<'a> {
    if main.candidates.is_empty() {
        return Ancestry::Alone;
    }
    let mut holders: Vec<&'a BTreeSet<String>> = Vec::new();
    let (mut unreadable, mut gone) = (false, false);
    for id in &main.candidates {
        let Some(slot) = ancestors.get(id) else {
            gone = true;
            continue;
        };
        match slot.path.as_ref().and_then(|path| proofs.get(path)) {
            None if slot.failed => unreadable = true,
            None => gone = true,
            Some(proof) if proof.fold.unreadable => unreadable = true,
            Some(proof) => {
                if main
                    .first_uuid
                    .as_ref()
                    .is_some_and(|first| proof.fold.uuids.contains(first))
                {
                    holders.push(&proof.fold.uuids);
                }
            }
        }
    }
    if unreadable {
        Ancestry::Miss(AncestorMiss::Unreadable)
    } else if gone {
        Ancestry::Miss(AncestorMiss::Gone)
    } else {
        match holders.as_slice() {
            [] => Ancestry::Alone,
            [only] => Ancestry::Shared(only),
            _ => Ancestry::Miss(AncestorMiss::Ambiguous),
        }
    }
}

fn same_file(now: Option<SourceMeta>, held: Option<(u64, u64)>) -> bool {
    match (now, held) {
        (Some(meta), Some(ident)) => meta.is_file && (meta.dev, meta.ino) == ident,
        _ => false,
    }
}

/// Applies the generation bump decided during a read.
fn finish_generation(sources: &mut SessionSources, counter: &mut u64, bump: bool) {
    if bump {
        *counter += 1;
        sources.generation = SourceGeneration::new(*counter);
    }
}

#[cfg(test)]
mod tests;
