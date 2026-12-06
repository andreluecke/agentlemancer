//! The ledger's words and number formats (ADR-0049), one implementation for `I` and
//! `gentle doctor`. Every function returns plain agentlemancer prose around values the caller has
//! already made inert (a model, a title, a root): foreign text never passes through here.

use super::{
    AncestorMiss, BusyTime, Decimal, Fact, FactSource, LedgerFacts, OwnershipMiss, Percent, Reason,
    Span, TimeComponent, TimingReason, Tokens, Usd, WindowMiss, WindowNote,
};
use crate::domain::InertText;
use crate::lexicon::{Term, Words};

/// A count with comma groups: `52,437`.
#[must_use]
pub fn count_full(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Tokens, full: comma groups and ` tokens` (`52,437 tokens`).
#[must_use]
pub fn tokens_full(tokens: Tokens) -> String {
    format!("{} tokens", count_full(tokens.get()))
}

/// Tokens, compact: below 1000 as is; below 999,950 tenths of k half-up (`52.4k`, `52k`); else
/// tenths of M (`1.3M`, `208.5M`). A `.0` is dropped.
#[must_use]
pub fn tokens_compact(tokens: Tokens) -> String {
    let n = tokens.get();
    let tenths = |unit: u64, suffix: &str| {
        let tenths = (u128::from(n) * 10 + u128::from(unit) / 2) / u128::from(unit);
        if tenths % 10 == 0 {
            format!("{}{suffix}", tenths / 10)
        } else {
            format!("{}.{}{suffix}", tenths / 10, tenths % 10)
        }
    };
    if n < 1_000 {
        n.to_string()
    } else if n < 999_950 {
        tenths(1_000, "k")
    } else {
        tenths(1_000_000, "M")
    }
}

/// The whole and fraction digits of an exact decimal's text.
fn parts(decimal: Decimal) -> (String, String) {
    let text = decimal.text();
    match text.split_once('.') {
        Some((whole, fraction)) => (whole.to_owned(), fraction.to_owned()),
        None => (text, String::new()),
    }
}

fn digit(fraction: &str, index: usize) -> u128 {
    fraction
        .as_bytes()
        .get(index)
        .map_or(0, |b| u128::from(b - b'0'))
}

/// USD, to two decimals half-up on the exact decimal: `$0.38`; `0 < x < 0.01` → `<$0.01`; a
/// recorded zero `$0.00`. A positive amount never reads as zero.
#[must_use]
pub fn usd(amount: Usd) -> String {
    let decimal = amount.decimal();
    if decimal.is_zero() {
        return "$0.00".to_owned();
    }
    let (whole, fraction) = parts(decimal);
    let (d0, d1, d2) = (
        digit(&fraction, 0),
        digit(&fraction, 1),
        digit(&fraction, 2),
    );
    let whole_is_zero = whole.bytes().all(|b| b == b'0');
    if whole_is_zero && d0 == 0 && d1 == 0 {
        return "<$0.01".to_owned();
    }
    let rounding = u128::from(d2 >= 5);
    match whole
        .parse::<u128>()
        .ok()
        .and_then(|w| w.checked_mul(100))
        .and_then(|w| w.checked_add(d0 * 10 + d1 + rounding))
    {
        Some(cents) => format!("${}.{:02}", cents / 100, cents % 100),
        // 39 whole digits: the cents are past 128 bits; the unrounded digits are the honest word.
        None => format!("${whole}.{d0}{d1}"),
    }
}

/// The exact digits of a USD amount (`Usd::text`), for `raw <x> USD`.
#[must_use]
pub fn usd_raw(amount: Usd) -> String {
    amount.text()
}

/// Milliseconds: a recorded zero `0 ms`; `0 < x < 1` → `<1 ms`; `1 <= x < 999.5` → whole ms
/// half-up; `x >= 999.5` → tenths of a second half-up (`3.4 s`, `1.0 s`, `8893.1 s`). A positive
/// amount never reads as zero and a rounding never prints `1000 ms`.
#[must_use]
pub fn duration(span: Span) -> String {
    let decimal = span.decimal();
    if decimal.is_zero() {
        return "0 ms".to_owned();
    }
    let (whole, fraction) = parts(decimal);
    let Ok(whole) = whole.parse::<u128>() else {
        return format!("{whole} ms");
    };
    let first = digit(&fraction, 0);
    if whole == 0 {
        return "<1 ms".to_owned();
    }
    if whole < 999 || (whole == 999 && first < 5) {
        return format!("{} ms", whole + u128::from(first >= 5));
    }
    let tenths = whole / 100 + u128::from(whole % 100 >= 50);
    format!("{}.{} s", tenths / 10, tenths % 10)
}

/// The exact digits of a duration and its unit, for `raw <x> ms`.
#[must_use]
pub fn duration_raw(span: Span) -> String {
    format!("{} ms", span.text())
}

/// A percentage: half-up integer and `%`; nonzero below one is `<1%`.
#[must_use]
pub fn percent(percent: Percent) -> String {
    match percent {
        Percent::Whole(p) => format!("{p}%"),
        Percent::BelowOne => "<1%".to_owned(),
    }
}

/// Where a fact came from, in words. `prices` is the price-table version the estimate used.
#[must_use]
pub fn source_words(source: FactSource, prices: Option<&str>) -> String {
    let version = |base: &str| match prices {
        Some(version) => format!("{base} {version}"),
        None => base.to_owned(),
    };
    match source {
        FactSource::Transcript => "transcript".to_owned(),
        FactSource::TranscriptAndSubagents => "transcript and subagents".to_owned(),
        FactSource::Checkpoint => "checkpoint".to_owned(),
        FactSource::CheckpointAndTail => "checkpoint and transcript".to_owned(),
        FactSource::PriceTable => version("price table"),
        FactSource::CheckpointAndPriceTable => version("checkpoint and price table"),
        FactSource::LatestRequest => "latest request".to_owned(),
        FactSource::AssumedWindow => "assumed window".to_owned(),
        FactSource::TurnRecords => "turn records".to_owned(),
        FactSource::NoReader => "no reader".to_owned(),
        FactSource::SessionRow => "session row".to_owned(),
        FactSource::MessageRows => "message rows".to_owned(),
        FactSource::ToolParts => "tool parts".to_owned(),
        FactSource::ModelConfig => "opencode config".to_owned(),
        FactSource::ModelCatalog => "models.dev catalog cache".to_owned(),
        FactSource::MessageAndPartRows => "message and part rows".to_owned(),
        FactSource::PartsAndEventLog => "question parts and event log".to_owned(),
        FactSource::RequestStamps => "request stamps".to_owned(),
        FactSource::ToolStamps => "tool stamps".to_owned(),
        FactSource::HookDurations => "hook durations".to_owned(),
        FactSource::ToolStampsAndHooks => "tool stamps and hook durations".to_owned(),
        FactSource::OmpModelsFile => "omp models file".to_owned(),
        FactSource::OmpModelCache => "omp model cache".to_owned(),
    }
}

/// Why a window lookup found no window, in words. Each label (a path's lossy text or
/// `OPENCODE_CONFIG_CONTENT`) is foreign and minted inert here, at the interpolation.
#[must_use]
pub fn window_miss_words(miss: &WindowMiss) -> String {
    let inert = |label: &str| InertText::from_untrusted(label);
    match miss {
        WindowMiss::NoModel => "no model recorded".to_owned(),
        WindowMiss::NoEntry => "no entry for this model in the config or the catalog".to_owned(),
        WindowMiss::ZeroLimit(label) => format!(
            "config {} sets this model's context limit to 0 (no limit)",
            inert(label).as_str()
        ),
        WindowMiss::ConfigUnreadable(label) => {
            format!("config {} could not be read", inert(label).as_str())
        }
        WindowMiss::ConfigMalformed(label) => {
            format!("config {} could not be parsed", inert(label).as_str())
        }
        WindowMiss::CatalogAbsent(label) => {
            format!("no catalog cache at {}", inert(label).as_str())
        }
        WindowMiss::CatalogUnreadable(label) => {
            format!("catalog {} could not be read", inert(label).as_str())
        }
        WindowMiss::CatalogMalformed(label) => {
            format!("catalog {} could not be parsed", inert(label).as_str())
        }
        WindowMiss::CatalogDisagrees(label) => format!(
            "catalog {} gives this model more than one window",
            inert(label).as_str()
        ),
    }
}

/// What a window lookup saw beside the window it used, in words (`gentle doctor`'s note).
#[must_use]
pub fn window_note_words(note: &WindowNote) -> String {
    match note {
        WindowNote::OlderCacheRowsDiffer { rows } => {
            let (plural, verb) = if *rows == 1 {
                ("", "gives")
            } else {
                ("s", "give")
            };
            format!(
                "window from the newest model-cache row; {rows} older row{plural} (other omp \
                 builds) {verb} this model another window or none readable"
            )
        }
    }
}

/// Why every Session-owned fact is unknown for want of ownership proof, in words.
#[must_use]
pub fn ownership_miss_words(miss: &OwnershipMiss) -> String {
    match miss {
        OwnershipMiss::NotProved {
            unproved,
            assistants,
        } => format!(
            "ownership not proved for {unproved} of {assistants} assistant messages (a fork's \
             copy cannot be told from the Session's own work)"
        ),
        OwnershipMiss::EventsMalformed => {
            "the event history of this Session could not be read".to_owned()
        }
        OwnershipMiss::Ancestor(miss) => match miss {
            AncestorMiss::Gone => "the ancestor this Session names is gone",
            AncestorMiss::Unreadable => "the ancestor's file could not be read whole",
            AncestorMiss::Outside => "the ancestor this Session names is outside omp's sessions",
            AncestorMiss::Ambiguous => "more than one ancestor shares this Session's records",
            AncestorMiss::NoIdentity => "a counted record has no identity",
        }
        .to_owned(),
    }
}

/// One fact in full words: `<value> · <quality> · <source>` for a value, the absence's words
/// otherwise (`unknown · <reason>`, `unsupported · unsupported format`, `pending`,
/// `stale <age>`, `not applicable`, `not yet observed`). `value` draws the value (the caller makes
/// foreign parts inert); `source` is [`source_words`]; `stale_age` is the caller's words for how
/// long ago the reading went stale.
pub fn fact_full<T>(
    fact: &Fact<T>,
    value: impl Fn(&T) -> String,
    source: &str,
    stale_age: &str,
) -> String {
    match fact {
        Fact::Exact(v) => format!("{} · exact · {source}", value(v)),
        Fact::Estimated(v) => format!("{} · estimated · {source}", value(v)),
        Fact::Assumed(v) => format!("{} · assumed · {source}", value(v)),
        Fact::Partial(v) => format!("{} · partial · {source}", value(v)),
        Fact::Unknown(Reason::UnsupportedFormat) => "unsupported · unsupported format".to_owned(),
        Fact::Unknown(reason) => format!("unknown · {}", reason.words()),
        Fact::Pending => "pending".to_owned(),
        Fact::Stale => format!("stale {stale_age}"),
        Fact::NotApplicable => "not applicable".to_owned(),
        Fact::NotYetObserved => "not yet observed".to_owned(),
    }
}

/// One fact as the sheet shows it (`ADR-0053`): its glance — `v` (exact, assumed), `~v` (estimated),
/// `?` (partial, unknown, pending, stale, not yet observed), `n/a` — and, for a `?`, the reason's
/// words (`partial`, `<reason>`, `pending`, `stale <age>`, `not yet observed`).
pub fn fact_parts<T>(
    fact: &Fact<T>,
    value: impl Fn(&T) -> String,
    stale_age: &str,
) -> (String, Option<String>) {
    let unknown = |reason: String| ("?".to_owned(), Some(reason));
    match fact {
        Fact::Exact(v) | Fact::Assumed(v) => (value(v), None),
        Fact::Estimated(v) => (format!("~{}", value(v)), None),
        Fact::Partial(_) => unknown("partial".to_owned()),
        Fact::Unknown(reason) => unknown(reason.words().to_owned()),
        Fact::Pending => unknown("pending".to_owned()),
        Fact::Stale => unknown(format!("stale {stale_age}")),
        Fact::NotApplicable => ("n/a".to_owned(), None),
        Fact::NotYetObserved => unknown("not yet observed".to_owned()),
    }
}

/// One fact in compact words: `v` (exact), `~v` (estimated), `v` (assumed), `? (partial)`,
/// `? (<reason>)`, `? (pending)`, `? (stale <age>)`, `n/a`, `? (not yet observed)` — the two
/// halves of [`fact_parts`] joined.
pub fn fact_compact<T>(fact: &Fact<T>, value: impl Fn(&T) -> String, stale_age: &str) -> String {
    match fact_parts(fact, value, stale_age) {
        (glance, None) => glance,
        (glance, Some(reason)) => format!("{glance} ({reason})"),
    }
}

/// One timing component in compact words: `v` (exact), `~v` (estimated), `? (<first reason's
/// words>)` for a partial (`? (partial)` with no reason) and for an unknown (the reason's words
/// when it carries none), and the existing words for pending, stale and not yet observed.
#[must_use]
pub fn time_compact(component: &TimeComponent) -> String {
    let first = component.reasons.first().map(|r| r.words().to_owned());
    match &component.fact {
        Fact::Partial(_) => format!("? ({})", first.unwrap_or_else(|| "partial".to_owned())),
        Fact::Unknown(reason) => {
            format!("? ({})", first.unwrap_or_else(|| reason.words().to_owned()))
        }
        other => fact_compact(other, |v| duration(*v), "stale"),
    }
}

/// A busy-bearing stat in compact words: the wall, then ` (busy <busy>)` when the two carry
/// values that differ as exact decimals (even when their rounded texts are equal), or exactly one
/// carries a value, or neither does and their compact texts differ. Equal values: no brackets.
#[must_use]
pub fn busy_compact(stat: &BusyTime) -> String {
    let wall = time_compact(&stat.wall);
    let busy = time_compact(&stat.busy);
    // A partial figure is drawn as `? (reason)`, so it shows no value to compare.
    let shown = |component: &TimeComponent| match &component.fact {
        Fact::Exact(v) | Fact::Estimated(v) | Fact::Assumed(v) => Some(v.decimal()),
        _ => None,
    };
    let show = match (shown(&stat.wall), shown(&stat.busy)) {
        (Some(w), Some(b)) => w != b,
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => wall != busy,
    };
    if show {
        format!("{wall} (busy {busy})")
    } else {
        wall
    }
}

/// One timing component in full words: [`fact_full`] over [`duration`] and the source's words,
/// then ` · raw <digits> ms` when a value exists.
#[must_use]
pub fn time_full(component: &TimeComponent, stale_age: &str) -> String {
    let mut text = fact_full(
        &component.fact,
        |v| duration(*v),
        &source_words(component.source, None),
        stale_age,
    );
    if let Some(value) = component.fact.value() {
        text.push_str(" · raw ");
        text.push_str(&duration_raw(*value));
    }
    text
}

/// One note per distinct timing reason, in the order it first appears: `note: <reason> (<label>[ busy],
/// …)` naming every component it holds for. One implementation for `I` and
/// `gentle doctor`, so a second independent reason is never left out of either.
#[must_use]
pub fn timing_notes(words: Words, facts: &LedgerFacts) -> Vec<String> {
    let busy = Term::BusyTime.display(words);
    let components: [(String, &TimeComponent); 6] = [
        (
            Term::TurnTime.display(words).to_owned(),
            &facts.turn_time.wall,
        ),
        (
            Term::ModelTime.display(words).to_owned(),
            &facts.model_time.wall,
        ),
        (
            format!("{} {busy}", Term::ModelTime.display(words)),
            &facts.model_time.busy,
        ),
        (
            Term::ToolTime.display(words).to_owned(),
            &facts.tool_time.wall,
        ),
        (
            format!("{} {busy}", Term::ToolTime.display(words)),
            &facts.tool_time.busy,
        ),
        (
            Term::WaitingTime.display(words).to_owned(),
            &facts.waiting_time.wall,
        ),
    ];
    let mut order: Vec<TimingReason> = Vec::new();
    for (_, component) in &components {
        for reason in &component.reasons {
            if !order.contains(reason) {
                order.push(*reason);
            }
        }
    }
    order
        .into_iter()
        .map(|reason| {
            let labels: Vec<&str> = components
                .iter()
                .filter(|(_, component)| component.reasons.contains(&reason))
                .map(|(label, _)| label.as_str())
                .collect();
            format!("note: {} ({})", reason.words(), labels.join(", "))
        })
        .collect()
}
