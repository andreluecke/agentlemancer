//! An independent complete-file oracle for the omp ledger (Arc 20 slice 3, ADR-0049).
//! Shared by `tests/omp_ledger.rs` and, through `#[path]`,
//! by `crates/agentlemancer-e2e/tests/omp_ledger_journey.rs`.
//!
//! **Independent on purpose**: it shares no code with the reader under test. It reads each file whole
//! at once, applies the design's rules its own way, and takes every money and time amount from the
//! **raw JSON number text** of the line (the way the native README's measurement does), never from a
//! parsed float — a reader that disagrees with it is wrong, or the design is.
//!
//! Rules (ADR-0049), restated:
//! - a turn is a main-file `message` with `role` `user` and `attribution` `user`; `agent` is not; any
//!   other attribution makes turns `unsupported format`;
//! - tool calls: distinct `toolCall` block ids of own assistant messages, main and subagent files;
//! - tokens and cost: own assistant messages **and** own `model_usage` records, main and subagent
//!   files; a recorded zero is `0`, an absent operand `not recorded`;
//! - context: the main file's last assistant message whose `stopReason` is `stop`, `toolUse` or
//!   `length` (own or copied), `input + cacheRead + cacheWrite`, unless a `compaction` or a
//!   `model_change` to another `provider/model` follows it (a trailing `@<upstream>` routing pin,
//!   omp 19.x, names the same model); model: the last assistant message;
//! - request and tool time (Rules Mm and Mu): `[timestamp, timestamp + duration]` of each
//!   own assistant message; `tool_execution_start` → its `toolResult`'s timestamp, per file; jobs,
//!   advisor results and a result with no start are not derived (`StatWant::Undefined`);
//! - ownership: a record whose `(id, parentId, timestamp)` is in the ancestor's files is the
//!   ancestor's; an ancestor that cannot be read, or holds a counted record with no identity,
//!   decides nothing and every owned fact is unknown;
//! - a `message` record naming no message or no role is unclassified: turns, tool calls, tokens,
//!   cost, request time and tool time are unknown; an own assistant message with no `content` leaves the tool
//!   calls unknown; a recorded zero (`content: []`, `cost.total` `0`) is a zero;
//! - a consumed field of the wrong JSON type, at any depth (`usage.input`, `usage.cost`,
//!   `usage.cost.total`, `attribution`, …), makes the reading malformed.
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The design's reason words, as the oracle names them.
pub const NOT_RECORDED: &str = "not recorded";
/// A refused number or a sum that overflowed.
pub const MALFORMED: &str = "malformed record";
/// A shape the reader does not know.
pub const UNSUPPORTED: &str = "unsupported format";
/// A source that could not be read.
pub const UNREADABLE: &str = "unreadable source";

/// A non-negative decimal held exactly as `units × 10^-scale`, trimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dec {
    units: u128,
    scale: u32,
}

impl Dec {
    /// Zero.
    pub const ZERO: Self = Self { units: 0, scale: 0 };

