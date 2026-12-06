//! **The Finder's query surface** (`ADR-0016`): what a typed query *means*, which rows it keeps,
//! how they rank, and which folders are worth a probe to answer it.
//!
//! Everything here is pure and total. The overlay itself — the caret, the scroll, the two-line
//! cards, the colours — lives in `agentlemancer_ui`; what lives here is the part that has an answer
//! rather than an appearance: parse a string into a [`Query`], decide per row whether it is kept
//! and what it scored ([`evaluate`]), and put the survivors in order ([`sort_key`]).
//!
//! # Why this is in the core at all
//!
//! Three reasons, each a lens (`docs/PRINCIPLES.md`):
//!
//! - **Pure Core, Imperative Shell.** A query is a total function of a string; a row's keep/score
//!   is a total function of that query and some facts. Neither needs a terminal, a frame, or a
//!   clock, and neither may ever acquire one.
//! - **Module Boundaries Are Task Boundaries.** "Change what `st:` means" is one task. Before
//!   this module it was three files in the UI crate (`catalog`, `input`, `render`).
//! - **Naming & vocabulary.** The words a query is written in — the six Card **states**, the three
//!   **Harnesses**, the eight **badges**, the **Crypt** — are the core's own domain enums. Parsing
//!   `st:waiting` into [`CardState::Waiting`] anywhere else would put a second authority on state
//!   names beside `crate::lexicon`.
//!
//! # What this module deliberately does not know
//!
//! It never reads the Catalog, never reads `Derived`, and never touches a filesystem. A caller
//! hands it one [`RowFacts`] per row — a borrowed view of the facts *it* already assembled — and
//! gets back a [`RowMatch`] or nothing. That is why the badge set is [`RowBadges`] (eight bools a
//! caller filled in) rather than something read off a `Card`: the honesty rule is the caller's to
//! keep, and this module cannot accidentally invent a badge that was never carried.
//!
//! # The one rule every absence obeys
//!
//! **An unanswered probe is "no data", never a match and never a bonus.** A row whose folder was
//! never probed has `repo: None`; the `repo` rank weight simply does not apply, the row is not
//! excluded, and no marker is drawn. Every `Option` in [`RowFacts`] reads that way, which is the
//! prime directive in its smallest form: the Finder never claims to know a thing it did not
//! look up.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::domain::{Card, CardState, HarnessKind};
use crate::plan::RepoRoot;
use crate::reconcile::RepoResolution;
#[cfg(doc)]
use crate::reconcile::{RepoOutcome, repo_outcome_exists};

// ---- the facet registry -----------------------------------------------------------------------

/// One key a query may filter on — the whole registry, closed (`crates/agentlemancer-ui/design/finder.toml`).
///
/// **`in:` is deliberately absent** (2026-08-15, `ADR-0016`): free text already spans the title,
/// the folder and the user's alias, so `in:title` narrowed nothing that was ever widened, and its
/// only future value — `body` — needs a full-text index that does not exist. It re-enters the day
/// one does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FacetKey {
    /// `state:` — the Card's state, as the row itself draws it.
    State,
    /// `harness:` — the Harness the Session runs inside.
    Harness,
    /// `age:` — time since activity, as an operator and a span.
    Age,
    /// `crypt:` — the Crypt the Session's folder names.
    Crypt,
    /// `badge:` — any badge the row honestly carries.
    Badge,
}

impl FacetKey {
    /// Every key, in the order `finder.toml` registers them.
    pub const ALL: [Self; 5] = [
        Self::State,
        Self::Harness,
        Self::Age,
        Self::Crypt,
        Self::Badge,
    ];

    /// The canonical spelling — what completion offers and what documentation calls it.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::State => "state",
            Self::Harness => "harness",
            Self::Age => "age",
            Self::Crypt => "crypt",
            Self::Badge => "badge",
        }
    }

    /// Every accepted short spelling, **excluding** [`Self::key`] itself.
    ///
    /// Unique across the whole registry, which [`from_token`](Self::from_token) depends on and
    /// `aliases_are_unique_across_the_registry` proves. A collision would be a query whose meaning
    /// depended on match order.
    #[must_use]
    pub const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::State => &["st", "s"],
            Self::Harness => &["h"],
            Self::Age => &["a"],
            Self::Crypt => &["c", "repo"],
            Self::Badge => &["b"],
        }
    }

    /// The key a token names, or `None` for a word no key answers to.
    ///
    /// **Exact, case-folded, never a prefix.** A key is a keyword, not a value: prefix-matching
    /// keys would make `s:` ambiguous the day a sixth key starting with `s` is registered, and a
    /// query that changes meaning when the registry grows is the drift this whole module exists
    /// to refuse. Prefixes are for *values* ([`FacetValue`]), where the set is closed and the
    /// ambiguity is visible on screen.
    ///
    /// `None` is not an error anywhere: an unrecognized `key:value` token is **free text**
    /// (`finder.toml`'s `unknown_key = "text"`).
    #[must_use]
    pub fn from_token(token: &str) -> Option<Self> {
        let folded = token.to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|key| key.key() == folded || key.aliases().contains(&folded.as_str()))
    }
}

/// One badge the `badge:` facet may name — all eight, each matching **only rows that honestly
/// carry it**.
///
/// Six of the eight are reachable on **tracked** rows only, because five of them are facts
/// `reconcile` derives about a Card and the sixth counts rows a Card is hiding. That is stated by
/// [`only_on_raised_rows`](Self::only_on_raised_rows) rather than left for a user to discover by
/// getting no results: a facet that silently could not match would be the registry lying about its
/// own reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BadgeFacet {
    /// The Session's pane is parked in the Shadowrealm.
    Shadowrealm,
    /// Alive with no terminal of its own.
    Detached,
    /// More than one running process is running this Session.
    Contested,
    /// Another Session was proven to continue this one.
    Superseded,
    /// The user buried it.
    Buried,
    /// It has a Card in the sidebar.
    Raised,
    /// It sits in a git worktree.
    Worktree,
    /// It is a lineage head hiding at least one Dead ancestor.
    Lineage,
}

impl BadgeFacet {
    /// Every badge, in `finder.toml`'s own order.
    pub const ALL: [Self; 8] = [
        Self::Shadowrealm,
        Self::Detached,
        Self::Contested,
        Self::Superseded,
        Self::Buried,
        Self::Raised,
        Self::Worktree,
        Self::Lineage,
    ];

    /// The value a user types, lower case — the same word the badge itself draws.
    #[must_use]
    pub const fn value(self) -> &'static str {
        match self {
            Self::Shadowrealm => "shadowrealm",
            Self::Detached => "detached",
            Self::Contested => "contested",
            Self::Superseded => "superseded",
            Self::Buried => "buried",
            Self::Raised => "raised",
            Self::Worktree => "worktree",
            Self::Lineage => "lineage",
        }
    }

    /// Whether only a **Raised** row can ever carry this badge.
    ///
    /// `true` for the six that are facts about a Card — a Session with no Card has no pane to be
    /// parked, no process to be contested by, no worktree probe and no fold. `false` for exactly
    /// [`Self::Buried`] and [`Self::Superseded`], the two the Catalog itself knows.
    #[must_use]
    pub const fn only_on_raised_rows(self) -> bool {
        match self {
            Self::Shadowrealm
            | Self::Detached
            | Self::Contested
            | Self::Raised
            | Self::Worktree
            | Self::Lineage => true,
            Self::Buried | Self::Superseded => false,
        }
    }
}

/// Which side of a span an `age:` term keeps.
///
/// Named for the **age**, not for the clock, because that is the only reading with one meaning:
/// [`Self::Younger`] is `a:<1h`, "active within the last hour"; [`Self::Older`] is `a:>3d`,
/// "nothing for three days".
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AgeOp {
    /// `<` — the row's age is **strictly less** than the span.
    Younger,
    /// `>` — the row's age is **strictly greater** than the span.
    Older,
}

/// What a **bare** age span means: `a:2w` is `a:<2w`.
///
/// Decided 2026-08-15 (`ADR-0016`) and written down because `finder.toml` listed `2w` among the
/// values without saying which half of the line it kept. "Everything touched in the last two
/// weeks" is the question people actually ask; "everything untouched for two weeks" is the one
/// they ask with an explicit `>`.
pub const BARE_AGE_OP: AgeOp = AgeOp::Younger;

// ---- the parsed query -------------------------------------------------------------------------

/// What one facet term selects, already resolved against the registry.
///
/// Resolved at parse time rather than at match time so that the query line can be *coloured* from
/// the same value the filter runs on: [`Self::Unrecognized`] is exactly what `finder.toml`'s
/// `invalid_value = "role.danger"` paints red, and it is the same value that matches no row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FacetValue {
    /// Every state whose name the typed value is a prefix of — `st:` alone selects all six,
    /// `st:w` selects [`CardState::Waiting`].
    States(Vec<CardState>),
    /// Every Harness the typed value is a prefix of a spelling of.
    Harnesses(Vec<HarnessKind>),
    /// A span and the side of it to keep.
    Age {
        /// Which side of `millis` the row's own age must fall on.
        op: AgeOp,
        /// The span itself, in milliseconds.
        millis: i64,
    },
    /// A case-folded prefix of the Crypt's title. Open-ended: there is no list of Crypts to be
    /// wrong about, so this value is never [`Self::Unrecognized`].
    CryptPrefix(String),
    /// Every badge the typed value is a prefix of.
    Badges(Vec<BadgeFacet>),
    /// **The key constrains nothing** — what a value that has not been typed yet means.
    ///
    /// `b:` is the case that forces this to be its own value rather than "all eight badges": a
    /// row may carry *no* badge at all, so a term listing every badge would quietly drop every
    /// untracked, unburied row the moment a user typed a colon. `st:` and `h:` cannot show that
    /// difference — every row has exactly one state and exactly one Harness — but they answer with
    /// `Any` too, because one rule with no lookalikes is worth more than three arms that happen to
    /// agree today.
    ///
    /// **Negated or not.** `-b:` constrains nothing either, for the same reason and by the same
    /// rule (`term_excludes`): an unfinished term is not an instruction, and reading `-b:` as
    /// "exclude everything" empties the list on the keystroke before the user says what to
    /// exclude.
    ///
    /// `a:` is the **single exception** and keeps its own widest-span reading
    /// ([`Query::parse`]'s contract): an unknown age cannot answer an age question, however
    /// generous the question, and that rule is worth more than the uniformity.
    Any,
    /// A **registered key with an impossible value** — `st:zebra`, `a:soon`.
    ///
    /// Kept rather than dropped, and matching **no row at all**. The alternative — silently
    /// ignoring the term — would answer a question nobody asked and quietly widen the result set;
    /// this way the query is honest (nothing matches what cannot exist) and the token is drawn in
    /// `role.danger` so the reason is on screen.
    Unrecognized,
}

/// One `key:value` term of a query, resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacetTerm {
    /// Which registered key this term filters on.
    pub key: FacetKey,
    /// Whether the term was written with a leading `-`.
    pub negated: bool,
    /// The value **exactly as typed**, for completion and for the query line. Never folded here:
    /// matching folds, the query is drawn as written (`finder.toml`, `case = "fold"`).
    pub typed: String,
    /// What it selects.
    pub value: FacetValue,
}

/// A whole query, parsed.
///
/// Total: [`parse`](Self::parse) has no error case at all. Every byte of the input ends up either
/// in a [`FacetTerm`] or in [`Self::words`]; nothing is rejected, and nothing is silently dropped.
/// That is `finder.toml`'s `unknown_key = "text"` generalized — a query surface that can refuse
/// its own input is a query surface that stops mid-word while someone is typing.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    /// The facet terms, in the order they were typed.
    pub terms: Vec<FacetTerm>,
    /// The free-text words, **ASCII-folded**, in the order they were typed.
    ///
    /// Folded once here rather than per row per keystroke. ASCII-only, exactly as
    /// `CatalogView::matches` has always documented: a display convenience, not a locale-correct
    /// collation, and — the property the highlight spans rest on — **length-preserving**, so a
    /// byte offset into the folded copy is the same byte offset into the original.
    pub words: Vec<String>,
}

impl Query {
    /// Parses a raw query line. Never fails.
    ///
    /// Splitting is on ASCII whitespace, and every token is classified in this order:
    ///
    /// 1. A leading `-` is a **negation** *only* when what follows it is `key:value` with a
    ///    **registered** key. Otherwise the `-` is part of a word — paths, branches and flags are
    ///    full of leading hyphens, and a query surface that ate them would be unable to find
    ///    `--no-auto-start`.
    /// 2. `key:value` with a registered key becomes a [`FacetTerm`], its value resolved by
    ///    case-folded **prefix** against the key's closed value set (`partial_value = "prefix"`).
    ///    A registered key whose value matches nothing yields [`FacetValue::Unrecognized`].
    /// 3. Everything else — including `nonsense:key` — is one free-text word, folded.
    ///
    /// A trailing `key:` with no value yet is a term that **constrains nothing**
    /// ([`FacetValue::Any`]): it is what a half-typed query looks like, and narrowing while
    /// someone is still typing would make the result list jump under them on every colon. Not
    /// "every value of that key" — for `badge:` those are different claims, because a row may
    /// carry no badge at all.
    ///
    /// **The one exception, stated rather than left to be discovered**: `a:` selects every row
    /// that *has* an age — the widest span there is — and therefore still drops the undated ones,
    /// because "a row with no age matches no age term" holds for a wide term exactly as it holds
    /// for a narrow one ([`RowFacts::age_millis`]). An unknown age cannot answer an age question,
    /// however generous the question. This is a smaller flash than an empty list and it is the
    /// only reading that keeps the age rule whole.
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        let mut terms = Vec::new();
        let mut words = Vec::new();
        for token in raw.split_ascii_whitespace() {
            let (negated, rest) = match token.strip_prefix('-') {
                Some(after) => (true, after),
                None => (false, token),
            };
            let recognized = rest.find(':').and_then(|colon| {
                let key_str = &rest[..colon];
                let value_str = &rest[colon + 1..];
                FacetKey::from_token(key_str).map(|key| (key, value_str))
            });
            if let Some((key, value_str)) = recognized {
                terms.push(FacetTerm {
                    key,
                    negated,
                    typed: value_str.to_owned(),
                    value: parse_facet_value(key, value_str),
                });
                continue;
            }
            words.push(token.to_ascii_lowercase());
        }
        Self { terms, words }
    }

    /// Whether the query says nothing at all: no terms, no words.
    ///
    /// The pin for "an empty query shows the whole Catalog, newest first".
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty() && self.words.is_empty()
    }

    /// Whether there is **free text** to be relevant to.
    ///
    /// The gate on the sort toggle (`ADR-0016`): with no free text every row scores zero, the
    /// order is newest-first whatever the toggle says, and offering a choice that changes nothing
    /// would be a control that lies.
    #[must_use]
    pub fn has_free_text(&self) -> bool {
        !self.words.is_empty()
    }
}

