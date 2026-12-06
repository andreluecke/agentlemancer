//! The omp ledger reader (ADR-0049): a [`LedgerReader`] over a Session's main
//! session file, its subagent files and (Rule Mo) its parent's, folding turns, tool calls, token
//! usage and native cost, the latest request's model and context, and tool wall time, with the
//! context window from omp's custom models file over its model cache database ([`window`]).
//!
//! **Rule Mr (records).** Lines split on `\n`; line 1 is the title slot (ignored), line 2 the header
//! (`parentSession` only). Every other record is a JSON object; counted fields follow Claude Code's
//! **Rule Op** (absent or `null` → absent; a wrong JSON type → the reading is `Malformed { line }`; a
//! number that is not an unsigned count, or an amount that is negative or not finite → *refused*,
//! read as `malformed record`). A record's identity is `(id, parentId, timestamp)` as raw JSON values;
//! a second record with the same identity is ignored when its bytes are equal and is `Malformed` when
//! they differ. Stamps are never parsed.
//!
//! **Rule Mo (a fork's copies are its ancestor's).** A header naming a parent makes every record of
//! this Session whose identity the parent's files hold the parent's, never this Session's own work. A
//! parent that is gone, outside `sessions/`, unreadable or too poorly identified leaves every
//! Session-owned fact `unknown` and says so (`ownership:`); the active conversation (model, context,
//! window) still reads.
//!
//! **Continuity.** omp's append-only behaviour is proved natively (L3.5, the operator's desk run
//! against omp 18.13.1: resume, rename, compaction, fork and a model change only append, one inode,
//! earlier bytes intact), so every session file is proved by [`ContinuityProof::BoundedTail`] — Rule
//! Jb, at most 4 KiB per refresh, as for Claude Code. The accepted residual is Claude Code's: a
//! same-length rewrite of consumed bytes outside the last 4 KiB (omp's title slot included) is not
//! seen.
//!
//! **Rule Fp (a fork's parent is proved once per reader).** The bytes read from the parent's files to
//! prove which records are the parent's are `ownership_bytes`, never the fork's content, and one
//! proof per parent main file is shared by every Session the reader serves: a parent unchanged since
//! its last proof costs a bounded check for each fork read, never a whole read.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

use agentlemancer_core::domain::{HarnessKind, SessionId};
use agentlemancer_core::ledger::timing::TimingEvidence;
use agentlemancer_core::ledger::{
    AncestorMiss, BusyTime, Coverage, Fact, FactSource, LedgerFacts, LedgerReading, ModelName,
    OwnershipMiss, Reason, SourceGeneration, Sourced, Tokens, Usd, WallTime,
};
use agentlemancer_core::ports::{
    LedgerReadError, LedgerReader, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadCost, Retry,
};
use serde_json::Value;

use super::SESSIONS_DIR_NAME;
use crate::ledger_jsonl::{
    Continuity, ContinuityProof, JsonlCursor, LineEvent, RealFs, SourceError, SourceFs, SourceMeta,
    fnv1a,
};

mod timing;
mod window;

pub use window::{MODEL_CACHE_FILE_NAME, MODELS_FILE_NAME, WindowOutcome};
use window::{WindowMemo, with_suffix};

/// How deep under a Session's folder subagent files are looked for (O4 is two folders deep).
pub const SUBAGENT_DEPTH: usize = 4;

/// How every omp session file's continuity is proved: P2 (append-only) is proved natively for omp
/// 18.13.1 (L3.5), so the bounded tail check (Rule Jb) is enough.
const OMP_CONTINUITY: ContinuityProof = ContinuityProof::BoundedTail;

/// FNV-1a 64's offset basis (a record's bytes are hashed to compare duplicates).
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// Where the omp reader reads: omp's agent dir (`paths::omp_agent_dir()`, the adapter's root).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OmpLedgerRoots {
    /// `$PI_CODING_AGENT_DIR` when set, else omp's default: the root of `sessions/`, `models.yml`
    /// and `models.db`.
    pub agent_dir: PathBuf,
}

impl OmpLedgerRoots {
    fn sessions(&self) -> PathBuf {
        self.agent_dir.join(SESSIONS_DIR_NAME)
    }
}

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

/// A field that must be a string when present: `Ok(None)` absent or null.
fn string_of<'a>(parent: &'a Value, key: &'static str) -> Check<Option<&'a str>> {
    match parent.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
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

/// A checked sum of counts.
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

/// The worse of two reasons: `malformed record`, then anything else.
fn worse(held: Reason, other: Reason) -> Reason {
    if held == Reason::MalformedRecord {
        held
    } else if other == Reason::MalformedRecord {
        other
    } else {
        held
    }
}

/// One `usage.cost.total` under Rule Op.
#[derive(Debug, Clone, Copy)]
enum Money {
    Value(Usd),
    Absent,
    Refused,
}

/// One request's usage record.
#[derive(Debug, Clone, Copy)]
enum Usage {
    /// No `usage` at all.
    Absent,
    /// Input, output, cache read and cache write, and the native cost.
    Present { ops: [Operand; 4], cost: Money },
}

fn skip_ws(bytes: &[u8], mut at: usize) -> usize {
    while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
        at += 1;
    }
    at
}

/// The end of the string literal starting at `at` (the index after its closing quote).
fn string_end(bytes: &[u8], mut at: usize) -> Option<usize> {
    at += 1;
    while let Some(b) = bytes.get(at) {
        match b {
            b'\\' => at += 2,
            b'"' => return Some(at + 1),
            _ => at += 1,
        }
    }
    None
}

/// The end of the value starting at `at`.
fn value_end(bytes: &[u8], at: usize) -> Option<usize> {
    match bytes.get(at)? {
        b'"' => string_end(bytes, at),
        b'{' | b'[' => {
            let mut depth = 0_usize;
            let mut i = at;
            while let Some(b) = bytes.get(i) {
                match b {
                    b'"' => {
                        i = string_end(bytes, i)?;
                        continue;
                    }
                    b'{' | b'[' => depth += 1,
                    b'}' | b']' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(i + 1);
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            None
        }
        _ => {
            let mut i = at;
            while bytes
                .get(i)
                .is_some_and(|b| !matches!(b, b',' | b'}' | b']') && !b.is_ascii_whitespace())
            {
                i += 1;
            }
            Some(i)
        }
    }
}

/// One step of a path into a JSON line: an object member or an array element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seg<'a> {
    /// The member named so.
    Key(&'a str),
    /// The element at this position.
    Index(usize),
}

/// The raw text of the number at `path` (a chain of object keys) in one valid JSON line, `None` when
/// there is none. `serde_json`'s default float parsing is not always correctly rounded, and the
/// native cost and wall time are exact digits the observer must not move by an ulp: the text is read
/// again with `str::parse::<f64>`, which is.
fn raw_number<'a>(bytes: &'a [u8], path: &[&str]) -> Option<&'a str> {
    let path: Vec<Seg<'_>> = path.iter().map(|key| Seg::Key(key)).collect();
    raw_token(bytes, &path)
}

/// The raw text of the number at `path` (object members and array elements) in one valid JSON
/// line: the digits themselves, for [`Decimal::from_token`](agentlemancer_core::ledger::Decimal::from_token).
fn raw_token<'a>(bytes: &'a [u8], path: &[Seg<'_>]) -> Option<&'a str> {
    let mut at = skip_ws(bytes, 0);
    for seg in path {
        match (seg, bytes.get(at)?) {
            (Seg::Key(key), b'{') => {
                at += 1;
                loop {
                    at = skip_ws(bytes, at);
                    if bytes.get(at) != Some(&b'"') {
                        return None;
                    }
                    let end = string_end(bytes, at)?;
                    let name = &bytes[at + 1..end - 1];
                    at = skip_ws(bytes, end);
                    if bytes.get(at) != Some(&b':') {
                        return None;
                    }
                    at = skip_ws(bytes, at + 1);
                    if name == key.as_bytes() {
                        break;
                    }
                    at = skip_ws(bytes, value_end(bytes, at)?);
                    match bytes.get(at) {
                        Some(b',') => at += 1,
                        _ => return None,
                    }
                }
            }
            (Seg::Index(wanted), b'[') => {
                at = skip_ws(bytes, at + 1);
                for _ in 0..*wanted {
                    at = skip_ws(bytes, value_end(bytes, at)?);
                    match bytes.get(at) {
                        Some(b',') => at = skip_ws(bytes, at + 1),
                        _ => return None,
                    }
                }
            }
            _ => return None,
        }
    }
    let end = value_end(bytes, at)?;
    let text = std::str::from_utf8(&bytes[at..end]).ok()?;
    (!text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'+' | b'.' | b'e' | b'E')))
    .then_some(text)
}

