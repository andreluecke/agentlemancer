//! The production Harness adapters and the one mapping from a delivered log line to the core's
//! hook event: shared by the cockpit (`crate::run`), the headless commands (`gentle summon`,
//! `gentle raise`, `gentle doctor`, `gentle worktree`) and the Spell Step threads, none of which
//! should depend on the event loop for them.

use std::path::{Path, PathBuf};

use agentlemancer_agents::claude_code::ClaudeCode;
use agentlemancer_agents::omp::Omp;
use agentlemancer_agents::opencode::Opencode;
use agentlemancer_core::domain::HarnessKind;
use agentlemancer_core::events_fold::{DeliveryIndex, HookEvent, HookEventKind, HookHarness};
use agentlemancer_core::ports::HarnessAdapter;
use agentlemancer_event_log::DeliveredEvent;

use crate::{config, paths};

/// The production adapter for `harness` used at run time, reporting into `log`'s root, execing
/// whatever `programs` says it should (`ADR-0010`).
///
/// Exhaustive on [`HarnessKind`], no `_` arm (H1/M9): a third Harness fails to compile here until
/// this match decides which adapter constructor it gets and which `[programs]` key configures it
/// — every per-harness adapter construction that needs the `[programs]` override and a tolerant
/// binary-path fallback (this function's own [`adapters`]) goes through here. There is a second,
/// deliberately separate site: `integrate` in `lib.rs`, which builds the same two adapters for
/// `agentlemancer integration install|uninstall`. It cannot reuse this function without changing its
/// behavior — it refuses on an unresolvable binary path instead of falling back to a bare
/// `agentlemancer` (see "Errors" below), and it never applies a `[programs]` override, because the
/// hook command line an Integration install writes always execs the agentlemancer binary, never the
/// harness's own configured path. Both sites still construct their `HarnessKind::ALL` match
/// exhaustively, so a third Harness fails to compile at each until it is wired in.
///
/// # Errors
///
/// [`paths::HomeUnknown`] when a root cannot be resolved, or a `[programs]` path that is not
/// valid UTF-8 — unreachable from a TOML file, whose strings are UTF-8 by definition, and refused
/// rather than lossily rendered because a *nearly* right harness path is exactly the kind of
/// plausible substitute this project does not make. The agentlemancer binary's own path falls back to a
/// bare `agentlemancer` when `current_exe` fails, because `run` never writes it anywhere — only
/// `integration install` does, and that command resolves it itself and refuses on failure.
pub(crate) fn adapter_for(
    harness: HarnessKind,
    events_root: &Path,
    programs: &config::HarnessesConfig,
) -> anyhow::Result<Box<dyn HarnessAdapter>> {
    let events_root = events_root.to_path_buf();
    let bin = paths::agentlemancer_bin().unwrap_or_else(|_| PathBuf::from("agentlemancer"));

    match harness {
        HarnessKind::ClaudeCode => {
            let mut claude = ClaudeCode::new(paths::claude_home()?, bin, events_root);
            if let Some(path) = programs.path(harness) {
                claude = claude.with_program(harness_spelling(harness, path)?);
            }
            Ok(Box::new(claude))
        }
        HarnessKind::Opencode => {
            let mut opencode = Opencode::new(
                paths::opencode_data_dir()?,
                paths::opencode_plugin_dir()?,
                paths::opencode_config_dir()?,
                paths::opencode_tui_package_dir()?,
                bin,
                events_root,
            );
            if let Some(path) = programs.path(harness) {
                opencode = opencode.with_program(harness_spelling(harness, path)?);
            }
            Ok(Box::new(opencode))
        }
        HarnessKind::Omp => {
            let mut omp = Omp::new(paths::omp_agent_dir()?, bin, events_root);
            if let Some(path) = programs.path(harness) {
                omp = omp.with_program(harness_spelling(harness, path)?);
            }
            Ok(Box::new(omp))
        }
    }
}

/// Every production adapter, one per [`HarnessKind::ALL`] entry, in that order — a Harness
/// forgotten here is a Harness `run` never observes, has no Cards for, and never messages about
/// (H1's `run.rs:1517` finding).
///
/// # Errors
///
/// See [`adapter_for`].
pub(crate) fn adapters(
    events_root: &Path,
    programs: &config::HarnessesConfig,
) -> anyhow::Result<Vec<Box<dyn HarnessAdapter>>> {
    HarnessKind::ALL
        .into_iter()
        .map(|harness| adapter_for(harness, events_root, programs))
        .collect()
}

/// A configured harness path as the string an adapter's `Argv` carries.
///
/// # Errors
///
/// A path that is not valid UTF-8, naming the `[programs]` key it came from. `config.toml` is
/// UTF-8, so this cannot happen through the documented door; it is refused rather than rendered
/// lossily because the alternative is spawning a path that is *nearly* the one the user wrote.
fn harness_spelling(harness: HarnessKind, path: &Path) -> anyhow::Result<String> {
    path.to_str().map(str::to_owned).ok_or_else(|| {
        anyhow::anyhow!(
            "config.toml: `programs.{}` must be valid UTF-8 to be exec'd, found {}",
            agentlemancer_agents::hook::harness_token(harness),
            path.display()
        )
    })
}

/// One delivered log line as the core's own event type.
///
/// The mapping from a delivered wire event to the core's `HookEvent`
/// (`agentlemancer_core::events_fold`): `harness` and `kind` are open strings on
/// the wire and are parsed here (totally — an unrecognized value is kept verbatim, never
/// coerced), and the delivery's order key — `(generation, run head line, pid offset, line)`,
/// `DeliveredEvent::order_key` — becomes the `DeliveryIndex` the fold keys its ordering and its
/// dedup on (ADR-0006 — line numbers restart in each generation; ADR-0039 — within a spawn run
/// (omp's or opencode's) the reporter's pid orders, so no component orders anything on its own).
pub(crate) fn hook_event(delivered: &DeliveredEvent) -> HookEvent {
    HookEvent {
        harness: HookHarness::from_wire(&delivered.event.program),
        session: delivered.event.session.clone(),
        kind: HookEventKind::from_wire(&delivered.event.kind),
        cwd: delivered.event.cwd.clone(),
        pane: delivered.event.pane,
        at: delivered.event.at,
        position: DeliveryIndex::in_spawn_run(
            delivered.generation,
            delivered.run.head_line,
            delivered.run.pid_offset,
            delivered.line,
        ),
        // Both carried across verbatim, unparsed: the fold owns the one place a note is read
        // (`NotificationNote`) and the one place a tool name is compared
        // (`ASK_USER_QUESTION_TOOL`), so a spelling this agentlemancer does not recognize arrives
        // there intact instead of being flattened into an absence here.
        note: delivered.event.note.clone(),
        tool: delivered.event.tool.clone(),
        // The two Arc 14 details (Q9, Q12): `true` only when the line carried a literal
        // JSON `true` — anything else, absent included, is honest absence — and the level
        // verbatim. What either proves is the fold's reading, not this mapping's.
        aborted: delivered.event.aborted == Some(true),
        level: delivered.event.level.clone(),
    }
}
