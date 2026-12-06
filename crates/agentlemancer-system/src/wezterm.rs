//! Production `Mux`: `wezterm cli` shell-outs, with the JSON parsed at the edge.
//!
//! What varies behind the `Mux` port is *how we talk to* `WezTerm` (ADR-0001); this module is
//! the "shell out to the `wezterm` binary" answer. It never links `WezTerm`, never reads its
//! config, and never touches an observed pane's processes — it asks the mux and parses what
//! the mux says.
//!
//! Parse, Don't Validate at exactly one place: `parse_pane_list` turns the JSON array into
//! `PaneObservation`s and strips the pane `cwd` from its `file://` URL to a `PathBuf` here,
//! so no downstream code can re-encounter the URL form. Unknown JSON fields are ignored by
//! construction — `wezterm` adds fields between versions and an added field is not a failure
//! (Hyrum's Law).
//!
//! Honesty rules the parser follows, in one place so they cannot drift apart:
//!
//! - A pane with no `cwd` — `null`, absent, or `""`, which is how `wezterm cli list` spells every
//!   pane whose working directory `WezTerm` does not know (a configuration-error pane, a pane held
//!   after its process exited) — yields `cwd: None`. That is the pane joining no Crypt, which is
//!   the honest outcome; it is never a guessed path. The host a `file://` cwd names is not
//!   checked (`pane_cwd`'s doc).
//! - A pane with no tty — `null` or `""` — yields `tty: None`. Its processes are unknowable,
//!   which downstream derives as `Unknown`, never `Dead`.
//! - Anything else unrecognized is `MuxError::Unparseable` for the *whole* call, naming the
//!   entry, what was expected and what was found. There is deliberately no "skip the bad
//!   entry" path: a partial pane list is indistinguishable from panes having closed, and
//!   that difference is the one the prime directive is about. A failed list keeps the
//!   previous card list on screen with a degradation notice (`docs/acceptance/detection.feature`).

use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use agentlemancer_core::domain::{PaneId, Placement, TabId, VerifiedPane, WindowId};
use agentlemancer_core::ports::{
    DEFAULT_WORKSPACE, DrawLimit, FocusReading, LayoutAt, LayoutProgram, LayoutSpawn, Mux,
    MuxError, OwnPane, PaneObservation, PortalArrival, PortalArrived, SHADOWREALM_WORKSPACE,
    ShadowrealmRelease, SpawnEnvironment, SpawnProgram, SpawnSpec, SplitDirection, TtyName, Zoom,
};
use serde_json::{Map, Value};

use crate::{
    briefly, find_on_path, is_executable_file, login_shell, reported_argv, run_with_timeout,
};

/// The binary name looked for on `PATH`, and the argv-0 of every invocation.
pub const WEZTERM_BIN: &str = "wezterm";

/// The environment variable `WezTerm` sets in every pane it spawns, naming the directory its
/// own binaries live in.
///
/// The second place `on_path` looks, and on macOS usually the only one that answers:
/// `WezTerm.app` is not on a login shell's `PATH` by default, but agentlemancer runs *inside* a
/// `WezTerm` pane, so this variable is set for it.
pub const EXECUTABLE_DIR_VAR: &str = "WEZTERM_EXECUTABLE_DIR";

/// The environment variable `WezTerm` sets in every pane it spawns, naming that pane's own id.
///
/// Read by `WeztermCli::resolve_own_window` to find the necromancer's *own* pane — and from
/// there its window — before a `Placement::NewTab` move, because `move-pane-to-new-tab` resolves
/// its destination window from the pane being moved when `--window-id` is omitted, not from the
/// invoking client's own pane. Read the same way by `WeztermCli::resolve_split_right_anchor`,
/// which needs the necromancer's own **tab** (not window: a window commonly holds several tabs)
/// to find the rightmost pane in it — an explicit `Placement::SplitRight` anchor, resolved fresh,
/// in place of the unresolved `$WEZTERM_PANE` default that let repeated splits overlap
/// (ADR-0004, amended 2026-08 a second time). Since
/// agentlemancer's own process runs inside a `WezTerm` pane exactly like any agent it observes, this
/// variable names *that* pane, not the one being moved.
pub const WEZTERM_PANE_VAR: &str = "WEZTERM_PANE";

/// The bound on every `wezterm cli` call, in milliseconds — the value reported in
/// `MuxError::Timeout`.
///
/// A poll tick must not wedge because the mux hung, and a hung mux is retriable: the next
/// tick asks again (Blast Radius).
pub const CALL_TIMEOUT_MILLIS: u64 = 2_000;

/// The flag [`cli_argv`] writes into every invocation, immediately after `cli` — ADR-0009's
/// second decision, made structural: no code path in this module may spell an invocation that
/// lacks it.
///
/// Without it, `wezterm cli` against a dead socket **auto-spawns `wezterm-mux-server
/// --daemonize`** — its own documented default. agentlemancer is an external observer (ADR-0001) that
/// "killing affects nothing"; a poll tick that starts a server has stopped being an observer. The
/// failure this replaces is honest: a dead socket becomes a fast `MuxError::CommandFailed`
/// instead of a ~4.8 second hang plus a daemon nobody asked for.
const NO_AUTO_START_FLAG: &str = "--no-auto-start";

/// An argv this module is permitted to hand to [`WeztermCli::run`] — one built by [`cli_argv`],
/// and therefore carrying [`NO_AUTO_START_FLAG`] in the position `wezterm cli` accepts it,
/// structurally rather than by convention (ADR-0009: "Parse, Don't Validate applied to a command
/// line").
///
/// The single field is private and [`cli_argv`] is the only constructor: there is no way, in this
/// crate, to spell an invocation missing the flag. `WeztermCli::run` accepts only this type,
/// never a bare `&[OsString]` — the ten argv builders below (`list_argv`, `spawn_argv`, …) each
/// call [`cli_argv`] rather than assembling their own vector, so a new one written tomorrow cannot
/// omit it either.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CliArgv(Vec<OsString>);

impl CliArgv {
    /// The argv exactly as `wezterm` will see it — for [`WeztermCli::run`]'s `Command::args`, and
    /// for `reported_argv` to render into an error.
    fn as_slice(&self) -> &[OsString] {
        &self.0
    }
}

/// The one constructor for a `wezterm cli` invocation (ADR-0009). `subcommand` and `args` go in;
/// `["cli", "--no-auto-start", subcommand, args…]` comes out. Every argv builder in this module
/// calls this rather than assembling its own vector, which is what makes the flag's position —
/// immediately after `cli`, ahead of the subcommand — correct by construction rather than by
/// sixteen repetitions agreeing with each other.
fn cli_argv(subcommand: &str, args: impl IntoIterator<Item = OsString>) -> CliArgv {
    let mut built = vec![
        OsString::from("cli"),
        OsString::from(NO_AUTO_START_FLAG),
        OsString::from(subcommand),
    ];
    built.extend(args);
    CliArgv(built)
}

/// No runnable `wezterm` binary could be found.
///
/// Its own error type rather than a `MuxError`: this is a *construction* failure with no
/// invocation behind it yet, and the caller's remedy is installing `WezTerm` or launching
/// agentlemancer from a `WezTerm` pane — not retrying a call. Every candidate that was tried is
/// carried, so the report says where agentlemancer looked (Errors Are Written for Agents).
#[derive(Debug, thiserror::Error)]
#[error(
    "no runnable `{WEZTERM_BIN}` found: expected an executable on PATH or in ${EXECUTABLE_DIR_VAR}, \
     found none of [{}]; install WezTerm, or start agentlemancer from a WezTerm pane so \
     ${EXECUTABLE_DIR_VAR} is set",
    .searched.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ")
)]
pub struct WeztermNotFound {
    /// Every candidate path that was tried, in the order they were tried.
    pub searched: Vec<PathBuf>,
}

/// Production `Mux` adapter: shells out to `wezterm cli`.
///
/// `Send + Sync` and `&self`-only, as the port requires: one instance is shared by the poll,
/// watcher, and action paths, and it holds nothing but configuration — every call is a fresh
/// subprocess, so there is no connection to go stale and nothing to keep in sync.
#[derive(Debug, Clone)]
pub struct WeztermCli {
    bin: PathBuf,
    /// The bound on each call: [`CALL_TIMEOUT_MILLIS`], except in a test that proves the bound.
    call_timeout_millis: u64,
}

impl WeztermCli {
    /// Finds the `wezterm` binary: `PATH` first, then `$WEZTERM_EXECUTABLE_DIR`.
    ///
    /// That order is deliberate. A `wezterm` the user put on their `PATH` is the one they
    /// mean; `$WEZTERM_EXECUTABLE_DIR` is the fallback that makes agentlemancer work out of the
    /// box on macOS, where `WezTerm.app`'s binaries are not on `PATH` but the variable is set
    /// in every pane `WezTerm` spawns.
    ///
    /// # Errors
    ///
    /// `WeztermNotFound`, listing every candidate tried, when neither source yields a
    /// runnable binary. Nothing is executed to decide this beyond checking that a candidate
    /// exists and is executable.
    pub fn on_path() -> Result<Self, WeztermNotFound> {
        // `find_on_path` skips an empty `PATH` entry, never searching the current folder.
        let mut searched = match std::env::var_os("PATH") {
            Some(dirs) => match find_on_path(&dirs, Path::new(WEZTERM_BIN)) {
                Ok(found) => return Ok(Self::at(found)),
                Err(searched) => searched,
            },
            None => Vec::new(),
        };

        if let Some(dir) = std::env::var_os(EXECUTABLE_DIR_VAR) {
            let candidate = PathBuf::from(dir).join(WEZTERM_BIN);
            if is_executable_file(&candidate) {
                return Ok(Self::at(candidate));
            }
            searched.push(candidate);
        }

        Err(WeztermNotFound { searched })
    }

    /// Uses exactly this binary, with no search.
    ///
    /// The injection point for a test or for a user whose `WezTerm` lives somewhere neither
    /// `PATH` nor `$WEZTERM_EXECUTABLE_DIR` mentions. Infallible on purpose: whether the path
    /// runs is discovered when it is used, and reported as `MuxError::Unavailable` with the
    /// underlying OS failure, rather than being pre-checked here into a staler answer.
    #[must_use]
    pub fn at(bin: PathBuf) -> Self {
        Self {
            bin,
            call_timeout_millis: CALL_TIMEOUT_MILLIS,
        }
    }

    /// Test-only: this adapter with a call bound of `millis` instead of [`CALL_TIMEOUT_MILLIS`],
    /// so a test of the bound waits out milliseconds rather than the production two seconds.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_call_timeout_millis(self, millis: u64) -> Self {
        Self {
            call_timeout_millis: millis,
            ..self
        }
    }

    /// Test-only: the binary this adapter invokes.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn bin(&self) -> &Path {
        &self.bin
    }

    /// Runs `wezterm <argv>` to completion under `CALL_TIMEOUT_MILLIS` and returns its stdout.
    ///
    /// The one impure function in this module besides `resolve_own_window`: everything else
    /// here is a pure argv builder or a pure parser.
    ///
    /// **Amended 2026-08 (ADR-0004).** This used to say "read-only with respect to the
    /// observed" with no exception. `move_pane` is now that exception: on the user's explicit
    /// Call command it moves a pane — a window-manager operation on `WezTerm`'s own state — to
    /// the necromancer's window. It still never signals or writes to the *process* inside the
    /// pane, and the agent is never told; every other call this method makes (`list_panes`,
    /// `spawn`, `activate`) remains exactly what it asks for and nothing else.
    ///
    /// # Errors
    ///
    /// `MuxError::Unavailable` when the binary could not be executed, `Timeout` when the bound
    /// was exceeded, `CommandFailed` with stderr verbatim on a non-zero exit, and
    /// `Unparseable` when stdout is not UTF-8 (which no `wezterm cli` subcommand produces —
    /// but a wrong binary on `PATH` would).
    ///
    /// Takes only a [`CliArgv`] — never a bare `&[OsString]` — which is ADR-0009's
    /// `--no-auto-start` guarantee made structural: there is no argv this method can be handed
    /// that was not built by [`cli_argv`].
    fn run(&self, argv: &CliArgv) -> Result<String, MuxError> {
        self.run_with_environment(argv, None)
    }

    /// [`Self::run`] with an explicit environment: the `wezterm cli` process gets exactly
    /// `environment` and nothing else, which is how a Hosted command's pane receives its
    /// per-process environment (a spawned pane inherits its client's, measured on 20261108;
    /// nothing is passed in argv or set on the mux). `None` runs with the inherited one.
    fn run_with_environment(
        &self,
        argv: &CliArgv,
        environment: Option<&SpawnEnvironment>,
    ) -> Result<String, MuxError> {
        let argv = argv.as_slice();
        let mut command = Command::new(&self.bin);
        command.args(argv);
        if let Some(environment) = environment {
            command.env_clear();
            command.envs(environment.vars().iter().map(|(name, value)| (name, value)));
        }
        let outcome = run_with_timeout(
            &mut command,
            Duration::from_millis(self.call_timeout_millis),
        )
        .map_err(|source| MuxError::Unavailable {
            bin: self.bin.clone(),
            source,
        })?;
        let Some(output) = outcome else {
            return Err(MuxError::Timeout {
                argv: reported_argv(argv),
                after_millis: self.call_timeout_millis,
            });
        };

        if !output.status.success() {
            return Err(MuxError::CommandFailed {
                argv: reported_argv(argv),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            });
        }

        String::from_utf8(output.stdout).map_err(|error| MuxError::Unparseable {
            argv: reported_argv(argv),
            expected: "UTF-8 output".to_owned(),
            found: format!("{error}"),
        })
    }
}

impl Mux for WeztermCli {
    fn list_panes(&self) -> Result<Vec<PaneObservation>, MuxError> {
        let argv = list_argv();
        let stdout = self.run(&argv)?;
        parse_pane_list(&stdout, &reported_argv(argv.as_slice()))
    }

    /// One `wezterm cli list --format json`, read twice: as observations and — only when the
    /// process knows its own pane — as geometry for `draw_limit_among`. The geometry parse is
    /// as strict as the observation parse, so a document one of them refuses fails the whole
    /// call rather than delivering panes without the limit they were listed with.
    fn list_panes_with_draw_limit(
        &self,
        own: Option<PaneId>,
    ) -> Result<(Vec<PaneObservation>, Option<DrawLimit>), MuxError> {
        let argv = list_argv();
        let stdout = self.run(&argv)?;
        let reported = reported_argv(argv.as_slice());
        let panes = parse_pane_list(&stdout, &reported)?;
        let limit = match own {
            Some(own) => draw_limit_among(own, &parse_pane_geometry_list(&stdout, &reported)?),
            None => None,
        };
        Ok((panes, limit))
    }

    fn spawn(&self, spec: &SpawnSpec) -> Result<PaneId, MuxError> {
        // Exhaustive, no `_` arm: a new placement must decide here whether it needs an anchor
        // pane resolved first, same as `move_pane`.
        //
        // `SplitRight` alone needs it (`resolve_split_right_anchor`'s doc explains why: the
        // fixed, unresolved `$WEZTERM_PANE` anchor `split_right_spawn_argv`'s predecessor relied
        // on is what made the third and every later such arrival overlap — verified in
        // `crates/agentlemancer-e2e/tests/investigate_overlay.rs`). `NewTab` and `NewWindow` are left
        // exactly as `spawn_argv`'s own doc already explains: `wezterm cli spawn` without an
        // explicit destination already defaults to the window holding the invoking client's own
        // `$WEZTERM_PANE` — correct for a *spawn*, since there is no already-placed pane whose
        // geometry a fixed anchor could ever collide with.
        let argv = match spec.placement {
            Placement::SplitRight => {
                let anchor = self.resolve_split_right_anchor()?;
                split_right_spawn_argv(spec, anchor)?
            }
            Placement::NewTab => spawn_argv(spec, DirectSpawn::NewTab)?,
            Placement::NewWindow => spawn_argv(spec, DirectSpawn::NewWindow)?,
            // **The geometry half of a cast, and only that half** (`ADR-0017`). The arrival
            // lands in the named pane's own region — the same split `SplitRight` performs, with
            // the target as the anchor instead of the rightmost pane — and **nobody is
            // banished**, because banishing is the rotation's own step and this is not the
            // rotation. `agentlemancer::execute` never routes a cast here: `AtPane` always goes
            // through `spawn_into_portal`, which is where the one-outcome invariant lives. This
            // arm is what makes the match total, and what a caller wanting the split without the
            // displacement would get.
            Placement::AtPane(target) => split_right_spawn_argv(spec, target)?,
        };
        let stdout = self.run(&argv)?;
        let spawned = parse_spawned_pane(&stdout, &reported_argv(argv.as_slice()))?;
        // **The process is already running** (`ADR-0017`, B7): a bare `?` here reported a
        // plain failure, so the caller minted no `SpawnReceipt` for a Session that had really
        // started — and `PlanFacts::just_spawned` never armed, leaving the very next keystroke
        // free to resume it a second time. The named variant carries the pane the receipt needs.
        self.follow(spawned, spec.placement)
            .map_err(|error| MuxError::ArrivedButNotActivated {
                newcomer: spawned.as_u64(),
                reason: error.to_string(),
            })?;
        Ok(spawned)
    }

    fn activate(&self, pane: &VerifiedPane) -> Result<(), MuxError> {
        let argv = activate_argv(pane.pane());
        self.run(&argv)?;
        Ok(())
    }

    fn spawn_layout(&self, request: &LayoutSpawn) -> Result<PaneId, MuxError> {
        let argv = layout_spawn_argv(request)?;
        let environment = match &request.program {
            LayoutProgram::Agent(_) => None,
            LayoutProgram::Hosted(hosted) => Some(&hosted.environment),
        };
        let stdout = self.run_with_environment(&argv, environment)?;
        parse_spawned_pane(&stdout, &reported_argv(argv.as_slice()))
    }

    fn activate_spawned(&self, pane: PaneId) -> Result<(), MuxError> {
        self.activate_pane(pane)
    }

    fn set_tab_title(
        &self,
        pane: PaneId,
        title: &agentlemancer_core::domain::InertText,
    ) -> Result<(), MuxError> {
        self.run(&set_tab_title_argv(pane, title.as_str()))?;
        Ok(())
    }

    fn set_zoom(&self, pane: &OwnPane, zoom: Zoom) -> Result<(), MuxError> {
        let argv = zoom_pane_argv(pane.pane(), zoom);
        self.run(&argv)?;
        Ok(())
    }

    fn move_pane(&self, pane: &VerifiedPane, placement: Placement) -> Result<(), MuxError> {
        // Exhaustive, no `_` arm: a new placement must decide here whether it needs an anchor
        // pane or the necromancer's own window resolved first.
        //
        // `NewTab` needs its own window. `move-pane-to-new-tab` resolves its destination window
        // from the pane being *moved* when `--window-id` is omitted — verified against wezterm's
        // own source — so a bare `--pane-id` lands the pane in a new tab of the *agent's*
        // window, never the necromancer's (the bug `resolve_own_window` exists to make
        // impossible, ADR-0004 amended 2026-08).
        //
        // `SplitRight` needs an explicit anchor pane, resolved fresh every call — see
        // `resolve_split_right_anchor`'s doc: the alternative, an unresolved `$WEZTERM_PANE`
        // anchor (this branch's own shape before this fix), makes the third and every later such
        // arrival land overlapping an existing pane, reproduced in
        // `crates/agentlemancer-e2e/tests/investigate_overlay.rs`.
        //
        // `NewWindow` alone needs neither: `--new-window` is window-agnostic, since there is no
        // existing window for wezterm to guess wrong.
        let argv = match placement {
            Placement::SplitRight => {
                let panes = self.geometry()?;
                let anchor = resolve_split_right_anchor_among(
                    parse_own_pane_var(std::env::var(WEZTERM_PANE_VAR).ok().as_deref())?,
                    &panes,
                )?;
                move_pane_split_right_argv(&GuardedMove::check(
                    pane.pane(),
                    anchor,
                    &panes,
                    "the pane is already beside the necromancer; Jump to it instead",
                )?)
            }
            Placement::NewWindow => move_pane_new_window_argv(pane.pane()),
            Placement::NewTab => {
                let window = self.resolve_own_window()?;
                move_pane_to_new_tab_argv(pane.pane(), window)
            }
            // The geometry half of a cast — see `spawn`'s own `AtPane` arm. Guarded like every
            // other `--move-pane-id`, because a move within one tab orphans the pane
            // (`ADR-0005`, "the orphan"), and a cast at a pane in the mover's own tab is exactly
            // the shape a user can produce by hand.
            Placement::AtPane(target) => {
                let panes = self.geometry()?;
                move_pane_split_right_argv(&GuardedMove::check(
                    pane.pane(),
                    target,
                    &panes,
                    "it is already in that pane's own tab; Jump to it instead",
                )?)
            }
        };
        // The new pane/tab id these subcommands print is deliberately discarded: Call moves a
        // pane that already has a Card, so there is nothing to learn from the mux that the next
        // tick's `list_panes` does not re-observe honestly.
        self.run(&argv)?;
        // **The pane has already moved** (`ADR-0017`, D3): a bare `?` here reported a flat
        // failure for a Call that really happened, and — for a cast — one whose occupant had
        // already been Banished. The named variant is what lets the caller say what did happen
        // and stop the arming from inviting a second cast of a Session that already moved.
        self.follow(pane.pane(), placement)
            .map_err(|error| MuxError::ArrivedButNotActivated {
                newcomer: pane.pane().as_u64(),
                reason: error.to_string(),
            })?;
        Ok(())
    }

