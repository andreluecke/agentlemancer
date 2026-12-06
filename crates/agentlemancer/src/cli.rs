//! Argument parsing: every subcommand ([`Invocation`]'s variants), hand-rolled, pure.
//!
//! Hand-rolled rather than `clap` (Boring Tech First: a dependency earns its place by carrying
//! most of its weight). The grammar is a flat list of subcommands, some with one level of action
//! (for example `integration install|uninstall`, `worktree add|remove`, `spell new|check`) and a
//! handful of flags each; one small parser per subcommand is less to read than `clap`'s derive
//! machinery, and `clap` would put a *parser* between the frozen hook command line and the
//! reporter — see the leniency contract below for why that matters.
//!
//! Pure and total: [`parse`] performs no I/O, resolves no paths, and reads no environment. It
//! turns argv into an [`Invocation`] or a [`CliError`]; every default path is resolved later,
//! in `crate::paths`, so this module can be tested as a table of strings.
//!
//! # The hook subcommand's leniency contract (ONE-WAY DOOR, ADR-0002)
//!
//! `agentlemancer hook <harness> --events-root <path>` is written into users' config files and
//! keeps firing across every future agentlemancer upgrade — including upgrades that add flags and
//! upgrades installed *after* the config was written. So the parse of `hook` is deliberately
//! lenient in exactly two directions (`agentlemancer_agents::hook`, "Flags are add-only"):
//!
//! - **Fewer flags than we write today.** A command line with no `--events-root` is an older
//!   installation, not an error: it parses, and the reporter falls back to its own default
//!   data dir (never a guess at where that agentlemancer's was).
//! - **More arguments than we know.** Anything unrecognized after the harness token is
//!   ignored rather than refused, because it is a *newer* agentlemancer's flag firing into an older
//!   binary. Ignoring it loses the flag's meaning, which is honest; refusing it would lose the
//!   whole event, which is not.
//!
//! Strictness is restored for everything else: `integration` writes to the user's config, so an
//! argument it does not recognize aborts before anything is planned (Fail at Install Time).
//!
//! Even a `hook` command line this module *does* reject must still leave the hosting agent
//! unharmed — `crate::main` maps any failure under the `hook` subcommand to exit code 0
//! (`docs/acceptance/hook-reporter.feature`: "the reporter always exits 0").

use std::fmt;
use std::path::PathBuf;

use agentlemancer_agents::hook;
use agentlemancer_core::domain::{HarnessKind, InertText};

/// The flag that answers a confirmation prompt in advance, for non-interactive use.
///
/// Not part of the hook one-way door — this flag only ever appears on a command *a user types*
/// (`integration install|uninstall`), never in a config file.
pub const YES_FLAG: &str = "--yes";

/// The one-letter spelling of [`YES_FLAG`].
pub const YES_FLAG_SHORT: &str = "-y";

/// What one invocation of the binary asks for.
///
/// Closed and matched exhaustively at the dispatch site, so a new subcommand cannot be added
/// without deciding its exit code and its terminal behaviour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// The TUI: poll, render, act. The default when no subcommand is given.
    Run,
    /// Install or remove one Harness's Integration.
    Integration {
        /// Whether to install or uninstall.
        action: IntegrationAction,
        /// The Harness whose Integration this concerns.
        harness: HarnessKind,
        /// Whether the confirmation prompt is answered in advance (`--yes`). The plan is still
        /// printed in full — non-interactive must not mean invisible.
        assume_yes: bool,
    },
    /// Install or remove the host-terminal bridge without pretending it is a Harness.
    WeztermIntegration {
        /// Whether to install or uninstall.
        action: IntegrationAction,
        /// Whether confirmation is answered in advance.
        assume_yes: bool,
    },
    /// The hook reporter, invoked by an installed Integration. Exits 0 unconditionally.
    Hook {
        /// The Harness whose hook fired, from the frozen token.
        harness: HarnessKind,
        /// The event-log root from `--events-root`, or `None` for an older installation's
        /// command line that carries none — the reporter then uses its own default data dir.
        events_root: Option<PathBuf>,
    },
    /// One headless gather → fold → reconcile tick, printed to stdout. Read-only, and exits 0
    /// even when what it observed is degraded — see `crate::doctor`.
    Doctor {
        /// The `--explain` value, if given: a session id prefix, matched case-insensitively,
        /// that filters and expands the report to the sessions it names.
        explain: Option<String>,
        /// Whether `--full` was given: print every per-session and per-file dump the report
        /// can hold, instead of the default summary counts.
        full: bool,
    },
    /// Designate a pane as the **Portal** (`ADR-0005`).
    Portal {
        /// The pane to designate, when the user named one outright. `None` means "read
        /// `$WEZTERM_PANE`" — the shell-in-the-pane case.
        ///
        /// Both forms exist because both callers are real: a user typing `gentle portal` in the pane
        /// they want, and a `WezTerm` Lua keybinding, whose callback runs **outside any pane** so
        /// `$WEZTERM_PANE` is not set there — it passes `pane:pane_id()` explicitly. The explicit
        /// argument wins, so a keybinding is never at the mercy of whatever the environment
        /// happened to inherit.
        pane: Option<u64>,
    },
    /// Raise the Session living in one pane, right now (wave 28).
    ///
    /// The pane-pointing half of **Raise**: the Finder raises a Session the user *found*, and
    /// this raises the one they are *looking at*. Identity is resolved by observation only, from
    /// one fresh tick (`agentlemancer_core::pane_identity`), and nothing is raised when it cannot be.
    Raise {
        /// The pane to look in, when the user named one outright. `None` means "read
        /// `$WEZTERM_PANE`", exactly as [`Invocation::Portal`] does and for the same two callers:
        /// a user typing `gentle raise` in the pane they mean, and a `WezTerm` keybinding, whose Lua
        /// callback runs outside any pane and passes `pane:pane_id()` explicitly.
        pane: Option<u64>,
    },
    /// Add, hide or unhide the project a path belongs to (`ADR-0031`).
    Project {
        /// Which write.
        verb: agentlemancer_core::plan::ProjectVerb,
        /// The path as typed; `crate::project` resolves it to its project.
        path: std::path::PathBuf,
    },
    /// Create a worktree for a branch (`ADR-0042`): the project is the repository of the current
    /// folder.
    WorktreeAdd {
        /// The branch name as typed; an empty one is refused by `crate::worktree`, not here.
        name: String,
        /// `--new`, `--from <ref>`, or neither (L15).
        start: agentlemancer_core::worktree_create::StartPoint,
    },
    /// Remove a linked worktree (`ADR-0043`): the gates, then `git worktree remove`; its local
    /// branch too with `--delete-branch`, only when proven merged.
    WorktreeRemove {
        /// The worktree's folder as typed; `crate::worktree` resolves it.
        path: std::path::PathBuf,
        /// `--delete-branch`.
        delete_branch: bool,
    },
    /// Start a Harness's agent in a folder, landing with its worktree (L7, `ADR-0042`).
    Summon {
        /// The Harness, from its frozen token.
        harness: HarnessKind,
        /// The folder as typed; `crate::summon` resolves it.
        folder: std::path::PathBuf,
        /// `--tab`: a new tab whatever the places.
        new_tab: bool,
    },
    /// Write a commented reference Spell file (`ADR-0057`).
    SpellNew {
        /// The name, validated: the file is `<name>.toml` in the spells folder.
        name: String,
    },
    /// Check one Spell, or every Spell in the spells folder, without running anything.
    SpellCheck {
        /// The file as typed, or `None` for the whole folder.
        file: Option<std::path::PathBuf>,
    },
    /// Manage the refusal hints (`ADR-0005`).
    Hints {
        /// What to do with them. One verb today.
        action: HintsAction,
    },
    /// Manage the Shadowrealm directly (`ADR-0009`'s 2026-08-10 addendum).
    Shadowrealm {
        /// What to do with it. One verb today.
        action: ShadowrealmAction,
    },
    /// Print [`USAGE`] and exit successfully.
    Help,
    /// Print the version and exit successfully.
    Version,
}