/// Every [`CardState`], paired with the word a query types for it — in [`CardState`]'s own
/// declaration order, which is also the order [`FacetValue::States`] returns them in when a
/// prefix (including the empty one) selects several.
const STATE_NAMES: [(CardState, &str); 6] = [
    (CardState::Dead, "dead"),
    (CardState::Busy, "busy"),
    (CardState::Waiting, "waiting"),
    (CardState::Idle, "idle"),
    (CardState::Unknown, "unknown"),
    (CardState::Done, "done"),
];

/// One millisecond unit an `age:` span may be written in.
const MINUTE_MILLIS: i64 = 60_000;
const HOUR_MILLIS: i64 = 60 * MINUTE_MILLIS;
const DAY_MILLIS: i64 = 24 * HOUR_MILLIS;
const WEEK_MILLIS: i64 = 7 * DAY_MILLIS;

/// Resolves one facet's typed value against its registry entry.
///
/// The empty string — a trailing `key:` — selects every value a **closed, enumerable** facet
/// (state, harness, badge) has, because every value trivially prefix-matches the empty string;
/// no special case is needed for those three. [`FacetKey::Crypt`] is open-ended by its own
/// contract and never [`FacetValue::Unrecognized`]. [`FacetKey::Age`] has no enumerable value
/// set to fall back to, so its own empty-value reading is decided in
/// [`parse_age_value`].
fn parse_facet_value(key: FacetKey, value: &str) -> FacetValue {
    let folded = value.to_ascii_lowercase();
    // An empty value constrains nothing — the half-typed case, and the one rule that keeps a
    // colon from narrowing the list before the user has said what to narrow it to. `age:` is the
    // single exception and answers for itself below.
    if folded.is_empty() && key != FacetKey::Age {
        return FacetValue::Any;
    }
    match key {
        FacetKey::State => {
            let matched: Vec<CardState> = STATE_NAMES
                .into_iter()
                .filter(|(_, name)| name.starts_with(folded.as_str()))
                .map(|(state, _)| state)
                .collect();
            if matched.is_empty() {
                FacetValue::Unrecognized
            } else {
                FacetValue::States(matched)
            }
        }
        FacetKey::Harness => {
            let matched: Vec<HarnessKind> = HarnessKind::ALL
                .into_iter()
                .filter(|harness| {
                    harness.wire_name().starts_with(folded.as_str())
                        || harness.short_name().starts_with(folded.as_str())
                })
                .collect();
            if matched.is_empty() {
                FacetValue::Unrecognized
            } else {
                FacetValue::Harnesses(matched)
            }
        }
        FacetKey::Age => parse_age_value(&folded),
        FacetKey::Crypt => FacetValue::CryptPrefix(folded),
        FacetKey::Badge => {
            // The same rule `state:` and `harness:` obey — one rule for every closed-value key
            // (`ADR-0016`). An *empty* value still selects all eight (every value has the empty
            // prefix), which is what keeps a half-typed facet from flashing the list empty; a
            // value no badge answers to is `Unrecognized`, matching nothing and drawn in
            // `role.danger`, because a user who typed `b:shrt` is owed the same red their
            // `st:zebra` would have got.
            let matched: Vec<BadgeFacet> = BadgeFacet::ALL
                .into_iter()
                .filter(|badge| badge.value().starts_with(folded.as_str()))
                .collect();
            if matched.is_empty() {
                FacetValue::Unrecognized
            } else {
                FacetValue::Badges(matched)
            }
        }
    }
}

/// Resolves an `age:` value already case-folded.
///
/// An empty value — a trailing `age:` — reads as "select everything for this key" like every
/// other facet (`Query::parse`'s own contract), represented as the widest possible younger-than
/// span since [`FacetValue::Age`] has no list-shaped "everything". Anything else that fails to
/// parse as an optional `<`/`>` followed by digits and one of `m`/`h`/`d`/`w` is
/// [`FacetValue::Unrecognized`] — the same honest-nothing reading `st:zebra` gets.
fn parse_age_value(folded: &str) -> FacetValue {
    if folded.is_empty() {
        return FacetValue::Age {
            op: AgeOp::Younger,
            millis: i64::MAX,
        };
    }
    let (op, span) = match folded.strip_prefix('<') {
        Some(rest) => (AgeOp::Younger, rest),
        None => match folded.strip_prefix('>') {
            Some(rest) => (AgeOp::Older, rest),
            None => (BARE_AGE_OP, folded),
        },
    };
    let mut chars: Vec<char> = span.chars().collect();
    let Some(unit) = chars.pop() else {
        return FacetValue::Unrecognized;
    };
    let unit_millis = match unit {
        'm' => MINUTE_MILLIS,
        'h' => HOUR_MILLIS,
        'd' => DAY_MILLIS,
        'w' => WEEK_MILLIS,
        _ => return FacetValue::Unrecognized,
    };
    if chars.is_empty() || !chars.iter().all(char::is_ascii_digit) {
        return FacetValue::Unrecognized;
    }
    let digits: String = chars.into_iter().collect();
    let Ok(count) = digits.parse::<i64>() else {
        return FacetValue::Unrecognized;
    };
    match count.checked_mul(unit_millis) {
        Some(millis) => FacetValue::Age { op, millis },
        None => FacetValue::Unrecognized,
    }
}

// ---- the query line, as coloured tokens -------------------------------------------------------

/// What one run of the query line *is*, for `[finder.syntax]`.
///
/// Every variant maps to exactly one Wave A role at the render site (`ADR-0014`: render code names
/// roles, never colours), and [`TokenRole::StateValue`] carries the state so the value can be drawn
/// in that state's own colour — "the filter and its results agree by construction".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenRole {
    /// The `key:` part of a facet term, colon included — `role.facet`.
    FacetKey,
    /// A leading `-` on a facet term — `text.dim`.
    Negation,
    /// A state value — `state.<that state>`. Carries the state it resolved to, or the **first**
    /// one when a prefix selected several (`st:` alone), because a run of text has one colour.
    StateValue(CardState),
    /// A harness value — `text.secondary`.
    HarnessValue,
    /// A Crypt value — `text.secondary`.
    CryptValue,
    /// Any other registered key's value — `text.primary`.
    OtherValue,
    /// A registered key with an impossible value — `role.danger`.
    InvalidValue,
    /// A free-text word — `text.primary`.
    FreeText,
}

/// One coloured run of the query line, as byte offsets into the raw string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueryToken {
    /// First byte, inclusive.
    pub start: usize,
    /// Last byte, exclusive. Always `> start`, and always on a `char` boundary.
    pub end: usize,
    /// What this run is.
    pub role: TokenRole,
}

/// Splits a raw query line into coloured runs.
///
/// Covers every **non-whitespace** byte exactly once, in ascending order, with no overlaps: the
/// renderer walks the raw string and the runs together, so a gap is drawn unstyled rather than
/// dropped, and an overlap is impossible by this contract rather than by the renderer's care.
///
/// It is deliberately a second pass over the same bytes [`Query::parse`] read, rather than
/// something `parse` returns: `parse` answers "what does this select" and is called once per
/// keystroke over the whole Catalog; this answers "what colour is this" and is called once per
/// frame over one line of text. Fusing them would make the filter carry render data.
#[must_use]
pub fn tokenize(raw: &str) -> Vec<QueryToken> {
    let mut tokens = Vec::new();
    let chars: Vec<(usize, char)> = raw.char_indices().collect();
    let mut cursor = 0;
    while cursor < chars.len() {
        if chars[cursor].1.is_ascii_whitespace() {
            cursor += 1;
            continue;
        }
        let start = chars[cursor].0;
        let mut end_index = cursor;
        while end_index < chars.len() && !chars[end_index].1.is_ascii_whitespace() {
            end_index += 1;
        }
        let end = chars.get(end_index).map_or(raw.len(), |(byte, _)| *byte);
        tokens.extend(tokenize_one(&raw[start..end], start));
        cursor = end_index;
    }
    tokens
}

/// The colour run(s) for one whitespace-delimited token, starting at byte `start` in the raw
/// query. Mirrors [`Query::parse`]'s own classification of the same token exactly, so the filter
/// and the colours can never disagree about what a token *is* — only about what to do with it.
fn tokenize_one(token: &str, start: usize) -> Vec<QueryToken> {
    if let Some(runs) = facet_token_runs(token, start) {
        return runs;
    }
    vec![QueryToken {
        start,
        end: start + token.len(),
        role: TokenRole::FreeText,
    }]
}

/// The negation/key/value runs for `token`, or `None` when it is not a registered facet term —
/// exactly [`Query::parse`]'s own leading-`-` and `key:value` classification.
fn facet_token_runs(token: &str, start: usize) -> Option<Vec<QueryToken>> {
    let (negated, rest) = match token.strip_prefix('-') {
        Some(after) => (true, after),
        None => (false, token),
    };
    let colon = rest.find(':')?;
    let key_str = &rest[..colon];
    let key = FacetKey::from_token(key_str)?;
    let value_str = &rest[colon + 1..];
    let value = parse_facet_value(key, value_str);

    let mut runs = Vec::new();
    let mut cursor = start;
    if negated {
        runs.push(QueryToken {
            start: cursor,
            end: cursor + 1,
            role: TokenRole::Negation,
        });
        cursor += 1;
    }
    let key_end = cursor + colon + 1;
    runs.push(QueryToken {
        start: cursor,
        end: key_end,
        role: TokenRole::FacetKey,
    });
    if !value_str.is_empty() {
        runs.push(QueryToken {
            start: key_end,
            end: start + token.len(),
            role: facet_value_role(&value),
        });
    }
    Some(runs)
}

/// Which [`TokenRole`] a resolved [`FacetValue`] draws in — `[finder.syntax]` verbatim.
fn facet_value_role(value: &FacetValue) -> TokenRole {
    match value {
        FacetValue::States(states) => states.first().map_or(TokenRole::InvalidValue, |state| {
            TokenRole::StateValue(*state)
        }),
        FacetValue::Harnesses(_) => TokenRole::HarnessValue,
        FacetValue::CryptPrefix(_) => TokenRole::CryptValue,
        // `Any` is what an *absent* value resolves to, so it is unreachable through
        // `facet_token_runs` — which asks for a role only when there is a value run to colour.
        // Answered rather than left to a `_` arm, and answered alongside the other plain values:
        // it is not a mistake, so it must not draw like one.
        FacetValue::Age { .. } | FacetValue::Badges(_) | FacetValue::Any => TokenRole::OtherValue,
        FacetValue::Unrecognized => TokenRole::InvalidValue,
    }
}

// ---- one row's facts --------------------------------------------------------------------------

/// The eight badges, as facts a caller filled in.
///
/// A plain struct of `bool`s rather than a set of [`BadgeFacet`]s, for one reason: a `false` here
/// is a caller who *looked and found no badge*, and a struct with eight required fields cannot be
/// built by a caller who forgot one. A set can.
// The frozen lint configuration allows an exception only with a written reason
// (`docs/PRINCIPLES.md`, "Lints & enforcement"). The reason: `struct_excessive_bools` exists to
// catch a *flag soup* — parameters that should have been an enum. These eight are not options on
// one operation; they are eight independent observations about one row, and the alternative the
// lint suggests (a set of `BadgeFacet`) is precisely what `RowBadges`'s own doc rejects, because a
// set cannot make a caller answer for a badge it forgot.
#[expect(
    clippy::struct_excessive_bools,
    reason = "eight independent observations, not flags on one operation - see the type's doc"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowBadges {
    /// The pane is parked in the Shadowrealm.
    pub shadowrealm: bool,
    /// Alive with no terminal of its own.
    pub detached: bool,
    /// More than one running process.
    pub contested: bool,
    /// Proven to be continued by another Session.
    pub superseded: bool,
    /// The user buried it.
    pub buried: bool,
    /// It has a Card in the sidebar.
    pub raised: bool,
    /// It sits in a git worktree.
    pub worktree: bool,
    /// It is a lineage head hiding at least one Dead ancestor.
    pub lineage: bool,
}

impl RowBadges {
    /// Whether this row carries `badge`.
    ///
    /// Exhaustive, no `_` arm: a ninth badge must decide whether it is carried here.
    #[must_use]
    pub const fn has(self, badge: BadgeFacet) -> bool {
        match badge {
            BadgeFacet::Shadowrealm => self.shadowrealm,
            BadgeFacet::Detached => self.detached,
            BadgeFacet::Contested => self.contested,
            BadgeFacet::Superseded => self.superseded,
            BadgeFacet::Buried => self.buried,
            BadgeFacet::Raised => self.raised,
            BadgeFacet::Worktree => self.worktree,
            BadgeFacet::Lineage => self.lineage,
        }
    }
}