    fn spawn_into_portal(
        &self,
        spec: &SpawnSpec,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        self.rotate_portal(Incoming::Spawn(spec), arrival)
    }

    fn move_pane_into_portal(
        &self,
        pane: &VerifiedPane,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        self.rotate_portal(Incoming::Move(pane.pane()), arrival)
    }

    fn read_screen(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        // One `wezterm cli get-text`, and nothing around it: no listing to re-resolve the pane
        // against (the caller already holds this tick's `VerifiedPane`), no retry, no follow-up.
        // The whole cost of this channel is meant to be visible here — one process, once
        // (`ADR-0013`).
        self.run(&get_text_argv(pane.pane()))
    }

    fn read_preview(&self, pane: &VerifiedPane) -> Result<String, MuxError> {
        // One `wezterm cli get-text --start-line 0`, and nothing around it — the cockpit
        // preview's read (`ADR-0034`), by its own argv so it is never mistaken for the engine's.
        self.run(&preview_argv(pane.pane()))
    }

    fn focus(&self) -> Result<FocusReading, MuxError> {
        // One `wezterm cli list-clients --format json`, once per tick (`ADR-0029`, Q6).
        let argv = list_clients_argv();
        let stdout = self.run(&argv)?;
        focus_reading(&argv, &stdout)
    }

    fn release_shadowrealm(&self) -> Result<ShadowrealmRelease, MuxError> {
        let panes = self.list_panes()?;
        let census = ShadowrealmCensus::of(&panes);
        if census.is_empty() {
            return Ok(ShadowrealmRelease::Empty);
        }
        self.run(&rename_workspace_argv(
            SHADOWREALM_WORKSPACE,
            DEFAULT_WORKSPACE,
        ))?;
        Ok(ShadowrealmRelease::Released {
            panes: census.panes().to_vec(),
            windows: census.windows().to_vec(),
        })
    }
}

impl WeztermCli {
    /// Resolves the necromancer's own window: reads `$WEZTERM_PANE`, then asks the mux which
    /// window that pane currently belongs to — the destination `Placement::NewTab` needs
    /// (`move_pane`'s doc explains why `NewTab` alone needs this).
    ///
    /// Resolved fresh on every call, never cached: caching would let a user dragging the
    /// necromancer's own pane between windows make a later Call land somewhere stale.
    ///
    /// # Errors
    ///
    /// `MuxError::MoveTargetUnresolved` when `$WEZTERM_PANE` is unset, is not a decimal pane id,
    /// or names a pane a fresh `list_panes` does not report — an honest refusal rather than a
    /// guess. Any error `list_panes` itself produces (`Unavailable`, `Timeout`, `CommandFailed`,
    /// `Unparseable`) propagates unchanged.
    fn resolve_own_window(&self) -> Result<WindowId, MuxError> {
        let own_pane = parse_own_pane_var(std::env::var(WEZTERM_PANE_VAR).ok().as_deref())?;
        let panes = self.list_panes()?;
        resolve_own_window_among(own_pane, &panes)
    }

    /// Resolves the anchor pane a `Placement::SplitRight` arrival splits against, fresh, on
    /// every call — the fix for the third-arrival overlap (`ADR-0004`, amended 2026-08).
    ///
    /// **The bug this replaces.** `split-pane --top-level --right` with no `--pane-id` anchors
    /// implicitly at `$WEZTERM_PANE` — the necromancer's own pane, which never moves — so every
    /// un-modified Resurrect/Call/Summon arrival split against the *same literal anchor* for
    /// agentlemancer's whole run. Reproduced deterministically (10/10) in
    /// `crates/agentlemancer-e2e/tests/investigate_overlay.rs`
    /// (`q1b_a_third_split_right_arrival_off_the_same_anchor_overlaps`): the first two such
    /// splits land clean, and the third's `left_col` intersects an earlier arrival.
    ///
    /// **Why the anchor alone does not explain it, and why `--top-level` is gone.** A live probe
    /// against a real `wezterm-mux-server`, driving `split-pane --pane-id <a fresh
    /// rightmost-pane anchor, recomputed every call> --top-level --right` repeatedly, still
    /// overlaps starting at the third call — `--top-level`'s own layout recompute
    /// mis-places a sibling's `left_col` once three or more top-level panes exist in the tab,
    /// independent of which pane was named as the anchor. The same probe with `--right` alone
    /// (no `--top-level`) against a dynamically-resolved rightmost anchor stayed clean across
    /// ten mixed spawn/move arrivals, kept every pane full-height, and degraded honestly — a
    /// `CommandFailed("No space for split!")` once the anchor pane ran out of columns to halve —
    /// rather than corrupting geometry. `split_right_spawn_argv`/`move_pane_split_right_argv`
    /// build `--right` with no `--top-level` for exactly this reason.
    ///
    /// **What "anchor" means here.** The rightmost pane — by `left_col + size.cols` — among the
    /// panes in the necromancer's own *tab*, found by resolving `$WEZTERM_PANE` fresh (like
    /// `resolve_own_window` does) and reading which tab it currently sits in rather than which
    /// window: a `WezTerm` window commonly holds several tabs, `split-pane` always splits within
    /// one tab's own pane tree, and `left_col` is meaningless compared across two different tabs
    /// (`resolve_split_right_anchor_among`'s doc has the fuller account, including the
    /// window-scoped version this replaced after `investigate_overlay.rs`'s `Q2`/`Q3` caught it
    /// picking a pane from a sibling tab). A zoomed pane is not a candidate while its tab lists
    /// any other pane: `investigate_overlay.rs`'s Q4 finding is that a zoomed pane's reported
    /// rect does not describe where it visually sits, so trusting it would pick a false
    /// "rightmost". **The one exception** (Q3 (a), `ADR-0033`): when agentlemancer's own pane is the
    /// only pane of its tab and zoomed, it is the anchor — a plain `--right` split off a zoomed
    /// pane unzooms and splits (measured in Arc 14), and a lone
    /// pane's rect is the whole tab anyway.
    ///
    /// Resolved fresh on every call, never cached, for the same reason `resolve_own_window` is:
    /// caching would let a pane closed or moved between calls make a later split target a stale
    /// anchor.
    ///
    /// # Errors
    ///
    /// Any error a fresh pane list can produce (`Unavailable`, `Timeout`, `CommandFailed`,
    /// `Unparseable`). `MuxError::MoveTargetUnresolved` when `$WEZTERM_PANE` is unset, is not a
    /// decimal pane id, or does not appear in that fresh list — the necromancer's own tab is
    /// then unknowable — or when its tab holds no eligible pane at all (every pane zoomed beside
    /// another, outside the lone zoomed own-pane exception above). Never falls back to the
    /// unresolved anchor that overlaps: an arrival that cannot resolve an anchor fails outright.
    fn resolve_split_right_anchor(&self) -> Result<PaneId, MuxError> {
        let own_pane = parse_own_pane_var(std::env::var(WEZTERM_PANE_VAR).ok().as_deref())?;
        resolve_split_right_anchor_among(own_pane, &self.geometry()?)
    }

    /// One fresh `wezterm cli list --format json`, parsed as pane geometry.
    ///
    /// Every caller in this module that must reason about *where panes are right now* goes
    /// through here — anchor resolution, the [`GuardedMove`] check, and each half of the
    /// Portal rotation — so "fresh" means the same thing everywhere and nothing reasons
    /// about pane placement from a list it did not just take.
    ///
    /// # Errors
    ///
    /// Whatever the listing itself produces: `Unavailable`, `Timeout`, `CommandFailed`, or
    /// `Unparseable`.
    fn geometry(&self) -> Result<Vec<PaneGeometry>, MuxError> {
        let argv = list_argv();
        let stdout = self.run(&argv)?;
        parse_pane_geometry_list(&stdout, &reported_argv(argv.as_slice()))
    }

    /// Activates the destination of an explicit "send it somewhere" — `NewTab` and `NewWindow`
    /// only — so the user lands with the pane they just sent (`ADR-0005`, "the follow-on-send
    /// ruling").
    ///
    /// `SplitRight` follows nothing: it lands in the tab the user is already looking at, and
    /// `split-pane` already leaves the arriving pane active there (`portal_pane_mechanics.rs` Q3a).
    ///
    /// A new tab needs no `activate-tab` either (ADR-0057): the one `activate-pane` below is the whole
    /// follow. It is the same call the rotation path's own Step 3 makes, for the same reason.
    ///
    /// Raising another OS window is best-effort (`wezterm#3542`), the same documented limitation Jump carries; the
    /// call is made and its failure surfaced rather than skipped.
    ///
    /// # Errors
    ///
    /// Whatever the activation produces.
    fn follow(&self, pane: PaneId, placement: Placement) -> Result<(), MuxError> {
        // Exhaustive, no `_` arm: a new placement must decide whether the user is meant to land
        // with the pane, rather than inheriting whichever answer was written first.
        match placement {
            Placement::SplitRight => Ok(()),
            // **Focus follows the cast** (`ADR-0017`): a cast is a destination the user pointed
            // at, so leaving them looking at the sidebar afterwards would be answering a gesture
            // with half an answer.
            Placement::AtPane(_) | Placement::NewWindow | Placement::NewTab => {
                self.activate_pane(pane)
            }
        }
    }

    /// `wezterm cli activate-pane --pane-id <pane>` on a pane id this same call just placed — the one activation of a
    /// Spell's Final focus and of a new-tab follow (ADR-0057). There is no `activate-tab` before it: with a
    /// GUI client attached the pair did not hold the focus (`WezTerm` #4390, #4693; F-1 measured 0 of 20
    /// holds). No sleep before it, nothing retried after it.
    ///
    /// Takes a bare [`PaneId`] rather than a `VerifiedPane` deliberately, and the distinction is
    /// narrow: the id came from the mux moments ago in *this* call, not from a remembered
    /// observation, so the typestate has nothing to protect here. Everything reached from an
    /// `Intent` still goes through [`Mux::activate`] and its `VerifiedPane`.
    fn activate_pane(&self, pane: PaneId) -> Result<(), MuxError> {
        self.run(&activate_argv(pane))?;
        Ok(())
    }

    /// One whole Portal rotation: the newcomer takes the Portal pane's region, and the pane
    /// that was there is banished to the Shadowrealm — the choreography `ADR-0005` fixes and
    /// `crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs` verified.
    ///
    /// The order is load-bearing and is the spike's central finding (Q1a, Q1c, and Q1d's
    /// negative result): **split first, move the old occupant away second.** Entered that way the
    /// newcomer inherits the departing pane's whole frame — same `left_col`, same width — with
    /// nothing stored and nothing reproduced. The reverse order leaves the sidebar owning the
    /// tab and needs a remembered `--cells` to undo, which is a geometry agentlemancer would then be
    /// claiming rather than observing.
    ///
    /// Every `--move-pane-id` step is a [`GuardedMove`], checked against a list taken after the
    /// previous step: `WezTerm` does not merely refuse a move within one tab, it *orphans* the
    /// pane (Q5b), and an orphaned pane is a live agent the sidebar can no longer see.
    ///
    /// Nothing on the parking half activates anything (Q3c's blind spot): the user asked for the
    /// Portal, not for the Shadowrealm, and the tab they are looking at must not change underneath
    /// them. The arrival half activates the newcomer, which is what they asked for.
    ///
    /// # Errors
    ///
    /// See [`Mux::spawn_into_portal`]. Nothing is attempted at all until `arrival.portal` has been
    /// found in a fresh list, so every error out of Step 1 below (inclusive) is the honest
    /// "nothing happened" case. Every error out of Step 2 is, by construction, a
    /// [`MuxError::BanishFailedAfterArrival`] instead: Step 1 has already landed the newcomer by
    /// then, so nothing past that point may be spelled as [`MuxError::MoveTargetUnresolved`]
    /// again, on pain of a caller double-spawning the newcomer.
    fn rotate_portal(
        &self,
        incoming: Incoming<'_>,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError> {
        let before = self.geometry()?;
        let portal = before
            .iter()
            .find(|observed| observed.pane == arrival.portal)
            .ok_or_else(|| MuxError::MoveTargetUnresolved {
                expected: format!(
                    "the designated Portal pane {} among the panes `wezterm cli list` \
                     reported",
                    arrival.portal.as_u64()
                ),
                found: format!("{} panes, none with that id", before.len()),
            })?
            .pane;

        // Step 1 — the newcomer splits into the Portal's own region. Nothing below this point may
        // report `MoveTargetUnresolved`: the arrival has landed the moment this step returns
        // `Ok`, so every later failure is `BanishFailedAfterArrival` instead (see the `# Errors`
        // note above and `MuxError::BanishFailedAfterArrival`'s own docs).
        let newcomer = match incoming {
            Incoming::Spawn(spec) => {
                let argv = split_right_spawn_argv(spec, portal)?;
                let stdout = self.run(&argv)?;
                parse_spawned_pane(&stdout, &reported_argv(argv.as_slice()))?
            }
            Incoming::Move(pane) => {
                // **The remedy is the caller's own** (`ADR-0017`, B4): this choreography is
                // shared by the Portal and by a cast, and a cast user told their pane is "already
                // in the Portal's own tab" — in a session with no Portal designated at all — is
                // being answered about a mechanism they never used.
                let guarded = GuardedMove::check(
                    pane,
                    portal,
                    &before,
                    arrival.gesture.already_in_destination_tab(),
                )?;
                self.run(&move_pane_split_right_argv(&guarded))?;
                pane
            }
        };

        // A witness for the newcomer, from the same fresh listing used to place it: its own tty
        // and cwd, which is what the shell needs to tell this pane apart from a *different* pane
        // that later reuses the same id after `WezTerm` restarts (FIX 3, `PortalArrived::portal_tty`
        // / `portal_cwd`). Best-effort and never blocking the arrival: a listing failure, or the
        // newcomer's own tty/cwd being unobservable, simply witnesses `None` — exactly the same
        // honest absence `PaneObservation` already documents for any pane.
        let (portal_tty, portal_cwd) = self
            .list_panes()
            .ok()
            .and_then(|panes| {
                panes
                    .into_iter()
                    .find(|observed| observed.pane == newcomer)
                    .map(|observed| (observed.tty, observed.cwd))
            })
            .unwrap_or((None, None));

        // Step 2 — the previous occupant is banished, out of sight and still running. Any error
        // here is wrapped rather than propagated bare: `banish_to_shadowrealm` can itself raise
        // `MoveTargetUnresolved` (the occupant vanished mid-dance), and left unwrapped that would
        // be structurally indistinguishable from Step 1's "nothing happened" case — the exact
        // double-spawn hazard this type exists to make unreachable.
        let banished = self.banish_to_shadowrealm(portal).map_err(|error| {
            MuxError::BanishFailedAfterArrival {
                newcomer: newcomer.as_u64(),
                occupant: portal.as_u64(),
                reason: error.to_string(),
            }
        });

        // Step 3 — the user lands on what they asked for, regardless of whether banishing the
        // previous occupant succeeded: the newcomer is real either way, and the alternative —
        // stranding it unactivated because the *other* pane could not be moved — would strand the
        // user too.
        //
        // **The activation is attempted but its `?` comes last** (`ADR-0017`, B7). Written as
        // `activate_pane(newcomer)?` it discarded a pending `BanishFailedAfterArrival` whenever the
        // activation also failed — turning the one error the caller must not mistake for "nothing
        // happened" into a bare failure, which is precisely the double-spawn hazard that variant
        // exists to make unreachable. The banish failure outranks it; only when the banish
        // succeeded does an activation failure get to speak, and then as its own named variant so
        // the caller still knows a process really started.
        let activated = self.activate_pane(newcomer);
        banished?;
        activated.map_err(|error| MuxError::ArrivedButNotActivated {
            newcomer: newcomer.as_u64(),
            reason: error.to_string(),
        })?;

        Ok(PortalArrived {
            portal: newcomer,
            portal_tty,
            portal_cwd,
        })
    }

    /// Sends one pane to the Shadowrealm — one fresh listing, one total decision
    /// ([`banish_destination`]), at most one moving command, plus the cosmetic tab title whose
    /// failure is deliberately ignored (`ADR-0009`'s 2026-08-10 addendum's first one-outcome
    /// invariant: "one listing, one decision, at most one moving command, never a third realm").
    ///
    /// Nothing is remembered any more: the destination is decided from this call's own listing
    /// alone, exactly like [`Self::release_shadowrealm`] decides from its own.
    ///
    /// # Errors
    ///
    /// Whatever the listing or the move produces.
    fn banish_to_shadowrealm(&self, pane: PaneId) -> Result<(), MuxError> {
        let panes = self.list_panes()?;
        match banish_destination(&panes, pane) {
            BanishDestination::AlreadyThere => Ok(()),
            BanishDestination::Join(window) => {
                self.run(&move_pane_to_new_tab_argv(pane, window))?;
                self.set_shadowrealm_title(pane);
                Ok(())
            }
            BanishDestination::Create => {
                self.run(&move_pane_new_shadowrealm_window_argv(pane))?;
                self.set_shadowrealm_title(pane);
                Ok(())
            }
        }
    }

    /// `wezterm cli set-tab-title` on a pane this call just banished — a courtesy for a user who
    /// visits the Shadowrealm, set and never read back (`ADR-0009`'s 2026-08-10 addendum, "the tab
    /// title is a cosmetic courtesy"). The Banish has already landed by the time this runs, so its
    /// failure is deliberately ignored: failing a move that succeeded over a label would be worse
    /// than an unlabelled tab.
    fn set_shadowrealm_title(&self, pane: PaneId) {
        let _ = self.run(&set_tab_title_argv(pane, SHADOWREALM_TAB_TITLE));
    }
}

/// The tab title agentlemancer sets on every pane it banishes, and the spelling a Card's badge uses
/// (CONTEXT.md "Shadowrealm").
///
/// **Written as a courtesy, never read (`ADR-0009`'s 2026-08-10 addendum).** Waves up to 24 gave
/// this title a second job — a *remembered* bridge identity, confirmed against a tab found by
/// this constant and used to re-adopt the Shadowrealm across a cleared or unreadable sidecar.
/// That whole scheme retired when the Shadowrealm became a `WezTerm` **workspace**
/// (`crates/agentlemancer-e2e/tests/workspace_hiding_mechanics.rs`'s findings): being banished is now read
/// straight off [`PaneObservation::workspace`](agentlemancer_core::ports::PaneObservation::workspace)
/// against [`SHADOWREALM_WORKSPACE`], an observation
/// made fresh every tick and never persisted. This constant is still set on every banished pane's
/// tab, purely for the eyes of a user who visits the Shadowrealm — set, and never read back by
/// agentlemancer to find or confirm anything.
pub const SHADOWREALM_TAB_TITLE: &str = "shadowrealm";

/// Everything one fresh listing says about the **Shadowrealm**: which windows are in it, and
/// which panes (`ADR-0009`'s 2026-08-10 addendum).
///
/// An observation and nothing else — built from a listing the caller has just taken, never
/// remembered, never persisted. Three callers need exactly this and must not answer it three ways:
/// a Banish deciding whether to join a hidden window or make one, `gentle shadowrealm release`
/// deciding whether anything is there to release *before* it renames anything, and `gentle doctor`
/// reporting the realm from its own tick. One scan, spelled once, so they cannot disagree about
/// what a listing said — the same discipline the retired title-adoption scan carried.
///
/// **A workspace is a many-window label, and every window in it is the Shadowrealm.** Two hidden
/// windows are not an ambiguity to resolve or report: a pane in either is banished, Rule W badges
/// it, and Rule J refuses Jump into it. The only thing [`Self::oldest_window`] decides is which one
/// the *next* Banish joins, which is tidiness rather than truth.
///
/// `pub` deliberately (PRINCIPLES.md "Modules & visibility"): two of its three callers live in the
/// binary crate, and keeping the answer pure and inspectable is what lets the one-outcome
/// invariants in `ADR-0009`'s addendum be tested without a mux.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShadowrealmCensus {
    windows: Vec<WindowId>,
    panes: Vec<PaneId>,
}

