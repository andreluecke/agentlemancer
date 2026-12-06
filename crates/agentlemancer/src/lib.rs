//! The agentlemancer binary's whole implementation: imperative shell (gather, execute, watch, poll)
//! and CLI subcommands — `run`, `integration install|uninstall <harness>`, and the
//! fire-and-forget hook reporter `agentlemancer hook <harness>` (always exits 0).
//!
//! # Why this is a library with two public functions
//!
//! Two binaries ship from this crate — `agentlemancer` (canonical; installed hook command lines embed
//! its absolute path, a one-way door) and `gentle` (the short spelling for humans). Pointing both
//! `[[bin]]` targets at one `main.rs` made Cargo warn that a source file belongs to two build
//! targets, and warnings are fixed in the change that surfaces them (PRINCIPLES.md "Lints &
//! enforcement"). The module tree therefore lives behind a library target and each binary is a
//! two-line caller of [`real_main`].
//!
//! The seam is deliberately the smallest one that solves the problem: **every module below stays
//! private**, and `real_main` is the public surface binaries use. This crate is the imperative
//! shell, not a library anyone should build on. The one other public item is [`compiled_in`], the
//! compiled-in Claude Code rule manifest, which an external test of `gentle doctor`'s attention
//! report reads so it judges against the very rule set the binary ships. Everything reusable lives
//! in `agentlemancer-core`, `agentlemancer-system`, `agentlemancer-ui`, `agentlemancer-store`,
//! `agentlemancer-event-log`, and `agentlemancer-agents` (PRINCIPLES.md "Modules & visibility":
//! `pub` is a reviewed decision).
//!
//! All decisions live in `agentlemancer-core`; this crate is wiring. `anyhow` is used here and
//! nowhere else in the workspace (PRINCIPLES.md "Errors": typed errors at every library
//! boundary, `anyhow` at most in the binary) — a command line's failure has exactly one reader,
//! and it is a human or an agent reading a message, not code matching on a variant.
//!
//! # Exit codes
//!
//! | Code | Meaning |
//! |---|---|
//! | 0 | the command did what it said — **and always, unconditionally, for `hook`** |
//! | 1 | the command failed; the reason is on stderr with position, expectation, and finding |
//! | 2 | the command line could not be understood; usage is on stderr |
//!
//! The `hook` row is the load-bearing one (ADR-0002): that subcommand runs inside somebody's
//! agent session, so *no* path through this file may give it a non-zero code — not a usage
//! error, not a missing data dir, not a panic.

mod bury;
mod cli;
mod clock;
mod config;
mod creation;
mod doctor;
mod execute;
mod gather;
mod github_lane;
mod harnesses;
mod hide;
mod integration;
#[cfg(test)]
mod isolated_test;
mod ledger_lane;
mod paths;
mod poll;
mod portal;
mod preview_lane;
mod project;
mod prune;
mod raise;
mod removal;
mod reporter;
mod rules;
mod run;
mod sidecar;
mod spell;
mod spell_catalog;
mod spell_check;
mod spell_cli;
mod spell_file;
mod spell_repo;
mod spell_steps;
mod summon;
mod sweep;
mod terminal;
#[cfg(test)]
mod test_doubles;
mod timing_input;
mod watch;
mod worktree;
#[cfg(test)]
mod worktree_acceptance_tests;
#[cfg(test)]
mod worktree_gather_tests;

pub use rules::compiled_in;

use std::io::{IsTerminal as _, Write as _};
use std::process::ExitCode;

use agentlemancer_agents::claude_code::ClaudeCode;
use agentlemancer_agents::hook;
use agentlemancer_agents::omp::Omp;
use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::domain::{HarnessKind, InertText, PaneId};
use agentlemancer_core::ports::HarnessAdapter;
use agentlemancer_system::wezterm;

use crate::cli::{HintsAction, IntegrationAction, Invocation, ShadowrealmAction};
use crate::integration::{AlreadyAnswered, AskOnTerminal, Confirm, Outcome};

/// The exit code for a command line that could not be understood.
const USAGE_EXIT: u8 = 2;