/// Everything [`evaluate`] is allowed to know about one row.
///
/// Borrowed throughout: it is built per row per keystroke and outlives nothing. Every `Option` is
/// an honest absence and never a default — see the module doc's one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowFacts<'a> {
    /// The **drawn** title — what line 1 says, alias already resolved. This is what ranks, and
    /// what [`RowMatch::title_spans`] indexes into, because highlighting text the user cannot see
    /// would be worse than not highlighting at all.
    pub title: &'a str,
    /// The harness-native title, a filter haystack only. May differ from [`Self::title`] whenever
    /// the user set an alias.
    pub native_title: &'a str,
    /// The user's local alias, when set — a filter haystack.
    pub alias: Option<&'a str>,
    /// The folder as the harness recorded it, lossy — a filter haystack.
    pub folder: &'a str,
    /// The placeholder this row draws **instead of** a title, when it has none at all.
    ///
    /// `Some("(no title)")` for exactly the rows drawn that way, so what is on screen stays
    /// findable by the text on screen — wave 30's rule, carried forward as a fact rather than a
    /// fourth haystack rebuilt per keystroke.
    pub placeholder: Option<&'a str>,
    /// The Crypt's title, derived purely from the folder. Always present: `crypt_title` is a
    /// total function of a path, which is why the `crypt:` facet is **Catalog-wide** rather than
    /// scoped to the Crypts that happen to be on screen.
    pub crypt_title: &'a str,
    /// The worktree branch, when this row is in one and agentlemancer knows it — free from
    /// `reconcile` for a Raised row, and `None` for every other, which is the honest answer.
    pub branch: Option<&'a str>,
    /// The repository's own name, when known — from the Crypt for a Raised row, from an answered
    /// enrichment probe for a Catalog-only one, `None` when neither.
    pub repo: Option<&'a str>,
    /// The state the row draws — already `Unknown` for a buried row, which is what makes
    /// `st:unknown` match buried entries and `st:dead` match only Raised Dead ones.
    pub state: CardState,
    /// The Harness the Session runs inside.
    pub harness: HarnessKind,
    /// The badges the row honestly carries.
    pub badges: RowBadges,
    /// Milliseconds since activity as of the Catalog snapshot, or `None` when either stamp is
    /// missing. `None` matches **no** age facet, positive or negated: an unknown age is not
    /// evidence for either side of a span.
    pub age_millis: Option<i64>,
}

// ---- ranking -----------------------------------------------------------------------------------

/// The drawn title, matched from its first byte.
pub const WEIGHT_TITLE_PREFIX: u32 = 400;
/// The drawn title, matched at the start of a word.
pub const WEIGHT_TITLE_WORD_START: u32 = 300;
/// The drawn title, matched anywhere.
pub const WEIGHT_TITLE_SUBSTRING: u32 = 200;
/// The worktree branch, matched anywhere.
pub const WEIGHT_BRANCH: u32 = 120;
/// The repository name, matched anywhere.
pub const WEIGHT_REPO: u32 = 80;

/// Which field a hit landed on, for line 2's "why did this match" note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum MatchField {
    /// The drawn title.
    Title,
    /// The worktree branch.
    Branch,
    /// The repository name.
    Repo,
}

/// A run of the drawn title one free word hit, as byte offsets into [`RowFacts::title`].
///
/// **Substring only** (`finder.toml`): a dropped-character fuzzy match cannot be highlighted
/// honestly, and an unexplainable hit costs more trust than the miss it saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct MatchSpan {
    /// First byte, inclusive.
    pub start: usize,
    /// Last byte, exclusive.
    pub end: usize,
}

/// What one kept row scored, and where.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RowMatch {
    /// The row's score: **the sum, over free words, of the best weight that word achieved.**
    ///
    /// Per-word best (a word that hits the title as a prefix does not also collect the substring
    /// weight for the same hit — "highest weight wins", `finder.toml`), then summed across words,
    /// so a two-word query that both words answer outranks one that only one does. Zero for a row
    /// kept by facets alone, and zero for a row whose only hit was in the folder — the rank table
    /// has no folder row, which is a stated gap rather than an oversight.
    pub score: u32,
    /// Where in the drawn title to paint `role.match` — sorted by `start`, non-overlapping,
    /// merged where two words hit adjacent or overlapping runs. Empty when nothing hit the title.
    pub title_spans: Vec<MatchSpan>,
    /// Which non-title fields contributed, deduped, heaviest first. Empty for a title-only hit.
    pub fields: Vec<MatchField>,
}

/// Whether `facts` survives `query`, and what it scored.
///
/// `None` means "filtered out". `Some` means kept, with a score that may legitimately be zero.
///
/// The filter, exactly (`finder.toml`'s `[finder.filter]`):
///
/// - **AND across keys.** For every key with at least one positive term, the row must match one of
///   them.
/// - **OR within a key.** `h:cc h:oc` is "either".
/// - **Every negated term must miss.** `-st:dead` drops a Dead row whatever else it matched, and
///   negation composes across keys as a plain AND of NOTs. A negated term whose value is
///   [`FacetValue::Any`] excludes nothing, symmetric with the positive case.
/// - **Free words AND.** Every word must appear, case-folded, as a substring of at least one of
///   the four haystacks: [`RowFacts::native_title`], [`RowFacts::alias`], [`RowFacts::folder`],
///   [`RowFacts::placeholder`] — exactly the set `CatalogView::matches` has always promised.
/// - **[`FacetValue::Unrecognized`] matches nothing**, so a positive one empties the result and a
///   negated one keeps everything.
///
/// The score is computed from [`RowFacts::title`], [`RowFacts::branch`] and [`RowFacts::repo`]
/// only. A hit on the drawn title that no haystack carries can score but cannot bring a row in —
/// the filter is what `matches` already promised, and widening it silently would change what a
/// stored query means.
#[must_use]
pub fn evaluate(query: &Query, facts: &RowFacts<'_>) -> Option<RowMatch> {
    // AND across keys, OR within a key: every key with at least one positive term needs one of
    // its own terms to match.
    for key in FacetKey::ALL {
        let mut has_positive = false;
        let mut matched = false;
        for term in &query.terms {
            if term.key == key && !term.negated {
                has_positive = true;
                if term_matches(term, facts) {
                    matched = true;
                }
            }
        }
        if has_positive && !matched {
            return None;
        }
    }

    // Negation composes across keys as a plain AND of NOTs: every negated term must miss.
    if query
        .terms
        .iter()
        .any(|term| term.negated && term_excludes(term, facts))
    {
        return None;
    }

    // Free words AND, over the four haystacks `CatalogView::matches` has always promised.
    if !query.words.is_empty() {
        let native = facts.native_title.to_ascii_lowercase();
        let alias = facts.alias.map(str::to_ascii_lowercase);
        let folder = facts.folder.to_ascii_lowercase();
        let placeholder = facts.placeholder.map(str::to_ascii_lowercase);
        let every_word_found = query.words.iter().all(|word| {
            native.contains(word.as_str())
                || alias.as_deref().is_some_and(|a| a.contains(word.as_str()))
                || folder.contains(word.as_str())
                || placeholder
                    .as_deref()
                    .is_some_and(|p| p.contains(word.as_str()))
        });
        if !every_word_found {
            return None;
        }
    }

    Some(score_row(query, facts))
}

/// Whether `facts` satisfies one term's own value, ignoring [`FacetTerm::negated`] — the caller
/// applies negation by inverting the reading of this predicate, which is also why an unknown
/// value ([`FacetValue::Unrecognized`], or an unknown [`RowFacts::age_millis`]) reads as "matches
/// nothing" here rather than special-cased at each call site: negating "matches nothing" is
/// exactly "matches everything", which is what `-st:zebra` and a negated age term on an ageless
/// row both need.
/// Whether a **negated** term rules this row out.
///
/// [`term_matches`] with one carve-out: a term whose value is [`FacetValue::Any`] constrains
/// nothing **negated or not**. `-b:` is a user who has typed a minus and a key and not yet said
/// what to exclude, and reading it as "exclude everything" empties the list mid-keystroke — which
/// is the exact flash `Any` was invented to prevent, reappearing on the negated half. The rule is
/// symmetric because the reason for it is: an unfinished term is not an instruction.
fn term_excludes(term: &FacetTerm, facts: &RowFacts<'_>) -> bool {
    !matches!(term.value, FacetValue::Any) && term_matches(term, facts)
}

fn term_matches(term: &FacetTerm, facts: &RowFacts<'_>) -> bool {
    match &term.value {
        FacetValue::States(states) => states.contains(&facts.state),
        FacetValue::Harnesses(harnesses) => harnesses.contains(&facts.harness),
        FacetValue::Age { op, millis } => facts.age_millis.is_some_and(|age| match op {
            AgeOp::Younger => age < *millis,
            AgeOp::Older => age > *millis,
        }),
        FacetValue::CryptPrefix(prefix) => facts
            .crypt_title
            .to_ascii_lowercase()
            .starts_with(prefix.as_str()),
        FacetValue::Badges(badges) => badges.iter().any(|badge| facts.badges.has(*badge)),
        FacetValue::Any => true,
        FacetValue::Unrecognized => false,
    }
}

/// Scores an already-kept row: the per-word best weight across [`RowFacts::title`],
/// [`RowFacts::branch`] and [`RowFacts::repo`], summed across words, plus every title span any
/// word actually hit (independent of which weight tier won).
fn score_row(query: &Query, facts: &RowFacts<'_>) -> RowMatch {
    let folded_title = facts.title.to_ascii_lowercase();
    let folded_branch = facts.branch.map(str::to_ascii_lowercase);
    let folded_repo = facts.repo.map(str::to_ascii_lowercase);

    let mut score: u32 = 0;
    let mut title_spans: Vec<MatchSpan> = Vec::new();
    let mut hit_branch = false;
    let mut hit_repo = false;

    for word in &query.words {
        for (start, matched) in folded_title.match_indices(word.as_str()) {
            title_spans.push(MatchSpan {
                start,
                end: start + matched.len(),
            });
        }

        let title_weight = title_weight_for(&folded_title, word);
        let branch_weight = folded_branch
            .as_deref()
            .filter(|branch| branch.contains(word.as_str()))
            .map_or(0, |_| WEIGHT_BRANCH);
        let repo_weight = folded_repo
            .as_deref()
            .filter(|repo| repo.contains(word.as_str()))
            .map_or(0, |_| WEIGHT_REPO);

        let best = title_weight.max(branch_weight).max(repo_weight);
        score += best;
        if best > 0 && best == branch_weight {
            hit_branch = true;
        } else if best > 0 && best == repo_weight {
            hit_repo = true;
        }
    }

    let mut fields = Vec::new();
    if hit_branch {
        fields.push(MatchField::Branch);
    }
    if hit_repo {
        fields.push(MatchField::Repo);
    }

    RowMatch {
        score,
        title_spans: merge_spans(title_spans),
        fields,
    }
}

/// The best title weight one word earns: prefix, else word-start, else substring, else none.
/// "Word start" is a match preceded by a non-alphanumeric character (or, equivalently, by
/// nothing — but that case is always caught by the prefix check first).
fn title_weight_for(folded_title: &str, word: &str) -> u32 {
    if folded_title.starts_with(word) {
        return WEIGHT_TITLE_PREFIX;
    }
    let word_start = folded_title.match_indices(word).any(|(idx, _)| {
        idx > 0
            && folded_title[..idx]
                .chars()
                .next_back()
                .is_some_and(|ch| !ch.is_alphanumeric())
    });
    if word_start {
        return WEIGHT_TITLE_WORD_START;
    }
    if folded_title.contains(word) {
        return WEIGHT_TITLE_SUBSTRING;
    }
    0
}

/// Sorts and merges overlapping or touching spans into the minimal covering set.
fn merge_spans(mut spans: Vec<MatchSpan>) -> Vec<MatchSpan> {
    spans.sort();
    let mut merged: Vec<MatchSpan> = Vec::with_capacity(spans.len());
    for span in spans {
        match merged.last_mut() {
            Some(last) if span.start <= last.end => {
                last.end = last.end.max(span.end);
            }
            _ => merged.push(span),
        }
    }
    merged
}

// ---- ordering ----------------------------------------------------------------------------------

/// Which order the Finder puts its rows in.
///
/// **Two states, and no third.** A picker with five sort modes is a picker nobody can predict; the
/// only two orders that answer real questions are "what did I mean" and "what did I touch last".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FinderSort {
    /// Best match first — the default, and what every open starts at.
    #[default]
    Match,
    /// Newest activity first, whatever the query scored.
    Age,
}

impl FinderSort {
    /// Both orders, in the order the toggle cycles them.
    pub const ALL: [Self; 2] = [Self::Match, Self::Age];

    /// The other one. A toggle, not a cycle: there is nothing for a third press to reach.
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Match => Self::Age,
            Self::Age => Self::Match,
        }
    }
}

