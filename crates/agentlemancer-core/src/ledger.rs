//! The session ledger (ADR-0049): a Session's turns, tokens, cost, tool calls, model and timing,
//! read from the Harness's own files, each fact with its quality, source and coverage.
//!
//! Pure: no I/O, time as data ([`ElapsedMillis`]). A ledger is never an input to `reconcile`,
//! `plan` or `events_fold`: it cannot change a state, Done, attendance, liveness or a lineage.
//! The [`LedgerBook`] is the shell's memory-only store of readings, drawn by the info overlay and
//! `gentle doctor`; [`LedgerSchedule`] decides which read comes next; [`words`] is the one
//! implementation of every ledger word.
//!
//! Money and time are exact decimals ([`Decimal`], [`Usd`], [`Span`]): nothing in the data path
//! rounds, and a positive native value is represented or refused, never turned into zero.

use std::collections::BTreeMap;

use crate::domain::CardId;
use crate::ports::LedgerReadError;
use crate::tick_schedule::ElapsedMillis;

mod schedule;
pub mod timing;
pub mod words;
pub use timing::TimingEvidence;

pub use schedule::{
    Heard, LaneCommand, LaneStep, LedgerDemand, LedgerSchedule, LedgerTarget, REFRESH_MIN,
    StepOutcome,
};

/// Claude's context window, ASSUMED for every Claude model (I9): Claude Code records no window,
/// and only a status-line command could learn it. Results can be off; Claude Code is the ground
/// truth.
pub const CLAUDE_ASSUMED_WINDOW: Tokens = Tokens::new(1_000_000);

/// The note `I` and doctor print beside Claude's context (Q27): the window is an
/// assumption, not a measurement. Claude Code is the ground truth.
pub const CLAUDE_WINDOW_NOTE: &str = "assumed 1,000,000-token window; Claude Code is ground truth";

/// A count of tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Tokens(u64);

impl Tokens {
    /// No tokens.
    pub const ZERO: Self = Self(0);

    /// Wraps a count.
    #[must_use]
    pub const fn new(count: u64) -> Self {
        Self(count)
    }

    /// The count.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The sum, `None` on overflow.
    #[must_use]
    pub const fn checked_add(self, other: Self) -> Option<Self> {
        match self.0.checked_add(other.0) {
            Some(sum) => Some(Self(sum)),
            None => None,
        }
    }

    /// The difference, `None` when `other` is larger.
    #[must_use]
    pub const fn checked_sub(self, other: Self) -> Option<Self> {
        match self.0.checked_sub(other.0) {
            Some(difference) => Some(Self(difference)),
            None => None,
        }
    }
}

/// The most decimal places a [`Decimal`] holds.
const MAX_SCALE: u8 = 38;

/// A non-negative decimal held **exactly**: `units × 10^-scale`, `units < 2^128`, `scale <= 38`,
/// canonical (no trailing zero digit in the fraction), so `==` is numeric equality.
///
/// Money and time are the only native non-integers (Claude Code's `totalCostUSD`,
/// `totalAPIDuration`, `totalToolDuration`); every other number is a `u64` count. Nothing in the
/// data path rounds: rounding exists only in [`words`], beside the raw text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    units: u128,
    scale: u8,
}

impl Decimal {
    /// Zero.
    pub const ZERO: Self = Self { units: 0, scale: 0 };

    /// A whole number.
    #[must_use]
    pub const fn from_u64(whole: u64) -> Self {
        Self {
            units: whole as u128,
            scale: 0,
        }
    }

    /// `units × 10^-scale`, exact and canonical; `None` when `scale` is beyond 38 places. How an
    /// epoch-nanosecond stamp becomes exact milliseconds (`from_scaled(ns, 6)`).
    #[must_use]
    pub fn from_scaled(units: u128, scale: u32) -> Option<Self> {
        Self::canonical(units, scale)
    }

    /// `units × 10^-scale`, canonical; `None` when `scale` is beyond 38 places.
    fn canonical(mut units: u128, mut scale: u32) -> Option<Self> {
        while scale > 0 && units.is_multiple_of(10) {
            units /= 10;
            scale -= 1;
        }
        let scale = u8::try_from(scale).ok().filter(|s| *s <= MAX_SCALE)?;
        Some(Self { units, scale })
    }

    /// The shortest decimal text that round-trips the recorded `f64` (`format!("{value}")`: Rust
    /// prints no exponent), read as exact digits: `0.37903409999999993` is exactly that, never
    /// `0.3790341`; `1e-10` is `0.0000000001`. `-0.0` is zero.
    ///
    /// # Errors
    ///
    /// A non-finite value (`NotFinite`), a negative one (`Negative`), and any value whose digits
    /// need more than 128 bits or more than 38 decimal places (`Overflow`). A positive input
    /// never yields zero: it is represented or refused.
    pub fn from_native(value: f64) -> Result<Self, FactError> {
        if !value.is_finite() {
            return Err(FactError::NotFinite);
        }
        if value < 0.0 {
            return Err(FactError::Negative);
        }
        if value == 0.0 {
            return Ok(Self::ZERO);
        }
        let text = format!("{value}");
        let (whole, fraction) = text.split_once('.').unwrap_or((text.as_str(), ""));
        if fraction.len() > usize::from(MAX_SCALE) {
            return Err(FactError::Overflow);
        }
        let units: u128 = format!("{whole}{fraction}")
            .parse()
            .map_err(|_| FactError::Overflow)?;
        let scale = u32::try_from(fraction.len()).map_err(|_| FactError::Overflow)?;
        Self::canonical(units, scale).ok_or(FactError::Overflow)
    }

