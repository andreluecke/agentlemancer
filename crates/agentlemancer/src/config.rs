//! `config.toml`: the one hand-edited settings file, deliberately tiny.
//!
//! # Schema v1 — a soft one-way door
//!
//! ```toml
//! hints = "once"          # "once" (default) | "always" | "never"
//!
//! [arrivals]
//! mode = "append-right"   # "append-right" (default) | "portal"
//!
//! [portal]
//! animation = false       # false (default) | true
//!
//! [theme]
//! mode = "immersive"      # "immersive" (default, also when absent or invalid) | "plain" — the
//!                          # presentation and the words every surface speaks (`ADR-0051`)
//! name = "cold_crypt"     # "cold_crypt" (default) | "votive" | "seance" — a bad value degrades
//! tier = "unicode"        # "unicode" (default) | "nerdfont" | "ascii"  — to that key's default,
//! per_state = true        # true (default, distinct shapes) | false (one dot for every state)
//!                          # never a refusal to start (see "Failure honesty", below)
//!
//! [theme.harnesses.cc]    # also `oc` and `om`: a class (a short label) and one of five avatars
//! class = "the Scribe"    # at most 64 characters; a bad value degrades to its shipped default
//! avatar = "scribe"       # "scribe" | "bone-artificer" | "wisp" | "tomb" | "necromancer"
//!
//! [github]
//! pull_requests = true    # true (default) | false — false starts no `gh` process at all
//! hosts = []              # GitHub Enterprise hosts beside github.com, e.g. ["ghe.example.com"]
//!
//! [list]
//! dead = "shown"          # "shown" (default) | "hidden" — where `.` starts each session
//! sections = "shown"      # "shown" (default) | "hidden" — the Needs you and Working sections
//! animation = "on"        # "on" (default) | "off" — the shimmer, the sweep, the turning Busy
//!                          # glyph, and (immersive) the effects, title letters, mascot, tips and
//!                          # refusal shake
//!
//! [worktrees]
//! # hide = ["~/git/worktrees/*/scratch-*"]   # worktrees not drawn unless an agent is in them
//! # Where `gentle worktree add` puts a new worktree: `{parent}` (the folder holding the main
//! # checkout), `{repo}` (its folder name), `{slug}` (the branch with `/` made `-`; required),
//! # a leading `~/`. Unset is "{parent}/{repo}-{slug}". For example:
//! # path = "~/git/worktrees/{repo}/{slug}"
//!
//! [programs]
//! # Unset (the default) resolves each Harness's own name through the login shell. Absolute
//! # paths only.
//! # claude   = "/Users/you/.local/bin/claude"
//! # opencode = "/Users/you/.opencode/bin/opencode"
//! # omp      = "/Users/you/.local/bin/omp"
//! ```
//!
//! Every future version of this schema **adds** keys; it never repurposes or removes one
//! (the same discipline `agentlemancer_store`'s `state.json` and the hook event format follow,
//! scaled down to a file small enough that "soft" is honest — every key is optional, so there is
//! not yet a version marker to bump). [`ArrivalMode`] and [`HintMode`] are closed enums
//! for the same reason every domain enum in this workspace is: a future value must be added as a
//! new variant, which forces every match on it — [`crate::execute`], [`crate::run`],
//! [`crate::doctor`] — to decide what to do with it rather than silently falling through to
//! today's behaviour.
//!
//! # Failure honesty
//!
//! Mirrors `agentlemancer_store`'s philosophy for `state.json`, scaled to a config file nobody is
//! required to have:
//!
//! - **Missing file**: [`Config::default`], silently. Zero required setup, and today's
//!   behaviour is exactly the default.
//! - **Unreadable file, invalid TOML, or an unrecognized value for a known key** (a typo, or a
//!   mode this build does not implement yet): [`ConfigError`], naming the file, the offending
//!   position, and — for an unrecognized value — the accepted ones. Fail at Startup beats
//!   silently running with a config the user did not ask for.
//! - **An unknown key** (a typo'd key name, or a newer agentlemancer's config read by an older
//!   binary): not fatal. [`Loaded::unknown_keys`] carries it so the caller can surface it once —
//!   `crate::run` and `crate::doctor` both do — rather than either silently ignoring it (which
//!   would hide a typo) or refusing to start over it (which would break forward compatibility).
//! - **The *cosmetic table* — `[theme]` — is the documented
//!   carve-out from Fail at Startup** (`ADR-0014`'s Consequences, corrected by a round-2 QA
//!   finding: the text there claiming `[theme]` was "refused by name like every other closed set"
//!   was wrong the moment it shipped; `ADR-0015` widened the boundary from that one table to the
//!   *kind* of table it is). An unrecognized `theme.name` or `theme.tier`, a `theme.per_state` of
//!   the wrong TOML type, an invalid `theme.mode` or a `[theme.harnesses.*]` value that does not
//!   take does not stop startup: [`ThemeConfig`]'s own [`Deserialize`] impl never fails, and each
//!   bad key folds to that key's own default instead. What would have been a [`ConfigError`] is
//!   carried on [`ThemeConfig::refusals`] (and, for the mode and the harness customization, on
//!   [`ThemeConfig::mode_refusal`] and [`ThemeConfig::customization`]) instead, for
//!   [`crate::run::Shell::open`] to raise as a standing notice (and write to stderr, naming the
//!   rejected value and the accepted set) and for `gentle doctor`'s `theme.setting` and
//!   presentation rows to print in [`CosmeticRefusal::message`]'s own words.
//!
//!   The reason is not that these keys matter less: **a default palette does not *look* broken,
//!   a default vocabulary does not *read* broken, and a dead sidebar observes nothing** —
//!   refusing to start over a typo'd theme name or a misspelled vocabulary would silence the very
//!   process meant to be watching every other agent's session, for a preference the user can
//!   simply be told did not take. That reason is what defines the boundary, and it is why the
//!   boundary is a *kind* rather than a single table: a table qualifies when the whole of its
//!   effect is which words and colours reach the screen, so that ignoring it costs a preference
//!   and nothing else. `[arrivals]`, `[portal]`, `[github]`, `[list]`, `[programs]` and `hints`
//!   do not qualify — each of them changes what agentlemancer *does* (where a pane lands, whether it
//!   draws into somebody else's terminal, whether it runs `gh`, which agents the list offers to
//!   act on, what it exec's, how much it says), and silently substituting a default for any of
//!   those would be agentlemancer acting on a config the user did not write. Those keep strict Fail
//!   at Startup, unchanged.
//!
//!   The carve-out covers the whole table, its shape included — a `theme` value that is not even
//!   a table folds to every default with one recorded refusal.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::{HarnessKind, InertText};
use agentlemancer_core::github::{GithubHost, GithubHosts};
use agentlemancer_core::lexicon::Words;
use agentlemancer_ui::theme::{Avatar, Decorations, class_of};
use agentlemancer_ui::{
    Animation, DeadAgents, GlyphTier, PerState, Sections, ThemeChoice, ThemeMode,
};
use serde::Deserialize;

/// The whole of `config.toml`, parsed. See the module documentation for the schema.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Where a new arrival — a Called, Summoned, or Resurrected Session's pane — lands.
    pub arrivals: ArrivalsConfig,
    /// What a Portal designation does beyond recording itself.
    pub portal: PortalConfig,
    /// How often a refused action explains itself in full (`ADR-0005`, "Refusal hints").
    pub hints: HintMode,
    /// Where each Harness lives, for the user who would rather say than have agentlemancer
    /// resolve (`ADR-0010`).
    pub programs: HarnessesConfig,
    /// Which colours and which glyph tier the sidebar draws with (`ADR-0014`).
    pub theme: ThemeConfig,
    /// Which worktrees the list hides (`ADR-0031`); validated at load, Fail at Startup.
    pub worktrees: WorktreesConfig,
    /// Whether the GitHub lane asks `gh` about pull requests (`ADR-0034`), and which Enterprise
    /// hosts it asks besides github.com (`ADR-0048`); a non-boolean flag or an entry that is not a
    /// bare hostname refuses startup by name.
    pub github: GithubConfig,
    /// Whether the list starts each session with Dead agents shown or hidden (`.` toggles it);
    /// an unrecognized value refuses startup by name.
    pub list: ListConfig,
}

/// The `[worktrees]` table (`ADR-0031` "Which worktrees get a row", `ADR-0042` "Where").
///
/// `hide` is a list of globs (`globset`'s syntax, `*` never crossing a `/`, a leading `~/` for the
/// home folder). A worktree whose path matches one is not drawn and not probed, unless a living
/// agent is in it (V8). An invalid pattern, or one starting with `!`, refuses startup:
/// a hide rule that silently matched nothing would be a promise the list does not keep.
///
/// `path` is the folder template for new worktrees (`{parent}`, `{repo}`, `{slug}`, a leading
/// `~/`); an invalid one refuses startup the same way.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct WorktreesConfig {
    /// The hide patterns, as written.
    pub hide: Vec<String>,
    /// The folder template for new worktrees, as written; `None` is
    /// [`agentlemancer_core::worktree_path::DEFAULT_TEMPLATE`].
    pub path: Option<String>,
}

/// The `[theme]` table: which of the shipped themes, which glyph tier, and whether each state
/// gets its own shape.
///
/// All three keys are per-machine facts rather than design decisions, which is exactly why they
/// are here and not in the design files: a theme is a taste, a tier is a question about the font
/// the user's terminal actually has, and `per_state` is a fallback for a font whose distinct
/// state shapes still do not read cleanly even at the ascii tier. Everything else about the
/// design system — the role values, the glyph table itself — lives in `crates/agentlemancer-ui/design/`
/// and is reviewed there, not configured.
///
/// **The one table in this file with a hand-written [`Deserialize`], and it never fails**: see
/// the module doc's "Failure honesty" section for why the cosmetic tables are the documented
/// carve-out from Fail at Startup. Every other table keeps the derived, refusing behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeConfig {
    /// Which shipped theme to draw with. An unrecognized value falls back to
    /// [`ThemeChoice::default`] and is recorded on [`Self::refusals`] — **not** the same thing as
    /// a theme that parses but fails its own load checks, which is refused separately, later,
    /// with the failing pair named (`agentlemancer_ui::theme::load`); this key can still cost a user
    /// their preference, never their sidebar, just earlier and for a different reason.
    pub name: ThemeChoice,
    /// Which glyph tier to draw. **Never auto-detected**: font probing lies, and a wrong guess
    /// shifts every column in the pane, so this is the user's answer and `gentle doctor` prints one
    /// probe row per tier rather than agentlemancer guessing on their behalf. An unrecognized value
    /// falls back to [`GlyphTier::default`] and is recorded on [`Self::refusals`].
    pub tier: GlyphTier,
    /// `true` (the default) draws [`PerState::Distinct`] — five silhouettes, one per
    /// [`agentlemancer_core::domain::CardState`]; `false` restores [`PerState::OneShape`], the one dot
    /// `theme.rs` drew for every state before `ADR-0014`. [`PerState::default()`] is already
    /// `Distinct`, so a missing key and an explicit `per_state = true` are the same value. A
    /// value that is not a TOML boolean falls back to `true` and is recorded on
    /// [`Self::refusals`].
    pub per_state: PerState,
    /// The effective presentation and words (`ADR-0051`): `Immersive` when `mode` is absent or
    /// refused. Palette, tier and `per_state` are independent of it.
    pub mode: ThemeMode,
    /// `Some` when `mode` was present and not one of `plain`, `immersive` (any TOML type): said
    /// once, as its own notice and doctor row, not also in [`Self::refusals`].
    pub mode_refusal: Option<CosmeticRefusal>,
    /// The effective class and avatar of each harness, every field independently defaulted.
    pub harnesses: Decorations,
    /// Every `[theme.harnesses]` note, in walk order (`Customization`).
    pub customization: Vec<Customization>,
    /// Every other `[theme]` key this config could not honour, in the order they were read — empty
    /// is the common, healthy case. [`crate::run::Shell::open`] raises one standing notice per
    /// entry (and writes each to stderr); `gentle doctor`'s `theme.setting` row prints them the same
    /// way.
    pub refusals: Vec<CosmeticRefusal>,
}

