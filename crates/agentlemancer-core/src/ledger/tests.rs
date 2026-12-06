#![expect(
    clippy::unwrap_used,
    reason = "a test's failed `unwrap` is its failure"
)]

use super::words::{
    count_full, duration, duration_raw, fact_compact, fact_full, percent, source_words,
    tokens_compact, tokens_full, usd,
};
use super::*;

fn span(text: &str) -> Span {
    Span::from_native(text.parse().unwrap()).unwrap()
}

fn money(text: &str) -> Usd {
    Usd::from_native(text.parse().unwrap()).unwrap()
}

#[test]
fn tokens_read_in_k_and_m_with_tenths_half_up() {
    for (n, compact) in [
        (0, "0"),
        (999, "999"),
        (1_000, "1k"),
        (1_049, "1k"),
        (1_050, "1.1k"),
        (52_437, "52.4k"),
        (52_000, "52k"),
        (711_246, "711.2k"),
        (999_949, "999.9k"),
        (999_950, "1M"),
        (1_296_032, "1.3M"),
        (208_488_977, "208.5M"),
    ] {
        assert_eq!(tokens_compact(Tokens::new(n)), compact, "{n}");
    }
    assert_eq!(tokens_full(Tokens::new(52_437)), "52,437 tokens");
    assert_eq!(count_full(0), "0");
    assert_eq!(count_full(999), "999");
    assert_eq!(count_full(1_000), "1,000");
    assert_eq!(count_full(208_488_977), "208,488,977");
}

#[test]
fn money_reads_in_cents_and_a_positive_amount_is_never_zero() {
    assert_eq!(usd(Usd::ZERO), "$0.00");
    assert_eq!(usd(money("0.37903409999999993")), "$0.38");
    assert_eq!(usd(money("0.004")), "<$0.01");
    assert_eq!(usd(money("0.0000000001")), "<$0.01");
    assert_eq!(usd(money("0.01")), "$0.01");
    assert_eq!(usd(money("0.005")), "<$0.01", "half a cent is below a cent");
    assert_eq!(usd(money("0.015")), "$0.02", "half-up");
    assert_eq!(usd(money("67.77601639999995")), "$67.78");
    assert_eq!(usd(money("2")), "$2.00");
    assert_eq!(usd(money("9.995")), "$10.00");
}

#[test]
fn durations_read_in_ms_below_a_second_and_tenths_of_seconds_above() {
    assert_eq!(duration(Span::from_millis(0)), "0 ms");
    assert_eq!(duration(span("0.1")), "<1 ms");
    assert_eq!(duration(span("0.9999")), "<1 ms");
    assert_eq!(duration(span("1")), "1 ms");
    assert_eq!(duration(span("2")), "2 ms");
    assert_eq!(duration(span("1.5")), "2 ms");
    assert_eq!(duration(span("999.4")), "999 ms");
    assert_eq!(
        duration(span("999.5")),
        "1.0 s",
        "a rounding never prints 1000 ms"
    );
    assert_eq!(duration(Span::from_millis(3_435)), "3.4 s");
    assert_eq!(duration(Span::from_millis(8_893_100)), "8893.1 s");
    assert_eq!(duration(Span::from_millis(3_450)), "3.5 s");
    assert_eq!(duration_raw(Span::from_millis(3_435)), "3435 ms");
}

#[test]
fn percentages_never_read_zero_for_a_nonzero_share() {
    assert_eq!(percent(Percent::Whole(88)), "88%");
    assert_eq!(percent(Percent::BelowOne), "<1%");
}

#[test]
fn qualities_have_their_full_and_compact_words() {
    let v = |n: &u64| n.to_string();
    let source = source_words(FactSource::Checkpoint, None);
    for (fact, full, compact) in [
        (Fact::Exact(7), "7 · exact · checkpoint", "7"),
        (Fact::Estimated(7), "7 · estimated · checkpoint", "~7"),
        (Fact::Assumed(7), "7 · assumed · checkpoint", "7"),
        (Fact::Partial(7), "7 · partial · checkpoint", "? (partial)"),
        (
            Fact::Unknown(Reason::MalformedRecord),
            "unknown · malformed record",
            "? (malformed record)",
        ),
        (
            Fact::Unknown(Reason::UnsupportedFormat),
            "unsupported · unsupported format",
            "? (unsupported format)",
        ),
        (Fact::Pending, "pending", "? (pending)"),
        (Fact::Stale, "stale 3s", "? (stale 3s)"),
        (Fact::NotApplicable, "not applicable", "n/a"),
        (
            Fact::NotYetObserved,
            "not yet observed",
            "? (not yet observed)",
        ),
    ] {
        assert_eq!(fact_full(&fact, v, &source, "3s"), full);
        assert_eq!(fact_compact(&fact, v, "3s"), compact);
    }
}