impl ShadowrealmCensus {
    /// Reads one listing. Pure and total: any entry whose `workspace` is exactly
    /// [`SHADOWREALM_WORKSPACE`] counts, matched
    /// exactly like every other wire spelling in this workspace — no trimming, no case folding.
    ///
    /// Both answers are sorted and deduplicated, so they are permutation-independent: the same
    /// listing in any order is the same census, which is what makes "the oldest window" a total
    /// decision rather than a function of how the mux happened to print its panes.
    #[must_use]
    pub fn of(panes: &[PaneObservation]) -> Self {
        let banished = || {
            panes.iter().filter(|observed| {
                observed.workspace == agentlemancer_core::ports::SHADOWREALM_WORKSPACE
            })
        };
        let mut windows: Vec<WindowId> = banished().map(|observed| observed.window).collect();
        windows.sort_unstable();
        windows.dedup();
        let mut panes: Vec<PaneId> = banished().map(|observed| observed.pane).collect();
        panes.sort_unstable();
        panes.dedup();
        Self { windows, panes }
    }

    /// Whether this listing shows nothing in the Shadowrealm at all — what
    /// `gentle shadowrealm release` must decide *before* it renames anything, because `wezterm cli
    /// rename-workspace` on a workspace that does not exist exits zero and changes nothing
    /// (`workspace_hiding_mechanics.rs`'s `Q4c`), so its exit code can never tell a release from a no-op.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.panes.is_empty()
    }

    /// The hidden windows, ascending — what a report counts.
    #[must_use]
    pub fn windows(&self) -> &[WindowId] {
        &self.windows
    }

    /// The banished panes, ascending — what a report names.
    #[must_use]
    pub fn panes(&self) -> &[PaneId] {
        &self.panes
    }

    /// The window a new Banish joins: the **lowest** `WindowId` in the realm, which is the oldest
    /// (`WezTerm` hands out window ids ascending within a mux) and therefore the one already
    /// holding whatever was banished before. `None` when the realm does not exist yet.
    ///
    /// Total and permutation-independent, which is the property that matters: the destination is
    /// the same whatever order the observations arrived in.
    #[must_use]
    pub fn oldest_window(&self) -> Option<WindowId> {
        self.windows.first().copied()
    }
}

/// Where one Banish sends its pane — the **whole** decision, taken once, from one listing
/// (`ADR-0009`'s 2026-08-10 addendum's first one-outcome invariant).
///
/// Three outcomes and no fourth: a Banish either does nothing, joins the realm that exists, or
/// makes the realm. There is deliberately no path on which it creates a window *and* joins one —
/// two `--new-window --workspace` calls make two hidden windows (`workspace_hiding_mechanics.rs`'s `Q4b`,
/// pinned as a hazard), which is what "never a third realm" is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BanishDestination {
    /// The pane is already in the Shadowrealm. **Nothing runs at all**, and the Banish succeeds:
    /// there is nothing to do and no honest failure to report.
    AlreadyThere,
    /// A hidden window exists — the pane joins it in a tab of its own:
    /// `move-pane-to-new-tab --pane-id <pane> --window-id <window>`. A tab rather than a split,
    /// because a hidden *window* can hold tabs, which is what makes `GuardedMove`'s orphan hazard
    /// (`portal_pane_mechanics.rs`'s `Q5b`) unreachable here rather than merely guarded.
    Join(WindowId),
    /// The realm does not exist — the pane makes it:
    /// `move-pane-to-new-tab --pane-id <pane> --new-window --workspace shadowrealm`. `--workspace`
    /// requires `--new-window` and cannot be combined with `--window-id`
    /// (`workspace_hiding_mechanics.rs`'s `Q1a`), so these two shapes are the only two that exist.
    Create,
}

/// Decides where a Banish sends `banishing`, from `panes` — a listing the caller has **just**
/// taken.
///
/// Pure and total, so the decision this whole feature rests on is exercised without a mux, and so
/// the impure half is exactly "take one listing, decide once, run at most one thing".
///
/// **A contradictory reading never moves a pane.** If *any* observation of `banishing` in this
/// listing says it is already in the Shadowrealm, the answer is [`BanishDestination::AlreadyThere`]
/// even when another says otherwise: doing nothing to a pane the world disagrees about is the
/// do-no-harm direction, and the next tick's listing is a second chance. The same contradiction
/// discipline `core::reconcile`'s own pane indexes apply, biased the way this call's blast radius
/// requires.
#[must_use]
pub fn banish_destination(panes: &[PaneObservation], banishing: PaneId) -> BanishDestination {
    let already = panes.iter().any(|observed| {
        observed.pane == banishing
            && observed.workspace == agentlemancer_core::ports::SHADOWREALM_WORKSPACE
    });
    if already {
        return BanishDestination::AlreadyThere;
    }
    // Exhaustive, no `_` arm: a realm that exists is joined, one that does not is made.
    match ShadowrealmCensus::of(panes).oldest_window() {
        Some(window) => BanishDestination::Join(window),
        None => BanishDestination::Create,
    }
}

/// Which kind of pane is arriving in the Portal: one to start, or one to move.
///
/// The two halves of `rotate_portal` differ in exactly one step, and this is that step named —
/// rather than two near-identical functions that would drift about the order of the other two.
#[derive(Debug, Clone, Copy)]
enum Incoming<'a> {
    /// Resurrect or Summon: start this command line in the Portal.
    Spawn(&'a SpawnSpec),
    /// Call: move this already-running pane into the Portal.
    Move(PaneId),
}

/// A `split-pane --move-pane-id` proven, against a fresh pane list, **not** to be a move within
/// one tab — the only shape of that invocation this module can build.
///
/// The hazard is verified, not theoretical (`crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs`,
/// `Q5b`): asking `WezTerm` to move a pane beside a pane that is already its tab-mate exits
/// non-zero *and tears the source pane out of its tab anyway*. It keeps running and stays
/// addressable, but it disappears from `wezterm cli list` — a live agent the sidebar can no
/// longer see, and therefore can no longer tell the truth about.
///
/// Measured on `WezTerm` `20240203-110809-5046fc22`; nightly `20260810-043511-e723cf50` performs
/// that move cleanly instead (`docs/wezterm-notes.md`, field report 2026-08-11). **The guard stays**:
/// nothing here can know which build is answering `wezterm cli`, the orphaning builds are still in
/// use, and the cost of the guard on a build that does not need it is one pane listing.
///
/// Made structural rather than careful, exactly like [`DirectSpawn`] and like `VerifiedPane` one
/// layer up: the fields are private, [`Self::check`] is the only constructor, and
/// [`move_pane_split_right_argv`] takes nothing else. There is no way to spell the unguarded
/// invocation in this crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GuardedMove {
    /// The pane being relocated.
    moved: PaneId,
    /// The pane it will be split against — the destination.
    anchor: PaneId,
}

impl GuardedMove {
    /// Checks one relocation against `panes`, a listing the caller has **just** taken.
    ///
    /// `remedy` is the caller's own words for what the user should do when the move is refused,
    /// carried into the error so the message names an action rather than only a hazard (Errors
    /// Are Written for Agents).
    ///
    /// # Errors
    ///
    /// `MuxError::MoveTargetUnresolved` when either pane is missing from `panes` — a move whose
    /// endpoints cannot both be located is not one to attempt. `MuxError::MoveWithinOneTab` when
    /// they share a tab, `moved == anchor` included.
    fn check(
        moved: PaneId,
        anchor: PaneId,
        panes: &[PaneGeometry],
        remedy: &str,
    ) -> Result<Self, MuxError> {
        let tab_of = |wanted: PaneId| {
            panes
                .iter()
                .find(|observed| observed.pane == wanted)
                .map(|observed| observed.tab)
                .ok_or_else(|| MuxError::MoveTargetUnresolved {
                    expected: format!(
                        "pane {} among the panes `wezterm cli list` reported, before moving it",
                        wanted.as_u64()
                    ),
                    found: format!("{} panes, none with that id", panes.len()),
                })
        };
        let moved_tab = tab_of(moved)?;
        let anchor_tab = tab_of(anchor)?;
        if moved_tab == anchor_tab {
            return Err(MuxError::MoveWithinOneTab {
                pane: moved.as_u64(),
                tab: moved_tab.as_u64(),
                remedy: remedy.to_owned(),
            });
        }
        Ok(Self { moved, anchor })
    }
}

/// `wezterm cli set-tab-title --pane-id <pane> <title>` — names the tab a pane sits in.
///
/// Addressed by pane rather than by tab because the tab id is not known until after the move
/// that created it, and a title that belongs to the tab survives it gaining further occupants
/// (`portal_pane_mechanics.rs` Q2a).
pub(crate) fn set_tab_title_argv(pane: PaneId, title: &str) -> CliArgv {
    cli_argv(
        "set-tab-title",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from(title),
        ],
    )
}

/// `wezterm cli list --format json` — the whole-mux snapshot.
///
/// `OsString` rather than `String` for uniformity with `spawn_argv`, which must carry a
/// `PathBuf` that may not be valid UTF-8.
pub(crate) fn list_argv() -> CliArgv {
    cli_argv("list", [OsString::from("--format"), OsString::from("json")])
}

/// The two [`Placement`]s whose spawn invocation needs no anchor pane resolved beforehand —
/// `SplitRight`'s ([`split_right_spawn_argv`]) is the one that does; see `WeztermCli::spawn`'s
/// match for why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DirectSpawn {
    /// [`Placement::NewTab`].
    NewTab,
    /// [`Placement::NewWindow`].
    NewWindow,
}

/// The invocation that starts a new pane for `direct`'s placement — two of Summon/Resurrect's
/// three placements. `SplitRight`'s invocation is [`split_right_spawn_argv`] instead; see
/// [`DirectSpawn`]'s doc for why it is split out.
///
/// | [`DirectSpawn`] | Invocation |
/// |---|---|
/// | `NewTab` | `cli spawn --cwd <cwd> -- <login shell…>` |
/// | `NewWindow` | `cli spawn --new-window --cwd <cwd> -- <login shell…>` |
///
/// Neither row resolves anything first: `wezterm cli spawn` without an explicit destination
/// already defaults to the window holding the invoking client's own `$WEZTERM_PANE` — the
/// necromancer's — which is correct for a *spawn*, since there is no already-placed pane whose
/// geometry a fixed anchor could ever collide with (that collision is `SplitRight`'s problem
/// alone, see `split_right_spawn_argv`).
///
/// **What follows the `--` is the login shell, not the agent** (`ADR-0010`,
/// [`crate::login_shell`]): `/bin/zsh -l -i -c "exec '<harness>' '<arg>'…"`, because `wezterm`
/// resolves a bare harness name against the *mux server's* `PATH`, which a Dock-launched
/// `WezTerm` inherits bare from launchd. `exec` means the shell is replaced, so `ps` — and every
/// attribution built on it — sees exactly the argv it saw before this wrapper existed.
///
/// The `--` is load-bearing all the same: it stops the composed command string from being read
/// as `wezterm cli` flags. The cwd goes in as one `OsString` argument, never through the shell
/// and never through the lossy `Path::display`, so a folder with a space, a quote, or non-UTF-8
/// bytes lands exactly as recorded — it is not one of the words the shell command interpolates.
///
/// Both rows print the new pane's decimal id on stdout, which is what [`parse_spawned_pane`]
/// reads.
///
/// # Errors
///
/// [`MuxError::ArgvUnquotable`] when the adapter's argv holds a NUL, which cannot be given to the
/// login shell — nothing has been spawned, and nothing will be. A single quote is escaped.
pub(crate) fn spawn_argv(spec: &SpawnSpec, direct: DirectSpawn) -> Result<CliArgv, MuxError> {
    // Exhaustive, no `_` arm: see `DirectSpawn`'s doc.
    let mut args: Vec<OsString> = match direct {
        DirectSpawn::NewTab => Vec::new(),
        DirectSpawn::NewWindow => vec![OsString::from("--new-window")],
    };
    args.push(OsString::from("--cwd"));
    args.push(spec.cwd.clone().into_os_string());
    args.extend(program_words(spec)?);
    Ok(cli_argv("spawn", args))
}

/// The words that end both spawn invocations. For a Harness: `--`, the login shell, its flags,
/// and the one `exec …` command string ([`crate::login_shell::compose`]). For
/// [`SpawnProgram::Default`]: nothing, so `WezTerm` runs its own default program.
///
/// One function, called by both builders, so there is no way to spell an agent-harness spawn in
/// this module that reaches the argv directly and skips the wrapper (`ADR-0010`) — the same
/// structural discipline [`cli_argv`] applies to `--no-auto-start`.
///
/// # Errors
///
/// [`MuxError::ArgvUnquotable`], carrying `login_shell`'s own expectation and finding verbatim.
fn program_words(spec: &SpawnSpec) -> Result<Vec<OsString>, MuxError> {
    let argv = match &spec.program {
        SpawnProgram::Default => return Ok(Vec::new()),
        SpawnProgram::Argv(argv) => argv,
    };
    let composed = login_shell::compose(argv).map_err(|refusal| MuxError::ArgvUnquotable {
        expected: refusal.expected,
        found: refusal.found,
    })?;
    let mut words = vec![OsString::from("--")];
    words.extend(composed.to_vec().into_iter().map(OsString::from));
    Ok(words)
}

/// `wezterm cli split-pane --pane-id <anchor> --right --cwd <cwd> -- <argv…>` —
/// `Placement::SplitRight`'s spawn invocation, the mechanism behind an un-modified Summon or
/// Resurrect.
///
/// **Amended 2026-08, second time.** The 2026-08 `ADR-0004` amendment introduced this row as
/// `cli split-pane --top-level --right`, anchored implicitly at `$WEZTERM_PANE` — which never
/// moves, so every arrival split against the same literal anchor, and the third such arrival (or
/// later) landed overlapping an earlier one. `anchor` is now resolved explicitly, fresh, by
/// `WeztermCli::resolve_split_right_anchor` before this is ever called — see its doc for the
/// full finding, including *why* `--top-level` itself is gone rather than kept alongside the new
/// anchor (a live probe showed `--top-level` mis-computes a sibling's geometry once three or
/// more top-level panes exist, independent of the anchor; plain `--right` against a
/// dynamically-resolved rightmost pane did not, across ten mixed spawn/move arrivals).
///
/// The `--`, the `--cwd` handling, and the login-shell wrapper after the `--` are exactly
/// [`spawn_argv`]'s — including `ADR-0010`'s reason for the wrapper.
///
/// # Errors
///
/// [`MuxError::ArgvUnquotable`], exactly as [`spawn_argv`] raises it: nothing was spawned.
pub(crate) fn split_right_spawn_argv(
    spec: &SpawnSpec,
    anchor: PaneId,
) -> Result<CliArgv, MuxError> {
    let mut args = vec![
        OsString::from("--pane-id"),
        OsString::from(anchor.as_u64().to_string()),
        OsString::from("--right"),
    ];
    args.push(OsString::from("--cwd"));
    args.push(spec.cwd.clone().into_os_string());
    args.extend(program_words(spec)?);
    Ok(cli_argv("split-pane", args))
}

/// The invocation that opens one Spell Step's pane (`ADR-0057` slice 2):
///
/// | [`LayoutAt`] | Invocation |
/// |---|---|
/// | `NewTab` | `cli spawn --cwd <cwd> -- <words…>` |
/// | `NewWindow` | `cli spawn --new-window --cwd <cwd> -- <words…>` |
/// | `Split` | `cli split-pane --pane-id <anchor> --<right\|bottom\|left\|top> [--percent <p>] --cwd <cwd> -- <words…>` |
///
/// The anchor is explicit — never `$WEZTERM_PANE`, no `--cells`, no `--top-level`, no move.
/// `<words…>` are the login shell's: [`login_shell::compose`] for an agent's command line,
/// [`login_shell::compose_pane`] for a Hosted command.
///
/// # Errors
///
/// [`MuxError::ArgvUnquotable`] when a word holds a NUL: nothing was spawned.
pub(crate) fn layout_spawn_argv(request: &LayoutSpawn) -> Result<CliArgv, MuxError> {
    let refused = |refusal: login_shell::Unquotable| MuxError::ArgvUnquotable {
        expected: refusal.expected,
        found: refusal.found,
    };
    let composed = match &request.program {
        LayoutProgram::Agent(argv) => login_shell::compose(argv).map_err(refused)?,
        LayoutProgram::Hosted(hosted) => {
            login_shell::compose_pane(&hosted.command, hosted.then).map_err(refused)?
        }
    };
    let mut words = vec![OsString::from("--")];
    words.extend(composed.to_vec().into_iter().map(OsString::from));
    let cwd = [
        OsString::from("--cwd"),
        request.cwd.clone().into_os_string(),
    ];
    Ok(match request.at {
        LayoutAt::NewTab => cli_argv("spawn", cwd.into_iter().chain(words)),
        LayoutAt::NewWindow => cli_argv(
            "spawn",
            std::iter::once(OsString::from("--new-window"))
                .chain(cwd)
                .chain(words),
        ),
        LayoutAt::Split(split) => {
            let mut args = vec![
                OsString::from("--pane-id"),
                OsString::from(split.anchor.as_u64().to_string()),
                OsString::from(match split.direction {
                    SplitDirection::Right => "--right",
                    SplitDirection::Down => "--bottom",
                    SplitDirection::Left => "--left",
                    SplitDirection::Up => "--top",
                }),
            ];
            if let Some(percent) = split.percent {
                args.push(OsString::from("--percent"));
                args.push(OsString::from(percent.get().to_string()));
            }
            args.extend(cwd);
            args.extend(words);
            cli_argv("split-pane", args)
        }
    })
}

/// `wezterm cli move-pane-to-new-tab --pane-id <pane> --new-window` — `Placement::NewWindow`'s
/// Call invocation, the mechanism behind Call landing in a new OS window.
///
/// A **move**: the pane keeps its pty, its process, and its scrollback, and the agent inside it
/// is never signalled, restarted, or even told (ADR-0004). Needs no destination resolved first —
/// `--new-window` is window-agnostic, since there is no existing window for wezterm to guess
/// wrong.
///
/// Takes a bare `PaneId` for the same reason [`activate_argv`] does: `Mux::move_pane` accepts
/// only a `VerifiedPane` and unwraps it one level up, which keeps the builder testable while
/// leaving minting `reconcile`'s monopoly.
pub(crate) fn move_pane_new_window_argv(pane: PaneId) -> CliArgv {
    cli_argv(
        "move-pane-to-new-tab",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from("--new-window"),
        ],
    )
}

/// `wezterm cli split-pane --move-pane-id <pane> --pane-id <anchor> --right` —
/// `Placement::SplitRight`'s Call invocation, the mechanism behind an un-modified Call.
///
/// A **move**, exactly like [`move_pane_new_window_argv`]: one pty, moved, never signalled.
/// The anchor inside `guarded` is resolved by `WeztermCli::resolve_split_right_anchor`, the same
/// call `split_right_spawn_argv`'s caller makes — see that function's doc for why an explicit,
/// freshly-resolved anchor and no `--top-level` replaced the implicit-`$WEZTERM_PANE`,
/// `--top-level` shape that bug fix removed.
///
/// Takes a [`GuardedMove`] and nothing else, so the orphaning shape `portal_pane_mechanics.rs`'s Q5b
/// found — a `--move-pane-id` whose source already sits in the destination's tab — is not
/// expressible in this crate. This is also the builder both halves of a Portal rotation use,
/// which is why the guard lives on the argv rather than at one call site.
pub(crate) fn move_pane_split_right_argv(guarded: &GuardedMove) -> CliArgv {
    cli_argv(
        "split-pane",
        [
            OsString::from("--move-pane-id"),
            OsString::from(guarded.moved.as_u64().to_string()),
            OsString::from("--pane-id"),
            OsString::from(guarded.anchor.as_u64().to_string()),
            OsString::from("--right"),
        ],
    )
}

/// `wezterm cli move-pane-to-new-tab --pane-id <pane> --window-id <window>` — `Placement::NewTab`'s
/// invocation, the mechanism behind Call landing in a new tab.
///
/// `window` is **always** written, never optional: without `--window-id`, `wezterm` resolves the
/// destination window from the pane being *moved* rather than from the invoking client's own
/// pane — the bug `WeztermCli::resolve_own_window` exists to prevent by refusing to call this
/// function until the necromancer's own window is known (ADR-0004, amended 2026-08). There is
/// deliberately no code path in this module that builds `move-pane-to-new-tab --pane-id <pane>`
/// with no `--window-id` at all.
pub(crate) fn move_pane_to_new_tab_argv(pane: PaneId, window: WindowId) -> CliArgv {
    cli_argv(
        "move-pane-to-new-tab",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from("--window-id"),
            OsString::from(window.as_u64().to_string()),
        ],
    )
}