impl Default for ThemeConfig {
    /// The built-in presentation: immersive, every default of the table.
    fn default() -> Self {
        Self {
            name: ThemeChoice::default(),
            tier: GlyphTier::default(),
            per_state: PerState::default(),
            mode: ThemeMode::Immersive,
            mode_refusal: None,
            harnesses: Decorations::shipped(),
            customization: Vec::new(),
            refusals: Vec::new(),
        }
    }
}

/// One `[theme.harnesses]` note (`ADR-0051`): a value that did not take or a key this build does
/// not know. Said once at startup (stderr and a standing notice) and in `gentle doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Customization {
    /// A present value that did not take: that field (or table) uses its shipped default.
    Invalid {
        /// The dotted key, e.g. `theme.harnesses.cc.class` — as the user wrote it.
        path: String,
        /// Why, in words (never the raw value: a string is `{:?}`-escaped).
        reason: String,
    },
    /// A harness table or field this build does not know: ignored.
    Unknown {
        /// The dotted key.
        path: String,
    },
}

/// One startup theme notice (`ADR-0051`): its text — what a standing notice's summary, the stderr
/// line and doctor's `theme notice:` row all print — and its detail, the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeNotice {
    /// The one-line notice; every foreign string in it already minted inert.
    pub text: String,
    /// The reason behind it, minted inert likewise.
    pub detail: String,
}

impl<'de> Deserialize<'de> for ThemeConfig {
    /// Reads `[theme]` permissively: a bad `name`, `tier`, or `per_state` can never make this
    /// fail (module doc, "Failure honesty"). Routes through [`toml::Value`] rather than a
    /// `#[serde(default)]`-per-field derive precisely so a wrong value can be *inspected and
    /// folded*, instead of propagating a `D::Error` the derive would have no way to swallow.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = toml::Value::deserialize(deserializer)?;
        Ok(Self::from_raw(&value))
    }
}

impl ThemeConfig {
    /// Resolves a raw `[theme]` value into a [`ThemeConfig`] that always has *something*
    /// drawable in every field — never an error, per the module's one carve-out.
    fn from_raw(value: &toml::Value) -> Self {
        let mut refusals = Vec::new();

        let toml::Value::Table(table) = value else {
            // The `[theme]` key itself was given a value that is not even a table (e.g. a bare
            // `theme = "cold_crypt"` at the top level). Every key inside falls back, same as an
            // absent table, and one refusal names the whole thing rather than three redundant
            // ones for keys that were never reached.
            refusals.push(CosmeticRefusal {
                key: "theme",
                found: describe_toml_value(value),
                accepted: &["a table of `name`, `tier`, `per_state`, `mode`, `harnesses`"],
                fallback: "the built-in defaults for name, tier, per_state, mode and harnesses",
            });
            return Self {
                refusals,
                ..Self::default()
            };
        };

        let name = resolve_closed_word(
            table.get("name"),
            "theme.name",
            ThemeChoice::accepted(),
            ThemeChoice::from_key,
            ThemeChoice::default(),
            ThemeChoice::default().key(),
            &mut refusals,
        );
        let tier = resolve_closed_word(
            table.get("tier"),
            "theme.tier",
            GlyphTier::accepted(),
            GlyphTier::from_key,
            GlyphTier::default(),
            GlyphTier::default().key(),
            &mut refusals,
        );
        let per_state = resolve_per_state(table.get("per_state"), &mut refusals);
        let mut mode_refusals = Vec::new();
        let mode = resolve_closed_word(
            table.get("mode"),
            "theme.mode",
            ThemeMode::accepted(),
            ThemeMode::from_key,
            ThemeMode::Immersive,
            ThemeMode::Immersive.key(),
            &mut mode_refusals,
        );
        let mut customization = Vec::new();
        let harnesses = resolve_harnesses(table.get("harnesses"), &mut customization);

        Self {
            name,
            tier,
            per_state,
            mode,
            mode_refusal: mode_refusals.pop(),
            harnesses,
            customization,
            refusals,
        }
    }
}

/// Resolves `[theme.harnesses]` (`ADR-0051`): every field of every harness
/// independently — absent is the shipped default and says nothing; a present value that does not
/// take is the shipped default and a [`Customization::Invalid`]; a key this build does not know is a
/// [`Customization::Unknown`]. Never an error.
fn resolve_harnesses(found: Option<&toml::Value>, notes: &mut Vec<Customization>) -> Decorations {
    let mut decorations = Decorations::shipped();
    let Some(value) = found else {
        return decorations;
    };
    let toml::Value::Table(table) = value else {
        notes.push(Customization::Invalid {
            path: "theme.harnesses".to_owned(),
            reason: format!("not a table: {}", describe_toml_value(value)),
        });
        return decorations;
    };
    for (key, harness) in table {
        let kind = match key.as_str() {
            "cc" => HarnessKind::ClaudeCode,
            "oc" => HarnessKind::Opencode,
            "om" => HarnessKind::Omp,
            other => {
                notes.push(Customization::Unknown {
                    path: format!("theme.harnesses.{other}"),
                });
                continue;
            }
        };
        let path = format!("theme.harnesses.{key}");
        let toml::Value::Table(fields) = harness else {
            notes.push(Customization::Invalid {
                path,
                reason: format!("not a table: {}", describe_toml_value(harness)),
            });
            continue;
        };
        let effective = decorations.get_mut(kind);
        for (field, value) in fields {
            let field_path = format!("{path}.{field}");
            match field.as_str() {
                "class" => match value.as_str() {
                    Some(raw) => match class_of(raw) {
                        Ok(class) => effective.class = class,
                        Err(refusal) => notes.push(Customization::Invalid {
                            path: field_path,
                            reason: refusal.reason(),
                        }),
                    },
                    None => notes.push(Customization::Invalid {
                        path: field_path,
                        reason: format!("not a string: {}", describe_toml_value(value)),
                    }),
                },
                "avatar" => match value.as_str() {
                    Some(raw) => match Avatar::from_key(raw) {
                        Some(avatar) => effective.avatar = avatar,
                        None => notes.push(Customization::Invalid {
                            path: field_path,
                            reason: format!(
                                "{} is not one of: {}",
                                describe_toml_value(value),
                                Avatar::accepted().join(", ")
                            ),
                        }),
                    },
                    None => notes.push(Customization::Invalid {
                        path: field_path,
                        reason: format!("not a string: {}", describe_toml_value(value)),
                    }),
                },
                _ => notes.push(Customization::Unknown { path: field_path }),
            }
        }
    }
    decorations
}

/// One value in a **cosmetic table** that could not be honoured, and what took its place instead.
///
/// The cosmetic table — `[theme]` — is the documented carve-out from this
/// file's "Fail at Startup" contract (module doc, "Failure honesty"; `ADR-0014`'s Consequences as
/// corrected by a round-2 QA finding, widened to the *kind* of table by `ADR-0015`): an invalid
/// `theme.name`, `theme.tier` or `theme.per_state` degrades to that key's own
/// default rather than refusing to start, because **a default palette does not *look* broken, a
/// default vocabulary does not *read* broken, and a dead sidebar observes nothing**.
///
/// One type rather than one per key, because every refusal is the same fact with a different key
/// in it, and a user reading a notice, a stderr line and a `doctor` row must not be told it three
/// ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CosmeticRefusal {
    /// The dotted key, e.g. `theme.name`.
    pub key: &'static str,
    /// What was found there, already worded for a reader: a quoted string for the common typo
    /// case, or a description of the TOML shape for the wrong-type case (`per_state = "true"`).
    pub found: String,
    /// Every value this key would have accepted.
    pub accepted: &'static [&'static str],
    /// What this key fell back to.
    pub fallback: &'static str,
}

impl CosmeticRefusal {
    /// The refusal, worded once, so [`crate::run::Shell::open`]'s notice/stderr pair and
    /// `gentle doctor`'s `theme.setting` rows can never say it two ways.
    #[must_use]
    pub fn message(&self) -> String {
        format!(
            "{}: {} is not one of: {}; using {} instead",
            self.key,
            self.found,
            self.accepted.join(", "),
            self.fallback
        )
    }
}

/// Describes a raw TOML value for a [`CosmeticRefusal`]: quoted for a string (the common
/// typo case), named for every other shape (the wrong-type case `gentle-qa`'s `--theme-line` exists
/// to drive).
fn describe_toml_value(value: &toml::Value) -> String {
    match value {
        toml::Value::String(found) => format!("{found:?}"),
        toml::Value::Boolean(found) => format!("{found} (a boolean)"),
        toml::Value::Integer(found) => format!("{found} (an integer)"),
        toml::Value::Float(found) => format!("{found} (a float)"),
        toml::Value::Datetime(_) => "a datetime".to_owned(),
        toml::Value::Array(_) => "an array".to_owned(),
        toml::Value::Table(_) => "a table".to_owned(),
    }
}

/// Resolves one `[theme]` key that names a closed set of words (`name`, `tier`), permissively:
/// absent falls back silently (the ordinary "not set" case); present but unusable — the wrong
/// type, or a string no variant answers to — falls back too, but is recorded.
fn resolve_closed_word<T: Copy>(
    found: Option<&toml::Value>,
    key: &'static str,
    accepted: &'static [&'static str],
    parse: fn(&str) -> Option<T>,
    fallback: T,
    fallback_label: &'static str,
    refusals: &mut Vec<CosmeticRefusal>,
) -> T {
    let Some(value) = found else {
        return fallback;
    };
    if let Some(parsed) = value.as_str().and_then(parse) {
        return parsed;
    }
    refusals.push(CosmeticRefusal {
        key,
        found: describe_toml_value(value),
        accepted,
        fallback: fallback_label,
    });
    fallback
}

/// Resolves `theme.per_state`, the one `[theme]` key that is a plain boolean rather than a
/// closed set of words — same permissive-with-a-record discipline as [`resolve_closed_word`].
fn resolve_per_state(found: Option<&toml::Value>, refusals: &mut Vec<CosmeticRefusal>) -> PerState {
    const ACCEPTED: &[&str] = &["true", "false"];

    let Some(value) = found else {
        return PerState::default();
    };
    if let toml::Value::Boolean(distinct) = value {
        return if *distinct {
            PerState::Distinct
        } else {
            PerState::OneShape
        };
    }
    refusals.push(CosmeticRefusal {
        key: "theme.per_state",
        found: describe_toml_value(value),
        accepted: ACCEPTED,
        fallback: "true",
    });
    PerState::default()
}

impl Config {
    /// The words every surface speaks: the effective theme mode's (`ADR-0051`).
    #[must_use]
    pub const fn words(&self) -> Words {
        self.theme.mode.words()
    }

    /// Every startup theme notice, in order: the mode's, then the customization's
    /// (`ADR-0051`). Every foreign string — a harness key a user spelled, a reason
    /// holding an escaped value — is minted [`InertText`] here, at the interpolation, so the stderr
    /// line, the standing notice and doctor's `theme notice:` row all print it without a second
    /// encoding.
    #[must_use]
    pub fn theme_notices(&self) -> Vec<ThemeNotice> {
        let inert = |text: &str| InertText::from_untrusted(text).as_str().to_owned();
        let mut notices = Vec::new();
        if let Some(refusal) = &self.theme.mode_refusal {
            notices.push(ThemeNotice {
                text: "invalid theme mode; using immersive".to_owned(),
                detail: inert(&refusal.message()),
            });
        }
        for note in &self.theme.customization {
            notices.push(match note {
                Customization::Invalid { path, reason } => ThemeNotice {
                    text: format!("invalid theme customization {}; using default", inert(path)),
                    detail: inert(reason),
                },
                Customization::Unknown { path } => ThemeNotice {
                    text: format!("unknown theme customization {}; ignored", inert(path)),
                    detail: "this build knows cc, oc, om and their class and avatar".to_owned(),
                },
            });
        }
        notices
    }
}

/// The `[arrivals]` table.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ArrivalsConfig {
    /// How an arrival that the user did not explicitly send elsewhere is placed.
    ///
    /// Read only for the *default* arrival — the one `enter`-equivalent gesture, the come-here
    /// keys, and the Summon overlay's plain `enter`. `t` and `w` say "send it to a new tab / a
    /// new window" outright, and no mode reinterprets that (`ADR-0005`).
    pub mode: ArrivalMode,
}