    /// A JSON number's own text (`12`, `0.1234567890123456789`, `1.5e3`) as exact digits, never
    /// through a binary float: `0.1234567890123456789` is exactly that. `-0` is zero.
    ///
    /// # Errors
    ///
    /// Text that is not a JSON number, or whose digits need more than 128 bits or more than 38
    /// decimal places (`Overflow`; a positive token is represented or refused, never zero), and a
    /// negative one (`Negative`).
    pub fn from_token(text: &str) -> Result<Self, FactError> {
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((mantissa, exponent)) => (
                mantissa,
                exponent
                    .strip_prefix('+')
                    .unwrap_or(exponent)
                    .parse::<i32>()
                    .map_err(|_| FactError::Overflow)?,
            ),
            None => (unsigned, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits_only = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
        if whole.is_empty()
            || !digits_only(whole)
            || !digits_only(fraction)
            || (mantissa.contains('.') && fraction.is_empty())
        {
            return Err(FactError::Overflow);
        }
        let fraction = fraction.trim_end_matches('0');
        let digits = format!("{whole}{fraction}");
        let digits = digits.trim_start_matches('0');
        let units: u128 = if digits.is_empty() {
            0
        } else {
            digits.parse().map_err(|_| FactError::Overflow)?
        };
        if units == 0 {
            return Ok(Self::ZERO);
        }
        if negative {
            return Err(FactError::Negative);
        }
        let scale = i64::try_from(fraction.len())
            .map_err(|_| FactError::Overflow)?
            .checked_sub(i64::from(exponent))
            .ok_or(FactError::Overflow)?;
        if scale > 0 {
            let scale = u32::try_from(scale).map_err(|_| FactError::Overflow)?;
            return Self::canonical(units, scale).ok_or(FactError::Overflow);
        }
        let shift = u32::try_from(-scale).map_err(|_| FactError::Overflow)?;
        let units = 10_u128
            .checked_pow(shift)
            .and_then(|power| units.checked_mul(power))
            .ok_or(FactError::Overflow)?;
        Ok(Self { units, scale: 0 })
    }

    /// Exact; `None` on overflow of 128 bits after aligning both scales to the larger.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let aligned = |d: Self| -> Option<u128> {
            d.units
                .checked_mul(10_u128.checked_pow(u32::from(scale - d.scale))?)
        };
        let units = aligned(self)?.checked_add(aligned(other)?)?;
        Self::canonical(units, u32::from(scale))
    }

    /// Exact `self - other`; `None` when `other` is larger (a `Decimal` is never negative).
    #[must_use]
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let aligned = |d: Self| -> Option<u128> {
            d.units
                .checked_mul(10_u128.checked_pow(u32::from(scale - d.scale))?)
        };
        let units = aligned(self)?.checked_sub(aligned(other)?)?;
        Self::canonical(units, u32::from(scale))
    }

    /// Whether it is zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.units == 0
    }

    /// The exact trimmed text: `2`, `0.0000000001`, `67.77601639999995`, `0`. Never an exponent.
    #[must_use]
    pub fn text(self) -> String {
        if self.scale == 0 {
            return self.units.to_string();
        }
        let width = usize::from(self.scale) + 1;
        let digits = format!("{:0>width$}", self.units);
        let (whole, fraction) = digits.split_at(digits.len() - usize::from(self.scale));
        format!("{whole}.{fraction}")
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Decimal {
    /// Numeric order. A value whose digits do not fit 128 bits at the common scale is larger
    /// than one that does (only the operand with the smaller scale is ever scaled up).
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let scale = self.scale.max(other.scale);
        let aligned = |d: &Self| -> Option<u128> {
            d.units
                .checked_mul(10_u128.checked_pow(u32::from(scale - d.scale))?)
        };
        match (aligned(self), aligned(other)) {
            (Some(a), Some(b)) => a.cmp(&b),
            (None, _) => std::cmp::Ordering::Greater,
            (Some(_), None) => std::cmp::Ordering::Less,
        }
    }
}

/// US dollars: the value of `cost` and of a checkpoint's cost. `Exact` = the checkpoint's own
/// decimal; `Estimated` = exact decimal arithmetic on a recorded checkpoint and price-table
/// amounts (nano-USD per token × tokens is a `Decimal` of scale 9; nothing is quantized).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Usd(Decimal);

impl Usd {
    /// No money.
    pub const ZERO: Self = Self(Decimal::ZERO);

    /// `nanos` nano-USD (a price-table amount).
    #[must_use]
    pub fn from_nanos(nanos: u64) -> Self {
        // Scale 9 never exceeds the 38-place bound and 64 bits fit 128: this is total.
        Self(Decimal::canonical(u128::from(nanos), 9).unwrap_or(Decimal::ZERO))
    }

    /// A recorded `totalCostUSD`, to its recorded digits.
    ///
    /// # Errors
    ///
    /// As [`Decimal::from_native`].
    pub fn from_native(value: f64) -> Result<Self, FactError> {
        Decimal::from_native(value).map(Self)
    }

    /// Exact checked sum.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    /// The exact decimal.
    #[must_use]
    pub const fn decimal(self) -> Decimal {
        self.0
    }

    /// The exact trimmed text, no unit.
    #[must_use]
    pub fn text(self) -> String {
        self.0.text()
    }
}

/// Milliseconds (model time, tool time, turn time).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span(Decimal);

impl Span {
    /// No time.
    pub const ZERO: Self = Self(Decimal::ZERO);

    /// A recorded integer (`turn_duration.durationMs`).
    #[must_use]
    pub const fn from_millis(millis: u64) -> Self {
        Self(Decimal::from_u64(millis))
    }

    /// A non-negative decimal as a span (a `Decimal` is never negative, so this is total; the
    /// `Result` keeps the door open for a checked source).
    ///
    /// # Errors
    ///
    /// Never today.
    pub const fn from_decimal(value: Decimal) -> Result<Self, FactError> {
        Ok(Self(value))
    }

    /// A checkpoint's float, to its recorded digits.
    ///
    /// # Errors
    ///
    /// As [`Decimal::from_native`].
    pub fn from_native(value: f64) -> Result<Self, FactError> {
        Decimal::from_native(value).map(Self)
    }

    /// Exact checked sum.
    #[must_use]
    pub fn checked_add(self, other: Self) -> Option<Self> {
        self.0.checked_add(other.0).map(Self)
    }

    /// The exact decimal.
    #[must_use]
    pub const fn decimal(self) -> Decimal {
        self.0
    }

    /// The exact trimmed text, no unit.
    #[must_use]
    pub fn text(self) -> String {
        self.0.text()
    }
}

/// Why a number was refused where it entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FactError {
    /// A negative amount.
    #[error("a negative amount")]
    Negative,
    /// NaN or an infinity.
    #[error("not a finite number")]
    NotFinite,
    /// More than 128 bits of digits or more than 38 decimal places.
    #[error("too large or too fine to represent")]
    Overflow,
}

/// The fixed reason words. `pending`, `stale`
/// and `not yet observed` are [`Fact`] variants of their own, not reasons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The source has a shape this reader does not know.
    UnsupportedFormat,
    /// The source could not be read.
    UnreadableSource,
    /// A record or number could not be parsed, or a sum overflowed.
    MalformedRecord,
    /// The source does not record the fact.
    NotRecorded,
    /// The model or tier has no reviewed rate.
    PriceUnavailable,
    /// The context window is not known.
    WindowUnavailable,
}