/// `wezterm cli move-pane-to-new-tab --pane-id <pane> --new-window --workspace shadowrealm` —
/// [`BanishDestination::Create`]'s invocation: the pane makes the Shadowrealm, in a hidden window
/// of its own (`ADR-0009`'s 2026-08-10 addendum, `workspace_hiding_mechanics.rs`'s `Q1a`).
///
/// `--workspace` requires `--new-window` and cannot be combined with `--window-id`, so this and
/// [`move_pane_to_new_tab_argv`] (used for [`BanishDestination::Join`]) are the only two shapes
/// this module ever builds for a Banish; the third spelling — both flags at once — does not exist
/// here to be spelled wrong.
pub(crate) fn move_pane_new_shadowrealm_window_argv(pane: PaneId) -> CliArgv {
    cli_argv(
        "move-pane-to-new-tab",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from("--new-window"),
            OsString::from("--workspace"),
            OsString::from(SHADOWREALM_WORKSPACE),
        ],
    )
}

/// `wezterm cli rename-workspace --workspace <from> <to>` — `gentle shadowrealm release`'s one
/// mechanism (`ADR-0009`'s 2026-08-10 addendum, `workspace_hiding_mechanics.rs`'s `Q4c`): merges every window
/// of `from` into `to`, with every pane untouched.
///
/// Not refused when `from` names no workspace at all — it exits zero and changes nothing, which is
/// exactly why [`WeztermCli::release_shadowrealm`] decides and reports from its own listing taken
/// *before* this call, never from this call's own `Result`.
pub(crate) fn rename_workspace_argv(from: &str, to: &str) -> CliArgv {
    cli_argv(
        "rename-workspace",
        [
            OsString::from("--workspace"),
            OsString::from(from),
            OsString::from(to),
        ],
    )
}

/// Reads `$WEZTERM_PANE`'s raw value into the pane id `WeztermCli::resolve_own_window` needs.
///
/// Pure: `raw` is `std::env::var`'s result already turned into an `Option<&str>` by the caller,
/// so this function is testable without touching the process environment.
///
/// # Errors
///
/// `MuxError::MoveTargetUnresolved` when `raw` is `None` (the variable is unset — agentlemancer is not
/// running inside a `WezTerm` pane) or does not parse as a decimal pane id.
fn parse_own_pane_var(raw: Option<&str>) -> Result<PaneId, MuxError> {
    let Some(raw) = raw else {
        return Err(MuxError::MoveTargetUnresolved {
            expected: format!(
                "${WEZTERM_PANE_VAR} naming the necromancer's own pane, so a Call landing in a \
                 new tab can be aimed at the right window"
            ),
            found: "the environment variable is not set".to_owned(),
        });
    };
    raw.trim()
        .parse::<u64>()
        .map(PaneId::new)
        .map_err(|_| MuxError::MoveTargetUnresolved {
            expected: format!("${WEZTERM_PANE_VAR} to hold a decimal pane id"),
            found: briefly(raw),
        })
}

/// Finds which window `own_pane` currently belongs to, among `panes` — a fresh
/// `list_panes` snapshot.
///
/// Pure: takes the snapshot as a slice rather than fetching it, so `WeztermCli::resolve_own_window`
/// is the only impure caller and this logic is testable without a real mux.
///
/// # Errors
///
/// `MuxError::MoveTargetUnresolved` when no entry in `panes` has `own_pane`'s id — the pane
/// `$WEZTERM_PANE` named is not one the mux currently reports, so there is nothing honest to
/// resolve to.
fn resolve_own_window_among(
    own_pane: PaneId,
    panes: &[PaneObservation],
) -> Result<WindowId, MuxError> {
    panes
        .iter()
        .find(|observed| observed.pane == own_pane)
        .map(|observed| observed.window)
        .ok_or_else(|| MuxError::MoveTargetUnresolved {
            expected: format!(
                "pane {} (from ${WEZTERM_PANE_VAR}) among the panes `wezterm cli list` reported",
                own_pane.as_u64()
            ),
            found: format!("{} panes, none with that id", panes.len()),
        })
}

/// Finds the pane `Placement::SplitRight` should anchor against, among `panes` — a fresh
/// geometry snapshot: the rightmost (by `left_col + cols`) non-zoomed pane in `own_pane`'s own
/// **tab**.
///
/// Scoped to the tab, not the window a `WindowId` would name: `split-pane` always splits within
/// one tab's own pane tree, and `left_col` is a coordinate inside that tree — comparing it across
/// two *different* tabs of the same `WezTerm` window compares two unrelated coordinate spaces.
/// (An earlier version of this function scoped by window instead, which is indistinguishable
/// from correct in a window holding exactly one tab, but silently picked a pane from a *sibling*
/// tab — with an unrelated, coincidentally larger `left_col + cols` — as soon as agentlemancer's own
/// window held more than one; caught by `crates/agentlemancer-e2e/tests/investigate_overlay.rs`'s `Q2`
/// and `Q3`, both of which run agentlemancer in a window carrying several tabs, exactly like every
/// real session.)
///
/// Pure: takes the snapshot as a slice rather than fetching it, so
/// `WeztermCli::resolve_split_right_anchor` is the only impure caller and this logic is testable
/// without a real mux. Ties (an anchor's `left_col + cols` matching another pane's exactly) are
/// broken by [`Iterator::max_by_key`]'s own rule — the *last* maximal element in `panes`' order —
/// which never arises for a geometrically sane, non-overlapping tab.
///
/// **One exception to the zoom exclusion** (Q3 (a), `ADR-0033`): when `own_pane` is the only
/// pane its tab lists and it is zoomed, it is the anchor. A plain `--right` split off a zoomed
/// pane unzooms and splits (measured in Arc 14), and the zoomed
/// rect of a lone pane is the whole tab anyway, so there is no lie for it to
/// tell — while refusing would strand every default arrival after `z` alone in a tab, or after a
/// zoomed sidebar's last neighbour left. With any other pane in the tab the zoomed one is still
/// excluded, exactly as above.
///
/// # Errors
///
/// `MuxError::MoveTargetUnresolved` when `own_pane` is not in `panes` (its tab is then
/// unknowable — same failure `resolve_own_window_among` reports, worded for this caller) or when
/// its tab holds no non-zoomed pane at all outside the lone-own-pane case (every candidate
/// excluded by zoom — either way there is nothing honest to anchor against).
fn resolve_split_right_anchor_among(
    own_pane: PaneId,
    panes: &[PaneGeometry],
) -> Result<PaneId, MuxError> {
    let own_tab = panes
        .iter()
        .find(|observed| observed.pane == own_pane)
        .map(|observed| observed.tab)
        .ok_or_else(|| MuxError::MoveTargetUnresolved {
            expected: format!(
                "pane {} (from ${WEZTERM_PANE_VAR}) among the panes `wezterm cli list` reported, \
                 to anchor a right-hand split against",
                own_pane.as_u64()
            ),
            found: format!("{} panes, none with that id", panes.len()),
        })?;

    let mut in_tab = panes.iter().filter(|observed| observed.tab == own_tab);
    if let (Some(only), None) = (in_tab.next(), in_tab.next())
        && only.pane == own_pane
        && only.is_zoomed
    {
        return Ok(own_pane);
    }

    panes
        .iter()
        .filter(|observed| observed.tab == own_tab && !observed.is_zoomed)
        .max_by_key(|observed| observed.left_col + observed.cols)
        .map(|observed| observed.pane)
        .ok_or_else(|| MuxError::MoveTargetUnresolved {
            expected: format!(
                "at least one non-zoomed pane in tab {} to anchor a right-hand split against",
                own_tab.as_u64()
            ),
            found: "none (every other pane in that tab is zoomed)".to_owned(),
        })
}

/// The invocation that reads one pane's visible text — screen corroboration's whole reach
/// (`ADR-0013`): `cli get-text --pane-id <pane>`.
///
/// **No `--escapes`, and no `--start-line`.** The styled form carries colour, `\r` line endings
/// and OSC 8 hyperlinks that the next release restyles for free
/// (`crates/agentlemancer-e2e/tests/screen_text_recognition.rs` measured exactly that and declined it), and a
/// negative `--start-line` cannot reach behind an alternate screen, which both Harnesses'
/// TUIs run in — so asking for scrollback would spend the same process on the same 45 rows while
/// implying agentlemancer can see a dialog that has been dismissed.
pub(crate) fn get_text_argv(pane: PaneId) -> CliArgv {
    cli_argv(
        "get-text",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
        ],
    )
}

/// The invocation the cockpit preview reads the selected agent's pane with (`ADR-0034`):
/// `cli get-text --pane-id <pane> --start-line 0`.
///
/// **Its own argv, deliberately not [`get_text_argv`]'s** (R8): `--start-line 0` is the top
/// of the visible screen, which is `get-text`'s default range anyway, so the text is the same —
/// but the extra flag is what lets the e2e shim, the fakes and a trace tell the preview's read
/// from the engine's, so neither value path can quietly feed the other. **Never `--escapes`**,
/// for `get_text_argv`'s reason: the rows are rendered as plain text through the inert boundary.
pub(crate) fn preview_argv(pane: PaneId) -> CliArgv {
    cli_argv(
        "get-text",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from("--start-line"),
            OsString::from("0"),
        ],
    )
}

/// `wezterm cli list-clients --format json` — the focus input (`ADR-0029`, Q6): one call per
/// tick, through [`cli_argv`] like every other invocation.
pub(crate) fn list_clients_argv() -> CliArgv {
    cli_argv(
        "list-clients",
        [OsString::from("--format"), OsString::from("json")],
    )
}

/// Reads one `list-clients` JSON listing into a [`FocusReading`] — honestly: zero clients is
/// [`FocusReading::NoClients`], clients with no non-null `focused_pane_id` are
/// [`FocusReading::NoFocusField`], one distinct pane is [`FocusReading::Known`], several distinct
/// panes are [`FocusReading::Ambiguous`]. `idle_time` is never read.
///
/// # Errors
///
/// `MuxError::Unparseable`, naming `argv`, when the output is not a JSON array of client
/// objects or a `focused_pane_id` is neither null nor a pane id.
fn focus_reading(argv: &CliArgv, stdout: &str) -> Result<FocusReading, MuxError> {
    let reported = reported_argv(argv.as_slice());
    let document: Value = serde_json::from_str(stdout).map_err(|error| {
        unparseable(
            &reported,
            "a JSON array of client objects".to_owned(),
            format!("{error}, in output {}", briefly(stdout)),
        )
    })?;
    let entries = document.as_array().ok_or_else(|| {
        unparseable(
            &reported,
            "a JSON array of client objects".to_owned(),
            format!("a JSON {}", json_kind(&document)),
        )
    })?;
    // A headless mux answers `[]` (measured): no client is looking at anything,
    // which is an honest absence and not a parse failure.
    if entries.is_empty() {
        return Ok(FocusReading::NoClients);
    }

    // One pass, and only `focused_pane_id` is read of the six fields the listing carries.
    // `idle_time` in particular is never a discriminator: a client idle for a day still names
    // the pane it is looking at (A-Q21), so reading it would invent a focus rule `wezterm`
    // never stated.
    let mut named: Option<PaneId> = None;
    let mut distinct = false;
    for (index, entry) in entries.iter().enumerate() {
        let object = entry.as_object().ok_or_else(|| {
            unparseable(
                &reported,
                format!("a client object at entry {index}"),
                format!("a JSON {}", json_kind(entry)),
            )
        })?;
        let Some(pane) = client_focused_pane(object, index, &reported)? else {
            continue;
        };
        match named {
            None => named = Some(pane),
            // Two GUI clients on one machine see the same focused pane (measured: the field is
            // per-mux, not per-client), which is one claim, not a conflict.
            Some(first) if first == pane => {}
            Some(_) => distinct = true,
        }
    }

    // Two clients naming distinct panes is a question agentlemancer cannot answer from this listing,
    // and picking one — by pid, by order, by idleness — would be a guess about where the
    // operator is looking (`ADR-0029`).
    if distinct {
        return Ok(FocusReading::Ambiguous);
    }
    Ok(match named {
        Some(pane) => FocusReading::Known(pane),
        None => FocusReading::NoFocusField,
    })
}

/// One client's `focused_pane_id`: absent or `null` is the honest absence the reading of the
/// whole listing must not paper over, a number is the pane that client is showing.
///
/// # Errors
///
/// `MuxError::Unparseable` when the field is present in a shape that is neither — a listing
/// answering this question with a string is a listing this adapter does not understand.
fn client_focused_pane(
    object: &Map<String, Value>,
    index: usize,
    argv: &[String],
) -> Result<Option<PaneId>, MuxError> {
    let wrong_shape = |value: &Value| {
        unparseable(
            argv,
            format!("a non-negative integer `focused_pane_id` in entry {index}"),
            format!("a JSON {}", json_kind(value)),
        )
    };
    match object.get("focused_pane_id") {
        None | Some(Value::Null) => Ok(None),
        Some(value @ Value::Number(_)) => value
            .as_u64()
            .map(PaneId::new)
            .ok_or_else(|| wrong_shape(value))
            .map(Some),
        Some(other) => Err(wrong_shape(other)),
    }
}

/// `wezterm cli activate-pane --pane-id <id>` — the mechanism behind Jump.
///
/// Takes a bare `PaneId` because the typestate has already done its work one level up:
/// `Mux::activate` accepts only a `VerifiedPane` and unwraps it here. Keeping the builder on
/// the plain id is also what makes it testable — `VerifiedPane` is mintable only inside
/// `agentlemancer-core`, by `reconcile`, which is exactly the guarantee (Blast Radius).
pub(crate) fn activate_argv(pane: PaneId) -> CliArgv {
    cli_argv(
        "activate-pane",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
        ],
    )
}

/// `wezterm cli zoom-pane --pane-id <id> --zoom|--unzoom` — the mechanism behind `z`
/// (`ADR-0033`).
///
/// Always one absolute direction, **never `--toggle`** (R1): a toggle sent on a stale
/// reading inverts what the user asked for, an absolute direction is then a no-op. A bare
/// `PaneId` here for [`activate_argv`]'s reason: `Mux::set_zoom` accepts only an `OwnPane`.
pub(crate) fn zoom_pane_argv(pane: PaneId, zoom: Zoom) -> CliArgv {
    let direction = match zoom {
        Zoom::In => "--zoom",
        Zoom::Out => "--unzoom",
    };
    cli_argv(
        "zoom-pane",
        [
            OsString::from("--pane-id"),
            OsString::from(pane.as_u64().to_string()),
            OsString::from(direction),
        ],
    )
}

/// One pane's tab and horizontal geometry, read directly from `wezterm cli list --format
/// json` — the subset `resolve_split_right_anchor_among` needs to pick a rightmost anchor.
///
/// Scoped by tab, not window: `split-pane` always splits within one tab's own pane tree, and a
/// `WezTerm` window commonly holds several tabs (every journey and investigation in this
/// workspace builds agentlemancer's own window that way), so comparing `left_col` across panes of
/// *different* tabs compares two unrelated coordinate spaces. See
/// `resolve_split_right_anchor_among`'s doc for the earlier, window-scoped version this replaced
/// and exactly how it broke.
///
/// Deliberately not part of [`PaneObservation`]: window-manager geometry is not domain state
/// `reconcile` or anything downstream of `Mux::list_panes` needs, and folding it in would let a
/// window-manager concern leak past the one place that reads it (Parse, Don't Validate —
/// geometry stays local to `WeztermCli`'s own `SplitRight` resolution).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaneGeometry {
    /// The pane's own id.
    pane: PaneId,
    /// The tab the pane belongs to.
    tab: TabId,
    /// The pane's left edge inside its tab, in cells.
    left_col: u64,
    /// The pane's width, in cells.
    cols: u64,
    /// Whether the pane is currently zoomed. A zoomed pane's reported rect does not describe
    /// where it visually sits (`crates/agentlemancer-e2e/tests/investigate_overlay.rs`'s Q4 finding),
    /// so `resolve_split_right_anchor_among` never picks one as the anchor.
    is_zoomed: bool,
    /// The pane's vertical extent inside its tab — `top_row` and `size.rows` — when the listing
    /// carried both. Only [`draw_limit_among`] reads it: two panes side by side in a tab can
    /// share columns legitimately when they do not share rows (a stack beside a full-height
    /// pane), so "runs into a neighbour" needs the rows to be a claim and not a guess. Absent
    /// on an older `wezterm` without `top_row`, and then the rule under-reports.
    row_span: Option<RowSpan>,
}

/// A pane's rows inside its tab, from `top_row` and `size.rows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowSpan {
    top_row: u64,
    rows: u64,
}

impl RowSpan {
    /// Whether two spans share at least one row.
    const fn overlaps(self, other: Self) -> bool {
        self.top_row < other.top_row.saturating_add(other.rows)
            && other.top_row < self.top_row.saturating_add(self.rows)
    }
}

/// The pure half of [`Mux::list_panes_with_draw_limit`]: how wide `own` may draw, from one
/// geometry listing (`ADR-0025`'s 2026-09-08 addendum, the live smoke).
///
/// A `Some` needs, all from the same listing: the own pane present and not zoomed, with a row
/// span; and at least one other pane **in the same tab**, not zoomed, with a row span that
/// overlaps the own pane's, whose `left_col` lies strictly inside the own pane's reported
/// `[left_col, left_col + cols)`. The nearest such pane is the `neighbour`, and the drawable width
/// is the room up to the divider in front of it (`neighbour_left - own_left - 1`). Everything
/// else — a healthy layout, a pane in another tab, a stack that shares columns but not rows, a
/// zoomed tab, a listing without rows — answers `None`, which draws the full pty width exactly as
/// before: the only failure direction this rule is allowed is to *not* clamp.
fn draw_limit_among(own: PaneId, panes: &[PaneGeometry]) -> Option<DrawLimit> {
    let me = panes.iter().find(|pane| pane.pane == own)?;
    if me.is_zoomed {
        return None;
    }
    let my_rows = me.row_span?;
    let my_right = me.left_col.saturating_add(me.cols);
    let neighbour = panes
        .iter()
        .filter(|pane| pane.pane != own && pane.tab == me.tab && !pane.is_zoomed)
        .filter(|pane| pane.left_col > me.left_col && pane.left_col < my_right)
        .filter(|pane| pane.row_span.is_some_and(|rows| rows.overlaps(my_rows)))
        .min_by_key(|pane| pane.left_col)?;
    let room = neighbour
        .left_col
        .saturating_sub(me.left_col)
        .saturating_sub(1);
    Some(DrawLimit {
        columns: u16::try_from(room).unwrap_or(u16::MAX),
        reported: me.cols,
        neighbour: neighbour.pane,
        neighbour_left: neighbour.left_col,
    })
}

/// Turns one `wezterm cli list --format json` document into the geometry
/// [`resolve_split_right_anchor_among`] needs.
///
/// Pure, and strict in the same places [`parse_pane_list`] is strict — `pane_id`, `tab_id`,
/// `left_col`, and `size.cols` must each be present and numeric, or the whole call fails rather
/// than silently dropping one pane from the anchor search (a dropped pane could hide the true
/// rightmost one and anchor a split at the wrong edge). `is_zoomed` alone is optional: absent (an
/// older `wezterm` without the field) defaults to `false`, consistent with `parse_pane_list`'s
/// stance that an unrecognized-but-absent field is never a failure.
///
/// # Errors
///
/// `MuxError::Unparseable` if the document is not a JSON array, if any entry is not an object,
/// if `pane_id`/`tab_id`/`left_col`/`size.cols` is missing or not a non-negative integer, if
/// `size` is present but not an object, or if `is_zoomed` is present but not a boolean.
fn parse_pane_geometry_list(stdout: &str, argv: &[String]) -> Result<Vec<PaneGeometry>, MuxError> {
    let document: Value = serde_json::from_str(stdout).map_err(|error| {
        unparseable(
            argv,
            "a JSON array of pane objects".to_owned(),
            format!("{error}, in output {}", briefly(stdout)),
        )
    })?;
    let entries = document.as_array().ok_or_else(|| {
        unparseable(
            argv,
            "a JSON array of pane objects".to_owned(),
            format!("a JSON {}", json_kind(&document)),
        )
    })?;

    let mut panes = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let object = entry.as_object().ok_or_else(|| {
            unparseable(
                argv,
                format!("a pane object at entry {index}"),
                format!("a JSON {}", json_kind(entry)),
            )
        })?;

        let pane = PaneId::new(u64_field(object, "pane_id", index, argv)?);
        let tab = TabId::new(u64_field(object, "tab_id", index, argv)?);
        let left_col = u64_field(object, "left_col", index, argv)?;
        let cols = size_cols_field(object, index, argv)?;
        let is_zoomed = match object.get("is_zoomed") {
            None => false,
            Some(Value::Bool(value)) => *value,
            Some(other) => {
                return Err(unparseable(
                    argv,
                    format!("a boolean `is_zoomed` in entry {index}"),
                    format!("a JSON {}", json_kind(other)),
                ));
            }
        };

        let row_span = match (
            optional_u64_field(object, "top_row", index, argv)?,
            optional_size_rows_field(object, index, argv)?,
        ) {
            (Some(top_row), Some(rows)) => Some(RowSpan { top_row, rows }),
            (None, _) | (_, None) => None,
        };

        panes.push(PaneGeometry {
            pane,
            tab,
            left_col,
            cols,
            is_zoomed,
            row_span,
        });
    }
    Ok(panes)
}