/// The total order one row sorts by, smallest first.
///
/// Field order **is** comparison order (`derive(Ord)` on a struct compares field by field), which
/// is why this is a struct with four named fields rather than an anonymous tuple: the tuple would
/// have exactly the same behaviour and would have to be read as a puzzle.
///
/// Ties beyond the last field keep the Catalog's own read order, because callers sort **stably** —
/// the same promise `finder_cards` has made since wave 23.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SortKey {
    /// `u32::MAX - score` under [`FinderSort::Match`], and a constant `0` under
    /// [`FinderSort::Age`]. Complemented rather than negated so the field stays unsigned and the
    /// derived ascending `Ord` puts the *best* score first.
    pub rank: u32,
    /// `true` for a row with no age at all. `false < true`, so every dated row leads every undated
    /// one — there is no honest place to file "we do not know" *inside* an ordering by time, and
    /// putting it first would hand the top of the list to the rows carrying the least information.
    pub undated: bool,
    /// Milliseconds since activity, ascending — newest first. `0` when `undated`.
    pub age_millis: i64,
    /// The ASCII-folded drawn title, so `Zeta` and `alpha` sort the way a human reads them —
    /// and **empty for an undated row**.
    ///
    /// The empty case is the third tiebreak declining to break a tie it has no standing to
    /// (`ADR-0016`): two rows the Catalog gives no activity stamp for are already equal by every
    /// fact this key holds, and "we do not know when either happened" is not an earned reason to
    /// alphabetize them. Left equal here, they fall through to the caller's **stable** sort and
    /// keep the Catalog's own read order — which is what `CatalogView::finder_cards` has promised
    /// since wave 23 and what `the_finder_is_ordered_newest_first_and_files_every_undated_session
    /// _last` pins. An undated row's title is therefore only ever compared against a *dated*
    /// row's, where `undated` has already decided the comparison anyway.
    ///
    /// Blanked **here**, in the one place the order is decided, rather than worked around by a
    /// caller writing its own comparator: this type's whole contract is that field order *is*
    /// comparison order, and a caller that disagrees with its derived `Ord` is a second authority
    /// on the answer.
    pub title: String,
}

/// The key one row sorts by.
///
/// Under [`FinderSort::Age`] the score is dropped entirely rather than demoted, which is the whole
/// point of the toggle: "newest first" must mean newest first, not "newest first among equally
/// good matches".
#[must_use]
pub fn sort_key(sort: FinderSort, score: u32, age_millis: Option<i64>, title: &str) -> SortKey {
    let rank = match sort {
        FinderSort::Match => u32::MAX - score,
        FinderSort::Age => 0,
    };
    SortKey {
        rank,
        undated: age_millis.is_none(),
        age_millis: age_millis.unwrap_or(0),
        // Empty for an undated row — see `SortKey::title`. Not a shortcut: it is the third
        // tiebreak declining a tie it has no standing to break.
        title: if age_millis.is_none() {
            String::new()
        } else {
            title.to_ascii_lowercase()
        },
    }
}

// ---- enrichment: what a probe answered, and which folder is worth one --------------------------

/// What one folder probe answered.
///
/// Two facts, both cheap, both about the folder and not about the Session: whether it is there,
/// and which repository it belongs to. [`RepoRoot`] is reused verbatim (M6) so a `git` failure
/// partway up an ancestor walk stays distinguishable from every ancestor answering "not a
/// repository" — the Finder needs that distinction for exactly the reason `plan` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderFacts {
    /// Whether the folder is there **as a directory** — `is_dir`, not `exists`, the same rule
    /// `Shell::facts_for` states: a pane starts *in* a directory.
    pub exists: bool,
    /// Which repository it belongs to, three-state.
    pub repo_root: RepoRoot,
}

impl FolderFacts {
    /// The repository's own name — the last component of [`RepoRoot::Root`] — or `None` when the
    /// probe did not resolve one.
    ///
    /// `None` for [`RepoRoot::NotARepository`] and [`RepoRoot::Unknown`] alike, and for a root
    /// whose path has no final component: the `repo` rank weight then simply does not apply.
    /// Exhaustive, no `_` arm.
    #[must_use]
    pub fn repo_name(&self) -> Option<&str> {
        match &self.repo_root {
            RepoRoot::Root(path) => path.file_name().and_then(|name| name.to_str()),
            RepoRoot::NotARepository | RepoRoot::Unknown => None,
        }
    }
}

/// The Finder's per-folder probe cache, for one opening of the overlay.
///
/// # The seam this type exists to be
///
/// Probes land on a **tick**; the user types on a **keystroke**. If a probe that landed between
/// two keystrokes could change what is filtered or how it ranks, the row under the caret would
/// move while the caret stood still — the one thing a picker may never do.
///
/// So facts land in two stages. [`record`](Self::record) puts a fact in, where only
/// [`all`](Self::all) can see it; [`publish`](Self::publish) makes it visible to
/// [`published`](Self::published). Filtering and ranking read `published`; a row's own line 2
/// reads `all`. The shell publishes on a Finder **keystroke** and never on a tick, so:
///
/// - the set of rows and their order change only when the user acts, and
/// - a row already on screen still tells the truth about itself the moment agentlemancer learns it.
///
/// That split is deliberate and is the honest reading of "never reorder under the caret": *order*
/// is what the caret points into, and what a row *says about itself* is news.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Enrichment {
    /// Every folder probed, and whether its fact has been published yet.
    known: BTreeMap<PathBuf, (bool, FolderFacts)>,
}

impl Enrichment {
    /// An empty cache — nothing probed, nothing published.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            known: BTreeMap::new(),
        }
    }

    /// Records one probe's answer, **unpublished**.
    ///
    /// Idempotent by folder: a second answer for the same folder replaces the first and, if that
    /// first one was already published, stays published — a re-probe must not make a fact the user
    /// can already see disappear until the next keystroke.
    pub fn record(&mut self, folder: PathBuf, facts: FolderFacts) {
        let published = self.known.get(&folder).is_some_and(|(seen, _)| *seen);
        self.known.insert(folder, (published, facts));
    }

    /// Atomically replaces the facts for every Raised folder covered by `cards` from this tick's
    /// complete `repos` answers, and returns the number of distinct answered folders.
    ///
    /// The signature cannot represent an answers-only update: `cards` also names covered folders
    /// for which this tick has no answer, so missing and unresolved entries are withdrawn in the
    /// same operation while facts outside current coverage remain untouched. Duplicate folders
    /// collapse to one key and repository resolution keeps [`raised_folder_facts`]'s first-match
    /// semantics.
    ///
    /// ADR-0022's former forget-first shell wiring defeated ADR-0016's published/all seam by
    /// unpublishing a still-answered rank input between keystrokes. This replacement retains the
    /// published flag for covered keys that remain answered, updates their value to this tick's
    /// fact, leaves newly answered keys unpublished, and still preserves W1 by withdrawing every
    /// covered key this tick cannot answer. Markers continue to read [`Self::all`].
    pub fn replace_raised(&mut self, cards: &[Card], repos: &[RepoResolution]) -> usize {
        let coverage: BTreeSet<&Path> = cards.iter().map(|card| card.folder.as_path()).collect();
        let answers = raised_folder_facts(cards, repos);

        self.known.retain(|folder, _| {
            !coverage.contains(folder.as_path()) || answers.contains_key(folder)
        });
        for (folder, facts) in &answers {
            let published = self.known.get(folder).is_some_and(|(seen, _)| *seen);
            self.known
                .insert(folder.clone(), (published, facts.clone()));
        }
        answers.len()
    }

    /// Withdraws any recorded fact for `folder` — [`record`](Self::record)'s counterpart, for a
    /// caller whose *current* answer for a folder is "unresolved" rather than a fact to insert
    /// (`ADR-0022`, D2: an unprobed folder is neither present nor missing, and a caller that
    /// simply skips calling `record` this time leaves a **stale** fact from an earlier answer in
    /// place forever — the defect found in the first version of the Raised-Card
    /// wiring, where a folder observed gone on one tick and unanswerable on the next kept showing
    /// the earlier tick's gone-folder marker).
    ///
    /// Retained for callers that need one individual withdrawal. Continuously refreshed Raised
    /// facts use [`replace_raised`](Self::replace_raised), whose complete input cannot separate or
    /// reverse withdrawal and reconstruction. The Finder's own once-per-opening budgeted probes
    /// never call either withdrawal operation.
    ///
    /// A no-op when nothing was recorded for `folder`.
    pub fn forget(&mut self, folder: &Path) {
        self.known.remove(folder);
    }

    /// Makes every recorded fact visible to [`published`](Self::published).
    ///
    /// Called on a **query-mutating** Finder keystroke and nowhere else — see the type's own seam
    /// documentation for which keys those are and why.
    ///
    /// Returns nothing. An earlier version answered "did anything become visible", which no caller
    /// ever had a use for: the shell re-derives the rows every frame regardless, so there was no
    /// re-rank to skip. What is observable is [`published`](Self::published), and that is what the
    /// tests read.
    pub fn publish(&mut self) {
        for (seen, _facts) in self.known.values_mut() {
            *seen = true;
        }
    }

    /// The view **filtering and ranking** read: published facts only.
    #[must_use]
    pub const fn published(&self) -> EnrichedAsOf<'_> {
        EnrichedAsOf {
            enrichment: self,
            published_only: true,
        }
    }

    /// The view a row's **own line** reads: everything recorded, published or not.
    #[must_use]
    pub const fn all(&self) -> EnrichedAsOf<'_> {
        EnrichedAsOf {
            enrichment: self,
            published_only: false,
        }
    }

    /// Whether this folder has been probed at all — the eligibility test
    /// [`plan_enrichment`] applies, and the reason a probed-and-gone folder is never re-probed
    /// for the life of one Finder.
    #[must_use]
    pub fn is_known(&self, folder: &Path) -> bool {
        self.known.contains_key(folder)
    }

    /// How many folders have been probed.
    #[must_use]
    pub fn len(&self) -> usize {
        self.known.len()
    }

    /// Whether nothing has been probed at all.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }
}

/// W1's composition seam (`ADR-0022`): every Raised Card's own folder fact, as this tick's repo
/// resolution already answered it — the answer half [`Enrichment::replace_raised`] derives while
/// also receiving complete folder coverage, and which direct compatibility callers can feed to
/// [`Enrichment::record`], one call per entry, to give the Finder's `folder_missing` marker a
/// Raised row's own **free** fact, the same way a budgeted probe already feeds it for a
/// Catalog-only row (D1: no new probe, because `repos` is the very `Vec<RepoResolution>` the
/// shell already built for `reconcile` this tick).
///
/// **This is the seam the acceptance test drives, not a helper it skips past**
/// (`crates/agentlemancer-ui/tests/finder_raised_gone_folder.rs`): the test calls this function, applies
/// every entry of its result through the real, unmodified [`Enrichment::record`], and then reads
/// the real, unmodified `CatalogView::finder_cards`'s `folder_missing` field — proving the whole
/// chain from repo resolution to a drawn marker, not just this one function in isolation.
///
/// For each `card` in `cards`, finds the [`RepoResolution`] in `repos` whose
/// [`RepoResolution::folder`] equals `card.folder` (verbatim match — the same join key
/// `reconcile` itself uses) and asks [`repo_outcome_exists`] of its outcome:
///
/// - `Some(exists)` — insert `folder.clone() -> FolderFacts { exists, repo_root }`, `repo_root`
///   filled the same way [`RepoRoot`]'s own three states already read a [`RepoOutcome`]
///   elsewhere in this codebase (`RepoOutcome::Repository { root, .. }` maps to
///   `RepoRoot::Root(root)`; every other outcome that reaches this arm maps to
///   `RepoRoot::NotARepository`, since `Unresolved` never reaches this arm at all).
/// - `None` (no matching `RepoResolution`, or one whose outcome is
///   [`RepoOutcome::Unresolved`]) — **no entry**. `Enrichment::facts` already treats an absent
///   key as "not probed", never as `exists: false` — the same D2 rule the Finder's own budgeted
///   probes already obey, extended to this free source rather than given a second copy of the
///   rule to drift from.
///
/// Pure and total: reads only its two arguments, touches no I/O, and never panics on a `cards`
/// entry with no matching `repos` entry (that folder simply gets no entry either).
///
/// Implemented, not `todo!()` (R6/R9): this function is wired into
/// `crates/agentlemancer/src/run.rs`'s real tick loop, which that crate's own pre-existing
/// `#[cfg(test)]` suite (`run::tests::*`) exercises — a stub here would panic that whole suite
/// the moment the wiring reached it, exactly the wiring R6/R9 demanded.
#[must_use]
pub fn raised_folder_facts(
    cards: &[Card],
    repos: &[RepoResolution],
) -> BTreeMap<PathBuf, FolderFacts> {
    let mut facts = BTreeMap::new();
    for card in cards {
        let Some(resolution) = repos
            .iter()
            .find(|resolution| resolution.folder == card.folder)
        else {
            continue;
        };
        let Some(exists) = crate::reconcile::repo_outcome_exists(&resolution.outcome) else {
            continue;
        };
        let repo_root = match &resolution.outcome {
            crate::reconcile::RepoOutcome::Repository { root, .. } => RepoRoot::Root(root.clone()),
            crate::reconcile::RepoOutcome::PlainFolder
            | crate::reconcile::RepoOutcome::FolderGone
            | crate::reconcile::RepoOutcome::WorktreeLinkBroken { .. }
            | crate::reconcile::RepoOutcome::Unresolved { .. } => RepoRoot::NotARepository,
        };
        facts.insert(card.folder.clone(), FolderFacts { exists, repo_root });
    }
    facts
}

/// One consistent reading of an [`Enrichment`] — see that type's own seam documentation.
#[derive(Debug, Clone, Copy)]
pub struct EnrichedAsOf<'a> {
    enrichment: &'a Enrichment,
    published_only: bool,
}

impl EnrichedAsOf<'_> {
    /// What is known about `folder` in this reading, or `None` for "not probed, or not yet
    /// published" — which a caller must treat as **no data**, never as `exists: false`.
    #[must_use]
    pub fn facts(&self, folder: &Path) -> Option<&FolderFacts> {
        self.enrichment
            .known
            .get(folder)
            .filter(|(published, _)| *published || !self.published_only)
            .map(|(_, facts)| facts)
    }
}

/// How many folders one tick may probe while the Finder is open.
///
/// Each probe is one `is_dir` (free) plus, at most, one `git rev-parse` **process spawn** per
/// ancestor — the same order of cost `ADR-0013` measured for `wezterm cli get-text`, and bounded
/// the same way: a small cap, a wall-clock budget ([`ENRICHMENT_BUDGET_MILLIS`]), and a cache that
/// means each folder is paid for once per opening of the Finder. **No rotating cursor**, unlike
/// `ADR-0013` — [`plan_enrichment`] documents why one could never fire here.
///
/// Four, for `SCREEN_PROBES_PER_TICK`'s reason: a screenful of the Finder is about twenty rows, so
/// a fully cold Finder pays for itself over five ticks and every subsequent scroll is free.
pub const ENRICHMENT_PROBES_PER_TICK: usize = 4;