/// Runs one agentlemancer invocation from the real process arguments and returns its exit code.
///
/// The single entry point both `agentlemancer` and `gentle` call, so the two names are the same harness
/// by construction rather than by two copies of the same wiring. Reads `std::env::args_os`
/// itself (see `arguments`) because the one promise this binary cannot break — `hook` exits 0,
/// always — has to hold for argument *reading* too.
///
/// Never panics on its own account, and never returns a non-zero code for a `hook` invocation.
/// The exit codes are the table in this module's own documentation.
#[must_use]
pub fn real_main() -> ExitCode {
    let arguments = arguments();

    // Decided *before* parsing, from the raw first word: a `hook` invocation must exit 0 even
    // when its own command line is one this binary cannot parse (a hand-edited config, a shape
    // from a much newer agentlemancer). The reporter's contract is about the exit code, not about
    // whether the reporter managed to do anything.
    let is_hook = arguments.first().map(String::as_str) == Some(hook::SUBCOMMAND);

    match cli::parse(&arguments) {
        Ok(invocation) => dispatch(invocation),
        Err(error) => {
            let words = paths::config_path()
                .ok()
                .and_then(|path| config::load(&path).ok())
                .map(|loaded| loaded.config.words())
                .unwrap_or_default();
            complain(&format!("{}\n\n{}", error.display_in(words), cli::USAGE));
            if is_hook {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(USAGE_EXIT)
            }
        }
    }
}

/// This invocation's arguments, without the harness name.
///
/// `args_os` + lossy conversion, deliberately, rather than `std::env::args`: **`args` panics**
/// when any argument is not valid UTF-8, and it would do so before `main` reaches anything —
/// including the `catch_unwind` inside the reporter. That is a live counterexample to the one
/// promise this binary cannot break (`agentlemancer hook … <non-UTF-8 argument>` exited 101), so the
/// panic is removed at the source rather than caught downstream.
///
/// Lossy conversion cannot corrupt a real hook invocation: `hook::argv` refuses to build a
/// command line from a non-UTF-8 binary path or events root at *install* time (returning `None`,
/// which aborts the install), so no Integration agentlemancer wrote can contain one. A non-UTF-8
/// argument therefore arrives only from a hand-edited config or a hand-typed command, where a
/// `U+FFFD` in the reported error is the honest rendering of a byte string that has no text.
fn arguments() -> Vec<String> {
    std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect()
}

/// Runs one understood invocation.
///
/// Exhaustive, no `_` arm: a new subcommand must be given both an implementation and an exit
/// code here.
fn dispatch(invocation: Invocation) -> ExitCode {
    match invocation {
        Invocation::Run => report_cockpit(run::run()),
        Invocation::Integration {
            action,
            harness,
            assume_yes,
        } => report(integrate(action, harness, assume_yes)),
        Invocation::WeztermIntegration { action, assume_yes } => {
            report(integrate_wezterm(action, assume_yes))
        }
        Invocation::Hook {
            harness,
            events_root,
        } => {
            reporter::run(harness, events_root);
            // The one branch with no `report`: there is no failure path to translate, by
            // design (`crate::reporter`).
            ExitCode::SUCCESS
        }
        Invocation::Doctor { explain, full } => report(doctor::run(explain.as_deref(), full)),
        Invocation::Portal { pane } => report(designate_portal(pane)),
        Invocation::Raise { pane } => report(raise::run(pane)),
        Invocation::Project { verb, path } => report(project::run(verb, &path)),
        Invocation::WorktreeAdd { name, start } => match worktree::add(&name, &start) {
            Ok(worktree::AddOutcome::Created) => ExitCode::SUCCESS,
            Ok(worktree::AddOutcome::Failed) => ExitCode::FAILURE,
            Err(error) => report(Err(error)),
        },
        Invocation::WorktreeRemove {
            path,
            delete_branch,
        } => match worktree::remove(&path, delete_branch) {
            Ok(worktree::RemoveOutcome::Removed) => ExitCode::SUCCESS,
            Ok(worktree::RemoveOutcome::Failed) => ExitCode::FAILURE,
            Err(error) => report(Err(error)),
        },
        Invocation::Summon {
            harness,
            folder,
            new_tab,
        } => report(summon::run(harness, &folder, new_tab)),
        Invocation::SpellNew { name } => report(spell_cli::new(&name)),
        Invocation::SpellCheck { file } => match spell_cli::check(file.as_deref()) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(error) => report(Err(error)),
        },
        Invocation::Hints { action } => report(manage_hints(action)),
        Invocation::Shadowrealm { action } => report(manage_shadowrealm(action)),
        Invocation::Help => {
            let _ = writeln!(terminal::stdout(), "{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Invocation::Version => {
            let _ = writeln!(
                terminal::stdout(),
                "agentlemancer {}",
                env!("CARGO_PKG_VERSION")
            );
            ExitCode::SUCCESS
        }
    }
}