/// Reads a flat non-negative integer field that an older `wezterm` may simply not have: absent
/// is `None`, present-but-not-a-number is the same refusal [`u64_field`] gives.
fn optional_u64_field(
    object: &Map<String, Value>,
    field: &str,
    index: usize,
    argv: &[String],
) -> Result<Option<u64>, MuxError> {
    match object.get(field) {
        None => Ok(None),
        Some(value) => value.as_u64().map(Some).ok_or_else(|| {
            unparseable(
                argv,
                format!("a non-negative integer `{field}` in entry {index}"),
                format!("a JSON {}", json_kind(value)),
            )
        }),
    }
}

/// Reads `entry.size.rows` the way [`optional_u64_field`] reads a flat field — a `size` that is
/// not an object is [`size_cols_field`]'s refusal, already raised before this runs.
fn optional_size_rows_field(
    object: &Map<String, Value>,
    index: usize,
    argv: &[String],
) -> Result<Option<u64>, MuxError> {
    match object.get("size") {
        Some(Value::Object(size)) => optional_u64_field(size, "rows", index, argv),
        Some(_) | None => Ok(None),
    }
}

/// Reads `entry.size.cols` — the one field [`parse_pane_geometry_list`] needs that is nested,
/// so it cannot share [`u64_field`]'s flat-object lookup.
fn size_cols_field(
    object: &Map<String, Value>,
    index: usize,
    argv: &[String],
) -> Result<u64, MuxError> {
    let size = match object.get("size") {
        Some(Value::Object(size)) => size,
        Some(other) => {
            return Err(unparseable(
                argv,
                format!("a `size` object in entry {index}"),
                format!("a JSON {}", json_kind(other)),
            ));
        }
        None => {
            return Err(unparseable(
                argv,
                format!("a `size` object in entry {index}"),
                "no such field".to_owned(),
            ));
        }
    };
    match size.get("cols") {
        Some(value) => value.as_u64().ok_or_else(|| {
            unparseable(
                argv,
                format!("a non-negative integer `size.cols` in entry {index}"),
                format!("a JSON {}", json_kind(value)),
            )
        }),
        None => Err(unparseable(
            argv,
            format!("a `size.cols` in entry {index}"),
            "no such field".to_owned(),
        )),
    }
}

/// Turns one `wezterm cli list --format json` document into pane observations, in the order
/// the mux listed them.
///
/// Pure: `argv` is only ever used to name the invocation in an error.
///
/// # Errors
///
/// `MuxError::Unparseable` if the document is not a JSON array, if any entry is not an
/// object, if `pane_id`/`tab_id`/`window_id` is missing or not a number, if `cwd`/`tty_name`
/// is present but not a string or `null`, if a non-empty `cwd` string is not a decodable `file://` URL,
/// or if `is_active`/`is_zoomed` is present but not a boolean. All-or-nothing by design: no
/// partial list is ever returned.
pub(crate) fn parse_pane_list(
    stdout: &str,
    argv: &[String],
) -> Result<Vec<PaneObservation>, MuxError> {
    let document: Value = serde_json::from_str(stdout).map_err(|error| {
        unparseable(
            argv,
            "a JSON array of pane objects".to_owned(),
            format!("{error}, in output {}", briefly(stdout)),
        )
    })?;
    let entries = document.as_array().ok_or_else(|| {
        unparseable(
            argv,
            "a JSON array of pane objects".to_owned(),
            format!("a JSON {}", json_kind(&document)),
        )
    })?;

    let mut panes = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        panes.push(parse_pane(entry, index, argv)?);
    }
    Ok(panes)
}

/// Reads the pane id `wezterm cli spawn` prints on success.
///
/// # Errors
///
/// `MuxError::Unparseable` when stdout is not a single decimal number — including when it is
/// empty, which is what a `wezterm` too old to print the id would produce.
pub(crate) fn parse_spawned_pane(stdout: &str, argv: &[String]) -> Result<PaneId, MuxError> {
    stdout.trim().parse::<u64>().map(PaneId::new).map_err(|_| {
        unparseable(
            argv,
            "the new pane's decimal id on stdout".to_owned(),
            if stdout.trim().is_empty() {
                "nothing".to_owned()
            } else {
                briefly(stdout)
            },
        )
    })
}

/// What one pane's `cwd` field turned out to be.
///
/// An enum rather than a `Result`, so the call site states in one exhaustive match what each
/// outcome does to the pane list: a local path is the pane's `cwd`, and something this parser
/// does not understand fails the whole list so the parser can be taught.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaneCwd {
    /// A path on this machine, percent-decoded out of the URL.
    Local(PathBuf),
    /// Not a shape this parser recognizes.
    Unrecognized {
        /// What was expected, in prose an agent can act on.
        expected: String,
        /// What was found instead.
        found: String,
    },
}

/// Decodes a pane `cwd` URL — `file://<host>/<percent-encoded path>` — into a local path.
///
/// Pure and total. The URL's host is not consulted: every well-formed `file://` cwd is taken
/// as a path on this machine, including the remote path a shell inside an `ssh` session
/// reports (a known gap, chosen over dropping every cwd, which would dissolve every Crypt).
///
/// Decoding is byte-oriented and lossless: `%C3%B8` becomes those two bytes in the path, not
/// a replacement character, because a `PathBuf` on unix is bytes and a Session's folder must
/// round-trip back to `git` and to the mux exactly as it came.
///
/// The decoded bytes are validated before becoming a `PathBuf`, never handed to a downstream
/// existence check first: a `%00` decodes to a NUL byte no unix path can legally contain, and
/// a result that does not start with `/` is not the absolute path this URL shape promises
/// (the delimiter `path` is split on is itself an unescaped `/`, so today's parser cannot
/// actually produce the second case — this rejects it anyway rather than assuming that stays
/// true, per the same total-function discipline as everywhere else in this module). Both are
/// `Unrecognized` for the whole pane, exactly like a bad percent-escape: never silently
/// dropped, never passed on to `Path::exists` or anything else that would trust it.
pub(crate) fn pane_cwd(url: &str) -> PaneCwd {
    let Some(rest) = url.strip_prefix("file://") else {
        return PaneCwd::Unrecognized {
            expected: "a cwd URL beginning with `file://`".to_owned(),
            found: briefly(url),
        };
    };
    let Some(split) = rest.find('/') else {
        return PaneCwd::Unrecognized {
            expected: "a path after the host in a `file://` cwd URL".to_owned(),
            found: briefly(url),
        };
    };
    let (_host, path) = rest.split_at(split);

    let Some(bytes) = percent_decode(path) else {
        return PaneCwd::Unrecognized {
            expected: "percent-escapes of two hex digits in the cwd path".to_owned(),
            found: briefly(url),
        };
    };
    if bytes.contains(&0) {
        return PaneCwd::Unrecognized {
            expected: "a cwd path with no embedded NUL byte".to_owned(),
            found: briefly(url),
        };
    }
    if bytes.first() != Some(&b'/') {
        return PaneCwd::Unrecognized {
            expected: "an absolute cwd path after the host".to_owned(),
            found: briefly(url),
        };
    }

    PaneCwd::Local(PathBuf::from(OsString::from_vec(bytes)))
}

fn parse_pane(entry: &Value, index: usize, argv: &[String]) -> Result<PaneObservation, MuxError> {
    let object = entry.as_object().ok_or_else(|| {
        unparseable(
            argv,
            format!("a pane object at entry {index}"),
            format!("a JSON {}", json_kind(entry)),
        )
    })?;

    let pane = PaneId::new(u64_field(object, "pane_id", index, argv)?);
    let tab = TabId::new(u64_field(object, "tab_id", index, argv)?);
    let window = WindowId::new(u64_field(object, "window_id", index, argv)?);

    // The Shadowrealm's whole identity, and therefore strict (`ADR-0009`'s 2026-08-10 addendum):
    // `workspace` is on every entry of every `wezterm cli list --format json` this project has
    // ever seen, literally `"default"` for a window nobody placed anywhere, so its absence is not
    // an honest absence like a missing `cwd` — it is a listing this parser does not understand.
    // Defaulting it would un-badge every banished Card and switch off Rule J's refusal without
    // saying so; failing the whole call degrades loudly instead, which is what the module doc's
    // all-or-nothing rule is for. Read here, in the ids' own company, because it is structural
    // like they are.
    let workspace = required_text_field(object, "workspace", index, argv)?.to_owned();

    let cwd = match text_field(object, "cwd", index, argv)?.filter(|url| !url.is_empty()) {
        None => None,
        // Exhaustive, no `_` arm: a new outcome must be decided here, not defaulted.
        Some(url) => match pane_cwd(url) {
            PaneCwd::Local(path) => Some(path),
            PaneCwd::Unrecognized { expected, found } => {
                return Err(unparseable(
                    argv,
                    format!("{expected}, in `cwd` of entry {index}"),
                    found,
                ));
            }
        },
    };

    // An empty tty name is the absence of a tty, not a device called "": nothing can be
    // asked about it, so recording it as present would produce an unanswerable query.
    let tty = text_field(object, "tty_name", index, argv)?
        .filter(|name| !name.is_empty())
        .map(|name| TtyName::new(name.to_owned()));

    // An empty tab title is the absence of one, not a tab titled "": nothing in production reads
    // this field back any more (`ports.rs`'s own doc — set as a courtesy via
    // `SHADOWREALM_TAB_TITLE`, never compared), but recording `Some(String::new())` would still
    // be a worse answer than `None` for the same reason every other honest-absence field here is
    // — a second spelling of the same absence rather than a plain one.
    let tab_title = text_field(object, "tab_title", index, argv)?
        .filter(|title| !title.is_empty())
        .map(str::to_owned);

    // `is_active` (`ADR-0017`): absent is `false`, exactly as `parse_pane_geometry_list` reads
    // `is_zoomed`, and for the same reason — an older mux that never reports the field is not an
    // unparseable listing, and "this pane was never reported active" is the honest reading. A
    // *present* field of the wrong type still fails the whole call: a listing that answers this
    // question with a string is a listing agentlemancer does not understand.
    let is_active = match object.get("is_active") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(other) => {
            return Err(unparseable(
                argv,
                format!("a boolean `is_active` in entry {index}"),
                format!("a JSON {}", json_kind(other)),
            ));
        }
    };

    // `is_zoomed` (`ADR-0029`, A3's zoom clause): the same shape and the same stance as
    // `is_active` above, because it answers the same kind of question — which pane of the tab
    // the mux is showing. A3 reads it through `PaneObservation`, so unlike the geometry copy
    // `parse_pane_geometry_list` makes for `draw_limit`, this one is domain state: a tab with a
    // zoomed pane shows that pane alone, and focus on it looks at nothing else.
    let is_zoomed = match object.get("is_zoomed") {
        None => false,
        Some(Value::Bool(value)) => *value,
        Some(other) => {
            return Err(unparseable(
                argv,
                format!("a boolean `is_zoomed` in entry {index}"),
                format!("a JSON {}", json_kind(other)),
            ));
        }
    };

    // The pane's own title (OSC 0), distinct from the tab's: `text_field`'s honest-absence
    // rule, and an empty title recorded as `None` for the same reason `tab_title` does
    // (ARC 13: the omp pane-title channel reads exactly this field, and only when a live
    // omp process's identity is proven does it decide anything).
    let pane_title = text_field(object, "title", index, argv)?
        .filter(|title| !title.is_empty())
        .map(str::to_owned);

    Ok(PaneObservation {
        pane,
        tab,
        window,
        workspace,
        cwd,
        tty,
        tab_title,
        is_active,
        pane_title,
        is_zoomed,
    })
}

/// A string field the mux must report — the shape [`text_field`] deliberately is not.
///
/// [`text_field`] answers `None` for an absent or `null` field because `cwd` and `tty_name` are
/// legitimately absent on real panes. `workspace` is not: it is a property of the window every
/// pane is in, and a listing without it cannot answer the one question the Shadowrealm rests on.
///
/// # Errors
///
/// `MuxError::Unparseable` naming the entry, when the field is missing, `null`, or not a string.
fn required_text_field<'a>(
    object: &'a Map<String, Value>,
    field: &str,
    index: usize,
    argv: &[String],
) -> Result<&'a str, MuxError> {
    match object.get(field) {
        Some(Value::String(text)) => Ok(text),
        Some(other) => Err(unparseable(
            argv,
            format!("a string `{field}` in entry {index}"),
            format!("a JSON {}", json_kind(other)),
        )),
        None => Err(unparseable(
            argv,
            format!("a `{field}` in entry {index}"),
            "no such field".to_owned(),
        )),
    }
}

fn u64_field(
    object: &Map<String, Value>,
    field: &str,
    index: usize,
    argv: &[String],
) -> Result<u64, MuxError> {
    match object.get(field) {
        Some(value) => value.as_u64().ok_or_else(|| {
            unparseable(
                argv,
                format!("a non-negative integer `{field}` in entry {index}"),
                format!("a JSON {}", json_kind(value)),
            )
        }),
        None => Err(unparseable(
            argv,
            format!("a `{field}` in entry {index}"),
            "no such field".to_owned(),
        )),
    }
}

/// A string field that the mux may legitimately report as `null` or omit entirely.
fn text_field<'a>(
    object: &'a Map<String, Value>,
    field: &str,
    index: usize,
    argv: &[String],
) -> Result<Option<&'a str>, MuxError> {
    match object.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(other) => Err(unparseable(
            argv,
            format!("a string or null `{field}` in entry {index}"),
            format!("a JSON {}", json_kind(other)),
        )),
    }
}