/// What `agentlemancer hints` was asked to do.
///
/// A closed enum with one variant rather than a bare command, so adding `agentlemancer hints show`
/// later breaks every match instead of being bolted onto a `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintsAction {
    /// Forget every hint, so each kind of refusal explains itself in full once more.
    Reset,
}

/// What `agentlemancer shadowrealm` was asked to do.
///
/// A closed enum with one variant, exactly like [`HintsAction`], so a later verb breaks every
/// match instead of being bolted onto a `bool`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowrealmAction {
    /// Rename the Shadowrealm workspace back to `default`, merging every hidden window into
    /// view — `Mux::release_shadowrealm`'s one mechanism.
    Release,
}

/// Which half of the Integration command was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntegrationAction {
    /// Plan, show, confirm, apply.
    Install,
    /// Remove exactly what install wrote.
    Uninstall,
}

impl IntegrationAction {
    /// The word the user typed, for echoing it back in messages.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Uninstall => "uninstall",
        }
    }
}

/// Why a command line could not be understood.
///
/// Every variant names the position (the argument), what was expected, and what was found, so
/// the message is actionable without ambient context (Errors Are Written for Agents). Not a
/// `thiserror` boundary error with retriability: a command line is never retried — it is
/// retyped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliError {
    /// The first argument is not a subcommand this binary has.
    UnknownSubcommand {
        /// The word that was found.
        found: String,
    },
    /// A subcommand that takes a pane id (`agentlemancer portal`, `agentlemancer raise`) was given
    /// something that is not one, and `$WEZTERM_PANE` could not stand in for it either.
    NotAPaneId {
        /// The subcommand it was given to — both spell the same argument and both teach the same
        /// two ways to name a pane, so the message says which one refused.
        subcommand: String,
        /// What was found in that position.
        found: String,
    },
    /// A subcommand needs an argument that was not there.
    MissingArgument {
        /// The subcommand that needs it.
        subcommand: String,
        /// What was expected in that position.
        expected: String,
    },
    /// The Harness token is not one of the frozen words.
    UnknownHarness {
        /// The token that was found.
        found: String,
    },
    /// An Integration target token is neither a Harness token nor `wezterm`.
    UnknownIntegrationTarget {
        /// Token found in target position.
        found: String,
    },
    /// A flag that takes a value was given none.
    MissingFlagValue {
        /// The flag.
        flag: String,
        /// What its value should be.
        expected: String,
    },
    /// An argument this subcommand does not accept.
    UnexpectedArgument {
        /// The subcommand it was given to.
        subcommand: String,
        /// The argument.
        found: String,
    },
    /// `spell new`'s name is not 1–64 letters, digits, `-` or `_` starting with a letter or digit.
    InvalidSpellName {
        /// The name as typed.
        found: String,
    },
}

impl CliError {
    /// This error's message in `words`: only a Spell name's refusal says `Spell` or `script`.
    #[must_use]
    pub fn display_in(&self, words: agentlemancer_core::lexicon::Words) -> String {
        match self {
            Self::InvalidSpellName { found } => format!(
                "\"{}\" is not a {} name: 1–64 letters, digits, - or _, starting with a letter or \
                 digit, without .toml",
                InertText::from_untrusted(found).as_str(),
                agentlemancer_core::lexicon::Term::Spell.display(words),
            ),
            Self::UnknownSubcommand { .. }
            | Self::NotAPaneId { .. }
            | Self::MissingArgument { .. }
            | Self::UnknownHarness { .. }
            | Self::UnknownIntegrationTarget { .. }
            | Self::MissingFlagValue { .. }
            | Self::UnexpectedArgument { .. } => self.to_string(),
        }
    }
}

/// Whether `name` is a Spell name: `^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`.
fn is_spell_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && name.len() <= 64
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownSubcommand { found } => write!(
                f,
                "no such command: {found:?}; expected `run`, `integration`, `hook`, `doctor`, \
                 `portal`, `raise`, `project`, `worktree`, `summon`, `spell`, `hints`, or `shadowrealm`"
            ),
            Self::NotAPaneId { subcommand, found } => write!(
                f,
                "`{subcommand}` expected a WezTerm pane id, found {found:?}; run \
                 `gentle {subcommand}` inside the pane you want (it reads $WEZTERM_PANE), or pass the \
                 id outright as `gentle {subcommand} <pane-id>` — which is what a WezTerm keybinding \
                 must do, since a Lua callback runs outside any pane and has no $WEZTERM_PANE to \
                 read"
            ),
            Self::MissingArgument {
                subcommand,
                expected,
            } => write!(
                f,
                "`{subcommand}` is incomplete: expected {expected}, found nothing"
            ),
            Self::UnknownHarness { found } => write!(
                f,
                "no such Harness: {found:?}; expected {}",
                expected_harness_tokens()
            ),
            Self::UnknownIntegrationTarget { found } => write!(
                f,
                "no such Integration target: {found:?}; expected {}",
                expected_integration_targets()
            ),
            Self::MissingFlagValue { flag, expected } => write!(
                f,
                "`{flag}` is incomplete: expected {expected}, found nothing after it"
            ),
            Self::UnexpectedArgument { subcommand, found } => write!(
                f,
                "`{subcommand}` does not take {found:?}; nothing was done — \
                 re-run without it"
            ),
            Self::InvalidSpellName { .. } => {
                f.write_str(&self.display_in(agentlemancer_core::lexicon::Words::Necromancer))
            }
        }
    }
}

/// Every accepted `<claude|opencode>` token, quoted and joined with `or` — built from
/// [`HarnessKind::ALL`] rather than hand-written calls, so a third Harness is named at every
/// refusal that names one without a second edit (H1/L10). Used by
/// [`CliError::UnknownHarness`]'s own refusal, and by every [`CliError::MissingArgument`] whose
/// `expected` names a Harness (`parse_integration`, `parse_hook`), which used to spell
/// `` "a Harness (`claude` or `opencode`)" `` as a separate literal each time.
fn expected_harness_tokens() -> String {
    HarnessKind::ALL
        .map(|harness| format!("`{}`", hook::harness_token(harness)))
        .join(" or ")
}

/// Every accepted Integration target, keeping the host separate from `HarnessKind::ALL`.
fn expected_integration_targets() -> String {
    format!("{} or `wezterm`", expected_harness_tokens())
}

/// The whole command line grammar, as printed on a usage error and by `--help`.
pub const USAGE: &str = "\
agentlemancer — track, revive, and organize CLI coding-agent sessions across WezTerm