/// The `[portal]` table: what designating the Portal does *besides* recording the choice.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct PortalConfig {
    /// Whether a successful designation draws the **portal** — a 1.5-second purple ellipse — in
    /// the designated pane itself, as confirmation where the user is already looking
    /// (`agentlemancer_system::portal`).
    ///
    /// **Default `false`, and that default is the decision, not an oversight.** The animation
    /// ends by blanking its own bounding box rather than restoring what was underneath (there is
    /// no query-free way to read a pane's contents back), so over a plain shell prompt it leaves
    /// a blank rectangle until the next repaint. That is visible harm to somebody who did not
    /// ask for a flourish, and the prime directive puts the burden of proof on the side that
    /// writes into a pane agentlemancer does not own.
    ///
    /// On or off, the designation itself is bit-identical: the portal is fired only after the
    /// designation has succeeded and been reported, on a thread that cannot block, delay or fail
    /// it, and nothing it does or fails to do is ever recorded as state.
    #[serde(deserialize_with = "animation_flag")]
    pub animation: bool,
}

impl PortalConfig {
    /// Every value this build accepts for `animation` — for `crate::doctor`'s "== Config =="
    /// section and for the refusal message [`animation_flag`] writes, kept in one place so a
    /// reader of either sees the same two words.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["true", "false"]
    }
}

/// Deserializes `portal.animation`, refusing anything that is not a TOML boolean **by name**.
///
/// `bool`'s own `Deserialize` would say only "expected a boolean", which is the one thing this
/// schema's other keys never do: every closed set in this file refuses by listing what it would
/// have accepted (see [`ArrivalMode::accepted`]). Routing the value through [`toml::Value`] first
/// costs one match and buys that sentence, with `toml`'s own span still naming the line.
fn animation_flag<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    boolean_or_refuse(
        &toml::Value::deserialize(deserializer)?,
        &format!(
            "`portal.animation` to be one of: {}",
            PortalConfig::accepted().join(", ")
        ),
    )
}

/// The `[github]` table (`ADR-0034`; `hosts`: `ADR-0048`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct GithubConfig {
    /// Whether the GitHub lane may run the user's `gh` to read a drawn worktree's pull request
    /// and checks. **Default `true`**; `false` starts no `gh` process at all, and every PR line
    /// reads off. Read once at startup, like every key here: a change takes effect on the next
    /// start.
    #[serde(deserialize_with = "pull_requests_flag")]
    pub pull_requests: bool,
    /// The GitHub Enterprise Server hosts a push URL may name besides github.com, each a bare
    /// hostname, lower-cased, duplicates dropped. **Default empty**: a push URL on any host not
    /// listed reads `Unknown` and no `gh` process is started for it — the user's `gh` would send
    /// an inherited Enterprise token to whatever host it is asked about. A value with a scheme,
    /// a user, a port, a path or whitespace, or an empty one, refuses startup naming the entry.
    #[serde(deserialize_with = "github_hosts")]
    pub hosts: Vec<GithubHost>,
}

impl Default for GithubConfig {
    fn default() -> Self {
        Self {
            pull_requests: true,
            hosts: Vec::new(),
        }
    }
}

impl GithubConfig {
    /// Every value this build accepts for `pull_requests` — for `crate::doctor`'s "== Config =="
    /// row and for [`pull_requests_flag`]'s refusal.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["true", "false"]
    }

    /// The hosts a push URL is read as GitHub on: github.com and every `hosts` entry.
    #[must_use]
    pub fn known_hosts(&self) -> GithubHosts {
        GithubHosts::new(&self.hosts)
    }
}

/// Deserializes `github.hosts`: a TOML array of strings, each read by [`GithubHost::parse`]; a
/// value of another shape, or an entry that is not a bare hostname, refuses **by name**, the
/// entry quoted and what is wrong with it said.
fn github_hosts<'de, D>(deserializer: D) -> Result<Vec<GithubHost>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{Error as _, Unexpected};

    let expected = "`github.hosts` to be a list of bare hostnames, e.g. [\"ghe.example.com\"]";
    let value = toml::Value::deserialize(deserializer)?;
    let toml::Value::Array(entries) = &value else {
        return Err(D::Error::invalid_type(
            Unexpected::Other(&describe_toml_value(&value)),
            &expected,
        ));
    };
    let mut hosts: Vec<GithubHost> = Vec::new();
    for entry in entries {
        let toml::Value::String(text) = entry else {
            return Err(D::Error::invalid_type(
                Unexpected::Other(&describe_toml_value(entry)),
                &expected,
            ));
        };
        let host = GithubHost::parse(text).map_err(|refusal| {
            D::Error::custom(format!(
                "`github.hosts` entry {text:?} is not a bare hostname: {}",
                refusal.words()
            ))
        })?;
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    Ok(hosts)
}

/// Deserializes `github.pull_requests`, refusing anything that is not a TOML boolean **by
/// name**, exactly as [`animation_flag`] does for `portal.animation`.
fn pull_requests_flag<'de, D>(deserializer: D) -> Result<bool, D::Error>
where
    D: serde::Deserializer<'de>,
{
    boolean_or_refuse(
        &toml::Value::deserialize(deserializer)?,
        &format!(
            "`github.pull_requests` to be one of: {}",
            GithubConfig::accepted().join(", ")
        ),
    )
}

/// A TOML boolean, or a refusal saying what was found and `expected` (which names the key and
/// the accepted values).
fn boolean_or_refuse<E: serde::de::Error>(value: &toml::Value, expected: &str) -> Result<bool, E> {
    use serde::de::Unexpected;

    // Exhaustive: a TOML value shape this build does not know cannot slip through as `true`.
    let found = match value {
        toml::Value::Boolean(flag) => return Ok(*flag),
        toml::Value::String(found) => Unexpected::Str(found),
        toml::Value::Integer(found) => Unexpected::Signed(*found),
        toml::Value::Float(found) => Unexpected::Float(*found),
        toml::Value::Datetime(_) => Unexpected::Other("a datetime"),
        toml::Value::Array(_) => Unexpected::Seq,
        toml::Value::Table(_) => Unexpected::Map,
    };
    Err(E::invalid_type(found, &expected))
}

/// The `[list]` table: how the list starts each session (`ADR-0035`'s 2026-10-18 note,
/// `ADR-0037`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct ListConfig {
    /// Whether Dead agents start shown (the default) or hidden. `.` toggles it for the rest of
    /// the session; nothing is written back, so the next start reads this key again. Read once
    /// at startup, like every key here.
    #[serde(deserialize_with = "dead_agents")]
    pub dead: DeadAgents,
    /// Whether the list draws the Needs you and Working sections on top of the tree (the
    /// default) or lists every agent under its worktree only (`ADR-0037`, C1). Read once at
    /// startup; no key changes it.
    #[serde(deserialize_with = "list_sections")]
    pub sections: Sections,
    /// Whether the list animates: the `NEEDS YOU` header's shimmer, the sweep across a row
    /// that just entered Needs you and a Busy agent's turning glyph (`ADR-0041`). Off, nothing
    /// moves and nothing wakes the loop for a frame. Read once at startup; no key changes it.
    #[serde(deserialize_with = "list_animation")]
    pub animation: Animation,
}

/// Deserializes `list.dead` through [`list_choice`].
fn dead_agents<'de, D>(deserializer: D) -> Result<DeadAgents, D::Error>
where
    D: serde::Deserializer<'de>,
{
    list_choice(
        deserializer,
        "list.dead",
        DeadAgents::accepted(),
        DeadAgents::from_key,
    )
}

/// Deserializes `list.sections` through [`list_choice`].
fn list_sections<'de, D>(deserializer: D) -> Result<Sections, D::Error>
where
    D: serde::Deserializer<'de>,
{
    list_choice(
        deserializer,
        "list.sections",
        Sections::accepted(),
        Sections::from_key,
    )
}

/// Deserializes `list.animation` through [`list_choice`].
fn list_animation<'de, D>(deserializer: D) -> Result<Animation, D::Error>
where
    D: serde::Deserializer<'de>,
{
    list_choice(
        deserializer,
        "list.animation",
        Animation::accepted(),
        Animation::from_key,
    )
}

/// Deserializes one `[list]` key whose values are the closed set `accepted`, refusing anything
/// `from_key` does not read **by name**, with `toml`'s span naming the line — the same sentence
/// every closed set in this file refuses with.
fn list_choice<'de, D, T>(
    deserializer: D,
    key: &str,
    accepted: &[&str],
    from_key: fn(&str) -> Option<T>,
) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{Error as _, Unexpected};

    let expected = format!("`{key}` to be one of: {}", accepted.join(", "));
    let expected = expected.as_str();
    let value = toml::Value::deserialize(deserializer)?;
    // Exhaustive: a TOML shape this build does not know cannot slip through as a value.
    let found = match &value {
        toml::Value::String(found) => {
            return from_key(found)
                .ok_or_else(|| D::Error::invalid_value(Unexpected::Str(found), &expected));
        }
        toml::Value::Boolean(found) => Unexpected::Bool(*found),
        toml::Value::Integer(found) => Unexpected::Signed(*found),
        toml::Value::Float(found) => Unexpected::Float(*found),
        toml::Value::Datetime(_) => Unexpected::Other("a datetime"),
        toml::Value::Array(_) => Unexpected::Seq,
        toml::Value::Table(_) => Unexpected::Map,
    };
    Err(D::Error::invalid_type(found, &expected))
}

/// The `[programs]` table (the wire spelling; the concept is the **Harness**, CONTEXT.md): the
/// absolute path of a Harness, for the user who would rather name it than have the login shell
/// resolve it (`ADR-0010`).
///
/// **Every key is optional and every key defaults to "resolve it".** With none set — the shipped
/// default — Summon and Resurrect exec the harness's bare name (`claude`, `opencode`, `omp`) through the
/// login shell, which is what puts the user's own `PATH` in front of it. Setting a key replaces
/// only the *spelling*: the spawn still runs through that same login shell, so an agent started
/// from a configured path still gets the environment the user's own panes have.
///
/// A key is not a place to record where agentlemancer *found* something — nothing writes this file —
/// and there is no `shell` key: the login shell is fixed on purpose
/// (`agentlemancer_system::login_shell`), and a machine without it is a report `agentlemancer doctor` makes,
/// not a setting.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct HarnessesConfig {
    /// What Resurrect and Summon exec for Claude Code, or `None` to resolve `claude` through the
    /// login shell.
    #[serde(deserialize_with = "harness_path")]
    pub claude: Option<PathBuf>,
    /// What Resurrect and Summon exec for opencode, or `None` to resolve `opencode` through the
    /// login shell.
    #[serde(deserialize_with = "harness_path")]
    pub opencode: Option<PathBuf>,
    /// What Resurrect and Summon exec for omp, or `None` to resolve `omp` through the
    /// login shell.
    #[serde(deserialize_with = "harness_path")]
    pub omp: Option<PathBuf>,
}

impl HarnessesConfig {
    /// What a `[programs]` value must be, worded once — for [`harness_path`]'s refusal and for
    /// `crate::doctor`'s "== Config ==" section, so a user who reads either sees the same
    /// sentence.
    ///
    /// Prose rather than [`ArrivalMode::accepted`]'s list of values, because the accepted set
    /// here is not closed: it is every absolute path on the machine.
    #[must_use]
    pub const fn requirement() -> &'static str {
        "an absolute path to the harness, with no NUL character in it"
    }

    /// This Harness's configured spelling, or `None` to resolve its bare name through the login
    /// shell.
    ///
    /// The wire spelling of `[programs]` — `claude`/`opencode`/`omp` as named keys — is frozen
    /// (a one-way door: it is what a user's `config.toml` already says), but every *reader* goes
    /// through this one exhaustive match instead of naming a field directly, so a new Harness
    /// added to [`HarnessKind`] fails to compile here until this table has an answer for it too
    /// (H1/M9).
    #[must_use]
    pub fn path(&self, harness: HarnessKind) -> Option<&Path> {
        match harness {
            HarnessKind::ClaudeCode => self.claude.as_deref(),
            HarnessKind::Opencode => self.opencode.as_deref(),
            HarnessKind::Omp => self.omp.as_deref(),
        }
    }

    /// How this harness's spelling reads in a report: the configured path, or the default named
    /// as what it is.
    ///
    /// One function for every row, so no two harnesses can ever come to describe the same
    /// situation two ways.
    #[must_use]
    pub fn describe(harness: Option<&Path>) -> String {
        match harness {
            Some(path) => path.display().to_string(),
            None => "(default: resolved through the login shell)".to_owned(),
        }
    }
}