/// Decodes `%XX` escapes into raw bytes; `None` if an escape is truncated or not hex.
fn percent_decode(path: &str) -> Option<Vec<u8>> {
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes.get(at) {
            Some(b'%') => {
                let high = hex_digit(bytes.get(at + 1).copied()?)?;
                let low = hex_digit(bytes.get(at + 2).copied()?)?;
                decoded.push(high * 16 + low);
                at += 3;
            }
            Some(byte) => {
                decoded.push(*byte);
                at += 1;
            }
            None => return Some(decoded),
        }
    }
    Some(decoded)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn unparseable(argv: &[String], expected: String, found: String) -> MuxError {
    MuxError::Unparseable {
        argv: argv.to_vec(),
        expected,
        found,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BanishDestination, CALL_TIMEOUT_MILLIS, CliArgv, DirectSpawn, GuardedMove,
        NO_AUTO_START_FLAG, PaneCwd, PaneGeometry, RowSpan, SHADOWREALM_TAB_TITLE,
        ShadowrealmCensus, WEZTERM_PANE_VAR, WeztermCli, WeztermNotFound, activate_argv,
        banish_destination, draw_limit_among, get_text_argv, layout_spawn_argv, list_argv,
        move_pane_new_shadowrealm_window_argv, move_pane_new_window_argv,
        move_pane_split_right_argv, move_pane_to_new_tab_argv, pane_cwd, parse_own_pane_var,
        parse_pane_geometry_list, parse_pane_list, parse_spawned_pane, preview_argv,
        rename_workspace_argv, resolve_own_window_among, resolve_split_right_anchor_among,
        set_tab_title_argv, spawn_argv, split_right_spawn_argv,
    };
    use crate::login_shell;
    use agentlemancer_core::domain::{PaneId, Placement, TabId, TickId, VerifiedPane, WindowId};
    use agentlemancer_core::ports::{
        Argv, ArrivalGesture, DEFAULT_WORKSPACE, DrawLimit, Mux, MuxError, PaneObservation,
        PortalArrival, SHADOWREALM_WORKSPACE, ShadowrealmRelease, SpawnSpec, TtyName,
    };
    use std::ffi::OsString;
    use std::fmt::Debug;
    use std::path::PathBuf;

    /// The committed capture: three OS windows, a missing tty, an empty tty, a missing cwd, a
    /// percent-encoded cwd, a differently-cased host, a remote host, an unknown field.
    const LIST: &str = include_str!("../fixtures/wezterm/list.json");
    const LIST_EMPTY: &str = include_str!("../fixtures/wezterm/list_empty.json");
    /// Captured from a private headless mux with `exit_behavior = "Hold"`: a live pane, a pane
    /// held after `/bin/sh -c 'exit 0'` (`"cwd": ""`, tty kept), and another live pane.
    const LIST_HELD_PANE: &str = include_str!("../fixtures/wezterm/list_held_pane.json");

    fn ok<T, E: Debug>(result: Result<T, E>, what: &str) -> T {
        match result {
            Ok(value) => value,
            Err(error) => panic!("{what} must succeed, got Err({error:?})"),
        }
    }

    fn failure<T: Debug, E>(result: Result<T, E>, what: &str) -> E {
        match result {
            Ok(value) => panic!("{what} must fail, got Ok({value:?})"),
            Err(error) => error,
        }
    }

    fn argv() -> Vec<String> {
        vec!["cli".to_owned(), "list".to_owned()]
    }

    fn unparseable_parts(error: &MuxError) -> (String, String) {
        match error {
            MuxError::Unparseable {
                argv,
                expected,
                found,
            } => {
                assert_eq!(argv, &self::argv(), "the error names the invocation");
                (expected.clone(), found.clone())
            }
            other => panic!("expected Unparseable, got {other:?}"),
        }
    }

    fn parse(stdout: &str) -> Result<Vec<PaneObservation>, MuxError> {
        parse_pane_list(stdout, &argv())
    }

    fn strings(argv: &CliArgv) -> Vec<String> {
        argv.as_slice()
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_captured_list_parses_into_every_pane_in_order() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        let ids: Vec<u64> = panes.iter().map(|pane| pane.pane.as_u64()).collect();
        assert_eq!(
            ids,
            vec![0, 3, 9, 11, 12, 13, 14],
            "the mux's order is the observation order"
        );
    }

    #[test]
    fn a_pane_carries_its_tab_and_window_so_cross_window_jump_can_be_honest() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(
            panes[0],
            PaneObservation {
                is_active: true,
                pane: PaneId::new(0),
                tab: TabId::new(0),
                window: WindowId::new(0),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from("/Users/necromancer/git/agentlemancer")),
                tty: Some(TtyName::new("/dev/ttys000".to_owned())),
                tab_title: None,
                pane_title: Some("agentlemancer".to_owned()),
                is_zoomed: false,
            }
        );
        // Three ids of the same underlying type: a swapped mapping would compile but lie.
        assert_eq!(panes[2].pane, PaneId::new(9));
        assert_eq!(panes[2].tab, TabId::new(4));
        assert_eq!(panes[2].window, WindowId::new(1));
        assert_eq!(panes[5].window, WindowId::new(2));
    }

    #[test]
    fn every_pane_carries_the_workspace_its_window_is_in() {
        // `ADR-0009`'s 2026-08-10 addendum: this field, and nothing remembered, is what Rule W
        // reads to badge a Card as being in the Shadowrealm. The captured listing is a real one
        // from a machine with no Shadowrealm open, so every entry reads the default.
        let panes = ok(parse(LIST), "parsing the captured pane list");

        let workspaces: Vec<&str> = panes.iter().map(|pane| pane.workspace.as_str()).collect();
        assert_eq!(
            workspaces,
            vec![DEFAULT_WORKSPACE; panes.len()],
            "`wezterm cli list` names the workspace of every pane, literally \"default\" for a \
             window nobody placed anywhere"
        );
    }

    #[test]
    fn a_pane_in_the_shadowrealm_workspace_is_observed_as_being_in_it() {
        // The whole of the Shadowrealm's identity, read off one listing: no title, no remembered
        // id, no adoption scan.
        let panes = ok(
            parse(&format!(
                r#"[{{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default"}},
                    {{"pane_id": 2, "tab_id": 2, "window_id": 7, "workspace": "{SHADOWREALM_WORKSPACE}"}}]"#
            )),
            "parsing a listing with one banished pane",
        );

        assert_eq!(panes[0].workspace, DEFAULT_WORKSPACE);
        assert_eq!(panes[1].workspace, SHADOWREALM_WORKSPACE);
        assert_eq!(
            panes[1].window,
            WindowId::new(7),
            "and the window that holds it, which is what a later Banish joins"
        );
    }

    #[test]
    fn a_listing_with_no_workspace_fails_the_whole_call_rather_than_defaulting_it() {
        // Strict on purpose (`ADR-0009`'s addendum): a defaulted `"default"` would silently
        // un-badge every banished Card and switch off a refusal that is true. An unreadable mux
        // keeps the previous cards on screen with a notice and declares nothing Dead; a fabricated
        // workspace would be believed.
        let error = failure(
            parse(r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0, "cwd": null}]"#),
            "parsing a listing whose entry names no workspace",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("workspace"), "{expected}");
        assert!(expected.contains('0'), "the entry index: {expected}");
        assert!(found.contains("no such field"), "{found}");
    }

    #[test]
    fn a_workspace_of_the_wrong_type_is_reported_rather_than_coerced() {
        let error = failure(
            parse(r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": 3}]"#),
            "parsing a numeric workspace",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("workspace"), "{expected}");
        assert!(found.contains("number"), "{found}");
    }

    /// One pane in a named workspace, with only the fields the Shadowrealm decisions read.
    fn in_workspace(pane: u64, window: u64, workspace: &str) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(pane),
            tab: TabId::new(pane),
            window: WindowId::new(window),
            workspace: workspace.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn a_census_of_a_world_with_no_shadowrealm_is_empty() {
        let census = ShadowrealmCensus::of(&[
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(2, 0, DEFAULT_WORKSPACE),
        ]);

        assert!(census.is_empty());
        assert_eq!(census.windows(), &[]);
        assert_eq!(census.oldest_window(), None);
    }

    #[test]
    fn a_census_names_every_banished_pane_and_every_hidden_window_once() {
        // Two hidden windows are not an ambiguity: both *are* the Shadowrealm.
        let census = ShadowrealmCensus::of(&[
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(9, 4, SHADOWREALM_WORKSPACE),
            in_workspace(7, 2, SHADOWREALM_WORKSPACE),
            in_workspace(8, 2, SHADOWREALM_WORKSPACE),
        ]);

        assert!(!census.is_empty());
        assert_eq!(census.windows(), &[WindowId::new(2), WindowId::new(4)]);
        assert_eq!(
            census.panes(),
            &[PaneId::new(7), PaneId::new(8), PaneId::new(9)]
        );
        assert_eq!(
            census.oldest_window(),
            Some(WindowId::new(2)),
            "the lowest id is the oldest window, and the one a Banish joins"
        );
    }

    #[test]
    fn a_census_is_the_same_whatever_order_the_mux_printed_its_panes_in() {
        let world = [
            in_workspace(9, 4, SHADOWREALM_WORKSPACE),
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(7, 2, SHADOWREALM_WORKSPACE),
        ];
        let reversed: Vec<PaneObservation> = world.iter().rev().cloned().collect();

        assert_eq!(
            ShadowrealmCensus::of(&world),
            ShadowrealmCensus::of(&reversed)
        );
    }

    #[test]
    fn the_first_banish_creates_the_realm_and_every_later_one_joins_it() {
        // `workspace_hiding_mechanics.rs`'s `Q4b`, made unreachable: two `--new-window --workspace` calls
        // make two hidden windows, so the second Banish must decide `Join`, never `Create`.
        let before = [
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(2, 0, DEFAULT_WORKSPACE),
        ];
        assert_eq!(
            banish_destination(&before, PaneId::new(1)),
            BanishDestination::Create
        );

        let after = [
            in_workspace(2, 0, DEFAULT_WORKSPACE),
            in_workspace(1, 5, SHADOWREALM_WORKSPACE),
        ];
        assert_eq!(
            banish_destination(&after, PaneId::new(2)),
            BanishDestination::Join(WindowId::new(5))
        );
    }

    #[test]
    fn a_banish_joins_the_oldest_hidden_window_when_several_exist() {
        let world = [
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(8, 9, SHADOWREALM_WORKSPACE),
            in_workspace(7, 3, SHADOWREALM_WORKSPACE),
        ];

        assert_eq!(
            banish_destination(&world, PaneId::new(1)),
            BanishDestination::Join(WindowId::new(3))
        );
    }

    #[test]
    fn banishing_a_pane_that_is_already_in_the_shadowrealm_does_nothing_at_all() {
        let world = [
            in_workspace(1, 0, DEFAULT_WORKSPACE),
            in_workspace(7, 3, SHADOWREALM_WORKSPACE),
        ];

        assert_eq!(
            banish_destination(&world, PaneId::new(7)),
            BanishDestination::AlreadyThere
        );
    }

    #[test]
    fn a_pane_this_listing_contradicts_itself_about_is_never_moved() {
        // One observation says banished, another says not. Doing nothing is the do-no-harm
        // direction, and the next tick's listing is a second chance.
        let world = [
            in_workspace(7, 3, SHADOWREALM_WORKSPACE),
            in_workspace(7, 0, DEFAULT_WORKSPACE),
        ];

        assert_eq!(
            banish_destination(&world, PaneId::new(7)),
            BanishDestination::AlreadyThere
        );
    }

    #[test]
    fn a_cwd_url_is_a_pathbuf_by_the_time_it_leaves_the_edge() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(
            panes[1].cwd,
            Some(PathBuf::from("/Users/necromancer/git/prøjekt alpha")),
            "percent-encoded UTF-8 and spaces are decoded here, once"
        );
    }

    #[test]
    fn a_host_spelled_in_another_case_is_still_this_machine() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(
            panes[2].cwd,
            Some(PathBuf::from("/Users/necromancer/worktrees/proj-fix"))
        );
    }

    #[test]
    fn a_pane_without_a_tty_records_the_absence() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(panes[3].tty, None, "`tty_name: null` is an absence");
        assert_eq!(
            panes[6].tty, None,
            "an empty tty name is an absence too, not a device called \"\""
        );
        assert!(
            panes[3].cwd.is_some(),
            "a missing tty says nothing about the cwd"
        );
    }

    #[test]
    fn a_pane_without_a_cwd_records_the_absence() {
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(panes[4].cwd, None);
        assert!(
            panes[4].tty.is_some(),
            "a missing cwd says nothing about the tty"
        );
    }

    #[test]
    fn a_configuration_error_pane_with_an_empty_cwd_records_the_absence() {
        // Arrange
        let listing = r#"[{"pane_id": 79, "tab_id": 23, "window_id": 3, "workspace": "default", "cwd": "", "tty_name": null}]"#;

        // Act
        let panes = ok(parse(listing), "parsing a WezTerm configuration-error pane");

        // Assert
        assert_eq!(panes[0].cwd, None);
    }

    #[test]
    fn an_empty_cwd_leaves_every_other_pane_as_it_was() {
        // Arrange
        let home = "/tmp/tmp.D2k3fokoEt/home/";

        // Act
        let panes = ok(
            parse(LIST_HELD_PANE),
            "parsing a listing with a held pane between two live ones",
        );

        // Assert
        let ids: Vec<PaneId> = panes.iter().map(|pane| pane.pane).collect();
        assert_eq!(ids, [PaneId::new(0), PaneId::new(1), PaneId::new(2)]);
        assert_eq!(panes[0].cwd, Some(PathBuf::from(home)));
        assert_eq!(panes[2].cwd, Some(PathBuf::from(home)));
        assert_eq!(panes[1].cwd, None, "an empty cwd is an absence");
        assert_eq!(
            panes[1].tty,
            Some(TtyName::new("/dev/pts/13".to_owned())),
            "the held pane keeps its tty"
        );
    }

    #[test]
    fn a_cwd_on_another_machine_is_read_as_a_local_path() {
        // The known gap `pane_cwd` documents: the host is not checked, so mordor's path is taken
        // as one on this machine. Pinned so that checking hosts later is a visible change to this
        // expectation, not a silent one.
        let panes = ok(parse(LIST), "parsing the captured pane list");

        assert_eq!(panes[5].cwd, Some(PathBuf::from("/home/sauron/one-ring")));
    }

    #[test]
    fn unknown_fields_are_ignored_rather_than_rejected() {
        // Entry 0 carries `progress`, which this agentlemancer knows nothing about. wezterm adds
        // fields between versions; an added field must never blank the sidebar.
        let panes = ok(parse(LIST), "parsing a list with an unknown field");

        assert_eq!(panes[0].pane, PaneId::new(0));
    }

    #[test]
    fn tab_title_is_parsed_and_an_empty_one_is_an_absence_not_a_blank_title() {
        // FIX 4: `tab_title` is what validates a remembered Shadowrealm tab before it is ever
        // trusted, so it must actually be parsed off `wezterm cli list`'s own JSON — and an
        // empty string must read the same as no title at all, exactly like `tty_name` already
        // does, so it can never accidentally compare equal to anything.
        let json = r#"[
            {"pane_id": 1, "tab_id": 1, "window_id": 1, "workspace": "default", "tab_title": "shadowrealm"},
            {"pane_id": 2, "tab_id": 2, "window_id": 1, "workspace": "default", "tab_title": ""},
            {"pane_id": 3, "tab_id": 3, "window_id": 1, "workspace": "default"}
        ]"#;
        let panes = ok(parse(json), "parsing a list with tab titles");

        assert_eq!(panes[0].tab_title.as_deref(), Some("shadowrealm"));
        assert_eq!(panes[1].tab_title, None, "an empty title is no title");
        assert_eq!(panes[2].tab_title, None, "a missing field is no title");
    }

    #[test]
    fn an_empty_mux_is_an_empty_list_not_a_failure() {
        let panes = ok(parse(LIST_EMPTY), "parsing an empty pane list");

        assert!(panes.is_empty(), "a positive claim that there are no panes");
    }

    #[test]
    fn output_that_is_not_an_array_names_what_was_expected_and_found() {
        let error = failure(parse(r#"{"panes": []}"#), "parsing a JSON object");

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("array"), "{expected}");
        assert!(found.contains("object"), "{found}");
        assert!(
            !error.retriable(),
            "the mux answered; a retry answers the same"
        );
    }

    #[test]
    fn output_that_is_not_json_at_all_carries_a_fragment_of_what_was_found() {
        let error = failure(
            parse("wezterm: unknown flag --format\n"),
            "parsing a banner",
        );

        let (_, found) = unparseable_parts(&error);
        assert!(found.contains("unknown flag"), "{found}");
    }

    #[test]
    fn a_truncated_document_fails_rather_than_yielding_the_panes_it_managed_to_read() {
        let error = failure(
            parse(r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0}, {"pane_i"#),
            "parsing truncated JSON",
        );

        unparseable_parts(&error);
    }

    #[test]
    fn one_malformed_entry_fails_the_whole_list_and_names_its_position() {
        // A partial list is indistinguishable from panes having closed — the difference the
        // prime directive is about.
        let error = failure(
            parse(
                r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default", "cwd": null, "tty_name": null},
                    {"tab_id": 2, "window_id": 0}]"#,
            ),
            "parsing a list whose second entry has no pane_id",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("pane_id"), "{expected}");
        assert!(
            expected.contains('1'),
            "the entry index is the position: {expected}"
        );
        assert!(found.contains("no such field"), "{found}");
    }

    #[test]
    fn an_id_of_the_wrong_type_is_reported_rather_than_coerced() {
        let error = failure(
            parse(r#"[{"pane_id": "9", "tab_id": 1, "window_id": 0}]"#),
            "parsing a string pane_id",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("pane_id"), "{expected}");
        assert!(found.contains("string"), "{found}");
    }

    #[test]
    fn a_negative_id_is_not_silently_wrapped() {
        let error = failure(
            parse(r#"[{"pane_id": -1, "tab_id": 1, "window_id": 0}]"#),
            "parsing a negative pane_id",
        );

        let (expected, _) = unparseable_parts(&error);
        assert!(expected.contains("non-negative"), "{expected}");
    }

    #[test]
    fn a_tty_of_the_wrong_type_is_reported_rather_than_stringified() {
        let error = failure(
            parse(
                r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default", "tty_name": 4}]"#,
            ),
            "parsing a numeric tty_name",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("tty_name"), "{expected}");
        assert!(found.contains("number"), "{found}");
    }

    #[test]
    fn a_cwd_this_parser_does_not_understand_fails_loudly_instead_of_becoming_none() {
        // `None` means "no cwd" or "another machine". Anything else must be teachable, so it
        // is an error naming the entry rather than a quietly Crypt-less pane. Only the empty
        // string is an absence; whitespace is not empty.
        for cwd in [
            r#""ssh://orthanc.local/Users/necromancer""#,
            r#""/Users/necromancer""#,
            r#""file://orthanc.local""#,
            r#""file://orthanc.local/Users/%zz""#,
            r#""file://orthanc.local/Users/necromancer%""#,
            r#"" ""#,
            r#"" \t ""#,
        ] {
            let document = format!(
                r#"[{{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default", "cwd": {cwd}}}]"#
            );
            let error = failure(parse(&document), &format!("parsing cwd {cwd}"));

            let (expected, _) = unparseable_parts(&error);
            assert!(expected.contains("entry 0"), "{expected}");
            assert!(expected.contains("`cwd`"), "{expected}");
        }
    }

    #[test]
    fn pane_cwd_reads_the_path_whatever_host_the_url_names() {
        for host in [
            "orthanc.local",
            "ORTHANC.LOCAL",
            "orthanc",
            "localhost",
            "",
            "orthanc.example.com",
            "mordor.example.com",
        ] {
            assert_eq!(
                pane_cwd(&format!("file://{host}/tmp/x")),
                PaneCwd::Local(PathBuf::from("/tmp/x")),
                "host {host:?}"
            );
        }
    }

    #[test]
    fn pane_cwd_rejects_a_decoded_nul_byte_rather_than_passing_it_on() {
        let error = pane_cwd("file://localhost/tmp/foo%00bar");

        match error {
            PaneCwd::Unrecognized { expected, found: _ } => {
                assert!(expected.contains("NUL"), "{expected}");
            }
            PaneCwd::Local(path) => panic!("expected Unrecognized, got Local({path:?})"),
        }
    }

    #[test]
    fn pane_cwd_decodes_bytes_not_characters() {
        // A folder name that is not valid UTF-8 is legal on unix and must survive the round
        // trip back to git and to the mux; decoding through a lossy String would corrupt it.
        let decoded = pane_cwd("file://localhost/tmp/%ff%fe");

        match decoded {
            PaneCwd::Local(path) => {
                use std::os::unix::ffi::OsStrExt as _;
                assert_eq!(path.as_os_str().as_bytes(), b"/tmp/\xff\xfe");
            }
            PaneCwd::Unrecognized { expected, found } => {
                panic!(
                    "expected a local path, got Unrecognized: expected {expected}, found {found}"
                )
            }
        }
    }

    #[test]
    fn the_list_invocation_is_the_documented_one() {
        assert_eq!(
            strings(&list_argv()),
            ["cli", NO_AUTO_START_FLAG, "list", "--format", "json"]
        );
    }

    #[test]
    fn the_spawn_invocation_runs_the_agent_through_the_login_shell() {
        // Deliberate change, `ADR-0010`: what follows `--` used to be the agent's own argv, which
        // wezterm resolved against the *mux server's* PATH — bare, on a Dock-launched WezTerm, so
        // a Resurrect died on arrival. It is now the login shell, which execs the agent.
        let spec = SpawnSpec {
            cwd: PathBuf::from("/Users/necromancer/prøjekt alpha"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                vec!["--resume".to_owned(), "ses 1".to_owned()],
            )),
            placement: Placement::NewTab,
        };

        assert_eq!(
            strings(&ok(
                spawn_argv(&spec, DirectSpawn::NewTab),
                "a composable spawn invocation"
            )),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "spawn",
                "--cwd",
                "/Users/necromancer/prøjekt alpha",
                "--",
                login_shell::LOGIN_SHELL,
                "-l",
                "-i",
                "-c",
                "exec 'claude' '--resume' 'ses 1'",
            ],
            "the cwd is still one OsString argument and never goes through the shell; the \
             agent's own words are single-quoted, so a space stays one word; and `--` keeps all \
             of it out of wezterm's own flag parsing"
        );
    }

    #[test]
    fn a_default_program_spawn_names_only_the_folder_so_wezterms_own_shell_opens() {
        // r2 F-8: "new tab at the worktree" runs WezTerm's default program — no `--`,
        // no login-shell wrapper, no agent.
        let spec = SpawnSpec {
            cwd: PathBuf::from("/w/repo-fix"),
            program: agentlemancer_core::ports::SpawnProgram::Default,
            placement: Placement::NewTab,
        };
        assert_eq!(
            strings(&ok(
                spawn_argv(&spec, DirectSpawn::NewTab),
                "a default-program spawn"
            )),
            ["cli", NO_AUTO_START_FLAG, "spawn", "--cwd", "/w/repo-fix"]
        );
        assert_eq!(
            strings(&ok(
                split_right_spawn_argv(&spec, PaneId::new(4)),
                "a default-program split"
            )),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "split-pane",
                "--pane-id",
                "4",
                "--right",
                "--cwd",
                "/w/repo-fix"
            ]
        );
    }

    #[test]
    fn a_spawn_whose_argv_cannot_be_composed_is_refused_before_anything_runs() {
        // The backstop `ADR-0010` describes: a word holding a NUL cannot be given to a shell at all
        // and is refused rather than spliced into one running as the user. A single quote is
        // escaped, never refused (2026-11-12 amendment).
        let spec = SpawnSpec {
            cwd: PathBuf::from("/w"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                vec!["--resume".to_owned(), "a\0; touch /tmp/pwned; #".to_owned()],
            )),
            placement: Placement::NewTab,
        };

        for built in [
            spawn_argv(&spec, DirectSpawn::NewTab),
            spawn_argv(&spec, DirectSpawn::NewWindow),
            split_right_spawn_argv(&spec, PaneId::new(9)),
        ] {
            match failure(built.map(|argv| strings(&argv)), "an unquotable argv") {
                MuxError::ArgvUnquotable { expected, found } => {
                    assert!(expected.contains(login_shell::LOGIN_SHELL), "{expected}");
                    assert!(found.contains("NUL"), "{found}");
                }
                other => panic!("an unquotable argv must refuse structurally, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_single_quote_in_the_argv_is_escaped_into_one_literal_word() {
        let spec = SpawnSpec {
            cwd: PathBuf::from("/w"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                vec!["--resume".to_owned(), "a'; touch /tmp/pwned; #".to_owned()],
            )),
            placement: Placement::NewTab,
        };
        let argv = match spawn_argv(&spec, DirectSpawn::NewTab) {
            Ok(argv) => strings(&argv),
            Err(error) => panic!("a single quote must compose, got {error}"),
        };
        assert_eq!(
            argv.last().map(String::as_str),
            Some("exec 'claude' '--resume' 'a'\\''; touch /tmp/pwned; #'")
        );
    }

    #[test]
    fn a_layout_spawn_is_a_tab_a_window_or_a_split_beside_an_explicit_anchor() {
        use agentlemancer_core::ports::{
            LayoutAt, LayoutProgram, LayoutSpawn, SplitDirection, SplitPercent, SplitPlacement,
        };
        let request = |at| LayoutSpawn {
            cwd: PathBuf::from("/w x"),
            program: LayoutProgram::Agent(Argv::new("claude".to_owned(), Vec::new())),
            at,
        };
        let tail = ["--", "/bin/zsh", "-l", "-i", "-c", "exec 'claude'"];
        let built = |at| match layout_spawn_argv(&request(at)) {
            Ok(argv) => strings(&argv),
            Err(error) => panic!("a layout spawn must compose, got {error}"),
        };
        let expect = |head: &[&str]| -> Vec<String> {
            ["cli", "--no-auto-start"]
                .iter()
                .chain(head)
                .chain(tail.iter())
                .map(|word| (*word).to_owned())
                .collect()
        };
        assert_eq!(built(LayoutAt::NewTab), expect(&["spawn", "--cwd", "/w x"]));
        assert_eq!(
            built(LayoutAt::NewWindow),
            expect(&["spawn", "--new-window", "--cwd", "/w x"])
        );
        for (direction, flag) in [
            (SplitDirection::Right, "--right"),
            (SplitDirection::Down, "--bottom"),
            (SplitDirection::Left, "--left"),
            (SplitDirection::Up, "--top"),
        ] {
            let split = |percent| {
                LayoutAt::Split(SplitPlacement {
                    anchor: PaneId::new(9),
                    direction,
                    percent,
                })
            };
            assert_eq!(
                built(split(None)),
                expect(&["split-pane", "--pane-id", "9", flag, "--cwd", "/w x"])
            );
            assert_eq!(
                built(split(SplitPercent::new(40))),
                expect(&[
                    "split-pane",
                    "--pane-id",
                    "9",
                    flag,
                    "--percent",
                    "40",
                    "--cwd",
                    "/w x"
                ])
            );
        }
    }

    #[test]
    fn a_hosted_command_is_composed_by_the_pane_wrapper() {
        use agentlemancer_core::ports::{
            HostedCommand, LayoutAt, LayoutProgram, LayoutSpawn, PaneThen, SpawnEnvironment,
        };
        let request = LayoutSpawn {
            cwd: PathBuf::from("/w"),
            program: LayoutProgram::Hosted(HostedCommand {
                command: "make 'x'".to_owned(),
                then: PaneThen::Close,
                environment: SpawnEnvironment::new(Vec::new()),
            }),
            at: LayoutAt::NewTab,
        };
        let argv = match layout_spawn_argv(&request) {
            Ok(argv) => strings(&argv),
            Err(error) => panic!("a hosted command must compose, got {error}"),
        };
        assert_eq!(
            argv.last().map(String::as_str),
            Some("exec '/bin/zsh' '-c' 'make '\\''x'\\'''")
        );
    }

    #[test]
    fn every_placement_has_its_own_spawn_invocation() {
        // ADR-0004 (amended 2026-08 a second time): SplitRight's arrival is the default and
        // takes an explicit, freshly-resolved `--pane-id` anchor with plain `--right` — no
        // `--top-level` (a live probe found `--top-level` itself mis-computes geometry once
        // three or more top-level panes exist, independent of the anchor; see
        // `split_right_spawn_argv`'s doc for the full finding).
        let spec = |placement| SpawnSpec {
            cwd: PathBuf::from("/w"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                Vec::new(),
            )),
            placement,
        };

        // The login shell is the same five trailing words in every placement (`ADR-0010`) — only
        // what comes *before* the `--` is what each placement is about.
        let shell = [login_shell::LOGIN_SHELL, "-l", "-i", "-c", "exec 'claude'"];
        let with_shell = |head: &[&str]| {
            head.iter()
                .chain(shell.iter())
                .map(|word| (*word).to_owned())
                .collect::<Vec<String>>()
        };

        assert_eq!(
            strings(&ok(
                split_right_spawn_argv(&spec(Placement::SplitRight), PaneId::new(9)),
                "a composable split-pane invocation"
            )),
            with_shell(&[
                "cli",
                NO_AUTO_START_FLAG,
                "split-pane",
                "--pane-id",
                "9",
                "--right",
                "--cwd",
                "/w",
                "--",
            ])
        );
        assert_eq!(
            strings(&ok(
                spawn_argv(&spec(Placement::NewTab), DirectSpawn::NewTab),
                "a composable spawn invocation"
            )),
            with_shell(&["cli", NO_AUTO_START_FLAG, "spawn", "--cwd", "/w", "--"])
        );
        assert_eq!(
            strings(&ok(
                spawn_argv(&spec(Placement::NewWindow), DirectSpawn::NewWindow),
                "a composable spawn invocation"
            )),
            with_shell(&[
                "cli",
                NO_AUTO_START_FLAG,
                "spawn",
                "--new-window",
                "--cwd",
                "/w",
                "--",
            ])
        );
    }

    /// Two panes in two different tabs, so [`GuardedMove::check`] passes — the shape every
    /// legitimate `--move-pane-id` has.
    fn guarded(moved: u64, anchor: u64) -> GuardedMove {
        let panes = [
            geometry(moved, 1, 0, 80, false),
            geometry(anchor, 2, 0, 80, false),
        ];
        match GuardedMove::check(
            PaneId::new(moved),
            PaneId::new(anchor),
            &panes,
            "a test remedy",
        ) {
            Ok(guarded) => guarded,
            Err(error) => panic!("two panes in two tabs must pass the guard, got {error}"),
        }
    }

    #[test]
    fn every_placement_has_its_own_move_invocation() {
        // Call moves the pane the user is already looking at: one pty, moved. Nothing here
        // spawns, and nothing here names a harness to run.
        assert_eq!(
            strings(&move_pane_split_right_argv(&guarded(12, 9))),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "split-pane",
                "--move-pane-id",
                "12",
                "--pane-id",
                "9",
                "--right",
            ],
            "no --top-level: an explicit, freshly-resolved anchor replaces it (ADR-0004, \
             amended 2026-08 a second time)"
        );
        assert_eq!(
            strings(&move_pane_new_window_argv(PaneId::new(12))),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "move-pane-to-new-tab",
                "--pane-id",
                "12",
                "--new-window",
            ]
        );
        assert_eq!(
            strings(&move_pane_to_new_tab_argv(
                PaneId::new(12),
                WindowId::new(7)
            )),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "move-pane-to-new-tab",
                "--pane-id",
                "12",
                "--window-id",
                "7",
            ],
            "NewTab, unlike the other two placements, always carries an explicit --window-id \
             (FIX1: without it wezterm resolves the destination window from the pane being \
             moved, not from the necromancer's own)"
        );

        let mut argvs = vec![
            strings(&move_pane_split_right_argv(&guarded(12, 9))),
            strings(&move_pane_new_window_argv(PaneId::new(12))),
        ];
        argvs.push(strings(&move_pane_to_new_tab_argv(
            PaneId::new(12),
            WindowId::new(7),
        )));
        for argv in &argvs {
            assert!(
                !argv.iter().any(|arg| arg == "spawn"),
                "Call must never spawn anything: {argv:?}"
            );
            assert!(
                !argv.iter().any(|arg| arg == "kill-pane"),
                "Call must never close a pane: {argv:?}"
            );
        }
    }

    #[test]
    fn the_portal_invocations_are_the_ones_the_spike_verified() {
        // ADR-0005's choreography, ADR-0009's 2026-08-10 addendum's Banish mechanism, argv by
        // argv. The banish half must use only subcommands `wezterm cli` does not document as
        // tab-activating (portal_pane_mechanics.rs Q3c), so the assertion below is not
        // decoration: it is the guard that keeps a background Banish from yanking the user into
        // the Shadowrealm.
        assert_eq!(
            strings(&move_pane_new_shadowrealm_window_argv(PaneId::new(5))),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "move-pane-to-new-tab",
                "--pane-id",
                "5",
                "--new-window",
                "--workspace",
                "shadowrealm"
            ],
            "BanishDestination::Create — the first Banish makes the realm in one call"
        );
        assert_eq!(
            strings(&move_pane_to_new_tab_argv(PaneId::new(5), WindowId::new(9))),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "move-pane-to-new-tab",
                "--pane-id",
                "5",
                "--window-id",
                "9"
            ],
            "BanishDestination::Join — a later Banish joins the oldest hidden window"
        );
        assert_eq!(
            strings(&set_tab_title_argv(PaneId::new(5), SHADOWREALM_TAB_TITLE)),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "set-tab-title",
                "--pane-id",
                "5",
                "shadowrealm"
            ]
        );
        assert_eq!(
            strings(&rename_workspace_argv(
                SHADOWREALM_WORKSPACE,
                DEFAULT_WORKSPACE
            )),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "rename-workspace",
                "--workspace",
                "shadowrealm",
                "default"
            ],
            "gentle shadowrealm release's one mechanism"
        );

        let banishing = [
            strings(&move_pane_new_shadowrealm_window_argv(PaneId::new(5))),
            strings(&move_pane_to_new_tab_argv(PaneId::new(5), WindowId::new(9))),
            strings(&set_tab_title_argv(PaneId::new(5), SHADOWREALM_TAB_TITLE)),
        ];
        for argv in &banishing {
            assert!(
                !argv.iter().any(|arg| arg == "activate-tab"),
                "the banish half must never change which tab is drawn: {argv:?}"
            );
            assert!(
                !argv.iter().any(|arg| arg == "kill-pane"),
                "a banished Session keeps running: {argv:?}"
            );
        }
    }

    /// A `wezterm` stand-in that records every invocation and answers just enough to let a real
    /// rotation run to completion (FIX 10 — the reviewer's "PROBE 3" pattern): a fixed `cli list`
    /// JSON with three panes in three different tabs (5, 12, 50 — the Portal, the pane Call moves,
    /// and the id `split-pane` always reports as the newcomer), `cli split-pane` always answering
    /// `50`, and every other subcommand a silent success. Not stateful — the same `list` answer
    /// comes back before and after a "move" — because the assertions this stub exists for
    /// (`activate-tab` never appears; `activate-pane` names only the newcomer) do not depend on
    /// the mux's world actually changing, only on which subcommands `rotate_portal` reaches for.
    ///
    /// Returns the `WeztermCli` pointed at the stub and the path every invocation is appended to,
    /// one per line, argv space-joined.
    fn recording_wezterm(dir: &std::path::Path) -> (WeztermCli, PathBuf) {
        let record = dir.join("record.log");
        let script = dir.join("wezterm");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> {record}
# $2 is always `--no-auto-start` now (ADR-0009, `cli_argv`) — the subcommand this stub matches
# on has shifted from $2 to $3.
case "$1-$3" in
  cli-list)
    cat <<'JSON'