/// How long one tick may spend probing folders, in milliseconds.
///
/// [`ENRICHMENT_PROBES_PER_TICK`] bounds how many probes a tick *starts*; this bounds how long they
/// may keep it — the same two-part bound `ADR-0013` states for screen corroboration, and for the
/// same reason. The count alone is not a time bound: one probe is an `is_dir` plus, when that
/// answers yes, a `git rev-parse` **per ancestor**, so a Session eight directories deep inside a
/// non-repository costs eight process spawns for one folder. Four such folders on a slow disk is
/// not a tick anybody wants to pay for.
///
/// 200 ms, the value `gather::SCREEN_BUDGET_MILLIS` already uses, chosen for the same tick.
///
/// A tick that stops early leaves the folders it did not reach **unrecorded**, which is the honest
/// outcome: they read as "nobody looked" until a later tick reaches them, exactly like a folder the
/// cap deferred. Nothing is remembered about the stop.
pub const ENRICHMENT_BUDGET_MILLIS: u64 = 200;

/// Why a visible folder was not probed this tick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotEnriched {
    /// It is already in the cache — probed once per opening of the Finder, and that once has
    /// happened.
    AlreadyKnown,
    /// Eligible, but this tick's cap was already spent. It leads the next tick's plan, because the
    /// folders ahead of it are by then cached and no longer eligible ([`plan_enrichment`]).
    CapReached,
}

/// Which folders this tick probes, which it does not, and why.
///
/// Total over `visible`: every distinct folder handed in appears exactly once, in either
/// [`Self::probe`] or [`Self::declined`]. `gentle doctor` has no census for this — the Finder is not
/// open while `doctor` runs — but the shape is `ScreenProbePlan`'s on purpose, so the two cost
/// stories read the same way.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnrichmentPlan {
    /// The folders to probe, in the order to probe them.
    pub probe: Vec<PathBuf>,
    /// Every other distinct visible folder, with the reason it was passed over: the already-known
    /// ones first, in visible order, then the ones this tick's cap deferred.
    pub declined: Vec<(PathBuf, NotEnriched)>,
}

/// Decides which of the **currently drawn** rows' folders are worth a probe, capped.
///
/// `visible` is the folders of the rows on screen right now, in screen order, duplicates and all —
/// deduplicated here, first occurrence winning, so a Crypt with twelve Sessions costs one probe
/// rather than twelve. Nothing off screen is ever probed: a Catalog with four thousand entries
/// would otherwise spawn four thousand `git` processes to answer a question about twenty rows.
///
/// # There is no rotation, and none is needed
///
/// `ADR-0013`'s screen probing rotates because its eligible set does **not** shrink: a Card that
/// reads `Unknown` this tick reads `Unknown` next tick too, so without a cursor the same four
/// panes would be read every second forever and a fifth would starve.
///
/// This planner's eligible set shrinks **monotonically**, because every probe it hands out is
/// recorded in a cache that outlives the tick ([`Enrichment::is_known`]) and a folder is never
/// asked about twice. So the deferred folders are simply the front of next tick's list, and every
/// visible folder is answered within `ceil(n / cap)` ticks with no cursor at all. A rotation
/// cursor was written here first, and then measured: it could never fire, because the folders it
/// would have skipped past were exactly the ones already `AlreadyKnown`. It was removed rather
/// than documented, and this paragraph is what replaced it — the anti-starvation mechanism is the
/// **cache**, and saying so is the only version of this story that is true.
///
/// `cap` is a parameter rather than the constant so a test can pin the deferral with two;
/// production passes [`ENRICHMENT_PROBES_PER_TICK`].
#[must_use]
pub fn plan_enrichment(visible: &[PathBuf], enrichment: &Enrichment, cap: usize) -> EnrichmentPlan {
    let mut eligible: Vec<PathBuf> = Vec::new();
    let mut declined: Vec<(PathBuf, NotEnriched)> = Vec::new();
    let mut seen: Vec<&Path> = Vec::new();
    for folder in visible {
        if seen.contains(&folder.as_path()) {
            continue;
        }
        seen.push(folder.as_path());
        if enrichment.is_known(folder) {
            declined.push((folder.clone(), NotEnriched::AlreadyKnown));
        } else {
            eligible.push(folder.clone());
        }
    }

    let taken = cap.min(eligible.len());
    let mut probe = eligible;
    let deferred = probe.split_off(taken);
    declined.extend(
        deferred
            .into_iter()
            .map(|folder| (folder, NotEnriched::CapReached)),
    );
    EnrichmentPlan { probe, declined }
}

// ---- completion: the ghost, and the hint --------------------------------------------------------

/// The values `key` offers a typist, in the registry's own order — **untranslated**.
///
/// # Why these are not routed through the lexicon
///
/// They are not prose *about* the query language; they **are** the query language. `st:waiting` is
/// spelled `st:waiting` under the plain mode too, because the thing being spelled is
/// an input token that [`Query::parse`] has to recognize, not a word a surface chose to describe
/// something with. `ADR-0015`'s rule is about sentences agentlemancer writes; this is a list of the
/// things a user types. Translating it would produce a hint that teaches a query the parser
/// refuses.
///
/// **Empty for the two open-valued keys**, and the emptiness is the answer rather than a missing
/// entry: [`FacetKey::Crypt`] is a prefix of whatever the folders on this machine are called, and
/// [`FacetKey::Age`] is an operator and a span rather than a set. A surface that wants to say
/// something helpful about either says it in its own words (`agentlemancer_ui::render`'s
/// `finder_value_hint`, `Phrase::FinderHintAge` / `Phrase::FinderHintCrypt`).
///
/// Exhaustive, no `_` arm: a sixth key must decide what it offers.
#[must_use]
pub fn hint_values(key: FacetKey) -> Vec<&'static str> {
    match key {
        FacetKey::State => STATE_NAMES.into_iter().map(|(_, name)| name).collect(),
        // The **short** spellings, which is what `finder.toml`'s own
        // `values = ["cc", "oc", "om"]` row lists and what a 40-cell line has room for.
        // `parse_facet_value` accepts either spelling, so the longer one is reachable by anyone
        // who types it; it is simply not what is taught.
        FacetKey::Harness => HarnessKind::ALL
            .into_iter()
            .map(HarnessKind::short_name)
            .collect(),
        FacetKey::Age | FacetKey::Crypt => Vec::new(),
        FacetKey::Badge => BadgeFacet::ALL.into_iter().map(BadgeFacet::value).collect(),
    }
}

/// The **ghost**: advisory text the Finder draws after the query, never inserted until accepted
/// (`ADR-0018`).
///
/// Pure, total, and a function of the typed string and the registry alone — it never sees a row, a
/// Catalog or a frame, which is what makes "the ghost cannot reorder anything" structural rather
/// than a promise. `None` means there is nothing honest to suggest, and `Some` is always non-empty.
///
/// # The rule
///
/// Look at the **last whitespace-delimited token** of `raw` (a `raw` that is empty or ends in
/// whitespace has an empty one). Strip a single leading `-`, exactly as [`Query::parse`] does.
/// Then:
///
/// - **No colon yet** — the candidates are the **canonical keys** ([`FacetKey::key`]), filtered by
///   case-folded prefix. The ghost is their longest common prefix beyond what was typed, plus a
///   `:` **only when exactly one candidate survives** (until then agentlemancer does not know which key
///   it would be terminating).
/// - **A colon, and a registered key before it** — the candidates are that key's own closed value
///   set ([`hint_values`]), filtered the same way. The ghost is their longest common prefix beyond
///   what was typed. A key with no closed set ([`FacetKey::Crypt`], [`FacetKey::Age`]) ghosts
///   nothing.
/// - **Anything else** is free text and ghosts nothing.
///
/// # What falls out of that rule, rather than being special-cased
///
/// - **An empty value never ghosts.** `st:` leaves all six states standing, whose common prefix is
///   empty. That is the completion half of `finder.toml`'s `empty_value = "no constraint"`: a
///   colon the user has just typed neither narrows the list nor pressures them towards a value.
///   The **hint line** is what speaks there ([`hint_key`]).
/// - **An ambiguous prefix ghosts only as far as it is certain.** `b:s` leaves `shadowrealm` and
///   `superseded`, which share nothing past the `s` already typed, so nothing is drawn. There is no
///   candidate ring and no cycling — see `ADR-0018`.
/// - **An impossible value ghosts nothing.** `st:zebra` has no candidates; the token is already
///   drawn in `role.danger` ([`TokenRole::InvalidValue`]) and a suggestion on top of red would be
///   two answers to one question.
/// - **Aliases never ghost**, in either position: `rep` suggests nothing even though `repo` is
///   registered, and `st` ghosts `ate:` (the *canonical* key) rather than a colon. The ghost
///   teaches the registry's own spelling; a user who knows the short form does not need it.
#[must_use]
pub fn ghost(raw: &str) -> Option<String> {
    let token = last_token(raw);
    match token.find(':') {
        None => {
            // No colon yet: the candidates are the canonical keys, case-folded prefix.
            let folded = token.to_ascii_lowercase();
            let candidates: Vec<&str> = FacetKey::ALL
                .into_iter()
                .map(FacetKey::key)
                .filter(|key| key.starts_with(folded.as_str()))
                .collect();
            if candidates.is_empty() {
                return None;
            }
            let common = common_prefix(&candidates);
            // Safe: every candidate starts with `folded`, so their common prefix does too.
            let mut suggestion = common[folded.len()..].to_owned();
            if candidates.len() == 1 {
                // Exactly one candidate survives, so the `:` it would be terminating is known.
                suggestion.push(':');
            }
            if suggestion.is_empty() {
                None
            } else {
                Some(suggestion)
            }
        }
        Some(colon) => {
            // A colon: only a registered key before it (canonical or alias) earns a value
            // candidate set; anything else is free text and ghosts nothing.
            let key_str = &token[..colon];
            let value_str = &token[colon + 1..];
            let key = FacetKey::from_token(key_str)?;
            let folded_value = value_str.to_ascii_lowercase();
            let candidates: Vec<&str> = hint_values(key)
                .into_iter()
                .filter(|value| value.starts_with(folded_value.as_str()))
                .collect();
            if candidates.is_empty() {
                return None;
            }
            let common = common_prefix(&candidates);
            // Safe: every candidate starts with `folded_value`, so their common prefix does too.
            let suggestion = common[folded_value.len()..].to_owned();
            if suggestion.is_empty() {
                None
            } else {
                Some(suggestion)
            }
        }
    }
}

/// Which registered key's values the Finder's key line should teach, or `None` (`ADR-0018`).
///
/// `finder.toml`'s `hint_line`, made precise: **the last token is a registered key, a colon, and
/// nothing else** — `st:`, `-b:`, `crypt:`. That is the one moment a user has said which question
/// they are asking and not yet said anything about the answer, and it is the moment [`ghost`] is
/// structurally silent (every value of that key is still standing, so their common prefix is
/// empty). The two are complements: where one speaks, the other does not.
///
/// A leading `-` is stripped first, like everywhere else — a negated question is the same question.
/// A **non-empty** value returns `None`: the user has started answering, and the rows below are now
/// a better answer than a list of everything they could have typed.
#[must_use]
pub fn hint_key(raw: &str) -> Option<FacetKey> {
    let token = last_token(raw);
    let colon = token.find(':')?;
    let key_str = &token[..colon];
    let value_str = &token[colon + 1..];
    if value_str.is_empty() {
        FacetKey::from_token(key_str)
    } else {
        None
    }
}

/// The last whitespace-delimited token of `raw`, with a single leading `-` stripped — shared by
/// [`ghost`] and [`hint_key`] so the negation rule cannot drift between the two.
///
/// A `raw` that is empty or ends in ASCII whitespace has an empty last token, matching
/// [`Query::parse`]'s own splitting: a trailing space starts a fresh, still-empty word.
fn last_token(raw: &str) -> &str {
    let token = match raw.rfind(|c: char| c.is_ascii_whitespace()) {
        Some(index) => &raw[index + 1..],
        None => raw,
    };
    token.strip_prefix('-').unwrap_or(token)
}

/// The longest common byte-prefix of `candidates`, which must be non-empty.
///
/// Every caller here draws `candidates` from a closed, all-ASCII registry (`FacetKey::key`,
/// [`hint_values`]), so a byte-wise comparison never lands inside a multibyte character.
fn common_prefix<'a>(candidates: &[&'a str]) -> &'a str {
    let Some((first, rest)) = candidates.split_first() else {
        return "";
    };
    let mut len = first.len();
    for other in rest {
        let agree = first
            .bytes()
            .zip(other.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        len = len.min(agree);
    }
    &first[..len]
}

#[cfg(test)]
mod tests {
    use super::{
        AgeOp, BARE_AGE_OP, BadgeFacet, ENRICHMENT_BUDGET_MILLIS, ENRICHMENT_PROBES_PER_TICK,
        EnrichedAsOf, Enrichment, FacetKey, FacetValue, FinderSort, FolderFacts, MatchField,
        MatchSpan, NotEnriched, Query, RowBadges, RowFacts, TokenRole, WEIGHT_BRANCH, WEIGHT_REPO,
        WEIGHT_TITLE_PREFIX, WEIGHT_TITLE_SUBSTRING, WEIGHT_TITLE_WORD_START, evaluate,
        plan_enrichment, sort_key, tokenize,
    };
    use crate::domain::{
        Card, CardId, CardLineage, CardState, HarnessKind, SessionId, StateReason,
    };
    use crate::plan::RepoRoot;
    use crate::reconcile::{RepoOutcome, RepoResolution};
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    // ---- fixtures -----------------------------------------------------------------------------