impl Reason {
    /// `unsupported format`, `unreadable source`, `malformed record`, `not recorded`,
    /// `price unavailable`, `window unavailable`.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::UnsupportedFormat => "unsupported format",
            Self::UnreadableSource => "unreadable source",
            Self::MalformedRecord => "malformed record",
            Self::NotRecorded => "not recorded",
            Self::PriceUnavailable => "price unavailable",
            Self::WindowUnavailable => "window unavailable",
        }
    }
}

/// One fact and its quality. A value exists only in the first four.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fact<T> {
    /// Read exactly as the source records it.
    Exact(T),
    /// Computed from recorded numbers and a reviewed table.
    Estimated(T),
    /// A value assumed, not measured (Claude's window).
    Assumed(T),
    /// A value covering only part of what it names.
    Partial(T),
    /// Not known, with the reason.
    Unknown(Reason),
    /// Not read yet.
    Pending,
    /// Was read; the source has changed since.
    Stale,
    /// The fact does not apply (a share of nothing).
    NotApplicable,
    /// No reader exists for the harness yet.
    NotYetObserved,
}

/// A fact's quality without its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    /// See [`Fact::Exact`].
    Exact,
    /// See [`Fact::Estimated`].
    Estimated,
    /// See [`Fact::Assumed`].
    Assumed,
    /// See [`Fact::Partial`].
    Partial,
    /// See [`Fact::Unknown`].
    Unknown,
    /// See [`Fact::Pending`].
    Pending,
    /// See [`Fact::Stale`].
    Stale,
    /// See [`Fact::NotApplicable`].
    NotApplicable,
    /// See [`Fact::NotYetObserved`].
    NotYetObserved,
}

impl Quality {
    /// The order qualities combine in: the worse of two parts is the whole's. `None` for a
    /// quality that carries no value.
    const fn rank(self) -> Option<u8> {
        match self {
            Self::Exact => Some(0),
            Self::Assumed => Some(1),
            Self::Estimated => Some(2),
            Self::Partial => Some(3),
            _ => None,
        }
    }
}

impl<T> Fact<T> {
    /// The quality.
    #[must_use]
    pub const fn quality(&self) -> Quality {
        match self {
            Self::Exact(_) => Quality::Exact,
            Self::Estimated(_) => Quality::Estimated,
            Self::Assumed(_) => Quality::Assumed,
            Self::Partial(_) => Quality::Partial,
            Self::Unknown(_) => Quality::Unknown,
            Self::Pending => Quality::Pending,
            Self::Stale => Quality::Stale,
            Self::NotApplicable => Quality::NotApplicable,
            Self::NotYetObserved => Quality::NotYetObserved,
        }
    }

    /// The value; `Some` only for `Exact`, `Estimated`, `Assumed` and `Partial`.
    #[must_use]
    pub const fn value(&self) -> Option<&T> {
        match self {
            Self::Exact(v) | Self::Estimated(v) | Self::Assumed(v) | Self::Partial(v) => Some(v),
            Self::Unknown(_)
            | Self::Pending
            | Self::Stale
            | Self::NotApplicable
            | Self::NotYetObserved => None,
        }
    }

    /// Whether the fact is `Exact`.
    #[must_use]
    pub const fn is_exact(&self) -> bool {
        matches!(self, Self::Exact(_))
    }

    /// Maps the value, keeping the quality.
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Fact<U> {
        match self {
            Self::Exact(v) => Fact::Exact(f(v)),
            Self::Estimated(v) => Fact::Estimated(f(v)),
            Self::Assumed(v) => Fact::Assumed(f(v)),
            Self::Partial(v) => Fact::Partial(f(v)),
            Self::Unknown(r) => Fact::Unknown(r),
            Self::Pending => Fact::Pending,
            Self::Stale => Fact::Stale,
            Self::NotApplicable => Fact::NotApplicable,
            Self::NotYetObserved => Fact::NotYetObserved,
        }
    }

    /// `Ok(v)` → `Exact(v)`; `Err(_)` → `Unknown(MalformedRecord)`: a refused number is never
    /// exact.
    pub fn exact_from(result: Result<T, FactError>) -> Self {
        match result {
            Ok(v) => Self::Exact(v),
            Err(_) => Self::Unknown(Reason::MalformedRecord),
        }
    }

    /// The same fact at the quality `rank` names (a combined quality), with `value`.
    fn at_rank(rank: u8, value: T) -> Self {
        match rank {
            0 => Self::Exact(value),
            1 => Self::Assumed(value),
            2 => Self::Estimated(value),
            _ => Self::Partial(value),
        }
    }

    /// This fact's absence as a fact of another type, `None` when it carries a value.
    fn absence<U>(&self) -> Option<Fact<U>> {
        match self {
            Self::Unknown(r) => Some(Fact::Unknown(*r)),
            Self::Pending => Some(Fact::Pending),
            Self::Stale => Some(Fact::Stale),
            Self::NotApplicable => Some(Fact::NotApplicable),
            Self::NotYetObserved => Some(Fact::NotYetObserved),
            Self::Exact(_) | Self::Estimated(_) | Self::Assumed(_) | Self::Partial(_) => None,
        }
    }
}

/// The first absence of two parts of one whole, in the order Rule F+ names: `Unknown` (self's
/// reason before other's), `Pending`, `Stale`, `NotYetObserved`, `NotApplicable`.
fn first_absence<A, B, R>(a: &Fact<A>, b: &Fact<B>) -> Option<Fact<R>> {
    if let Fact::Unknown(reason) = a {
        return Some(Fact::Unknown(*reason));
    }
    if let Fact::Unknown(reason) = b {
        return Some(Fact::Unknown(*reason));
    }
    [
        Quality::Pending,
        Quality::Stale,
        Quality::NotYetObserved,
        Quality::NotApplicable,
    ]
    .into_iter()
    .find_map(|quality| {
        if a.quality() == quality {
            a.absence()
        } else if b.quality() == quality {
            b.absence()
        } else {
            None
        }
    })
}

/// The worse quality rank of two parts that both carry a value.
fn combined_rank<A, B>(a: &Fact<A>, b: &Fact<B>) -> u8 {
    a.quality()
        .rank()
        .unwrap_or(0)
        .max(b.quality().rank().unwrap_or(0))
}

/// An amount two parts of one total can be added in, checked.
pub trait Amount: Copy {
    /// The sum, `None` on overflow.
    fn checked_add(self, other: Self) -> Option<Self>;
}

