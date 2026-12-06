//! An independent complete-file oracle for the Claude Code ledger (Arc 20 slice 1, ADR-0049).
//! Shared by `tests/claude_ledger.rs` and, through `#[path]`, by the e2e verifier
//! `crates/agentlemancer-e2e/tests/claude_ledger_journey.rs`.
//!
//! **Independent on purpose**: it shares no code with the reader under test. It parses the whole
//! byte string at once with `serde_json::Value`, applies ADR-0049's rules in the most direct
//! way, and carries its own copy of the price table's rows spelled from the design, not
//! from `agentlemancer_agents::prices`. A reader that disagrees with it is wrong, or the design is.
//!
//! **Rule Op** — every counted number and every identity the facts
//! are built from is read by one rule, never defaulted to zero or dropped:
//!
//! 1. absent or `null` → *absent*: the fact it feeds reads `not recorded`;
//! 2. present but not a JSON number (a counted field) or not a string (an identity) → the whole
//!    reading is `Malformed { line }` (`MalformedAt`);
//! 3. a number `serde_json` cannot read as an unsigned 64-bit integer (negative, fractional,
//!    beyond `u64::MAX`) → *refused*: the fact it feeds reads `malformed record`;
//! 4. otherwise the value; sums are checked and an overflow is *refused* too.
//!
//! `malformed record` outranks `not recorded` when one total has both. A recorded `0` stays `0`.
//!
//! **Rule St** — every container a fact is read through is checked
//! where it is entered, so a missing or malformed structure never becomes a zero:
//!
//! 1. a record's `type`: absent or `null` → not a recognised record; a non-string → `Malformed`;
//! 2. a user or assistant record's `message`: absent or `null` → the facts it would feed are
//!    `not recorded` (every usage-derived fact and the tool calls for an assistant record; the turn
//!    for an unmarked user record); a non-object → `Malformed`;
//! 3. `origin` (object or absent), `origin.kind` and `promptSource` (strings or absent), `content`
//!    (string or array of objects), a block's `type` (string or absent): another JSON type →
//!    `Malformed`; an `origin` object with no `kind`, an unmarked user record with no `content`
//!    and a block with no `type` → the turn is `not recorded`;
//! 4. an assistant `message.model` absent or `null` → the request's usage is **kept** (it is
//!    attributed by `message.id`, not by the model) and only its cost and the model fact are
//!    `not recorded`; a non-string → `Malformed`.
//!
//! **Subagent ownership across the checkpoint** — a subagent
//! message is owned by *every fragment* of its id: covered only when its **latest** fragment is
//! before the checkpoint, tail only when its **earliest** is after the main transcript resumed,
//! anything else (a fragment on each side, an unstamped fragment) is unattributed.
//!
//! **Rule Mk (D18)** — the complete marker set (`isSidechain`, `isMeta`,
//! `isCompactSummary`, `isApiErrorMessage`), `type` and `sessionId` of **every** record, of the main
//! transcript and of each subagent's, whatever its type, owner or class, is read with no
//! short-circuit before the record's owner, class or request-ness is decided; any wrong JSON type
//! among them is `Malformed`. (The first oracle evaluated `a || b || c` over the markers and
//! returned early for API errors, synthetic and foreign records: an `isMeta: 7` assistant counted as
//! a request.)
//!
//! **Exact decimals (D19)**: money and time are `Dec`, this file's own exact decimal (shortest
//! round-trip text of the recorded `f64`, read as digits; `units < 2^128`, `scale <= 38`), so a
//! native `0.37903409999999993` stays that, `3435` stays `3435`, and a positive `1e-10` is never
//! zero. Nothing here rounds.

#![expect(
    dead_code,
    clippy::too_many_lines,
    clippy::struct_excessive_bools,
    reason = "each including suite uses a subset; the oracle restates each rule as one function, and a record's markers are independent flags"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

/// The design's fixed reason words the oracle names.
pub const NOT_RECORDED: &str = "not recorded";
/// A recorded number the reader refuses (negative, fractional, too large, overflowing).
pub const MALFORMED: &str = "malformed record";
/// No evidenced rate.
pub const PRICE_UNAVAILABLE: &str = "price unavailable";
/// A prompt-like record with no marker the reader knows.
pub const UNSUPPORTED: &str = "unsupported format";
/// An ancestor transcript that could not be read whole (Rule Fk).
pub const UNREADABLE: &str = "unreadable source";

/// An exact non-negative decimal of the oracle's own: `units × 10^-scale`, canonical (no trailing
/// zero in the fraction), `units < 2^128`, `scale <= 38`. Shares no code with
/// `agentlemancer_core::ledger::Decimal`; the two agree on `text()` and on checked addition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dec {
    units: u128,
    scale: u32,
}

impl Dec {
    fn canonical(mut units: u128, mut scale: u32) -> Option<Self> {
        while scale > 0 && units.is_multiple_of(10) {
            units /= 10;
            scale -= 1;
        }
        (scale <= 38).then_some(Self { units, scale })
    }

    /// The recorded `f64`'s shortest round-trip text (`{}` prints no exponent) read as digits;
    /// `None` for a negative or non-finite value, more than 128 bits, or more than 38 places.
    #[must_use]
    pub fn from_f64(value: f64) -> Option<Self> {
        if !value.is_finite() || value < 0.0 {
            return None;
        }
        let value = if value == 0.0 { 0.0 } else { value };
        let text = format!("{value}");
        let (whole, frac) = text.split_once('.').unwrap_or((text.as_str(), ""));
        let units: u128 = format!("{whole}{frac}").parse().ok()?;
        Self::canonical(units, u32::try_from(frac.len()).ok()?)
    }

    /// `nanos` nano-USD.
    #[must_use]
    pub fn from_nanos(nanos: u128) -> Option<Self> {
        Self::canonical(nanos, 9)
    }

    /// A whole number.
    #[must_use]
    pub fn whole(n: u64) -> Self {
        Self {
            units: u128::from(n),
            scale: 0,
        }
    }

    /// Exact, checked: both scales are aligned to the larger one; `None` past 128 bits.
    #[must_use]
    pub fn plus(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let up = |d: Self| -> Option<u128> {
            d.units.checked_mul(10_u128.checked_pow(scale - d.scale)?)
        };
        Self::canonical(up(self)?.checked_add(up(other)?)?, scale)
    }

    /// Whether it is zero.
    #[must_use]
    pub fn is_zero(self) -> bool {
        self.units == 0
    }

    /// The exact trimmed text: `2`, `0.0000000001`, `67.77601639999995`, `0`.
    #[must_use]
    pub fn text(self) -> String {
        if self.scale == 0 {
            return self.units.to_string();
        }
        let width = self.scale as usize + 1;
        let digits = format!("{:0>width$}", self.units);
        let (whole, frac) = digits.split_at(digits.len() - self.scale as usize);
        format!("{whole}.{frac}")
    }
}

/// One amount of money or time: a value, or the reason it is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    /// Known, exactly as recorded.
    Known(Dec),
    /// Unknown, with the design's reason words.
    Unknown(&'static str),
}

/// One counted fact: a value, or the reason it is unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// Known (a recorded zero is `Known(0)`).
    Known(u64),
    /// Unknown, with the design's reason words.
    Unknown(&'static str),
}