USAGE:
  agentlemancer [run]                                the sidebar (default)
  agentlemancer integration install <claude|opencode|omp|wezterm> [--yes]
  agentlemancer integration uninstall <claude|opencode|omp|wezterm> [--yes]
  agentlemancer hook <claude|opencode|omp> [--events-root <dir>]
  agentlemancer doctor [--explain <session-id-prefix>] [--full]
  agentlemancer portal [<pane-id>]
  agentlemancer raise [<pane-id>]
  agentlemancer project <add|hide|unhide> <path>
  agentlemancer worktree add <name> [--new] [--from <ref>]
  agentlemancer worktree remove <path> [--delete-branch]
  agentlemancer summon <claude|opencode|omp> <folder> [--tab]
  agentlemancer spell new <name>
  agentlemancer spell check [<file>]
  agentlemancer hints reset
  agentlemancer shadowrealm release
  agentlemancer --help | --version

`integration` shows every file and its exact new content before writing anything, and
aborts untouched on anything it does not recognize. `--yes` answers the prompt in
advance; the plan is still printed.

`hook` is the reporter installed Integrations invoke. It reads one event payload from
stdin, appends a line to the event log, and always exits 0 — it is never run by hand.

`doctor` runs one headless tick against the real ports and prints every input and verdict
to stdout — panes, processes, each Harness's catalog, event files, the tracking
store, and the derived Cards. Read-only and always exits 0; a degraded reading (a mux
that will not answer, an unreadable store) is printed as a finding, not a failure.
By default the Catalog and event-file sections print summary counts rather than one line
per session or file, since a machine with weeks of history can otherwise run to thousands of
lines; pass `--full` for the complete per-session and per-file dump. `--explain <prefix>`
filters and expands the report to sessions whose id starts with `<prefix>`,
case-insensitively, whether or not `--full` is also given.

`portal` designates a pane as the Portal, which is where arrivals land when
`arrivals.mode = \"portal\"` is set. With no argument it reads $WEZTERM_PANE, so
running it inside the pane you want is enough; pass the id outright for a WezTerm
keybinding, whose Lua callback runs outside any pane.

`raise` gives a Card to whichever Session is living in that pane at this instant — the
manual, pane-pointing half of Raise, for a Session you buried or one agentlemancer has not
adopted. It identifies the Session by observation only (an opencode names its own on its
command line; a Claude Code is named by ~/.claude's own pid record) and refuses, saying
what is missing, when it cannot: no agent there, an agent that has not named a Session
yet, or two Sessions in one pane. Already raised is reported and exits 0. With no
argument it reads $WEZTERM_PANE, exactly like `portal`.

`project add <path>` keeps a project in the sidebar even when no Session is in it;
`project hide <path>` draws it only while a living agent is in it, and
`project unhide <path>` reverses that. The path resolves to its repository's root (a linked
worktree to its main checkout), else to the folder itself. Each is idempotent: asking for
the state a project is already in is reported and exits 0. In the sidebar, `h` on a
project's header hides it, and `ctrl-u` on its row in the Finder unhides it.

`worktree add <name>` creates a worktree for a branch of the current folder's repository
(run it in the main checkout or any of its worktrees). An existing local branch is checked
out; else a remote-tracking `<remote>/<name>` from the last fetch becomes a new local branch
tracking it; else a new branch starts at the project's base. Nothing is fetched. `--new`
refuses an existing branch; `--from <ref>` starts the new branch at `<ref>` instead of the
base. The folder comes from `[worktrees] path` (default `{parent}/{repo}-{slug}`, the slug
being the branch name with `/` and other odd characters made `-`). git runs the repository's
own `post-checkout` hook; a failing hook is reported with what it wrote, and exits 1. Its
stdout is the new worktree's path alone, so `cd \"$(gentle worktree add x)\"` works; everything
else goes to stderr.

`worktree remove <path>` removes a linked worktree through `git worktree remove` (never
forced; git's refusal is shown) after agentlemancer's gates: not the main checkout, no living
agent in it, no detached HEAD with commits nothing else holds. Dead agents in it are
Buried. `--delete-branch` also deletes its local branch, only when proven merged (landed on
the base, or its pull request merged at its tip); otherwise it refuses before any write.
Nothing is fetched or pushed. Every line is on stderr; it exits 0 only when the worktree is
gone and every asked step was done.

`summon <harness> <folder>` starts that Harness's agent in the folder, landing with its
worktree: beside the pane already there (the pane this ran in, when it is one of several),
else in a new tab titled `ψ <short name>`; `--tab` always opens a new tab. The new pane is
brought to the front. Runs only inside WezTerm, and types nothing into any pane.

`spell new <name>` writes <name>.toml in the spells folder: a commented reference of the Spell
file format, not yet a Spell. It never overwrites; it prints the new file's path.
`spell check [<file>]` checks one Spell, or every Spell in the spells folder, without running
anything. It prints only problems, one per line with the file and line, and exits 1 when there
is one.

`hints reset` forgets which refusals have already explained themselves, so each kind
teaches its remedy once more.

`shadowrealm release` renames the Shadowrealm workspace back to `default`, bringing every
hidden window — and every pane it holds — back into view. Reports what it found, and runs
no rename at all when nothing was banished.";

/// Turns argv (without the harness name) into an [`Invocation`].
///
/// Pure: no I/O, no environment, no path resolution. An empty `args` is [`Invocation::Run`],
/// the documented default.
///
/// # Errors
///
/// [`CliError`] naming the argument, what was expected, and what was found. A failure under the
/// `hook` subcommand must still exit 0 — see the module documentation.
pub fn parse(args: &[String]) -> Result<Invocation, CliError> {
    let Some((first, rest)) = args.split_first() else {
        return Ok(Invocation::Run);
    };
    match first.as_str() {
        "run" => parse_run(rest),
        "integration" => parse_integration(rest),
        // The frozen subcommand word, owned by `agentlemancer_agents::hook` so the installer and the
        // reporter cannot drift into two spellings.
        word if word == hook::SUBCOMMAND => parse_hook(rest),
        "doctor" => parse_doctor(rest),
        "portal" => parse_portal(rest),
        "raise" => parse_raise(rest),
        "project" => parse_project(rest),
        "worktree" => parse_worktree(rest),
        "summon" => parse_summon(rest),
        "spell" => parse_spell(rest),
        "hints" => parse_hints(rest),
        "shadowrealm" => parse_shadowrealm(rest),
        "--help" | "-h" | "help" => Ok(Invocation::Help),
        "--version" | "-V" => Ok(Invocation::Version),
        found => Err(CliError::UnknownSubcommand {
            found: found.to_owned(),
        }),
    }
}

/// `agentlemancer run` — no arguments at all. The sidebar is configured by its data dir, not by
/// flags.
fn parse_run(rest: &[String]) -> Result<Invocation, CliError> {
    match rest.first() {
        None => Ok(Invocation::Run),
        Some(found) => Err(CliError::UnexpectedArgument {
            subcommand: "run".to_owned(),
            found: found.clone(),
        }),
    }
}

/// `agentlemancer integration install|uninstall <harness> [--yes]`.
///
/// Strict on purpose: this command writes into a file the user hand-maintains, so an argument
/// it does not recognize aborts before anything is even planned (Fail at Install Time).
fn parse_integration(rest: &[String]) -> Result<Invocation, CliError> {
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "integration".to_owned(),
            expected: "`install` or `uninstall`".to_owned(),
        });
    };
    let action = match verb.as_str() {
        "install" => IntegrationAction::Install,
        "uninstall" => IntegrationAction::Uninstall,
        found => {
            return Err(CliError::UnexpectedArgument {
                subcommand: "integration".to_owned(),
                found: found.to_owned(),
            });
        }
    };

    let subcommand = format!("integration {}", action.word());
    let mut harness = None;
    let mut wezterm = false;
    let mut assume_yes = false;
    for argument in rest {
        match argument.as_str() {
            YES_FLAG | YES_FLAG_SHORT => assume_yes = true,
            token if harness.is_none() && !wezterm => {
                if token == "wezterm" {
                    wezterm = true;
                } else {
                    harness = Some(harness_from_token(token).map_err(|error| match error {
                        CliError::UnknownHarness { found } => {
                            CliError::UnknownIntegrationTarget { found }
                        }
                        other => other,
                    })?);
                }
            }
            found => {
                return Err(CliError::UnexpectedArgument {
                    subcommand,
                    found: found.to_owned(),
                });
            }
        }
    }

    if wezterm {
        return Ok(Invocation::WeztermIntegration { action, assume_yes });
    }
    match harness {
        Some(harness) => Ok(Invocation::Integration {
            action,
            harness,
            assume_yes,
        }),
        None => Err(CliError::MissingArgument {
            subcommand,
            expected: format!("an Integration target ({})", expected_integration_targets()),
        }),
    }
}