impl Amount for Tokens {
    fn checked_add(self, other: Self) -> Option<Self> {
        Self::checked_add(self, other)
    }
}
impl Amount for Decimal {
    fn checked_add(self, other: Self) -> Option<Self> {
        Self::checked_add(self, other)
    }
}
impl Amount for Usd {
    fn checked_add(self, other: Self) -> Option<Self> {
        Self::checked_add(self, other)
    }
}
impl Amount for Span {
    fn checked_add(self, other: Self) -> Option<Self> {
        Self::checked_add(self, other)
    }
}
impl Amount for u64 {
    fn checked_add(self, other: Self) -> Option<Self> {
        u64::checked_add(self, other)
    }
}

impl<T: Amount> Fact<T> {
    /// Two parts of one total (Rule F+): the first absence wins in this order — `Unknown(r)`
    /// (self's reason before other's), `Pending`, `Stale`, `NotYetObserved`, `NotApplicable`;
    /// otherwise the checked sum (overflow → `Unknown(MalformedRecord)`) at the worse quality,
    /// Exact < Assumed < Estimated < Partial.
    #[must_use]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "Two parts of one total, consumed as values like the sum they make."
    )]
    pub fn plus(self, other: Self) -> Self {
        if let Some(absent) = first_absence(&self, &other) {
            return absent;
        }
        let rank = combined_rank(&self, &other);
        match (self.value(), other.value()) {
            (Some(a), Some(b)) => a
                .checked_add(*b)
                .map_or(Self::Unknown(Reason::MalformedRecord), |sum| {
                    Self::at_rank(rank, sum)
                }),
            _ => Self::Unknown(Reason::MalformedRecord),
        }
    }
}

/// Where a fact came from (shown in `I`, see [`words::source_words`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactSource {
    /// The Session's main transcript.
    Transcript,
    /// The main transcript and its subagents' transcripts.
    TranscriptAndSubagents,
    /// The harness's own cost checkpoint.
    Checkpoint,
    /// The checkpoint plus the transcript records after it.
    CheckpointAndTail,
    /// The reviewed price table over recorded usage.
    PriceTable,
    /// The checkpoint plus the price table over what followed it.
    CheckpointAndPriceTable,
    /// The Session's latest request record.
    LatestRequest,
    /// An assumed constant.
    AssumedWindow,
    /// The harness's own turn-duration records.
    TurnRecords,
    /// opencode's message rows and the part rows of its Session family.
    MessageAndPartRows,
    /// opencode's question parts and the event log's ask edges.
    PartsAndEventLog,
    /// Claude Code's `api-request` stamps and the assistant blocks they name.
    RequestStamps,
    /// Claude Code's `tool_use`/`tool_result` stamps.
    ToolStamps,
    /// Claude Code's reporter `duration_ms`, every execution matched.
    HookDurations,
    /// Claude Code's stamps beside some reporter `duration_ms`.
    ToolStampsAndHooks,
    /// No reader exists.
    NoReader,
    /// opencode's `session` row (its own cumulative cost and token columns).
    SessionRow,
    /// opencode's `message` rows of the Session.
    MessageRows,
    /// opencode's `part` rows of type `tool`.
    ToolParts,
    /// A `limit.context` in one of opencode's config layers.
    ModelConfig,
    /// A `limit.context` in opencode's models.dev catalog cache.
    ModelCatalog,
    /// A `contextWindow` in omp's custom models file (`<agent_dir>/models.yml`).
    OmpModelsFile,
    /// A `contextWindow` in omp's model cache database (`<agent_dir>/models.db`, `model_cache`).
    OmpModelCache,
}

/// Why a window lookup found no window (shown in `I` beside `window unavailable`). Each `String` is
/// a path's lossy text, or `OPENCODE_CONFIG_CONTENT`: foreign, minted inert where it is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowMiss {
    /// No model is known to look up.
    NoModel,
    /// Neither a config layer nor the catalog gives this provider/model a window.
    NoEntry,
    /// The winning config layer sets this model's `limit.context` to 0 (opencode: no limit).
    ZeroLimit(String),
    /// A config layer exists and could not be read (not a regular file, over its bound, I/O).
    ConfigUnreadable(String),
    /// A config layer is not JSONC, not an object, or its limit for this model is not a token count.
    ConfigMalformed(String),
    /// No catalog cache file.
    CatalogAbsent(String),
    /// The catalog cache exists and could not be read (not a regular file, over its bound, I/O).
    CatalogUnreadable(String),
    /// The catalog cache is not JSON, not an object, or its limit for this model is not a token count.
    CatalogMalformed(String),
    /// The catalog holds more than one window for this provider/model where one must decide (omp:
    /// the newest model-cache rows disagree). The `String` is the path's lossy text.
    CatalogDisagrees(String),
}

/// What a window lookup saw beside the window it used: `gentle doctor` names it; `I` does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowNote {
    /// omp's model cache keeps one row per omp build (ADR-0049, amended 2026-12-06). The newest
    /// row gave the window; `rows` older rows give this model another window, or one that cannot be
    /// read.
    OlderCacheRowsDiffer {
        /// How many older rows differ.
        rows: u64,
    },
}

/// Why every Session-owned fact of an opencode Session is unknown for want of ownership proof
/// (Rule Ou).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnershipMiss {
    /// `unproved` of the Session's `assistants` assistant messages are not proved to be its own: a
    /// fork's copy cannot be told from the Session's own work, and neither can a message with no
    /// event history.
    NotProved {
        /// How many assistant messages are not proved own.
        unproved: u64,
        /// How many assistant messages the Session has.
        assistants: u64,
    },
    /// An event row of the Session's history could not be read as opencode writes it.
    EventsMalformed,
    /// A Session's ancestor could not be told apart from its own work (Rule Fk, Rule Mo).
    Ancestor(AncestorMiss),
}

/// Why a fork's own work could not be told from its ancestor's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AncestorMiss {
    /// The Session names an ancestor whose session file is gone (omp: the header's parent; Claude
    /// Code: a `session_id` the Session's first records name).
    Gone,
    /// The ancestor's file exists and could not be read whole (not a regular file, an I/O error,
    /// a line that is not JSON or is overlong, an identity of the wrong type).
    Unreadable,
    /// omp: the header names a parent path outside omp's `sessions/` root.
    Outside,
    /// Claude Code: more than one named Session shares this Session's first record; or one message
    /// has fragments on both sides.
    Ambiguous,
    /// A counted record of a Session with an ancestor has no identity to look up.
    NoIdentity,
}

/// A fact with its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sourced<T> {
    /// The fact.
    pub fact: Fact<T>,
    /// Where it came from.
    pub source: FactSource,
}

impl<T> Sourced<T> {
    /// A fact and its source.
    #[must_use]
    pub const fn new(fact: Fact<T>, source: FactSource) -> Self {
        Self { fact, source }
    }
}