/// Records a pane as the **Portal**, in agentlemancer's own sidecar (`ADR-0005`).
///
/// `pane` is the id the user named outright, or `None` to read `$WEZTERM_PANE`. **The explicit
/// argument wins**, and that precedence is what makes the `WezTerm` keybinding form work at all:
/// a Lua callback runs outside any pane, so `$WEZTERM_PANE` is either unset there or — worse —
/// left over from whatever spawned the `WezTerm` process, which would designate a pane nobody
/// pointed at.
///
/// **Amended (FIX 3).** This used to write the sidecar and nothing else — it did not talk to the
/// mux, did not check that the pane exists. It now reads a fresh `wezterm cli list` to *witness*
/// the pane (its tty and cwd) at the moment of designation, because presence of the id alone is
/// not enough: `WezTerm` restarts reset its pane-id counter to zero, so a bare id recorded today
/// can, after a restart, name an entirely different, innocent pane tomorrow — and nothing about
/// the id alone tells the two apart. The witness is what later lets a rotation refuse to trust a
/// recycled id rather than silently acting on whatever now holds it (`crate::run`,
/// `crate::sidecar::PortalWitness`). Once designated, that witness is fixed until the *next*
/// explicit designation — an arrival never refreshes it, only re-validates against it, exactly
/// because a compromised validation must not be able to quietly re-legitimize itself.
///
/// # Errors
///
/// An unresolvable data dir, a `$WEZTERM_PANE` that is unset or is not a pane id when no
/// argument was given, a mux that could not be reached to witness the pane, a pane not found in
/// its fresh listing, or a sidecar that could not be written. Every one of these aborts the
/// designation rather than writing a Portal this build could not witness — an unwitnessed pane
/// would only be treated as nothing designated at the next arrival anyway (`Portal::witness`'s
/// docs), so
/// failing here, loudly, is strictly more honest than succeeding at recording something inert.
fn designate_portal(pane: Option<u64>) -> anyhow::Result<()> {
    let pane = match pane {
        Some(pane) => PaneId::new(pane),
        None => PaneId::new(pane_from_environment("portal")?),
    };
    let mux = wezterm_mux();
    let panes = mux.list_panes().map_err(|error| {
        anyhow::anyhow!(
            "could not read `wezterm cli list` to witness pane {}: {error}",
            pane.as_u64()
        )
    })?;
    let Some(witness) = sidecar::PortalWitness::observe(pane, &panes) else {
        anyhow::bail!(
            "pane {} is not in `wezterm cli list`'s own output right now, so it cannot be \
             designated as the Portal — check the pane id",
            pane.as_u64()
        );
    };

    let data_dir = paths::data_dir()?;
    let path = sidecar::portal_path_in(&data_dir);
    // Read-modify-write, not a fresh `Portal::default()`: this sidecar predates the Shadowrealm
    // field it once carried (`Portal`'s own doc, `ADR-0009`'s 2026-08-10 addendum, which removed
    // it), but a blind overwrite would still be wrong for any field a future version adds here —
    // load what is on disk and change only what this command means to change.
    let mut portal = sidecar::load_portal(&path).unwrap_or_default();
    let designated_tty = witness.tty.clone();
    portal.pane = Some(pane);
    portal.witness = Some(witness);
    sidecar::save_portal(&path, &portal)?;
    let path = InertText::from_untrusted(&path.to_string_lossy());
    let _ = writeln!(
        terminal::stdout(),
        "agentlemancer: Portal is now pane {} (recorded in {})",
        pane.as_u64(),
        path.as_str()
    );

    // Everything above has already happened and been reported, and everything below is a
    // flourish: this call cannot change the exit code, cannot change the line printed above, and
    // cannot fail the designation. `Ok(())` is returned either way.
    play_portal(pane, designated_tty.as_ref());
    Ok(())
}

