//! **Ghost completion, as a specification** (`ADR-0018`, Finder v2c).
//!
//! Two pure functions and one registry projection:
//! [`ghost`](agentlemancer_core::finder::ghost) — the advisory suffix drawn after the query and never
//! inserted until accepted; [`hint_key`](agentlemancer_core::finder::hint_key) — which key's values the
//! Finder's key line should teach; and [`hint_values`](agentlemancer_core::finder::hint_values) — what
//! those values are.
//!
//! An **integration** test file rather than a `#[cfg(test)] mod tests` inside `finder.rs`, and
//! deliberately: `ghost` and `hint_key` are this wave's implementation gap, and the contract that
//! defines them lives in a file the implementer does not open. Everything here is reachable
//! through the crate's public surface, which is what a contract should need.
//!
//! Nothing in this file has a fixture, a clock, or a Catalog. A completion is a function of a
//! typed string and a closed registry — that is the whole point of it living in the core.

use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::finder::{
    BadgeFacet, FacetKey, FacetValue, Query, ghost, hint_key, hint_values,
};

/// The ghost for `raw`, or `""` — a shorthand that keeps the tables below readable.
fn g(raw: &str) -> String {
    ghost(raw).unwrap_or_default()
}

// ---- what completes, and what it completes to ---------------------------------------------------

#[test]
fn a_partial_key_ghosts_the_rest_of_the_canonical_key_and_its_colon() {
    // `finder.toml`'s own example, verbatim: `keys = true  # "st" ghosts "ate:"`.
    for (typed, expected) in [
        ("s", "tate:"),
        ("st", "ate:"),
        ("sta", "te:"),
        ("state", ":"),
        ("h", "arness:"),
        ("a", "ge:"),
        ("c", "rypt:"),
        ("b", "adge:"),
    ] {
        assert_eq!(g(typed), expected, "{typed:?}");
    }
}

#[test]
fn the_colon_is_part_of_the_ghost_only_because_one_candidate_survived() {
    // The rule is "a `:` only when exactly one candidate remains", and today's registry makes that
    // invisible: the five canonical keys start with five different letters, so one character is
    // always enough. This test states the property the rule rests on, so a sixth key that broke it
    // fails *here*, naming the reason, instead of silently changing what one keystroke ghosts.
    let mut firsts: Vec<char> = FacetKey::ALL
        .into_iter()
        .filter_map(|key| key.key().chars().next())
        .collect();
    firsts.sort_unstable();
    let unique = {
        let mut copy = firsts.clone();
        copy.dedup();
        copy
    };
    assert_eq!(
        firsts, unique,
        "two canonical keys share a first letter; the ghost's `:` rule now has a visible effect \
         and `a_partial_key_ghosts_the_rest_of_the_canonical_key_and_its_colon` needs revisiting"
    );
}

#[test]
fn a_typed_key_ghosts_nothing_once_its_colon_is_there() {
    // The complement of the row above, and the seam with the hint line: at `st:` the ghost is
    // silent and `hint_key` speaks.
    for key in FacetKey::ALL {
        let typed = format!("{}:", key.key());
        assert_eq!(ghost(&typed), None, "{typed:?}");
    }
}

#[test]
fn a_partial_value_ghosts_the_rest_of_the_only_value_it_could_be() {
    for (typed, expected) in [
        ("st:w", "aiting"),
        // `dead` and `done` share only the `d` already typed (Arc 14), so the ghost is empty —
        // and one more letter decides it.
        ("st:d", ""),
        ("st:de", "ad"),
        ("st:do", "ne"),
        ("st:i", "dle"),
        ("state:w", "aiting"),
        ("b:sh", "adowrealm"),
        ("b:l", "ineage"),
        ("b:w", "orktree"),
        // The harness facet is taught in its short spellings.
        // `h:c` has one candidate: `cc`. `h:o` now has two: `oc` and `om` —
        // they share only the `o` already typed, so the ghost is empty.
        ("h:c", "c"),
        ("h:o", ""),
    ] {
        assert_eq!(g(typed), expected, "{typed:?}");
    }
}

