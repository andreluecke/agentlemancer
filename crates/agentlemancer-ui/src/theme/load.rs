//! Reading a theme file, and refusing one that cannot be read safely.
//!
//! The three shipped themes are compiled into the binary (`include_str!` of
//! `crates/agentlemancer-ui/design/themes/*.toml`) and parsed here at startup. Parsing is deliberately
//! hand-written over [`toml::Table`] rather than a `serde` derive, for one reason: **every
//! refusal has to name the key**. A derive answers "missing field `dim`"; this answers
//! `text.dim`, `accent.tag[6]`, or the exact pair of roles that share a value — which is the
//! difference between an error a user can act on and one they have to bisect (PRINCIPLES.md,
//! "Errors Are Written for Agents").
//!
//! # The checks, in order
//!
//! 1. **Valid TOML.**
//! 2. **Exactly the expected tables and keys.** A missing key *and* an unrecognized one are both
//!    errors. This is stricter than `agentlemancer::config`, which records an unknown key and carries
//!    on, and the difference is deliberate — see `design/README.md`, "Why the theme loader is
//!    stricter than `config.toml`".
//! 3. **Every colour is `#RRGGBB`**, every alias names a role that exists, the tag palette holds
//!    exactly [`TAG_COUNT`] entries.
//! 4. **No two roles share a value** — same-value pairs are how a "quiet" theme quietly deletes a
//!    distinction.
//! 5. **The contrast gate** ([`contract_rows`]), against the theme's own surfaces **and** the
//!    [`ENVELOPE`](super::roles::ENVELOPE).
//! 6. **The distinctness gate** ([`distinct_rows`]): the armed worktree's tint keeps
//!    [`DISTINCT_FLOOR`](super::roles::DISTINCT_FLOOR) ΔE from the armed agent's and from both
//!    selection tints (Arc 18, R10).
//!
//! # A refusal never leaves agentlemancer unreadable
//!
//! A theme that fails any check is refused, and the sidebar runs on [`built_in`] instead — which
//! is **not a file**: it is the same table written out in Rust, so the fallback cannot itself
//! fail to parse, and there is no path on which agentlemancer has no colours at all. A test asserts
//! `built_in()` equals `themes/cold_crypt.toml` exactly, so the duplication cannot drift.

use std::collections::BTreeMap;

use toml::Value;

use super::roles::{
    ContrastRow, DistinctRow, Ground, Rgb, RoleName, TAG_COUNT, Theme, ThemeId, contract_rows,
    contrast, delta_e, distinct_rows,
};

/// The themes this build ships. Closed, because a theme is compiled in: a fourth one is a new
/// variant plus a new file, which is exactly the review this list exists to force.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, PartialOrd, Ord, Hash)]
pub enum ThemeChoice {
    /// Slate and bone; the default.
    #[default]
    ColdCrypt,
    /// Candle and parchment.
    Votive,
    /// Violet-tinted neutrals.
    Seance,
}

impl ThemeChoice {
    /// Every choice, in the order `gentle doctor` and the accepted-values list print them.
    pub const ALL: [Self; 3] = [Self::ColdCrypt, Self::Votive, Self::Seance];

    /// The value a user writes in `config.toml`, and the `[theme] id` of the matching file — one
    /// string for both, so a config value and a file can never name different themes.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::ColdCrypt => "cold_crypt",
            Self::Votive => "votive",
            Self::Seance => "seance",
        }
    }

    /// The choice a config value names, or `None` for a word no theme answers to. Exact match:
    /// a typo is worth refusing by name, and `config.toml` does refuse it (`crate::config`).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == key)
    }

    /// Every accepted value, for the config refusal and for `gentle doctor`'s report — the same list
    /// `agentlemancer::config`'s other closed sets publish.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["cold_crypt", "votive", "seance"]
    }

    /// This theme's file, compiled in.
    #[must_use]
    pub const fn source(self) -> &'static str {
        match self {
            Self::ColdCrypt => COLD_CRYPT,
            Self::Votive => VOTIVE,
            Self::Seance => SEANCE,
        }
    }
}

/// `cold_crypt.toml`, compiled in.
pub const COLD_CRYPT: &str = include_str!("../../design/themes/cold_crypt.toml");
/// `votive.toml`, compiled in.
pub const VOTIVE: &str = include_str!("../../design/themes/votive.toml");
/// `seance.toml`, compiled in.
pub const SEANCE: &str = include_str!("../../design/themes/seance.toml");

/// Why a theme was refused: which theme, and what was wrong with it.
///
/// The theme is on the outside so that every fault carries its position, once
/// (PRINCIPLES.md, "Errors Are Written for Agents"), without seventeen variants each repeating
/// the field.
#[derive(Debug, thiserror::Error)]
#[error("theme {theme}: {fault}")]
pub struct ThemeError {
    /// The theme that was asked for — the word the user wrote in `config.toml`.
    pub theme: ThemeId,
    /// What was wrong with it.
    #[source]
    pub fault: ThemeFault,
}