    /// The exact value of a JSON number's text (`12`, `0.075668`, `1.6e-05`, `6.4613839983940125`).
    /// `None` for a negative number or one that does not fit.
    pub fn parse(text: &str) -> Option<Self> {
        if text.starts_with('-') {
            return None;
        }
        let (mantissa, exponent) = match text.find(['e', 'E']) {
            Some(at) => (&text[..at], text[at + 1..].parse::<i32>().ok()?),
            None => (text, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = format!("{whole}{fraction}");
        let units: u128 = digits.parse().ok()?;
        let scale = i32::try_from(fraction.len()).ok()? - exponent;
        let (units, scale) = if scale < 0 {
            (
                units.checked_mul(10_u128.checked_pow(u32::try_from(-scale).ok()?)?)?,
                0,
            )
        } else {
            (units, u32::try_from(scale).ok()?)
        };
        Some(Self { units, scale }.trimmed())
    }

    fn trimmed(mut self) -> Self {
        while self.scale > 0 && self.units.is_multiple_of(10) {
            self.units /= 10;
            self.scale -= 1;
        }
        if self.units == 0 {
            self.scale = 0;
        }
        self
    }

    /// The exact sum, `None` on overflow.
    pub fn plus(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let a = self
            .units
            .checked_mul(10_u128.checked_pow(scale - self.scale)?)?;
        let b = other
            .units
            .checked_mul(10_u128.checked_pow(scale - other.scale)?)?;
        Some(
            Self {
                units: a.checked_add(b)?,
                scale,
            }
            .trimmed(),
        )
    }

    /// The trimmed text: `0`, `2`, `0.075668`, `46.79359860000000222`.
    pub fn text(self) -> String {
        if self.scale == 0 {
            return self.units.to_string();
        }
        let width = self.scale as usize + 1;
        let digits = format!("{:0>width$}", self.units);
        let (whole, fraction) = digits.split_at(digits.len() - self.scale as usize);
        format!("{whole}.{fraction}")
    }
}

/// A counted fact: a number, or why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// The count.
    Known(u64),
    /// The reason words.
    Unknown(&'static str),
}

/// An amount: exact, or why not (the oracle never calls a sum partial).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    /// Every part recorded.
    Exact(Dec),
    /// The reason words.
    Unknown(&'static str),
}

/// What the Session's header names as its ancestor, as the test laid it out.
pub enum Ancestor<'a> {
    /// No `parentSession`.
    None,
    /// The ancestor's files (main first), read whole.
    Files(Vec<&'a [u8]>),
    /// Named, and its file is gone.
    Gone,
    /// Named by a path outside the sessions root.
    Outside,
    /// Present and not readable whole.
    Unreadable,
}

/// One Session's sources as bytes.
pub struct Sources<'a> {
    /// The main session file.
    pub main: &'a [u8],
    /// Its subagent files.
    pub subagents: Vec<&'a [u8]>,
    /// Its ancestor.
    pub ancestor: Ancestor<'a>,
}

/// Every fact the design derives from one Session's sources.
#[derive(Debug, Clone, PartialEq)]
pub struct Expected {
    /// Complete lines of the main file.
    pub lines: u64,
    /// Bytes of those lines.
    pub bytes: u64,
    /// Human prompts of the Session's own.
    pub turns: Count,
    /// Distinct tool calls.
    pub tool_calls: Count,
    /// Uncached input.
    pub input: Count,
    /// Output.
    pub output: Count,
    /// Cache read.
    pub cache_read: Count,
    /// Cache write.
    pub cache_write: Count,
    /// Σ `usage.cost.total`.
    pub cost: Amount,
    /// The latest completed request's input + cache read + cache write.
    pub context: Count,
    /// The latest request's `(provider, model)`.
    pub model: Option<(String, String)>,
    /// The request and tool stats of Rules Mm and Mu, where this oracle derives them.
    pub timing: TimingWant,
    /// Whether ownership could not be decided (the ancestor's miss, in the oracle's words).
    pub ownership: Option<&'static str>,
}

/// A line the oracle could not parse (1-based in the main file, `0` elsewhere).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MalformedAt(pub u64);

/// The complete lines of `bytes` (a partial last line is not one).
pub fn complete_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    lines.pop();
    lines
}

/// The raw number text of the first `"key"` at or after `from` in `line` (whitespace around the
/// colon allowed: the M4 excerpt is spaced, omp's own files are not).
fn raw_number(line: &str, from: usize, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let after = line[from..].find(&needle)? + from + needle.len();
    let rest = line[after..].trim_start();
    let at = line.len() - rest.strip_prefix(':')?.trim_start().len();
    let text: String = line[at..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | 'E' | '-' | '+'))
        .collect();
    (!text.is_empty()).then_some(text)
}