/// Draws the portal for a designation `gentle portal` has **already** made and printed, if the user
/// asked for one (`[portal] animation` in `config.toml`).
///
/// Waits for the animation rather than detaching it, because this process is about to exit and a
/// detached thread would simply be cut off mid-frame — the `WezTerm` keybinding that spawns this
/// (`docs/wezterm.md`) does so with `background_child_process`, so the extra ~1.5 seconds are
/// nobody's wait.
///
/// **Nothing here reaches the exit code or stdout**: `config.toml` is read only at this point, so
/// a config this build cannot parse cannot retroactively fail a designation that already
/// succeeded — it is reported on stderr and the portal is skipped. The one other thing worth
/// saying, also on stderr, is a portal the user asked for that could not be drawn because the mux
/// reported no tty for the pane; a portal that is merely *off* says nothing at all.
///
/// `tty` here is fresh — this command witnessed the pane against its own `wezterm cli list` a
/// moment ago, which is why the designation could be made at all. The portal's thread lists again
/// anyway before it writes (`agentlemancer_system::portal::fire`): that second listing is what the
/// sidebar's picker needs, whose observation can be a poll tick old, and one shared check is the
/// only way the two paths cannot drift apart on the question of which pane gets written into.
fn play_portal(pane: PaneId, tty: Option<&agentlemancer_core::ports::TtyName>) {
    let Ok(config_path) = paths::config_path() else {
        // The same unresolvable-home the designation above would already have failed on when
        // resolving the data dir, so there is nothing new to report here.
        return;
    };
    let asked = match config::load(&config_path) {
        Ok(loaded) => loaded.config.portal.animation,
        Err(error) => {
            let error = InertText::from_untrusted(&error.to_string());
            complain(&format!(
                "{}\n(the Portal was designated; only the `[portal] animation` setting could \
                 not be read, so no portal was drawn)",
                error.as_str()
            ));
            return;
        }
    };
    // Exhaustive: a third outcome must decide for itself whether it is worth a line.
    match portal_for_designation(pane, tty, asked) {
        PortalAttempt::NotAsked => {}
        PortalAttempt::NoTty => complain(
            "`[portal] animation` is on, but the mux reported no tty for that pane, so no portal was \
             drawn — the Portal itself was designated",
        ),
        PortalAttempt::Playing(flourish) => flourish.wait(),
    }
}

/// What firing the portal for one successful designation came to.
///
/// Three outcomes, kept as a type rather than an `Option` because the two empty ones mean
/// opposite things to a user: [`Self::NotAsked`] is the shipped default and worth no words at
/// all, while [`Self::NoTty`] is something the user switched on that could not happen, which no
/// surface may swallow (PRINCIPLES, "No silent failures"). What each surface *says* is its own
/// business — a CLI line on stderr, a clause on the sidebar's flash.
#[derive(Debug)]
pub(crate) enum PortalAttempt {
    /// `[portal] animation` is off — the default. Nothing was drawn and nothing is worth saying.
    NotAsked,
    /// It is on, but this tick's observation of the designated pane carries no tty, so there is
    /// no device to draw into. An honest absence, never a guess at a device name.
    NoTty,
    /// It is on and the animation is running on its own thread. Drop this to detach it, or
    /// [`agentlemancer_system::portal::Flourish::wait`] when the process is about to exit.
    Playing(agentlemancer_system::portal::Flourish),
}

/// The one place the "should a portal be drawn, and can it?" decision is made, so the CLI path
/// (`gentle portal`) and the sidebar's picker cannot answer it two different ways.
///
/// Call **only** after the designation itself has succeeded and been recorded: the returned
/// animation is fire-and-forget by construction, and by the time this is called there is nothing
/// left for it to affect.
///
/// [`Palette::TrueColor`] unconditionally: the pane belongs to `WezTerm`, which is a truecolor
/// terminal, and asking a terminal what it supports means writing a query into the host harness's
/// input — the one thing this feature may never do (`agentlemancer_system::portal`).
///
/// Never fires on an **auto**-designation (a Portal rotation adopting the pane it just landed
/// an arrival in). That pane is mid-redraw from an agent that is starting up or being resumed;
/// a portal painted over it would fight that repaint, and the arrival is already its own, larger
/// confirmation. The portal answers a gesture — `gentle portal`, `CMD+.`, the picker — and only ever
/// one the user made deliberately.
pub(crate) fn portal_for_designation(
    pane: PaneId,
    tty: Option<&agentlemancer_core::ports::TtyName>,
    asked: bool,
) -> PortalAttempt {
    if !asked {
        return PortalAttempt::NotAsked;
    }
    let Some(tty) = tty else {
        return PortalAttempt::NoTty;
    };
    match agentlemancer_system::portal::fire(
        pane,
        tty,
        agentlemancer_system::portal::Palette::TrueColor,
    ) {
        Some(flourish) => PortalAttempt::Playing(flourish),
        // A thread that could not be spawned is a machine with no threads left, which the user is
        // about to have much larger problems with than a missing decoration.
        None => PortalAttempt::NotAsked,
    }
}