/// What was wrong with a theme file.
///
/// Every variant names the key, the pair, or the ratio it is about: a refusal a reader cannot act
/// on is a refusal that gets ignored.
#[derive(Debug, thiserror::Error)]
pub enum ThemeFault {
    /// The file is not valid TOML.
    #[error("not valid TOML: {source}")]
    Syntax {
        /// `toml`'s own span-aware error.
        #[source]
        source: toml::de::Error,
    },
    /// A key every theme must set is absent. A theme may retune a role; it may not drop one.
    #[error("missing key `{key}` — every theme sets every key")]
    MissingKey {
        /// The dotted key, as the file spells it.
        key: String,
    },
    /// A key no role answers to. A theme may not add a role either: the render code has no rule
    /// for a colour it cannot name.
    #[error("unrecognized key `{key}` — a theme may not add a role")]
    UnknownKey {
        /// The dotted key, as the file spells it.
        key: String,
    },
    /// A key holds the wrong kind of value.
    #[error("`{key}` must be {expected}")]
    WrongType {
        /// The dotted key.
        key: String,
        /// What the key must hold, in words.
        expected: &'static str,
    },
    /// A colour that is not `#RRGGBB`.
    #[error("`{key}` is not a colour: found {found:?}, expected `#RRGGBB`")]
    NotAColor {
        /// The dotted key.
        key: String,
        /// What was written there.
        found: String,
    },
    /// The tag palette is the wrong length.
    #[error("`accent.tag` holds {found} entries, expected exactly {TAG_COUNT}")]
    TagCount {
        /// How many entries were found.
        found: usize,
    },
    /// An alias naming something that is not a role.
    #[error("`{key}` aliases {found:?}, which is not a role")]
    UnknownAlias {
        /// The dotted key of the alias.
        key: String,
        /// What it named.
        found: String,
    },
    /// The file's own `[theme] id` is not the theme that was asked for — two names for one
    /// table, and a report that would name the wrong one.
    #[error("`[theme] id` is {found:?}, but this file is loaded as {expected:?}")]
    IdMismatch {
        /// The id the loader expected.
        expected: String,
        /// The id the file claims.
        found: String,
    },
    /// Two roles hold the same value. Refused rather than allowed, because a same-value pair is
    /// how a theme quietly deletes a distinction the render code believes it still has.
    #[error("`{first}` and `{second}` are both {value} — no two roles may share a value")]
    SharedValue {
        /// The role that appears first in [`RoleName::all`].
        first: RoleName,
        /// The role that shares its value.
        second: RoleName,
        /// The value they share.
        value: String,
    },
    /// A pair the contrast gate refused.
    #[error("`{foreground}` on {ground} is {ratio:.2}:1, below the {floor:.1}:1 this row requires")]
    Contrast {
        /// What is drawn.
        foreground: RoleName,
        /// What it is drawn on, in words — including the envelope, which is no theme's role.
        ground: String,
        /// The measured ratio.
        ratio: f64,
        /// The floor it had to clear.
        floor: f64,
    },
    /// A pair of tints the distinctness gate refused: a row washed in one would read as washed in
    /// the other (Arc 18, R10).
    #[error(
        "`{tint}` is ΔE {delta_e:.1} from `{from}`, below the {floor:.1} this pair requires — \
         an armed worktree must not read as `{from}`"
    )]
    TooClose {
        /// The tint held apart.
        tint: RoleName,
        /// The tint it came too close to.
        from: RoleName,
        /// The measured CIE76 distance.
        delta_e: f64,
        /// The distance it had to reach.
        floor: f64,
    },
}

/// Loads one of the shipped themes, checked.
///
/// # Errors
///
/// [`ThemeError`] for any of the six checks in the module documentation. The caller falls back
/// to [`built_in`] and surfaces the error — it never draws a theme that failed.
pub fn theme(choice: ThemeChoice) -> Result<Theme, ThemeError> {
    parse(choice.source(), choice.key()).map_err(|fault| ThemeError {
        theme: ThemeId::new(choice.key().to_owned()),
        fault,
    })
}

