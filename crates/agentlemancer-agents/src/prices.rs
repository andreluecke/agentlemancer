//! The reviewed, versioned price table (ADR-0049, Q15) the Claude Code ledger estimates cost
//! from: provider / model / cache tier / effective date. No network, no guess: an unmatched model
//! or tier is *unavailable*, never a guessed rate, and a message is priced only from recorded
//! operands.
//!
//! One evidenced rate per key; `effective` is the review date. A price change ships a new version
//! (add a row, then match by date). There is no row for `claude-opus-5-5` or `claude-sonnet-5-5`:
//! no fixture evidences their rates.

use serde_json::Value;

/// The table's version, shown beside every estimate that used it.
pub const PRICE_TABLE_VERSION: &str = "2026-10-28";

/// One reviewed rate card. Rates are micro-USD per million tokens (`2.00` USD → `2_000_000`);
/// `None` is a rate the model does not have or that was not evidenced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PriceRow {
    /// The provider whose API served the model (`anthropic` for Claude Code's own API).
    pub provider: &'static str,
    /// The exact model id Claude Code records.
    pub model: &'static str,
    /// The service tier the rates are for.
    pub tier: &'static str,
    /// The date the row was reviewed.
    pub effective: &'static str,
    /// Uncached input.
    pub input: Option<u64>,
    /// Output (reasoning is within it).
    pub output: Option<u64>,
    /// Cache read.
    pub cache_read: Option<u64>,
    /// Cache write, 5-minute tier.
    pub write_5m: Option<u64>,
    /// Cache write, 1-hour tier.
    pub write_1h: Option<u64>,
    /// Web search, micro-USD per 1000 requests.
    pub web_search_per_1000: Option<u64>,
    /// Which fixtures the rates were derived from, exact to the record's digits.
    pub evidence: &'static str,
}

/// Every reviewed row.
pub const PRICES: &[PriceRow] = &[
    PriceRow {
        provider: "anthropic",
        model: "claude-sonnet-5",
        tier: "standard",
        effective: PRICE_TABLE_VERSION,
        input: Some(2_000_000),
        output: Some(10_000_000),
        cache_read: Some(200_000),
        write_5m: Some(2_500_000),
        write_1h: Some(4_000_000),
        web_search_per_1000: None,
        evidence: "C1 modelUsage sonnet-5 = 10.3716406 with 5 m writes; C7 = 0.3790341 with its \
                   own 38 249 tokens at 1 h and C7a's 22 227 at 5 m",
    },
    PriceRow {
        provider: "anthropic",
        model: "claude-haiku-4-5-20251001",
        tier: "standard",
        effective: PRICE_TABLE_VERSION,
        input: Some(1_000_000),
        output: Some(5_000_000),
        cache_read: None,
        write_5m: None,
        write_1h: None,
        web_search_per_1000: Some(10_000_000),
        evidence: "C1 modelUsage haiku = 1.022049 (493 189 in, 23 772 out, 41 searches)",
    },
];

/// The standard tier: `usage.service_tier` and `usage.speed` each absent, null or `"standard"`.
fn standard(usage: &Value, key: &str) -> bool {
    match usage.get(key) {
        None | Some(Value::Null) => true,
        Some(value) => value.as_str() == Some("standard"),
    }
}

/// One counted operand: `Some(n)` for a recorded unsigned integer.
fn recorded(object: &Value, key: &str) -> Option<u64> {
    object.get(key).and_then(Value::as_u64)
}

/// The row for `model` at the standard tier.
fn row(model: &str) -> Option<&'static PriceRow> {
    PRICES
        .iter()
        .find(|r| r.provider == "anthropic" && r.tier == "standard" && r.model == model)
}

/// Why a message has no price.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PriceError {
    /// No row, tier, split or rate covers the usage: `price unavailable`.
    #[error("no reviewed rate covers this usage")]
    Unavailable,
    /// The amount does not fit 64 bits of nano-USD: a refused number, `malformed record`.
    #[error("the amount overflows")]
    Overflow,
}