fn usage_of(parent: &Value, path: &[&str], line: &[u8]) -> Check<Usage> {
    let Some(usage) = object_of(parent, "usage")? else {
        return Ok(Usage::Absent);
    };
    let ops = [
        operand(usage, "input")?,
        operand(usage, "output")?,
        operand(usage, "cacheRead")?,
        operand(usage, "cacheWrite")?,
    ];
    let cost = match usage.get("cost") {
        None | Some(Value::Null) => Money::Absent,
        Some(cost @ Value::Object(_)) => match cost.get("total") {
            None | Some(Value::Null) => Money::Absent,
            Some(Value::Number(n)) => raw_number(line, path)
                .and_then(|text| text.parse::<f64>().ok())
                .or_else(|| n.as_f64())
                .and_then(|native| Usd::from_native(native).ok())
                .map_or(Money::Refused, Money::Value),
            Some(_) => return Err("cost.total"),
        },
        Some(_) => return Err("cost"),
    };
    Ok(Usage::Present { ops, cost })
}

/// A user message's `attribution`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attribution {
    /// A human prompt.
    User,
    /// A task an agent handed in: not a turn.
    Agent,
    /// Absent, `null` or another string: a shape this reader does not know.
    Unknown,
}

// ---- the fold --------------------------------------------------------------------------------

/// What a session file is to the reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The Session's main file: everything.
    Main,
    /// One of the Session's subagent files: spend, tokens, tool calls and tool time.
    Sub,
    /// A file of the ancestor: only record identities.
    Keys,
}

/// The parsing boundary's error: by variant, never by text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum OmpRecordError {
    #[error("line {line} is not a JSON object")]
    NotJson { line: u64 },
    #[error("line {line} is longer than the reader's bound")]
    Overlong { line: u64 },
    #[error("line {line}: `{field}` has the wrong JSON type")]
    WrongType { line: u64, field: &'static str },
    #[error("line {line} repeats a record's identity with other bytes")]
    Duplicate { line: u64 },
}

impl OmpRecordError {
    /// The reader boundary's error: a main file's own line, or `0` for any other file's.
    const fn at(&self, main: bool) -> LedgerReadError {
        let line = match self {
            Self::NotJson { line }
            | Self::Overlong { line }
            | Self::WrongType { line, .. }
            | Self::Duplicate { line } => *line,
        };
        LedgerReadError::Malformed {
            line: if main { line } else { 0 },
        }
    }
}

/// One counted record's contribution.
enum What {
    /// A main-file user message (`attribution`).
    Turn(Attribution),
    /// An assistant message: its `toolCall` block ids (`None`: a block naming none) and usage.
    Assistant {
        tools: Vec<Option<String>>,
        usage: Usage,
    },
    /// A `model_usage` record: a separate request omp priced itself.
    ModelUsage { usage: Usage },
    /// A `toolResult` message (counted for ownership only).
    ToolResult,
    /// A `message` record whose `message` object or `role` is missing: it may have been a turn, a
    /// tool call, a request or a result, so every fact those feed is unknown (never a zero).
    Unclassified,
}

struct Counted {
    /// The record's identity, when it has one (Rule Mo's lookup).
    key: Option<String>,
    what: What,
}

/// A record's identity: `(id, parentId, timestamp)` as raw JSON values.
fn key_of(record: &Value) -> Option<String> {
    let id = record.get("id")?.as_str()?;
    let raw = |field: &str| {
        record
            .get(field)
            .map_or_else(|| "absent".to_owned(), Value::to_string)
    };
    Some(format!(
        "{id}\u{0}{}\u{0}{}",
        raw("parentId"),
        raw("timestamp")
    ))
}

/// Whether a record is of a kind whose copy in a fork would be told from the fork's own work by
/// its identity (the kinds the fold counts).
fn carries_facts(record: &Value) -> bool {
    match record.get("type").and_then(Value::as_str) {
        Some("model_usage") => true,
        Some("message") => matches!(
            record
                .get("message")
                .and_then(|message| message.get("role"))
                .and_then(Value::as_str),
            Some("user" | "assistant" | "toolResult")
        ),
        _ => false,
    }
}

struct OmpFold {
    role: Role,
    /// The file's path, the label of its timing identities.
    file: String,
    /// Requests, tools, jobs, prompts, wakes and exits of this file (Rules Mm, Mu, Mw, Mt).
    timing: timing::FileTiming,
    error: Option<OmpRecordError>,
    /// The header's `parentSession`.
    parent: Option<String>,
    /// Every identity seen and the FNV-1a of its line (the ancestor's key set, and the duplicate
    /// check of every file).
    seen: BTreeMap<String, u64>,
    counted: Vec<Counted>,
    /// A counted record with no identity (Rule Mo's `NoIdentity`).
    no_key: bool,
    // Main only: the active conversation.
    model: Option<(String, String)>,
    latest_completed: Option<(u64, (String, String))>,
    invalid: bool,
}

impl OmpFold {
    fn new(role: Role, file: &str) -> Self {
        Self {
            role,
            file: file.to_owned(),
            timing: timing::FileTiming::default(),
            error: None,
            parent: None,
            seen: BTreeMap::new(),
            counted: Vec::new(),
            no_key: false,
            model: None,
            latest_completed: None,
            invalid: false,
        }
    }

    fn event(&mut self, event: LineEvent<'_>) {
        match event {
            LineEvent::Reset => *self = Self::new(self.role, &self.file.clone()),
            LineEvent::Overlong { number } => {
                self.error
                    .get_or_insert(OmpRecordError::Overlong { line: number });
            }
            LineEvent::Line { number, bytes } => {
                if self.error.is_some() {
                    return;
                }
                match serde_json::from_slice::<Value>(bytes) {
                    Ok(record) if record.is_object() => {
                        if let Err(error) = self.record(number, &record, bytes) {
                            self.error = Some(error);
                        }
                    }
                    _ => self.error = Some(OmpRecordError::NotJson { line: number }),
                }
            }
        }
    }