#[test]
fn an_ambiguous_value_ghosts_only_as_far_as_every_candidate_agrees() {
    // `shadowrealm` and `superseded` share nothing past the `s` already typed, so nothing is drawn.
    // There is no candidate ring and no cycling (`ADR-0018`): a suggestion nobody can see the
    // alternatives to is a suggestion that has to be guessed at.
    assert_eq!(ghost("b:s"), None);
    // And one more character resolves it.
    assert_eq!(g("b:su"), "perseded");
    assert_eq!(g("b:sh"), "adowrealm");
}

#[test]
fn an_empty_value_never_ghosts_for_any_key() {
    // The completion half of `finder.toml`'s `empty_value = "no constraint"`: a colon the user has
    // just typed neither narrows the list nor pushes them towards a value. It falls out of the
    // common-prefix rule rather than being a special case — every value of the key is still
    // standing, and their common prefix is empty.
    for key in FacetKey::ALL {
        for typed in [format!("{}:", key.key()), format!("-{}:", key.key())] {
            assert_eq!(ghost(&typed), None, "{typed:?}");
        }
    }
}

#[test]
fn an_impossible_value_ghosts_nothing() {
    // The token is already drawn in `role.danger`; a suggestion on top of red would be two answers
    // to one question.
    for typed in ["st:zebra", "b:shrt", "h:zz", "st:xyz"] {
        assert_eq!(ghost(typed), None, "{typed:?}");
    }
}

#[test]
fn the_two_open_valued_keys_ghost_no_value_at_all() {
    // `crypt` is a prefix of whatever the folders on this machine are called and `age` is an
    // operator and a span. Neither has a set this module could be right about, so neither
    // suggests. The hint line is what speaks for both.
    for typed in [
        "c:",
        "c:pro",
        "crypt:agm",
        "repo:x",
        "a:",
        "a:1",
        "a:<1",
        "a:2w",
    ] {
        assert_eq!(ghost(typed), None, "{typed:?}");
    }
}

#[test]
fn free_text_ghosts_nothing() {
    // Titles are not a candidate set. The rows below the query line already say what matches, and
    // a ghost that guessed at one would be promising a result rather than teaching the registry.
    for typed in [
        "parser",
        "z",
        "zz",
        "nonsense:value",
        "-parser",
        "--no-auto-start",
    ] {
        assert_eq!(ghost(typed), None, "{typed:?}");
    }
}

#[test]
fn only_the_last_token_ghosts() {
    // A completion belongs to the word being typed, and only one word is ever being typed.
    assert_eq!(g("parser st"), "ate:");
    assert_eq!(g("st:waiting h"), "arness:");
    assert_eq!(ghost("st parser"), None);
    assert_eq!(ghost("st "), None, "a trailing space starts a fresh token");
    assert_eq!(ghost(""), None);
    assert_eq!(ghost("   "), None);
}

#[test]
fn a_negation_completes_exactly_as_the_same_term_without_one_would() {
    // A negated question is the same question. `-` is stripped for completion exactly as
    // `Query::parse` strips it, and the ghost is still a pure suffix — so accepting `-st` yields
    // `-state:`, which parses as a real negation.
    for typed in ["st", "state", "b:sh", "h:c"] {
        let negated = format!("-{typed}");
        assert_eq!(ghost(&negated), ghost(typed), "{negated:?}");
    }
    assert_eq!(ghost("-"), None);
}

#[test]
fn matching_folds_case_and_the_ghost_is_the_candidates_own_spelling() {
    // `case = "fold"` on both sides, and the ghost is drawn in the registry's own lower case: the
    // accepted query `st:Waiting` still matches, because matching folds.
    assert_eq!(g("ST"), "ate:");
    assert_eq!(g("St"), "ate:");
    assert_eq!(g("st:W"), "aiting");
    assert_eq!(g("B:SH"), "adowrealm");
}

#[test]
fn an_alias_never_ghosts_because_a_ghost_is_a_suffix_and_never_a_rewrite() {
    // `repo` is a registered alias of `crypt`, but "repo" is not a prefix of "crypt", so there is
    // no suffix that could turn one into the other. Rather than have completion sometimes rewrite
    // what was typed, aliases are simply not candidates — the ghost teaches the canonical registry
    // and a user who knows `repo` does not need teaching. (`hint_key` *does* honour aliases: see
    // `an_alias_still_earns_a_hint_line`.)
    for typed in ["re", "rep", "repo"] {
        assert_eq!(ghost(typed), None, "{typed:?}");
    }
}