/// Parses and checks one theme file, given the id it is expected to carry.
///
/// Public so a future wave can read a user's own theme file through exactly this path — the
/// checks are not a property of being compiled in.
///
/// # Errors
///
/// [`ThemeFault`] — the same six checks, without the theme name wrapped around them.
pub fn parse(text: &str, expected_id: &str) -> Result<Theme, ThemeFault> {
    let root: toml::Table = toml::from_str(text).map_err(|source| ThemeFault::Syntax { source })?;
    exact_keys(
        &root,
        "",
        &["theme", "state", "surface", "text", "role", "accent"],
    )?;

    let meta = table(&root, "theme")?;
    exact_keys(meta, "theme", &["id", "name", "default"])?;
    let id = string(meta, "theme", "id")?;
    if id != expected_id {
        return Err(ThemeFault::IdMismatch {
            expected: expected_id.to_owned(),
            found: id,
        });
    }
    let name = string(meta, "theme", "name")?;
    let is_default = boolean(meta, "theme", "default")?;

    // Every section's keys, derived from the role names themselves — so a new role is one enum
    // variant and nothing else, and the section lists cannot fall behind it.
    for section in ["surface", "text", "state", "role"] {
        let mut allowed: Vec<String> = RoleName::SCALARS
            .into_iter()
            .filter_map(|role| {
                split_key(role)
                    .filter(|(at, _)| *at == section)
                    .map(|(_, k)| k)
            })
            .collect();
        if section == "role" {
            allowed.push("confirm".to_owned());
            allowed.push("alert".to_owned());
        }
        let allowed: Vec<&str> = allowed.iter().map(String::as_str).collect();
        exact_keys(table(&root, section)?, section, &allowed)?;
    }
    exact_keys(table(&root, "accent")?, "accent", &["tag"])?;

    let mut scalars = [Rgb::new(0, 0, 0); 20];
    for (slot, role) in RoleName::SCALARS.into_iter().enumerate() {
        let Some((section, key)) = split_key(role) else {
            // Unreachable: every scalar role's key is dotted. Treated as a missing key rather
            // than a panic, because this is a parser and parsers do not crash on input.
            return Err(ThemeFault::MissingKey { key: role.key() });
        };
        scalars[slot] = color(table(&root, &section)?, &section, &key)?;
    }

    let role_table = table(&root, "role")?;
    let confirm = alias(role_table, "confirm")?;
    let alert = alias(role_table, "alert")?;

    let tags = tag_palette(table(&root, "accent")?)?;

    let theme = Theme::assemble(
        ThemeId::new(id),
        name,
        is_default,
        scalars,
        tags,
        confirm,
        alert,
    );
    check_uniqueness(&theme)?;
    check_contrast(&theme)?;
    check_distinct(&theme)?;
    Ok(theme)
}

/// The built-in default: `cold_crypt`, written out rather than parsed.
///
/// **This is the fallback that cannot fail.** A refused theme leaves agentlemancer running on this
/// one, so it must not itself be a parse away from existing. `the_shipped_default_matches_the_
/// built_in_table` asserts it equals `themes/cold_crypt.toml` exactly, which is what keeps the
/// duplication honest — the file stays the reviewable artefact, and this stays the guarantee.
#[must_use]
pub fn built_in() -> Theme {
    Theme::assemble(
        ThemeId::new(ThemeChoice::ColdCrypt.key().to_owned()),
        "Cold Crypt".to_owned(),
        true,
        [
            Rgb::new(0x0E, 0x11, 0x14), // surface.base
            Rgb::new(0x17, 0x1D, 0x27), // surface.selection
            Rgb::new(0x12, 0x16, 0x1C), // surface.selection_idle
            Rgb::new(0x2E, 0x1E, 0x0A), // surface.armed
            Rgb::new(0x0C, 0x2A, 0x1C), // surface.armed_chamber
            Rgb::new(0x68, 0x74, 0x81), // surface.rule
            Rgb::new(0xF4, 0xF7, 0xFA), // text.selected
            Rgb::new(0xDD, 0xE3, 0xEA), // text.primary
            Rgb::new(0x9B, 0xA6, 0xB4), // text.secondary
            Rgb::new(0x90, 0x9B, 0xAA), // text.dim
            Rgb::new(0x10, 0x12, 0x18), // text.inverse
            Rgb::new(0x79, 0xD2, 0xA6), // state.idle
            Rgb::new(0xC9, 0xB2, 0x7A), // state.busy
            Rgb::new(0xE8, 0x8C, 0x6A), // state.waiting
            Rgb::new(0x86, 0x91, 0xA1), // state.dead
            Rgb::new(0x8F, 0xA3, 0xB8), // state.unknown
            Rgb::new(0xA6, 0xA6, 0xE8), // state.done
            Rgb::new(0xE0, 0x6C, 0x75), // role.danger
            Rgb::new(0xFF, 0xE0, 0x8A), // role.match
            Rgb::new(0x7F, 0xC9, 0xD9), // role.facet
        ],
        [
            Rgb::new(0xA6, 0xE3, 0x76),
            Rgb::new(0x7E, 0xE7, 0xD9),
            Rgb::new(0x7D, 0xC4, 0xFF),
            Rgb::new(0xBE, 0xA0, 0xFF),
            Rgb::new(0xFF, 0x96, 0xDC),
            Rgb::new(0xFF, 0x9A, 0x8A),
            Rgb::new(0xFA, 0xCD, 0x6E),
            Rgb::new(0x8C, 0xF0, 0xB4),
        ],
        RoleName::StateIdle,
        RoleName::RoleDanger,
    )
}

/// A role's `(section, key)`, split from its own dotted spelling — so the file's shape and
/// [`RoleName::key`] are one fact. `None` for a role whose key is not dotted (no such role).
fn split_key(role: RoleName) -> Option<(String, String)> {
    let key = role.key();
    let (section, rest) = key.split_once('.')?;
    Some((section.to_owned(), rest.to_owned()))
}