/// `usage.cost.total` of one line, from its text: `Ok(None)` when absent.
fn cost_total(line: &str, usage: &Value) -> Result<Option<Dec>, &'static str> {
    let Some(cost) = usage.get("cost").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    match cost.get("total") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(_)) => {
            let from = line.find("\"usage\"").unwrap_or(0);
            let cost_at = line[from..].find("\"cost\"").map_or(from, |at| at + from);
            let text = raw_number(line, cost_at, "total").ok_or(MALFORMED)?;
            Dec::parse(&text).map(Some).ok_or(MALFORMED)
        }
        Some(_) => Err(MALFORMED),
    }
}

/// A record's identity.
fn key(record: &Value) -> Option<String> {
    let id = record.get("id")?.as_str()?;
    Some(format!(
        "{id}\u{0}{}\u{0}{}",
        record
            .get("parentId")
            .map_or("absent".to_owned(), Value::to_string),
        record
            .get("timestamp")
            .map_or("absent".to_owned(), Value::to_string)
    ))
}

struct Sums {
    tokens: [Result<u64, &'static str>; 4],
    cost: Result<Dec, &'static str>,
}

impl Sums {
    fn new() -> Self {
        Self {
            tokens: [Ok(0); 4],
            cost: Ok(Dec::ZERO),
        }
    }

    fn add_usage(&mut self, line: &str, usage: Option<&Value>) {
        let Some(usage) = usage.filter(|u| u.is_object()) else {
            for slot in &mut self.tokens {
                *slot = worse(*slot, NOT_RECORDED);
            }
            self.cost = worse_dec(self.cost, NOT_RECORDED);
            return;
        };
        for (slot, name) in
            self.tokens
                .iter_mut()
                .zip(["input", "output", "cacheRead", "cacheWrite"])
        {
            *slot = match (*slot, usage.get(name)) {
                (Err(held), _) => Err(held),
                (Ok(_), None | Some(Value::Null)) => Err(NOT_RECORDED),
                (Ok(sum), Some(value)) => value
                    .as_u64()
                    .and_then(|n| sum.checked_add(n))
                    .ok_or(MALFORMED),
            };
        }
        self.cost = match (self.cost, cost_total(line, usage)) {
            (Err(held), Err(now)) => Err(rank_max(held, now)),
            (Err(held), _) => Err(held),
            (Ok(_), Err(now)) => Err(now),
            (Ok(_), Ok(None)) => Err(NOT_RECORDED),
            (Ok(sum), Ok(Some(amount))) => sum.plus(amount).ok_or(MALFORMED),
        };
    }
}

fn rank(reason: &str) -> u8 {
    match reason {
        MALFORMED => 2,
        _ => 1,
    }
}

fn rank_max(a: &'static str, b: &'static str) -> &'static str {
    if rank(b) > rank(a) { b } else { a }
}

fn worse(slot: Result<u64, &'static str>, reason: &'static str) -> Result<u64, &'static str> {
    match slot {
        Ok(_) => Err(reason),
        Err(held) => Err(rank_max(held, reason)),
    }
}

fn worse_dec(slot: Result<Dec, &'static str>, reason: &'static str) -> Result<Dec, &'static str> {
    match slot {
        Ok(_) => Err(reason),
        Err(held) => Err(rank_max(held, reason)),
    }
}

/// Every record of one file as `(line text, value)`, or the first unparseable line.
fn records(bytes: &[u8], main: bool) -> Result<Vec<(String, Value)>, MalformedAt> {
    let mut out = Vec::new();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for (index, line) in complete_lines(bytes).into_iter().enumerate() {
        let number = if main { index as u64 + 1 } else { 0 };
        let text = std::str::from_utf8(line).map_err(|_| MalformedAt(number))?;
        let value: Value = serde_json::from_str(text).map_err(|_| MalformedAt(number))?;
        if !value.is_object() {
            return Err(MalformedAt(number));
        }
        if let Some(key) = key(&value) {
            match seen.get(&key) {
                Some(held) if held == text => continue,
                Some(_) => return Err(MalformedAt(number)),
                None => {
                    seen.insert(key, text.to_owned());
                }
            }
        }
        out.push((text.to_owned(), value));
    }
    Ok(out)
}