// ---- the invariants ------------------------------------------------------------------------------

#[test]
fn a_ghost_is_never_empty() {
    // `Some("")` and `None` would be two spellings of "nothing to suggest", and a renderer would
    // have to know they meant the same thing.
    for typed in [
        "",
        " ",
        "-",
        ":",
        "::",
        "-:",
        "s",
        "st",
        "st:",
        "st:w",
        "st:zebra",
        "b:s",
        "parser",
        "state",
        "a:",
        "c:x",
        "日本語",
        "st:wä",
        "-日:",
        "st::",
        ":::",
        "--",
        "h:",
    ] {
        if let Some(suggestion) = ghost(typed) {
            assert!(!suggestion.is_empty(), "{typed:?} ghosted an empty string");
        }
    }
}

#[test]
fn a_ghost_is_always_a_pure_suffix_that_the_parser_then_recognizes() {
    // The composition rule: accepting produces `raw + ghost` and nothing else. Every accepted
    // query below must parse into a **recognized** facet term — a completion that suggested its
    // way into `FacetValue::Unrecognized` would be teaching a query the parser refuses.
    for typed in [
        "s", "st", "state", "h", "a", "c", "b", "st:w", "st:de", "st:do", "b:sh", "h:c", "-st",
        "-b:su",
    ] {
        let Some(suggestion) = ghost(typed) else {
            panic!("{typed:?} was expected to ghost something")
        };
        let accepted = format!("{typed}{suggestion}");
        let parsed = Query::parse(&accepted);
        assert_eq!(parsed.terms.len(), 1, "{accepted:?} is one facet term");
        assert!(
            parsed.words.is_empty(),
            "{accepted:?} left free text behind"
        );
        let term = &parsed.terms[0];
        assert_ne!(
            term.value,
            FacetValue::Unrecognized,
            "{accepted:?} completed into an impossible value"
        );
    }
}

#[test]
fn accepting_a_ghost_twice_is_a_key_then_nothing() {
    // The gesture a user actually performs: `st`, tab, tab. The first accepts `ate:`; the second
    // has nothing to accept, because an empty value ghosts nothing.
    let first = g("st");
    assert_eq!(first, "ate:");
    let accepted = format!("st{first}");
    assert_eq!(accepted, "state:");
    assert_eq!(ghost(&accepted), None, "the second tab has nothing to do");
}

#[test]
fn no_registered_value_is_a_prefix_of_another_within_its_own_key() {
    // The property that makes `a_fully_typed_value_ghosts_nothing` below a clean statement rather
    // than an accident. If a future value pair breaks it, this test names the reason.
    for key in FacetKey::ALL {
        let values = hint_values(key);
        for (index, one) in values.iter().enumerate() {
            for other in values.iter().skip(index + 1) {
                assert!(
                    !other.starts_with(one) && !one.starts_with(other),
                    "{key:?}: {one:?} and {other:?} are prefixes of one another"
                );
            }
        }
    }
}

#[test]
fn a_fully_typed_value_ghosts_nothing() {
    for key in FacetKey::ALL {
        for value in hint_values(key) {
            let typed = format!("{}:{value}", key.key());
            assert_eq!(ghost(&typed), None, "{typed:?}");
        }
    }
}

#[test]
fn ghost_and_hint_key_are_total_over_hostile_input() {
    // No panic, on anything. The query line is a text field a user types into, so "any input" is
    // the whole input space — including lone colons, lone hyphens, and text that is not ASCII.
    for typed in [
        "",
        " ",
        "\t",
        ":",
        "::",
        ":::",
        "-",
        "--",
        "-:",
        "-::",
        "st::",
        "st:::",
        ":st",
        "日本語",
        "st:wä",
        "-日:",
        "s\u{0301}t",
        "é:é",
        "st:\u{200b}",
        "                              ",
        "a:99999999999999999999w",
        "a:<",
        "a:>",
    ] {
        let _ = ghost(typed);
        let _ = hint_key(typed);
    }
}

// ---- the hint line -------------------------------------------------------------------------------