    fn facts<'a>(title: &'a str, folder: &'a str) -> RowFacts<'a> {
        RowFacts {
            title,
            native_title: title,
            alias: None,
            folder,
            placeholder: None,
            crypt_title: "proj",
            branch: None,
            repo: None,
            state: CardState::Idle,
            harness: HarnessKind::ClaudeCode,
            badges: RowBadges::default(),
            age_millis: Some(0),
        }
    }

    fn kept(query: &str, row: &RowFacts<'_>) -> bool {
        evaluate(&Query::parse(query), row).is_some()
    }

    fn score(query: &str, row: &RowFacts<'_>) -> u32 {
        let Some(hit) = evaluate(&Query::parse(query), row) else {
            panic!("`{query}` was expected to keep this row");
        };
        hit.score
    }

    /// The one hit `query` produced for `row`, or a failure saying it produced none.
    fn hit_of(query: &str, row: &RowFacts<'_>) -> super::RowMatch {
        let Some(hit) = evaluate(&Query::parse(query), row) else {
            panic!("`{query}` was expected to keep this row");
        };
        hit
    }

    // ---- the registry -------------------------------------------------------------------------

    #[test]
    fn every_facet_key_variant_is_in_all() {
        for key in FacetKey::ALL {
            // Exhaustive, no `_` arm: a sixth key fails to compile here, and a sixth key missing
            // from `ALL` fails this assertion (the H4 shape).
            let listed = match key {
                FacetKey::State
                | FacetKey::Harness
                | FacetKey::Age
                | FacetKey::Crypt
                | FacetKey::Badge => FacetKey::ALL.contains(&key),
            };
            assert!(listed, "{key:?}");
        }
        assert_eq!(FacetKey::ALL.len(), 5);
    }

    #[test]
    fn every_badge_facet_variant_is_in_all() {
        for badge in BadgeFacet::ALL {
            let listed = match badge {
                BadgeFacet::Shadowrealm
                | BadgeFacet::Detached
                | BadgeFacet::Contested
                | BadgeFacet::Superseded
                | BadgeFacet::Buried
                | BadgeFacet::Raised
                | BadgeFacet::Worktree
                | BadgeFacet::Lineage => BadgeFacet::ALL.contains(&badge),
            };
            assert!(listed, "{badge:?}");
        }
        assert_eq!(BadgeFacet::ALL.len(), 8);
    }

    #[test]
    fn every_finder_sort_variant_is_in_all() {
        for sort in FinderSort::ALL {
            let listed = match sort {
                FinderSort::Match | FinderSort::Age => FinderSort::ALL.contains(&sort),
            };
            assert!(listed, "{sort:?}");
        }
    }

    #[test]
    fn aliases_are_unique_across_the_registry() {
        // `finder.toml`: "Aliases are unique across the whole registry, checked at startup: a
        // collision is a load error, not a race." The registry is a `const` here, so the check is
        // a test rather than a startup cost — but it is the same check.
        let mut spellings: BTreeSet<&str> = BTreeSet::new();
        let mut count = 0;
        for key in FacetKey::ALL {
            for spelling in std::iter::once(key.key()).chain(key.aliases().iter().copied()) {
                spellings.insert(spelling);
                count += 1;
            }
        }
        assert_eq!(spellings.len(), count, "two facets share a spelling");
    }

    #[test]
    fn a_key_is_recognized_exactly_never_by_prefix() {
        assert_eq!(FacetKey::from_token("state"), Some(FacetKey::State));
        assert_eq!(FacetKey::from_token("st"), Some(FacetKey::State));
        assert_eq!(FacetKey::from_token("ST"), Some(FacetKey::State));
        assert_eq!(FacetKey::from_token("repo"), Some(FacetKey::Crypt));
        // A *prefix* of a key is not that key: `sta` is not `state`.
        assert_eq!(FacetKey::from_token("sta"), None);
        assert_eq!(FacetKey::from_token("harnes"), None);
        assert_eq!(FacetKey::from_token("nonsense"), None);
    }

    #[test]
    fn six_of_the_eight_badges_are_reachable_only_on_raised_rows() {
        let catalog_wide: Vec<BadgeFacet> = BadgeFacet::ALL
            .into_iter()
            .filter(|badge| !badge.only_on_raised_rows())
            .collect();
        assert_eq!(
            catalog_wide,
            vec![BadgeFacet::Superseded, BadgeFacet::Buried],
            "only Superseded and Buried are facts the Catalog itself knows"
        );
    }

    // ---- parsing ------------------------------------------------------------------------------

    #[test]
    fn an_empty_query_parses_to_nothing_at_all() {
        assert!(Query::parse("").is_empty());
        assert!(Query::parse("   ").is_empty());
        assert!(!Query::parse("   ").has_free_text());
    }

    #[test]
    fn free_words_are_folded_and_kept_in_order() {
        let query = Query::parse("Alpha  BETA");
        assert!(
            query.terms.is_empty(),
            "expected `query.terms` to be empty, got {:?}",
            query.terms
        );
        assert_eq!(query.words, vec!["alpha".to_owned(), "beta".to_owned()]);
        assert!(query.has_free_text());
    }

    #[test]
    fn a_registered_key_becomes_a_term_and_leaves_no_free_word_behind() {
        let query = Query::parse("st:waiting");
        assert!(query.words.is_empty(), "the token was consumed as a facet");
        assert_eq!(query.terms.len(), 1);
        let term = &query.terms[0];
        assert_eq!(term.key, FacetKey::State);
        assert!(!term.negated);
        assert_eq!(term.typed, "waiting");
        assert_eq!(term.value, FacetValue::States(vec![CardState::Waiting]));
        assert!(!query.has_free_text());
    }

    #[test]
    fn a_value_matches_by_case_folded_prefix() {
        assert_eq!(
            Query::parse("st:WAI").terms[0].value,
            FacetValue::States(vec![CardState::Waiting])
        );
        assert_eq!(
            Query::parse("b:sup").terms[0].value,
            FacetValue::Badges(vec![BadgeFacet::Superseded])
        );
    }

    #[test]
    fn a_prefix_that_selects_several_values_keeps_all_of_them() {
        // `b` is a prefix of exactly one badge; `s` of two. OR within a key is what makes this
        // one term rather than a parse error.
        assert_eq!(
            Query::parse("badge:s").terms[0].value,
            FacetValue::Badges(vec![BadgeFacet::Shadowrealm, BadgeFacet::Superseded])
        );
    }

    #[test]
    fn every_closed_value_key_answers_an_impossible_value_the_same_way() {
        // One rule, no exceptions (`ADR-0016`). All three keys with a closed value set answer
        // `Unrecognized` — which matches nothing and draws in `role.danger` — so a user who
        // mistypes a badge is owed the same red as one who mistypes a state. `crypt:` is
        // deliberately not in this list: its values are open, so there is no list to be wrong
        // against and it can never be `Unrecognized`.
        for token in ["st:zebra", "h:zebra", "b:zebra"] {
            assert_eq!(
                Query::parse(token).terms[0].value,
                FacetValue::Unrecognized,
                "{token}"
            );
        }
    }

    #[test]
    fn every_key_but_age_answers_an_empty_value_by_constraining_nothing() {
        // The other half of the same rule, and the reason it is not simply "no match is an
        // error": a half-typed facet must not narrow while the user is still typing.
        for token in ["st:", "h:", "b:", "c:"] {
            assert_eq!(
                Query::parse(token).terms[0].value,
                FacetValue::Any,
                "{token} constrains nothing"
            );
        }
        // `a:` is the single exception and answers for itself — see
        // `an_empty_age_value_is_the_widest_span_and_still_drops_an_undated_row`.
        assert_ne!(Query::parse("a:").terms[0].value, FacetValue::Any);
    }

    #[test]
    fn a_registered_key_with_an_impossible_value_is_unrecognized_not_an_error() {
        assert_eq!(
            Query::parse("st:zebra").terms[0].value,
            FacetValue::Unrecognized
        );
        assert_eq!(
            Query::parse("a:soon").terms[0].value,
            FacetValue::Unrecognized
        );
        assert!(
            Query::parse("st:zebra").words.is_empty(),
            "expected an empty result"
        );
    }

    #[test]
    fn an_unknown_key_is_free_text_and_never_an_error() {
        let query = Query::parse("nonsense:value");
        assert!(
            query.terms.is_empty(),
            "expected `query.terms` to be empty, got {:?}",
            query.terms
        );
        assert_eq!(query.words, vec!["nonsense:value".to_owned()]);
    }

    #[test]
    fn a_key_with_no_value_yet_constrains_nothing() {
        // Half-typed. Narrowing here would make the list jump under the user on every colon.
        let query = Query::parse("st:");
        assert_eq!(query.terms.len(), 1);
        assert_eq!(query.terms[0].value, FacetValue::Any);
    }

    #[test]
    fn an_empty_value_keeps_every_row_including_one_wearing_no_badge_at_all() {
        // The bug this pins, and the reason `Any` is its own value rather than "all eight
        // badges": a row with no badge is a row `b:` must still keep. Asserted as **kept rows**,
        // because the earlier version of this test read the `FacetValue` and never noticed that
        // the value it was satisfied with dropped every untracked, unburied row in the Catalog.
        let bare = facts("nothing special", "/w/proj");
        assert_eq!(bare.badges, RowBadges::default(), "wears no badge at all");
        for token in ["st:", "h:", "b:", "c:", "badge:", "crypt:"] {
            assert!(kept(token, &bare), "`{token}` must constrain nothing");
        }

        let mut badged = facts("tracked", "/w/proj");
        badged.badges.raised = true;
        for token in ["st:", "h:", "b:"] {
            assert!(kept(token, &badged), "`{token}`");
        }
    }

    #[test]
    fn a_negated_empty_value_constrains_nothing_either() {
        // The rule is symmetric because its reason is: an unfinished term is not an instruction.
        // Reading `-b:` as "exclude everything" empties the list on the keystroke *before* the
        // user says what to exclude — the same mid-typing flash `Any` exists to prevent, on the
        // negated half. Asserted as kept rows, like its positive sibling.
        let bare = facts("nothing special", "/w/proj");
        let mut badged = facts("tracked", "/w/proj");
        badged.badges.raised = true;
        for token in ["-b:", "-badge:", "-st:", "-h:", "-c:"] {
            assert!(kept(token, &bare), "`{token}` must exclude nothing");
            assert!(kept(token, &badged), "`{token}` must exclude nothing");
        }
        // And a negated term that *is* finished still excludes, so the carve-out is exactly the
        // empty case and not a hole in negation.
        assert!(!kept("-b:raised", &badged));
        assert!(kept("-b:raised", &bare));
    }

    #[test]
    fn a_leading_hyphen_negates_only_a_registered_facet() {
        let negated = Query::parse("-st:dead");
        assert_eq!(negated.terms.len(), 1);
        assert!(negated.terms[0].negated);
        assert!(
            negated.words.is_empty(),
            "expected `negated.words` to be empty, got {:?}",
            negated.words
        );

        // Not a facet, so the hyphen is part of the word: paths, branches and flags start with
        // one, and a query surface that ate them could not find `--no-auto-start`.
        let word = Query::parse("--no-auto-start");
        assert!(
            word.terms.is_empty(),
            "expected `word.terms` to be empty, got {:?}",
            word.terms
        );
        assert_eq!(word.words, vec!["--no-auto-start".to_owned()]);
        let unknown = Query::parse("-nonsense:value");
        assert!(
            unknown.terms.is_empty(),
            "expected `unknown.terms` to be empty, got {:?}",
            unknown.terms
        );
        assert_eq!(unknown.words, vec!["-nonsense:value".to_owned()]);
    }

    #[test]
    fn a_harness_is_named_by_its_wire_name_or_its_short_form() {
        assert_eq!(
            Query::parse("h:cc").terms[0].value,
            FacetValue::Harnesses(vec![HarnessKind::ClaudeCode])
        );
        assert_eq!(
            Query::parse("h:opencode").terms[0].value,
            FacetValue::Harnesses(vec![HarnessKind::Opencode])
        );
        assert_eq!(
            Query::parse("h:cl").terms[0].value,
            FacetValue::Harnesses(vec![HarnessKind::ClaudeCode])
        );
    }

    #[test]
    fn a_bare_age_span_means_younger_than() {
        assert_eq!(BARE_AGE_OP, AgeOp::Younger);
        let hour = 60 * 60 * 1000;
        assert_eq!(
            Query::parse("a:2w").terms[0].value,
            FacetValue::Age {
                op: AgeOp::Younger,
                millis: 14 * 24 * hour,
            }
        );
        // The *values* are equal; the whole `Query`s are not, and must not be —
        // `FacetTerm::typed` keeps the literal so the query line is drawn as it was written
        // (`finder.toml`: matching folds, the query does not).
        assert_eq!(
            Query::parse("a:2w").terms[0].value,
            Query::parse("a:<2w").terms[0].value
        );
        assert_eq!(Query::parse("a:2w").terms[0].typed, "2w");
        assert_eq!(Query::parse("a:<2w").terms[0].typed, "<2w");
        assert_ne!(Query::parse("a:2w"), Query::parse("a:<2w"));
        assert_eq!(
            Query::parse("a:>3d").terms[0].value,
            FacetValue::Age {
                op: AgeOp::Older,
                millis: 3 * 24 * hour,
            }
        );
        assert_eq!(
            Query::parse("a:90m").terms[0].value,
            FacetValue::Age {
                op: AgeOp::Younger,
                millis: 90 * 60 * 1000,
            }
        );
    }

    #[test]
    fn the_crypt_value_is_an_open_prefix_and_is_never_unrecognized() {
        assert_eq!(
            Query::parse("c:AGM").terms[0].value,
            FacetValue::CryptPrefix("agm".to_owned())
        );
        assert_eq!(
            Query::parse("crypt:nothing-like-this").terms[0].value,
            FacetValue::CryptPrefix("nothing-like-this".to_owned()),
            "there is no list of Crypts to be wrong about"
        );
    }