/// Whether a record is of a kind whose copy in a fork would be told from the fork's own work only
/// by its identity: a `model_usage`, or a `message` of role user, assistant or toolResult.
fn carries_facts(record: &Value) -> bool {
    match record.get("type").and_then(Value::as_str) {
        Some("model_usage") => true,
        Some("message") => matches!(
            record["message"].get("role").and_then(Value::as_str),
            Some("user" | "assistant" | "toolResult")
        ),
        _ => false,
    }
}

/// The set of record identities of the ancestor's files, or why they cannot decide ownership:
/// a file that is not readable whole, else a counted record with no identity (a copy of it in the
/// fork could not be told from the fork's own work).
fn ancestor_keys(files: &[&[u8]]) -> Result<BTreeSet<String>, &'static str> {
    let mut keys = BTreeSet::new();
    let mut poor = false;
    for file in files {
        // The reader's header rule holds in every file it reads, an ancestor's included.
        if complete_lines(file)
            .get(1)
            .and_then(|line| serde_json::from_slice::<Value>(line).ok())
            .is_some_and(|header| !absent_or(header.get("parentSession"), Value::is_string))
        {
            return Err(UNREADABLE);
        }
        for (_, record) in records(file, false).map_err(|_| UNREADABLE)? {
            match key(&record) {
                Some(key) => {
                    keys.insert(key);
                }
                None => poor |= carries_facts(&record),
            }
        }
    }
    if poor { Err(NOT_RECORDED) } else { Ok(keys) }
}

/// Whether `value` is absent or null (Rule Op: absent and null are both "absent") or satisfies `ok`.
fn absent_or(value: Option<&Value>, ok: fn(&Value) -> bool) -> bool {
    value.is_none_or(|v| v.is_null() || ok(v))
}

/// A `usage` object's consumed fields: each count a number and `cost` an object whose `total` is a
/// number, where present (Rule Op, nested).
fn usage_shape_holds(usage: &Value) -> bool {
    ["input", "output", "cacheRead", "cacheWrite"]
        .iter()
        .all(|k| absent_or(usage.get(*k), Value::is_number))
        && absent_or(usage.get("cost"), Value::is_object)
        && usage
            .get("cost")
            .is_none_or(|cost| absent_or(cost.get("total"), Value::is_number))
}

/// Rules Op and St (ADR-0049), restated independently of the reader: a field the ledger
/// consumes that is present and of the wrong JSON type, or a container of the wrong type, makes the
/// record — and so the reading — malformed. Nothing is skipped as "empty": a wrong-shaped `content`
/// is not a message with no tool calls.
fn consumed_shapes_hold(record: &Value) -> bool {
    if !absent_or(record.get("type"), Value::is_string) {
        return false;
    }
    match record.get("type").and_then(Value::as_str) {
        Some("message") => {
            let Some(message) = record.get("message").filter(|m| !m.is_null()) else {
                return true;
            };
            if !message.is_object() || !absent_or(message.get("role"), Value::is_string) {
                return false;
            }
            match message.get("role").and_then(Value::as_str) {
                Some("assistant") => {
                    ["provider", "model", "stopReason"]
                        .iter()
                        .all(|k| absent_or(message.get(*k), Value::is_string))
                        && absent_or(message.get("usage"), Value::is_object)
                        && message.get("usage").is_none_or(usage_shape_holds)
                        && absent_or(message.get("content"), Value::is_array)
                        && message
                            .get("content")
                            .and_then(Value::as_array)
                            .is_none_or(|blocks| {
                                blocks.iter().all(|block| {
                                    block.is_object()
                                        && absent_or(block.get("type"), Value::is_string)
                                        && (block.get("type").and_then(Value::as_str)
                                            != Some("toolCall")
                                            || absent_or(block.get("id"), Value::is_string))
                                })
                            })
                }
                Some("user") => absent_or(message.get("attribution"), Value::is_string),
                Some("toolResult") => {
                    absent_or(message.get("details"), Value::is_object)
                        && message
                            .get("details")
                            .is_none_or(|d| absent_or(d.get("wallTimeMs"), Value::is_number))
                }
                _ => true,
            }
        }
        Some("model_usage") => {
            absent_or(record.get("usage"), Value::is_object)
                && record.get("usage").is_none_or(usage_shape_holds)
        }
        Some("model_change") => absent_or(record.get("model"), Value::is_string),
        _ => true,
    }
}

