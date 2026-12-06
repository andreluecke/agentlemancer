//! `gentle raise [<pane-id>]` — **Raise** the Session living in one pane, right now (wave 28).
//!
//! # Why this command exists beside the Finder
//!
//! Raise has had two doors: automatic (a Session with live-process evidence Raises itself, Rule T)
//! and the Finder (a Session the user *found*, by name). Neither serves the gesture the user
//! actually makes most often — pointing at a pane they are looking at, whose Session they buried,
//! or which first-start adoption (`ADR-0008`) buried for them because it was not running that one
//! tick. `buried stays buried until an explicit Raise` (CONTEXT.md "Bury"), and this is that
//! explicit Raise, aimed at a place rather than at a name. Bound to a key in `docs/wezterm.md`
//! exactly as `gentle portal` is, because a Lua callback can name the pane the user is in and no
//! sidebar can.
//!
//! # One tick, one decision, at most one write
//!
//! The shape is `gentle portal`'s and `gentle doctor`'s: cross every port once, decide once, report one
//! line. Concretely, and in this order —
//!
//! 1. resolve the pane (the explicit argument wins over `$WEZTERM_PANE`, for the reason
//!    `crate::designate_portal` documents: a keybinding's Lua callback runs outside any pane);
//! 2. one [`gather::gather`] pass over the real ports;
//! 3. one [`session_in_pane`] decision, in the pure core, which either names a Session or refuses
//!    with what is missing;
//! 4. one [`plan`] of [`Intent::Raise`], which is where "already Raised" is decided — never here;
//! 5. one [`execute_all`], which is where `state.json` is written — never here.
//!
//! **Steps 4 and 5 are the reason this module owns no logic of its own.** `Intent::Raise` is
//! already the one way a Session gains a Card, `plan`'s Rule K is already the one place
//! `AlreadyRaised` is decided, and `Command::SaveTracking` through `execute` is already the one
//! path that writes the tracking store. A CLI subcommand that inserted an id into a
//! `TrackingState` and saved it would be a second tracking-write path with its own rules, which is
//! exactly the drift this project's seams exist to prevent.
//!
//! # The one-outcome invariants
//!
//! * **Nothing is written unless a Session was identified.** Every refusal returns before `plan` is
//!   reached, so a pane with no agent in it, an agent that has not named a Session, two Sessions in
//!   one pane, or a store that could not be read all leave `state.json` byte-for-byte untouched.
//! * **Exactly one line on success, exactly one message on refusal**, and the refusal names the
//!   pane and what is missing, in the vocabulary `config.words()` picked
//!   (`PaneIdentity::refusal_in`).
//! * **Idempotent.** A Session that is already Raised is `RefusalReason::AlreadyRaised` from Rule K,
//!   reported as itself and **exit 0**: the user asked for a state the world is already in, nothing
//!   was doubled, and nothing is a failure. Every other refusal is exit 1.
//! * **What is written is what `plan` produced**, from the tracking data this command loaded a
//!   moment earlier — never `reconcile`'s. `reconcile` runs here only to produce the `Derived` that
//!   `plan`'s signature takes (Rule K reads none of it), and its own writes — auto-Raise, the
//!   first-start classification, Crypt order appends — are deliberately **not** persisted: a
//!   command that raises one Session must not also adopt the world as a side effect. The sidebar
//!   makes those writes on its own tick, and re-reads `state.json` when another instance writes it.

use std::io::Write as _;

use agentlemancer_core::domain::{InertText, PaneId, TickId};
use agentlemancer_core::events_fold::FoldedEvents;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::pane_identity::{PaneIdentity, session_in_pane};
use agentlemancer_core::plan::{Intent, PlanFacts, Planned, RefusalReason, RepoRoot, plan};
use agentlemancer_core::ports::Mux;
use agentlemancer_core::reconcile::reconcile;
use agentlemancer_event_log::EventLog;
use agentlemancer_store::Store;
use agentlemancer_system::ps::PsShellOut;
use agentlemancer_system::repo_probe::RepoProbe;
use agentlemancer_ui::ActionOutcome;

use crate::execute::{Effects, WindowRaise, execute_all};
use crate::gather::{self, Ports};
use crate::{clock, config, harnesses, paths, portal, sidecar};