#[test]
fn a_fact_part_is_a_glance_and_for_a_question_mark_its_reason() {
    use super::words::fact_parts;
    let v = |n: &u64| n.to_string();
    for (fact, glance, reason) in [
        (Fact::Exact(7), "7", None),
        (Fact::Estimated(7), "~7", None),
        (Fact::Assumed(7), "7", None),
        (Fact::Partial(7), "?", Some("partial")),
        (
            Fact::Unknown(Reason::MalformedRecord),
            "?",
            Some("malformed record"),
        ),
        (Fact::Pending, "?", Some("pending")),
        (Fact::Stale, "?", Some("stale 3s")),
        (Fact::NotApplicable, "n/a", None),
        (Fact::NotYetObserved, "?", Some("not yet observed")),
    ] {
        let (found, why) = fact_parts(&fact, v, "3s");
        assert_eq!((found.as_str(), why.as_deref()), (glance, reason));
    }
}

#[test]
fn sources_carry_the_price_table_version_where_it_matters() {
    assert_eq!(
        source_words(FactSource::CheckpointAndPriceTable, Some("2026-10-28")),
        "checkpoint and price table 2026-10-28"
    );
    assert_eq!(
        source_words(FactSource::TranscriptAndSubagents, Some("2026-10-28")),
        "transcript and subagents"
    );
}

#[test]
fn rule_f_plus_orders_absences_and_qualities() {
    let t = |n| Fact::Exact(Tokens::new(n));
    // Unknown outranks every other absence; self's reason before other's.
    assert_eq!(
        Fact::<Tokens>::Pending.plus(Fact::Unknown(Reason::NotRecorded)),
        Fact::Unknown(Reason::NotRecorded)
    );
    assert_eq!(
        Fact::<Tokens>::Unknown(Reason::MalformedRecord).plus(Fact::Unknown(Reason::NotRecorded)),
        Fact::Unknown(Reason::MalformedRecord)
    );
    // Then pending, stale, not yet observed, not applicable.
    assert_eq!(
        Fact::<Tokens>::Stale.plus(Fact::Pending),
        Fact::Pending,
        "pending before stale"
    );
    assert_eq!(
        Fact::<Tokens>::NotApplicable.plus(Fact::NotYetObserved),
        Fact::NotYetObserved
    );
    assert_eq!(
        t(1).plus(Fact::Assumed(Tokens::new(2))),
        Fact::Assumed(Tokens::new(3))
    );
    assert_eq!(
        Fact::Assumed(Tokens::new(2)).plus(Fact::Estimated(Tokens::new(2))),
        Fact::Estimated(Tokens::new(4))
    );
}

#[test]
fn a_decimal_text_is_canonical_and_equal_values_are_equal() {
    assert_eq!(
        Decimal::from_native(2.50).map(Decimal::text),
        Ok("2.5".to_owned())
    );
    assert_eq!(
        Decimal::from_native(2.5),
        Decimal::from_native(2.50),
        "numeric equality"
    );
    assert_eq!(Decimal::from_native(0.0), Ok(Decimal::ZERO));
    assert_eq!(Decimal::ZERO.text(), "0");
    assert_eq!(
        Decimal::from_u64(7).checked_add(Decimal::from_native(0.5).unwrap()),
        Decimal::from_native(7.5).ok()
    );
}

#[test]
fn an_unreadable_book_reports_unknown_when_the_lane_is_lost_before_the_first_demand() {
    let mut book = LedgerBook::new();
    book.lane_lost(ElapsedMillis::new(1));
    let card = CardId {
        harness: crate::domain::HarnessKind::ClaudeCode,
        session: crate::domain::SessionId::new("s".to_owned()),
    };
    book.demand(card.clone(), LedgerRequestId::new(1));
    assert!(matches!(
        book.shown(&card),
        LedgerShown::Failed {
            reason: Reason::UnreadableSource,
            last: None
        }
    ));
}