#[test]
fn a_bare_registered_key_and_a_colon_earns_a_hint() {
    for (typed, expected) in [
        ("st:", FacetKey::State),
        ("state:", FacetKey::State),
        ("s:", FacetKey::State),
        ("h:", FacetKey::Harness),
        ("a:", FacetKey::Age),
        ("c:", FacetKey::Crypt),
        ("b:", FacetKey::Badge),
        ("-b:", FacetKey::Badge),
        ("parser st:", FacetKey::State),
    ] {
        assert_eq!(hint_key(typed), Some(expected), "{typed:?}");
    }
}

#[test]
fn an_alias_still_earns_a_hint_line() {
    // The deliberate asymmetry with the ghost, and the reason is the shape of each answer: a hint
    // *names* a key, so any spelling of it will do; a ghost is a *suffix* of what was typed, so
    // only a spelling the typed text is a prefix of can produce one. Recorded in `ADR-0018`.
    assert_eq!(hint_key("repo:"), Some(FacetKey::Crypt));
    assert_eq!(ghost("repo"), None);
}

#[test]
fn a_value_that_has_been_started_earns_no_hint() {
    // The user is answering; the rows below are now a better answer than a list of everything they
    // could have typed.
    for typed in ["st:w", "b:sh", "c:proj", "a:2w", "-st:d"] {
        assert_eq!(hint_key(typed), None, "{typed:?}");
    }
}

#[test]
fn a_key_with_no_colon_yet_earns_no_hint() {
    // The ghost is what speaks there. The two are complements, and this pins the seam from the
    // hint's side.
    for typed in ["st", "state", "s", "-b", ""] {
        assert_eq!(hint_key(typed), None, "{typed:?}");
    }
}

#[test]
fn an_unregistered_key_earns_no_hint() {
    for typed in ["zz:", "nonsense:", ":", "-:", "st: "] {
        assert_eq!(hint_key(typed), None, "{typed:?}");
    }
}

// ---- the values the hint teaches -----------------------------------------------------------------

#[test]
fn the_hint_values_are_the_registrys_own_in_the_registrys_own_order() {
    assert_eq!(
        hint_values(FacetKey::State),
        vec!["dead", "busy", "waiting", "idle", "unknown", "done"]
    );
    assert_eq!(hint_values(FacetKey::Harness), vec!["cc", "oc", "om"]);
    assert_eq!(
        hint_values(FacetKey::Badge),
        vec![
            "shadowrealm",
            "detached",
            "contested",
            "superseded",
            "buried",
            "raised",
            "worktree",
            "lineage",
        ]
    );
}

#[test]
fn exactly_the_two_open_valued_keys_have_nothing_to_list() {
    // Exhaustive, no `_` arm: a sixth key must decide which side of this it is on.
    for key in FacetKey::ALL {
        let empty = hint_values(key).is_empty();
        let expected = match key {
            FacetKey::Age | FacetKey::Crypt => true,
            FacetKey::State | FacetKey::Harness | FacetKey::Badge => false,
        };
        assert_eq!(empty, expected, "{key:?}");
    }
}

#[test]
fn every_value_the_hint_teaches_is_a_value_the_parser_accepts() {
    // The drift test between the two halves of the registry: a hint that listed a word
    // `parse_facet_value` calls `Unrecognized` would be teaching a query that matches nothing and
    // draws red.
    for key in FacetKey::ALL {
        for value in hint_values(key) {
            let typed = format!("{}:{value}", key.key());
            let parsed = Query::parse(&typed);
            assert_eq!(parsed.terms.len(), 1, "{typed:?}");
            assert_ne!(
                parsed.terms[0].value,
                FacetValue::Unrecognized,
                "{typed:?} is taught by the hint and refused by the parser"
            );
        }
    }
}

#[test]
fn the_badge_hint_lists_every_badge_and_the_harness_hint_every_harness() {
    // Derived from the same arrays the facets themselves are built from, so a ninth badge or a
    // third harness cannot leave the hint teaching the old set.
    assert_eq!(hint_values(FacetKey::Badge).len(), BadgeFacet::ALL.len());
    for badge in BadgeFacet::ALL {
        assert!(hint_values(FacetKey::Badge).contains(&badge.value()));
    }
    assert_eq!(hint_values(FacetKey::Harness).len(), HarnessKind::ALL.len());
    for harness in HarnessKind::ALL {
        assert!(hint_values(FacetKey::Harness).contains(&harness.short_name()));
    }
}