/// Raises whichever Session is living in `pane` at this instant.
///
/// `pane` is the id the user named outright, or `None` to read `$WEZTERM_PANE`.
///
/// # Errors
///
/// An unresolvable data dir, store, or event log; a `$WEZTERM_PANE` that is unset or unparseable
/// when no argument was given; a `config.toml` that could not be read; a tracking store that could
/// not be **loaded** (deliberately fatal: saving a plan built on `TrackingState::default()` would
/// erase every choice the user has ever made); the pane identity refusals themselves; and a
/// `state.json` that could not be written. `AlreadyRaised` is **not** an error — see the
/// idempotence invariant above.
pub(crate) fn run(pane: Option<u64>) -> anyhow::Result<()> {
    let pane = match pane {
        Some(pane) => PaneId::new(pane),
        None => PaneId::new(crate::pane_from_environment("raise")?),
    };

    let now = clock::now();
    let data_dir = paths::data_dir()?;
    let store = Store::open(data_dir.clone())?;
    let log = EventLog::open(store.events_root())?;
    let loaded_config = config::load(&paths::config_path()?)?;
    let ports = headless_ports(&log, &loaded_config.config)?;
    // No spawn receipts and no extra folders: this command starts nothing and remembers nothing
    // between invocations, exactly like `gentle doctor`'s own headless tick.
    let snapshot = gather::gather(&ports, TickId::new(1), now, &[], &[], paths::home().ok());

    let words = loaded_config.config.words();
    let identity = session_in_pane(&snapshot, pane);
    let session = match &identity {
        PaneIdentity::Identified { session, pid } => {
            let session = session.clone();
            let pid = *pid;
            report_identity(pane, &session, pid, words);
            session
        }
        // Exhaustive by construction: `refusal_in` is `None` only for `Identified`, which the arm
        // above took, and every other variant carries its own message.
        refused => {
            let said = refused.refusal_in(pane, words).unwrap_or_else(|| {
                format!("nothing could be identified in pane {}", pane.as_u64())
            });
            anyhow::bail!("{said}");
        }
    };

    let tracking = store.load()?;
    // `reconcile` is run for one reason: `plan`'s signature takes a `Derived`. Rule K (Raise) reads
    // none of it, and this command persists none of what `reconcile` itself would write — see the
    // module's fourth invariant. An empty fold is honest here: the event log's only contribution to
    // `Derived` is Card *state*, which no rule below consults.
    //
    // The rule set is the same compiled-in manifest `run` and `doctor` hand every reconcile
    // (`ADR-0030`), not a zero-rule stand-in: this pass reconciles screens it gathered itself, and
    // a second command deriving states by an engine of its own would be a second answer to one
    // question. Parsing it costs no port crossing — the file is this binary's own bytes.
    let manifest = crate::rules::compiled_in();
    let derived = reconcile(
        &snapshot,
        &FoldedEvents::new(),
        tracking.clone(),
        &manifest.rules,
    )
    .derived;
    let facts = PlanFacts {
        target: None,
        folder: std::path::PathBuf::new(),
        folder_exists: false,
        repo_root: RepoRoot::NotARepository,
        just_spawned: None,
        // Rule K (Raise) never reads it — only `Intent::ArchiveWorktree` does, and this command
        // never plans one.
        chamber_of: std::collections::BTreeMap::new(),
        // Rule K never reads it either — only `Intent::Zoom` does, which is a key, never a command.
        own_pane: agentlemancer_core::plan::OwnPaneFact::NotInWezterm,
    };

    match plan(
        Intent::Raise {
            session: session.clone(),
        },
        &derived,
        &tracking,
        &facts,
    ) {
        Planned::Do(first, rest) => apply(
            &ports,
            &store,
            &loaded_config.config,
            std::iter::once(first).chain(rest).collect(),
            words,
            snapshot.tick,
        ),
        Planned::Refuse(refusal) => match refusal.reason {
            // The idempotent answer, and the only refusal that is not a failure: the Session
            // already has a Card, so the world is in the state the user asked for.
            // Printed through `RefusalReason`'s own `Display`, not re-worded here: the sidebar
            // says this in exactly these words, and one refusal spelled two ways is two refusals.
            reason @ RefusalReason::AlreadyRaised { .. } => {
                let _ = writeln!(
                    crate::terminal::stdout(),
                    "agentlemancer: {}",
                    reason.full_in(loaded_config.config.words())
                );
                Ok(())
            }
            other => anyhow::bail!("{}", other.full_in(loaded_config.config.words())),
        },
        // `plan` never asks a question for Raise (Rule K emits a `Do` or an `AlreadyRaised`), and a
        // command line has nobody to ask: refusing loudly is the only honest answer to a
        // confirmation this build did not expect.
        Planned::NeedsConfirm(confirmation) => anyhow::bail!(
            "{} {} unexpectedly needs a confirmation ({:?}) — nothing was written",
            match words {
                Words::Necromancer => "raising",
                Words::Plain => "showing",
            },
            session.session.as_str(),
            confirmation.reason
        ),
    }
}