/// A model as recorded. `provider` is `None` where the format records none (Claude Code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelName {
    /// The provider, when the format records one.
    pub provider: Option<String>,
    /// The model id, verbatim and foreign: mint it inert before drawing it.
    pub model: String,
}

/// Why a timing component is partial or unknown (ADR-0049's S2 addendum). Words in
/// [`TimingReason::words`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TimingReason {
    /// The event history cannot vouch for every ask.
    MissingHookHistory,
    /// A start without an end, an end without a start, a request without a duration.
    NativeIntervalIncomplete,
    /// The Session's own work is not proved to be its own.
    OwnershipUnproved,
    /// omp records no approval: its waits are a lower bound.
    PermissionWaitsUnobserved,
    /// An advisor tool result has no start.
    AdvisorIntervalUnavailable,
}

impl TimingReason {
    /// `missing hook history`, `native interval incomplete`, `ownership unproved`,
    /// `permission waits unobserved`, `advisor interval unavailable`.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::MissingHookHistory => "missing hook history",
            Self::NativeIntervalIncomplete => "native interval incomplete",
            Self::OwnershipUnproved => "ownership unproved",
            Self::PermissionWaitsUnobserved => "permission waits unobserved",
            Self::AdvisorIntervalUnavailable => "advisor interval unavailable",
        }
    }
}

/// One wall or busy figure: the fact, its source and the reasons it is partial or unknown, in
/// order of first appearance, deduplicated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeComponent {
    /// The figure.
    pub fact: Fact<Span>,
    /// Where it came from.
    pub source: FactSource,
    /// Why it is partial or unknown.
    pub reasons: Vec<TimingReason>,
}

impl TimeComponent {
    /// A component with no reasons.
    #[must_use]
    pub const fn new(fact: Fact<Span>, source: FactSource) -> Self {
        Self {
            fact,
            source,
            reasons: Vec::new(),
        }
    }

    fn all(quality: Quality, reason: Reason, source: FactSource) -> Self {
        let fact = match quality {
            Quality::Pending => Fact::Pending,
            Quality::NotYetObserved => Fact::NotYetObserved,
            Quality::Stale => Fact::Stale,
            _ => Fact::Unknown(reason),
        };
        Self::new(fact, source)
    }
}

/// A stat with a busy total (model, tool): the wall clock (union) and the busy sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusyTime {
    /// The union of the executions' intervals.
    pub wall: TimeComponent,
    /// The sum of the executions' lengths.
    pub busy: TimeComponent,
}

impl BusyTime {
    /// Both components `Pending` (the composition has not run), source `NoReader`.
    #[must_use]
    pub const fn pending() -> Self {
        Self {
            wall: TimeComponent::new(Fact::Pending, FactSource::NoReader),
            busy: TimeComponent::new(Fact::Pending, FactSource::NoReader),
        }
    }

    fn all(quality: Quality, reason: Reason, source: FactSource) -> Self {
        Self {
            wall: TimeComponent::all(quality, reason, source),
            busy: TimeComponent::all(quality, reason, source),
        }
    }
}

/// A wall-only stat (turn, waiting).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WallTime {
    /// The union of the intervals.
    pub wall: TimeComponent,
}

impl WallTime {
    /// The component `Pending` (the composition has not run), source `NoReader`.
    #[must_use]
    pub const fn pending() -> Self {
        Self {
            wall: TimeComponent::new(Fact::Pending, FactSource::NoReader),
        }
    }

    fn all(quality: Quality, reason: Reason, source: FactSource) -> Self {
        Self {
            wall: TimeComponent::all(quality, reason, source),
        }
    }
}

/// Whose spend a checkpoint records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointScope {
    /// The Session's own cumulative total.
    Own,
    /// A fork's checkpoint: the ancestor's total plus the fork's (measured) — never the
    /// Session's own spend.
    Inherited,
}

/// The last native checkpoint, kept inspectable whatever the current cost reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    /// 1-based line of the main transcript.
    pub line: u64,
    /// `Exact` (the recorded digits), or `Unknown(MalformedRecord)` for a refused number.
    pub cost: Fact<Usd>,
    /// `totalAPIDuration` as recorded.
    pub model_time: Fact<Span>,
    /// `totalToolDuration` as recorded.
    pub tool_time: Fact<Span>,
    /// Whether the total is the Session's own or inherited from an ancestor.
    pub scope: CheckpointScope,
}

/// The facts of one reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerFacts {
    /// Accepted human prompts (the level).
    pub turns: Sourced<u64>,
    /// Distinct tool calls.
    pub tool_calls: Sourced<u64>,
    /// Uncached input tokens.
    pub input: Sourced<Tokens>,
    /// Output tokens.
    pub output: Sourced<Tokens>,
    /// Cache-read input tokens.
    pub cache_read: Sourced<Tokens>,
    /// Cache-write input tokens.
    pub cache_write: Sourced<Tokens>,
    /// Reasoning tokens, within output (Claude: proved).
    pub reasoning: Sourced<Tokens>,
    /// Tokens in the context now.
    pub context_used: Sourced<Tokens>,
    /// The context window.
    pub window: Sourced<Tokens>,
    /// Money spent.
    pub cost: Sourced<Usd>,
    /// The last native checkpoint.
    pub checkpoint: Option<Checkpoint>,
    /// The model of the latest request.
    pub model: Sourced<ModelName>,
    /// Time the model spent working: wall (union) and busy (Σ of requests).
    pub model_time: BusyTime,
    /// Time tools spent working: wall (union) and busy (Σ of executions).
    pub tool_time: BusyTime,
    /// Time the turns took, wall (union of their segments).
    pub turn_time: WallTime,
    /// Time spent waiting on a person (a dialog, a question, a permission), wall.
    pub waiting_time: WallTime,
    /// Why `window` is `Unknown(WindowUnavailable)`; `None` otherwise.
    pub window_miss: Option<WindowMiss>,
    /// What the window lookup saw beside the window it used; `None` when nothing is worth naming.
    pub window_note: Option<WindowNote>,
    /// Why the Session-owned facts (tokens, cost, tool calls, tool and assistant time) are unknown
    /// for want of ownership proof (Rule Ou); `None` when ownership is proved and for Claude Code.
    pub ownership_miss: Option<OwnershipMiss>,
}