/// The mux `gentle portal` and `gentle doctor` both reach for a one-off read: the machine's own `wezterm`
/// on `PATH`, falling back to the well-known bundled location.
///
/// **`crate::doctor` still carries its own copy of this same fallback, and the reason recorded
/// here for that no longer holds**: `raise.rs` already calls this function as `crate::wezterm_mux`
/// across the same module boundary the old rationale said had no shared caller. The duplication is
/// live, unconsolidated residue, not a deliberate design — left as found rather than folded in as
/// part of a docs-only pass (review finding L12).
fn wezterm_mux() -> Box<dyn agentlemancer_core::ports::Mux> {
    match wezterm::WeztermCli::on_path() {
        Ok(found) => Box::new(found),
        Err(_not_found) => Box::new(wezterm::WeztermCli::at(std::path::PathBuf::from(
            wezterm::WEZTERM_BIN,
        ))),
    }
}

/// The pane id `$WEZTERM_PANE` names, for a subcommand invoked with no argument.
///
/// `subcommand` is the word the user typed (`portal`, `raise`), so the remedy names the command
/// they actually ran. Shared by both for exactly that reason: the two commands take the same
/// argument, from the same two kinds of caller, and one message written twice is one message that
/// can drift.
///
/// # Errors
///
/// A message naming **both** ways to point at a pane when the variable is unset or unparseable —
/// because the two failures have two different fixes, and a user who hit this from a keybinding
/// needs to be told about the argument form, not told to go find a shell.
fn pane_from_environment(subcommand: &str) -> anyhow::Result<u64> {
    let raw = std::env::var(wezterm::WEZTERM_PANE_VAR).ok();
    let Some(raw) = raw else {
        anyhow::bail!(
            "${} is not set: expected to be running inside a WezTerm pane, found nothing — \
             run `gentle {subcommand}` in the pane you want, or name it outright as \
             `gentle {subcommand} <pane-id>` (which is what a WezTerm keybinding must do: a Lua \
             callback runs outside any pane)",
            wezterm::WEZTERM_PANE_VAR
        );
    };
    raw.trim().parse::<u64>().map_err(|_| {
        anyhow::anyhow!(
            "${} holds {:?}, which is not a decimal pane id; name the pane outright as \
             `gentle {subcommand} <pane-id>`",
            wezterm::WEZTERM_PANE_VAR,
            raw
        )
    })
}

/// Runs `agentlemancer hints <action>`.
///
/// # Errors
///
/// An unresolvable data dir, or a hints sidecar that exists and could not be removed.
fn manage_hints(action: HintsAction) -> anyhow::Result<()> {
    let path = sidecar::hints_path_in(&paths::data_dir()?);
    // Exhaustive: a second verb must be implemented here before it can compile.
    match action {
        HintsAction::Reset => {
            sidecar::reset_hints(&path)?;
            let path = InertText::from_untrusted(&path.to_string_lossy());
            let _ = writeln!(
                terminal::stdout(),
                "agentlemancer: refusal hints reset ({} removed); each kind of refusal will explain \
                 itself in full once more",
                path.as_str()
            );
            Ok(())
        }
    }
}

/// Runs `agentlemancer shadowrealm <action>`, against the real mux (`ADR-0009`'s 2026-08-10
/// addendum).
///
/// # Errors
///
/// A mux that could not be reached to take the fresh listing the decision rests on, or that
/// refused the rename itself once the listing showed something to release.
fn manage_shadowrealm(action: ShadowrealmAction) -> anyhow::Result<()> {
    let mux = wezterm_mux();
    // Exhaustive: a second verb must be implemented here before it can compile.
    match action {
        ShadowrealmAction::Release => {
            // `ADR-0009`'s second one-outcome invariant: this call itself decides and reports
            // from its own fresh listing, taken *before* any rename — never from the rename's own
            // exit code, which is not refused for a workspace that does not exist.
            match mux.release_shadowrealm() {
                Ok(agentlemancer_core::ports::ShadowrealmRelease::Empty) => {
                    let _ = writeln!(
                        terminal::stdout(),
                        "agentlemancer: nothing was banished in the Shadowrealm"
                    );
                    Ok(())
                }
                Ok(agentlemancer_core::ports::ShadowrealmRelease::Released { panes, windows }) => {
                    let _ = writeln!(
                        terminal::stdout(),
                        "agentlemancer: released {} {} across {} {} back into the default workspace",
                        panes.len(),
                        if panes.len() == 1 { "pane" } else { "panes" },
                        windows.len(),
                        if windows.len() == 1 {
                            "window"
                        } else {
                            "windows"
                        },
                    );
                    for pane in &panes {
                        let _ = writeln!(
                            terminal::stdout(),
                            "  {}",
                            agentlemancer_ui::bare_pane(*pane)
                        );
                    }
                    Ok(())
                }
                Err(error) => {
                    anyhow::bail!("could not release the Shadowrealm: {error}")
                }
            }
        }
    }
}