[
  {{"pane_id": 5, "tab_id": 1, "window_id": 0, "workspace": "default", "left_col": 0, "size": {{"cols": 80}}, "is_zoomed": false, "tty_name": "/dev/ttys004", "tab_title": ""}},
  {{"pane_id": 12, "tab_id": 2, "window_id": 0, "workspace": "default", "left_col": 0, "size": {{"cols": 80}}, "is_zoomed": false, "tty_name": "/dev/ttys009", "tab_title": ""}},
  {{"pane_id": 50, "tab_id": 3, "window_id": 0, "workspace": "default", "left_col": 0, "size": {{"cols": 80}}, "is_zoomed": false, "tty_name": "/dev/ttys011", "tab_title": ""}}
]
JSON
    ;;
  cli-split-pane)
    echo 50
    ;;
  *)
    :
    ;;
esac
exit 0
"#,
            record = shell_quote(&record),
        );
        agentlemancer_testkit::write_executable(&script, &body)
            .unwrap_or_else(|error| panic!("writing the stub script must succeed: {error}"));
        (WeztermCli::at(script), record)
    }

    /// A path, single-quoted for embedding in a shell heredoc's `>>` target — the one piece of
    /// untrusted-ish text (a tempdir path) the generated script interpolates.
    fn shell_quote(path: &std::path::Path) -> String {
        format!("'{}'", path.display().to_string().replace('\'', r"'\''"))
    }

    /// The recorded invocations, one argv per line, split on whitespace.
    fn recorded(record: &std::path::Path) -> Vec<Vec<String>> {
        let Ok(content) = std::fs::read_to_string(record) else {
            return Vec::new();
        };
        content
            .lines()
            .map(|line| line.split_whitespace().map(str::to_owned).collect())
            .collect()
    }

    /// The shared assertion both real-mux Portal tests make (FIX 10): never `activate-tab`,
    /// and `activate-pane` only ever names `newcomer`.
    fn assert_never_activates_a_tab_and_only_activates(calls: &[Vec<String>], newcomer: u64) {
        assert!(!calls.is_empty(), "the stub must have recorded something");
        for argv in calls {
            assert!(
                !argv.iter().any(|arg| arg == "activate-tab"),
                "a Portal rotation must never activate a tab: {argv:?}"
            );
            if argv.iter().any(|arg| arg == "activate-pane") {
                assert!(
                    argv.iter().any(|arg| arg == &newcomer.to_string()),
                    "activate-pane must target only the newcomer ({newcomer}): {argv:?}"
                );
            }
        }
    }

    #[test]
    fn spawn_into_portal_through_a_real_mux_never_activates_a_tab() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let (cli, record) = recording_wezterm(dir.path());
        let spec = SpawnSpec {
            cwd: PathBuf::from("/w"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                Vec::new(),
            )),
            placement: Placement::SplitRight,
        };
        let arrival = PortalArrival {
            portal: PaneId::new(5),
            gesture: ArrivalGesture::Portal,
        };

        let arrived = ok(
            cli.spawn_into_portal(&spec, arrival),
            "spawning into the Portal against the recording stub",
        );

        assert_eq!(
            arrived.portal,
            PaneId::new(50),
            "the newcomer is what split-pane reported"
        );
        assert_never_activates_a_tab_and_only_activates(&recorded(&record), 50);
    }

    #[test]
    fn move_pane_into_portal_through_a_real_mux_never_activates_a_tab() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let (cli, record) = recording_wezterm(dir.path());
        let arrival = PortalArrival {
            portal: PaneId::new(5),
            gesture: ArrivalGesture::Portal,
        };
        let pane = VerifiedPane::for_test(PaneId::new(12), TickId::new(1));

        let arrived = ok(
            cli.move_pane_into_portal(&pane, arrival),
            "moving into the Portal against the recording stub",
        );

        assert_eq!(
            arrived.portal,
            PaneId::new(12),
            "Call moves the same pane, never a new one"
        );
        assert_never_activates_a_tab_and_only_activates(&recorded(&record), 12);
    }

    /// A `wezterm` stand-in whose `cli list` always answers `list_json` verbatim, recording every
    /// invocation — what [`WeztermCli::release_shadowrealm`]'s tests need: a listing to decide
    /// from, and proof of whether `rename-workspace` was ever run.
    fn list_stub(dir: &std::path::Path, list_json: &str) -> (WeztermCli, PathBuf) {
        let record = dir.join("record.log");
        let script = dir.join("wezterm");
        let body = format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> {record}
case "$1-$3" in
  cli-list)
    cat <<'JSON'
{list_json}
JSON
    ;;
  *)
    :
    ;;