impl LedgerFacts {
    fn all(quality: Quality, reason: Reason, source: FactSource) -> Self {
        fn make<T>(quality: Quality, reason: Reason, source: FactSource) -> Sourced<T> {
            let fact = match quality {
                Quality::Pending => Fact::Pending,
                Quality::NotYetObserved => Fact::NotYetObserved,
                Quality::Stale => Fact::Stale,
                _ => Fact::Unknown(reason),
            };
            Sourced::new(fact, source)
        }
        Self {
            turns: make(quality, reason, source),
            tool_calls: make(quality, reason, source),
            input: make(quality, reason, source),
            output: make(quality, reason, source),
            cache_read: make(quality, reason, source),
            cache_write: make(quality, reason, source),
            reasoning: make(quality, reason, source),
            context_used: make(quality, reason, source),
            window: make(quality, reason, source),
            cost: make(quality, reason, source),
            checkpoint: None,
            model: make(quality, reason, source),
            model_time: BusyTime::all(quality, reason, source),
            tool_time: BusyTime::all(quality, reason, source),
            turn_time: WallTime::all(quality, reason, source),
            waiting_time: WallTime::all(quality, reason, source),
            window_miss: None,
            window_note: None,
            ownership_miss: None,
        }
    }

    /// Every fact `Pending`, source `NoReader`.
    #[must_use]
    pub fn pending() -> Self {
        Self::all(Quality::Pending, Reason::NotRecorded, FactSource::NoReader)
    }

    /// Every fact `Stale`, source `NoReader`: what a surface draws for a reading the source has
    /// outgrown (the reading itself stays visible as `last read`).
    #[must_use]
    pub fn stale() -> Self {
        Self::all(Quality::Stale, Reason::NotRecorded, FactSource::NoReader)
    }

    /// Every fact `Unknown(reason)` from `source`.
    #[must_use]
    pub fn unknown(reason: Reason, source: FactSource) -> Self {
        Self::all(Quality::Unknown, reason, source)
    }

    /// `cache_read / (input + cache_read + cache_write)`: Rule F+ over the three; a whole of 0 →
    /// `NotApplicable`; otherwise the ratio at the combined quality.
    #[must_use]
    pub fn cached(&self) -> Fact<Ratio> {
        let whole = self
            .input
            .fact
            .clone()
            .plus(self.cache_read.fact.clone())
            .plus(self.cache_write.fact.clone());
        match (
            whole.value().copied(),
            self.cache_read.fact.value().copied(),
        ) {
            (Some(total), _) if total == Tokens::ZERO => Fact::NotApplicable,
            (Some(total), Some(part)) => whole.map(|_| Ratio { part, whole: total }),
            _ => whole
                .absence()
                .unwrap_or(Fact::Unknown(Reason::MalformedRecord)),
        }
    }

    /// `window − context_used` at the combined quality (Exact used + Assumed window → Assumed);
    /// used > window → `Over { by }`; an absent window → its absence (never another model's).
    #[must_use]
    pub fn context_left(&self) -> Fact<ContextLeft> {
        let (used, window) = (&self.context_used.fact, &self.window.fact);
        if let Some(absent) = first_absence(used, window) {
            return absent;
        }
        let rank = combined_rank(used, window);
        let (Some(used), Some(window)) = (used.value().copied(), window.value().copied()) else {
            return Fact::Unknown(Reason::MalformedRecord);
        };
        let left = match window.checked_sub(used) {
            Some(left) => ContextLeft::Within {
                left,
                percent: Ratio {
                    part: left,
                    whole: window,
                }
                .percent(),
            },
            None => ContextLeft::Over {
                by: used.checked_sub(window).unwrap_or(Tokens::ZERO),
            },
        };
        Fact::at_rank(rank, left)
    }
}

/// A share: `part` of `whole`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ratio {
    /// The part.
    pub part: Tokens,
    /// The whole.
    pub whole: Tokens,
}

impl Ratio {
    /// Half-up; a part above zero is never `0 %`.
    #[must_use]
    pub fn percent(self) -> Percent {
        if self.whole == Tokens::ZERO {
            return Percent::Whole(0);
        }
        let (part, whole) = (u128::from(self.part.get()), u128::from(self.whole.get()));
        let percent = (part * 200 + whole) / (2 * whole);
        if percent == 0 && part > 0 {
            Percent::BelowOne
        } else {
            Percent::Whole(u8::try_from(percent).unwrap_or(u8::MAX))
        }
    }
}

/// A rounded percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Percent {
    /// A half-up whole percent.
    Whole(u8),
    /// Above zero, below one percent.
    BelowOne,
}

/// What is left of the context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextLeft {
    /// Inside the window.
    Within {
        /// Tokens left.
        left: Tokens,
        /// Their share of the window.
        percent: Percent,
    },
    /// Past the window.
    Over {
        /// By how many tokens.
        by: Tokens,
    },
}

/// Bumped by the reader on every (re)build of a Session's sources; an append keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceGeneration(u64);

impl SourceGeneration {
    /// Wraps a generation.
    #[must_use]
    pub const fn new(generation: u64) -> Self {
        Self(generation)
    }

    /// The generation.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// The shell's demand counter, one per sent demand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct LedgerRequestId(u64);

impl LedgerRequestId {
    /// Wraps a counter.
    #[must_use]
    pub const fn new(id: u64) -> Self {
        Self(id)
    }

    /// The counter.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// The next demand's id (saturating).
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }
}

/// What one reading covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Coverage {
    /// Bytes of the main transcript's or session file's complete lines (Claude Code, omp), or the `data` bytes of the
    /// Session's message, event and part rows plus the config layers and catalog read (opencode).
    pub bytes: u64,
    /// Complete lines of the main transcript or session file (Claude Code, omp), or rows read, the session row included
    /// (opencode).
    pub lines: u64,
    /// The transcripts read — main, subagent and ancestor files — (Claude Code), the session files
    /// read — main, subagent and ancestor files — (omp), or the database plus each config layer and
    /// catalog cache drawn on (opencode).
    pub files: u32,
}

/// One complete reading of a Session's sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerReading {
    /// The source generation it was read from.
    pub generation: SourceGeneration,
    /// What it covers.
    pub coverage: Coverage,
    /// The price-table version the estimate used.
    pub prices: Option<String>,
    /// The facts.
    pub facts: LedgerFacts,
    /// The native timing evidence the four stats are composed from (ADR-0049): readers
    /// hand it over, the composition turns it into the facts.
    pub timing: TimingEvidence,
    /// Bumped per composition; the book accepts an answer whose `(generation, timing_revision)`
    /// is not older than the held one, so an event-only recomposition installs.
    pub timing_revision: u64,
}

/// The lane's count of source changes it has heard: monotone across `Forget`, owned by the lane,
/// reported in `Dirty` wakes and echoed by every answer (a rebuild is not a change: it advances
/// nothing).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct LaneEpoch(u64);