/// `agentlemancer hook <harness> [--events-root <dir>] [anything else]`.
///
/// Lenient by contract — see the module documentation. The harness token is the one thing that
/// cannot be guessed at: filing one harness's events under another's Sessions is exactly the lie
/// the prime directive forbids, so an unrecognized token is an error (which still exits 0).
fn parse_hook(rest: &[String]) -> Result<Invocation, CliError> {
    let Some((token, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: hook::SUBCOMMAND.to_owned(),
            expected: format!("a Harness ({})", expected_harness_tokens()),
        });
    };
    let harness = harness_from_token(token)?;

    let mut events_root = None;
    let mut remaining = rest.iter();
    while let Some(argument) = remaining.next() {
        if argument == hook::EVENTS_ROOT_FLAG {
            let Some(value) = remaining.next() else {
                return Err(CliError::MissingFlagValue {
                    flag: hook::EVENTS_ROOT_FLAG.to_owned(),
                    expected: "the event-log directory to append to".to_owned(),
                });
            };
            events_root = Some(PathBuf::from(value));
        }
        // Everything else is ignored: it is a newer agentlemancer's flag reaching an older binary,
        // and losing a flag's meaning beats losing the event.
    }

    Ok(Invocation::Hook {
        harness,
        events_root,
    })
}

/// The flag naming the session id prefix `agentlemancer doctor --explain` filters and expands to.
pub const EXPLAIN_FLAG: &str = "--explain";

/// The flag that asks `agentlemancer doctor` for every per-session and per-file dump instead of the
/// default summary counts.
pub const FULL_FLAG: &str = "--full";

/// `agentlemancer doctor [--explain <prefix>] [--full]`.
///
/// Strict, like `integration` and unlike `hook`: this command line is only ever typed by a
/// human or an agent debugging live, never written into a config that must keep parsing across
/// upgrades, so an argument this parser does not recognize aborts rather than being ignored.
/// The two flags may appear in either order, or `--full` alone.
fn parse_doctor(rest: &[String]) -> Result<Invocation, CliError> {
    let mut explain = None;
    let mut full = false;
    let mut remaining = rest.iter();
    while let Some(argument) = remaining.next() {
        if argument == EXPLAIN_FLAG {
            let Some(value) = remaining.next() else {
                return Err(CliError::MissingFlagValue {
                    flag: EXPLAIN_FLAG.to_owned(),
                    expected: "a session id prefix".to_owned(),
                });
            };
            explain = Some(value.clone());
        } else if argument == FULL_FLAG {
            full = true;
        } else {
            return Err(CliError::UnexpectedArgument {
                subcommand: "doctor".to_owned(),
                found: argument.clone(),
            });
        }
    }
    Ok(Invocation::Doctor { explain, full })
}

/// `agentlemancer portal [<pane-id>]`.
///
/// The optional argument is the whole reason both forms exist. `gentle portal` with none reads
/// `$WEZTERM_PANE`, which every pane `WezTerm` spawns has — the run-it-where-you-want case. A
/// `WezTerm` **keybinding** cannot use that: its Lua callback runs outside any pane, so the
/// variable is simply not there, and the snippet passes `pane:pane_id()` outright. Resolving
/// which of the two applies is [`crate::real_main`]'s job, not this parser's: parsing stays pure
/// and reads no environment.
fn parse_portal(rest: &[String]) -> Result<Invocation, CliError> {
    Ok(Invocation::Portal {
        pane: parse_pane_argument("portal", rest)?,
    })
}

/// `agentlemancer raise [<pane-id>]`.
///
/// The same grammar as `portal`, deliberately and through the same parser: the two commands are
/// the two things a user points a keybinding at a pane for, and a keybinding that works for one
/// must work for the other without a second spelling to remember.
fn parse_raise(rest: &[String]) -> Result<Invocation, CliError> {
    Ok(Invocation::Raise {
        pane: parse_pane_argument("raise", rest)?,
    })
}

/// The optional `<pane-id>` both `portal` and `raise` take, in one place.
///
/// Strict, like `integration` and `doctor`: these are typed by a human or written into one line of
/// a user's `wezterm.lua`, never into a config that must keep parsing across upgrades.
///
/// `Ok(None)` is "no argument", which the caller resolves from `$WEZTERM_PANE` later — resolving
/// it here would make this parser read the environment, which it never does ([`parse`] is pure).
fn parse_pane_argument(subcommand: &str, rest: &[String]) -> Result<Option<u64>, CliError> {
    let Some((first, rest)) = rest.split_first() else {
        return Ok(None);
    };
    if let Some(found) = rest.first() {
        return Err(CliError::UnexpectedArgument {
            subcommand: subcommand.to_owned(),
            found: found.clone(),
        });
    }
    // A plain decimal id and nothing else: no `%`, no sign, no whitespace padding that would let
    // a shell mangling produce a pane nobody named.
    match first.parse::<u64>() {
        Ok(pane) => Ok(Some(pane)),
        Err(_) => Err(CliError::NotAPaneId {
            subcommand: subcommand.to_owned(),
            found: first.clone(),
        }),
    }
}

/// `agentlemancer hints reset`.
fn parse_hints(rest: &[String]) -> Result<Invocation, CliError> {
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "hints".to_owned(),
            expected: "`reset`".to_owned(),
        });
    };
    if let Some(found) = rest.first() {
        return Err(CliError::UnexpectedArgument {
            subcommand: "hints".to_owned(),
            found: found.clone(),
        });
    }
    match verb.as_str() {
        "reset" => Ok(Invocation::Hints {
            action: HintsAction::Reset,
        }),
        found => Err(CliError::UnexpectedArgument {
            subcommand: "hints".to_owned(),
            found: found.to_owned(),
        }),
    }
}