    // ---- the query line's colours ---------------------------------------------------------------

    #[test]
    fn tokenize_covers_every_non_space_byte_exactly_once_in_order() {
        let raw = "  st:waiting  -h:cc  hello ";
        let tokens = tokenize(raw);
        assert!(!tokens.is_empty(), "`tokens` must not be empty");
        let mut previous_end = 0;
        let mut covered = 0;
        for token in &tokens {
            assert!(token.start >= previous_end, "runs overlap or go backwards");
            assert!(token.end > token.start, "a run is empty");
            assert!(raw.is_char_boundary(token.start) && raw.is_char_boundary(token.end));
            covered += token.end - token.start;
            previous_end = token.end;
        }
        let non_space = raw.chars().filter(|ch| !ch.is_whitespace()).count();
        assert_eq!(
            covered, non_space,
            "every non-space byte is in exactly one run"
        );
    }

    #[test]
    fn the_key_the_negation_and_the_value_are_three_separate_runs() {
        let tokens = tokenize("-st:waiting");
        let roles: Vec<TokenRole> = tokens.iter().map(|token| token.role).collect();
        assert_eq!(
            roles,
            vec![
                TokenRole::Negation,
                TokenRole::FacetKey,
                TokenRole::StateValue(CardState::Waiting),
            ]
        );
    }

    #[test]
    fn each_value_kind_gets_its_own_role() {
        let role_of = |raw: &str| match tokenize(raw).last() {
            Some(token) => token.role,
            None => panic!("`{raw}` produced no runs at all"),
        };
        assert_eq!(role_of("h:cc"), TokenRole::HarnessValue);
        assert_eq!(role_of("c:proj"), TokenRole::CryptValue);
        assert_eq!(role_of("a:2w"), TokenRole::OtherValue);
        assert_eq!(role_of("b:worktree"), TokenRole::OtherValue);
        assert_eq!(role_of("st:zebra"), TokenRole::InvalidValue);
        assert_eq!(role_of("hello"), TokenRole::FreeText);
        assert_eq!(role_of("nonsense:value"), TokenRole::FreeText);
    }

    // ---- filtering ------------------------------------------------------------------------------

    #[test]
    fn an_empty_query_keeps_every_row_with_no_score() {
        let row = facts("anything", "/w/proj");
        let hit = hit_of("", &row);
        assert_eq!(hit.score, 0);
        assert!(
            hit.title_spans.is_empty(),
            "expected `hit.title_spans` to be empty, got {:?}",
            hit.title_spans
        );
    }

    #[test]
    fn free_words_and_together() {
        let mut row = facts("wave thirty two", "/w/proj");
        row.native_title = "wave thirty two";
        assert!(kept("wave two", &row));
        assert!(!kept("wave nine", &row));
    }

    #[test]
    fn free_text_folds_case_on_both_sides() {
        let row = facts("Wave Thirty", "/w/proj");
        assert!(kept("WAVE", &row));
        assert!(kept("wave", &row));
    }

    #[test]
    fn free_text_matches_the_folder_and_the_alias_as_well_as_the_native_title() {
        let mut row = facts("untitled", "/w/scratch/notes");
        row.alias = Some("my thing");
        assert!(kept("scratch", &row), "the folder is a haystack");
        assert!(kept("thing", &row), "the alias is a haystack");
    }

    #[test]
    fn a_row_drawn_as_no_title_is_findable_by_that_text() {
        // Wave 30's rule: what is drawn is searchable.
        let mut row = facts("", "");
        row.native_title = "";
        row.placeholder = Some("(no title)");
        assert!(kept("no title", &row));
    }

    #[test]
    fn terms_and_across_keys_and_or_within_a_key() {
        let mut row = facts("thing", "/w/proj");
        row.state = CardState::Waiting;
        row.harness = HarnessKind::Opencode;

        assert!(kept("st:waiting h:oc", &row), "both hold");
        assert!(!kept("st:waiting h:cc", &row), "AND across keys");
        assert!(kept("h:cc h:oc", &row), "OR within a key");
        assert!(kept("st:busy st:waiting", &row), "OR within a key");
        assert!(!kept("st:busy st:idle", &row));
    }

    #[test]
    fn a_negated_term_drops_the_row_whatever_else_matched() {
        let mut row = facts("thing", "/w/proj");
        row.state = CardState::Dead;
        assert!(kept("thing", &row));
        assert!(!kept("thing -st:dead", &row));
        assert!(!kept("-st:dead", &row));
        row.state = CardState::Idle;
        assert!(kept("thing -st:dead", &row));
    }

    #[test]
    fn an_unrecognized_value_matches_nothing_and_its_negation_matches_everything() {
        let row = facts("thing", "/w/proj");
        assert!(!kept("st:zebra", &row));
        assert!(kept("-st:zebra", &row));
    }

    #[test]
    fn state_unknown_matches_a_buried_row_and_state_dead_does_not() {
        // The facet never claims knowledge agentlemancer does not have: a buried Session's state is
        // `Unknown` structurally, so `st:unknown` finds it and `st:dead` cannot.
        let mut buried = facts("gone", "/w/proj");
        buried.state = CardState::Unknown;
        buried.badges.buried = true;
        assert!(kept("st:unknown", &buried));
        assert!(!kept("st:dead", &buried));

        let mut raised_dead = facts("finished", "/w/proj");
        raised_dead.state = CardState::Dead;
        raised_dead.badges.raised = true;
        assert!(kept("st:dead", &raised_dead));
        assert!(!kept("st:unknown", &raised_dead));
    }

    #[test]
    fn a_badge_facet_matches_only_a_row_that_honestly_carries_it() {
        let mut row = facts("thing", "/w/proj");
        assert!(!kept("b:worktree", &row));
        row.badges.worktree = true;
        assert!(kept("b:worktree", &row));
        assert!(!kept("b:contested", &row));
        row.badges.contested = true;
        assert!(kept("b:contested", &row));
    }

    #[test]
    fn the_crypt_facet_matches_the_folder_derived_crypt_title_catalog_wide() {
        let mut row = facts("thing", "/w/agentlemancer");
        row.crypt_title = "agentlemancer";
        assert!(kept("c:agentl", &row));
        assert!(kept("crypt:AGENTLEMANCER", &row));
        assert!(!kept("c:other", &row));
    }

    #[test]
    fn an_age_facet_keeps_the_side_of_the_span_it_names() {
        let hour = 60 * 60 * 1000;
        let mut row = facts("thing", "/w/proj");
        row.age_millis = Some(2 * hour);
        assert!(!kept("a:<1h", &row));
        assert!(kept("a:>1h", &row));
        assert!(kept("a:1d", &row), "bare means younger-than");
        assert!(!kept("a:>1d", &row));
    }

    #[test]
    fn a_row_with_no_age_matches_no_age_facet_in_either_direction() {
        // An unknown age is not evidence for either side of a span.
        let mut row = facts("thing", "/w/proj");
        row.age_millis = None;
        assert!(!kept("a:<1h", &row));
        assert!(!kept("a:>1h", &row));
        assert!(
            kept("-a:<1h", &row),
            "and a negated one cannot exclude it either"
        );
    }

    #[test]
    fn an_unanswered_probe_neither_matches_nor_excludes() {
        // The module's one rule: no data is not `false`.
        let mut row = facts("thing", "/w/proj");
        row.repo = None;
        row.branch = None;
        assert!(kept("thing", &row));
        assert_eq!(score("thing", &row), WEIGHT_TITLE_PREFIX);
    }

    // ---- ranking --------------------------------------------------------------------------------

    #[test]
    fn the_five_weights_are_the_design_of_records_own_numbers() {
        assert_eq!(
            (
                WEIGHT_TITLE_PREFIX,
                WEIGHT_TITLE_WORD_START,
                WEIGHT_TITLE_SUBSTRING,
                WEIGHT_BRANCH,
                WEIGHT_REPO
            ),
            (400, 300, 200, 120, 80)
        );
    }

    #[test]
    fn a_title_prefix_outranks_a_word_start_outranks_a_substring() {
        let prefix = facts("wave thirty", "/w/proj");
        let word_start = facts("the wave thirty", "/w/proj");
        let substring = facts("microwave", "/w/proj");
        assert_eq!(score("wave", &prefix), WEIGHT_TITLE_PREFIX);
        assert_eq!(score("wave", &word_start), WEIGHT_TITLE_WORD_START);
        assert_eq!(score("wave", &substring), WEIGHT_TITLE_SUBSTRING);
    }

    #[test]
    fn a_word_scores_its_best_hit_once_never_every_hit() {
        // "Highest weight wins" — a prefix hit does not also collect the substring weight.
        let row = facts("wave wave wave", "/w/proj");
        assert_eq!(score("wave", &row), WEIGHT_TITLE_PREFIX);
    }

    #[test]
    fn scores_sum_across_free_words() {
        let mut row = facts("wave thirty", "/w/proj");
        row.native_title = "wave thirty";
        assert_eq!(
            score("wave thirty", &row),
            WEIGHT_TITLE_PREFIX + WEIGHT_TITLE_WORD_START
        );
    }

    #[test]
    fn branch_and_repo_carry_their_own_weights_and_name_their_field() {
        // Both words are carried by the folder, which is a *filter* haystack — so the row is kept
        // — and then scored by the field the rank table names. `branch` and `repo` rank; they do
        // not filter, and this fixture is deliberately one where the two questions have different
        // answers for the same row.
        let mut row = facts("something else", "/w/agentlemancer/fix-the-thing");
        row.native_title = "something else";
        row.folder = "/w/agentlemancer/fix-the-thing";
        row.branch = Some("fix-the-thing");
        row.repo = Some("agentlemancer");

        let hit = hit_of("fix", &row);
        assert_eq!(hit.score, WEIGHT_BRANCH);
        assert_eq!(hit.fields, vec![MatchField::Branch]);
        assert!(
            hit.title_spans.is_empty(),
            "expected `hit.title_spans` to be empty, got {:?}",
            hit.title_spans
        );

        let hit = hit_of("agentl", &row);
        assert_eq!(hit.score, WEIGHT_REPO);
        assert_eq!(hit.fields, vec![MatchField::Repo]);
        assert!(
            hit.title_spans.is_empty(),
            "expected `hit.title_spans` to be empty, got {:?}",
            hit.title_spans
        );
    }

    #[test]
    fn a_word_carried_only_by_the_branch_or_the_repo_cannot_bring_a_row_in() {
        // `evaluate`'s documented gap, pinned rather than implied (`ADR-0016`, "Ranking"): free
        // text **filters** on four haystacks and **ranks** on three fields, and the two sets
        // differ. A row whose only carrier of the word is a rank field is filtered out, so the
        // 120- and 80-weight rows can only ever apply to a row some haystack already kept.
        //
        // Widening the filter to include them was considered and refused: the filter is exactly
        // what `CatalogView::matches` has always promised, and widening it silently would change
        // what an already-typed query means.
        let mut row = facts("something else", "/w/elsewhere");
        row.native_title = "something else";
        row.folder = "/w/elsewhere";
        row.branch = Some("fix-the-thing");
        row.repo = Some("agentlemancer");
        assert!(!kept("agentl", &row), "the repo name is not a haystack");
        assert!(!kept("fix-the", &row), "and neither is the branch");
        assert!(
            kept("elsewhere", &row),
            "the folder is, and it is what keeps the row"
        );
    }

    #[test]
    fn a_row_kept_only_by_the_folder_scores_zero() {
        // The rank table has no folder row. Stated, not accidental.
        let mut row = facts("unrelated", "/w/scratch/notes");
        row.native_title = "unrelated";
        assert_eq!(hit_of("scratch", &row).score, 0);
    }

    #[test]
    fn title_spans_are_sorted_merged_and_index_the_drawn_title() {
        let mut row = facts("wavewave", "/w/proj");
        row.native_title = "wavewave";
        let hit = hit_of("wave avew", &row);
        // "wave" hits at 0 and 4; "avew" at 1. Merged into one run rather than three overlapping.
        assert_eq!(hit.title_spans, vec![MatchSpan { start: 0, end: 8 }]);
        for span in &hit.title_spans {
            assert!(row.title.is_char_boundary(span.start));
            assert!(row.title.is_char_boundary(span.end));
        }
    }

    #[test]
    fn spans_survive_non_ascii_titles_because_folding_is_length_preserving() {
        let mut row = facts("café wave", "/w/proj");
        row.native_title = "café wave";
        let hit = hit_of("wave", &row);
        assert_eq!(hit.title_spans.len(), 1);
        let span = hit.title_spans[0];
        assert_eq!(&row.title[span.start..span.end], "wave");
    }

    // ---- ordering -------------------------------------------------------------------------------

    #[test]
    fn match_order_puts_the_best_score_first() {
        let best = sort_key(FinderSort::Match, 400, Some(10), "b");
        let worse = sort_key(FinderSort::Match, 200, Some(0), "a");
        assert!(best < worse, "score outranks both tiebreaks");
    }

    #[test]
    fn ties_break_on_recent_activity_then_title() {
        let newer = sort_key(FinderSort::Match, 200, Some(10), "zeta");
        let older = sort_key(FinderSort::Match, 200, Some(99), "alpha");
        assert!(newer < older, "recent activity first");

        let alpha = sort_key(FinderSort::Match, 200, Some(10), "Alpha");
        let zeta = sort_key(FinderSort::Match, 200, Some(10), "zeta");
        assert!(alpha < zeta, "then title, folded so case does not decide");
    }