/// Refuses any key of `found` that is not in `allowed`, and any of `allowed` that is absent.
fn exact_keys(found: &toml::Table, section: &str, allowed: &[&str]) -> Result<(), ThemeFault> {
    let dotted = |key: &str| {
        if section.is_empty() {
            key.to_owned()
        } else {
            format!("{section}.{key}")
        }
    };
    for key in found.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(ThemeFault::UnknownKey { key: dotted(key) });
        }
    }
    for key in allowed {
        if !found.contains_key(*key) {
            return Err(ThemeFault::MissingKey { key: dotted(key) });
        }
    }
    Ok(())
}

/// One table of the file.
fn table<'a>(root: &'a toml::Table, name: &str) -> Result<&'a toml::Table, ThemeFault> {
    match root.get(name) {
        Some(Value::Table(table)) => Ok(table),
        Some(_) => Err(ThemeFault::WrongType {
            key: name.to_owned(),
            expected: "a table",
        }),
        None => Err(ThemeFault::MissingKey {
            key: name.to_owned(),
        }),
    }
}

/// One string value.
fn string(table: &toml::Table, section: &str, key: &str) -> Result<String, ThemeFault> {
    match table.get(key) {
        Some(Value::String(found)) => Ok(found.clone()),
        Some(_) => Err(ThemeFault::WrongType {
            key: format!("{section}.{key}"),
            expected: "a string",
        }),
        None => Err(ThemeFault::MissingKey {
            key: format!("{section}.{key}"),
        }),
    }
}

/// One boolean value.
fn boolean(table: &toml::Table, section: &str, key: &str) -> Result<bool, ThemeFault> {
    match table.get(key) {
        Some(Value::Boolean(found)) => Ok(*found),
        Some(_) => Err(ThemeFault::WrongType {
            key: format!("{section}.{key}"),
            expected: "a boolean",
        }),
        None => Err(ThemeFault::MissingKey {
            key: format!("{section}.{key}"),
        }),
    }
}

/// One colour value, parsed.
fn color(table: &toml::Table, section: &str, key: &str) -> Result<Rgb, ThemeFault> {
    let text = string(table, section, key)?;
    Rgb::parse(&text).ok_or(ThemeFault::NotAColor {
        key: format!("{section}.{key}"),
        found: text,
    })
}

/// One alias — `role.confirm = "state.idle"` — resolved to the role it names.
fn alias(table: &toml::Table, key: &str) -> Result<RoleName, ThemeFault> {
    let text = string(table, "role", key)?;
    RoleName::from_key(&text).ok_or(ThemeFault::UnknownAlias {
        key: format!("role.{key}"),
        found: text,
    })
}

/// The eight Crypt tag colours.
fn tag_palette(accent: &toml::Table) -> Result<[Rgb; TAG_COUNT], ThemeFault> {
    let Some(Value::Array(entries)) = accent.get("tag") else {
        return Err(ThemeFault::WrongType {
            key: "accent.tag".to_owned(),
            expected: "an array of colours",
        });
    };
    if entries.len() != TAG_COUNT {
        return Err(ThemeFault::TagCount {
            found: entries.len(),
        });
    }
    let mut tags = [Rgb::new(0, 0, 0); TAG_COUNT];
    for (at, entry) in entries.iter().enumerate() {
        let key = format!("accent.tag[{at}]");
        let Value::String(text) = entry else {
            return Err(ThemeFault::WrongType {
                key,
                expected: "a colour",
            });
        };
        tags[at] = Rgb::parse(text).ok_or(ThemeFault::NotAColor {
            key,
            found: text.clone(),
        })?;
    }
    Ok(tags)
}

/// Refuses a theme in which two roles hold the same value, naming both.
///
/// Aliases are not checked and cannot be: `role.confirm` *is* `state.idle` by construction, which
/// is exactly why the aliases are stored as role names rather than as copied colours.
fn check_uniqueness(theme: &Theme) -> Result<(), ThemeFault> {
    let mut seen: BTreeMap<Rgb, RoleName> = BTreeMap::new();
    for role in RoleName::all() {
        let value = theme.rgb(role);
        if let Some(first) = seen.get(&value) {
            return Err(ThemeFault::SharedValue {
                first: *first,
                second: role,
                value: value.hex(),
            });
        }
        seen.insert(value, role);
    }
    Ok(())
}

/// Runs the contrast gate, refusing at the first row that fails and naming the pair.
///
/// First rather than all: a theme with one unreadable pair is refused either way, and one named
/// pair is a thing a person fixes — a list of fifty is a thing they skim.
fn check_contrast(theme: &Theme) -> Result<(), ThemeFault> {
    for ContrastRow {
        foreground,
        ground,
        floor,
    } in contract_rows()
    {
        let against = match ground {
            Ground::Role(role) => theme.rgb(role),
            Ground::Envelope => super::roles::ENVELOPE,
        };
        let ratio = contrast(theme.rgb(foreground), against);
        if ratio < floor {
            return Err(ThemeFault::Contrast {
                foreground,
                ground: ground.to_string(),
                ratio,
                floor,
            });
        }
    }
    Ok(())
}