/// The first line of `bytes` (1-based in the main file, `0` elsewhere) whose consumed shapes do not
/// hold. Every complete line was already read as a JSON object by `records`. Line 1 (the title
/// slot) is ignored; line 2 is the header, whose only consumed field is `parentSession`, absent,
/// null or a string; every later line is a record.
fn check_file_shapes(bytes: &[u8], main: bool) -> Result<(), MalformedAt> {
    for (index, line) in complete_lines(bytes).into_iter().enumerate() {
        let record: Value = serde_json::from_slice(line).map_err(|_| MalformedAt(0))?;
        let holds = match index {
            0 => true,
            1 => absent_or(record.get("parentSession"), Value::is_string),
            _ => consumed_shapes_hold(&record),
        };
        if !holds {
            return Err(MalformedAt(if main { index as u64 + 1 } else { 0 }));
        }
    }
    Ok(())
}

/// The running tally of one pass over a Session's own records, in the design's order.
struct Pass {
    turns: Result<u64, &'static str>,
    tools: BTreeSet<String>,
    tool_gap: bool,
    // A `message` record naming no message or no role: it cannot be classified, so no own-scope
    // fact can say it was not a prompt, a tool call, a request or a result.
    unclassified: bool,
    sums: Sums,
    latest_completed: Option<(u64, (String, String))>,
    invalid: bool,
    model: Option<(String, String)>,
}

impl Pass {
    fn new() -> Self {
        Self {
            turns: Ok(0),
            tools: BTreeSet::new(),
            tool_gap: false,
            unclassified: false,
            sums: Sums::new(),
            latest_completed: None,
            invalid: false,
            model: None,
        }
    }

    /// One record; `in_main` for the main file's, `mine` when it is not the ancestor's copy.
    fn record(&mut self, in_main: bool, mine: bool, text: &str, record: &Value) {
        match record.get("type").and_then(Value::as_str).unwrap_or("") {
            "message" => self.message(in_main, mine, text, &record["message"]),
            "model_usage" if mine => self.sums.add_usage(text, record.get("usage")),
            "compaction" if in_main => self.invalid = true,
            "model_change" if in_main => {
                if let (Some((_, (p, m))), Some(to)) = (
                    self.latest_completed.as_ref(),
                    record.get("model").and_then(Value::as_str),
                ) && to != format!("{p}/{m}")
                    && unpinned(to) != format!("{p}/{m}")
                {
                    self.invalid = true;
                }
            }
            _ => {}
        }
    }

    fn message(&mut self, in_main: bool, mine: bool, text: &str, message: &Value) {
        let role = message.get("role").and_then(Value::as_str);
        if mine && role.is_none() {
            self.unclassified = true;
        }
        match role.unwrap_or("") {
            "user" if in_main && mine => match message.get("attribution") {
                Some(Value::String(a)) if a == "user" => self.turns = self.turns.map(|n| n + 1),
                Some(Value::String(a)) if a == "agent" => {}
                _ => self.turns = Err(UNSUPPORTED),
            },
            "assistant" => {
                if in_main {
                    self.request(message);
                }
                if mine {
                    self.own_assistant(text, message);
                }
            }
            _ => {}
        }
    }

    /// The main file's latest request: its model, and the context when it completed.
    fn request(&mut self, message: &Value) {
        let provider = message.get("provider").and_then(Value::as_str);
        let name = message.get("model").and_then(Value::as_str);
        self.model = provider
            .zip(name)
            .map(|(p, m)| (p.to_owned(), m.to_owned()));
        let completed = matches!(
            message.get("stopReason").and_then(Value::as_str),
            Some("stop" | "toolUse" | "length")
        );
        if completed {
            let usage = &message["usage"];
            let sum = ["input", "cacheRead", "cacheWrite"]
                .iter()
                .map(|k| usage.get(*k).and_then(Value::as_u64))
                .try_fold(0_u64, |acc, n| acc.checked_add(n?));
            self.latest_completed = sum.zip(self.model.clone());
            self.invalid = sum.is_none();
        }
    }