impl LaneEpoch {
    /// Before any change was heard.
    pub const ZERO: Self = Self(0);

    /// Wraps a count.
    #[must_use]
    pub const fn new(count: u64) -> Self {
        Self(count)
    }

    /// The count.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What an answer was **begun under**: the newest demand the lane had drained for the Card, and
/// the lane's epoch when the read began. Compared with the entry's floor, componentwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Validity {
    /// The newest demand drained for the Card.
    pub request: LedgerRequestId,
    /// The lane's epoch when the read began.
    pub epoch: LaneEpoch,
}

/// One answer of the lane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerAnswer {
    /// Whose reading it is.
    pub card: CardId,
    /// What it was begun under (an `Err` carries it too: an old error cannot install either).
    pub validity: Validity,
    /// When the read ended.
    pub at: ElapsedMillis,
    /// The reading or why there is none.
    pub outcome: Result<LedgerReading, LedgerReadError>,
}

/// What the book did with an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// Installed; `Some` when the entry's health changed.
    Accepted(Option<Transition>),
    /// Refused, and why.
    Dropped(DropReason),
}

/// A change of an entry's health (the only thing that raises a notice).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transition {
    /// The entry became (or changed how it is) failed.
    Failed(Reason),
    /// A failed entry was read again.
    Recovered,
}

/// Why an answer was not installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropReason {
    /// No entry: the Card is not demanded.
    NotDemanded,
    /// Begun before the entry existed.
    OlderRequest,
    /// Begun before a change the lane heard.
    OlderEpoch,
    /// A reading of a generation older than the entry already holds.
    OlderGeneration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Pending,
    Read,
    Failed(Reason),
}

/// One Card's entry in the book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerEntry {
    floor: Validity,
    state: EntryState,
    /// The newest reading installed: current when the state is `Read` and nothing made it
    /// stale, `last read` otherwise.
    held: Option<(LedgerReading, ElapsedMillis)>,
    stale_since: Option<ElapsedMillis>,
    dirty_since: Option<ElapsedMillis>,
    /// The numbers of the first read under way, as the lane sent them (I29).
    progress: Option<ProgressSeries>,
}

/// A first read's numbers as the lane sent them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadProgress {
    /// The generation being built.
    pub generation: SourceGeneration,
    /// Bytes consumed so far in the file being read.
    pub read: u64,
    /// Bytes that file has now, or `None` when the reader has no byte size for what it reads.
    pub total: Option<u64>,
}

/// What a surface shows for a first read under way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// `floor(read · 100 / total)`, 0–100.
    Percent(u8),
    /// No total, a total of zero, a total that changed, another generation, `read > total`, or a
    /// `read` that went back: a number would be a guess.
    Unmeasured,
}

/// The steps noted for one first read. `measurable` falls for the rest of that read the first time
/// a step breaks the series (another generation or total, no total, `read` above `total`, or a
/// `read` below the previous step's — a reader that moved to another source).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProgressSeries {
    first: ReadProgress,
    latest: ReadProgress,
    measurable: bool,
}

/// What a surface draws for one Card: a function of the entry's state alone (no clock, no
/// bound).
#[derive(Debug, Clone, PartialEq)]
pub enum LedgerShown<'a> {
    /// Nothing demanded this Card.
    NotDemanded,
    /// Never read (or being read): never a partial total.
    Pending {
        /// The previous reading, if any.
        last: Option<(&'a LedgerReading, ElapsedMillis)>,
    },
    /// The current reading, read at `at`.
    Read {
        /// The reading.
        reading: &'a LedgerReading,
        /// When it was read.
        at: ElapsedMillis,
    },
    /// A reading the source has since outgrown: `last read`, not the current facts.
    Stale {
        /// The held reading.
        reading: &'a LedgerReading,
        /// When it was read.
        at: ElapsedMillis,
        /// Since when it is stale.
        since: ElapsedMillis,
    },
    /// The last read failed.
    Failed {
        /// Why.
        reason: Reason,
        /// The last good reading, if any.
        last: Option<(&'a LedgerReading, ElapsedMillis)>,
    },
}

/// Every Card's ledger entry, memory only (Q23). Never read by `reconcile`/`plan`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LedgerBook {
    entries: BTreeMap<CardId, LedgerEntry>,
    lost: Option<ElapsedMillis>,
}