/// Installs or removes one harness's Integration, resolving its roots first.
///
/// # Errors
///
/// An unresolvable home directory, a binary path that cannot be determined (which would install
/// a hook command line that resolves to whatever `PATH` says tomorrow), or the adapter's own
/// `IntegrationError` — every terminal variant of which means the user's config is byte-for-byte
/// unchanged.
fn integrate(
    action: IntegrationAction,
    harness: HarnessKind,
    assume_yes: bool,
) -> anyhow::Result<()> {
    let data_dir = paths::data_dir()?;
    let events_root = paths::events_root_in(&data_dir);
    let binary = paths::agentlemancer_bin()?;

    // Exhaustive: a new Harness must be constructed here before it can be installed.
    let adapter: Box<dyn HarnessAdapter> = match harness {
        HarnessKind::ClaudeCode => {
            Box::new(ClaudeCode::new(paths::claude_home()?, binary, events_root))
        }
        HarnessKind::Opencode => Box::new(Opencode::new(
            paths::opencode_data_dir()?,
            paths::opencode_plugin_dir()?,
            paths::opencode_config_dir()?,
            paths::opencode_tui_package_dir()?,
            binary,
            events_root,
        )),
        HarnessKind::Omp => Box::new(Omp::new(paths::omp_agent_dir()?, binary, events_root)),
    };

    let mut answer: Box<dyn Confirm> = if assume_yes {
        Box::new(AlreadyAnswered)
    } else {
        Box::new(AskOnTerminal)
    };
    let mut out = terminal::stdout();

    let outcome = match action {
        IntegrationAction::Install => {
            integration::install(adapter.as_ref(), &mut out, answer.as_mut())?
        }
        IntegrationAction::Uninstall => {
            integration::uninstall(adapter.as_ref(), &mut out, answer.as_mut())?
        }
    };

    // Exhaustive: every outcome is a success at the command line — "cancelled" and "already
    // installed" are answers, not failures, and neither leaves anything half-done.
    match outcome {
        Outcome::AlreadyInstalled | Outcome::Applied | Outcome::Cancelled | Outcome::Removed => {
            Ok(())
        }
    }
}

/// Installs or removes the host-terminal bridge through the shared Integration flow.
fn integrate_wezterm(action: IntegrationAction, assume_yes: bool) -> anyhow::Result<()> {
    let integration = agentlemancer_system::bridge::BridgeIntegration::new(paths::config_dir()?);
    let mut answer: Box<dyn Confirm> = if assume_yes {
        Box::new(AlreadyAnswered)
    } else {
        Box::new(AskOnTerminal)
    };
    let mut out = terminal::stdout();
    let outcome = match action {
        IntegrationAction::Install => integration::install_bridge(
            &integration,
            agentlemancer_system::niri::niri_socket_from_environment().is_some(),
            &mut out,
            answer.as_mut(),
        )?,
        IntegrationAction::Uninstall => {
            integration::uninstall_bridge(&integration, &mut out, answer.as_mut())?
        }
    };
    match outcome {
        Outcome::AlreadyInstalled | Outcome::Applied | Outcome::Cancelled | Outcome::Removed => {
            Ok(())
        }
    }
}

/// Turns a command's result into an exit code, printing the reason for a failure.
///
/// The whole error chain is printed, not just its head: a `thiserror` boundary error's `source`
/// is where the position and the OS finding usually are (Errors Are Written for Agents).
fn report(result: anyhow::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let error = InertText::from_untrusted(&format!("{error:#}"));
            complain(error.as_str());
            ExitCode::FAILURE
        }
    }
}