    fn own_assistant(&mut self, text: &str, message: &Value) {
        // No `content` at all: whether it called a tool is not recorded.
        if message.get("content").is_none_or(Value::is_null) {
            self.tool_gap = true;
        }
        if let Some(blocks) = message.get("content").and_then(Value::as_array) {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("toolCall") {
                    match block.get("id").and_then(Value::as_str) {
                        Some(id) => {
                            self.tools.insert(id.to_owned());
                        }
                        None => self.tool_gap = true,
                    }
                }
            }
        }
        self.sums.add_usage(text, message.get("usage"));
    }

    /// The facts, with `ownership` the reason the Session's own scope is undecided, if it is.
    fn expected(
        self,
        lines: u64,
        bytes: u64,
        ownership: Option<&'static str>,
        timing: TimingWant,
    ) -> Expected {
        let count = |r: Result<u64, &'static str>| match r {
            Ok(n) => Count::Known(n),
            Err(w) => Count::Unknown(w),
        };
        let owned_unknown = ownership.map(Count::Unknown);
        let blanked = self.unclassified.then_some(Count::Unknown(NOT_RECORDED));
        let pick =
            |r: Result<u64, &'static str>| owned_unknown.or(blanked).unwrap_or_else(|| count(r));
        Expected {
            lines,
            bytes,
            turns: pick(self.turns),
            tool_calls: pick(if self.tool_gap {
                Err(NOT_RECORDED)
            } else {
                Ok(self.tools.len() as u64)
            }),
            input: pick(self.sums.tokens[0]),
            output: pick(self.sums.tokens[1]),
            cache_read: pick(self.sums.tokens[2]),
            cache_write: pick(self.sums.tokens[3]),
            cost: match (ownership, self.sums.cost) {
                (Some(w), _) | (None, Err(w)) => Amount::Unknown(w),
                (None, Ok(_)) if self.unclassified => Amount::Unknown(NOT_RECORDED),
                (None, Ok(sum)) => Amount::Exact(sum),
            },
            context: match self.latest_completed {
                Some((sum, _)) if !self.invalid => Count::Known(sum),
                _ => Count::Unknown(NOT_RECORDED),
            },
            model: self.model,
            timing: if ownership.is_some() || self.unclassified {
                TimingWant {
                    model: StatWant::Unknown,
                    tool: StatWant::Unknown,
                }
            } else {
                timing
            },
            ownership,
        }
    }
}

/// `to` without omp's upstream routing pin (`openrouter/z-ai/glm-4.7@cerebras` →
/// `openrouter/z-ai/glm-4.7`; a `:suffix` after the pin stays on the base), or `to` itself when
/// what follows its last `@` is no routing slug (omp's `splitUpstreamRouting`).
fn unpinned(to: &str) -> String {
    let Some(at) = to.rfind('@').filter(|at| *at > 0) else {
        return to.to_owned();
    };
    let after = &to[at + 1..];
    let colon = after.find(':').unwrap_or(after.len());
    let slug = &after[..colon];
    let segment_ok = |segment: &str| {
        let bytes = segment.as_bytes();
        !bytes.is_empty()
            && bytes[0] != b'-'
            && bytes[bytes.len() - 1] != b'-'
            && bytes
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
    };
    if slug.split('/').all(segment_ok) {
        format!("{}{}", &to[..at], &after[colon..])
    } else {
        to.to_owned()
    }
}