/// Prints the one line that says what was found, before anything is written.
///
/// Deliberately *before* the write and separate from it: this line is an observation ("pane 12
/// holds this Session"), and the write's own outcome is reported by [`apply`]. Merging them would
/// make a failed write print a line claiming the Raise happened.
fn report_identity(
    pane: PaneId,
    session: &agentlemancer_core::domain::CardId,
    pid: agentlemancer_core::ports::Pid,
    words: Words,
) {
    let session_id = InertText::from_untrusted(session.session.as_str());
    let noun = match words {
        Words::Necromancer => "Session",
        Words::Plain => "session",
    };
    let _ = writeln!(
        crate::terminal::stdout(),
        "agentlemancer: {} holds {} {noun} {} (pid {})",
        agentlemancer_ui::bare_pane(pane),
        session.harness.wire_name(),
        session_id.as_str(),
        pid.as_u32(),
    );
}

/// The real ports a one-shot command crosses: the same mux, process table, adapters and probes
/// the sidebar uses, for `gentle raise`'s gather and for [`execute_headless`].
///
/// # Errors
///
/// An adapter that could not be built from `config`'s programs.
pub(crate) fn headless_ports(log: &EventLog, config: &config::Config) -> anyhow::Result<Ports> {
    Ok(Ports {
        mux: crate::wezterm_mux(),
        processes: Box::new(PsShellOut::new()),
        adapters: harnesses::adapters(log.root(), &config.programs)?,
        repos: RepoProbe::on_path(),
        fd_probe: agentlemancer_system::open_files::platform_open_file_probe(),
        omp_agent_dir: crate::paths::omp_agent_dir().ok(),
        worktrees: crate::gather::production_worktree_probe(),
        worktree_metadata: Box::new(agentlemancer_system::worktree_lanes::FsMetadata),
    })
}

/// Runs the planned commands through the shell's one execution path and reports each outcome.
///
/// The `Effects` this builds is the real one — the same mux, process table, adapters, store and
/// config the sidebar uses — even though `Intent::Raise` only ever produces a
/// `Command::SaveTracking`. Handing `execute` a narrowed, special-cased context for one caller is
/// how a second write path starts.
///
/// # Errors
///
/// Any `ActionOutcome::Failed` in the batch, with the port's own message — a `state.json` that
/// could not be written is a failure of the command, not a footnote to a success line.
fn apply(
    ports: &Ports,
    store: &Store,
    config: &config::Config,
    commands: Vec<agentlemancer_core::plan::Command>,
    words: Words,
    gathered_tick: TickId,
) -> anyhow::Result<()> {
    if let Err(first) = execute_headless(
        ports,
        store,
        config,
        commands,
        Term::Raise.display(words),
        gathered_tick,
    ) {
        anyhow::bail!(
            "{} could not be recorded: {first}",
            match words {
                Words::Necromancer => "the Raise",
                Words::Plain => "showing it",
            }
        );
    }
    let message = match words {
        Words::Necromancer => "agentlemancer: raised it — it has a Card in the sidebar now",
        Words::Plain => "agentlemancer: showed it — it has a row in the sidebar now",
    };
    let _ = writeln!(crate::terminal::stdout(), "{message}");
    Ok(())
}