/// The cockpit's exit: the error reported as [`report`] reports every command's, then — when
/// [`hold`] says the pane may be held — the pane kept open on the message until Enter, so a
/// refused start in a pane that execs agentlemancer directly stays readable (bugfix-1). The
/// exit code is the one it would have been without the hold.
fn report_cockpit(result: Result<(), run::CockpitError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(run::CockpitError {
            error,
            terminal: at_exit,
        }) => {
            let code = report(Err(error));
            if hold(
                at_exit,
                std::io::stdin().is_terminal(),
                terminal::stderr_is_terminal(),
            ) {
                hold_until_enter(&mut terminal::stderr(), &mut std::io::stdin().lock());
            }
            code
        }
    }
}

/// Whether the cockpit's error exit holds the pane open until Enter.
///
/// Only when the terminal is known to be in the user's hands again — untouched, or the full
/// restore confirmed — and both stdin and stderr are terminals: a terminal that may still be raw
/// could not end a line read on Enter, and with a pipe or file at either end nobody is there to
/// read the message or press anything, so the exit is the one it always was.
const fn hold(at_exit: run::TerminalAtExit, stdin_is_tty: bool, stderr_is_tty: bool) -> bool {
    match at_exit {
        run::TerminalAtExit::Untouched | run::TerminalAtExit::Restored => {
            stdin_is_tty && stderr_is_tty
        }
        run::TerminalAtExit::Uncertain => false,
    }
}

/// What a held pane says under the error. agentlemancer's own text: nothing is interpolated.
const HOLD_PROMPT: &str = "press Enter to close";

/// Writes [`HOLD_PROMPT`] to `prompt` and reads one line from `input`; end of input or a read
/// error ends the hold at once.
fn hold_until_enter(prompt: &mut dyn std::io::Write, input: &mut dyn std::io::BufRead) {
    let _ = write!(prompt, "{HOLD_PROMPT}");
    let _ = prompt.flush();
    let mut line = Vec::new();
    let _ = input.read_until(b'\n', &mut line);
}

/// Writes one message to stderr, prefixed so it is recognizable in an agent's log.
fn complain(message: &str) {
    let mut out = terminal::stderr();
    let _ = complain_to(message, &mut out);
}

/// Writes one already-composed complaint through the supplied terminal boundary.
fn complain_to(message: &str, out: &mut dyn std::io::Write) -> std::io::Result<()> {
    writeln!(out, "agentlemancer: {message}")
}

#[cfg(test)]
mod tests {
    //! The one decision this file makes that is worth pinning: when a successful designation
    //! draws a portal. Nothing here names a real tty — the flag-off case must not even reach
    //! `fire`, and the flag-on case is pointed at a path inside a temp dir, which
    //! `agentlemancer_system::portal`'s own tests already prove is left untouched.

    use super::{PortalAttempt, complain_to, portal_for_designation};
    use agentlemancer_core::domain::PaneId;
    use agentlemancer_core::ports::TtyName;

    #[test]
    fn a_boundary_error_path_cannot_emit_an_active_control_byte() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let root = dir.path().join("hostile-\u{1b}-root");
        if let Err(error) = std::fs::write(&root, b"not a directory") {
            panic!("the boundary fixture must be writable, got {error:?}");
        }
        let Err(error) = agentlemancer_event_log::EventLog::open(root) else {
            panic!("a file cannot be opened as an event-log directory");
        };
        let mut terminal = crate::terminal::TerminalWriter::new(Vec::new());
        if let Err(write_error) = complain_to(&format!("{error:#}"), &mut terminal) {
            panic!("the in-memory complaint must write, got {write_error:?}");
        }
        let output = terminal.into_inner();