#[test]
fn a_nonzero_share_below_one_percent_reads_below_one() {
    assert_eq!(
        Ratio {
            part: Tokens::new(1),
            whole: Tokens::new(1_000)
        }
        .percent(),
        Percent::BelowOne
    );
    assert_eq!(
        Ratio {
            part: Tokens::new(0),
            whole: Tokens::new(1_000)
        }
        .percent(),
        Percent::Whole(0),
        "a recorded zero is 0 %"
    );
    assert_eq!(
        Ratio {
            part: Tokens::new(1),
            whole: Tokens::new(0)
        }
        .percent(),
        Percent::Whole(0),
        "no division by zero"
    );
}

#[test]
fn opencode_sources_and_misses_have_their_words() {
    use super::words::{ownership_miss_words, window_miss_words};
    use super::{OwnershipMiss, WindowMiss};

    for (source, words) in [
        (FactSource::SessionRow, "session row"),
        (FactSource::MessageRows, "message rows"),
        (FactSource::ToolParts, "tool parts"),
        (FactSource::ModelConfig, "opencode config"),
        (FactSource::ModelCatalog, "models.dev catalog cache"),
    ] {
        assert_eq!(source_words(source, None), words);
    }
    for (miss, words) in [
        (WindowMiss::NoModel, "no model recorded"),
        (
            WindowMiss::NoEntry,
            "no entry for this model in the config or the catalog",
        ),
        (
            WindowMiss::ZeroLimit("/c/opencode.json".into()),
            "config /c/opencode.json sets this model's context limit to 0 (no limit)",
        ),
        (
            WindowMiss::ConfigUnreadable("/c/o.json".into()),
            "config /c/o.json could not be read",
        ),
        (
            WindowMiss::ConfigMalformed("OPENCODE_CONFIG_CONTENT".into()),
            "config OPENCODE_CONFIG_CONTENT could not be parsed",
        ),
        (
            WindowMiss::CatalogAbsent("/k/models.json".into()),
            "no catalog cache at /k/models.json",
        ),
        (
            WindowMiss::CatalogUnreadable("/k/models.json".into()),
            "catalog /k/models.json could not be read",
        ),
        (
            WindowMiss::CatalogMalformed("/k/models.json".into()),
            "catalog /k/models.json could not be parsed",
        ),
    ] {
        assert_eq!(window_miss_words(&miss), words);
    }
    assert_eq!(
        ownership_miss_words(&OwnershipMiss::NotProved {
            unproved: 5,
            assistants: 6
        }),
        "ownership not proved for 5 of 6 assistant messages (a fork's copy cannot be told from the \
         Session's own work)"
    );
    assert_eq!(
        ownership_miss_words(&OwnershipMiss::EventsMalformed),
        "the event history of this Session could not be read"
    );
}

#[test]
fn a_path_in_a_miss_is_minted_inert_at_the_interpolation() {
    use super::WindowMiss;
    use super::words::window_miss_words;

    let words = window_miss_words(&WindowMiss::ConfigUnreadable(
        "/c/\u{1b}[31mx\u{202e}".into(),
    ));
    assert!(
        !words.contains('\u{1b}') && !words.contains('\u{202e}'),
        "{words}"
    );
    assert!(words.contains("<U+001B>"), "{words}");
}

