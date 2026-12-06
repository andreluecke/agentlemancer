//! The lexicon's necromancer column, pinned to the strings the sidebar renders today.
//!
//! This file exists to make one promise falsifiable **before** any rendering site is routed
//! through `agentlemancer_core::lexicon` (`ADR-0015`): *choosing the default vocabulary changes
//! nothing.* Every assertion below reads a string this crate draws today and a
//! `Term`/`Phrase` the lexicon answers with, and requires them to be byte-identical.
//!
//! It is therefore green in both directions of the wave. Before the routing it says the table was
//! copied correctly from the code; after the routing it says the routing did not change a single
//! byte of the default rendering. The plain column is asserted separately, by its own
//! divergence-from-the-default checks — never against a hand-copied second list, which would only
//! pin the copy.

use agentlemancer_core::domain::CardState;
use agentlemancer_core::lexicon::{Phrase, Term, Words};
use agentlemancer_ui::input::{KEY_HELP, key_help};
use agentlemancer_ui::theme::{
    BURIED_BADGE, Badge, CONTESTED_BADGE, DETACHED_BADGE, LINEAGE_BADGE, RAISED_BADGE,
    SHADOWREALM_BADGE, SUPERSEDED_BADGE, badge_word, state_label, state_label_in,
};

/// The necromancer spelling of `term` — the only column this file asserts equality against.
fn necromancer(term: Term) -> &'static str {
    term.display(Words::Necromancer)
}

#[test]
fn every_badge_the_sidebar_draws_is_the_lexicons_necromancer_word() {
    // The badge constants are what `render.rs` pushes onto a Card today. If the table and the
    // constants ever disagree, routing the badges would silently change what is on screen.
    for (drawn, term) in [
        (SHADOWREALM_BADGE, Term::ShadowrealmBadge),
        (DETACHED_BADGE, Term::Detached),
        (CONTESTED_BADGE, Term::Contested),
        (SUPERSEDED_BADGE, Term::Superseded),
        (LINEAGE_BADGE, Term::Lineage),
        (RAISED_BADGE, Term::RaisedBadge),
        (BURIED_BADGE, Term::BuriedBadge),
    ] {
        assert_eq!(drawn, necromancer(term), "{term:?}");
    }
}

#[test]
fn every_state_word_the_sidebar_draws_is_the_lexicons_word_in_both_vocabularies() {
    // The state words are the one group `ADR-0015` promises is identical in both columns, so
    // this asserts both — a divergence introduced later fails here rather than on a screenshot.
    // These are the five that predate Arc 14; `Done`'s row is pinned at the end of this file.
    for (state, term) in [
        (CardState::Dead, Term::Dead),
        (CardState::Busy, Term::Busy),
        (CardState::Waiting, Term::Waiting),
        (CardState::Idle, Term::Idle),
        (CardState::Unknown, Term::Unknown),
    ] {
        let drawn = state_label(state);
        for words in Words::ALL {
            assert_eq!(drawn, term.display(words), "{state:?} in {words}");
        }
    }
}

#[test]
fn the_plain_column_actually_differs_where_the_wave_says_it_does() {
    // The other half of the pin: a table where every row was copied from the left column would
    // pass every assertion above. These are the rows whose whole purpose is to differ.
    for term in [
        Term::Session,
        Term::Card,
        Term::Catalog,
        Term::Crypt,
        Term::Finder,
        Term::Portal,
        Term::ShadowrealmBadge,
        Term::Lineage,
        Term::Summon,
        Term::Resurrect,
        Term::Jump,
        Term::Call,
        Term::Slay,
        Term::Bury,
        Term::BuriedBadge,
        Term::Raise,
        Term::Banish,
    ] {
        let pair = term.pair();
        assert_ne!(
            pair.necromancer, pair.plain,
            "{term:?} is in the table to be translated, and is not"
        );
    }
    for phrase in Phrase::ALL {
        let pair = phrase.pair();
        assert_ne!(
            pair.necromancer, pair.plain,
            "{phrase:?} is a whole-string entry precisely because its two vocabularies differ"
        );
    }
}

#[test]
fn key_help_in_the_necromancer_vocabulary_is_key_help_verbatim() {
    // `key_help(Necromancer)` is the routing wave's own byte-identical guarantee, applied to the
    // key map: choosing the default vocabulary must return the exact table every existing test
    // and e2e pin already holds `KEY_HELP` to.
    assert_eq!(key_help(Words::Necromancer).len(), KEY_HELP.len());
    for (routed, direct) in key_help(Words::Necromancer).iter().zip(KEY_HELP.iter()) {
        assert_eq!(routed.keys, direct.keys);
        assert_eq!(routed.effect, direct.effect);
        assert_eq!(routed.section, direct.section);
    }
}

#[test]
fn the_plain_key_map_has_the_same_shape_as_the_necromancer_one() {
    // Same length, same `keys`, same `section`, in the same order — only `effect` may
    // differ. A key added to one table and forgotten in the other would otherwise teach a stale
    // or absent binding on whichever screen nobody was looking at.
    let necromancer = key_help(Words::Necromancer);
    let plain = key_help(Words::Plain);
    assert_eq!(
        necromancer.len(),
        plain.len(),
        "the two key-help tables must list the same keys"
    );
    for (necromancer, plain) in necromancer.iter().zip(plain.iter()) {
        assert_eq!(
            necromancer.keys, plain.keys,
            "the two tables must bind the same keys in the same order"
        );
        assert_eq!(
            necromancer.section, plain.section,
            "{}: the two tables must section identically",
            necromancer.keys
        );
    }
}

#[test]
fn badge_word_round_trips_the_necromancer_badge_constants() {
    // The same pin `every_badge_the_sidebar_draws_is_the_lexicons_necromancer_word` makes for
    // `Term`, made for the accessor `render.rs` actually calls.
    for (drawn, badge) in [
        (SHADOWREALM_BADGE, Badge::Shadowrealm),
        (DETACHED_BADGE, Badge::Detached),
        (CONTESTED_BADGE, Badge::Contested),
        (SUPERSEDED_BADGE, Badge::Superseded),
        (LINEAGE_BADGE, Badge::Lineage),
        (RAISED_BADGE, Badge::Raised),
        (BURIED_BADGE, Badge::Buried),
    ] {
        assert_eq!(drawn, badge_word(badge, Words::Necromancer), "{badge:?}");
    }
    // `Badge::Worktree` names no CONTEXT.md entry of its own (module doc) and is the same word
    // in both vocabularies.
    for words in Words::ALL {
        assert_eq!(badge_word(Badge::Worktree, words), "worktree", "{words}");
    }
}

#[test]
fn state_label_in_round_trips_state_label_in_both_vocabularies() {
    for state in [
        CardState::Dead,
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
    ] {
        for words in Words::ALL {
            assert_eq!(
                state_label_in(state, words),
                state_label(state),
                "{state:?} in {words}"
            );
        }
    }
}

// ---- Arc 14, criterion 29: Done's row --------------------------------------------------------------

#[test]
fn done_has_a_row_with_both_columns_and_the_same_plain_word() {
    use agentlemancer_core::lexicon::Pair;
    assert!(Term::ALL.contains(&Term::Done));
    let Pair { necromancer, plain } = Term::Done.pair();
    assert_eq!((necromancer, plain), ("Done", "Done"));
    for words in Words::ALL {
        assert_eq!(state_label_in(CardState::Done, words), "Done", "{words}");
        assert_eq!(
            Term::Done.display(words),
            state_label(CardState::Done),
            "{words}"
        );
    }
}