        assert!(
            !output.contains(&0x1b),
            "the EventLogError path reached complain with an active ESC: {:?}",
            String::from_utf8_lossy(&output)
        );
    }

    #[test]
    fn the_portal_is_off_unless_the_user_asked_for_it() {
        // The shipped default, and the whole opt-in argument: a known tty is *not* a reason to
        // write into somebody's pane.
        let tty = TtyName::new("/dev/ttys999".to_owned());
        match portal_for_designation(PaneId::new(3), Some(&tty), false) {
            PortalAttempt::NotAsked => {}
            other => panic!("the default must draw nothing, got {other:?}"),
        }
        match portal_for_designation(PaneId::new(3), None, false) {
            PortalAttempt::NotAsked => {}
            other => panic!("the default must draw nothing, got {other:?}"),
        }
    }

    #[test]
    fn a_portal_asked_for_without_a_tty_is_refused_rather_than_guessed() {
        // "Refuse rather than degrade": there is no second way to find a pane's device, and
        // inventing one would be acting on a pane agentlemancer never observed.
        match portal_for_designation(PaneId::new(3), None, true) {
            PortalAttempt::NoTty => {}
            other => panic!("no tty must refuse, got {other:?}"),
        }
    }

    #[test]
    fn a_portal_asked_for_with_a_tty_plays_and_is_joinable() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let target = dir.path().join("not-a-device");
        let tty = TtyName::new(target.to_string_lossy().into_owned());

        match portal_for_designation(PaneId::new(3), Some(&tty), true) {
            PortalAttempt::Playing(flourish) => flourish.wait(),
            other => panic!("an asked-for portal with a tty must play, got {other:?}"),
        }
        assert!(
            !target.exists(),
            "the portal wrote to a path that is not a terminal device"
        );
    }
}

/// bugfix-1's decision: when the cockpit's error exit holds the pane open, over every
/// row of its table and every combination of stdin and stderr being terminals.
#[cfg(test)]
mod hold_tests {
    use super::{HOLD_PROMPT, hold, hold_until_enter};
    use crate::run::TerminalAtExit;

    /// The decision's table: the phase an error came from, the terminal it left, and whether it
    /// holds when stdin and stderr are both terminals. Every other combination exits at once.
    const TABLE: [(&str, TerminalAtExit, bool); 6] = [
        (
            "Shell::open (config, state.json, data dir, event root)",
            TerminalAtExit::Untouched,
            true,
        ),
        (
            "TerminalSession::init, raw mode refused",
            TerminalAtExit::Untouched,
            true,
        ),
        (
            "TerminalSession::init, a later step refused, then restore_terminal() Ok",
            TerminalAtExit::Restored,
            true,
        ),
        (
            "TerminalSession::init, a later step refused, then restore_terminal() failed",
            TerminalAtExit::Uncertain,
            false,
        ),
        (
            "start_runtime, the first draw, any later draw, and restore Ok",
            TerminalAtExit::Restored,
            true,
        ),
        ("restore failed", TerminalAtExit::Uncertain, false),
    ];

    #[test]
    fn hold_follows_the_design_table_for_every_tty_combination() {
        for (phase, at_exit, holds_on_terminals) in TABLE {
            for stdin_is_tty in [false, true] {
                for stderr_is_tty in [false, true] {
                    let expected = holds_on_terminals && stdin_is_tty && stderr_is_tty;
                    assert_eq!(
                        hold(at_exit, stdin_is_tty, stderr_is_tty),
                        expected,
                        "{phase} ({at_exit:?}) with stdin a tty: {stdin_is_tty}, stderr a tty: \
                         {stderr_is_tty}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_hold_prompts_then_ends_on_one_line() {
        let mut prompt = Vec::new();
        let mut input = std::io::Cursor::new(b"\nleft for the shell\n".to_vec());

        hold_until_enter(&mut prompt, &mut input);

        assert_eq!(prompt, HOLD_PROMPT.as_bytes());
        assert_eq!(
            input.position(),
            1,
            "the hold must read exactly one line, the Enter"
        );
    }

    #[test]
    fn a_hold_ends_at_once_at_end_of_input() {
        let mut prompt = Vec::new();
        let mut input = std::io::Cursor::new(Vec::new());

        hold_until_enter(&mut prompt, &mut input);

        assert_eq!(prompt, HOLD_PROMPT.as_bytes());
    }

    /// An input whose first read fails with a non-retryable error and which counts every
    /// attempt, so a hold that retried, or read on past the error, is visible.
    struct FailingInput {
        attempts: usize,
    }

    impl std::io::Read for FailingInput {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            self.attempts += 1;
            Err(std::io::Error::other("the terminal went away"))
        }
    }

    impl std::io::BufRead for FailingInput {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            self.attempts += 1;
            Err(std::io::Error::other("the terminal went away"))
        }

        fn consume(&mut self, _amount: usize) {}
    }

    #[test]
    fn a_hold_ends_at_once_on_a_read_error() {
        let mut prompt = Vec::new();
        let mut input = FailingInput { attempts: 0 };

        hold_until_enter(&mut prompt, &mut input);

        assert_eq!(prompt, HOLD_PROMPT.as_bytes());
        assert_eq!(
            input.attempts, 1,
            "one failed read ends the hold; nothing retries"
        );
    }
}