/// Deserializes a `[programs]` value, refusing anything that is not an absolute path without a NUL
/// **by name**.
///
/// Fail at Install Time, applied to a setting whose failure would otherwise land minutes later on
/// a Resurrect: a relative path resolves against whatever directory the pane happens to start in,
/// and a NUL cannot be composed into the login-shell command line at all
/// (`agentlemancer_system::login_shell` refuses it there too, as the backstop). A single quote is
/// escaped there and refused nowhere. Both refusals are worth stopping startup for, where the
/// message can name the file and the line.
///
/// Existence is deliberately **not** checked: a path that exists now may not at Resurrect time and
/// vice versa, and a startup that refused on a harness the user has not installed yet would be
/// refusing on a fact that is not yet true.
fn harness_path<'de, D>(deserializer: D) -> Result<Option<PathBuf>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::{Error as _, Unexpected};

    let expected = HarnessesConfig::requirement();
    let value = toml::Value::deserialize(deserializer)?;
    // Exhaustive: a TOML shape this build does not know cannot slip through as a path.
    let found = match value {
        toml::Value::String(ref found) => {
            let path = Path::new(found);
            if found.is_empty() || !path.is_absolute() || found.contains('\0') {
                return Err(D::Error::invalid_value(Unexpected::Str(found), &expected));
            }
            return Ok(Some(path.to_path_buf()));
        }
        toml::Value::Boolean(found) => Unexpected::Bool(found),
        toml::Value::Integer(found) => Unexpected::Signed(found),
        toml::Value::Float(found) => Unexpected::Float(found),
        toml::Value::Datetime(_) => Unexpected::Other("a datetime"),
        toml::Value::Array(_) => Unexpected::Seq,
        toml::Value::Table(_) => Unexpected::Map,
    };
    Err(D::Error::invalid_type(found, &expected))
}

/// How a new arrival is placed — closed, so a future mode forces every consumer's match to
/// decide what it does with it rather than falling through to today's behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ArrivalMode {
    /// Append the arriving pane at the right edge of the necromancer's own tab — the default,
    /// and the mode that needs no setup at all.
    #[default]
    AppendRight,
    /// Rotate the arriving pane through one designated **Portal**, banishing whatever was
    /// there to the **Shadowrealm** — alive, still working, out of sight (`ADR-0005`).
    ///
    /// Needs a Portal to have been designated (`gentle portal`, or the in-TUI picker on `p`). An
    /// arrival in this mode with no usable Portal falls back to [`Self::AppendRight`] *for that
    /// arrival* and says so, naming the remedy; it never picks a Portal of its own.
    Portal,
}

impl ArrivalMode {
    /// Every value this build accepts for `mode` — for `doctor`'s "== Config ==" section, and
    /// documented here as the list `toml`'s own error message names when a value is not one of
    /// them.
    ///
    /// A plain array, not derived from the enum: Rust has no built-in way to enumerate an enum's
    /// variants, and a crate that provides one (`strum` and friends) is not worth pulling in for
    /// one constant (Boring Tech First). `every_accepted_value_round_trips`, below, is what
    /// keeps this list honest instead — it fails the moment a variant is added here without
    /// being added there.
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["append-right", "portal"]
    }
}

/// How often a refused action explains itself in full — the tutorial pattern (`ADR-0005`).
///
/// Applies to **action refusals only**: a `Planned::Refuse` that reached the UI. Degradation
/// notices are never affected by this setting and stay verbose always, because a degraded
/// reading is not something a user learns once and then stops needing to be told about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HintMode {
    /// Explain each **kind** of refusal in full the first time it happens, and afterwards show
    /// only the visual effect. The default: a remedy you have already read is noise, and the
    /// shake still says "that did nothing" without a word.
    ///
    /// "First time" is remembered in a sidecar file (`crate::sidecar`), so it survives restarts
    /// — and losing that file simply re-shows the hints, which is why it is not a one-way door.
    #[default]
    Once,
    /// Explain every refusal in full, every time — the behaviour before hints existed.
    Always,
    /// Never explain: the visual effect alone. For a user who knows the map and wants a quiet
    /// sidebar. Nothing is hidden that was not also shown as a shake.
    Never,
}

impl HintMode {
    /// Every value this build accepts for `hints` — kept honest by the same pair of tests
    /// [`ArrivalMode::accepted`] is (a round-trip and an exhaustive match).
    #[must_use]
    pub const fn accepted() -> &'static [&'static str] {
        &["once", "always", "never"]
    }
}

/// What `config.toml` held, plus what the file itself said about how it was read — everything
/// `crate::doctor`'s "== Config ==" section and `crate::run`'s startup notice need, in one
/// value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded {
    /// The parsed config — `Config::default()` when the file did not exist.
    pub config: Config,
    /// Whether `config.toml` existed at `path`. `false` means every field in `config` is a
    /// default, not a value read from disk.
    pub existed: bool,
    /// Every key this build does not recognize, dotted for a nested one (e.g. `arrivals.mood`),
    /// in the order [`unknown_keys`] walks the schema. Empty is the common, healthy case.
    pub unknown_keys: Vec<String>,
    /// `[worktrees] hide`, compiled once here (`~/` expanded from the home folder).
    pub hide: crate::hide::HideSet,
    /// `[worktrees] path`, parsed and validated once here; the default when unset.
    pub worktree_path: agentlemancer_core::worktree_path::PathTemplate,
}

/// Why `config.toml` could not be loaded — `crate::run` and `crate::doctor` both refuse to start
/// on either variant (module docs: "Fail at Startup").
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// The file exists but could not be read — permissions, or something not a regular file at
    /// that path.
    #[error("{}: could not be read: {source}", path.display())]
    Unreadable {
        /// The path that was attempted.
        path: PathBuf,
        /// The OS error.
        #[source]
        source: io::Error,
    },
    /// The file could be read but is not valid `config.toml` for this schema: invalid TOML
    /// syntax, a wrong type, or an unrecognized value for a known key. `toml`'s own span-aware
    /// `Display` names the line, column, and — for an unrecognized enum value — the accepted
    /// ones, so nothing here re-derives that message.
    #[error("{}: invalid config: {source}", path.display())]
    Invalid {
        /// The path that was attempted.
        path: PathBuf,
        /// The parse error, carrying its own position.
        #[source]
        source: toml::de::Error,
    },
    /// A `[worktrees] hide` pattern is not a usable glob (`ADR-0031`).
    #[error("{}: invalid `[worktrees] hide` pattern: {source}", path.display())]
    InvalidHideGlob {
        /// The path that was attempted.
        path: PathBuf,
        /// Which pattern, and why.
        #[source]
        source: crate::hide::HideError,
    },
    /// `[worktrees] path` is not a usable template (`ADR-0042`).
    #[error("{}: invalid `[worktrees] path` template {source}", path.display())]
    InvalidWorktreePath {
        /// The path that was attempted.
        path: PathBuf,
        /// The template, and what is wrong with it.
        #[source]
        source: agentlemancer_core::worktree_path::TemplateError,
    },
}

/// Loads and validates `config.toml` at `path`. See the module documentation for what each
/// failure mode means.
///
/// # Errors
///
/// [`ConfigError`] — see the module documentation's "Failure honesty" section. A missing file is
/// not an error: it returns `Ok` with [`Loaded::existed`] false and `config` at its default.
pub fn load(path: &Path) -> Result<Loaded, ConfigError> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Loaded {
                config: Config::default(),
                existed: false,
                unknown_keys: Vec::new(),
                hide: crate::hide::HideSet::empty(),
                worktree_path: agentlemancer_core::worktree_path::PathTemplate::default_template(),
            });
        }
        Err(source) => {
            return Err(ConfigError::Unreadable {
                path: path.to_owned(),
                source,
            });
        }
    };

    let config: Config = toml::from_str(&content).map_err(|source| ConfigError::Invalid {
        path: path.to_owned(),
        source,
    })?;
    let hide =
        crate::hide::HideSet::compile(&config.worktrees.hide, crate::paths::home().ok().as_deref())
            .map_err(|source| ConfigError::InvalidHideGlob {
                path: path.to_owned(),
                source,
            })?;
    let worktree_path = config.worktrees.path.as_deref().map_or_else(
        || Ok(agentlemancer_core::worktree_path::PathTemplate::default_template()),
        agentlemancer_core::worktree_path::PathTemplate::parse,
    );
    let worktree_path = worktree_path.map_err(|source| ConfigError::InvalidWorktreePath {
        path: path.to_owned(),
        source,
    })?;

    Ok(Loaded {
        config,
        existed: true,
        unknown_keys: unknown_keys(&content),
        hide,
        worktree_path,
    })
}

/// Every key in `content` this schema does not recognize, dotted for a nested one.
///
/// Deliberately a second, separate parse into a generic [`toml::Table`] rather than a
/// `#[serde(deny_unknown_fields)]` on [`Config`]: an unknown key must not be fatal (module docs),
/// so [`load`]'s typed parse stays permissive, and this pass exists purely to *notice* what that
/// parse silently accepted. Called only after the typed parse already succeeded, so `content` is
/// known-valid TOML; a re-parse failure here is therefore unreachable in practice, and is
/// treated as "nothing to report" rather than a second failure mode layered onto a check that is
/// itself best-effort.
fn unknown_keys(content: &str) -> Vec<String> {
    let Ok(raw) = toml::from_str::<toml::Table>(content) else {
        return Vec::new();
    };

    let mut unknown = Vec::new();
    for key in raw.keys() {
        if key != "arrivals"
            && key != "portal"
            && key != "hints"
            && key != "programs"
            && key != "theme"
            && key != "worktrees"
            && key != "github"
            && key != "list"
        {
            unknown.push(key.clone());
        }
    }
    if let Some(toml::Value::Table(worktrees)) = raw.get("worktrees") {
        for key in worktrees.keys() {
            if key != "hide" && key != "path" {
                unknown.push(format!("worktrees.{key}"));
            }
        }
    }
    if let Some(toml::Value::Table(arrivals)) = raw.get("arrivals") {
        for key in arrivals.keys() {
            if key != "mode" {
                unknown.push(format!("arrivals.{key}"));
            }
        }
    }
    if let Some(toml::Value::Table(portal)) = raw.get("portal") {
        for key in portal.keys() {
            if key != "animation" {
                unknown.push(format!("portal.{key}"));
            }
        }
    }
    if let Some(toml::Value::Table(github)) = raw.get("github") {
        for key in github.keys() {
            if key != "pull_requests" && key != "hosts" {
                unknown.push(format!("github.{key}"));
            }
        }
    }
    if let Some(toml::Value::Table(list)) = raw.get("list") {
        for key in list.keys() {
            if key != "dead" && key != "sections" && key != "animation" {
                unknown.push(format!("list.{key}"));
            }
        }
    }
    // A Harness this build does not know named here is a config written for a newer agentlemancer,
    // not a typo to refuse over: it is reported and the ones this build knows still apply
    // (module docs).
    if let Some(toml::Value::Table(programs)) = raw.get("programs") {
        for key in programs.keys() {
            if key != "claude" && key != "opencode" && key != "omp" {
                unknown.push(format!("programs.{key}"));
            }
        }
    }
    if let Some(toml::Value::Table(theme)) = raw.get("theme") {
        for key in theme.keys() {
            if key != "name"
                && key != "tier"
                && key != "per_state"
                && key != "mode"
                && key != "harnesses"
            {
                unknown.push(format!("theme.{key}"));
            }
        }
    }
    unknown
}