impl LedgerBook {
    /// An empty book.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            lost: None,
        }
    }

    /// Creates the entry as `Pending` with floor `Validity { request, epoch: 0 }` when absent — or,
    /// after [`Self::lane_lost`], as `Failed(unreadable source)`. **A renewal for an existing
    /// entry changes nothing**: nothing about the source changed.
    pub fn demand(&mut self, card: CardId, request: LedgerRequestId) {
        let state = if self.lost.is_some() {
            EntryState::Failed(Reason::UnreadableSource)
        } else {
            EntryState::Pending
        };
        self.entries.entry(card).or_insert(LedgerEntry {
            floor: Validity {
                request,
                epoch: LaneEpoch::ZERO,
            },
            state,
            held: None,
            stale_since: None,
            dirty_since: None,
            progress: None,
        });
    }

    /// Records `step` for `card` when its entry is `Pending` and holds no reading (a first read);
    /// ignored for any other entry (a refresh under a held reading, a failure, no entry). The first
    /// step starts the series; a later one of another generation or total, with no total, a zero
    /// total, `read` above `total` or `read` below the previous step's makes the series
    /// unmeasurable for the rest of that first read.
    pub fn note_progress(&mut self, card: &CardId, step: ReadProgress) {
        let Some(entry) = self.entries.get_mut(card) else {
            return;
        };
        if entry.state != EntryState::Pending || entry.held.is_some() {
            return;
        }
        let sound = |step: &ReadProgress| {
            step.total
                .is_some_and(|total| total > 0 && step.read <= total)
        };
        entry.progress = Some(match entry.progress {
            None => ProgressSeries {
                first: step,
                latest: step,
                measurable: sound(&step),
            },
            Some(series) => ProgressSeries {
                first: series.first,
                latest: step,
                measurable: series.measurable
                    && sound(&step)
                    && step.generation == series.first.generation
                    && step.total == series.first.total
                    && step.read >= series.latest.read,
            },
        });
    }

    /// The first read's progress: `None` unless the entry is `Pending`, holds no reading and a step
    /// was noted.
    #[must_use]
    pub fn progress(&self, card: &CardId) -> Option<Progress> {
        let entry = self.entries.get(card)?;
        if entry.state != EntryState::Pending || entry.held.is_some() {
            return None;
        }
        let series = entry.progress?;
        let Some(total) = series.latest.total.filter(|_| series.measurable) else {
            return Some(Progress::Unmeasured);
        };
        let percent = u128::from(series.latest.read) * 100 / u128::from(total);
        Some(Progress::Percent(u8::try_from(percent).unwrap_or(100)))
    }

    /// The lane heard the Card's source change at `at`, at lane epoch `epoch`. No entry → nothing.
    /// The floor's epoch becomes the highest heard; `dirty_since` is set (first change kept). A
    /// `Read` entry is then **`Stale` at once**: its reading is `last read`, not the current
    /// facts. A `Pending` entry stays pending (there is nothing to stale); a `Failed` one stays
    /// failed.
    pub fn dirty(&mut self, card: &CardId, at: ElapsedMillis, epoch: LaneEpoch) {
        let Some(entry) = self.entries.get_mut(card) else {
            return;
        };
        entry.floor.epoch = entry.floor.epoch.max(epoch);
        entry.dirty_since.get_or_insert(at);
        if entry.state == EntryState::Read {
            entry.stale_since.get_or_insert(at);
        }
    }

    /// A rebuild began under a held reading (`LedgerWake::Building`): a `Read` entry is `Stale`
    /// since `at` at once (its reading is `last read`: the source is being re-proved); an entry
    /// already `Stale` keeps its earlier `since`. **The floor is not raised** — no source changed
    /// — so the cycle's own answer, begun at the floor, installs; and the entry now owes an
    /// acknowledgement, which the lane's `AnswerGate` delivers even when the settling answer
    /// equals the held reading. A `Pending` or `Failed` entry is unchanged; no entry → nothing.
    pub fn building(&mut self, card: &CardId, at: ElapsedMillis) {
        if let Some(entry) = self.entries.get_mut(card)
            && entry.state == EntryState::Read
        {
            entry.stale_since.get_or_insert(at);
        }
    }

    /// Rule Li (install): dropped when the Card has no entry (`NotDemanded`), when
    /// `validity.request` is below the floor's (`OlderRequest`), when `validity.epoch` is below
    /// the floor's (`OlderEpoch`), or — `Ok` only — when the reading's generation is older than
    /// the newest the entry holds, current or `last read` (`OlderGeneration`). Otherwise: `Ok` →
    /// `Read`, the previous reading moving to `last read`; `Err(e)` → `Failed(e.reason())`, the
    /// held reading kept as `last read`; either way `dirty_since` is cleared — **the answer was
    /// begun at or after every change heard, so it acknowledges them, even with totals identical
    /// to the held ones**. `Transition::Failed(r)` when the state was not already `Failed(r)`;
    /// `Transition::Recovered` when a `Failed` becomes `Read`.
    pub fn install(&mut self, answer: LedgerAnswer) -> Installed {
        let Some(entry) = self.entries.get_mut(&answer.card) else {
            return Installed::Dropped(DropReason::NotDemanded);
        };
        if answer.validity.request < entry.floor.request {
            return Installed::Dropped(DropReason::OlderRequest);
        }
        if answer.validity.epoch < entry.floor.epoch {
            return Installed::Dropped(DropReason::OlderEpoch);
        }
        match answer.outcome {
            Ok(reading) => {
                if let Some((held, _)) = &entry.held
                    && (reading.generation, reading.timing_revision)
                        < (held.generation, held.timing_revision)
                {
                    return Installed::Dropped(DropReason::OlderGeneration);
                }
                let recovered = matches!(entry.state, EntryState::Failed(_));
                entry.held = Some((reading, answer.at));
                entry.progress = None;
                entry.state = EntryState::Read;
                entry.stale_since = None;
                entry.dirty_since = None;
                Installed::Accepted(recovered.then_some(Transition::Recovered))
            }
            Err(error) => {
                let reason = error.reason();
                let changed = entry.state != EntryState::Failed(reason);
                entry.state = EntryState::Failed(reason);
                entry.progress = None;
                entry.stale_since = None;
                entry.dirty_since = None;
                Installed::Accepted(changed.then_some(Transition::Failed(reason)))
            }
        }
    }

    /// The lane ended at `at`: every `Read` entry becomes `Stale` since `at` (nobody keeps it
    /// current), every `Pending` one `Failed(UnreadableSource)` (it will never be read), a
    /// `Failed` one stays; later demands create `Failed(UnreadableSource)` entries.
    pub fn lane_lost(&mut self, at: ElapsedMillis) {
        self.lost.get_or_insert(at);
        for entry in self.entries.values_mut() {
            match entry.state {
                EntryState::Read => {
                    entry.stale_since.get_or_insert(at);
                }
                EntryState::Pending => {
                    entry.state = EntryState::Failed(Reason::UnreadableSource);
                    entry.progress = None;
                }
                EntryState::Failed(_) => {}
            }
        }
    }

    /// Drops every entry whose Card `listed` rejects (the Session is no longer listed) and answers
    /// the Cards it dropped, so the lane can forget them too.
    pub fn retain_listed(&mut self, listed: impl Fn(&CardId) -> bool) -> Vec<CardId> {
        let mut dropped = Vec::new();
        self.entries.retain(|card, _| {
            let keep = listed(card);
            if !keep {
                dropped.push(card.clone());
            }
            keep
        });
        dropped
    }

    /// The Card's entry.
    #[must_use]
    pub fn get(&self, card: &CardId) -> Option<&LedgerEntry> {
        self.entries.get(card)
    }

    /// What a surface draws for the Card.
    #[must_use]
    pub fn shown(&self, card: &CardId) -> LedgerShown<'_> {
        let Some(entry) = self.entries.get(card) else {
            return LedgerShown::NotDemanded;
        };
        let last = entry.held.as_ref().map(|(reading, at)| (reading, *at));
        match (entry.state, last) {
            (EntryState::Pending, _) => LedgerShown::Pending { last },
            (EntryState::Failed(reason), _) => LedgerShown::Failed { reason, last },
            (EntryState::Read, Some((reading, at))) => match entry.stale_since {
                Some(since) => LedgerShown::Stale { reading, at, since },
                None => LedgerShown::Read { reading, at },
            },
            // `Read` always holds a reading (installed together); a book that lost it says pending.
            (EntryState::Read, None) => LedgerShown::Pending { last: None },
        }
    }
}

impl LedgerEntry {
    /// Since when a heard change has been unacknowledged, if any.
    #[must_use]
    pub const fn dirty_since(&self) -> Option<ElapsedMillis> {
        self.dirty_since
    }
}

#[cfg(test)]
mod tests;