/// One counted operand under Rule Op.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operand {
    Value(u64),
    Absent,
    Refused,
}

/// A counted field of `object`: `Err(())` is a wrong JSON type (the whole line is malformed).
fn operand(object: &Value, key: &str) -> Result<Operand, ()> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(Operand::Absent),
        Some(Value::Number(n)) => Ok(n.as_u64().map_or(Operand::Refused, Operand::Value)),
        Some(_) => Err(()),
    }
}

/// The same, for a record the reader reads leniently (a checkpoint's `modelUsage`): a wrong type
/// is a refused number there, not a malformed line.
fn lenient(object: &Value, key: &str) -> Operand {
    operand(object, key).unwrap_or(Operand::Refused)
}

/// An identity field: `Ok(None)` absent, `Err(())` wrong type.
fn identity(object: &Value, key: &str) -> Result<Option<String>, ()> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(()),
    }
}

/// A boolean marker: absent means false (Claude Code omits `isMeta` natively), a wrong type is a
/// malformed line.
fn flag(object: &Value, key: &str) -> Result<bool, ()> {
    match object.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(()),
    }
}

/// The complete marker set of one record, validated whole (Rule Mk): the four booleans, and — read
/// in the same breath so no arm can skip them — `type` and `sessionId`.
#[derive(Debug, Clone, Copy)]
struct Markers {
    sidechain: bool,
    meta: bool,
    compact_summary: bool,
    api_error: bool,
}

/// Rule Mk. `Err(())`: any marker, `type` or `sessionId` of the wrong JSON type.
fn markers(record: &Value) -> Result<Markers, ()> {
    let sidechain = flag(record, "isSidechain")?;
    let meta = flag(record, "isMeta")?;
    let compact_summary = flag(record, "isCompactSummary")?;
    let api_error = flag(record, "isApiErrorMessage")?;
    match record.get("type") {
        None | Some(Value::Null | Value::String(_)) => {}
        Some(_) => return Err(()),
    }
    identity(record, "sessionId")?;
    Ok(Markers {
        sidechain,
        meta,
        compact_summary,
        api_error,
    })
}

/// A checked running total with the reasons it may be unknown.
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

    fn count(self) -> Count {
        if self.refused {
            Count::Unknown(MALFORMED)
        } else if self.absent {
            Count::Unknown(NOT_RECORDED)
        } else {
            Count::Known(self.total)
        }
    }
}

/// One main-transcript assistant message: its model (`None` when not recorded), its usage (`None`
/// when the record recorded none), its first and its last line.
struct Message {
    model: Option<String>,
    usage: Option<Value>,
    first: u64,
    last: u64,
}

/// One subagent message: the last fragment's parts and the extremes of every fragment's stamp.
struct SubMessage {
    model: Option<String>,
    usage: Option<Value>,
    earliest: Option<i128>,
    latest: Option<i128>,
    unstamped: bool,
}

/// Whose spend a subagent transcript's message is, relative to the last checkpoint.
enum Attribution {
    /// Written before the main transcript's last timestamped record before the checkpoint.
    Covered,
    /// Written after the main transcript resumed past the checkpoint, or there is none.
    Tail,
    /// Neither provably: the cost after the checkpoint is unknown.
    Unattributed,
}

/// One token total in the design's order: uncached input, output, cache read, cache write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    /// `input_tokens` (uncached input).
    pub input: Count,
    /// `output_tokens`.
    pub output: Count,
    /// `cache_read_input_tokens`.
    pub cache_read: Count,
    /// `cache_creation_input_tokens`.
    pub cache_write: Count,
}

/// What the design says the cost of a reading is.
#[derive(Debug, Clone, PartialEq)]
pub enum Cost {
    /// The checkpoint's own `totalCostUSD`, nothing after it: exact, as recorded.
    Exact {
        /// The recorded number's exact decimal.
        raw: Dec,
    },
    /// Priced usage (with or without a checkpoint before it): estimated, an exact decimal sum.
    Estimated {
        /// Checkpoint (if any) plus the priced tail.
        usd: Dec,
    },
    /// Unknown, with the design's reason words.
    Unknown(&'static str),
}

/// The last proved-or-not checkpoint.
#[derive(Debug, Clone, PartialEq)]
pub struct Checkpoint {
    /// 1-based line.
    pub line: u64,
    /// `totalCostUSD` as recorded (`None` when refused).
    pub cost: Option<Dec>,
    /// `totalAPIDuration` as recorded (`None` when refused).
    pub api: Option<Dec>,
    /// `totalToolDuration` as recorded (`None` when refused).
    pub tool: Option<Dec>,
    /// Whether the checkpoint's boundary rule holds.
    pub proved: bool,
    /// Whether the checkpoint may be the model's busy: [`Checkpoint::proved`] less its two
    /// cost-only clauses (a known model cost, usage objects).
    pub time_proved: bool,
    /// A fork's checkpoint (Rule Fk): the ancestor's total plus the fork's, never its own spend.
    pub inherited: bool,
}

/// Every fact the design derives from one Session's sources.
#[derive(Debug, Clone, PartialEq)]
pub struct Expected {
    /// Complete lines of the main transcript (the partial suffix excluded).
    pub lines: u64,
    /// Bytes of the main transcript's complete lines.
    pub bytes: u64,
    /// Human prompts.
    pub turns: Count,
    /// Distinct `tool_use` ids, main and subagent transcripts.
    pub tool_calls: Count,
    /// Token totals, each unknown independently (`not recorded`/`malformed record`).
    pub tokens: Totals,
    /// Whether the totals are an estimate (a subagent message contributed to the tail).
    pub tokens_estimated: bool,
    /// Reasoning (`thinking_tokens`).
    pub reasoning: Count,
    /// The cost.
    pub cost: Cost,
    /// The last own `cost-state`, if any.
    pub checkpoint: Option<Checkpoint>,
    /// The latest completed request's input + cache read + cache write.
    pub context_used: Count,
    /// The latest completed request's model.
    pub model: Option<String>,
    /// Exact model time as recorded, only for a proved checkpoint with nothing after it.
    pub model_time: Amount,
    /// Exact tool time as recorded, likewise.
    pub tool_time: Amount,
    /// The turn wall of Rules Cs and Ta ([`rule_ta`]); `None` where the design leaves it undefined.
    pub turn_wall: Option<TurnWall>,
    /// Why the own-scope facts are unknown for want of an ownership decision (Rule Fk), if they are.
    pub ownership: Option<&'static str>,
}

/// A record the oracle could not parse: the reader must answer `Malformed { line }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MalformedAt(pub u64);

/// One subagent transcript, as bytes. (Coverage is decided by each message's own timestamp; no
/// meta file is read.)
pub struct Subagent<'a> {
    /// The transcript.
    pub jsonl: &'a [u8],
}

/// The design's price rows (ADR-0049), in nano-USD per token, spelled here independently.
struct Row {
    input: Option<u64>,
    output: Option<u64>,
    cache_read: Option<u64>,
    write_5m: Option<u64>,
    write_1h: Option<u64>,
    web_search_per_request: Option<u64>,
}