/// Executes a one-shot command's planned batch through `execute_all`, the one path that writes
/// the tracking store, and answers the first failure in the prose the sidebar would show.
///
/// Shared by `gentle raise` and `gentle project`: a CLI subcommand that saved a `TrackingState` itself
/// would be a second write path with its own rules.
///
/// # Errors
///
/// The first non-`Done` outcome of the batch, rendered.
pub(crate) fn execute_headless(
    ports: &Ports,
    store: &Store,
    config: &config::Config,
    commands: Vec<agentlemancer_core::plan::Command>,
    action: &str,
    gathered_tick: TickId,
) -> Result<(), String> {
    let words = config.words();
    // Read, never written, by this command: `SaveTracking` does not touch it, and a Raise is not
    // an arrival. Run through the same `validate_portal` the sidebar itself calls, rather than
    // handed the sidecar's raw bytes, so the value `execute` sees is the one a validated
    // `Effects` always carries (H5) — honestly `None` here, since this command gathers no pane
    // observations of its own to confirm a witness against. `TickContext::new` (M5) still derives
    // `portal_disqualified` from this exact `portal`, own_pane and panes, rather than this
    // command inventing its own independent `None` for it. `gathered_tick` is `run`'s own
    // `TickId::new(1)` this command already gathered a snapshot at (M-c) — threaded through
    // rather than re-hardcoded here, so `ValidatedPortal::tick()` names the same tick this
    // command actually observed panes in, not a second, independently-typed literal.
    //
    // `validate_portal` is never handed `portal.json`'s own bytes (review finding L-d): with
    // `panes: &[]`, `PortalWitness::matches`
    // returns `false` before it ever reaches `self` — it finds no observation for *any* pane id,
    // designated or not — so `validate_portal`'s answer is `pane: None` for literal any `Portal`
    // this command could have loaded. Reading the sidecar to compute a constant was dead work;
    // this command mints no Portal because it gathers no pane observations to confirm one
    // against, not because of anything a designation on disk could ever say.
    let portal = portal::validate_portal(&sidecar::Portal::default(), &[], gathered_tick);
    // M-c: same guard `run::Shell::act` carries, at this command's own mint site — trivially
    // true today (`portal.tick()` is `gathered_tick` by construction, immediately above), and a
    // regression check against a future refactor that starts threading a `ValidatedPortal`
    // across the boundary between the snapshot `run` gathered and this write.
    debug_assert_eq!(
        portal.tick(),
        gathered_tick,
        "a ValidatedPortal handed to this command must describe the tick it gathered"
    );
    let tick = portal::TickContext::new(portal, None, &[], &[], clock::now());
    let effects = Effects {
        mux: ports.mux.as_ref() as &dyn Mux,
        processes: ports.processes.as_ref(),
        adapters: &ports.adapters,
        store,
        config,
        portal: tick.portal,
        portal_disqualified: tick.portal_disqualified,
        own_pane: tick.own_pane,
        panes: tick.panes,
        occupants: tick.occupants,
        now: tick.now,
        words: config.words(),
        // A one-shot command has no terminal of its own that lives on in a WezTerm pane, and no
        // pane listing to tell windows apart (`ADR-0036`).
        window_raise: WindowRaise::Unavailable,
        // Never called: the one-shot plans no removal. Constructing them only stores `git`.
        worktree_remover: &agentlemancer_system::worktree_remove::GitWorktreeRemover::on_path(),
        branch_deleter: &agentlemancer_system::branch_delete::GitBranchDeleter::on_path(),
        removal_reader: &agentlemancer_system::worktree_probe::WorktreeProbe::for_process(),
    };

    let batch = execute_all(&effects, action, commands);
    let failures: Vec<String> = batch
        .failures()
        .map(|outcome| match outcome {
            // `Batch::failures` already filters to `Failed` alone (its own exhaustive match);
            // this one is written exhaustively too rather than trusted, so a future outcome
            // that starts passing that filter renders in the same prose the sidebar would show
            // it, never a `Debug` spelling a user was never meant to read.
            ActionOutcome::Failed { action, detail } => format!("{action}: {detail}"),
            ActionOutcome::Refused(refusal) => refusal.reason.full_in(words),
            ActionOutcome::Unavailable { action, reason } => format!("{action}: {reason}"),
            ActionOutcome::Done { summary } => summary.full.clone(),
        })
        .collect();
    failures.into_iter().next().map_or(Ok(()), Err)
}