/// `agentlemancer project <add|hide|unhide> <path>`: one verb, one path, nothing else.
fn parse_project(rest: &[String]) -> Result<Invocation, CliError> {
    use agentlemancer_core::plan::ProjectVerb;
    let expected_verb = "`add`, `hide` or `unhide`";
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "project".to_owned(),
            expected: expected_verb.to_owned(),
        });
    };
    let verb = match verb.as_str() {
        "add" => ProjectVerb::Add,
        "hide" => ProjectVerb::Hide,
        "unhide" => ProjectVerb::Unhide,
        found => {
            return Err(CliError::UnexpectedArgument {
                subcommand: "project".to_owned(),
                found: found.to_owned(),
            });
        }
    };
    let Some((path, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "project".to_owned(),
            expected: "a path".to_owned(),
        });
    };
    if let Some(found) = rest.first() {
        return Err(CliError::UnexpectedArgument {
            subcommand: "project".to_owned(),
            found: found.clone(),
        });
    }
    Ok(Invocation::Project {
        verb,
        path: std::path::PathBuf::from(path),
    })
}

/// `agentlemancer worktree add <name> [--new] [--from <ref>]`: the flags in any order, one name.
/// `""` is accepted here and refused at run time, in the same words every surface uses.
/// `agentlemancer worktree remove <path> [--delete-branch]`: [`parse_worktree_remove`].
fn parse_worktree(rest: &[String]) -> Result<Invocation, CliError> {
    use agentlemancer_core::worktree_create::StartPoint;
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "worktree".to_owned(),
            expected: "`add` or `remove`".to_owned(),
        });
    };
    if verb == "remove" {
        return parse_worktree_remove(rest);
    }
    if verb != "add" {
        return Err(CliError::UnexpectedArgument {
            subcommand: "worktree".to_owned(),
            found: verb.clone(),
        });
    }
    let unexpected = |found: &str| CliError::UnexpectedArgument {
        subcommand: "worktree add".to_owned(),
        found: found.to_owned(),
    };
    let mut name: Option<String> = None;
    let mut new = false;
    let mut from: Option<String> = None;
    let mut remaining = rest.iter();
    while let Some(word) = remaining.next() {
        match word.as_str() {
            "--new" if !new => new = true,
            "--from" if from.is_none() => {
                let Some(value) = remaining.next() else {
                    return Err(CliError::MissingFlagValue {
                        flag: "--from".to_owned(),
                        expected: "a commit, branch or tag to start the new branch at".to_owned(),
                    });
                };
                from = Some(value.clone());
            }
            flag if flag.starts_with('-') => return Err(unexpected(flag)),
            positional if name.is_none() => name = Some(positional.to_owned()),
            extra => return Err(unexpected(extra)),
        }
    }
    let Some(name) = name else {
        return Err(CliError::MissingArgument {
            subcommand: "worktree add".to_owned(),
            expected: "a branch name".to_owned(),
        });
    };
    let start = match (from, new) {
        (Some(from), _) => StartPoint::From(from),
        (None, true) => StartPoint::New,
        (None, false) => StartPoint::Reading,
    };
    Ok(Invocation::WorktreeAdd { name, start })
}

/// `agentlemancer worktree remove <path> [--delete-branch]` (`ADR-0043`): the flag in any position,
/// exactly one path.
fn parse_worktree_remove(rest: &[String]) -> Result<Invocation, CliError> {
    let unexpected = |found: &str| CliError::UnexpectedArgument {
        subcommand: "worktree remove".to_owned(),
        found: found.to_owned(),
    };
    let mut path: Option<&String> = None;
    let mut delete_branch = false;
    for word in rest {
        match word.as_str() {
            "--delete-branch" if !delete_branch => delete_branch = true,
            flag if flag.starts_with('-') => return Err(unexpected(flag)),
            _ if path.is_some() => return Err(unexpected(word)),
            _ => path = Some(word),
        }
    }
    let Some(path) = path else {
        return Err(CliError::MissingArgument {
            subcommand: "worktree remove".to_owned(),
            expected: "a worktree folder".to_owned(),
        });
    };
    Ok(Invocation::WorktreeRemove {
        path: std::path::PathBuf::from(path),
        delete_branch,
    })
}

/// `agentlemancer summon <harness> <folder> [--tab]`: `--tab` in any position, then exactly the
/// Harness and the folder.
fn parse_summon(rest: &[String]) -> Result<Invocation, CliError> {
    let unexpected = |found: &str| CliError::UnexpectedArgument {
        subcommand: "summon".to_owned(),
        found: found.to_owned(),
    };
    let mut new_tab = false;
    let mut positionals: Vec<&String> = Vec::new();
    for word in rest {
        match word.as_str() {
            "--tab" if !new_tab => new_tab = true,
            flag if flag.starts_with('-') => return Err(unexpected(flag)),
            _ if positionals.len() == 2 => return Err(unexpected(word)),
            _ => positionals.push(word),
        }
    }
    let Some(token) = positionals.first() else {
        return Err(CliError::MissingArgument {
            subcommand: "summon".to_owned(),
            expected: format!("a Harness ({})", expected_harness_tokens()),
        });
    };
    let harness = harness_from_token(token)?;
    let Some(folder) = positionals.get(1) else {
        return Err(CliError::MissingArgument {
            subcommand: "summon".to_owned(),
            expected: "a folder".to_owned(),
        });
    };
    Ok(Invocation::Summon {
        harness,
        folder: std::path::PathBuf::from(folder.as_str()),
        new_tab,
    })
}

/// `agentlemancer spell new <name>` and `agentlemancer spell check [<file>]` — no flags.
fn parse_spell(rest: &[String]) -> Result<Invocation, CliError> {
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "spell".to_owned(),
            expected: "`new <name>` or `check [<file>]`".to_owned(),
        });
    };
    let unexpected = |subcommand: &str, found: &str| CliError::UnexpectedArgument {
        subcommand: subcommand.to_owned(),
        found: found.to_owned(),
    };
    match verb.as_str() {
        "new" => {
            if let Some(flag) = rest.iter().find(|word| word.starts_with('-')) {
                return Err(unexpected("spell new", flag));
            }
            let Some(name) = rest.first() else {
                return Err(CliError::MissingArgument {
                    subcommand: "spell new".to_owned(),
                    expected: "a name".to_owned(),
                });
            };
            if let Some(extra) = rest.get(1) {
                return Err(unexpected("spell new", extra));
            }
            if !is_spell_name(name) {
                return Err(CliError::InvalidSpellName {
                    found: name.clone(),
                });
            }
            Ok(Invocation::SpellNew { name: name.clone() })
        }
        "check" => {
            if let Some(flag) = rest.iter().find(|word| word.starts_with('-')) {
                return Err(unexpected("spell check", flag));
            }
            if let Some(extra) = rest.get(1) {
                return Err(unexpected("spell check", extra));
            }
            Ok(Invocation::SpellCheck {
                file: rest.first().map(std::path::PathBuf::from),
            })
        }
        other => Err(unexpected("spell", other)),
    }
}