    fn record(&mut self, line: u64, record: &Value, bytes: &[u8]) -> Result<(), OmpRecordError> {
        let wrong = |field| OmpRecordError::WrongType { line, field };
        if line == 1 {
            return Ok(()); // the title slot
        }
        if line == 2 {
            self.parent = match record.get("parentSession") {
                None | Some(Value::Null) => None,
                Some(Value::String(parent)) => Some(parent.clone()),
                Some(_) => return Err(wrong("parentSession")),
            };
            return Ok(());
        }
        let key = key_of(record);
        if let Some(key) = &key {
            let hash = fnv1a(FNV_OFFSET, bytes);
            match self.seen.get(key) {
                Some(held) if *held == hash => return Ok(()),
                Some(_) => return Err(OmpRecordError::Duplicate { line }),
                None => {
                    self.seen.insert(key.clone(), hash);
                }
            }
        }
        if self.role == Role::Keys {
            self.no_key |= key.is_none() && carries_facts(record);
            return Ok(());
        }
        let kind = match record.get("type") {
            None | Some(Value::Null) => "",
            Some(Value::String(kind)) => kind.as_str(),
            Some(_) => return Err(wrong("type")),
        };
        if self.role != Role::Keys {
            self.timing.record(kind, key.clone(), record, bytes);
        }
        match kind {
            "message" => self.message(record, key, bytes).map_err(wrong)?,
            "model_usage" => {
                self.no_key |= key.is_none();
                let usage = usage_of(record, &["usage", "cost", "total"], bytes).map_err(wrong)?;
                self.counted.push(Counted {
                    key,
                    what: What::ModelUsage { usage },
                });
            }
            "compaction" if self.role == Role::Main => self.invalid = true,
            "model_change" => {
                let to = string_of(record, "model").map_err(wrong)?;
                if self.role == Role::Main
                    && let (Some((_, (provider, model))), Some(to)) =
                        (self.latest_completed.as_ref(), to)
                    && !keeps_model(to, &format!("{provider}/{model}"))
                {
                    self.invalid = true;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn message(&mut self, record: &Value, key: Option<String>, bytes: &[u8]) -> Check<()> {
        let Some(message) = object_of(record, "message")? else {
            self.counted.push(Counted {
                key,
                what: What::Unclassified,
            });
            return Ok(());
        };
        let role = match message.get("role") {
            None | Some(Value::Null) => {
                self.counted.push(Counted {
                    key,
                    what: What::Unclassified,
                });
                return Ok(());
            }
            Some(Value::String(role)) => role.as_str(),
            Some(_) => return Err("role"),
        };
        match role {
            "user" => {
                self.no_key |= key.is_none();
                if self.role == Role::Main {
                    let attribution = match message.get("attribution") {
                        Some(Value::String(a)) if a == "user" => Attribution::User,
                        Some(Value::String(a)) if a == "agent" => Attribution::Agent,
                        None | Some(Value::Null | Value::String(_)) => Attribution::Unknown,
                        Some(_) => return Err("attribution"),
                    };
                    self.counted.push(Counted {
                        key,
                        what: What::Turn(attribution),
                    });
                }
            }
            "assistant" => {
                self.no_key |= key.is_none();
                let usage = usage_of(message, &["message", "usage", "cost", "total"], bytes)?;
                for field in ["provider", "model", "stopReason"] {
                    string_of(message, field)?;
                }
                let mut tools = Vec::new();
                match message.get("content") {
                    None | Some(Value::Null) => tools.push(None),
                    Some(Value::Array(blocks)) => {
                        for block in blocks {
                            if !block.is_object() {
                                return Err("content");
                            }
                            if string_of(block, "type")? == Some("toolCall") {
                                tools.push(string_of(block, "id")?.map(str::to_owned));
                            }
                        }
                    }
                    Some(_) => return Err("content"),
                }
                if self.role == Role::Main {
                    self.track_request(message);
                }
                self.counted.push(Counted {
                    key,
                    what: What::Assistant { tools, usage },
                });
            }
            "toolResult" => {
                self.no_key |= key.is_none();
                self.counted.push(Counted {
                    key,
                    what: What::ToolResult,
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Rule Mc: the latest request's model, and the latest completed request's context.
    fn track_request(&mut self, message: &Value) {
        let provider = message.get("provider").and_then(Value::as_str);
        let name = message.get("model").and_then(Value::as_str);
        self.model = provider
            .zip(name)
            .map(|(provider, name)| (provider.to_owned(), name.to_owned()));
        let completed = matches!(
            message.get("stopReason").and_then(Value::as_str),
            Some("stop" | "toolUse" | "length")
        );
        if completed {
            let usage = message.get("usage").unwrap_or(&Value::Null);
            let sum = ["input", "cacheRead", "cacheWrite"]
                .iter()
                .map(|key| usage.get(*key).and_then(Value::as_u64))
                .try_fold(0_u64, |total, n| total.checked_add(n?));
            self.latest_completed = sum.zip(self.model.clone());
            self.invalid = sum.is_none();
        }
    }
}

/// Whether a `model_change` to `to` keeps `current` (the latest completed request's
/// `provider/model`): the same string, or the same once omp's upstream routing pin is split off.
///
/// omp 19.x writes a `model_change` with `formatModelStringWithRouting`: `provider/id@upstream`
/// for a model pinned to one upstream (`openrouter/z-ai/glm-4.7@cerebras`), while the request
/// records only `provider` and `id` — the pin lives in the model's routing options. The pin is
/// split off by omp's own rule (`splitUpstreamRouting`, measured on omp 19.4.7): after the last
/// `@`, a slug of `/`-separated ASCII alphanumeric-and-hyphen segments, neither starting nor
/// ending with a hyphen, optionally followed by a `:` suffix that stays on the base.
fn keeps_model(to: &str, current: &str) -> bool {
    if to == current {
        return true;
    }
    let Some((base, pin)) = to.rsplit_once('@') else {
        return false;
    };
    let (upstream, suffix) = match pin.split_once(':') {
        Some((upstream, suffix)) => (upstream, Some(suffix)),
        None => (pin, None),
    };
    let slug = upstream.split('/').all(|segment| {
        !segment.is_empty()
            && !segment.starts_with('-')
            && !segment.ends_with('-')
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    });
    if base.is_empty() || !slug {
        return false;
    }
    match suffix {
        None => current == base,
        Some(suffix) => {
            current
                .strip_prefix(base)
                .and_then(|rest| rest.strip_prefix(':'))
                == Some(suffix)
        }
    }
}

// ---- the facts -------------------------------------------------------------------------------

/// Whose records are the Session's own (Rule Mo).
enum Ancestry<'a> {
    /// No ancestor: every record is the Session's own.
    Alone,
    /// A proved ancestor: a record whose identity is in one of these sets is the ancestor's.
    Shared(Vec<&'a BTreeMap<String, u64>>),
    /// Undecidable: every own-scope fact is unknown.
    Miss(AncestorMiss),
}

fn unknown<T>() -> Fact<T> {
    Fact::Unknown(Reason::NotRecorded)
}

/// What the Session's own counted records add up to, before it is turned into facts.
struct Tally<'a> {
    turns: Result<u64, Reason>,
    tool_ids: BTreeSet<&'a str>,
    tool_gap: bool,
    unclassified: bool,
    totals: [Sum; 4],
    cost: Result<Usd, Reason>,
}

/// Sums the counted records of `main` and `subs` that `own` keeps (Rule Mo).
fn tally_of<'a>(
    main: &'a OmpFold,
    subs: &[&'a OmpFold],
    own: impl Fn(&Option<String>) -> bool,
) -> Tally<'a> {
    let mut turns: Result<u64, Reason> = Ok(0);
    let mut tool_ids: BTreeSet<&str> = BTreeSet::new();
    let mut tool_gap = false;
    let mut unclassified = false;
    let mut totals = [Sum::default(); 4];
    let mut cost: Result<Usd, Reason> = Ok(Usd::ZERO);
    let counted = main.counted.iter().map(|c| (true, c)).chain(
        subs.iter()
            .flat_map(|s| s.counted.iter().map(|c| (false, c))),
    );
    for (in_main, counted) in counted {
        if !own(&counted.key) {
            continue;
        }
        match &counted.what {
            What::Turn(attribution) => {
                debug_assert!(in_main, "only the main file counts turns");
                match attribution {
                    Attribution::User => turns = turns.map(|n| n + 1),
                    Attribution::Agent => {}
                    Attribution::Unknown => turns = Err(Reason::UnsupportedFormat),
                }
            }
            What::Assistant { tools, usage } => {
                for id in tools {
                    match id {
                        Some(id) => {
                            tool_ids.insert(id.as_str());
                        }
                        None => tool_gap = true,
                    }
                }
                add_usage(&mut totals, &mut cost, *usage);
            }
            What::ModelUsage { usage } => add_usage(&mut totals, &mut cost, *usage),
            What::Unclassified => unclassified = true,
            What::ToolResult => {}
        }
    }
    Tally {
        turns,
        tool_ids,
        tool_gap,
        unclassified,
        totals,
        cost,
    }
}

/// The main conversation's context in use and its latest request's model (Rule Mc).
fn conversation_facts(main: &OmpFold) -> (Fact<Tokens>, Fact<ModelName>) {
    let context_used = match &main.latest_completed {
        Some((sum, _)) if !main.invalid => Fact::Exact(Tokens::new(*sum)),
        _ => Fact::Unknown(Reason::NotRecorded),
    };
    let model =
        main.model
            .as_ref()
            .map_or(Fact::Unknown(Reason::NotRecorded), |(provider, model)| {
                Fact::Exact(ModelName {
                    provider: Some(provider.clone()),
                    model: model.clone(),
                })
            });
    (context_used, model)
}

/// Folds the retained state of a Session's sources into one reading's facts (ADR-0049).
fn facts_of(
    main: &OmpFold,
    subs: &[&OmpFold],
    ancestry: &Ancestry<'_>,
    window: WindowOutcome,
) -> (LedgerFacts, TimingEvidence) {
    let shared: &[&BTreeMap<String, u64>] = match ancestry {
        Ancestry::Shared(sets) => sets,
        Ancestry::Alone | Ancestry::Miss(_) => &[],
    };
    let own = |key: &Option<String>| {
        key.as_ref()
            .is_none_or(|key| !shared.iter().any(|set| set.contains_key(key)))
    };
    let miss = match ancestry {
        Ancestry::Miss(miss) => Some(*miss),
        Ancestry::Shared(_) if main.no_key || subs.iter().any(|s| s.no_key) => {
            Some(AncestorMiss::NoIdentity)
        }
        Ancestry::Alone | Ancestry::Shared(_) => None,
    };

    let Tally {
        turns,
        tool_ids,
        tool_gap,
        unclassified,
        totals,
        cost,
    } = tally_of(main, subs, own);

    let source = if subs.is_empty() {
        FactSource::Transcript
    } else {
        FactSource::TranscriptAndSubagents
    };
    let token = |sum: Sum| {
        Sourced::new(
            match sum.count() {
                Ok(n) => Fact::Exact(Tokens::new(n)),
                Err(reason) => Fact::Unknown(reason),
            },
            source,
        )
    };
    let (context_used, model) = conversation_facts(main);

    let mut facts = LedgerFacts {
        turns: Sourced::new(
            turns.map_or_else(Fact::Unknown, Fact::Exact),
            FactSource::Transcript,
        ),
        tool_calls: Sourced::new(
            if tool_gap {
                unknown()
            } else {
                Fact::Exact(tool_ids.len() as u64)
            },
            source,
        ),
        input: token(totals[0]),
        output: token(totals[1]),
        cache_read: token(totals[2]),
        cache_write: token(totals[3]),
        // omp records no reasoning count (ADR-0049).
        reasoning: Sourced::new(unknown(), source),
        context_used: Sourced::new(context_used, FactSource::LatestRequest),
        window: window.window,
        cost: Sourced::new(cost.map_or_else(Fact::Unknown, Fact::Exact), source),
        checkpoint: None,
        model: Sourced::new(model, FactSource::LatestRequest),
        model_time: BusyTime::pending(),
        tool_time: BusyTime::pending(),
        turn_time: WallTime::pending(),
        waiting_time: WallTime::pending(),
        window_miss: window.miss,
        window_note: window.note,
        ownership_miss: None,
    };
    if unclassified {
        blank_own_scope(&mut facts, Reason::NotRecorded);
    }
    let files = timing::Files {
        main: (&main.file, &main.timing),
        others: subs.iter().map(|s| (s.file.as_str(), &s.timing)).collect(),
    };
    let timing = timing::evidence(
        &files,
        &own,
        (miss.is_some() || unclassified).then_some(Reason::NotRecorded),
    );
    let Some(miss) = miss else {
        return (facts, timing);
    };
    // Undecidable (Rule Mo): every own-scope fact unknown, the conversation still read.
    let reason = if miss == AncestorMiss::Unreadable {
        Reason::UnreadableSource
    } else {
        Reason::NotRecorded
    };
    blank_own_scope(&mut facts, reason);
    facts.ownership_miss = Some(OwnershipMiss::Ancestor(miss));
    (facts, timing)
}

/// Every fact a record's classification or ownership feeds, unknown for `reason`.
fn blank_own_scope(facts: &mut LedgerFacts, reason: Reason) {
    facts.turns.fact = Fact::Unknown(reason);
    facts.tool_calls.fact = Fact::Unknown(reason);
    for each in [
        &mut facts.input,
        &mut facts.output,
        &mut facts.cache_read,
        &mut facts.cache_write,
    ] {
        each.fact = Fact::Unknown(reason);
    }
    facts.cost.fact = Fact::Unknown(reason);
}

fn add_usage(totals: &mut [Sum; 4], cost: &mut Result<Usd, Reason>, usage: Usage) {
    match usage {
        Usage::Absent => {
            for sum in totals.iter_mut() {
                sum.absent = true;
            }
            *cost = cost
                .and_then(|_| Err(Reason::NotRecorded))
                .map_err(|held| worse(held, Reason::NotRecorded));
        }
        Usage::Present { ops, cost: money } => {
            for (sum, op) in totals.iter_mut().zip(ops) {
                sum.add(op);
            }
            let incoming = match money {
                Money::Value(usd) => Ok(usd),
                Money::Absent => Err(Reason::NotRecorded),
                Money::Refused => Err(Reason::MalformedRecord),
            };
            *cost = match (*cost, incoming) {
                (Ok(sum), Ok(usd)) => sum.checked_add(usd).ok_or(Reason::MalformedRecord),
                (Ok(_), Err(reason)) => Err(reason),
                (Err(held), Ok(_)) => Err(held),
                (Err(held), Err(reason)) => Err(worse(held, reason)),
            };
        }
    }
}

// ---- sources ---------------------------------------------------------------------------------

/// One file's cursor and the fold over what it has handed.
struct Source {
    path: PathBuf,
    cursor: JsonlCursor,
    fold: OmpFold,
    /// This source reached the end it was asked to in the pass under way.
    settled: bool,
}

impl Source {
    fn new(path: PathBuf, role: Role) -> Self {
        Self {
            cursor: JsonlCursor::new(OMP_CONTINUITY),
            fold: OmpFold::new(role, &path.to_string_lossy()),
            path,
            settled: false,
        }
    }
}

/// A main session file and its subagent files.
struct Group {
    main: Option<Source>,
    subs: BTreeMap<PathBuf, Source>,
}

impl Group {
    const fn new() -> Self {
        Self {
            main: None,
            subs: BTreeMap::new(),
        }
    }

    fn unsettle(&mut self) {
        if let Some(main) = &mut self.main {
            main.settled = false;
        }
        for source in self.subs.values_mut() {
            source.settled = false;
        }
    }

    fn files(&self) -> usize {
        usize::from(self.main.is_some()) + self.subs.len()
    }
}

/// A parent's files and what keeps their identity sets, **shared by every Session the reader serves**
/// (Rule Fp), keyed by the parent's main session file.
struct Proof {
    group: Group,
    /// Which build of the identity sets this is: a reader-wide number, new whenever the proof's
    /// files begin or restart a build or one appears or vanishes — a change to what a Session which
    /// folded an earlier build excludes.
    epoch: u64,
}

/// The Session's ancestor: what the header names and what the last pass found of it.
struct AncestorSlot {
    /// The header's `parentSession` value.
    spec: String,
    /// The parent's main file, the key of its shared [`Proof`]. `None`: no file (`Gone`), a path
    /// outside the sessions root (`Outside`), or the locator failed.
    path: Option<PathBuf>,
    /// The epoch of the proof this Session last folded; `None` before it folded any.
    epoch: Option<u64>,
    /// The proof's files were made ready to step for the pass under way (a shared proof's files
    /// stay settled from whichever Session's pass finished them last).
    begun: bool,
    /// No file (`Gone`) or a path outside the sessions root (`Outside`): there is no proof.
    miss: Option<AncestorMiss>,
    /// Opening or reading a file failed in the pass under way.
    failed: bool,
    /// This ancestor was decided in the pass under way.
    settled: bool,
}

/// What the reader holds for one Session.
struct OmpSources {
    group: Group,
    ancestor: Option<AncestorSlot>,
    generation: SourceGeneration,
    /// The last read answered `InProgress`: the next one continues that pass.
    mid_pass: bool,
    /// A reading of the current build was answered (see Claude Code's reader).
    completed: bool,
}

/// The omp [`LedgerReader`].
pub struct OmpLedgerReader {
    roots: OmpLedgerRoots,
    fs: Box<dyn SourceFs>,
    counter: u64,
    sessions: BTreeMap<SessionId, OmpSources>,
    /// One proof per parent main file (Rule Fp).
    proofs: BTreeMap<PathBuf, Proof>,
    /// The last [`Proof::epoch`] given out.
    proof_epoch: u64,
    window: WindowMemo,
}

impl OmpLedgerReader {
    /// A reader over `roots`, reading through `std::fs`.
    #[must_use]
    pub fn new(roots: OmpLedgerRoots) -> Self {
        Self::with_fs(roots, Box::new(RealFs))
    }

    /// A reader reading through `fs` (a counting source for the desk instrument).
    #[must_use]
    pub fn with_fs(roots: OmpLedgerRoots, fs: Box<dyn SourceFs>) -> Self {
        Self {
            roots,
            fs,
            counter: 0,
            sessions: BTreeMap::new(),
            proofs: BTreeMap::new(),
            proof_epoch: 0,
            window: WindowMemo::default(),
        }
    }

    /// Drops every proof no Session's header names any more.
    fn drop_unshared_proofs(&mut self) {
        let held: BTreeSet<&PathBuf> = self
            .sessions
            .values()
            .filter_map(|held| held.ancestor.as_ref())
            .filter_map(|slot| slot.path.as_ref())
            .collect();
        self.proofs.retain(|path, _| held.contains(path));
    }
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

/// The depth-2 session file `sessions/<slug>/<ts>_<id>.jsonl` of Session `id`: the first by sorted
/// slug then sorted name, `prefer` (a slug folder) tried first. `Ok(None)` when none exists.
/// Metadata and listings only.
fn locate_session(
    fs: &dyn SourceFs,
    sessions: &Path,
    id: &str,
    prefer: Option<&Path>,
) -> Result<Option<PathBuf>, SourceError> {
    let suffix = format!("_{id}.jsonl");
    let find = |slug: &Path| -> Option<PathBuf> {
        let mut names = fs.read_dir(slug).ok()?;
        names.sort();
        names
            .into_iter()
            .filter(|name| name.to_string_lossy().ends_with(&suffix))
            .map(|name| slug.join(name))
            .find(|path| fs.metadata(path).is_ok_and(|meta| meta.is_file))
    };
    if let Some(found) = prefer.and_then(find) {
        return Ok(Some(found));
    }
    let mut slugs = match fs.read_dir(sessions) {
        Ok(names) => names,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SourceError::from_io(&e)),
    };
    slugs.sort();
    Ok(slugs
        .into_iter()
        .map(|slug| sessions.join(slug))
        .find_map(|slug| find(&slug)))
}

/// Every folder directly under `sessions/`: the places the locator looks for a Session file.
/// Listing and metadata only.
fn slug_folders(fs: &dyn SourceFs, sessions: &Path) -> Vec<PathBuf> {
    fs.read_dir(sessions)
        .map(|names| {
            names
                .into_iter()
                .map(|name| sessions.join(name))
                .filter(|path| fs.metadata(path).is_ok_and(|meta| !meta.is_file))
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `name` is one plain path component.
fn plain_component(name: &str) -> bool {
    let mut parts = Path::new(name).components();
    matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(only)), None) if only == std::ffi::OsStr::new(name)
    )
}

/// The Session's folder: the main file's path without `.jsonl`.
fn session_folder(main: &Path) -> PathBuf {
    main.with_extension("")
}

/// Every regular `*.jsonl` under `folder`, to [`SUBAGENT_DEPTH`] folders deep, sorted by path; and
/// (when `folders` is given) every folder walked.
fn walk(
    fs: &dyn SourceFs,
    folder: &Path,
    depth: usize,
    files: &mut Vec<PathBuf>,
    mut folders: Option<&mut Vec<PathBuf>>,
) -> Result<(), SourceError> {
    let names: Vec<OsString> = match fs.read_dir(folder) {
        Ok(names) => names,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotADirectory => return Ok(()),
        Err(e) => return Err(SourceError::from_io(&e)),
    };
    if let Some(folders) = folders.as_deref_mut() {
        folders.push(folder.to_path_buf());
    }
    for name in names {
        let path = folder.join(&name);
        let meta = match fs.metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(SourceError::from_io(&e)),
        };
        if meta.is_file {
            if name.to_string_lossy().ends_with(".jsonl") {
                files.push(path);
            }
        } else if depth < SUBAGENT_DEPTH {
            walk(fs, &path, depth + 1, files, folders.as_deref_mut())?;
        }
    }
    Ok(())
}

fn subagent_files(fs: &dyn SourceFs, main: &Path) -> Result<Vec<PathBuf>, SourceError> {
    let mut files = Vec::new();
    walk(fs, &session_folder(main), 1, &mut files, None)?;
    files.sort();
    Ok(files)
}

/// The existing folders of a Session's subagent tree (the Session's own folder first).
fn subagent_folders(fs: &dyn SourceFs, main: &Path) -> Vec<PathBuf> {
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    // A listing error only shortens the plan; the read itself reports it.
    let _ = walk(fs, &session_folder(main), 1, &mut files, Some(&mut folders));
    folders.sort();
    folders
}

/// The nearest existing ancestor directory of `path` (itself, when it is one).
fn nearest_directory(fs: &dyn SourceFs, path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|candidate| fs.metadata(candidate).is_ok_and(|meta| !meta.is_file))
        .map(Path::to_path_buf)
}

/// Whether a change to the generation is decided by this event, per whose files they are.
#[derive(Debug, Clone, Copy)]
enum Track {
    /// The Session's own files: a fresh main or a rebuilt file or a vanished one starts a new
    /// generation; a subagent file that appears adds to the totals and does not.
    Session,
    /// An ancestor's files: each change moves what the reading excludes, but only once a reading of
    /// this build was answered (`armed`).
    Ancestor { armed: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Event {
    MainFresh,
    Rebuilt,
    SubAppeared,
    Vanished,
}

impl Track {
    const fn bumps(self, event: Event) -> bool {
        match self {
            Self::Session => !matches!(event, Event::SubAppeared),
            Self::Ancestor { armed } => armed,
        }
    }
}

/// What one pass has left to spend and what it has decided so far.
struct Spend {
    left: u64,
    cost: ReadCost,
    bump: bool,
    /// The Session's own main file began a build (fresh, or rebuilt) in this pass.
    rebuilt_main: bool,
}

impl Spend {
    /// Books one step's bytes: a Session's own files are its content and verification; every byte
    /// stepped through an ancestor's files is ownership (Rule Fp). Either way the pass's budget
    /// pays for them.
    fn charge(&mut self, track: Track, cost: ReadCost) {
        let used = cost.content_bytes + cost.verification_bytes;
        self.left = self.left.saturating_sub(used);
        match track {
            Track::Session => {
                self.cost.content_bytes += cost.content_bytes;
                self.cost.verification_bytes += cost.verification_bytes;
            }
            Track::Ancestor { .. } => self.cost.ownership_bytes += used,
        }
    }
}

/// Where stepping a group stopped.
enum Progress {
    /// Every file is at its end.
    Done,
    /// The budget ended at a file's boundary.
    Budget,
    /// A file is part-read (or one vanished: the pass reads again).
    Partial { read: u64, total: u64 },
}

/// Why stepping a group stopped on an error.
enum GroupError {
    Source { error: SourceError, main: bool },
    Record { error: OmpRecordError, main: bool },
}

/// One bounded step over a group: its main file, then its subagent files, in a pass that does not
/// step a settled file again. `main_path` is where the main file is.
fn step_group(
    fs: &dyn SourceFs,
    group: &mut Group,
    main_path: &Path,
    roles: (Role, Role),
    track: Track,
    spend: &mut Spend,
) -> Result<Progress, GroupError> {
    if group.main.as_ref().is_some_and(|m| m.path != main_path) {
        group.main = None;
        group.subs.clear();
        spend.bump |= track.bumps(Event::Vanished);
    }
    let main = group
        .main
        .get_or_insert_with(|| Source::new(main_path.to_path_buf(), roles.0));
    let mut progress_of_main = (main.cursor.read_to(), main.cursor.read_to());
    if !main.settled {
        if spend.left == 0 && matches!(track, Track::Ancestor { .. }) {
            return Ok(Progress::Budget);
        }
        let report = {
            let Source {
                path, cursor, fold, ..
            } = main;
            cursor.step(fs, path, spend.left, &mut |event| fold.event(event))
        }
        .map_err(|error| GroupError::Source { error, main: true })?;
        match report.continuity {
            Continuity::Fresh => {
                spend.bump |= track.bumps(Event::MainFresh);
                spend.rebuilt_main |= matches!(track, Track::Session);
            }
            Continuity::Rebuild => {
                spend.bump |= track.bumps(Event::Rebuilt);
                spend.rebuilt_main |= matches!(track, Track::Session);
            }
            Continuity::Appended | Continuity::Unchanged => {}
        }
        spend.charge(track, report.cost);
        if let Some(error) = &main.fold.error
            && (report.done || !main.cursor.verifying())
        {
            return Err(GroupError::Record {
                error: error.clone(),
                main: true,
            });
        }
        main.settled = report.done;
        progress_of_main = (report.read_to, report.len);
        if !report.done {
            return Ok(Progress::Partial {
                read: report.read_to,
                total: report.len,
            });
        }
    }
    let main_path = main.path.clone();
    step_subs(
        fs,
        group,
        &main_path,
        roles.1,
        track,
        spend,
        progress_of_main,
    )
}

/// The subagent half of [`step_group`]: the files listed under the settled main file, each
/// stepped to its end or to the budget's.
fn step_subs(
    fs: &dyn SourceFs,
    group: &mut Group,
    main_path: &Path,
    role: Role,
    track: Track,
    spend: &mut Spend,
    progress_of_main: (u64, u64),
) -> Result<Progress, GroupError> {
    // Subagent files: listed again every pass; a vanished file shrinks the totals.
    let listed =
        subagent_files(fs, main_path).map_err(|error| GroupError::Source { error, main: false })?;
    let before = group.subs.len();
    group.subs.retain(|path, _| listed.contains(path));
    if group.subs.len() != before {
        spend.bump |= track.bumps(Event::Vanished);
    }
    let mut vanished = false;
    for path in listed {
        if group.subs.get(&path).is_some_and(|s| s.settled) {
            continue;
        }
        if spend.left == 0 {
            return Ok(Progress::Budget);
        }
        let fresh = !group.subs.contains_key(&path);
        let source = group
            .subs
            .entry(path.clone())
            .or_insert_with(|| Source::new(path.clone(), role));
        if fresh {
            spend.bump |= track.bumps(Event::SubAppeared);
        }
        let advanced = {
            let Source {
                path, cursor, fold, ..
            } = source;
            cursor.step(fs, path, spend.left, &mut |event| fold.event(event))
        };
        let report = match advanced {
            Ok(report) => report,
            Err(SourceError::Absent) => {
                group.subs.remove(&path);
                spend.bump |= track.bumps(Event::Vanished);
                vanished = true;
                continue;
            }
            Err(error) => {
                group.subs.remove(&path);
                spend.bump |= track.bumps(Event::Vanished);
                return Err(GroupError::Source { error, main: false });
            }
        };
        if report.continuity == Continuity::Rebuild {
            spend.bump |= track.bumps(Event::Rebuilt);
        }
        spend.charge(track, report.cost);
        if let Some(error) = &source.fold.error
            && (report.done || !source.cursor.verifying())
        {
            return Err(GroupError::Record {
                error: error.clone(),
                main: false,
            });
        }
        source.settled = report.done;
        if !report.done {
            return Ok(Progress::Partial {
                read: report.read_to,
                total: report.len,
            });
        }
    }
    if vanished {
        return Ok(Progress::Partial {
            read: progress_of_main.0,
            total: progress_of_main.1,
        });
    }
    Ok(Progress::Done)
}

/// Re-stamps every file of `group` before answering: one replaced since its cursor began is doubt,
/// and the replaced generation never answers. Returns whether any was.
fn restamp(fs: &dyn SourceFs, group: &mut Group) -> bool {
    let same = |path: &Path, held: Option<(u64, u64)>| {
        let now: Option<SourceMeta> = fs.metadata(path).ok();
        matches!((now, held), (Some(meta), Some(ident)) if meta.is_file && (meta.dev, meta.ino) == ident)
    };
    let mut doubt = false;
    if let Some(main) = &group.main
        && !same(&main.path, main.cursor.ident())
    {
        group.main = None;
        doubt = true;
    }
    let stale: Vec<PathBuf> = group
        .subs
        .iter()
        .filter(|(path, source)| !same(path, source.cursor.ident()))
        .map(|(path, _)| path.clone())
        .collect();
    for path in &stale {
        group.subs.remove(path);
    }
    doubt || !stale.is_empty()
}

/// What every Session the reader serves shares: the parents' proofs (Rule Fp) and the counter their
/// epochs come from.
struct Shared<'a> {
    proofs: &'a mut BTreeMap<PathBuf, Proof>,
    epoch: &'a mut u64,
}

/// Where the ancestor `spec` (the header's `parentSession`) has its main file, or why it cannot be
/// found: a path outside the sessions root or walking out of it is `Outside`; no file is `Ok(None)`.
fn locate_ancestor(
    fs: &dyn SourceFs,
    roots: &OmpLedgerRoots,
    main_path: &Path,
    spec: &str,
) -> Result<Option<PathBuf>, AncestorMiss> {
    let sessions = roots.sessions();
    if spec.contains('/') {
        let path = Path::new(spec);
        if path.is_absolute()
            && path.starts_with(&sessions)
            && !path.components().any(|c| matches!(c, Component::ParentDir))
        {
            match fs.metadata(path) {
                Ok(meta) if meta.is_file => Ok(Some(path.to_path_buf())),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Ok(_) | Err(_) => Err(AncestorMiss::Unreadable),
            }
        } else {
            Err(AncestorMiss::Outside)
        }
    } else if plain_component(spec) {
        locate_session(fs, &sessions, spec, main_path.parent())
            .map_err(|_| AncestorMiss::Unreadable)
    } else {
        Ok(None)
    }
}

/// Rule Mo: locates and reads the Session's ancestor, where it stopped.
fn step_ancestor(
    fs: &dyn SourceFs,
    roots: &OmpLedgerRoots,
    main_path: &Path,
    slot: &mut Option<AncestorSlot>,
    (shared, spec, armed): (&mut Shared<'_>, Option<&str>, bool),
    spend: &mut Spend,
) -> Progress {
    let Some(spec) = spec else {
        spend.bump |= slot.take().is_some() && armed;
        return Progress::Done;
    };
    if slot.as_ref().is_some_and(|held| held.spec != spec) {
        *slot = None;
        spend.bump |= armed;
    }
    let held = slot.get_or_insert_with(|| AncestorSlot {
        spec: spec.to_owned(),
        path: None,
        epoch: None,
        begun: false,
        miss: None,
        failed: false,
        settled: false,
    });
    if held.settled {
        return Progress::Done;
    }
    let located = locate_ancestor(fs, roots, main_path, spec);
    let path = match located {
        Ok(Some(path)) => path,
        Ok(None) | Err(AncestorMiss::Gone) => {
            spend.bump |= held.path.take().is_some() && armed;
            held.epoch = None;
            held.miss = Some(AncestorMiss::Gone);
            held.failed = false;
            held.settled = true;
            return Progress::Done;
        }
        Err(AncestorMiss::Outside) => {
            spend.bump |= held.path.take().is_some() && armed;
            held.epoch = None;
            held.miss = Some(AncestorMiss::Outside);
            held.failed = false;
            held.settled = true;
            return Progress::Done;
        }
        Err(_) => {
            spend.bump |= armed;
            held.path = None;
            held.epoch = None;
            held.miss = None;
            held.failed = true;
            held.settled = true;
            return Progress::Done;
        }
    };
    held.miss = None;
    if held.path.as_ref().is_some_and(|folded| *folded != path) {
        held.epoch = None;
    }
    held.path = Some(path.clone());
    let proof = shared.proofs.entry(path.clone()).or_insert_with(|| {
        *shared.epoch += 1;
        Proof {
            group: Group::new(),
            epoch: *shared.epoch,
        }
    });
    if !held.begun {
        proof.group.unsettle();
        held.begun = true;
    }
    // The ancestor's files are stepped under the Ancestor track with `armed` always set: whatever
    // the track would bump is an event of the proof, and the proof's epoch moves with it.
    let outer = std::mem::replace(&mut spend.bump, false);
    let stepped = step_group(
        fs,
        &mut proof.group,
        &path,
        (Role::Keys, Role::Keys),
        Track::Ancestor { armed: true },
        spend,
    );
    let event = std::mem::replace(&mut spend.bump, outer);
    if event {
        *shared.epoch += 1;
        proof.epoch = *shared.epoch;
    }
    // The set this Session excludes by changed under it — by its own step or another Session's.
    let heard = held.epoch.is_none_or(|folded| folded != proof.epoch);
    spend.bump |= armed && heard;
    held.epoch = Some(proof.epoch);
    settle_ancestor(held, shared, &path, stepped, (armed, spend))
}

/// How the pass's step over the ancestor's files ended, written into the Session's slot.
fn settle_ancestor(
    held: &mut AncestorSlot,
    shared: &mut Shared<'_>,
    path: &Path,
    stepped: Result<Progress, GroupError>,
    (armed, spend): (bool, &mut Spend),
) -> Progress {
    match stepped {
        Ok(Progress::Done) => {
            held.settled = true;
            Progress::Done
        }
        Ok(other) => other,
        Err(GroupError::Source {
            error: SourceError::Absent,
            main: true,
        }) => {
            spend.bump |= armed;
            shared.proofs.remove(path);
            held.path = None;
            held.epoch = None;
            held.miss = Some(AncestorMiss::Gone);
            held.settled = true;
            Progress::Done
        }
        Err(GroupError::Source { .. } | GroupError::Record { .. }) => {
            spend.bump |= armed;
            held.failed = true;
            held.settled = true;
            Progress::Done
        }
    }
}

/// Who the Session's ancestor is, from what the last pass found.
fn ancestry_of<'a>(
    slot: Option<&AncestorSlot>,
    proofs: &'a BTreeMap<PathBuf, Proof>,
) -> Ancestry<'a> {
    let Some(slot) = slot else {
        return Ancestry::Alone;
    };
    if let Some(miss) = slot.miss {
        return Ancestry::Miss(miss);
    }
    let Some(group) = slot
        .path
        .as_ref()
        .and_then(|path| proofs.get(path))
        .map(|p| &p.group)
    else {
        return Ancestry::Miss(AncestorMiss::Gone);
    };
    let Some(main) = &group.main else {
        return Ancestry::Miss(AncestorMiss::Gone);
    };
    let unreadable = slot.failed
        || main.fold.error.is_some()
        || group.subs.values().any(|s| s.fold.error.is_some());
    if unreadable {
        return Ancestry::Miss(AncestorMiss::Unreadable);
    }
    if main.fold.no_key || group.subs.values().any(|s| s.fold.no_key) {
        return Ancestry::Miss(AncestorMiss::NoIdentity);
    }
    let mut sets = vec![&main.fold.seen];
    sets.extend(group.subs.values().map(|s| &s.fold.seen));
    Ancestry::Shared(sets)
}

/// Why a read did not complete: a source failure (whose cursor is gone) or a record's.
enum Failure {
    Source {
        error: LedgerReadError,
        /// The whole Session's state is dropped (the main file's source failed).
        discard: bool,
    },
    Record(LedgerReadError),
}

impl Failure {
    fn of(error: GroupError) -> Self {
        match error {
            GroupError::Source { error, main } => Self::Source {
                error: source_error(error),
                discard: main,
            },
            GroupError::Record { error, main } => Self::Record(error.at(main)),
        }
    }
}

impl OmpLedgerReader {
    /// The window's sources: the custom models file and the model cache with its side files.
    fn window_sources(&self) -> [PathBuf; 4] {
        let cache = self.roots.agent_dir.join(MODEL_CACHE_FILE_NAME);
        [
            self.roots.agent_dir.join(MODELS_FILE_NAME),
            with_suffix(&cache, "-wal"),
            with_suffix(&cache, "-journal"),
            cache,
        ]
    }
}

impl LedgerReader for OmpLedgerReader {
    fn harness(&self) -> HarnessKind {
        HarnessKind::Omp
    }

    fn read(&mut self, request: &LedgerRequest) -> Result<LedgerStep, LedgerReadError> {
        let session = request.session.clone();
        let held = self
            .sessions
            .get(&session)
            .and_then(|s| s.group.main.as_ref())
            .map(|source| source.path.clone());
        let located = if let Some(path) = held {
            path
        } else {
            match locate_session(&*self.fs, &self.roots.sessions(), session.as_str(), None) {
                Ok(Some(path)) => path,
                Ok(None) => {
                    self.sessions.remove(&session);
                    return Err(LedgerReadError::Absent);
                }
                Err(error) => return Err(source_error(error)),
            }
        };
        let Self {
            roots,
            fs,
            counter,
            sessions,
            proofs,
            proof_epoch,
            window,
        } = self;
        let fs: &dyn SourceFs = &**fs;
        let sources = sessions
            .entry(session.clone())
            .or_insert_with(|| OmpSources {
                group: Group::new(),
                ancestor: None,
                generation: SourceGeneration::new(0),
                mid_pass: false,
                completed: false,
            });
        let mut shared = Shared {
            proofs,
            epoch: proof_epoch,
        };
        let outcome = read_session(
            (fs, roots, window),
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
                .filter_map(|held| held.ancestor.as_ref())
                .filter_map(|slot| slot.path.as_ref())
                .collect();
            proofs.retain(|path, _| held.contains(path));
        }
        outcome.map_err(|failure| match failure {
            Failure::Source { error, .. } | Failure::Record(error) => error,
        })
    }

    fn watch_plan(&self, request: &LedgerRequest) -> LedgerWatchPlan {
        let fs: &dyn SourceFs = &*self.fs;
        let sessions = self.roots.sessions();
        let held = self.sessions.get(&request.session);
        let main = held
            .and_then(|s| s.group.main.as_ref())
            .map(|m| m.path.clone())
            .or_else(|| {
                locate_session(fs, &sessions, request.session.as_str(), None)
                    .ok()
                    .flatten()
            });
        let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
        let mut sources: Vec<PathBuf> = Vec::new();
        let mut containers: BTreeSet<PathBuf> = BTreeSet::new();
        let mut add_dir = |path: &Path| {
            if let Some(dir) = nearest_directory(fs, path) {
                dirs.insert(dir);
            }
        };
        if let Some(main) = &main {
            if let Some(slug) = main.parent() {
                add_dir(slug);
            }
            sources.push(main.clone());
            let folders = subagent_folders(fs, main);
            let own = session_folder(main);
            for folder in std::iter::once(&own).chain(folders.iter()) {
                add_dir(folder);
                sources.push(folder.clone());
                containers.insert(folder.clone());
            }
        } else {
            // No file yet: a new slug folder under `sessions/`, or a file in an existing one, is
            // the first thing to hear.
            add_dir(&sessions);
            sources.push(sessions.clone());
            containers.insert(sessions.clone());
            for slug in slug_folders(fs, &sessions) {
                add_dir(&slug);
                sources.push(slug.clone());
                containers.insert(slug);
            }
        }
        if let Some(slot) = held.and_then(|s| s.ancestor.as_ref())
            && let Some(ancestor) = slot.path.clone()
        {
            if let Some(slug) = ancestor.parent() {
                add_dir(slug);
            }
            sources.push(ancestor.clone());
            let own = session_folder(&ancestor);
            let folders = subagent_folders(fs, &ancestor);
            for folder in std::iter::once(&own).chain(folders.iter()) {
                add_dir(folder);
                sources.push(folder.clone());
                containers.insert(folder.clone());
            }
        }
        // An ancestor the header names that has no file (yet, or any more): where it would appear
        // is watched, so a parent that arrives is heard (Rule Ar's prospective sources). A path
        // spec adds the path and its folder; an id adds the sessions root and the child's own slug
        // folder, whose direct children are the Session's events.
        if let Some(slot) = held.and_then(|s| s.ancestor.as_ref())
            && slot.path.is_none()
            && slot.miss != Some(AncestorMiss::Outside)
        {
            if slot.spec.contains('/') {
                let path = Path::new(&slot.spec);
                if path.is_absolute()
                    && path.starts_with(&sessions)
                    && !path.components().any(|c| matches!(c, Component::ParentDir))
                {
                    if let Some(folder) = path.parent() {
                        add_dir(folder);
                    }
                    sources.push(path.to_path_buf());
                }
            } else if plain_component(&slot.spec) {
                add_dir(&sessions);
                sources.push(sessions.clone());
                containers.insert(sessions.clone());
                // The locator searches every slug folder, so a parent created in an existing one
                // is heard: each is a container (its direct children are the candidates).
                for slug in slug_folders(fs, &sessions) {
                    add_dir(&slug);
                    sources.push(slug.clone());
                    containers.insert(slug);
                }
                if let Some(slug) = main.as_ref().and_then(|m| m.parent()) {
                    add_dir(slug);
                    sources.push(slug.to_path_buf());
                    containers.insert(slug.to_path_buf());
                }
            }
        }
        for path in self.window_sources() {
            add_dir(&path);
            sources.push(path);
        }
        LedgerWatchPlan {
            dirs: dirs.into_iter().collect(),
            sources,
            containers: containers.into_iter().collect(),
        }
    }

    fn forget(&mut self, session: &SessionId) {
        self.sessions.remove(session);
        self.drop_unshared_proofs();
    }
}

/// One bounded step over a Session's sources. A *pass* is the run of `InProgress` answers from a
/// cold or refreshing start to the answer that settles it (a reading or an error); the files a pass
/// has finished are not stepped again within it.
fn read_session(
    (fs, roots, window): (&dyn SourceFs, &OmpLedgerRoots, &mut WindowMemo),
    sources: &mut OmpSources,
    shared: &mut Shared<'_>,
    request: &LedgerRequest,
    main_path: &Path,
    counter: &mut u64,
) -> Result<LedgerStep, Failure> {
    if !sources.mid_pass {
        sources.group.unsettle();
        if let Some(slot) = &mut sources.ancestor {
            slot.begun = false;
            slot.settled = false;
            slot.failed = false;
        }
    }
    sources.mid_pass = true;
    let outcome = read_pass_step(
        (fs, roots, window),
        sources,
        shared,
        request,
        main_path,
        counter,
    );
    if !matches!(outcome, Ok(LedgerStep::InProgress { .. })) {
        sources.mid_pass = false;
    }
    outcome
}

fn read_pass_step(
    (fs, roots, window): (&dyn SourceFs, &OmpLedgerRoots, &mut WindowMemo),
    sources: &mut OmpSources,
    shared: &mut Shared<'_>,
    request: &LedgerRequest,
    main_path: &Path,
    counter: &mut u64,
) -> Result<LedgerStep, Failure> {
    let mut spend = Spend {
        left: request.budget.get(),
        cost: ReadCost::default(),
        bump: false,
        rebuilt_main: false,
    };
    let stepped = step_group(
        fs,
        &mut sources.group,
        main_path,
        (Role::Main, Role::Sub),
        Track::Session,
        &mut spend,
    );
    // A rebuilt (or new) main starts a build: nothing of the ancestor's changes is a change to an
    // installed reading until one of this build is answered.
    if spend.rebuilt_main {
        sources.completed = false;
    }
    let progress = match stepped {
        Ok(progress) => progress,
        Err(error) => {
            finish_generation(sources, counter, spend.bump);
            return Err(Failure::of(error));
        }
    };
    let (mut read, mut total) = sources
        .group
        .main
        .as_ref()
        .map_or((0, 0), |m| (m.cursor.read_to(), m.cursor.read_to()));
    let mut all_done = false;
    match progress {
        Progress::Done => {
            // Rule Mo: the ancestor named by the header.
            let spec = sources
                .group
                .main
                .as_ref()
                .and_then(|m| m.fold.parent.clone());
            let armed = sources.completed;
            match step_ancestor(
                fs,
                roots,
                main_path,
                &mut sources.ancestor,
                (&mut *shared, spec.as_deref(), armed),
                &mut spend,
            ) {
                Progress::Done => all_done = true,
                Progress::Budget => {}
                Progress::Partial { read: r, total: t } => (read, total) = (r, t),
            }
        }
        Progress::Budget => {}
        Progress::Partial { read: r, total: t } => (read, total) = (r, t),
    }
    finish_generation(sources, counter, spend.bump);
    let cost = spend.cost;

    if all_done {
        let mut doubt = restamp(fs, &mut sources.group);
        if let Some(slot) = &mut sources.ancestor
            && let Some(path) = &slot.path
        {
            // A proof is shared: a file replaced since its cursor began, or a build another
            // Session's pass moved or dropped since this one folded it, is doubt.
            let mut proof = shared.proofs.get_mut(path);
            // A dropped proof, or one whose file was replaced (its cursor is gone), must be built
            // again by the next step: not found settled over a proof with no main file.
            let replaced = proof
                .as_mut()
                .is_some_and(|proof| restamp(fs, &mut proof.group));
            if replaced || proof.is_none() {
                slot.settled = false;
                slot.begun = false;
                doubt = true;
            }
            if let Some(proof) = proof
                && slot.epoch != Some(proof.epoch)
            {
                slot.epoch = Some(proof.epoch);
                doubt = true;
            }
        }
        if doubt {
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
    answer(roots, window, sources, shared.proofs, cost)
}

/// The complete answer of a settled pass: the facts of everything it read.
fn answer(
    roots: &OmpLedgerRoots,
    window: &mut WindowMemo,
    sources: &mut OmpSources,
    proofs: &BTreeMap<PathBuf, Proof>,
    cost: ReadCost,
) -> Result<LedgerStep, Failure> {
    let Some(main) = &sources.group.main else {
        return Err(Failure::Source {
            error: LedgerReadError::Absent,
            discard: true,
        });
    };
    let subs: Vec<&OmpFold> = sources.group.subs.values().map(|s| &s.fold).collect();
    let ancestry = ancestry_of(sources.ancestor.as_ref(), proofs);
    let window_outcome = match &main.fold.model {
        Some((provider, model)) => window.lookup(roots, provider, model),
        None => WindowOutcome::no_model(),
    };
    let (facts, timing) = facts_of(&main.fold, &subs, &ancestry, window_outcome);
    let ancestor_files = sources
        .ancestor
        .as_ref()
        .and_then(|slot| slot.path.as_ref())
        .and_then(|path| proofs.get(path))
        .map_or(0, |proof| proof.group.files());
    let reading = LedgerReading {
        generation: sources.generation,
        coverage: Coverage {
            bytes: main_offset(main),
            lines: main.cursor.lines(),
            files: u32::try_from(sources.group.files() + ancestor_files).unwrap_or(u32::MAX),
        },
        prices: None,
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

const fn main_offset(main: &Source) -> u64 {
    main.cursor.offset()
}

/// Applies the generation bump decided during a read.
fn finish_generation(sources: &mut OmpSources, counter: &mut u64, bump: bool) {
    if bump {
        *counter += 1;
        sources.generation = SourceGeneration::new(*counter);
    }
}

#[cfg(test)]
mod tests;