/// Runs the distinctness gate ([`distinct_rows`]), refusing at the first pair that sits too close
/// and naming it, as [`check_contrast`] does.
fn check_distinct(theme: &Theme) -> Result<(), ThemeFault> {
    for DistinctRow { tint, from, floor } in distinct_rows() {
        let delta_e = delta_e(theme.rgb(tint), theme.rgb(from));
        if delta_e < floor {
            return Err(ThemeFault::TooClose {
                tint,
                from,
                delta_e,
                floor,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{ThemeChoice, ThemeFault, built_in, parse, theme};
    use crate::theme::roles::{
        DISTINCT_FLOOR, ENVELOPE, RoleName, TagIndex, Theme, contract_rows, contrast, delta_e,
    };

    /// One tag index, or a test failure naming the index (see `roles`'s own helper).
    fn tag(index: usize) -> TagIndex {
        match TagIndex::new(index) {
            Some(index) => index,
            None => panic!("{index} must be inside the palette"),
        }
    }

    /// The shipped `cold_crypt.toml` with one value replaced — the cheapest way to build a theme
    /// that is valid TOML and fails exactly one check.
    fn cold_crypt_with(from: &str, to: &str) -> String {
        let source = ThemeChoice::ColdCrypt.source();
        assert!(source.contains(from), "fixture must find {from}");
        source.replacen(from, to, 1)
    }

    #[test]
    fn every_shipped_theme_loads_and_clears_the_whole_gate() {
        // The gate as a test over the shipped files: this is the check that would have caught
        // the handover's `text.inverse` rows, its `#1d252a` failures, and its duplicate
        // `role.match`, before any of them reached a user's screen.
        for choice in ThemeChoice::ALL {
            let loaded = theme(choice).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(loaded.id().as_str(), choice.key());
            for row in contract_rows() {
                let against = match row.ground {
                    crate::theme::roles::Ground::Role(role) => loaded.rgb(role),
                    crate::theme::roles::Ground::Envelope => ENVELOPE,
                };
                let ratio = contrast(loaded.rgb(row.foreground), against);
                assert!(
                    ratio >= row.floor,
                    "{}: {} on {} is {ratio:.2}:1, below {:.1}",
                    choice.key(),
                    row.foreground,
                    row.ground,
                    row.floor
                );
            }
        }
    }

    #[test]
    fn exactly_one_shipped_theme_claims_to_be_the_default_and_it_is_the_fallback() {
        let defaults: Vec<&'static str> = ThemeChoice::ALL
            .into_iter()
            .filter(|choice| theme(*choice).is_ok_and(|loaded| loaded.is_default()))
            .map(ThemeChoice::key)
            .collect();
        assert_eq!(defaults, vec![ThemeChoice::ColdCrypt.key()]);
        assert_eq!(ThemeChoice::default(), ThemeChoice::ColdCrypt);
    }

    #[test]
    fn the_shipped_default_matches_the_built_in_table() {
        // The fallback is written in Rust so it cannot fail to parse; this is what stops the two
        // copies drifting. A retune of cold_crypt.toml fails here until the table follows it.
        let parsed = theme(ThemeChoice::ColdCrypt).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(parsed, built_in());
    }

    #[test]
    fn no_two_roles_in_a_shipped_theme_share_a_value() {
        for choice in ThemeChoice::ALL {
            let loaded = theme(choice).unwrap_or_else(|error| panic!("{error}"));
            let roles = RoleName::all();
            for (at, one) in roles.iter().enumerate() {
                for other in &roles[at + 1..] {
                    assert_ne!(
                        loaded.rgb(*one),
                        loaded.rgb(*other),
                        "{}: {one} and {other} share a value",
                        choice.key()
                    );
                }
            }
        }
    }

    #[test]
    fn the_aliases_resolve_rather_than_copy() {
        for choice in ThemeChoice::ALL {
            let loaded = theme(choice).unwrap_or_else(|error| panic!("{error}"));
            assert_eq!(loaded.confirm_alias(), RoleName::StateIdle);
            assert_eq!(loaded.alert_alias(), RoleName::RoleDanger);
            // An alias holds no value of its own, which is why the uniqueness check above does
            // not fire on it: retuning `state.idle` moves the confirm colour with it.
            assert_eq!(
                loaded.color(loaded.confirm_alias()),
                loaded.color(RoleName::StateIdle)
            );
        }
    }

    #[test]
    fn a_missing_key_is_refused_by_name() {
        let source = cold_crypt_with("secondary = \"#9BA6B4\"", "");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::MissingKey { key }) => assert_eq!(key, "text.secondary"),
            other => panic!("expected a missing key, got {other:?}"),
        }
    }

    #[test]
    fn an_extra_key_is_refused_by_name_even_though_config_would_carry_on() {
        // The deliberate difference from `agentlemancer::config`, pinned as behaviour: a theme may not
        // add a role, because the render code has no rule for a colour it cannot name.
        let source = cold_crypt_with("[state]", "[state]\nmood = \"#123456\"");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::UnknownKey { key }) => assert_eq!(key, "state.mood"),
            other => panic!("expected an unknown key, got {other:?}"),
        }
    }

    #[test]
    fn a_value_that_is_not_a_colour_is_refused_with_what_was_written() {
        let source = cold_crypt_with("dead    = \"#8691A1\"", "dead    = \"slate\"");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::NotAColor { key, found }) => {
                assert_eq!(key, "state.dead");
                assert_eq!(found, "slate");
            }
            other => panic!("expected a colour fault, got {other:?}"),
        }
    }

    #[test]
    fn two_roles_sharing_a_value_are_refused_and_both_are_named() {
        // The handover shipped exactly this: `role.match` was byte-identical to `accent.tag[6]`
        // in all three themes.
        let source = cold_crypt_with("match   = \"#FFE08A\"", "match   = \"#FACD6E\"");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::SharedValue {
                first,
                second,
                value,
            }) => {
                assert_eq!(first, RoleName::RoleMatch);
                assert_eq!(second, RoleName::AccentTag(tag(6)));
                assert_eq!(value, "#FACD6E");
            }
            other => panic!("expected a shared value, got {other:?}"),
        }
    }

    #[test]
    fn a_pair_below_its_floor_is_refused_with_the_pair_and_the_ratio() {
        // Dimmed until it fails the envelope but still clears the theme's own base: the exact
        // shape of the handover's #1d252a failures, which a base-only gate passed.
        let source = cold_crypt_with("dead    = \"#8691A1\"", "dead    = \"#7C8695\"");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::Contrast {
                foreground,
                ground,
                ratio,
                floor,
            }) => {
                assert_eq!(foreground, RoleName::StateDead);
                assert!(ground.contains("#1D252A"), "{ground}");
                assert!(ratio < floor, "{ratio} must be below {floor}");
            }
            other => panic!("expected a contrast fault, got {other:?}"),
        }
    }

    #[test]
    fn the_envelope_is_the_binding_anchor_and_the_base_alone_would_have_passed() {
        // Why the second anchor exists at all, as arithmetic rather than as prose: the handover's
        // own `state.dead` cleared `surface.base` comfortably and failed a real terminal.
        let handover_dead = crate::theme::roles::Rgb::new(0x7C, 0x86, 0x95);
        let base = built_in().rgb(RoleName::SurfaceBase);
        assert!(contrast(handover_dead, base) >= 4.5);
        assert!(contrast(handover_dead, ENVELOPE) < 4.5);
    }

    #[test]
    fn a_theme_file_loaded_under_the_wrong_name_is_refused_rather_than_renamed() {
        match parse(ThemeChoice::Votive.source(), "cold_crypt") {
            Err(ThemeFault::IdMismatch { expected, found }) => {
                assert_eq!(expected, "cold_crypt");
                assert_eq!(found, "votive");
            }
            other => panic!("expected an id mismatch, got {other:?}"),
        }
    }

    #[test]
    fn an_alias_naming_something_that_is_not_a_role_is_refused() {
        let source = cold_crypt_with("confirm = \"state.idle\"", "confirm = \"state.happy\"");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::UnknownAlias { key, found }) => {
                assert_eq!(key, "role.confirm");
                assert_eq!(found, "state.happy");
            }
            other => panic!("expected an unknown alias, got {other:?}"),
        }
    }

    #[test]
    fn a_short_tag_palette_is_refused_by_count() {
        let source = cold_crypt_with("  \"#8CF0B4\",   # 13.58 : 1\n", "");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::TagCount { found }) => assert_eq!(found, 7),
            other => panic!("expected a tag count fault, got {other:?}"),
        }
    }

    #[test]
    fn a_file_that_is_not_toml_is_refused_rather_than_half_read() {
        match parse("this is not a theme", "cold_crypt") {
            Err(ThemeFault::Syntax { .. }) => {}
            other => panic!("expected a syntax fault, got {other:?}"),
        }
    }

    #[test]
    fn every_choice_round_trips_through_its_config_word() {
        for choice in ThemeChoice::ALL {
            assert_eq!(ThemeChoice::from_key(choice.key()), Some(choice));
            assert!(
                ThemeChoice::accepted().contains(&choice.key()),
                "{} is missing from the accepted list",
                choice.key()
            );
        }
        assert_eq!(ThemeChoice::accepted().len(), ThemeChoice::ALL.len());
        assert_eq!(ThemeChoice::from_key("Cold_Crypt"), None);
    }

    #[test]
    fn a_refusal_names_the_theme_as_well_as_the_fault() {
        // `ThemeError`'s whole job: a message read in a notice or in `gentle doctor` says *which*
        // theme, without the caller having to add it.
        let error = super::ThemeError {
            theme: crate::theme::roles::ThemeId::new("votive".to_owned()),
            fault: ThemeFault::MissingKey {
                key: "text.dim".to_owned(),
            },
        };
        let rendered = error.to_string();
        assert!(rendered.contains("votive"), "{rendered}");
        assert!(rendered.contains("text.dim"), "{rendered}");
    }

    #[test]
    fn the_built_in_fallback_needs_no_file_at_all() {
        // The property that makes "refuse and keep drawing" honest: this value exists without
        // parsing anything, so there is no input on which agentlemancer has no colours.
        let fallback: Theme = built_in();
        assert_eq!(fallback.id().as_str(), "cold_crypt");
        assert!(fallback.is_default());
    }

    #[test]
    fn every_theme_choice_variant_is_in_all() {
        // Exhaustive, no `_` arm: a `ThemeChoice` added anywhere fails to compile here until it
        // is named in this match. `every_choice_round_trips_through_its_config_word` above only
        // loops over `ThemeChoice::ALL` itself, so it cannot see a choice `ALL` omits — this is
        // the test that would (the review's H4).
        for value in [
            ThemeChoice::ColdCrypt,
            ThemeChoice::Votive,
            ThemeChoice::Seance,
        ] {
            match value {
                ThemeChoice::ColdCrypt | ThemeChoice::Votive | ThemeChoice::Seance => {}
            }
            assert!(
                ThemeChoice::ALL.contains(&value),
                "{value:?} is missing from ThemeChoice::ALL"
            );
        }
    }

    #[test]
    fn every_shipped_theme_has_a_warm_armed_tint_of_its_own() {
        // The operator could not see which agent was armed (Arc 17 follow-up): the armed row
        // draws on `surface.armed`, which must read as neither selection tint — so it is a value
        // of its own, warm (red over blue) where the selection tints are cool or neutral, and
        // held by the whole gate above like every ground a row is drawn on.
        for choice in ThemeChoice::ALL {
            let loaded = theme(choice).unwrap_or_else(|error| panic!("{error}"));
            let armed = loaded.rgb(RoleName::SurfaceArmed);
            for tint in [RoleName::SurfaceSelection, RoleName::SurfaceSelectionIdle] {
                assert_ne!(armed, loaded.rgb(tint), "{}: armed is {tint}", choice.key());
            }
            assert!(
                armed.red > armed.blue,
                "{}: surface.armed {} is not warm",
                choice.key(),
                armed.hex()
            );
        }
    }

    #[test]
    fn an_armed_tint_a_text_role_cannot_be_read_on_is_refused_naming_it() {
        let source = cold_crypt_with(
            "armed          = \"#2E1E0A\"",
            "armed          = \"#6A5A40\"",
        );
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::Contrast { ground, .. }) => {
                assert!(ground.contains("surface.armed"), "{ground}");
            }
            other => panic!("expected a contrast fault, got {other:?}"),
        }
        let source = cold_crypt_with("armed          = \"#2E1E0A\"", "");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::MissingKey { key }) => assert_eq!(key, "surface.armed"),
            other => panic!("expected a missing key, got {other:?}"),
        }
    }

    #[test]
    fn every_shipped_theme_has_an_armed_worktree_tint_apart_from_both_armed_and_selection_tints() {
        // Arc 18, R10: an armed worktree's row is washed in `surface.armed_chamber`, a
        // value of its own in every theme, held DISTINCT_FLOOR away from the armed agent's tint
        // and from both selection tints, so an armed worktree reads as neither.
        for choice in ThemeChoice::ALL {
            let loaded = theme(choice).unwrap_or_else(|error| panic!("{error}"));
            let chamber = loaded.rgb(RoleName::SurfaceArmedChamber);
            for from in [
                RoleName::SurfaceArmed,
                RoleName::SurfaceSelection,
                RoleName::SurfaceSelectionIdle,
            ] {
                let distance = delta_e(chamber, loaded.rgb(from));
                assert!(
                    distance >= DISTINCT_FLOOR,
                    "{}: surface.armed_chamber {} is ΔE {distance:.1} from {from}",
                    choice.key(),
                    chamber.hex()
                );
            }
        }
    }

    /// `cold_crypt` with `surface.armed_chamber` set to `value` — chosen to clear every other
    /// gate — refused by the distinctness gate as too close to `from`, the pair named.
    fn assert_refused_as_too_close_to(value: &str, from: RoleName) {
        let source = cold_crypt_with(
            "armed_chamber  = \"#0C2A1C\"",
            &format!("armed_chamber  = \"{value}\""),
        );
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::TooClose {
                tint,
                from: found,
                delta_e,
                floor,
            }) => {
                assert_eq!(tint, RoleName::SurfaceArmedChamber, "{value}");
                assert_eq!(found, from, "{value}");
                assert!(delta_e < floor, "{value}: {delta_e} {floor}");
            }
            other => panic!("{value}: expected a distinctness fault, got {other:?}"),
        }
    }

    #[test]
    fn an_armed_worktree_tint_too_close_to_the_armed_agents_is_refused_naming_the_pair() {
        // One step from `surface.armed` (`#2E1E0A`): every contrast row still clears, so the
        // distinctness gate is what refuses it.
        assert_refused_as_too_close_to("#2E1E0B", RoleName::SurfaceArmed);
    }

    #[test]
    fn an_armed_worktree_tint_too_close_to_the_selection_tint_is_refused_naming_the_pair() {
        // Arc 18, R10 (review s5-arm F-1): one step from `surface.selection` (`#171D27`),
        // ΔE 0.5 from it and 23.2 from `surface.armed`, so the armed pair passes and the
        // selection pair is the one that refuses — an armed worktree must not read as selected.
        assert_refused_as_too_close_to("#181E28", RoleName::SurfaceSelection);
    }

    #[test]
    fn an_armed_worktree_tint_too_close_to_the_unfocused_selection_tint_is_refused_naming_it() {
        // Arc 18, R10 (review s5-arm F-1): `#041600` is ΔE 16.0 from
        // `surface.selection_idle` (`#12161C`) but 19.2 from `surface.selection` and over 17.6
        // from `surface.armed`, so only the unfocused selection pair refuses it. (The two
        // selection tints sit ΔE 4.6 apart, so a value much nearer the idle tint would be
        // refused against the focused one first.)
        assert_refused_as_too_close_to("#041600", RoleName::SurfaceSelectionIdle);
    }

    #[test]
    fn an_armed_worktree_tint_a_text_role_cannot_be_read_on_is_refused_naming_it() {
        let source = cold_crypt_with(
            "armed_chamber  = \"#0C2A1C\"",
            "armed_chamber  = \"#3A6A50\"",
        );
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::Contrast { ground, .. }) => {
                assert!(ground.contains("surface.armed_chamber"), "{ground}");
            }
            other => panic!("expected a contrast fault, got {other:?}"),
        }
        let source = cold_crypt_with("armed_chamber  = \"#0C2A1C\"", "");
        match parse(&source, "cold_crypt") {
            Err(ThemeFault::MissingKey { key }) => assert_eq!(key, "surface.armed_chamber"),
            other => panic!("expected a missing key, got {other:?}"),
        }
    }
}