/// One unknown key, worded for both stderr and a `Notice` — the phrasing lives here so
/// `crate::run` and `crate::doctor` cannot say it two ways.
#[must_use]
pub fn unknown_key_message(path: &Path, key: &str) -> String {
    format!(
        "{}: unknown key `{key}`; ignored — check for a typo, or a config written for a newer \
         agentlemancer",
        path.display()
    )
}

/// One [`CosmeticRefusal`], prefixed with the config file's path — the same shape
/// [`unknown_key_message`] gives an unknown key, so `crate::run`'s stderr line and standing
/// notice, and `gentle doctor`'s `theme.setting` rows, all say the file, the key,
/// the rejected value, and the accepted set in one sentence.
#[must_use]
pub fn cosmetic_refusal_message(path: &Path, refusal: &CosmeticRefusal) -> String {
    format!("{}: {}", path.display(), refusal.message())
}

impl fmt::Display for ArrivalMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AppendRight => write!(f, "append-right"),
            Self::Portal => write!(f, "portal"),
        }
    }
}

impl fmt::Display for HintMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Once => write!(f, "once"),
            Self::Always => write!(f, "always"),
            Self::Never => write!(f, "never"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Animation, ArrivalMode, Avatar, Config, ConfigError, CosmeticRefusal, Customization,
        DeadAgents, Decorations, GithubConfig, GlyphTier, HarnessesConfig, HintMode, PerState,
        PortalConfig, Sections, ThemeChoice, ThemeMode, Words, cosmetic_refusal_message, load,
        unknown_key_message, unknown_keys,
    };
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn write(dir: &TempDir, content: &str) -> std::path::PathBuf {
        let path = dir.path().join("config.toml");
        if let Err(error) = std::fs::write(&path, content) {
            panic!("writing the fixture must succeed, got {error:?}");
        }
        path
    }

    #[test]
    fn a_missing_file_loads_as_defaults_silently() {
        let dir = temp();
        let path = dir.path().join("config.toml");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a missing file must not be an error, got {error}"),
        };

        assert!(!loaded.existed);
        assert_eq!(loaded.config, Config::default());
        assert_eq!(loaded.config.arrivals.mode, ArrivalMode::AppendRight);
        assert_eq!(loaded.config.hints, HintMode::Once);
        assert!(
            !loaded.config.portal.animation,
            "the portal is opt-in: a machine with no config file must never draw into a pane"
        );
        assert!(
            loaded.unknown_keys.is_empty(),
            "expected `loaded.unknown_keys` to be empty, got {:?}",
            loaded.unknown_keys
        );
    }

    #[test]
    fn an_invalid_or_negated_hide_pattern_refuses_the_whole_config_naming_the_pattern() {
        for (pattern, said) in [("/w/[oops", "/w/[oops"), ("!/w/keep", "negation")] {
            let dir = temp();
            let path = write(
                &dir,
                &format!("[worktrees]\nhide = [\"/w/ok-*\", {pattern:?}]\n"),
            );
            match load(&path) {
                Err(error @ ConfigError::InvalidHideGlob { .. }) => {
                    let message = error.to_string();
                    assert!(message.contains(said), "{message}");
                    assert!(message.contains(pattern), "{message}");
                }
                other => panic!("{pattern:?} must refuse startup, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_worktree_path_template_is_parsed_once_and_defaults_when_unset() {
        use agentlemancer_core::worktree_path::{DEFAULT_TEMPLATE, PathTemplate};
        let dir = temp();
        let unset = match load(&write(&dir, "[worktrees]\nhide = []\n")) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unset path is valid, got {error}"),
        };
        assert_eq!(unset.worktree_path.as_str(), DEFAULT_TEMPLATE);
        assert_eq!(unset.config.worktrees.path, None);

        let set = match load(&write(&dir, "[worktrees]\npath = \"~/wt/{repo}/{slug}\"\n")) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a valid template loads, got {error}"),
        };
        assert_eq!(
            Ok(set.worktree_path),
            PathTemplate::parse("~/wt/{repo}/{slug}")
        );
        assert!(set.unknown_keys.is_empty(), "{:?}", set.unknown_keys);

        let missing = match load(&dir.path().join("absent.toml")) {
            Ok(loaded) => loaded,
            Err(error) => panic!("{error}"),
        };
        assert_eq!(missing.worktree_path.as_str(), DEFAULT_TEMPLATE);
    }

    #[test]
    fn an_invalid_worktree_path_refuses_the_whole_config_naming_the_key_and_the_fault() {
        for (template, said) in [
            ("{parent}/{repo}-wt", "{slug}"),
            ("wt/{slug}", "must start with"),
            ("{parent}/../{slug}", "`..`"),
            ("{parent}/{branch}", "{branch}"),
        ] {
            let dir = temp();
            let path = write(&dir, &format!("[worktrees]\npath = {template:?}\n"));
            match load(&path) {
                Err(error @ ConfigError::InvalidWorktreePath { .. }) => {
                    let message = error.to_string();
                    assert!(message.contains("[worktrees] path"), "{message}");
                    assert!(message.contains(said), "{message}");
                }
                other => panic!("{template:?} must refuse startup, got {other:?}"),
            }
        }
        let dir = temp();
        assert!(matches!(
            load(&write(&dir, "[worktrees]\npath = 3\n")),
            Err(ConfigError::Invalid { .. })
        ));
    }

    #[test]
    fn an_empty_file_loads_as_defaults_and_is_marked_as_existing() {
        let dir = temp();
        let path = write(&dir, "");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an empty file is valid TOML, got {error}"),
        };

        assert!(
            loaded.existed,
            "the file was there, even though it was empty"
        );
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn a_missing_programs_table_resolves_both_programs_through_the_login_shell() {
        let dir = temp();
        let path = write(&dir, "hints = \"once\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("no [programs] table must be valid, got {error}"),
        };

        assert_eq!(loaded.config.programs, HarnessesConfig::default());
        assert_eq!(loaded.config.programs.claude, None);
        assert_eq!(loaded.config.programs.opencode, None);
        assert_eq!(
            HarnessesConfig::describe(None),
            "(default: resolved through the login shell)",
            "the default must read as the decision it is, never as an absence"
        );
    }

    #[test]
    fn an_absolute_program_path_is_taken_verbatim() {
        let dir = temp();
        let path = write(
            &dir,
            "[programs]\nclaude = \"/Users/u/.local/bin/claude\"\n\
             opencode = \"/Users/u/.opencode/bin/opencode\"\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("absolute paths must parse, got {error}"),
        };

        assert_eq!(
            loaded.config.programs.claude,
            Some(PathBuf::from("/Users/u/.local/bin/claude"))
        );
        assert_eq!(
            loaded.config.programs.opencode,
            Some(PathBuf::from("/Users/u/.opencode/bin/opencode"))
        );
        assert!(
            loaded.unknown_keys.is_empty(),
            "expected `loaded.unknown_keys` to be empty, got {:?}",
            loaded.unknown_keys
        );
        assert_eq!(
            HarnessesConfig::describe(loaded.config.programs.opencode.as_deref()),
            "/Users/u/.opencode/bin/opencode"
        );
    }

    #[test]
    fn a_program_path_that_is_not_absolute_or_holds_a_nul_refuses_naming_what_is_accepted() {
        // Fail at Install Time (`ADR-0010`): a relative path resolves against whatever folder the
        // pane starts in, and a NUL cannot be given to the login shell at all. Both are refused at
        // startup, with the file and a line — never discovered minutes later on a Resurrect. A
        // single quote is no refusal: the login-shell wrapper escapes it (2026-11-12 amendment).
        for wrong in [
            "\"opencode\"",
            "\"./bin/opencode\"",
            "\"~/.opencode/bin/opencode\"",
            "\"\"",
            "\"/Users/o\\u0000brien/bin/opencode\"",
            "true",
            "42",
        ] {
            let dir = temp();
            let path = write(&dir, &format!("[programs]\nopencode = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(
                message.contains(HarnessesConfig::requirement()),
                "the refusal must name what is accepted: {message}"
            );
            assert!(message.contains("line"), "{message}");
        }
    }

    #[test]
    fn a_program_path_holding_a_single_quote_is_accepted_verbatim() {
        let dir = temp();
        let path = write(
            &dir,
            "[programs]\nopencode = \"/Users/o'brien/bin/opencode\"\n",
        );
        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a single quote is escaped, not refused: {error}"),
        };
        assert_eq!(
            HarnessesConfig::describe(loaded.config.programs.opencode.as_deref()),
            "/Users/o'brien/bin/opencode"
        );
    }

    #[test]
    fn an_unknown_key_inside_the_programs_table_is_reported_dotted_and_still_starts() {
        // A third Harness named by a newer agentlemancer's config: reported, never fatal, and
        // the two this build knows still apply.
        let dir = temp();
        let path = write(
            &dir,
            "[programs]\nclaude = \"/bin/claude\"\ncursor = \"/bin/cursor\"\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown program must not refuse to start, got {error}"),
        };

        assert_eq!(
            loaded.config.programs.claude,
            Some(PathBuf::from("/bin/claude"))
        );
        assert_eq!(loaded.unknown_keys, vec!["programs.cursor".to_owned()]);
    }

    #[test]
    fn the_readme_config_example_parses_without_an_unknown_key() {
        // Extracted verbatim from README.md's "Install and build" section (FIX 2). `hints` must
        // stay *above* the `[arrivals]` table: reversed, this exact text parses `hints` as
        // `arrivals.hints` — an unrecognized key inside the table rather than the top-level
        // `hints` field — and the real setting silently stays at its default. Keeping the copy
        // byte-for-byte here means a future edit that moves `hints` back below `[arrivals]`
        // fails this test instead of shipping silently broken again.
        let dir = temp();
        let path = write(
            &dir,
            "hints = \"once\"           # \"once\" | \"always\" | \"never\"\n\
             \n\
             [arrivals]\n\
             mode = \"append-right\"   # or \"portal\"\n\
             \n\
             [portal]\n\
             animation = false       # draw the portal in the pane you designate\n\
             \n\
             [github]\n\
             pull_requests = true    # false: agentlemancer never runs `gh`; read at start\n\
             hosts = []              # GitHub Enterprise hosts besides github.com: [\"ghe.example.com\"]\n\
             \n\
             [list]\n\
             dead = \"shown\"           # \"hidden\": start with Dead agents hidden; d toggles\n\
             sections = \"shown\"       # \"hidden\": no Needs you / Working, every agent under its worktree\n\
             animation = \"on\"         # \"off\": no NEEDS YOU shimmer, no entry sweep, no turning Busy glyph\n\
             \n\
             [programs]\n\
             # Unset (the default) resolves each program's own name through your login shell,\n\
             # exactly as typing it in a pane would. Absolute paths only.\n\
             # claude   = \"/Users/you/.local/bin/claude\"\n\
             # opencode = \"/Users/you/.opencode/bin/opencode\"\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("the README's own example must be valid TOML, got {error}"),
        };

        assert_eq!(
            loaded.config.programs,
            HarnessesConfig::default(),
            "the README shows both overrides commented out, so both must stay at their default"
        );

        assert_eq!(
            loaded.config.hints,
            HintMode::Once,
            "hints must be the top-level field, not arrivals.hints defaulted silently"
        );
        assert_eq!(loaded.config.arrivals.mode, ArrivalMode::AppendRight);
        assert!(
            !loaded.config.portal.animation,
            "the README's example must show the shipped default"
        );
        assert!(
            loaded.config.github.pull_requests,
            "the README's example must show the shipped default"
        );
        assert!(
            loaded.config.github.hosts.is_empty(),
            "the README's example must show the shipped default"
        );
        assert_eq!(
            loaded.config.list.dead,
            DeadAgents::Shown,
            "the README's example must show the shipped default"
        );
        assert_eq!(
            loaded.config.list.sections,
            Sections::Shown,
            "the README's example must show the shipped default"
        );
        assert_eq!(
            loaded.config.list.animation,
            Animation::On,
            "the README's example must show the shipped default"
        );
        assert!(
            loaded.unknown_keys.is_empty(),
            "the README's example must name no unrecognized key, got {:?}",
            loaded.unknown_keys
        );
    }

    #[test]
    fn the_documented_schema_parses_to_the_matching_enum_value() {
        let dir = temp();
        let path = write(&dir, "[arrivals]\nmode = \"append-right\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("the documented schema must parse, got {error}"),
        };

        assert_eq!(loaded.config.arrivals.mode, ArrivalMode::AppendRight);
        assert!(
            loaded.unknown_keys.is_empty(),
            "expected `loaded.unknown_keys` to be empty, got {:?}",
            loaded.unknown_keys
        );
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_file_refuses_naming_the_path() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = temp();
        let path = write(&dir, "[arrivals]\nmode = \"append-right\"\n");
        let unreadable = std::fs::Permissions::from_mode(0o000);
        if std::fs::set_permissions(&path, unreadable).is_err() {
            // Running as root ignores file permissions; a test that silently passed there would
            // be worthless, so it is skipped rather than faked.
            return;
        }

        let result = load(&path);
        // Restore permissions unconditionally so the temp dir can be cleaned up, whichever way
        // the assertion below goes.
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));

        match result {
            Err(ConfigError::Unreadable { path: named, .. }) => assert_eq!(named, path),
            other => panic!("an unreadable file must refuse with Unreadable, got {other:?}"),
        }
    }

    #[test]
    fn invalid_toml_syntax_refuses_naming_the_file_and_a_position() {
        let dir = temp();
        let path = write(&dir, "[arrivals\nmode = \"append-right\"\n");

        match load(&path) {
            Err(ConfigError::Invalid { path: named, .. }) => assert_eq!(named, path),
            other => panic!("invalid syntax must refuse with Invalid, got {other:?}"),
        }
        let message = match load(&path) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("invalid syntax must not parse"),
        };
        assert!(message.contains(&path.display().to_string()), "{message}");
    }

    #[test]
    fn an_unknown_value_for_a_known_key_refuses_naming_the_accepted_values() {
        let dir = temp();
        let path = write(&dir, "[arrivals]\nmode = \"teleport\"\n");

        let message = match load(&path) {
            Err(error) => error.to_string(),
            Ok(loaded) => panic!("an unrecognized mode must refuse, got {loaded:?}"),
        };

        assert!(message.contains(&path.display().to_string()), "{message}");
        for accepted in ArrivalMode::accepted() {
            assert!(
                message.contains(accepted),
                "the accepted values must be named: {message}"
            );
        }
        // toml's own span-aware rendering: a line/column position, not merely "somewhere".
        assert!(message.contains("line"), "{message}");
    }

    #[test]
    fn the_portal_mode_is_a_value_this_build_accepts() {
        // It was the refusal fixture for as long as it did not exist; it is a real mode now, and
        // this test is what stops that fixture quietly re-accepting it later.
        let dir = temp();
        let path = write(&dir, "[arrivals]\nmode = \"portal\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("Portal must parse, got {error}"),
        };

        assert_eq!(loaded.config.arrivals.mode, ArrivalMode::Portal);
    }

    #[test]
    fn every_hint_mode_parses_and_an_unrecognized_one_refuses() {
        // Same closed-enum discipline as arrivals.mode: a value this build does not implement is
        // a refusal that names the accepted ones, never a silent fall-back to the default.
        for (value, expected) in [
            ("once", HintMode::Once),
            ("always", HintMode::Always),
            ("never", HintMode::Never),
        ] {
            let dir = temp();
            let path = write(&dir, &format!("hints = \"{value}\"\n"));
            match load(&path) {
                Ok(loaded) => assert_eq!(loaded.config.hints, expected, "{value}"),
                Err(error) => panic!("{value:?} must parse, got {error}"),
            }
        }

        let dir = temp();
        let path = write(&dir, "hints = \"sometimes\"\n");
        let message = match load(&path) {
            Err(error) => error.to_string(),
            Ok(loaded) => panic!("an unrecognized hint mode must refuse, got {loaded:?}"),
        };
        for accepted in HintMode::accepted() {
            assert!(
                message.contains(accepted),
                "the accepted values must be named: {message}"
            );
        }
    }

    #[test]
    fn every_hint_mode_round_trips_and_is_listed_in_accepted() {
        for accepted in HintMode::accepted() {
            let toml = format!("hints = \"{accepted}\"\n");
            let config: Config = match toml::from_str(&toml) {
                Ok(config) => config,
                Err(error) => panic!("{accepted:?} must parse, got {error}"),
            };
            assert_eq!(config.hints.to_string(), *accepted);
        }
        // Exhaustive, so a variant added without a line in `accepted()` fails to compile.
        for mode in [HintMode::Once, HintMode::Always, HintMode::Never] {
            let name = match mode {
                HintMode::Once => "once",
                HintMode::Always => "always",
                HintMode::Never => "never",
            };
            assert!(
                HintMode::accepted().contains(&name),
                "{name} is missing from HintMode::accepted()"
            );
        }
    }

    #[test]
    fn every_accepted_value_round_trips_through_its_own_enum() {
        // Pins `ArrivalMode::accepted` against the schema it claims to describe: each accepted
        // string must itself parse back to the variant that names it.
        for accepted in ArrivalMode::accepted() {
            let toml = format!("[arrivals]\nmode = \"{accepted}\"\n");
            let config: Config = match toml::from_str(&toml) {
                Ok(config) => config,
                Err(error) => panic!("{accepted:?} must parse, got {error}"),
            };
            assert_eq!(config.arrivals.mode.to_string(), *accepted);
        }
    }

    #[test]
    fn every_variant_is_listed_in_accepted() {
        // The other half of keeping `accepted()` honest: an exhaustive match, so a variant
        // added to `ArrivalMode` without a matching arm here fails to *compile*, not merely to
        // pass a test that happened to be run.
        for mode in [ArrivalMode::AppendRight, ArrivalMode::Portal] {
            let name = match mode {
                ArrivalMode::AppendRight => "append-right",
                ArrivalMode::Portal => "portal",
            };
            assert!(
                ArrivalMode::accepted().contains(&name),
                "{name} is missing from ArrivalMode::accepted()"
            );
        }
    }

    #[test]
    fn the_animation_flag_parses_both_ways_and_defaults_to_off() {
        for (value, expected) in [("true", true), ("false", false)] {
            let dir = temp();
            let path = write(&dir, &format!("[portal]\nanimation = {value}\n"));
            match load(&path) {
                Ok(loaded) => assert_eq!(loaded.config.portal.animation, expected, "{value}"),
                Err(error) => panic!("{value} must parse, got {error}"),
            }
        }

        // The table present but the key absent is the same as no table at all: off.
        let dir = temp();
        let path = write(&dir, "[portal]\n");
        match load(&path) {
            Ok(loaded) => assert!(!loaded.config.portal.animation),
            Err(error) => panic!("an empty [portal] table must parse, got {error}"),
        }
    }

    #[test]
    fn an_unrecognized_animation_value_refuses_naming_the_accepted_ones() {
        // The same discipline `arrivals.mode` and `hints` follow: a value this build cannot read
        // stops startup with the file, a position, and what it would have accepted — never a
        // silent fall-back to the default, which for this key would mean writing into a pane the
        // user believed they had turned off (or refusing to, having believed they turned it on).
        for wrong in ["\"yes\"", "1", "[true]"] {
            let dir = temp();
            let path = write(&dir, &format!("[portal]\nanimation = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            for accepted in PortalConfig::accepted() {
                assert!(
                    message.contains(accepted),
                    "the accepted values must be named: {message}"
                );
            }
            assert!(message.contains("line"), "{message}");
        }
    }

    #[test]
    fn every_accepted_animation_value_round_trips_through_the_flag_it_names() {
        // `PortalConfig::accepted`'s own honesty check, the counterpart of
        // `every_accepted_value_round_trips_through_its_own_enum`: each listed string must parse
        // as itself, and each of the two booleans must be listed.
        for accepted in PortalConfig::accepted() {
            let toml = format!("[portal]\nanimation = {accepted}\n");
            let config: Config = match toml::from_str(&toml) {
                Ok(config) => config,
                Err(error) => panic!("{accepted:?} must parse, got {error}"),
            };
            assert_eq!(config.portal.animation.to_string(), *accepted);
        }
        for flag in [true, false] {
            assert!(
                PortalConfig::accepted().contains(&flag.to_string().as_str()),
                "{flag} is missing from PortalConfig::accepted()"
            );
        }
    }

    #[test]
    fn the_pull_requests_flag_parses_both_ways_and_defaults_to_on() {
        for (value, expected) in [("true", true), ("false", false)] {
            let dir = temp();
            let path = write(&dir, &format!("[github]\npull_requests = {value}\n"));
            match load(&path) {
                Ok(loaded) => {
                    assert_eq!(loaded.config.github.pull_requests, expected, "{value}");
                    assert!(
                        loaded.unknown_keys.is_empty(),
                        "`github.pull_requests` is a known key, got {:?}",
                        loaded.unknown_keys
                    );
                }
                Err(error) => panic!("{value} must parse, got {error}"),
            }
        }
        // No table, and the table present with the key absent, are both the default: on.
        for content in ["", "[github]\n"] {
            let dir = temp();
            let path = write(&dir, content);
            match load(&path) {
                Ok(loaded) => assert!(loaded.config.github.pull_requests, "{content:?}"),
                Err(error) => panic!("{content:?} must parse, got {error}"),
            }
        }
        assert!(Config::default().github.pull_requests);
        assert_eq!(
            GithubConfig::default(),
            GithubConfig {
                pull_requests: true,
                hosts: Vec::new(),
            }
        );
    }

    #[test]
    fn a_pull_requests_value_that_is_not_a_boolean_refuses_naming_the_key() {
        // Fail at Startup, never a fall-back: a typo'd "false" that silently read as the default
        // would start the very `gh` process the user turned off.
        for wrong in ["\"false\"", "0", "[false]"] {
            let dir = temp();
            let path = write(&dir, &format!("[github]\npull_requests = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("github.pull_requests"), "{message}");
            for accepted in GithubConfig::accepted() {
                assert!(message.contains(accepted), "{message}");
            }
            assert!(message.contains("line"), "{message}");
        }
    }

    #[test]
    fn the_hosts_key_reads_each_bare_hostname_once_lower_cased() {
        let dir = temp();
        let path = write(
            &dir,
            "[github]\nhosts = [\"GHE.Example.com\", \"ghe.example.com\", \"git.corp-1.example\"]\n",
        );
        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("bare hostnames must parse, got {error}"),
        };
        assert_eq!(
            loaded
                .config
                .github
                .hosts
                .iter()
                .map(agentlemancer_core::github::GithubHost::as_str)
                .collect::<Vec<_>>(),
            vec!["ghe.example.com", "git.corp-1.example"],
            "two spellings of one host are one entry"
        );
        assert!(loaded.unknown_keys.is_empty(), "{:?}", loaded.unknown_keys);
    }

    #[test]
    fn a_hosts_entry_that_is_not_a_bare_hostname_refuses_naming_the_key_and_the_entry() {
        // Fail at Startup: a URL pasted where a host belongs would otherwise match no push URL,
        // and every Enterprise branch would read "not github.com" with the user's config ignored.
        for (wrong, why) in [
            ("https://ghe.example.com", "scheme"),
            ("git@ghe.example.com", "user"),
            ("ghe.example.com/org", "path"),
            ("ghe.example.com:8443", "port"),
            ("ghe .example.com", "whitespace"),
            ("", "empty"),
            ("ghe..example.com", "not a hostname"),
        ] {
            let dir = temp();
            let path = write(&dir, &format!("[github]\nhosts = [\"{wrong}\"]\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong:?} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("github.hosts"), "{message}");
            assert!(message.contains(&format!("{wrong:?}")), "{message}");
            assert!(message.contains(why), "{wrong:?}: {message}");
            assert!(message.contains("line"), "{message}");
        }
        for wrong in ["\"ghe.example.com\"", "[1]"] {
            let dir = temp();
            let path = write(&dir, &format!("[github]\nhosts = {wrong}\n"));
            match load(&path) {
                Err(error) => assert!(error.to_string().contains("github.hosts"), "{error}"),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            }
        }
    }

    #[test]
    fn an_unknown_key_beside_pull_requests_is_reported_dotted() {
        assert_eq!(
            unknown_keys("[github]\npull_requests = false\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            unknown_keys("[github]\npull_requests = true\nhost = \"ghe\"\n"),
            vec!["github.host".to_owned()]
        );
    }

    #[test]
    fn the_list_dead_key_reads_shown_or_hidden_and_defaults_to_shown() {
        for (value, expected) in [("shown", DeadAgents::Shown), ("hidden", DeadAgents::Hidden)] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\ndead = \"{value}\"\n"));
            match load(&path) {
                Ok(loaded) => {
                    assert_eq!(loaded.config.list.dead, expected, "{value}");
                    assert!(
                        loaded.unknown_keys.is_empty(),
                        "`list.dead` is a known key, got {:?}",
                        loaded.unknown_keys
                    );
                }
                Err(error) => panic!("{value} must parse, got {error}"),
            }
        }
        // No table, and the table present with the key absent, are both the default: shown.
        for content in ["", "[list]\n"] {
            let dir = temp();
            let path = write(&dir, content);
            match load(&path) {
                Ok(loaded) => assert_eq!(loaded.config.list.dead, DeadAgents::Shown, "{content:?}"),
                Err(error) => panic!("{content:?} must parse, got {error}"),
            }
        }
        assert_eq!(Config::default().list.dead, DeadAgents::Shown);
    }

    #[test]
    fn a_list_dead_value_outside_its_set_refuses_naming_the_file_the_key_and_the_line() {
        // Fail at Startup, never a fall-back: a typo'd "hiden" that silently read as the default
        // would show the very rows the user asked to hide.
        for wrong in ["\"hiden\"", "\"Hidden\"", "true", "0", "[\"hidden\"]"] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\ndead = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("list.dead"), "{message}");
            // The contract's spellings, written out: not read back from the list the message is
            // built from (s3-copies-r2 F-2).
            for accepted in ["shown", "hidden"] {
                assert!(message.contains(accepted), "{message}");
            }
            assert!(message.contains("line 2"), "{message}");
        }
    }

    #[test]
    fn an_unknown_key_beside_dead_is_reported_dotted() {
        assert_eq!(
            unknown_keys("[list]\ndead = \"hidden\"\n"),
            Vec::<String>::new()
        );
        assert_eq!(
            unknown_keys("[list]\ndead = \"shown\"\nidle = \"hidden\"\n"),
            vec!["list.idle".to_owned()]
        );
        assert_eq!(
            unknown_keys("[list]\ndead = \"shown\"\nsections = \"hidden\"\n"),
            Vec::<String>::new(),
            "`sections` is the table's other known key"
        );
    }

    #[test]
    fn the_list_sections_key_reads_shown_or_hidden_and_defaults_to_shown() {
        for (value, expected) in [("shown", Sections::Shown), ("hidden", Sections::Hidden)] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\nsections = \"{value}\"\n"));
            match load(&path) {
                Ok(loaded) => {
                    assert_eq!(loaded.config.list.sections, expected, "{value}");
                    assert_eq!(
                        loaded.config.list.dead,
                        DeadAgents::Shown,
                        "`sections` leaves `dead` at its default"
                    );
                    assert!(
                        loaded.unknown_keys.is_empty(),
                        "`list.sections` is a known key, got {:?}",
                        loaded.unknown_keys
                    );
                }
                Err(error) => panic!("{value} must parse, got {error}"),
            }
        }
        // No table, the table without the key, and the other key alone are all the default.
        for content in ["", "[list]\n", "[list]\ndead = \"hidden\"\n"] {
            let dir = temp();
            let path = write(&dir, content);
            match load(&path) {
                Ok(loaded) => {
                    assert_eq!(loaded.config.list.sections, Sections::Shown, "{content:?}");
                }
                Err(error) => panic!("{content:?} must parse, got {error}"),
            }
        }
        assert_eq!(Config::default().list.sections, Sections::Shown);
    }

    #[test]
    fn a_list_sections_value_outside_its_set_refuses_naming_the_file_the_key_and_the_line() {
        // Fail at Startup, never a fall-back: a typo'd "hiden" that silently read as the default
        // would draw the very sections the user asked to hide.
        for wrong in ["\"hiden\"", "\"Hidden\"", "false", "0", "[\"hidden\"]"] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\nsections = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("list.sections"), "{message}");
            // The contract's spellings, written out: not read back from the list the message is
            // built from (s3-copies-r2 F-2).
            for accepted in ["shown", "hidden"] {
                assert!(message.contains(accepted), "{message}");
            }
            assert!(message.contains("line 2"), "{message}");
        }
    }

    #[test]
    fn the_list_animation_key_reads_on_or_off_and_defaults_to_on() {
        for (value, expected) in [("on", Animation::On), ("off", Animation::Off)] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\nanimation = \"{value}\"\n"));
            match load(&path) {
                Ok(loaded) => {
                    assert_eq!(loaded.config.list.animation, expected, "{value}");
                    assert!(
                        loaded.unknown_keys.is_empty(),
                        "`list.animation` is a known key, got {:?}",
                        loaded.unknown_keys
                    );
                }
                Err(error) => panic!("{value} must parse, got {error}"),
            }
        }
        assert_eq!(Config::default().list.animation, Animation::On);
    }

    #[test]
    fn a_list_animation_value_outside_its_set_refuses_naming_the_file_the_key_and_the_line() {
        // Fail at Startup: `[portal] animation` is a boolean, so `false` here is the likely typo,
        // and reading it as the default would animate the list the user asked to keep still.
        for wrong in ["false", "\"Off\"", "\"no\"", "0"] {
            let dir = temp();
            let path = write(&dir, &format!("[list]\nanimation = {wrong}\n"));
            let message = match load(&path) {
                Err(error) => error.to_string(),
                Ok(loaded) => panic!("{wrong} must refuse, got {loaded:?}"),
            };
            assert!(message.contains(&path.display().to_string()), "{message}");
            assert!(message.contains("list.animation"), "{message}");
            for accepted in ["on", "off"] {
                assert!(message.contains(accepted), "{message}");
            }
            assert!(message.contains("line 2"), "{message}");
        }
    }

    #[test]
    fn the_theme_table_selects_a_shipped_theme_and_a_glyph_tier() {
        let dir = temp();
        let path = write(&dir, "[theme]\nname = \"votive\"\ntier = \"nerdfont\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a valid [theme] table must load, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, ThemeChoice::Votive);
        assert_eq!(loaded.config.theme.tier, GlyphTier::NerdFont);
        assert!(
            loaded.unknown_keys.is_empty(),
            "expected `loaded.unknown_keys` to be empty, got {:?}",
            loaded.unknown_keys
        );
    }

    #[test]
    fn a_missing_theme_table_is_the_default_theme_at_the_default_tier() {
        // Zero required setup: an untouched config draws cold_crypt at the unicode tier, which
        // is exactly what a machine with no patched font can draw.
        let dir = temp();
        let path = write(&dir, "hints = \"always\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a config with no [theme] table must load, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, ThemeChoice::ColdCrypt);
        assert_eq!(loaded.config.theme.tier, GlyphTier::Unicode);
    }

    #[test]
    fn a_theme_no_build_ships_falls_back_to_the_default_naming_what_would_have_been_accepted() {
        // The `[theme]` carve-out (module doc, "Failure honesty" — `ADR-0014`, QA round 2): a
        // theme this build does not have starts agentlemancer anyway, on the built-in default, and
        // names the rejected value plus the accepted set on `Loaded::config.theme.refusals`
        // rather than refusing to start.
        let dir = temp();
        let path = write(&dir, "[theme]\nname = \"midnight\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unshipped theme must not refuse to start, got {error}"),
        };

        assert_eq!(
            loaded.config.theme.name,
            ThemeChoice::ColdCrypt,
            "an unshipped theme falls back to the default rather than nothing"
        );
        assert_eq!(
            loaded.config.theme.refusals.len(),
            1,
            "{:?}",
            loaded.config.theme.refusals
        );
        let refusal = &loaded.config.theme.refusals[0];
        assert_eq!(refusal.key, "theme.name");
        let message = refusal.message();
        assert!(message.contains("\"midnight\""), "{message}");
        for accepted in ThemeChoice::accepted() {
            assert!(message.contains(accepted), "{message} must list {accepted}");
        }
        assert!(message.contains("cold_crypt"), "{message}");

        let path_message = cosmetic_refusal_message(&path, refusal);
        assert!(
            path_message.contains(&path.display().to_string()),
            "{path_message}"
        );
        assert!(path_message.contains(&message), "{path_message}");
    }

    #[test]
    fn a_glyph_tier_no_build_draws_falls_back_to_the_default_the_same_way() {
        let dir = temp();
        let path = write(&dir, "[theme]\ntier = \"emoji\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown tier must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.tier, GlyphTier::Unicode);
        assert_eq!(
            loaded.config.theme.refusals.len(),
            1,
            "{:?}",
            loaded.config.theme.refusals
        );
        let refusal = &loaded.config.theme.refusals[0];
        assert_eq!(refusal.key, "theme.tier");
        let message = refusal.message();
        assert!(message.contains("\"emoji\""), "{message}");
        for accepted in GlyphTier::accepted() {
            assert!(message.contains(accepted), "{message} must list {accepted}");
        }
    }

    #[test]
    fn a_per_state_of_the_wrong_type_falls_back_to_distinct_shapes() {
        // The wrong-TYPE case, not merely a wrong string: `per_state` is the one `[theme]` key
        // that is a plain boolean rather than a closed set of words, and a quoted `"true"` must
        // degrade exactly like an unrecognized `name` or `tier` — never refuse to start.
        let dir = temp();
        let path = write(&dir, "[theme]\nper_state = \"true\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a wrong-type per_state must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.per_state, PerState::Distinct);
        assert_eq!(
            loaded.config.theme.refusals.len(),
            1,
            "{:?}",
            loaded.config.theme.refusals
        );
        let refusal = &loaded.config.theme.refusals[0];
        assert_eq!(refusal.key, "theme.per_state");
        let message = refusal.message();
        assert!(message.contains("\"true\""), "{message}");
        assert!(message.contains("true"), "{message}");
        assert!(message.contains("false"), "{message}");
    }

    #[test]
    fn every_invalid_theme_key_is_recorded_and_all_three_still_start() {
        // All three keys can be wrong in the same file; every one folds to its own default and
        // is recorded — none of them stops at the first.
        let dir = temp();
        let path = write(
            &dir,
            "[theme]\nname = \"midnight\"\ntier = \"emoji\"\nper_state = 1\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("no `[theme]` value may refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, ThemeChoice::ColdCrypt);
        assert_eq!(loaded.config.theme.tier, GlyphTier::Unicode);
        assert_eq!(loaded.config.theme.per_state, PerState::Distinct);
        let keys: Vec<&str> = loaded
            .config
            .theme
            .refusals
            .iter()
            .map(|refusal| refusal.key)
            .collect();
        assert_eq!(keys, vec!["theme.name", "theme.tier", "theme.per_state"]);
    }

    #[test]
    fn a_theme_value_that_is_not_a_table_falls_back_to_every_default() {
        // `theme = "cold_crypt"` instead of `[theme]\nname = "cold_crypt"` — the whole table's
        // own shape is wrong, not merely one key inside it. Still starts, still on the default.
        let dir = temp();
        let path = write(&dir, "theme = \"cold_crypt\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("a wrong-shaped [theme] must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, Config::default().theme.name);
        assert_eq!(loaded.config.theme.tier, Config::default().theme.tier);
        assert_eq!(
            loaded.config.theme.per_state,
            Config::default().theme.per_state
        );
        assert_eq!(
            loaded.config.theme.refusals.len(),
            1,
            "{:?}",
            loaded.config.theme.refusals
        );
        assert_eq!(loaded.config.theme.refusals[0].key, "theme");
    }

    #[test]
    fn a_theme_setting_refusal_can_be_constructed_and_compared() {
        // `CosmeticRefusal` is a plain data type read by `crate::run` and `crate::doctor`;
        // this pins its shape so a field renamed there fails to compile here first.
        let refusal = CosmeticRefusal {
            key: "theme.name",
            found: "\"midnight\"".to_owned(),
            accepted: ThemeChoice::accepted(),
            fallback: "cold_crypt",
        };
        assert_eq!(refusal.clone(), refusal);
    }

    #[test]
    fn an_unknown_key_inside_the_theme_table_is_reported_dotted_and_still_starts() {
        // The forward-compatibility half of the split above — and the deliberate difference from
        // the *theme file* loader, which refuses an unknown key outright
        // (`crates/agentlemancer-ui/design/README.md`).
        let dir = temp();
        let path = write(&dir, "[theme]\nname = \"seance\"\ncontrast = \"more\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown key must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, ThemeChoice::Seance);
        assert_eq!(loaded.unknown_keys, vec!["theme.contrast".to_owned()]);
    }

    #[test]
    fn an_unknown_key_inside_the_portal_table_is_reported_dotted() {
        let dir = temp();
        let path = write(&dir, "[portal]\nanimation = true\nfanfare = \"loud\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown key must not refuse to start, got {error}"),
        };

        assert!(
            loaded.config.portal.animation,
            "the known key still applies"
        );
        assert_eq!(loaded.unknown_keys, vec!["portal.fanfare".to_owned()]);
    }

    #[test]
    fn an_unknown_top_level_key_is_reported_but_does_not_refuse_to_start() {
        let dir = temp();
        let path = write(
            &dir,
            "[arrivals]\nmode = \"append-right\"\n\n[typo]\nvalue = 1\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown key must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.arrivals.mode, ArrivalMode::AppendRight);
        assert_eq!(loaded.unknown_keys, vec!["typo".to_owned()]);
    }

    #[test]
    fn an_unknown_key_inside_a_known_table_is_reported_dotted() {
        let dir = temp();
        let path = write(
            &dir,
            "[arrivals]\nmode = \"append-right\"\nmood = \"nope\"\n",
        );

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("an unknown key must not refuse to start, got {error}"),
        };

        assert_eq!(loaded.unknown_keys, vec!["arrivals.mood".to_owned()]);
    }

    #[test]
    fn unknown_keys_over_a_fully_recognized_file_is_empty() {
        // Widened to every configurable table (review finding M10): the old fixture exercised
        // only `hints`, `[arrivals]` and `[programs]`, leaving `[theme]` and `[portal]` untested
        // by the one guard that proves a config's own recognized keys really are.
        assert!(
            unknown_keys(
                "hints = \"once\"\n\n\
                 [arrivals]\nmode = \"append-right\"\n\n\
                 [portal]\nanimation = true\n\n\
                 [programs]\nclaude = \"/bin/claude\"\nopencode = \"/bin/opencode\"\n\n\
                 [theme]\nname = \"votive\"\ntier = \"ascii\"\nper_state = true\nmode = \"plain\"\n\n\
                 [theme.harnesses.cc]\nclass = \"x\"\n\n\
                 [list]\ndead = \"hidden\"\nsections = \"hidden\"\n"
            )
            .is_empty(),
            "expected an empty result"
        );
        assert!(unknown_keys("").is_empty(), "a missing table names no keys");
    }

    /// Arc 13 live check, step 6 (operator, 2026-10-06): `[programs] omp` is honoured by the
    /// typed parse and must not also be reported as an unknown key (`gentle doctor` listed
    /// `programs.omp` under "unknown keys" while resolving it on the line above).
    #[test]
    fn an_omp_program_path_is_a_recognized_key() {
        assert_eq!(
            unknown_keys("[programs]\nomp = \"/opt/bin/omp\"\n"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn the_theme_mode_chooses_the_words_and_defaults_to_immersive() {
        // An untouched config is immersive and speaks the necromancer words; `plain` speaks the
        // plain ones (`ADR-0051`).
        for (config, mode, words) in [
            (
                "hints = \"always\"\n",
                ThemeMode::Immersive,
                Words::Necromancer,
            ),
            (
                "[theme]\nmode = \"plain\"\n",
                ThemeMode::Plain,
                Words::Plain,
            ),
            (
                "[theme]\nmode = \"immersive\"\n",
                ThemeMode::Immersive,
                Words::Necromancer,
            ),
        ] {
            let dir = temp();
            let loaded = match load(&write(&dir, config)) {
                Ok(loaded) => loaded,
                Err(error) => panic!("{config:?} must load, got {error}"),
            };
            assert_eq!(loaded.config.theme.mode, mode, "{config:?}");
            assert_eq!(loaded.config.words(), words, "{config:?}");
            assert!(loaded.config.theme.mode_refusal.is_none(), "{config:?}");
            assert_eq!(loaded.config.theme_notices().len(), 0, "{config:?}");
            assert!(loaded.unknown_keys.is_empty(), "{config:?}");
        }
    }

    #[test]
    fn a_mode_no_build_speaks_is_immersive_with_one_notice_of_its_own() {
        // Any other string, any other TOML type: immersive, one `invalid theme mode` notice, and
        // not also a generic `theme.setting` refusal (said once).
        for wrong in ["\"Plain\"", "\"loud\"", "\"\"", "true", "3", "[\"plain\"]"] {
            let dir = temp();
            let loaded = match load(&write(&dir, &format!("[theme]\nmode = {wrong}\n"))) {
                Ok(loaded) => loaded,
                Err(error) => panic!("{wrong} must not refuse to start, got {error}"),
            };
            assert_eq!(loaded.config.theme.mode, ThemeMode::Immersive, "{wrong}");
            let Some(refusal) = loaded.config.theme.mode_refusal.as_ref() else {
                panic!("{wrong} must be refused");
            };
            assert_eq!(refusal.key, "theme.mode", "{wrong}");
            let message = refusal.message();
            for accepted in ThemeMode::accepted() {
                assert!(message.contains(accepted), "{message} must list {accepted}");
            }
            assert!(loaded.config.theme.refusals.is_empty(), "{wrong}");
            let notices = loaded.config.theme_notices();
            assert_eq!(notices.len(), 1, "{wrong}");
            assert_eq!(notices[0].text, "invalid theme mode; using immersive");
            assert_eq!(notices[0].detail, message);
        }
    }

    #[test]
    fn a_lexicon_table_is_an_unknown_key_like_any_other() {
        // The `[lexicon]` table chose the words before `ADR-0051`; it is no longer read
        // (`ADR-0051`, amendment 2026-12-03). Whatever its shape, it is reported as one unknown
        // key, says no theme notice, and the words follow the mode.
        for (config, words) in [
            (
                "[theme]\nmode = \"plain\"\n[lexicon]\nwords = \"necromancer\"\n",
                Words::Plain,
            ),
            ("[lexicon]\nwords = \"plain\"\n", Words::Necromancer),
            ("[lexicon]\nwords = 7\n", Words::Necromancer),
            ("lexicon = \"plain\"\n", Words::Necromancer),
            ("[lexicon]\n", Words::Necromancer),
        ] {
            let dir = temp();
            let loaded = match load(&write(&dir, config)) {
                Ok(loaded) => loaded,
                Err(error) => panic!("an unknown key must not refuse to start, got {error}"),
            };
            assert_eq!(
                loaded.unknown_keys,
                vec!["lexicon".to_owned()],
                "{config:?}"
            );
            assert_eq!(loaded.config.words(), words, "{config:?}");
            assert_eq!(loaded.config.theme_notices().len(), 0, "{config:?}");
        }
    }

    #[test]
    fn a_harness_class_is_trimmed_bounded_and_each_field_falls_back_alone() {
        let dir = temp();
        let sixty_five = "é".repeat(65);
        let config = format!(
            "[theme.harnesses.cc]\nclass = \"  Keeper \\t\"\navatar = \"Scribe\"\n\
             [theme.harnesses.oc]\nclass = \"{sixty_five}\"\navatar = \"tomb\"\n\
             [theme.harnesses.om]\nclass = 7\ncolour = \"red\"\n\
             [theme.harnesses.xx]\nclass = \"x\"\n"
        );
        let loaded = match load(&write(&dir, &config)) {
            Ok(loaded) => loaded,
            Err(error) => panic!("customization must never refuse to start, got {error}"),
        };
        let theme = &loaded.config.theme;
        assert_eq!(theme.harnesses.cc.class, "Keeper");
        assert_eq!(
            theme.harnesses.cc.avatar,
            Avatar::Scribe,
            "a bad avatar is shipped"
        );
        assert_eq!(theme.harnesses.oc.class, "the Bone Artificer");
        assert_eq!(
            theme.harnesses.oc.avatar,
            Avatar::Tomb,
            "the sibling survives"
        );
        assert_eq!(theme.harnesses.om.class, "the Wisp");
        let said: Vec<String> = loaded
            .config
            .theme_notices()
            .into_iter()
            .map(|notice| notice.text)
            .collect();
        assert_eq!(
            said,
            [
                "invalid theme customization theme.harnesses.cc.avatar; using default",
                "invalid theme customization theme.harnesses.oc.class; using default",
                "invalid theme customization theme.harnesses.om.class; using default",
                "unknown theme customization theme.harnesses.om.colour; ignored",
                "unknown theme customization theme.harnesses.xx; ignored",
            ]
        );
        assert!(loaded.unknown_keys.is_empty(), "{:?}", loaded.unknown_keys);
    }

    #[test]
    fn a_customization_table_of_the_wrong_shape_falls_back_whole_or_per_harness() {
        for (config, path) in [
            ("[theme]\nharnesses = \"cc\"\n", "theme.harnesses"),
            ("[theme.harnesses]\ncc = 3\n", "theme.harnesses.cc"),
        ] {
            let dir = temp();
            let loaded = match load(&write(&dir, config)) {
                Ok(loaded) => loaded,
                Err(error) => panic!("{config:?} must load, got {error}"),
            };
            assert_eq!(loaded.config.theme.harnesses, Decorations::shipped());
            assert_eq!(loaded.config.theme.customization.len(), 1, "{config:?}");
            assert!(matches!(
                &loaded.config.theme.customization[0],
                Customization::Invalid { path: found, .. } if found == path
            ));
        }
    }

    #[test]
    fn a_hostile_key_or_class_reaches_the_notices_inert() {
        let dir = temp();
        let config = "[theme.harnesses.\"x\\u001b[2Jy\"]\nclass = \"z\"\n";
        let loaded = match load(&write(&dir, config)) {
            Ok(loaded) => loaded,
            Err(error) => panic!("must load, got {error}"),
        };
        let notices = loaded.config.theme_notices();
        assert_eq!(notices.len(), 1);
        assert!(!notices[0].text.contains('\u{1b}'), "{:?}", notices[0].text);
        assert!(
            notices[0].text.contains("<U+001B>"),
            "{:?}",
            notices[0].text
        );
    }

    #[test]
    fn every_cosmetic_key_can_be_wrong_at_once_and_agentlemancer_still_starts() {
        // The boundary, stated as a test: every cosmetic key folds and is recorded, and none of
        // them stops at the first — while `[arrivals]`, `[portal]`, `[programs]` and `hints`
        // keep refusing (their own tests, above).
        let dir = temp();
        let path = write(&dir, "[theme]\nname = \"midnight\"\nmode = \"loud\"\n");

        let loaded = match load(&path) {
            Ok(loaded) => loaded,
            Err(error) => panic!("no cosmetic value may refuse to start, got {error}"),
        };

        assert_eq!(loaded.config.theme.name, ThemeChoice::ColdCrypt);
        assert_eq!(loaded.config.theme.mode, ThemeMode::Immersive);
        assert_eq!(loaded.config.theme.refusals.len(), 1);
        assert!(loaded.config.theme.mode_refusal.is_some());
        assert_eq!(loaded.config.theme_notices().len(), 1);
    }

    #[test]
    fn the_unknown_key_message_names_the_file_and_the_key() {
        let message = unknown_key_message(
            Path::new("/home/u/.config/agentlemancer/config.toml"),
            "typo",
        );
        assert!(
            message.contains("/home/u/.config/agentlemancer/config.toml"),
            "{message}"
        );
        assert!(message.contains("`typo`"), "{message}");
    }
}