#[test]
fn a_first_read_that_goes_back_or_loses_its_total_reads_unmeasured_for_the_rest_of_it() {
    use crate::domain::{CardId, HarnessKind, SessionId};

    let card = CardId {
        harness: HarnessKind::ClaudeCode,
        session: SessionId::new("progress".to_owned()),
    };
    let step = |read, total| ReadProgress {
        generation: SourceGeneration::new(1),
        read,
        total,
    };
    let mut book = LedgerBook::new();
    book.demand(card.clone(), LedgerRequestId::new(1));
    assert_eq!(book.progress(&card), None, "no step noted: nothing to say");
    book.note_progress(&card, step(400, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Percent(40)));
    // A reader that moved to another source starts again: the percentage is no longer true.
    book.note_progress(&card, step(0, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
    // And it never recovers within the same first read.
    book.note_progress(&card, step(900, Some(1_000)));
    assert_eq!(book.progress(&card), Some(Progress::Unmeasured));
}

mod timing_words {
    use super::super::words::{busy_compact, time_compact, time_full};
    use super::super::{BusyTime, Fact, FactSource, Reason, Span, TimeComponent, TimingReason};

    fn exact(ms: u64) -> TimeComponent {
        TimeComponent::new(Fact::Exact(Span::from_millis(ms)), FactSource::ToolParts)
    }

    fn partial(reason: TimingReason) -> TimeComponent {
        TimeComponent {
            fact: Fact::Partial(Span::from_millis(5)),
            source: FactSource::ToolParts,
            reasons: vec![reason],
        }
    }

    #[test]
    fn a_component_is_its_value_with_a_tilde_or_a_question_mark_and_its_first_reason() {
        assert_eq!(time_compact(&exact(2_500)), "2.5 s");
        let mut estimated = exact(2_500);
        estimated.fact = Fact::Estimated(Span::from_millis(2_500));
        assert_eq!(time_compact(&estimated), "~2.5 s");
        assert_eq!(
            time_compact(&partial(TimingReason::MissingHookHistory)),
            "? (missing hook history)"
        );
        let mut bare = partial(TimingReason::MissingHookHistory);
        bare.reasons.clear();
        assert_eq!(time_compact(&bare), "? (partial)");
        let unknown = TimeComponent::new(Fact::Unknown(Reason::NotRecorded), FactSource::ToolParts);
        assert_eq!(time_compact(&unknown), "? (not recorded)");
    }

    #[test]
    fn busy_is_bracketed_when_the_exact_values_differ_even_if_their_text_is_equal() {
        let same = BusyTime {
            wall: exact(3_400),
            busy: exact(3_400),
        };
        assert_eq!(busy_compact(&same), "3.4 s");
        let differ = BusyTime {
            wall: exact(3_400),
            busy: exact(3_435),
        };
        assert_eq!(busy_compact(&differ), "3.4 s (busy 3.4 s)");
        let one_partial = BusyTime {
            wall: exact(100),
            busy: partial(TimingReason::NativeIntervalIncomplete),
        };
        assert_eq!(
            busy_compact(&one_partial),
            "100 ms (busy ? (native interval incomplete))"
        );
        let both_partial = BusyTime {
            wall: partial(TimingReason::NativeIntervalIncomplete),
            busy: partial(TimingReason::NativeIntervalIncomplete),
        };
        assert_eq!(
            busy_compact(&both_partial),
            "? (native interval incomplete)",
            "two figures drawn the same say it once"
        );
    }

    #[test]
    fn the_full_form_adds_the_raw_digits_whenever_there_is_a_value() {
        assert_eq!(
            time_full(&exact(139), "?"),
            "139 ms · exact · tool parts · raw 139 ms"
        );
        let unknown = TimeComponent::new(Fact::Unknown(Reason::NotRecorded), FactSource::ToolParts);
        assert_eq!(time_full(&unknown, "?"), "unknown · not recorded");
    }
}

#[test]
fn a_json_token_is_read_as_its_own_digits_never_through_a_float() {
    for (token, text) in [
        ("12", "12"),
        ("0.1234567890123456789", "0.1234567890123456789"),
        ("1.0000000000000001", "1.0000000000000001"),
        ("1.5e3", "1500"),
        ("25e-1", "2.5"),
        ("0.50", "0.5"),
        ("-0", "0"),
        ("-0.0", "0"),
    ] {
        assert_eq!(
            Decimal::from_token(token).map(Decimal::text),
            Ok(text.to_owned()),
            "{token}"
        );
    }
    assert_eq!(Decimal::from_token("-1"), Err(FactError::Negative));
    for refused in ["1e-40", "1e39", "", "1.", ".5", "abc", "1e", "1.2.3"] {
        assert_eq!(
            Decimal::from_token(refused),
            Err(FactError::Overflow),
            "{refused}: refused, never rounded to something else"
        );
    }
}

#[test]
fn timing_notes_keep_every_distinct_reason_and_the_components_each_holds_for() {
    use crate::lexicon::Words;
    let partial = |reasons: Vec<TimingReason>| TimeComponent {
        fact: Fact::Partial(Span::from_millis(100)),
        source: FactSource::ToolParts,
        reasons,
    };
    let mut facts = LedgerFacts::pending();
    facts.tool_time.wall = partial(vec![
        TimingReason::NativeIntervalIncomplete,
        TimingReason::AdvisorIntervalUnavailable,
    ]);
    facts.tool_time.busy = partial(vec![TimingReason::NativeIntervalIncomplete]);
    let notes = super::words::timing_notes(Words::Plain, &facts);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].starts_with("note: native interval incomplete ("));
    assert!(
        notes[0].contains(", ") && notes[0].contains("busy"),
        "the first reason names both the wall and the busy it holds for: {notes:?}"
    );
    assert!(
        notes[1].starts_with("note: advisor interval unavailable ("),
        "a second independent reason is not left out: {notes:?}"
    );
    assert!(!notes[1].contains("busy"), "{notes:?}");
}