/// `agentlemancer shadowrealm release`.
fn parse_shadowrealm(rest: &[String]) -> Result<Invocation, CliError> {
    let Some((verb, rest)) = rest.split_first() else {
        return Err(CliError::MissingArgument {
            subcommand: "shadowrealm".to_owned(),
            expected: "`release`".to_owned(),
        });
    };
    if let Some(found) = rest.first() {
        return Err(CliError::UnexpectedArgument {
            subcommand: "shadowrealm".to_owned(),
            found: found.clone(),
        });
    }
    match verb.as_str() {
        "release" => Ok(Invocation::Shadowrealm {
            action: ShadowrealmAction::Release,
        }),
        found => Err(CliError::UnexpectedArgument {
            subcommand: "shadowrealm".to_owned(),
            found: found.to_owned(),
        }),
    }
}

/// The Harness a CLI token names, or a `CliError` naming what was found.
///
/// Delegates to the frozen mapping in `agentlemancer_agents::hook` rather than re-spelling the
/// tokens, so the word a user types, the word a hook command line carries, and the word this
/// parser accepts cannot drift into three spellings.
fn harness_from_token(token: &str) -> Result<HarnessKind, CliError> {
    hook::harness_from_token(token).ok_or_else(|| CliError::UnknownHarness {
        found: token.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::{
        CliError, HintsAction, IntegrationAction, Invocation, ShadowrealmAction,
        expected_harness_tokens, expected_integration_targets, parse,
    };
    use agentlemancer_core::domain::HarnessKind;
    use std::path::PathBuf;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn parsed(words: &[&str]) -> Invocation {
        match parse(&args(words)) {
            Ok(invocation) => invocation,
            Err(error) => panic!("{words:?} must parse, got {error}"),
        }
    }

    fn rejected(words: &[&str]) -> CliError {
        match parse(&args(words)) {
            Ok(invocation) => panic!("{words:?} must be refused, got {invocation:?}"),
            Err(error) => error,
        }
    }

    #[test]
    fn no_arguments_and_the_run_word_are_the_same_invocation() {
        assert_eq!(parsed(&[]), Invocation::Run);
        assert_eq!(parsed(&["run"]), Invocation::Run);
    }

    #[test]
    fn help_and_version_are_their_own_invocations() {
        for word in ["--help", "-h", "help"] {
            assert_eq!(parsed(&[word]), Invocation::Help, "{word}");
        }
        for word in ["--version", "-V"] {
            assert_eq!(parsed(&[word]), Invocation::Version, "{word}");
        }
    }

    #[test]
    fn integration_takes_a_verb_a_program_and_an_optional_yes() {
        assert_eq!(
            parsed(&["integration", "install", "claude"]),
            Invocation::Integration {
                action: IntegrationAction::Install,
                harness: HarnessKind::ClaudeCode,
                assume_yes: false,
            }
        );
        assert_eq!(
            parsed(&["integration", "uninstall", "opencode", "--yes"]),
            Invocation::Integration {
                action: IntegrationAction::Uninstall,
                harness: HarnessKind::Opencode,
                assume_yes: true,
            }
        );
        assert_eq!(
            parsed(&["integration", "install", "-y", "opencode"]),
            Invocation::Integration {
                action: IntegrationAction::Install,
                harness: HarnessKind::Opencode,
                assume_yes: true,
            },
            "the flag may precede the program"
        );
    }

    #[test]
    fn integration_refuses_anything_it_does_not_recognize() {
        // Fail at Install Time: this command writes into a file the user hand-maintains, so a
        // stray argument stops it before anything is planned.
        assert_eq!(
            rejected(&["integration"]),
            CliError::MissingArgument {
                subcommand: "integration".to_owned(),
                expected: "`install` or `uninstall`".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["integration", "install"]),
            CliError::MissingArgument {
                subcommand: "integration install".to_owned(),
                expected: format!("an Integration target ({})", expected_integration_targets()),
            }
        );
        assert_eq!(
            rejected(&["integration", "install", "claude-code"]),
            CliError::UnknownIntegrationTarget {
                found: "claude-code".to_owned(),
            },
            "the CLI token is `claude`; all three Integration targets are named by the error"
        );
        assert_eq!(
            rejected(&["integration", "install", "claude", "--force"]),
            CliError::UnexpectedArgument {
                subcommand: "integration install".to_owned(),
                found: "--force".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["integration", "reinstall", "claude"]),
            CliError::UnexpectedArgument {
                subcommand: "integration".to_owned(),
                found: "reinstall".to_owned(),
            }
        );
    }

    #[test]
    fn hook_parses_the_command_line_the_installer_writes_today() {
        assert_eq!(
            parsed(&["hook", "claude", "--events-root", "/data/events"]),
            Invocation::Hook {
                harness: HarnessKind::ClaudeCode,
                events_root: Some(PathBuf::from("/data/events")),
            }
        );
        assert_eq!(
            parsed(&["hook", "opencode", "--events-root", "/data/events"]),
            Invocation::Hook {
                harness: HarnessKind::Opencode,
                events_root: Some(PathBuf::from("/data/events")),
            }
        );
    }

    #[test]
    fn hook_accepts_an_older_installations_command_line_with_fewer_flags() {
        // ONE-WAY DOOR: hooks written by an older agentlemancer keep firing forever. Refusing this
        // shape would silently stop reporting for every installation in the field.
        assert_eq!(
            parsed(&["hook", "claude"]),
            Invocation::Hook {
                harness: HarnessKind::ClaudeCode,
                events_root: None,
            }
        );
    }

    #[test]
    fn hook_ignores_arguments_a_newer_agentlemancer_might_add() {
        // The other direction of the same door: a newer installation firing into this binary.
        // Losing a flag's meaning is honest; losing the whole event is not.
        assert_eq!(
            parsed(&[
                "hook",
                "opencode",
                "--events-root",
                "/e",
                "--future-flag",
                "value"
            ]),
            Invocation::Hook {
                harness: HarnessKind::Opencode,
                events_root: Some(PathBuf::from("/e")),
            }
        );
    }

    #[test]
    fn hook_refuses_a_token_it_cannot_attribute_and_a_flag_with_no_value() {
        // Guessing the harness would file one harness's events under another's Sessions.
        assert_eq!(
            rejected(&["hook", "Claude"]),
            CliError::UnknownHarness {
                found: "Claude".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["hook"]),
            CliError::MissingArgument {
                subcommand: "hook".to_owned(),
                expected: format!("a Harness ({})", expected_harness_tokens()),
            }
        );
        assert_eq!(
            rejected(&["hook", "claude", "--events-root"]),
            CliError::MissingFlagValue {
                flag: "--events-root".to_owned(),
                expected: "the event-log directory to append to".to_owned(),
            }
        );
    }

    #[test]
    fn doctor_takes_an_optional_explain_prefix() {
        assert_eq!(
            parsed(&["doctor"]),
            Invocation::Doctor {
                explain: None,
                full: false,
            },
            "no flag prints the summary report"
        );
        assert_eq!(
            parsed(&["doctor", "--explain", "abc123"]),
            Invocation::Doctor {
                explain: Some("abc123".to_owned()),
                full: false,
            }
        );
    }

    #[test]
    fn doctor_takes_an_optional_full_flag_in_either_order_or_alone() {
        assert_eq!(
            parsed(&["doctor", "--full"]),
            Invocation::Doctor {
                explain: None,
                full: true,
            },
            "--full alone"
        );
        assert_eq!(
            parsed(&["doctor", "--explain", "abc123", "--full"]),
            Invocation::Doctor {
                explain: Some("abc123".to_owned()),
                full: true,
            },
            "--explain then --full"
        );
        assert_eq!(
            parsed(&["doctor", "--full", "--explain", "abc123"]),
            Invocation::Doctor {
                explain: Some("abc123".to_owned()),
                full: true,
            },
            "--full then --explain"
        );
    }

    #[test]
    fn doctor_refuses_a_flag_with_no_value_and_anything_it_does_not_recognize() {
        // Strict like `integration`, unlike `hook`: nobody's config depends on this parse
        // staying lenient across upgrades.
        assert_eq!(
            rejected(&["doctor", "--explain"]),
            CliError::MissingFlagValue {
                flag: "--explain".to_owned(),
                expected: "a session id prefix".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["doctor", "--nope"]),
            CliError::UnexpectedArgument {
                subcommand: "doctor".to_owned(),
                found: "--nope".to_owned(),
            }
        );
    }

    #[test]
    fn portal_takes_either_an_explicit_pane_id_or_none_at_all() {
        // Both callers are real: a user in the pane they want (no argument, $WEZTERM_PANE is
        // read later), and a WezTerm Lua keybinding, whose callback runs outside any pane and so
        // must pass `pane:pane_id()` outright.
        assert_eq!(parsed(&["portal"]), Invocation::Portal { pane: None });
        assert_eq!(
            parsed(&["portal", "12"]),
            Invocation::Portal { pane: Some(12) }
        );
        assert_eq!(
            parsed(&["portal", "0"]),
            Invocation::Portal { pane: Some(0) },
            "pane 0 is a real pane id, not an absence"
        );
    }

    #[test]
    fn portal_refuses_anything_that_is_not_a_plain_pane_id() {
        for found in ["abc", "-1", "1.5", "12 ", "%1"] {
            assert_eq!(
                rejected(&["portal", found]),
                CliError::NotAPaneId {
                    subcommand: "portal".to_owned(),
                    found: found.to_owned(),
                },
                "{found:?}"
            );
        }
        assert_eq!(
            rejected(&["portal", "12", "13"]),
            CliError::UnexpectedArgument {
                subcommand: "portal".to_owned(),
                found: "13".to_owned(),
            }
        );
    }

    #[test]
    fn a_word_this_build_does_not_know_is_refused_by_name() {
        // Never guessed at, never a near-miss correction: an unrecognized subcommand is reported
        // as itself, and the message lists the words that do exist.
        assert_eq!(
            rejected(&["teleport"]),
            CliError::UnknownSubcommand {
                found: "teleport".to_owned(),
            }
        );
    }

    #[test]
    fn the_portal_refusal_names_both_ways_to_designate_one() {
        let message = rejected(&["portal", "nope"]).to_string();
        assert!(message.contains("$WEZTERM_PANE"), "{message}");
        assert!(message.contains("gentle portal <pane-id>"), "{message}");
    }

    #[test]
    fn raise_takes_a_pane_id_exactly_the_way_portal_does() {
        // One grammar for the two commands a user points at a pane, so a `wezterm.lua`
        // keybinding for one is a keybinding for the other with one word changed.
        assert_eq!(parsed(&["raise"]), Invocation::Raise { pane: None });
        assert_eq!(
            parsed(&["raise", "12"]),
            Invocation::Raise { pane: Some(12) }
        );
        assert_eq!(
            parsed(&["raise", "0"]),
            Invocation::Raise { pane: Some(0) },
            "pane 0 is a real pane id, not an absence"
        );
        for found in ["abc", "-1", "1.5", "%1"] {
            assert_eq!(
                rejected(&["raise", found]),
                CliError::NotAPaneId {
                    subcommand: "raise".to_owned(),
                    found: found.to_owned(),
                },
                "{found:?}"
            );
        }
        assert_eq!(
            rejected(&["raise", "12", "13"]),
            CliError::UnexpectedArgument {
                subcommand: "raise".to_owned(),
                found: "13".to_owned(),
            }
        );
    }

    #[test]
    fn project_takes_one_verb_and_one_path() {
        use agentlemancer_core::plan::ProjectVerb;
        for (word, verb) in [
            ("add", ProjectVerb::Add),
            ("hide", ProjectVerb::Hide),
            ("unhide", ProjectVerb::Unhide),
        ] {
            assert_eq!(
                parsed(&["project", word, "~/git/a b"]),
                Invocation::Project {
                    verb,
                    path: std::path::PathBuf::from("~/git/a b"),
                }
            );
        }
        assert!(matches!(
            rejected(&["project"]),
            CliError::MissingArgument { .. }
        ));
        assert!(matches!(
            rejected(&["project", "add"]),
            CliError::MissingArgument { .. }
        ));
        assert_eq!(
            rejected(&["project", "forget", "/w"]),
            CliError::UnexpectedArgument {
                subcommand: "project".to_owned(),
                found: "forget".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["project", "hide", "/w", "/v"]),
            CliError::UnexpectedArgument {
                subcommand: "project".to_owned(),
                found: "/v".to_owned(),
            }
        );
    }

    #[test]
    fn the_raise_refusal_names_both_ways_to_point_at_a_pane_and_says_which_command_refused() {
        let message = rejected(&["raise", "nope"]).to_string();

        assert!(message.contains("$WEZTERM_PANE"), "{message}");
        assert!(message.contains("gentle raise <pane-id>"), "{message}");
        assert!(
            !message.contains("portal"),
            "a raise refusal must not teach the portal command: {message}"
        );
    }

    #[test]
    fn hints_takes_exactly_one_verb() {
        assert_eq!(
            parsed(&["hints", "reset"]),
            Invocation::Hints {
                action: HintsAction::Reset,
            }
        );
        assert_eq!(
            rejected(&["hints"]),
            CliError::MissingArgument {
                subcommand: "hints".to_owned(),
                expected: "`reset`".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["hints", "clear"]),
            CliError::UnexpectedArgument {
                subcommand: "hints".to_owned(),
                found: "clear".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["hints", "reset", "--force"]),
            CliError::UnexpectedArgument {
                subcommand: "hints".to_owned(),
                found: "--force".to_owned(),
            }
        );
    }

    #[test]
    fn shadowrealm_takes_exactly_one_verb() {
        assert_eq!(
            parsed(&["shadowrealm", "release"]),
            Invocation::Shadowrealm {
                action: ShadowrealmAction::Release,
            }
        );
        assert_eq!(
            rejected(&["shadowrealm"]),
            CliError::MissingArgument {
                subcommand: "shadowrealm".to_owned(),
                expected: "`release`".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["shadowrealm", "banish"]),
            CliError::UnexpectedArgument {
                subcommand: "shadowrealm".to_owned(),
                found: "banish".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["shadowrealm", "release", "--force"]),
            CliError::UnexpectedArgument {
                subcommand: "shadowrealm".to_owned(),
                found: "--force".to_owned(),
            }
        );
    }

    #[test]
    fn usage_names_the_full_flag() {
        assert!(
            super::USAGE.contains("agentlemancer doctor [--explain <session-id-prefix>] [--full]"),
            "{}",
            super::USAGE
        );
        assert!(super::USAGE.contains("--full"), "{}", super::USAGE);
    }

    #[test]
    fn an_unknown_subcommand_names_what_was_found_and_what_was_expected() {
        let message = rejected(&["nope"]).to_string();

        assert!(message.contains("nope"), "{message}");
        for expected in ["integration", "project", "worktree", "summon"] {
            assert!(message.contains(expected), "{message}");
        }
    }

    #[test]
    fn worktree_add_takes_one_name_and_its_flags_in_any_order() {
        use agentlemancer_core::worktree_create::StartPoint;
        let add = |name: &str, start: StartPoint| Invocation::WorktreeAdd {
            name: name.to_owned(),
            start,
        };
        assert_eq!(
            parsed(&["worktree", "add", "fix/1"]),
            add("fix/1", StartPoint::Reading)
        );
        assert_eq!(
            parsed(&["worktree", "add", ""]),
            add("", StartPoint::Reading)
        );
        assert_eq!(
            parsed(&["worktree", "add", "--new", "b"]),
            add("b", StartPoint::New)
        );
        assert_eq!(
            parsed(&["worktree", "add", "b", "--from", "HEAD~1"]),
            add("b", StartPoint::From("HEAD~1".to_owned()))
        );
        assert_eq!(
            parsed(&["worktree", "add", "--from", "v1", "--new", "b"]),
            add("b", StartPoint::From("v1".to_owned())),
            "--from implies --new"
        );
    }

    #[test]
    fn worktree_add_refuses_what_it_does_not_understand() {
        assert_eq!(
            rejected(&["worktree"]),
            CliError::MissingArgument {
                subcommand: "worktree".to_owned(),
                expected: "`add` or `remove`".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["worktree", "prune", "b"]),
            CliError::UnexpectedArgument {
                subcommand: "worktree".to_owned(),
                found: "prune".to_owned(),
            }
        );
    }

    #[test]
    fn worktree_remove_takes_one_path_and_the_flag_in_any_position() {
        let remove = |path: &str, delete_branch: bool| Invocation::WorktreeRemove {
            path: std::path::PathBuf::from(path),
            delete_branch,
        };
        assert_eq!(
            parsed(&["worktree", "remove", "../w"]),
            remove("../w", false)
        );
        assert_eq!(
            parsed(&["worktree", "remove", "--delete-branch", "/w"]),
            remove("/w", true)
        );
        assert_eq!(
            parsed(&["worktree", "remove", "/w", "--delete-branch"]),
            remove("/w", true)
        );
        assert_eq!(
            rejected(&["worktree", "remove"]),
            CliError::MissingArgument {
                subcommand: "worktree remove".to_owned(),
                expected: "a worktree folder".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["worktree", "remove", "--delete-branch"]),
            CliError::MissingArgument {
                subcommand: "worktree remove".to_owned(),
                expected: "a worktree folder".to_owned(),
            }
        );
        for (words, found) in [
            (&["worktree", "remove", "/a", "/b"][..], "/b"),
            (&["worktree", "remove", "/a", "-f"][..], "-f"),
            (&["worktree", "remove", "/a", "--force"][..], "--force"),
            (
                &[
                    "worktree",
                    "remove",
                    "/a",
                    "--delete-branch",
                    "--delete-branch",
                ][..],
                "--delete-branch",
            ),
        ] {
            assert_eq!(
                rejected(words),
                CliError::UnexpectedArgument {
                    subcommand: "worktree remove".to_owned(),
                    found: found.to_owned(),
                },
                "{words:?}"
            );
        }
    }

    #[test]
    fn worktree_add_refuses_its_own_extra_arguments() {
        assert_eq!(
            rejected(&["worktree", "add"]),
            CliError::MissingArgument {
                subcommand: "worktree add".to_owned(),
                expected: "a branch name".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["worktree", "add", "b", "--from"]),
            CliError::MissingFlagValue {
                flag: "--from".to_owned(),
                expected: "a commit, branch or tag to start the new branch at".to_owned(),
            }
        );
        for (words, found) in [
            (&["worktree", "add", "b", "c"][..], "c"),
            (&["worktree", "add", "b", "--new", "--new"][..], "--new"),
            (
                &["worktree", "add", "b", "--from", "x", "--from", "y"][..],
                "--from",
            ),
            (&["worktree", "add", "b", "-f"][..], "-f"),
            (&["worktree", "add", "--force", "b"][..], "--force"),
        ] {
            assert_eq!(
                rejected(words),
                CliError::UnexpectedArgument {
                    subcommand: "worktree add".to_owned(),
                    found: found.to_owned(),
                },
                "{words:?}"
            );
        }
    }

    #[test]
    fn summon_takes_a_harness_a_folder_and_tab_anywhere() {
        for (words, new_tab) in [
            (&["summon", "claude", "/w/a"][..], false),
            (&["summon", "--tab", "claude", "/w/a"][..], true),
            (&["summon", "claude", "/w/a", "--tab"][..], true),
        ] {
            assert_eq!(
                parsed(words),
                Invocation::Summon {
                    harness: HarnessKind::ClaudeCode,
                    folder: PathBuf::from("/w/a"),
                    new_tab,
                }
            );
        }
        assert_eq!(
            parsed(&["summon", "omp", "."]),
            Invocation::Summon {
                harness: HarnessKind::Omp,
                folder: PathBuf::from("."),
                new_tab: false,
            }
        );
    }

    #[test]
    fn summon_refuses_an_unknown_harness_and_a_missing_or_extra_argument() {
        assert_eq!(
            rejected(&["summon"]),
            CliError::MissingArgument {
                subcommand: "summon".to_owned(),
                expected: format!("a Harness ({})", expected_harness_tokens()),
            }
        );
        assert_eq!(
            rejected(&["summon", "nope", "/w"]),
            CliError::UnknownHarness {
                found: "nope".to_owned(),
            }
        );
        assert_eq!(
            rejected(&["summon", "claude"]),
            CliError::MissingArgument {
                subcommand: "summon".to_owned(),
                expected: "a folder".to_owned(),
            }
        );
        for (words, found) in [
            (&["summon", "claude", "/w", "/x"][..], "/x"),
            (&["summon", "--tab", "claude", "/w", "--tab"][..], "--tab"),
            (&["summon", "claude", "/w", "--new"][..], "--new"),
        ] {
            assert_eq!(
                rejected(words),
                CliError::UnexpectedArgument {
                    subcommand: "summon".to_owned(),
                    found: found.to_owned(),
                },
                "{words:?}"
            );
        }
    }

    #[test]
    fn every_error_message_names_position_and_expectation() {
        for words in [
            vec!["nope"],
            vec!["integration"],
            vec!["integration", "install"],
            vec!["integration", "install", "nope"],
            vec!["integration", "install", "claude", "--nope"],
            vec!["hook"],
            vec!["hook", "nope"],
            vec!["hook", "claude", "--events-root"],
            vec!["run", "--nope"],
            vec!["doctor", "--explain"],
            vec!["doctor", "--nope"],
            vec!["portal", "nope"],
            vec!["portal", "1", "2"],
            vec!["raise", "nope"],
            vec!["raise", "1", "2"],
            vec!["hints"],
            vec!["hints", "clear"],
            vec!["shadowrealm"],
            vec!["shadowrealm", "banish"],
        ] {
            let message = rejected(&words).to_string();
            assert!(
                message.contains("expected") || message.contains("does not take"),
                "{words:?} must say what was expected, got {message:?}"
            );
        }
    }
}