/// The identities the ancestor's files hold, and why ownership cannot be decided, if it cannot.
fn ownership_of(
    ancestor: &Ancestor<'_>,
    own_records: &[&(String, Value)],
) -> (BTreeSet<String>, Option<&'static str>) {
    let (shared, ownership) = match ancestor {
        Ancestor::None => (BTreeSet::new(), None),
        Ancestor::Files(files) => match ancestor_keys(files) {
            Ok(keys) => (keys, None),
            Err(reason) => (BTreeSet::new(), Some(reason)),
        },
        Ancestor::Gone | Ancestor::Outside => (BTreeSet::new(), Some(NOT_RECORDED)),
        Ancestor::Unreadable => (BTreeSet::new(), Some(UNREADABLE)),
    };
    // A counted record with no identity cannot be told from a copy in a Session with an ancestor.
    let poor = matches!(ancestor, Ancestor::Files(_))
        && own_records
            .iter()
            .any(|(_, record)| carries_facts(record) && key(record).is_none());
    (shared, ownership.or(poor.then_some(NOT_RECORDED)))
}

/// The facts ADR-0049 derives from one Session's sources.
///
/// # Errors
///
/// The first complete line that is not a JSON object, or a duplicate identity with other bytes.
pub fn expect(sources: &Sources<'_>) -> Result<Expected, MalformedAt> {
    let main = records(sources.main, true)?;
    let subagent_records = sources
        .subagents
        .iter()
        .map(|bytes| records(bytes, false))
        .collect::<Result<Vec<_>, _>>()?;
    check_file_shapes(sources.main, true)?;
    for bytes in &sources.subagents {
        check_file_shapes(bytes, false)?;
    }
    let lines = complete_lines(sources.main);
    let bytes: u64 = lines.iter().map(|l| l.len() as u64 + 1).sum();

    let every: Vec<&(String, Value)> = main
        .iter()
        .chain(subagent_records.iter().flatten())
        .collect();
    let (shared, ownership) = ownership_of(&sources.ancestor, &every);
    let own = |record: &Value| key(record).is_none_or(|k| !shared.contains(&k));

    let mut pass = Pass::new();
    for (index, (text, record)) in every.into_iter().enumerate() {
        pass.record(index < main.len(), own(record), text, record);
    }
    let files: Vec<&[(String, Value)]> = std::iter::once(main.as_slice())
        .chain(subagent_records.iter().map(Vec::as_slice))
        .collect();
    let timing = timing_of(&files, &own);
    Ok(pass.expected(lines.len() as u64, bytes, ownership, timing))
}

/// One stat component as the oracle states it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stat {
    /// The union of the intervals, milliseconds.
    pub wall: f64,
    /// The sum of the intervals, milliseconds.
    pub busy: f64,
    /// `exact`, `estimated` or `partial`.
    pub quality: &'static str,
}

/// What the oracle says of one stat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StatWant {
    /// A value.
    Value(Stat),
    /// Nothing usable: unknown.
    Unknown,
    /// A shape the oracle does not derive (a background job, an advisor result, a result with no
    /// start): the desk's native D4 pins it through the binary (`timing_doctor.rs`).
    Undefined,
}

/// The request and tool stats the oracle derives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimingWant {
    /// Rule Mm.
    pub model: StatWant,
    /// Rule Mu.
    pub tool: StatWant,
}

/// An ISO-8601 `…Z` stamp in epoch milliseconds.
fn iso_ms(text: &str) -> Option<f64> {
    let (date, time) = text.strip_suffix('Z')?.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let seconds: f64 = t.next()?.parse().ok()?;
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let seconds_of_day = u32::try_from(days * 86_400 + hour * 3_600 + minute * 60).ok()?;
    Some((f64::from(seconds_of_day) + seconds) * 1000.0)
}

/// A set of intervals as the design's quality table reads it.
fn stat_of(intervals: &[(f64, f64)], lost: bool, estimated: bool) -> StatWant {
    if intervals.is_empty() {
        return if lost {
            StatWant::Unknown
        } else {
            StatWant::Value(Stat {
                wall: 0.0,
                busy: 0.0,
                quality: "exact",
            })
        };
    }
    let busy = intervals.iter().map(|(s, e)| e - s).sum();
    let mut sorted = intervals.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut wall = 0.0;
    let mut reach = f64::MIN;
    for (start, end) in sorted {
        let from = start.max(reach);
        if end > from {
            wall += end - from;
        }
        reach = reach.max(end);
    }
    StatWant::Value(Stat {
        wall,
        busy,
        quality: if lost {
            "partial"
        } else if estimated {
            "estimated"
        } else {
            "exact"
        },
    })
}