fn row(model: &str) -> Option<Row> {
    match model {
        "claude-sonnet-5" => Some(Row {
            input: Some(2_000),
            output: Some(10_000),
            cache_read: Some(200),
            write_5m: Some(2_500),
            write_1h: Some(4_000),
            web_search_per_request: None,
        }),
        "claude-haiku-4-5-20251001" => Some(Row {
            input: Some(1_000),
            output: Some(5_000),
            cache_read: None,
            write_5m: None,
            write_1h: None,
            web_search_per_request: Some(10_000_000),
        }),
        _ => None,
    }
}

/// One usage's four counted operands, wrong types refused as `Err(())`.
fn usage_operands(usage: &Value) -> Result<[Operand; 4], ()> {
    Ok([
        operand(usage, "input_tokens")?,
        operand(usage, "output_tokens")?,
        operand(usage, "cache_read_input_tokens")?,
        operand(usage, "cache_creation_input_tokens")?,
    ])
}

/// The reasoning operand of one usage: `output_tokens_details.thinking_tokens`.
fn thinking_operand(usage: &Value) -> Result<Operand, ()> {
    match usage.get("output_tokens_details") {
        None | Some(Value::Null) => Ok(Operand::Absent),
        Some(details @ Value::Object(_)) => operand(details, "thinking_tokens"),
        Some(_) => Err(()),
    }
}

/// The price of one message in nano-USD, or why it has none: the operands' own reasons
/// first (`malformed record` before `not recorded`), then `price unavailable`.
fn price(model: Option<&str>, usage: Option<&Value>) -> Result<u64, &'static str> {
    let usage = usage.ok_or(NOT_RECORDED)?;
    let ops = usage_operands(usage).map_err(|()| MALFORMED)?;
    if ops.contains(&Operand::Refused) {
        return Err(MALFORMED);
    }
    if ops.contains(&Operand::Absent) {
        return Err(NOT_RECORDED);
    }
    let [
        Operand::Value(input),
        Operand::Value(output),
        Operand::Value(cache_read),
        Operand::Value(cache_write),
    ] = ops
    else {
        return Err(NOT_RECORDED);
    };
    let row = row(model.ok_or(NOT_RECORDED)?).ok_or(PRICE_UNAVAILABLE)?;
    let standard = |key: &str| match usage.get(key) {
        None | Some(Value::Null) => true,
        Some(value) => value.as_str() == Some("standard"),
    };
    if !standard("service_tier") || !standard("speed") {
        return Err(PRICE_UNAVAILABLE);
    }
    let (mut w5, mut w1) = (0, 0);
    if cache_write > 0 {
        let split = usage.get("cache_creation").ok_or(PRICE_UNAVAILABLE)?;
        let (Ok(Operand::Value(a)), Ok(Operand::Value(b))) = (
            operand(split, "ephemeral_5m_input_tokens"),
            operand(split, "ephemeral_1h_input_tokens"),
        ) else {
            return Err(PRICE_UNAVAILABLE);
        };
        if a.checked_add(b) != Some(cache_write) {
            return Err(PRICE_UNAVAILABLE);
        }
        (w5, w1) = (a, b);
    }
    let mut nanos = 0_u64;
    for (count, rate) in [
        (input, row.input),
        (output, row.output),
        (cache_read, row.cache_read),
        (w5, row.write_5m),
        (w1, row.write_1h),
    ] {
        if count > 0 {
            let part = count
                .checked_mul(rate.ok_or(PRICE_UNAVAILABLE)?)
                .ok_or(MALFORMED)?;
            nanos = nanos.checked_add(part).ok_or(MALFORMED)?;
        }
    }
    // `server_tool_use` absent: the native older shape (C1 lines 499-500 and 1144-1145, C7a) —
    // no server tool was used. Present, its counters must be recorded numbers.
    match usage.get("server_tool_use") {
        None | Some(Value::Null) => {}
        Some(server @ Value::Object(_)) => {
            let (Ok(Operand::Value(searches)), Ok(Operand::Value(fetches))) = (
                operand(server, "web_search_requests"),
                operand(server, "web_fetch_requests"),
            ) else {
                return Err(PRICE_UNAVAILABLE);
            };
            if fetches > 0 {
                return Err(PRICE_UNAVAILABLE);
            }
            if searches > 0 {
                let part = searches
                    .checked_mul(row.web_search_per_request.ok_or(PRICE_UNAVAILABLE)?)
                    .ok_or(MALFORMED)?;
                nanos = nanos.checked_add(part).ok_or(MALFORMED)?;
            }
        }
        Some(_) => return Err(PRICE_UNAVAILABLE),
    }
    Ok(nanos)
}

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
    /// A structure the classification needs is not recorded (Rule St 2, 3).
    Missing,
}

/// Turns (ADR-0049) and Rule St. `Err(())`: a marker or a container of the wrong JSON type.
fn classify(record: &Value, mk: Markers) -> Result<TurnClass, ()> {
    // The markers were validated whole by `markers` (Rule Mk) before this is called.
    if mk.sidechain || mk.meta || mk.compact_summary {
        return Ok(TurnClass::NotATurn);
    }
    match record.get("origin") {
        None | Some(Value::Null) => {}
        Some(Value::Object(origin)) => match origin.get("kind") {
            Some(Value::String(kind)) => {
                return Ok(if kind == "human" {
                    TurnClass::Turn
                } else {
                    TurnClass::NotATurn
                });
            }
            None | Some(Value::Null) => return Ok(TurnClass::Missing),
            Some(_) => return Err(()),
        },
        Some(_) => return Err(()),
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
        Some(_) => return Err(()),
    }
    let message = match record.get("message") {
        None | Some(Value::Null) => return Ok(TurnClass::Missing),
        Some(message @ Value::Object(_)) => message,
        Some(_) => return Err(()),
    };
    let text = match message.get("content") {
        None | Some(Value::Null) => return Ok(TurnClass::Missing),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => {
            let mut types: Vec<Option<&str>> = Vec::new();
            let mut text = String::new();
            for block in blocks {
                if !block.is_object() {
                    return Err(());
                }
                let kind = match block.get("type") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(kind)) => Some(kind.as_str()),
                    Some(_) => return Err(()),
                };
                if kind == Some("text") {
                    match block.get("text") {
                        None | Some(Value::Null) => {}
                        Some(Value::String(piece)) => text.push_str(piece),
                        Some(_) => return Err(()),
                    }
                }
                types.push(kind);
            }
            if types.iter().any(Option::is_none) {
                return Ok(TurnClass::Missing);
            }
            if types.iter().all(|kind| *kind == Some("tool_result")) {
                return Ok(TurnClass::NotATurn);
            }
            text
        }
        Some(_) => return Err(()),
    };
    Ok(
        if text.starts_with('/') || NOT_TURNS.iter().any(|prefix| text.starts_with(prefix)) {
            TurnClass::NotATurn
        } else {
            TurnClass::Unmarked
        },
    )
}

/// The complete lines of `bytes` (a trailing unterminated segment is not a line yet).
fn complete_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let mut lines: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    lines.pop();
    lines
}

fn parse(bytes: &[u8]) -> Result<Vec<Value>, MalformedAt> {
    complete_lines(bytes)
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_slice::<Value>(line)
                .ok()
                .filter(Value::is_object)
                .ok_or(MalformedAt(index as u64 + 1))
        })
        .collect()
}