/// The nano-USD of one Claude message's `usage`.
///
/// Matching: provider `anthropic`, the exact `model`, the standard tier. A cache write needs
/// `usage.cache_creation` whose 5-minute and 1-hour parts, both recorded, sum to it. An absent
/// `usage.server_tool_use` is the native older shape (no server tool was used); present, its
/// `web_search_requests` and `web_fetch_requests` must be recorded numbers, a nonzero search count
/// needs the row's rate and a nonzero fetch count is unpriced. Nano-USD = tokens × micro-USD per
/// `MTok` ÷ 1000, checked. The four counted operands are the caller's to have read first (an absent
/// or refused one is not a price question and reads `Unavailable` here).
///
/// # Errors
///
/// [`PriceError`]: no rate (`Unavailable`) or a sum beyond 64 bits (`Overflow`).
pub fn claude_message_price(model: &str, usage: &Value) -> Result<u64, PriceError> {
    let row = row(model).ok_or(PriceError::Unavailable)?;
    if !standard(usage, "service_tier") || !standard(usage, "speed") {
        return Err(PriceError::Unavailable);
    }
    let need = |object: &Value, key: &str| recorded(object, key).ok_or(PriceError::Unavailable);
    let input = need(usage, "input_tokens")?;
    let output = need(usage, "output_tokens")?;
    let cache_read = need(usage, "cache_read_input_tokens")?;
    let cache_write = need(usage, "cache_creation_input_tokens")?;
    let (mut five_minute, mut one_hour) = (0, 0);
    if cache_write > 0 {
        let split = usage.get("cache_creation").ok_or(PriceError::Unavailable)?;
        let (a, b) = (
            need(split, "ephemeral_5m_input_tokens")?,
            need(split, "ephemeral_1h_input_tokens")?,
        );
        if a.checked_add(b) != Some(cache_write) {
            return Err(PriceError::Unavailable);
        }
        (five_minute, one_hour) = (a, b);
    }
    let mut nanos = 0_u64;
    let mut add = |part: u128| -> Result<(), PriceError> {
        let part = u64::try_from(part).map_err(|_| PriceError::Overflow)?;
        nanos = nanos.checked_add(part).ok_or(PriceError::Overflow)?;
        Ok(())
    };
    for (count, rate) in [
        (input, row.input),
        (output, row.output),
        (cache_read, row.cache_read),
        (five_minute, row.write_5m),
        (one_hour, row.write_1h),
    ] {
        if count > 0 {
            let rate = rate.ok_or(PriceError::Unavailable)?;
            let part = u128::from(count) * u128::from(rate) / 1_000;
            add(part)?;
        }
    }
    match usage.get("server_tool_use") {
        None | Some(Value::Null) => {}
        Some(server @ Value::Object(_)) => {
            let searches = need(server, "web_search_requests")?;
            let fetches = need(server, "web_fetch_requests")?;
            if fetches > 0 {
                return Err(PriceError::Unavailable);
            }
            if searches > 0 {
                // micro-USD per 1000 requests × requests ÷ 1000 → micro-USD; × 1000 → nano-USD.
                let rate = row.web_search_per_1000.ok_or(PriceError::Unavailable)?;
                add(u128::from(searches) * u128::from(rate))?;
            }
        }
        Some(_) => return Err(PriceError::Unavailable),
    }
    Ok(nanos)
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unwrap_used,
        reason = "a test's failed `unwrap` is its failure"
    )]

    use serde_json::json;

    use super::*;

    fn usage() -> Value {
        json!({
            "input_tokens": 3, "output_tokens": 100, "cache_read_input_tokens": 40_000,
            "cache_creation_input_tokens": 1_000,
            "cache_creation": {"ephemeral_5m_input_tokens": 0, "ephemeral_1h_input_tokens": 1_000},
            "service_tier": "standard", "speed": "standard",
        })
    }

    /// [`claude_message_price`] without the reason, so each case reads as priced or not.
    fn claude_message_nanos(model: &str, usage: &Value) -> Option<u64> {
        claude_message_price(model, usage).ok()
    }

    #[test]
    fn a_sonnet_5_message_is_priced_to_the_nano_dollar() {
        // 6 000 + 1 000 000 + 8 000 000 + 4 000 000 nano-USD.
        assert_eq!(
            claude_message_nanos("claude-sonnet-5", &usage()),
            Some(13_006_000)
        );
    }

    #[test]
    fn an_unmatched_model_or_tier_is_unpriced_never_guessed() {
        assert_eq!(claude_message_nanos("claude-opus-5-5", &usage()), None);
        assert_eq!(claude_message_nanos("claude-sonnet-5-5", &usage()), None);
        assert_eq!(claude_message_nanos("<synthetic>", &usage()), None);
        let mut fast = usage();
        fast["speed"] = json!("fast");
        assert_eq!(claude_message_nanos("claude-sonnet-5", &fast), None);
        let mut tier = usage();
        tier["service_tier"] = json!("priority");
        assert_eq!(claude_message_nanos("claude-sonnet-5", &tier), None);
    }

    #[test]
    fn a_cache_write_needs_its_tier_split_to_add_up() {
        let mut broken = usage();
        broken["cache_creation"]["ephemeral_1h_input_tokens"] = json!(999);
        assert_eq!(claude_message_nanos("claude-sonnet-5", &broken), None);
        let mut missing = usage();
        missing.as_object_mut().unwrap().remove("cache_creation");
        assert_eq!(claude_message_nanos("claude-sonnet-5", &missing), None);
        let mut none = usage();
        none["cache_creation_input_tokens"] = json!(0);
        none.as_object_mut().unwrap().remove("cache_creation");
        assert_eq!(
            claude_message_nanos("claude-sonnet-5", &none),
            Some(6_000 + 1_000_000 + 8_000_000),
            "no write: no split needed"
        );
    }

    #[test]
    fn a_missing_rate_for_a_nonzero_component_is_unpriced_and_zero_needs_none() {
        let haiku = json!({
            "input_tokens": 1, "output_tokens": 1, "cache_read_input_tokens": 0,
            "cache_creation_input_tokens": 0,
        });
        assert_eq!(
            claude_message_nanos("claude-haiku-4-5-20251001", &haiku),
            Some(6_000)
        );
        let mut read = haiku.clone();
        read["cache_read_input_tokens"] = json!(1);
        assert_eq!(
            claude_message_nanos("claude-haiku-4-5-20251001", &read),
            None,
            "haiku has no evidenced cache-read rate"
        );
    }

    #[test]
    fn server_tools_are_priced_only_when_recorded_and_rated() {
        let mut haiku = json!({
            "input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0,
            "cache_creation_input_tokens": 0,
            "server_tool_use": {"web_search_requests": 2, "web_fetch_requests": 0},
        });
        assert_eq!(
            claude_message_nanos("claude-haiku-4-5-20251001", &haiku),
            Some(20_000_000)
        );
        haiku["server_tool_use"]["web_fetch_requests"] = json!(1);
        assert_eq!(
            claude_message_nanos("claude-haiku-4-5-20251001", &haiku),
            None
        );
        haiku["server_tool_use"] = json!({"web_search_requests": 1});
        assert_eq!(
            claude_message_nanos("claude-haiku-4-5-20251001", &haiku),
            None,
            "an unrecorded fetch counter is not zero"
        );
        let mut sonnet = usage();
        sonnet["server_tool_use"] = json!({"web_search_requests": 1, "web_fetch_requests": 0});
        assert_eq!(
            claude_message_nanos("claude-sonnet-5", &sonnet),
            None,
            "a search the row has no rate for"
        );
    }

    #[test]
    fn an_amount_past_64_bits_overflows_rather_than_reading_unavailable() {
        let mut huge = usage();
        huge["input_tokens"] = json!(10_000_000_000_000_000_u64);
        assert_eq!(
            claude_message_price("claude-sonnet-5", &huge),
            Err(PriceError::Overflow)
        );
        assert_eq!(
            claude_message_price("claude-opus-5-5", &huge),
            Err(PriceError::Unavailable)
        );
    }

    #[test]
    fn every_row_is_effective_on_the_tables_version() {
        for row in PRICES {
            assert_eq!(row.effective, PRICE_TABLE_VERSION);
            assert!(
                !row.evidence.is_empty(),
                "{}: a rate with no evidence",
                row.model
            );
        }
    }
}