/// Rules Mm and Mu (ADR-0049), from the rules' text alone, over every file's own records
/// (a fork's copies are the ancestor's: `own`). Rule Mm: each own assistant message with a
/// `timestamp` (I) and a `duration` is `[I, I + duration]`; an aborted one with no duration and a
/// `completedAt` after I is `[I, completedAt]` (estimated); any other assistant without a
/// duration is lost. Rule Mu: a `tool_execution_start` (`data.toolCallId`, `data.startedAt`)
/// matched to the `toolResult` with that id in the same file, ending at the result's `timestamp`;
/// `ask`, `wait` and `task` are out; a start with no result is lost. Background jobs, results with
/// no start (advisor, older omp) and registrations are not derived here (`Undefined`).
fn timing_of(files: &[&[(String, Value)]], own: &dyn Fn(&Value) -> bool) -> TimingWant {
    let mut requests: Vec<(f64, f64)> = Vec::new();
    let (mut model_lost, mut model_estimated) = (false, false);
    let mut tools: Vec<(f64, f64)> = Vec::new();
    let mut tool_lost = false;
    let mut tool_undefined = false;
    for file in files {
        let mut starts: BTreeMap<String, (f64, String)> = BTreeMap::new();
        let mut results: BTreeMap<String, (f64, String)> = BTreeMap::new();
        for (_, record) in *file {
            if !own(record) {
                continue;
            }
            let message = &record["message"];
            match record.get("type").and_then(Value::as_str) {
                Some("custom") if record["customType"] == "tool_execution_start" => {
                    let data = &record["data"];
                    if let (Some(id), Some(at)) = (
                        data["toolCallId"].as_str(),
                        data["startedAt"].as_str().and_then(iso_ms),
                    ) {
                        starts.insert(
                            id.to_owned(),
                            (at, data["toolName"].as_str().unwrap_or("").to_owned()),
                        );
                    }
                }
                Some("custom") if record["customType"] == "async-result" => {
                    tool_undefined = true;
                }
                Some("message") => match message["role"].as_str() {
                    Some("assistant") => {
                        let at = message["timestamp"].as_f64();
                        match (at, message["duration"].as_f64()) {
                            (Some(at), Some(duration)) => requests.push((at, at + duration)),
                            (Some(at), None)
                                if message["stopReason"] == "aborted"
                                    && message["completedAt"].as_f64().is_some_and(|c| c > at) =>
                            {
                                requests.push((at, message["completedAt"].as_f64().unwrap_or(at)));
                                model_estimated = true;
                            }
                            _ => model_lost = true,
                        }
                    }
                    Some("toolResult") => {
                        if message["details"]["async"]["jobId"].is_string() {
                            tool_undefined = true;
                        }
                        if let (Some(id), Some(at)) = (
                            message["toolCallId"].as_str(),
                            message["timestamp"].as_f64(),
                        ) {
                            results.insert(
                                id.to_owned(),
                                (at, message["toolName"].as_str().unwrap_or("").to_owned()),
                            );
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        let out = |name: &str| matches!(name, "ask" | "wait" | "task");
        for (id, (start, name)) in &starts {
            if out(name) {
                continue;
            }
            match results.get(id) {
                Some((end, _)) => tools.push((*start, *end)),
                None => tool_lost = true,
            }
        }
        if results
            .iter()
            .any(|(id, (_, name))| !starts.contains_key(id) && !out(name))
        {
            tool_undefined = true;
        }
    }
    TimingWant {
        model: stat_of(&requests, model_lost, model_estimated),
        tool: if tool_undefined {
            StatWant::Undefined
        } else {
            stat_of(&tools, tool_lost, false)
        },
    }
}