    #[test]
    fn an_empty_age_value_is_the_widest_span_and_still_drops_an_undated_row() {
        // Ratified (`ADR-0016`): "a trailing `key:` selects everything for that key", with the one
        // exception the age rule forces — an unknown age cannot answer an age question, however
        // generous the question.
        assert_eq!(
            Query::parse("a:").terms[0].value,
            FacetValue::Age {
                op: AgeOp::Younger,
                millis: i64::MAX,
            }
        );
        let mut ancient = facts("thing", "/w/proj");
        ancient.age_millis = Some(i64::MAX - 1);
        assert!(kept("a:", &ancient), "every row that has an age at all");
        let mut undated = facts("thing", "/w/proj");
        undated.age_millis = None;
        assert!(!kept("a:", &undated), "and only those");
    }

    #[test]
    fn two_undated_rows_are_equal_so_a_stable_sort_keeps_read_order() {
        // The third tiebreak declines a tie it has no standing to break (`ADR-0016`). Decided
        // *here*, in the one place the order is decided, so no caller has to hand-write a
        // comparator that disagrees with this type's own derived `Ord`.
        let zeta = sort_key(FinderSort::Match, 0, None, "zeta");
        let alpha = sort_key(FinderSort::Match, 0, None, "alpha");
        assert_eq!(
            zeta, alpha,
            "equal, so a stable sort leaves them as it found them"
        );
        assert!(
            zeta.title.is_empty(),
            "expected `zeta.title` to be empty, got {:?}",
            zeta.title
        );

        // A dated row still alphabetizes against another dated one.
        assert!(
            sort_key(FinderSort::Match, 0, Some(1), "alpha")
                < sort_key(FinderSort::Match, 0, Some(1), "zeta")
        );
    }

    #[test]
    fn an_undated_row_sorts_after_every_dated_one() {
        let dated = sort_key(FinderSort::Match, 0, Some(i64::MAX), "a");
        let undated = sort_key(FinderSort::Match, 0, None, "a");
        assert!(dated < undated);
    }

    #[test]
    fn age_order_drops_the_score_entirely() {
        let stale_but_perfect = sort_key(FinderSort::Age, 400, Some(99), "a");
        let fresh_but_poor = sort_key(FinderSort::Age, 80, Some(1), "a");
        assert!(fresh_but_poor < stale_but_perfect);
        assert_eq!(stale_but_perfect.rank, fresh_but_poor.rank);
    }

    #[test]
    fn with_no_free_text_both_orders_agree() {
        // Nothing to be relevant to: every row scores zero, so the toggle would change nothing —
        // which is exactly why it is not offered.
        let rows = [(0, Some(5), "b"), (0, Some(1), "a"), (0, None, "c")];
        // Rows are identified by their own index, never by a field read back out of the key: an
        // undated row's `SortKey::title` is deliberately blank (`ADR-0016`), and a test that
        // recovered a row's identity from the thing being sorted would be testing the key's
        // contents rather than the order.
        let ordered = |sort: FinderSort| -> Vec<usize> {
            let mut keyed: Vec<(super::SortKey, usize)> = rows
                .iter()
                .enumerate()
                .map(|(index, (score, age, title))| (sort_key(sort, *score, *age, title), index))
                .collect();
            keyed.sort_by(|left, right| left.0.cmp(&right.0));
            keyed.into_iter().map(|(_key, index)| index).collect()
        };
        assert_eq!(ordered(FinderSort::Match), ordered(FinderSort::Age));
        assert_eq!(
            ordered(FinderSort::Match),
            vec![1, 0, 2],
            "newest first, and the undated row last"
        );
    }

    #[test]
    fn the_sort_toggle_is_two_states_and_returns() {
        assert_eq!(FinderSort::default(), FinderSort::Match);
        assert_eq!(FinderSort::Match.toggled(), FinderSort::Age);
        assert_eq!(FinderSort::Age.toggled(), FinderSort::Match);
        assert_eq!(FinderSort::Match.toggled().toggled(), FinderSort::Match);
    }

    // ---- enrichment -----------------------------------------------------------------------------

    fn found(root: &str) -> FolderFacts {
        FolderFacts {
            exists: true,
            repo_root: RepoRoot::Root(PathBuf::from(root)),
        }
    }

    fn gone() -> FolderFacts {
        FolderFacts {
            exists: false,
            repo_root: RepoRoot::Unknown,
        }
    }

    fn path(raw: &str) -> PathBuf {
        PathBuf::from(raw)
    }

    fn raised(session: &str, folder: &str) -> Card {
        Card {
            id: CardId {
                harness: HarnessKind::ClaudeCode,
                session: SessionId::new(session.to_owned()),
            },
            state: CardState::Idle,
            reason: StateReason::SignalsAgree,
            cause: None,
            pane: None,
            agent: None,
            title: session.to_owned(),
            folder: path(folder),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: CardLineage::default(),
        }
    }

    fn resolution(folder: &str, outcome: RepoOutcome) -> RepoResolution {
        RepoResolution {
            folder: path(folder),
            outcome,
        }
    }

    #[test]
    fn replace_raised_retains_publication_and_updates_to_this_ticks_facts() {
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/raised"), gone());
        enrichment.publish();

        let cards = vec![raised("one", "/w/raised"), raised("two", "/w/raised")];
        let answered = enrichment.replace_raised(
            &cards,
            &[
                resolution(
                    "/w/raised",
                    RepoOutcome::Repository {
                        root: path("/repos/current"),
                        toplevel: path("/w/raised"),
                        worktree: None,
                    },
                ),
                resolution("/w/raised", RepoOutcome::FolderGone),
            ],
        );

        assert_eq!(answered, 1, "duplicate Cards are one answered key");
        let view = enrichment.published();
        let Some(facts) = view.facts(Path::new("/w/raised")) else {
            panic!("a still-answered published key must retain its rank input");
        };
        assert_eq!(facts.repo_name(), Some("current"));
        assert!(
            facts.exists,
            "the first resolution wins and the value is current"
        );

        enrichment.replace_raised(
            &[raised("new", "/w/new")],
            &[resolution("/w/new", RepoOutcome::PlainFolder)],
        );
        assert!(enrichment.all().facts(Path::new("/w/new")).is_some());
        assert!(
            enrichment.published().facts(Path::new("/w/new")).is_none(),
            "a newly answered key stays unpublished"
        );
    }

    #[test]
    fn replace_raised_withdraws_unanswered_coverage_and_preserves_outside_facts() {
        let mut enrichment = Enrichment::new();
        for folder in ["/w/missing", "/w/unresolved", "/w/outside", "/w/former"] {
            enrichment.record(path(folder), gone());
        }
        enrichment.publish();

        let answered = enrichment.replace_raised(
            &[
                raised("missing", "/w/missing"),
                raised("unresolved", "/w/unresolved"),
            ],
            &[resolution(
                "/w/unresolved",
                RepoOutcome::Unresolved {
                    expected: "git answer".to_owned(),
                    found: "permission denied".to_owned(),
                },
            )],
        );

        assert_eq!(answered, 0);
        assert!(!enrichment.is_known(Path::new("/w/missing")));
        assert!(!enrichment.is_known(Path::new("/w/unresolved")));
        assert!(enrichment.is_known(Path::new("/w/outside")));
        assert!(
            enrichment.is_known(Path::new("/w/former")),
            "a folder outside current Raised coverage is not historically evicted"
        );
    }

    #[test]
    fn a_recorded_fact_is_invisible_to_ranking_until_it_is_published() {
        // The seam: a probe that lands between two keystrokes may not move a row.
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/proj"), found("/w/proj"));
        assert!(
            enrichment.published().facts(Path::new("/w/proj")).is_none(),
            "ranking must not see it yet"
        );
        assert!(
            enrichment.all().facts(Path::new("/w/proj")).is_some(),
            "the row's own line may say so straight away"
        );
        enrichment.publish();
        assert!(enrichment.published().facts(Path::new("/w/proj")).is_some());
        enrichment.publish();
        assert!(
            enrichment.published().facts(Path::new("/w/proj")).is_some(),
            "publishing twice is a no-op, not an undo"
        );
    }

    #[test]
    fn a_re_probe_never_hides_a_fact_the_user_can_already_see() {
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/proj"), found("/w/proj"));
        enrichment.publish();
        enrichment.record(path("/w/proj"), gone());
        let view = enrichment.published();
        let Some(published) = view.facts(Path::new("/w/proj")) else {
            panic!("the fact should still be published");
        };
        assert!(!published.exists, "and it is the *new* fact");
    }

    #[test]
    fn an_unprobed_folder_is_none_and_never_a_default() {
        let enrichment = Enrichment::new();
        assert!(enrichment.is_empty());
        assert!(enrichment.all().facts(Path::new("/w/nowhere")).is_none());
        assert!(!enrichment.is_known(Path::new("/w/nowhere")));
    }

    #[test]
    fn repo_name_is_none_unless_a_root_was_actually_resolved() {
        assert_eq!(found("/w/agentlemancer").repo_name(), Some("agentlemancer"));
        assert_eq!(gone().repo_name(), None);
        assert_eq!(
            FolderFacts {
                exists: true,
                repo_root: RepoRoot::NotARepository,
            }
            .repo_name(),
            None
        );
    }

    #[test]
    fn only_visible_folders_are_planned_and_duplicates_cost_one_probe() {
        let visible = vec![path("/w/a"), path("/w/b"), path("/w/a")];
        let plan = plan_enrichment(&visible, &Enrichment::new(), 4);
        assert_eq!(plan.probe, vec![path("/w/a"), path("/w/b")]);
        assert!(
            plan.declined.is_empty(),
            "expected `plan.declined` to be empty, got {:?}",
            plan.declined
        );
    }

    #[test]
    fn an_already_known_folder_is_declined_by_name() {
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/a"), found("/w/a"));
        let plan = plan_enrichment(&[path("/w/a"), path("/w/b")], &enrichment, 4);
        assert_eq!(plan.probe, vec![path("/w/b")]);
        assert_eq!(
            plan.declined,
            vec![(path("/w/a"), NotEnriched::AlreadyKnown)]
        );
    }

    #[test]
    fn the_cap_defers_rather_than_drops_in_screen_order() {
        let visible = vec![path("/w/a"), path("/w/b"), path("/w/c")];
        let plan = plan_enrichment(&visible, &Enrichment::new(), 2);
        assert_eq!(plan.probe, vec![path("/w/a"), path("/w/b")]);
        assert_eq!(plan.declined, vec![(path("/w/c"), NotEnriched::CapReached)]);
    }

    #[test]
    fn the_cache_is_what_stops_a_folder_starving_and_no_cursor_is_needed() {
        // The claim `plan_enrichment`'s doc makes, driven rather than asserted: five visible
        // folders, a cap of two, and a cache that remembers what each tick answered. Every folder
        // is probed within `ceil(5 / 2)` ticks, because the eligible set shrinks monotonically —
        // which is exactly why the rotation cursor this planner used to carry could never fire.
        let visible: Vec<PathBuf> = ["/w/a", "/w/b", "/w/c", "/w/d", "/w/e"]
            .into_iter()
            .map(path)
            .collect();
        let mut enrichment = Enrichment::new();
        let mut probed: Vec<PathBuf> = Vec::new();
        for _tick in 0..3 {
            let plan = plan_enrichment(&visible, &enrichment, 2);
            for folder in plan.probe {
                enrichment.record(folder.clone(), gone());
                probed.push(folder);
            }
        }
        assert_eq!(probed, visible, "each exactly once, in screen order");

        let settled = plan_enrichment(&visible, &enrichment, 2);
        assert!(settled.probe.is_empty(), "and then nothing more is spent");
        assert_eq!(settled.declined.len(), 5);
    }

    #[test]
    fn a_folder_a_tick_never_reached_is_simply_first_next_time() {
        // The budget's own case (`ENRICHMENT_BUDGET_MILLIS`): a tick that stops early records only
        // what it actually probed, so the rest stay eligible and lead the next plan. No cursor is
        // involved, and none is needed.
        let visible = vec![path("/w/a"), path("/w/b"), path("/w/c")];
        let mut enrichment = Enrichment::new();
        let first = plan_enrichment(&visible, &enrichment, 3);
        assert_eq!(first.probe.len(), 3);
        // The budget stopped after one.
        enrichment.record(path("/w/a"), gone());

        let second = plan_enrichment(&visible, &enrichment, 3);
        assert_eq!(second.probe, vec![path("/w/b"), path("/w/c")]);
    }

    #[test]
    fn the_two_bounds_are_different_bounds() {
        // The count bounds how many probes a tick *starts*; the budget bounds how long they may
        // keep it (`ADR-0013`'s two-part bound, adopted verbatim).
        assert_eq!(ENRICHMENT_PROBES_PER_TICK, 4);
        assert_eq!(ENRICHMENT_BUDGET_MILLIS, 200);
    }

    #[test]
    fn the_plan_is_total_over_every_distinct_visible_folder() {
        let visible = vec![path("/w/a"), path("/w/b"), path("/w/c"), path("/w/b")];
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/a"), found("/w/a"));
        let plan = plan_enrichment(&visible, &enrichment, 1);
        let mut named: Vec<&Path> = plan.probe.iter().map(PathBuf::as_path).collect();
        named.extend(plan.declined.iter().map(|(folder, _why)| folder.as_path()));
        named.sort_unstable();
        assert_eq!(
            named,
            vec![Path::new("/w/a"), Path::new("/w/b"), Path::new("/w/c")]
        );
    }

    #[test]
    fn a_view_is_copy_so_one_reading_can_be_handed_around_a_frame() {
        fn takes(view: EnrichedAsOf<'_>) -> bool {
            view.facts(Path::new("/w/proj")).is_some()
        }
        let mut enrichment = Enrichment::new();
        enrichment.record(path("/w/proj"), found("/w/proj"));
        enrichment.publish();
        let view = enrichment.published();
        assert!(takes(view));
        assert!(takes(view), "still usable — the reading is `Copy`");
        assert_eq!(enrichment.len(), 1);
    }
}