/// Days from 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `YYYY-MM-DDTHH:MM:SS[.f{1,9}]Z` as nanoseconds since the epoch; anything else is `None`.
#[must_use]
pub fn parse_stamp(text: &str) -> Option<i128> {
    let b = text.as_bytes();
    if b.len() < 20 || !text.ends_with('Z') || !text.is_ascii() {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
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
    match &text[19..text.len() - 1] {
        "" => {}
        fraction => {
            let digits = fraction.strip_prefix('.')?;
            if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|c| c.is_ascii_digit())
            {
                return None;
            }
            let value: i128 = digits.parse().ok()?;
            nanos = value * 10_i128.pow(u32::try_from(9 - digits.len()).ok()?);
        }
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

/// The `sessionId` ownership of `record` against `stem`: `Ok(Some(true))` own, `Ok(Some(false))`
/// another Session's, `Ok(None)` absent (unattributable), `Err(())` a wrong type.
fn owner(record: &Value, stem: &str) -> Result<Option<bool>, ()> {
    Ok(identity(record, "sessionId")?.map(|id| id == stem))
}

/// What one assistant record says about usage under Rule Op and Rule St.
enum Request {
    /// No model of its own, `<synthetic>`, or an API error: not a request record.
    Ignored,
    /// No `message` at all: whether it was a request is not recorded.
    Missing,
    Found(Candidate),
}

struct Candidate {
    id: Option<String>,
    /// `None`: the model is not recorded (the usage still counts).
    model: Option<String>,
    usage: Option<Value>,
    sidechain: bool,
}

fn candidate(record: &Value, mk: Markers) -> Result<Request, ()> {
    if mk.api_error {
        return Ok(Request::Ignored);
    }
    let message = match record.get("message") {
        None | Some(Value::Null) => return Ok(Request::Missing),
        Some(message @ Value::Object(_)) => message,
        Some(_) => return Err(()),
    };
    let model = match message.get("model") {
        None | Some(Value::Null) => None,
        Some(Value::String(model)) if model == "<synthetic>" => return Ok(Request::Ignored),
        Some(Value::String(model)) => Some(model.clone()),
        Some(_) => return Err(()),
    };
    let usage = match message.get("usage") {
        None | Some(Value::Null) => None,
        Some(usage @ Value::Object(_)) => {
            usage_operands(usage)?;
            thinking_operand(usage)?;
            Some(usage.clone())
        }
        Some(_) => return Err(()),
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
    /// The structure that holds them is not recorded (no `message`, no `content`, a block with no
    /// `type`): the tool calls are `not recorded`.
    Missing,
}

fn tool_uses(record: &Value) -> Result<Tools, ()> {
    let message = match record.get("message") {
        None | Some(Value::Null) => return Ok(Tools::Missing),
        Some(message @ Value::Object(_)) => message,
        Some(_) => return Err(()),
    };
    match message.get("content") {
        None | Some(Value::Null) => Ok(Tools::Missing),
        Some(Value::String(_)) => Ok(Tools::Ids(Vec::new())),
        Some(Value::Array(blocks)) => {
            let (mut ids, mut gap) = (Vec::new(), false);
            for block in blocks {
                if !block.is_object() {
                    return Err(());
                }
                match block.get("type") {
                    None | Some(Value::Null) => gap = true,
                    Some(Value::String(kind)) if kind == "tool_use" => {
                        ids.push(identity(block, "id")?);
                    }
                    Some(Value::String(_)) => {}
                    Some(_) => return Err(()),
                }
            }
            Ok(if gap { Tools::Missing } else { Tools::Ids(ids) })
        }
        Some(_) => Err(()),
    }
}

/// What Rule Fk (ADR-0049) decided about a Session's ancestry.
struct Fork {
    /// A candidate ancestor was read (or could not be): every `cost-state` is inherited.
    active: bool,
    /// The ancestor's record uuids.
    shared: BTreeSet<String>,
    /// Why ownership is undecidable, in the design's reason words.
    miss: Option<&'static str>,
}

impl Fork {
    fn none() -> Self {
        Self {
            active: false,
            shared: BTreeSet::new(),
            miss: None,
        }
    }
}

/// A Session another transcript names in its `session_id`, as the test laid it out.
pub struct Named<'a> {
    /// The named Session id.
    pub id: &'a str,
    /// Its transcript's bytes; `None` when it has no file (nothing then proves its records are not
    /// copies: every own-scope fact is unknown).
    pub jsonl: Option<&'a [u8]>,
}

/// The record uuids of a whole transcript, `None` when a line cannot be read as a record.
fn uuid_set(bytes: &[u8]) -> Option<BTreeSet<String>> {
    let mut set = BTreeSet::new();
    for line in complete_lines(bytes) {
        let value: Value = serde_json::from_slice(line).ok()?;
        if !value.is_object() {
            return None;
        }
        match value.get("uuid") {
            None | Some(Value::Null) => {}
            Some(Value::String(uuid)) => {
                set.insert(uuid.clone());
            }
            Some(_) => return None,
        }
    }
    Some(set)
}

/// The facts ADR-0049 and its Rule Fk derive from a Session whose first
/// `LINEAGE_CANDIDATE_RECORDS` (32) records may name other Sessions in `session_id`: a named Session
/// whose transcript holds this one's first uuid-bearing record is its ancestor, and every record
/// whose uuid that transcript holds is the ancestor's work, never this Session's. A named Session
/// with no file, one that cannot be read, and two ancestors each leave every own-scope fact unknown
/// (an absent transcript proves nothing about the records that name it).
///
/// # Errors
///
/// As [`expect`].
pub fn expect_with_candidates(
    main: &[u8],
    stem: &str,
    subagents: &[Subagent<'_>],
    candidates: &[Named<'_>],
) -> Result<Expected, MalformedAt> {
    let records = parse(main)?;
    let named: BTreeSet<&str> = records
        .iter()
        .take(32)
        .filter_map(|r| r.get("session_id").and_then(Value::as_str))
        .filter(|named| *named != stem)
        .collect();
    let first = records
        .iter()
        .find_map(|r| r.get("uuid").and_then(Value::as_str));
    let mut ancestors: Vec<BTreeSet<String>> = Vec::new();
    let mut unreadable = false;
    let mut gone = false;
    for id in named {
        let Some(bytes) = candidates.iter().find(|c| c.id == id).and_then(|c| c.jsonl) else {
            gone = true;
            continue;
        };
        match uuid_set(bytes) {
            Some(set) if first.is_some_and(|f| set.contains(f)) => ancestors.push(set),
            Some(_) => {}
            None => unreadable = true,
        }
    }
    let fork = if unreadable {
        Fork {
            active: true,
            shared: BTreeSet::new(),
            miss: Some(UNREADABLE),
        }
    } else if gone || ancestors.len() > 1 {
        Fork {
            active: true,
            shared: BTreeSet::new(),
            miss: Some(NOT_RECORDED),
        }
    } else if let Some(shared) = ancestors.pop() {
        Fork {
            active: true,
            shared,
            miss: None,
        }
    } else {
        Fork::none()
    };
    expect_inner(main, stem, subagents, &fork)
}

/// The Session ids `main` (Session `stem`) names in `session_id` within its first 32 records — the
/// candidates Rule Fk reads. Test worlds lay a [`survivor`] for each (or deliberately none).
///
/// # Errors
///
/// As [`expect`].
pub fn named_ids(main: &[u8], stem: &str) -> Result<Vec<String>, MalformedAt> {
    let records = parse(main)?;
    let named: BTreeSet<String> = records
        .iter()
        .take(32)
        .filter_map(|r| r.get("session_id").and_then(Value::as_str))
        .filter(|named| *named != stem)
        .map(str::to_owned)
        .collect();
    Ok(named.into_iter().collect())
}

/// A transcript of Session `id` that survives and shares no record with anyone: one `user` record
/// whose uuid is `survivor-<id>`. A named Session laid as this one is present and unrelated, so
/// the Sessions that name it read as the slice-1 rule reads them. It carries a `cwd`, the one
/// field the Catalog requires of a transcript's head (`claude_code.rs`): without it the Catalog
/// skips the file and raises a standing notice in the cockpit.
pub fn survivor(id: &str) -> Vec<u8> {
    format!(
        "{{\"type\":\"user\",\"uuid\":\"survivor-{id}\",\"sessionId\":\"{id}\",\"cwd\":\"/survivors\",\"message\":{{\"role\":\"user\",\"content\":\"survivor\"}}}}\n"
    )
    .into_bytes()
}

/// The facts ADR-0049 derives from `main` (Session `stem`) and its `subagents`, every record
/// the Session's own — the slice-1 rule. Right only for a transcript that names no other Session in
/// its first 32 records or whose every named Session is present and shares none of its records
/// ([`survivor`] lays such a one); the negative control of A3 when a named Session does share them.
/// A verifier of a capture supplies the named Sessions' bytes to [`expect_with_candidates`] instead.
///
/// # Errors
///
/// The first complete line of `main` or of a subagent transcript that is not a JSON object, or
/// that carries a counted field or an identity of the wrong JSON type (subagent lines are
/// numbered as the reader numbers them: `line` counts the main file only, so a malformed
/// subagent line reports line 0).
pub fn expect(
    main: &[u8],
    stem: &str,
    subagents: &[Subagent<'_>],
) -> Result<Expected, MalformedAt> {
    expect_inner(main, stem, subagents, &Fork::none())
}

fn expect_inner(
    main: &[u8],
    stem: &str,
    subagents: &[Subagent<'_>],
    fork: &Fork,
) -> Result<Expected, MalformedAt> {
    let records = parse(main)?;
    let lines = records.len() as u64;
    let bytes: u64 = complete_lines(main)
        .iter()
        .map(|l| l.len() as u64 + 1)
        .sum();

    let mut turns: BTreeSet<String> = BTreeSet::new();
    let mut turn_uuid_missing = false;
    let mut turn_gap = false;
    let mut unmarked = false;
    let mut ownerless = false;
    let mut tools: BTreeSet<String> = BTreeSet::new();
    let mut tool_id_missing = false;
    let mut tools_gap = false;
    let mut usage_gap = false;
    let mut messages: BTreeMap<String, Message> = BTreeMap::new();
    let mut identityless_usage = false;
    let mut checkpoints: Vec<(u64, Value)> = Vec::new();
    let mut compact: Option<u64> = None;
    // The latest non-sidechain request record: (line, model, usage).
    let mut latest: Option<(u64, Option<String>, Option<Value>)> = None;
    // (line, timestamp) of every own main record that has one.
    let mut stamps: Vec<(u64, i128)> = Vec::new();
    // Rule Fk: inherited checkpoints, message ids seen on each side, a counted record with no uuid.
    let mut inherited: Vec<(u64, Value)> = Vec::new();
    let mut own_ids: BTreeSet<String> = BTreeSet::new();
    let mut copied_ids: BTreeSet<String> = BTreeSet::new();
    let mut no_identity = false;

    for (index, record) in records.iter().enumerate() {
        let line = index as u64 + 1;
        let bad = |()| MalformedAt(line);
        let kind = match record.get("type") {
            None | Some(Value::Null) => "",
            Some(Value::String(kind)) => kind.as_str(),
            Some(_) => return Err(MalformedAt(line)),
        };
        let mk = markers(record).map_err(bad)?;
        let owned = owner(record, stem).map_err(bad)?;
        let uuid = record.get("uuid").and_then(Value::as_str);
        let copied = uuid.is_some_and(|u| fork.shared.contains(u));
        let counted_without_uuid = fork.active && uuid.is_none();
        if owned == Some(true)
            && let Some(at) = stamp_of(record)
        {
            stamps.push((line, at));
        }
        match kind {
            "user" | "assistant" if owned.is_none() => ownerless = true,
            "user" if owned == Some(true) => match classify(record, mk).map_err(bad)? {
                TurnClass::Turn => {
                    if let Some(uuid) = identity(record, "uuid").map_err(bad)? {
                        if !copied {
                            turns.insert(uuid);
                        }
                    } else {
                        turn_uuid_missing = true;
                        no_identity |= counted_without_uuid;
                    }
                }
                TurnClass::NotATurn => {}
                TurnClass::Unmarked => unmarked = true,
                TurnClass::Missing => turn_gap = true,
            },
            "assistant" if owned == Some(true) => {
                let api_error = mk.api_error;
                no_identity |= counted_without_uuid;
                match tool_uses(record).map_err(bad)? {
                    Tools::Ids(ids) => {
                        for id in ids {
                            match id {
                                Some(id) => {
                                    if !copied {
                                        tools.insert(id);
                                    }
                                }
                                None => tool_id_missing = true,
                            }
                        }
                    }
                    Tools::Missing => tools_gap |= !api_error,
                }
                let found = match candidate(record, mk).map_err(bad)? {
                    Request::Ignored => continue,
                    Request::Missing => {
                        usage_gap = true;
                        continue;
                    }
                    Request::Found(found) => found,
                };
                match found.id {
                    None => identityless_usage = true,
                    Some(id) if copied => {
                        copied_ids.insert(id);
                    }
                    Some(id) => {
                        own_ids.insert(id.clone());
                        messages
                            .entry(id)
                            .and_modify(|entry| {
                                entry.model.clone_from(&found.model);
                                entry.usage.clone_from(&found.usage);
                                entry.last = line;
                            })
                            .or_insert(Message {
                                model: found.model.clone(),
                                usage: found.usage.clone(),
                                first: line,
                                last: line,
                            });
                    }
                }
                if !found.sidechain {
                    latest = Some((line, found.model, found.usage));
                }
            }
            "cost-state" if owned == Some(true) => {
                if fork.active {
                    inherited.push((line, record.clone()));
                } else {
                    checkpoints.push((line, record.clone()));
                }
            }
            "system" if owned == Some(true) => {
                match record.get("subtype").and_then(Value::as_str) {
                    Some("compact_boundary") => compact = Some(line),
                    Some("turn_duration") => {
                        // Rule Op still refuses a wrong-typed `durationMs`; Rule Ta reads the rest.
                        operand(record, "durationMs").map_err(bad)?;
                        no_identity |= counted_without_uuid;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    let checkpoint_line = checkpoints.last().map(|(line, _)| *line);
    // The main transcript's own timestamps around the checkpoint (subagent coverage).
    let before_checkpoint = checkpoint_line
        .and_then(|k| stamps.iter().rev().find(|(line, _)| *line < k))
        .map(|(_, at)| *at);
    let after_checkpoint = checkpoint_line
        .and_then(|k| stamps.iter().find(|(line, _)| *line > k))
        .map(|(_, at)| *at);

    // Subagent transcripts: tool calls always; usage by attribution.
    let mut sub_messages: Vec<(String, SubMessage, Attribution)> = Vec::new();
    for sub in subagents {
        let sub_records = parse(sub.jsonl).map_err(|_| MalformedAt(0))?;
        let mut seen: BTreeMap<String, SubMessage> = BTreeMap::new();
        for record in &sub_records {
            let bad = |()| MalformedAt(0);
            let mk = markers(record).map_err(bad)?;
            let owned = owner(record, stem).map_err(bad)?;
            let kind = match record.get("type") {
                None | Some(Value::Null) => "",
                Some(Value::String(kind)) => kind.as_str(),
                Some(_) => return Err(MalformedAt(0)),
            };
            if kind != "assistant" {
                continue;
            }
            if owned.is_none() {
                ownerless = true;
                continue;
            }
            if owned != Some(true) {
                continue;
            }
            let api_error = mk.api_error;
            match tool_uses(record).map_err(bad)? {
                Tools::Ids(ids) => {
                    for id in ids {
                        match id {
                            Some(id) => {
                                tools.insert(id);
                            }
                            None => tool_id_missing = true,
                        }
                    }
                }
                Tools::Missing => tools_gap |= !api_error,
            }
            let found = match candidate(record, mk).map_err(bad)? {
                Request::Ignored => continue,
                Request::Missing => {
                    usage_gap = true;
                    continue;
                }
                Request::Found(found) => found,
            };
            match found.id {
                None => identityless_usage = true,
                Some(id) => {
                    let entry = seen.entry(id).or_insert(SubMessage {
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
        }
        for (id, message) in seen {
            let attribution = match checkpoint_line {
                None => Attribution::Tail,
                Some(_) => match (
                    message.unstamped,
                    message.earliest,
                    message.latest,
                    before_checkpoint,
                    after_checkpoint,
                ) {
                    (false, _, Some(latest), Some(before), _) if latest < before => {
                        Attribution::Covered
                    }
                    (false, Some(earliest), _, _, Some(after)) if earliest > after => {
                        Attribution::Tail
                    }
                    _ => Attribution::Unattributed,
                },
            };
            sub_messages.push((id, message, attribution));
        }
    }

    let checkpoint = checkpoints.last().map(|(line, record)| {
        let same_start = record.get("startTime").is_some_and(Value::is_number)
            && checkpoints
                .iter()
                .all(|(_, other)| other.get("startTime") == record.get("startTime"));
        let known_model_cost = record
            .get("hasUnknownModelCost")
            .and_then(Value::as_bool)
            .is_some_and(|unknown| !unknown);
        let straddles = messages.values().any(|m| m.first < *line && m.last > *line);
        let number = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0)
        };
        let numbers_ok = number("totalCostUSD").is_some()
            && number("totalAPIDuration").is_some()
            && number("totalToolDuration").is_some();
        let usage_ok = record
            .get("modelUsage")
            .and_then(Value::as_object)
            .is_some_and(|usage| usage.values().all(Value::is_object));
        Checkpoint {
            line: *line,
            cost: number("totalCostUSD").and_then(Dec::from_f64),
            api: number("totalAPIDuration").and_then(Dec::from_f64),
            tool: number("totalToolDuration").and_then(Dec::from_f64),
            proved: same_start && known_model_cost && !straddles && numbers_ok && usage_ok,
            // The clock's proof needs less than the cost's (Rule Cm as built against D1:
            // LOCAL has no price, yet D1's checkpoint is the exact busy 178,445): own, numeric
            // equal start times, numbers, no straddling message.
            time_proved: same_start && !straddles && numbers_ok,
            inherited: false,
        }
    });
    let checkpoint_record = checkpoints.last().map(|(_, record)| record);

    // The tail: main messages first seen after the checkpoint (or all, with none), then the
    // subagent messages attributed to it.
    let main_ids: BTreeSet<&String> = messages.keys().collect();
    let mut tail: Vec<(Option<&str>, Option<&Value>)> = messages
        .values()
        .filter(|m| checkpoint.as_ref().is_none_or(|c| m.first > c.line))
        .map(|m| (m.model.as_deref(), m.usage.as_ref()))
        .collect();
    let mut from_subagents = false;
    let mut unattributed = false;
    let mut counted_sub: BTreeSet<&String> = BTreeSet::new();
    for (id, message, attribution) in &sub_messages {
        if main_ids.contains(id) || !counted_sub.insert(id) {
            continue;
        }
        match attribution {
            Attribution::Covered => {}
            Attribution::Tail => {
                from_subagents = true;
                tail.push((message.model.as_deref(), message.usage.as_ref()));
            }
            Attribution::Unattributed => unattributed = true,
        }
    }

    let unknown_tokens = |reason| Totals {
        input: Count::Unknown(reason),
        output: Count::Unknown(reason),
        cache_read: Count::Unknown(reason),
        cache_write: Count::Unknown(reason),
    };
    let proved = checkpoint.as_ref().map(|c| c.proved);
    let unrecorded = ownerless || identityless_usage || usage_gap;
    let (tokens, reasoning, cost) =
        if proved == Some(false) || (proved == Some(true) && unattributed) || unrecorded {
            (
                unknown_tokens(NOT_RECORDED),
                Count::Unknown(NOT_RECORDED),
                Cost::Unknown(NOT_RECORDED),
            )
        } else {
            let mut sums = [Sum::default(); 4];
            let mut reasoning = Sum::default();
            if proved == Some(true)
                && let Some(usage) = checkpoint_record
                    .and_then(|r| r.get("modelUsage"))
                    .and_then(Value::as_object)
            {
                for per_model in usage.values() {
                    for (sum, key) in sums.iter_mut().zip([
                        "inputTokens",
                        "outputTokens",
                        "cacheReadInputTokens",
                        "cacheCreationInputTokens",
                    ]) {
                        sum.add(lenient(per_model, key));
                    }
                    reasoning.add(lenient(per_model, "thinkingTokens"));
                }
            }
            for (_, usage) in &tail {
                match usage {
                    None => {
                        for sum in &mut sums {
                            sum.mark_absent();
                        }
                        reasoning.mark_absent();
                    }
                    Some(usage) => {
                        let ops = usage_operands(usage).unwrap_or([Operand::Refused; 4]);
                        for (sum, op) in sums.iter_mut().zip(ops) {
                            sum.add(op);
                        }
                        reasoning.add(thinking_operand(usage).unwrap_or(Operand::Refused));
                    }
                }
            }
            let mut priced = Ok(0_u64);
            let mut worst = |reason: &'static str| {
                let rank = |r: &str| match r {
                    MALFORMED => 3,
                    NOT_RECORDED => 2,
                    _ => 1,
                };
                priced = match priced {
                    Err(held) if rank(held) >= rank(reason) => Err(held),
                    _ => Err(reason),
                };
            };
            let mut total = Some(0_u128);
            for (model, usage) in &tail {
                match price(*model, *usage) {
                    Ok(each) => total = total.and_then(|t| t.checked_add(u128::from(each))),
                    Err(reason) => worst(reason),
                }
            }
            let cost = match (priced, total, checkpoint.as_ref()) {
                (Err(reason), _, _) => Cost::Unknown(reason),
                (Ok(_), None, _) => Cost::Unknown(MALFORMED),
                (Ok(_), Some(_), Some(c)) if tail.is_empty() => match c.cost {
                    Some(raw) => Cost::Exact { raw },
                    None => Cost::Unknown(MALFORMED),
                },
                (Ok(_), Some(tail_nanos), Some(c)) => c
                    .cost
                    .zip(Dec::from_nanos(tail_nanos))
                    .and_then(|(held, tail)| held.plus(tail))
                    .map_or(Cost::Unknown(MALFORMED), |usd| Cost::Estimated { usd }),
                (Ok(_), Some(tail_nanos), None) => Dec::from_nanos(tail_nanos)
                    .map_or(Cost::Unknown(MALFORMED), |usd| Cost::Estimated { usd }),
            };
            (
                Totals {
                    input: sums[0].count(),
                    output: sums[1].count(),
                    cache_read: sums[2].count(),
                    cache_write: sums[3].count(),
                },
                reasoning.count(),
                cost,
            )
        };

    let (context_used, model) = match &latest {
        Some((line, model, usage)) if compact.is_none_or(|c| *line > c) => {
            let used = match usage {
                None => Count::Unknown(NOT_RECORDED),
                Some(usage) => {
                    let ops = usage_operands(usage).unwrap_or([Operand::Refused; 4]);
                    let mut sum = Sum::default();
                    sum.add(ops[0]);
                    sum.add(ops[2]);
                    sum.add(ops[3]);
                    sum.count()
                }
            };
            (used, model.clone())
        }
        _ => (Count::Unknown(NOT_RECORDED), None),
    };

    let exact_times = checkpoint
        .as_ref()
        .filter(|c| c.time_proved && tail.is_empty() && !unattributed && !unrecorded);
    let time = |pick: fn(&Checkpoint) -> Option<Dec>| match exact_times {
        Some(c) => pick(c).map_or(Amount::Unknown(MALFORMED), Amount::Known),
        None => Amount::Unknown(NOT_RECORDED),
    };

    let mut expected = Expected {
        lines,
        bytes,
        turns: if unmarked {
            Count::Unknown(UNSUPPORTED)
        } else if turn_uuid_missing || turn_gap || ownerless {
            Count::Unknown(NOT_RECORDED)
        } else {
            Count::Known(turns.len() as u64)
        },
        tool_calls: if tool_id_missing || tools_gap || ownerless {
            Count::Unknown(NOT_RECORDED)
        } else {
            Count::Known(tools.len() as u64)
        },
        tokens,
        tokens_estimated: from_subagents,
        reasoning,
        cost,
        checkpoint: checkpoint.clone(),
        context_used,
        model,
        model_time: time(|c| c.api),
        tool_time: time(|c| c.tool),
        turn_wall: rule_ta(&records, stem, &fork.shared),
        ownership: None,
    };
    // Rule Fk: a fork's checkpoint is the ancestor's total plus its own, never its own spend.
    if let Some((line, record)) = inherited.last() {
        let number = |key: &str| {
            record
                .get(key)
                .and_then(Value::as_f64)
                .filter(|n| n.is_finite() && *n >= 0.0)
                .and_then(Dec::from_f64)
        };
        expected.checkpoint = Some(Checkpoint {
            line: *line,
            cost: number("totalCostUSD"),
            api: number("totalAPIDuration"),
            tool: number("totalToolDuration"),
            proved: false,
            time_proved: false,
            inherited: true,
        });
    }
    let ambiguous = own_ids.intersection(&copied_ids).next().is_some();
    let miss = fork
        .miss
        .or(ambiguous.then_some(NOT_RECORDED))
        .or(no_identity.then_some(NOT_RECORDED));
    if let Some(reason) = miss {
        expected.turns = Count::Unknown(reason);
        expected.tool_calls = Count::Unknown(reason);
        expected.tokens = Totals {
            input: Count::Unknown(reason),
            output: Count::Unknown(reason),
            cache_read: Count::Unknown(reason),
            cache_write: Count::Unknown(reason),
        };
        expected.tokens_estimated = false;
        expected.reasoning = Count::Unknown(reason);
        expected.cost = Cost::Unknown(reason);
        expected.model_time = Amount::Unknown(NOT_RECORDED);
        expected.tool_time = Amount::Unknown(NOT_RECORDED);
        expected.turn_wall = None;
        expected.ownership = Some(reason);
    }
    Ok(expected)
}

/// How certain the turn wall is (Rule Ta 6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WallQuality {
    /// Every turn ended on a native record.
    Exact,
    /// At least one turn ended on its last record (held, aborted or interrupted).
    Estimated,
    /// A record was unclassified or a turn was lost.
    Partial,
}

/// The union of the turns' `[start, end]`, in nanoseconds, with its quality.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnWall {
    /// The union, nanoseconds.
    pub nanos: i128,
    /// How certain it is.
    pub quality: WallQuality,
}

impl TurnWall {
    /// The wall as decimal milliseconds, trailing zeros trimmed (`Span::text`'s spelling).
    pub fn millis_text(self) -> String {
        let whole = self.nanos / 1_000_000;
        let rest = self.nanos % 1_000_000;
        if rest == 0 {
            whole.to_string()
        } else {
            let fraction = format!("{rest:06}");
            format!("{whole}.{}", fraction.trim_end_matches('0'))
        }
    }
}

/// One record of the main transcript as Rules Cs and Ta read it.
enum Ev {
    Dequeue(i128),
    /// A start record (its stamp, whether the ancestor wrote it).
    Start(i128, bool),
    /// A record that can be a turn's last: an assistant record, a tool result, a stop-hook summary.
    Activity(i128),
    Summary,
    /// A `system/turn_duration` record (`copied`: not this Session's own writing).
    Turn {
        at: Option<i128>,
        duration: Operand,
        copied: bool,
        after_summary: bool,
    },
}

/// One turn of Rule Cs.
struct OTurn {
    start: i128,
    /// The other stamp of a dequeue grouped with its user record.
    alt: Option<i128>,
    /// Index of its first event.
    first: usize,
    copied: bool,
    /// The stamp of the last ordinary record that closed it.
    ordinary: Option<i128>,
    /// That record's implied start `stamp − durationMs` (the timer's own lead).
    lead: Option<i128>,
    /// The stamp of a deferral aggregate that closes it when no ordinary record does.
    aggregate: Option<i128>,
}

/// Rules Cs and Ta (ADR-0049), written from the rules' text and the committed bytes with
/// nothing of the reader in common: the turn wall (the union of every own turn's `[start, end]`)
/// and its quality. `None` where the design leaves it undefined — a refused `durationMs`, or no
/// own turn at all. A fork's copies (`copied`, by uuid) are turns of the ancestor: they are
/// candidates and can be `K`, but they are never in the wall and never classified. Sidechain
/// records of the main file are neither starts nor ends (design: "`isSidechain` records are never
/// starts"). The bound B = 100 ms (D5 O10, D1 O8).
pub fn rule_ta(records: &[Value], stem: &str, copied: &BTreeSet<String>) -> Option<TurnWall> {
    const B: i128 = 100 * 1_000_000;
    let is_tool_result = |record: &Value| {
        record["message"]["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "tool_result"))
    };
    let teammate = |record: &Value| match &record["message"]["content"] {
        Value::String(text) => text.contains("<teammate-message"),
        Value::Array(blocks) => blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .any(|text| text.contains("<teammate-message")),
        _ => false,
    };
    let mut events: Vec<Ev> = Vec::new();
    let mut previous_summary = false;
    for record in records {
        let kind = record.get("type").and_then(Value::as_str).unwrap_or("");
        if kind == "file-history-snapshot" {
            continue;
        }
        let after_summary = std::mem::take(&mut previous_summary);
        // A user or assistant record no `sessionId` attributes: whose turn it is cannot be told
        // (the same record makes `turns` unknown), so the wall is unknown.
        if matches!(kind, "user" | "assistant") && matches!(owner(record, stem), Ok(None)) {
            return None;
        }
        if matches!(owner(record, stem), Ok(Some(false))) {
            continue;
        }
        let stamp = stamp_of(record);
        let is_copied = record
            .get("uuid")
            .and_then(Value::as_str)
            .is_some_and(|u| copied.contains(u));
        let Ok(mk) = markers(record) else { continue };
        match kind {
            "queue-operation" => {
                if record.get("operation").and_then(Value::as_str) == Some("dequeue")
                    && let Some(at) = stamp
                {
                    events.push(Ev::Dequeue(at));
                }
            }
            "user" => {
                let Some(at) = stamp else { continue };
                if mk.sidechain {
                    continue;
                }
                let origin = record.get("turnOrigin").and_then(Value::as_str);
                let prompt = record
                    .get("promptId")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty());
                let classified = matches!(classify(record, mk), Ok(TurnClass::Turn));
                let human = classified || origin == Some("human");
                let segment = prompt
                    && match origin {
                        Some(origin) => origin != "human",
                        None => !mk.meta && !is_tool_result(record) && teammate(record),
                    };
                if human || segment {
                    events.push(Ev::Start(at, is_copied));
                } else if is_tool_result(record) {
                    events.push(Ev::Activity(at));
                }
            }
            "assistant" => {
                if !mk.sidechain
                    && let Some(at) = stamp
                {
                    events.push(Ev::Activity(at));
                }
            }
            "system" => match record.get("subtype").and_then(Value::as_str) {
                Some("stop_hook_summary") => {
                    previous_summary = true;
                    events.push(Ev::Summary);
                    if let Some(at) = stamp {
                        events.push(Ev::Activity(at));
                    }
                }
                Some("turn_duration") => events.push(Ev::Turn {
                    at: stamp,
                    duration: operand(record, "durationMs").unwrap_or(Operand::Refused),
                    copied: is_copied || owner(record, stem) != Ok(Some(true)),
                    after_summary,
                }),
                _ => {}
            },
            _ => {}
        }
    }

    // Rule Cs: a dequeue grouped with the start record that follows it.
    let mut turns: Vec<OTurn> = Vec::new();
    let mut dequeued: Option<(usize, i128)> = None;
    let lone = |turns: &mut Vec<OTurn>, first: usize, at: i128| {
        turns.push(OTurn {
            start: at,
            alt: None,
            first,
            copied: false,
            ordinary: None,
            lead: None,
            aggregate: None,
        });
    };
    for (index, event) in events.iter().enumerate() {
        match event {
            Ev::Dequeue(at) => {
                if let Some((first, held)) = dequeued.replace((index, *at)) {
                    lone(&mut turns, first, held);
                }
            }
            Ev::Start(at, is_copied) => {
                let (first, start, alt) = match dequeued.take() {
                    Some((first, d)) => (first, d.min(*at), Some(d.max(*at))),
                    None => (index, *at, None),
                };
                turns.push(OTurn {
                    start,
                    alt,
                    first,
                    copied: *is_copied,
                    ordinary: None,
                    lead: None,
                    aggregate: None,
                });
            }
            _ => {}
        }
    }
    if let Some((first, held)) = dequeued {
        lone(&mut turns, first, held);
    }

    // Rule Ta over every own `turn_duration` record.
    let mut partial = false;
    for (index, event) in events.iter().enumerate() {
        let Ev::Turn {
            at,
            duration,
            copied: not_own,
            after_summary,
        } = event
        else {
            continue;
        };
        if *not_own {
            continue;
        }
        let d = match duration {
            Operand::Value(ms) => i128::from(*ms) * 1_000_000,
            Operand::Refused => return None,
            Operand::Absent => {
                partial = true;
                continue;
            }
        };
        let Some(s) = *at else {
            partial = true;
            continue;
        };
        let implied = s - d;
        // 1. K: the last turn begun before this record whose start is not after its stamp.
        let k = turns.iter().rposition(|t| t.first < index && t.start <= s);
        // 2. outside: a stop-hook summary since K's first record, and none right before R.
        let outside = k.is_some_and(|k| {
            events[turns[k].first..index]
                .iter()
                .any(|e| matches!(e, Ev::Summary))
                && !after_summary
        });
        // 3. ordinary.
        if let Some(k) = k
            && !outside
            && implied >= turns[k].start - B
        {
            turns[k].lead = Some(implied);
            turns[k].ordinary = Some(s);
            continue;
        }
        // 4. reach back.
        let pool = match k {
            Some(k) if !outside => &turns[..k],
            _ => &turns[..],
        };
        let near = |stamp: i128| (stamp - implied).abs() <= B;
        let candidates = pool
            .iter()
            .filter(|t| near(t.start) || t.alt.is_some_and(near))
            .count();
        if candidates != 1 {
            partial = true;
            continue;
        }
        if let Some(k) = k
            && !outside
            && turns[k].ordinary.is_none()
        {
            turns[k].aggregate = Some(s);
        }
    }

    // 5 and 6: the ends, then the union.
    let mut estimated = false;
    let mut intervals: Vec<(i128, i128)> = Vec::new();
    for (index, turn) in turns.iter().enumerate() {
        if turn.copied {
            continue;
        }
        let end = if let Some(s) = turn.ordinary.or(turn.aggregate) {
            s
        } else {
            let next = turns.get(index + 1).map(|n| n.start);
            let last = events[turn.first..]
                .iter()
                .filter_map(|e| match e {
                    Ev::Activity(at) if *at >= turn.start && next.is_none_or(|n| *at < n) => {
                        Some(*at)
                    }
                    _ => None,
                })
                .max();
            let Some(end) = last else {
                partial = true;
                continue;
            };
            estimated = true;
            end
        };
        // An ordinary record's own lead: start = min(start(K), implied) of the record that closes it.
        let start = turn.lead.map_or(turn.start, |lead| turn.start.min(lead));
        intervals.push((start, end));
    }
    if intervals.is_empty() {
        // No own turn and nothing lost is a known zero; lost evidence with nothing usable is
        // unknown (`not recorded`), the design's "nothing usable".
        return (!partial).then_some(TurnWall {
            nanos: 0,
            quality: WallQuality::Exact,
        });
    }
    intervals.sort_unstable();
    let mut nanos = 0;
    let mut reach = intervals[0].0;
    for (start, end) in intervals {
        let from = start.max(reach);
        if end > from {
            nanos += end - from;
        }
        reach = reach.max(end);
    }
    let quality = if partial {
        WallQuality::Partial
    } else if estimated {
        WallQuality::Estimated
    } else {
        WallQuality::Exact
    };
    Some(TurnWall { nanos, quality })
}