// Acceptance tests that all three shipped themes carry the Done role (ADR-0029).
#[cfg(test)]
mod theme_done_acceptance_tests {
    use super::{COLD_CRYPT, SEANCE, ThemeFault, VOTIVE, parse};
    use crate::theme::roles::{RoleName, contract_rows};

    const THEMES: [(&str, &str); 3] = [
        (COLD_CRYPT, "cold_crypt"),
        (SEANCE, "seance"),
        (VOTIVE, "votive"),
    ];

    /// `text` with its `[state]` table's `done` line removed or replaced.
    fn with_done(text: &str, replacement: Option<&str>) -> String {
        let mut in_state = false;
        let mut out = String::new();
        for line in text.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('[') {
                in_state = trimmed.starts_with("[state]");
            }
            if in_state && trimmed.starts_with("done") {
                if let Some(replacement) = replacement {
                    out.push_str("done = \"");
                    out.push_str(replacement);
                    out.push_str("\"\n");
                }
                continue;
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    }

    /// The theme's `[surface] base` value — the background contrast is computed against.
    fn base(text: &str) -> String {
        text.lines()
            .find(|line| line.trim_start().starts_with("base"))
            .and_then(|line| line.split('"').nth(1))
            .map(str::to_owned)
            .unwrap_or_default()
    }

    #[test]
    fn the_role_table_holds_a_done_state_role() {
        // EDITED (Arc 18, R10 adds `surface.armed_chamber`, a twentieth scalar role; the
        // claim — Done is a role of the table, held by the contrast gate — is unchanged).
        assert_eq!(RoleName::SCALARS.len(), 20);
        assert!(RoleName::SCALARS.contains(&RoleName::StateDone));
        assert!(
            contract_rows()
                .iter()
                .any(|row| row.foreground == RoleName::StateDone),
            "the Done colour is held by the contrast gate like every state colour"
        );
    }

    #[test]
    fn every_shipped_theme_loads_with_its_own_done_colour() {
        for (text, id) in THEMES {
            let theme = match parse(text, id) {
                Ok(theme) => theme,
                Err(fault) => panic!("{id} must load: {fault:?}"),
            };
            let done = theme.rgb(RoleName::StateDone);
            assert_ne!(
                done,
                theme.rgb(RoleName::SurfaceBase),
                "{id}: a Done colour, not the base"
            );
            for other in [
                RoleName::StateIdle,
                RoleName::StateBusy,
                RoleName::StateWaiting,
                RoleName::StateDead,
                RoleName::StateUnknown,
            ] {
                assert_ne!(
                    done,
                    theme.rgb(other),
                    "{id}: Done needs a colour of its own"
                );
            }
        }
    }

    #[test]
    fn a_theme_missing_its_done_colour_is_a_load_refusal_not_a_fallback() {
        for (text, id) in THEMES {
            assert!(parse(&with_done(text, None), id).is_err(), "{id}");
        }
    }

    #[test]
    fn a_done_colour_that_fails_the_contrast_gate_is_a_load_refusal() {
        for (text, id) in THEMES {
            let failing = with_done(text, Some(&base(text)));
            assert!(
                matches!(
                    parse(&failing, id),
                    Err(ThemeFault::Contrast { .. } | ThemeFault::SharedValue { .. })
                ),
                "{id}"
            );
        }
    }
}