esac
exit 0
"#,
            record = shell_quote(&record),
        );
        agentlemancer_testkit::write_executable(&script, &body)
            .unwrap_or_else(|error| panic!("writing the stub script must succeed: {error}"));
        (WeztermCli::at(script), record)
    }

    /// A `wezterm` that outlives the call bound is killed and reported as `Timeout`, naming the
    /// bound. The adapter runs with a 100 ms bound rather than the production
    /// [`CALL_TIMEOUT_MILLIS`]: what is proved is that the bound ends the call, whatever its size.
    #[test]
    fn a_call_that_outlives_its_bound_is_a_timeout_error() {
        const BOUND_MILLIS: u64 = 100;
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let script = dir.path().join("wezterm");
        agentlemancer_testkit::write_executable(&script, "#!/bin/sh\nexec sleep 5\n")
            .unwrap_or_else(|error| panic!("writing the stub script must succeed: {error}"));
        let cli = WeztermCli::at(script).with_call_timeout_millis(BOUND_MILLIS);

        let reading = cli.focus();

        assert!(
            matches!(
                reading,
                Err(MuxError::Timeout {
                    after_millis: BOUND_MILLIS,
                    ..
                })
            ),
            "{reading:?}"
        );
    }

    #[test]
    fn releasing_an_empty_shadowrealm_says_so_and_never_renames_anything() {
        // ADR-0009's 2026-08-10 addendum's second one-outcome invariant: a listing with nothing
        // banished decides `Empty` and the rename is never attempted at all — not attempted and
        // ignored, *not run*.
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let (cli, record) = list_stub(
            dir.path(),
            r#"[{"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default"}]"#,
        );

        let release = ok(cli.release_shadowrealm(), "releasing an empty Shadowrealm");

        assert_eq!(release, ShadowrealmRelease::Empty);
        assert!(
            !recorded(&record)
                .iter()
                .any(|argv| argv.iter().any(|arg| arg == "rename-workspace")),
            "nothing banished must never run the rename: {:?}",
            recorded(&record)
        );
    }

    #[test]
    fn releasing_a_non_empty_shadowrealm_renames_it_and_reports_what_was_there() {
        let dir = match tempfile::TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let (cli, record) = list_stub(
            dir.path(),
            r#"[
                {"pane_id": 1, "tab_id": 1, "window_id": 0, "workspace": "default"},
                {"pane_id": 9, "tab_id": 4, "window_id": 4, "workspace": "shadowrealm"},
                {"pane_id": 7, "tab_id": 2, "window_id": 2, "workspace": "shadowrealm"}
            ]"#,
        );

        let release = ok(
            cli.release_shadowrealm(),
            "releasing a non-empty Shadowrealm",
        );

        assert_eq!(
            release,
            ShadowrealmRelease::Released {
                panes: vec![PaneId::new(7), PaneId::new(9)],
                windows: vec![WindowId::new(2), WindowId::new(4)],
            }
        );
        let calls = recorded(&record);
        assert_eq!(
            calls
                .iter()
                .filter(|argv| argv.iter().any(|arg| arg == "rename-workspace"))
                .count(),
            1,
            "exactly one rename: {calls:?}"
        );
    }

    #[test]
    fn the_guard_refuses_a_move_that_would_orphan_the_pane() {
        // portal_pane_mechanics.rs Q5b: wezterm does not merely refuse a move within one tab, it
        // tears the source pane out of its tab as a side effect of the failed attempt — a live
        // agent that vanishes from `wezterm cli list`. This is the type-level stop.
        let panes = [
            geometry(1, 7, 0, 40, false),
            geometry(2, 7, 40, 40, false),
            geometry(3, 8, 0, 80, false),
        ];

        match GuardedMove::check(PaneId::new(1), PaneId::new(2), &panes, "Jump to it instead") {
            Err(MuxError::MoveWithinOneTab { pane, tab, remedy }) => {
                assert_eq!(pane, 1);
                assert_eq!(tab, 7);
                assert_eq!(remedy, "Jump to it instead");
            }
            other => panic!("two panes in one tab must be refused, got {other:?}"),
        }

        match GuardedMove::check(PaneId::new(1), PaneId::new(1), &panes, "Jump to it instead") {
            Err(MuxError::MoveWithinOneTab { pane, .. }) => assert_eq!(pane, 1),
            other => panic!("a pane may not be split against itself, got {other:?}"),
        }

        if let Err(error) =
            GuardedMove::check(PaneId::new(1), PaneId::new(3), &panes, "Jump to it instead")
        {
            panic!("two panes in two tabs must pass, got {error}");
        }
    }

    #[test]
    fn the_guard_refuses_a_move_whose_endpoints_it_cannot_locate() {
        // A move it cannot check is a move it does not make: the fresh list is the whole
        // evidence, and a pane missing from it is either gone or already orphaned.
        let panes = [geometry(1, 7, 0, 80, false)];

        for (moved, anchor) in [(1, 99), (99, 1)] {
            match GuardedMove::check(
                PaneId::new(moved),
                PaneId::new(anchor),
                &panes,
                "a test remedy",
            ) {
                Err(MuxError::MoveTargetUnresolved { expected, found }) => {
                    assert!(expected.contains("99"), "{expected}");
                    assert!(found.contains("none with that id"), "{found}");
                }
                other => panic!("an unlocatable endpoint must refuse, got {other:?}"),
            }
        }
    }

    #[test]
    fn the_split_right_invocations_never_carry_top_level() {
        // Pinned separately from the table above: `--top-level` is precisely the flag this fix
        // removes, and its reappearance would silently reintroduce the third-arrival overlap
        // bug (`crates/agentlemancer-e2e/tests/investigate_overlay.rs`) without any other assertion
        // here noticing (a `--top-level` earlier in the argv would still satisfy the exact-match
        // checks above only by accident of ordering).
        let spec = SpawnSpec {
            cwd: PathBuf::from("/w"),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "claude".to_owned(),
                Vec::new(),
            )),
            placement: Placement::SplitRight,
        };
        let argvs = [
            strings(&ok(
                split_right_spawn_argv(&spec, PaneId::new(9)),
                "a composable split-pane invocation",
            )),
            strings(&move_pane_split_right_argv(&guarded(12, 9))),
        ];
        for argv in &argvs {
            assert!(
                !argv.iter().any(|arg| arg == "--top-level"),
                "SplitRight must never carry --top-level after ADR-0004's second amendment: \
                 {argv:?}"
            );
        }
    }

    #[test]
    fn resolving_own_window_succeeds_when_the_pane_is_in_the_list() {
        let panes = vec![
            PaneObservation {
                is_active: false,
                pane: PaneId::new(3),
                tab: TabId::new(0),
                window: WindowId::new(9),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: None,
                tty: None,
                tab_title: None,
                pane_title: None,
                is_zoomed: false,
            },
            PaneObservation {
                is_active: false,
                pane: PaneId::new(12),
                tab: TabId::new(1),
                window: WindowId::new(2),
                workspace: DEFAULT_WORKSPACE.to_owned(),
                cwd: None,
                tty: None,
                tab_title: None,
                pane_title: None,
                is_zoomed: false,
            },
        ];

        let window = ok(
            resolve_own_window_among(PaneId::new(12), &panes),
            "resolving the necromancer's own window",
        );

        assert_eq!(window, WindowId::new(2));
    }

    #[test]
    fn resolving_own_window_fails_when_wezterm_pane_is_unset() {
        let error = failure(parse_own_pane_var(None), "parsing an absent $WEZTERM_PANE");

        match &error {
            MuxError::MoveTargetUnresolved { expected, found } => {
                assert!(expected.contains(WEZTERM_PANE_VAR), "{expected}");
                assert!(found.contains("not set"), "{found}");
            }
            other => panic!("expected MoveTargetUnresolved, got {other:?}"),
        }
        assert!(!error.retriable(), "the variable will not set itself");
    }

    #[test]
    fn resolving_own_window_fails_when_wezterm_pane_is_not_a_pane_id() {
        let error = failure(
            parse_own_pane_var(Some("not-a-number")),
            "parsing a garbage $WEZTERM_PANE",
        );

        match error {
            MuxError::MoveTargetUnresolved { found, .. } => {
                assert!(found.contains("not-a-number"), "{found}");
            }
            other => panic!("expected MoveTargetUnresolved, got {other:?}"),
        }
    }

    #[test]
    fn resolving_own_window_fails_when_the_pane_is_not_in_the_list() {
        let panes = vec![PaneObservation {
            is_active: false,
            pane: PaneId::new(3),
            tab: TabId::new(0),
            window: WindowId::new(9),
            workspace: DEFAULT_WORKSPACE.to_owned(),
            cwd: None,
            tty: None,
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }];

        let error = failure(
            resolve_own_window_among(PaneId::new(12), &panes),
            "resolving a pane the mux does not report",
        );

        match &error {
            MuxError::MoveTargetUnresolved { expected, found } => {
                assert!(expected.contains("12"), "{expected}");
                assert!(found.contains('1'), "{found}");
            }
            other => panic!("expected MoveTargetUnresolved, got {other:?}"),
        }
        assert!(
            !error.retriable(),
            "the necromancer's own pane not appearing is not something a bare retry fixes"
        );
    }

    fn geometry(pane: u64, tab: u64, left_col: u64, cols: u64, is_zoomed: bool) -> PaneGeometry {
        PaneGeometry {
            pane: PaneId::new(pane),
            tab: TabId::new(tab),
            left_col,
            cols,
            is_zoomed,
            row_span: None,
        }
    }

    /// `geometry` with rows — what a listing from a `wezterm` that reports `top_row` yields.
    fn placed(
        pane: u64,
        tab: u64,
        left_col: u64,
        cols: u64,
        top_row: u64,
        rows: u64,
    ) -> PaneGeometry {
        PaneGeometry {
            row_span: Some(RowSpan { top_row, rows }),
            ..geometry(pane, tab, left_col, cols, false)
        }
    }

    /// The 2026-09-08 live shape, verbatim from the user's `wezterm cli list`: a 40-column
    /// `--top-level` sidebar reporting 138 columns after a Banish out of its tab, its two
    /// neighbours at 41 and 110.
    fn the_inflated_sidebar_tab() -> Vec<PaneGeometry> {
        vec![
            placed(40, 9, 0, 138, 0, 45),
            placed(27, 9, 41, 68, 0, 45),
            placed(42, 9, 110, 69, 0, 45),
        ]
    }

    #[test]
    fn the_draw_limit_is_the_room_up_to_the_nearest_intruded_neighbour() {
        let limit = draw_limit_among(PaneId::new(40), &the_inflated_sidebar_tab());

        assert_eq!(
            limit,
            Some(DrawLimit {
                columns: 40,
                reported: 138,
                neighbour: PaneId::new(27),
                neighbour_left: 41,
            })
        );
    }

    #[test]
    fn a_healthy_layout_has_no_draw_limit() {
        let panes = vec![
            placed(40, 9, 0, 40, 0, 45),
            placed(27, 9, 41, 68, 0, 45),
            placed(42, 9, 110, 69, 0, 45),
        ];

        assert_eq!(draw_limit_among(PaneId::new(40), &panes), None);
    }

    #[test]
    fn a_pane_in_another_tab_never_intrudes() {
        let panes = vec![placed(40, 9, 0, 138, 0, 45), placed(27, 8, 41, 68, 0, 45)];

        assert_eq!(draw_limit_among(PaneId::new(40), &panes), None);
    }

    #[test]
    fn a_stack_that_shares_columns_but_not_rows_is_not_an_intrusion() {
        // A T-shaped tab: the own pane spans the bottom half at full width, two panes sit above
        // it side by side. The right one starts inside the own pane's columns and that is fine.
        let panes = vec![
            placed(1, 0, 0, 100, 23, 22),
            placed(2, 0, 0, 49, 0, 22),
            placed(3, 0, 50, 50, 0, 22),
        ];

        assert_eq!(draw_limit_among(PaneId::new(1), &panes), None);
    }

    #[test]
    fn a_zoomed_own_pane_or_neighbour_never_produces_a_limit() {
        let mut zoomed_me = the_inflated_sidebar_tab();
        zoomed_me[0].is_zoomed = true;
        assert_eq!(draw_limit_among(PaneId::new(40), &zoomed_me), None);

        let mut zoomed_neighbours = the_inflated_sidebar_tab();
        zoomed_neighbours[1].is_zoomed = true;
        zoomed_neighbours[2].is_zoomed = true;
        assert_eq!(draw_limit_among(PaneId::new(40), &zoomed_neighbours), None);
    }

    #[test]
    fn a_listing_without_rows_or_without_the_own_pane_under_reports() {
        let no_rows = vec![
            geometry(40, 9, 0, 138, false),
            geometry(27, 9, 41, 68, false),
        ];
        assert_eq!(draw_limit_among(PaneId::new(40), &no_rows), None);

        assert_eq!(
            draw_limit_among(PaneId::new(99), &the_inflated_sidebar_tab()),
            None
        );
    }

    #[test]
    fn parsing_pane_geometry_reads_top_row_and_size_rows_when_both_are_present() {
        let document = r#"[
            {"pane_id": 1, "tab_id": 0, "left_col": 4, "top_row": 3, "size": {"cols": 25, "rows": 50}},
            {"pane_id": 2, "tab_id": 0, "left_col": 29, "size": {"cols": 71, "rows": 50}},
            {"pane_id": 3, "tab_id": 0, "left_col": 29, "top_row": 0, "size": {"cols": 71}}
        ]"#;

        let panes = ok(
            parse_pane_geometry_list(document, &argv()),
            "parsing a pane geometry list with rows",
        );

        assert_eq!(
            panes[0].row_span,
            Some(RowSpan {
                top_row: 3,
                rows: 50
            })
        );
        assert_eq!(panes[1].row_span, None, "no top_row");
        assert_eq!(panes[2].row_span, None, "no size.rows");
    }

    #[test]
    fn parsing_pane_geometry_refuses_a_top_row_that_is_not_a_number() {
        let error = failure(
            parse_pane_geometry_list(
                r#"[{"pane_id": 1, "tab_id": 0, "left_col": 0, "top_row": "x", "size": {"cols": 10}}]"#,
                &argv(),
            ),
            "parsing geometry with a string top_row",
        );

        let (expected, _) = unparseable_parts(&error);
        assert!(expected.contains("top_row"), "{expected}");
    }

    #[test]
    fn the_split_right_anchor_is_the_rightmost_pane_in_the_own_tab() {
        let panes = vec![
            geometry(0, 9, 0, 20, false), // the necromancer's own pane
            geometry(1, 9, 20, 30, false),
            geometry(2, 9, 50, 10, false), // rightmost: 50 + 10 == 60
            geometry(3, 2, 90, 90, false), // a different tab; must never be picked
        ];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the split-right anchor",
        );

        assert_eq!(anchor, PaneId::new(2));
    }

    #[test]
    fn the_split_right_anchor_ignores_a_pane_in_a_sibling_tab_of_the_same_window() {
        // The regression `crates/agentlemancer-e2e/tests/investigate_overlay.rs`'s Q2/Q3 caught: a
        // `WezTerm` window commonly holds several tabs, and a pane in one of them can report a
        // `left_col + cols` larger than anything in the necromancer's own tab purely because it
        // is measured in a different tab's own coordinate space — it must never win regardless.
        let panes = vec![
            geometry(0, 9, 0, 20, false),  // the necromancer's own pane, tab 9
            geometry(1, 9, 20, 5, false),  // rightmost *in tab 9*: 20 + 5 == 25
            geometry(2, 4, 0, 100, false), // tab 4: a much larger left_col + cols, wrong tab
        ];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the split-right anchor with a sibling tab present",
        );

        assert_eq!(
            anchor,
            PaneId::new(1),
            "a pane in a different tab must never be picked no matter its own geometry"
        );
    }

    #[test]
    fn the_split_right_anchor_excludes_a_zoomed_pane_even_when_it_reports_further_right() {
        // investigate_overlay.rs's Q4 finding: a zoomed pane's reported rect does not describe
        // where it visually sits, so it must never win the rightmost-pane search.
        let panes = vec![
            geometry(0, 9, 0, 20, false),
            geometry(1, 9, 20, 30, false),
            geometry(2, 9, 0, 100, true), // zoomed: reports covering the whole tab, excluded
        ];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the split-right anchor with a zoomed sibling present",
        );

        assert_eq!(
            anchor,
            PaneId::new(1),
            "the non-zoomed rightmost pane wins, not the zoomed one's inflated rect"
        );
    }

    #[test]
    fn the_split_right_anchor_can_be_the_own_pane_itself_when_it_is_alone() {
        // The very first SplitRight arrival: agentlemancer's own pane is the only, and therefore the
        // rightmost, pane in its tab.
        let panes = vec![geometry(0, 9, 0, 100, false)];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the split-right anchor with no siblings yet",
        );

        assert_eq!(anchor, PaneId::new(0));
    }

    #[test]
    fn the_split_right_anchor_fails_when_the_own_pane_is_not_in_the_list() {
        let panes = vec![geometry(3, 9, 0, 100, false)];

        let error = failure(
            resolve_split_right_anchor_among(PaneId::new(12), &panes),
            "resolving an anchor when the necromancer's own pane is unlisted",
        );

        match &error {
            MuxError::MoveTargetUnresolved { expected, found } => {
                assert!(expected.contains("12"), "{expected}");
                assert!(found.contains('1'), "{found}");
            }
            other => panic!("expected MoveTargetUnresolved, got {other:?}"),
        }
        assert!(
            !error.retriable(),
            "the necromancer's own pane not appearing is not something a bare retry fixes"
        );
    }

    #[test]
    fn the_split_right_anchor_falls_back_to_the_own_pane_when_it_is_alone_and_zoomed() {
        // Q3 (a), ruled (ADR-0033): `z` zooms agentlemancer even alone in its tab, and a zoomed
        // sidebar whose last neighbour left is the same shape. A plain `--right` split off the
        // zoomed pane unzooms and splits (measured in Arc 14), so the own pane is the anchor
        // rather than a refusal that would leave every default arrival stuck until `z` again.
        let panes = vec![geometry(0, 9, 0, 100, true)];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the anchor when the own pane is its tab's only pane, zoomed",
        );

        assert_eq!(anchor, PaneId::new(0));
    }

    #[test]
    fn the_split_right_anchor_still_fails_when_the_own_pane_is_not_listed() {
        // The fallback is for agentlemancer's *own* pane only: a listing that lacks it — however
        // alone and zoomed some other pane is — still has nothing honest to anchor against.
        let panes = vec![geometry(3, 9, 0, 100, true)];

        let error = failure(
            resolve_split_right_anchor_among(PaneId::new(12), &panes),
            "resolving an anchor when the own pane is unlisted beside a lone zoomed pane",
        );

        match &error {
            MuxError::MoveTargetUnresolved { expected, .. } => {
                assert!(expected.contains("12"), "{expected}");
            }
            other => panic!("expected MoveTargetUnresolved, got {other:?}"),
        }
    }

    #[test]
    fn the_own_zoomed_pane_is_not_the_anchor_while_its_tab_holds_another() {
        // A zoomed pane's lying rect never wins while another candidate exists: zoomed beside an
        // unzoomed neighbour, the neighbour is the anchor, exactly as before the fallback.
        let panes = vec![geometry(0, 9, 0, 100, true), geometry(1, 9, 40, 60, false)];

        let anchor = ok(
            resolve_split_right_anchor_among(PaneId::new(0), &panes),
            "resolving the anchor when the zoomed own pane has a neighbour",
        );

        assert_eq!(anchor, PaneId::new(1));
    }

    #[test]
    fn parsing_pane_geometry_reads_left_col_size_cols_and_is_zoomed() {
        let document = r#"[
            {"pane_id": 1, "tab_id": 0, "left_col": 4, "size": {"cols": 25, "rows": 50}},
            {"pane_id": 2, "tab_id": 0, "left_col": 29, "size": {"cols": 71, "rows": 50},
             "is_zoomed": true}
        ]"#;

        let panes = ok(
            parse_pane_geometry_list(document, &argv()),
            "parsing a pane geometry list",
        );

        assert_eq!(
            panes,
            vec![geometry(1, 0, 4, 25, false), geometry(2, 0, 29, 71, true),]
        );
    }

    #[test]
    fn parsing_pane_geometry_defaults_a_missing_is_zoomed_to_false() {
        // An older wezterm without the field must not be treated as a parse failure.
        let panes = ok(
            parse_pane_geometry_list(
                r#"[{"pane_id": 1, "tab_id": 0, "left_col": 0, "size": {"cols": 10}}]"#,
                &argv(),
            ),
            "parsing geometry with no is_zoomed field",
        );

        assert!(!panes[0].is_zoomed);
    }

    #[test]
    fn parsing_pane_geometry_fails_when_size_cols_is_missing() {
        let error = failure(
            parse_pane_geometry_list(
                r#"[{"pane_id": 1, "tab_id": 0, "left_col": 0, "size": {"rows": 10}}]"#,
                &argv(),
            ),
            "parsing geometry with no size.cols",
        );

        let (expected, _) = unparseable_parts(&error);
        assert!(expected.contains("size.cols"), "{expected}");
    }

    #[test]
    fn parsing_pane_geometry_fails_when_size_is_missing_entirely() {
        let error = failure(
            parse_pane_geometry_list(r#"[{"pane_id": 1, "tab_id": 0, "left_col": 0}]"#, &argv()),
            "parsing geometry with no size object at all",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("size"), "{expected}");
        assert!(found.contains("no such field"), "{found}");
    }

    #[test]
    fn parsing_pane_geometry_fails_when_is_zoomed_is_the_wrong_type() {
        let error = failure(
            parse_pane_geometry_list(
                r#"[{"pane_id": 1, "tab_id": 0, "left_col": 0, "size": {"cols": 1},
                    "is_zoomed": "yes"}]"#,
                &argv(),
            ),
            "parsing geometry with a non-boolean is_zoomed",
        );

        let (expected, found) = unparseable_parts(&error);
        assert!(expected.contains("is_zoomed"), "{expected}");
        assert!(found.contains("string"), "{found}");
    }

    #[test]
    fn the_spawn_invocation_carries_a_non_utf8_cwd_exactly() {
        use std::os::unix::ffi::OsStringExt as _;

        let cwd = PathBuf::from(OsString::from_vec(b"/tmp/\xff".to_vec()));
        let spec = SpawnSpec {
            cwd: cwd.clone(),
            program: agentlemancer_core::ports::SpawnProgram::Argv(Argv::new(
                "opencode".to_owned(),
                Vec::new(),
            )),
            placement: Placement::NewTab,
        };

        let argv = ok(
            spawn_argv(&spec, DirectSpawn::NewTab),
            "a composable spawn invocation",
        );

        assert_eq!(
            argv.as_slice()[4],
            cwd.into_os_string(),
            "the executed argv is exact; only the reported one is lossy — and the cwd never goes \
             through the login shell, so no quoting stands between it and wezterm"
        );
    }

    #[test]
    fn the_zoom_invocation_names_the_own_pane_and_one_direction() {
        // R1: one absolute direction, never `--toggle`, so a stale reading is a no-op and
        // never an inversion. That the id is agentlemancer's own pane is guaranteed one level up, by
        // `Mux::set_zoom`'s `OwnPane` parameter, which only `plan` mints.
        use agentlemancer_core::ports::Zoom;
        for (zoom, direction) in [(Zoom::In, "--zoom"), (Zoom::Out, "--unzoom")] {
            let argv = strings(&super::zoom_pane_argv(PaneId::new(12), zoom));
            assert_eq!(
                argv,
                [
                    "cli",
                    NO_AUTO_START_FLAG,
                    "zoom-pane",
                    "--pane-id",
                    "12",
                    direction
                ]
            );
            assert!(!argv.iter().any(|arg| arg == "--toggle"), "{argv:?}");
        }
    }

    #[test]
    fn the_activate_invocation_targets_the_pane_by_id() {
        // Only the id reaches the command line; that the id came from a pane verified in this
        // tick is guaranteed one level up, by `Mux::activate`'s `VerifiedPane` parameter,
        // which nothing outside agentlemancer-core can mint.
        assert_eq!(
            strings(&activate_argv(PaneId::new(12))),
            [
                "cli",
                NO_AUTO_START_FLAG,
                "activate-pane",
                "--pane-id",
                "12"
            ]
        );
    }

    #[test]
    fn the_preview_invocation_reads_the_visible_screen_by_its_own_argv() {
        // R8: `--start-line 0` is what tells the preview's read from the engine's in the
        // e2e shim and in a trace; `--escapes` would hand styled bytes to the preview.
        let argv = strings(&preview_argv(PaneId::new(12)));
        assert_eq!(
            argv,
            [
                "cli",
                NO_AUTO_START_FLAG,
                "get-text",
                "--pane-id",
                "12",
                "--start-line",
                "0"
            ]
        );
        assert!(!argv.iter().any(|arg| arg == "--escapes"), "{argv:?}");
    }

    #[test]
    fn the_engine_screen_read_carries_no_start_line_so_the_two_reads_never_converge() {
        // R8: if the engine's read gained `--start-line` (or the preview's lost it), the
        // shim would count preview reads as engine screen crossings and vice versa.
        let engine = strings(&get_text_argv(PaneId::new(12)));
        assert_eq!(
            engine,
            ["cli", NO_AUTO_START_FLAG, "get-text", "--pane-id", "12"]
        );
        assert_ne!(engine, strings(&preview_argv(PaneId::new(12))));
    }

    #[test]
    fn a_spawned_pane_id_is_read_off_stdout() {
        assert_eq!(
            ok(
                parse_spawned_pane("9\n", &argv()),
                "parsing a spawned pane id"
            ),
            PaneId::new(9)
        );
    }

    #[test]
    fn a_spawn_that_printed_nothing_usable_is_reported_not_guessed() {
        for stdout in ["", "\n", "pane 9", "9 9"] {
            let error = failure(
                parse_spawned_pane(stdout, &argv()),
                &format!("parsing spawn output {stdout:?}"),
            );
            let (expected, _) = unparseable_parts(&error);
            assert!(expected.contains("decimal id"), "{expected}");
        }
    }

    #[test]
    fn a_configured_binary_is_used_verbatim() {
        let cli = WeztermCli::at(PathBuf::from("/opt/wezterm/bin/wezterm"));

        assert_eq!(cli.bin(), PathBuf::from("/opt/wezterm/bin/wezterm"));
    }

    #[test]
    fn the_not_found_report_names_every_candidate_and_the_remedy() {
        let error = WeztermNotFound {
            searched: vec![
                PathBuf::from("/usr/bin/wezterm"),
                PathBuf::from("/opt/homebrew/bin/wezterm"),
            ],
        };

        let message = error.to_string();
        assert!(message.contains("/usr/bin/wezterm"), "{message}");
        assert!(message.contains("/opt/homebrew/bin/wezterm"), "{message}");
        assert!(message.contains("WEZTERM_EXECUTABLE_DIR"), "{message}");
        assert!(message.contains("install WezTerm"), "the remedy: {message}");
    }

    #[test]
    fn the_call_bound_is_short_enough_for_a_one_second_tick() {
        const {
            assert!(
                CALL_TIMEOUT_MILLIS <= 5_000,
                "a hung mux must not wedge the poll loop"
            );
        }
    }
}
