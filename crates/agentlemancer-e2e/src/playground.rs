//! The **QA playground**: this crate's isolation, packaged as a sandbox that outlives the process
//! which created it, so a driver outside Rust — `gentle-qa`, and through it an adversarial QA agent —
//! can bring one up, poke at it across many separate command invocations, and tear it down.
//!
//! # Why this is not [`Harness`](crate::Harness)
//!
//! Everything that *makes* the sandbox is shared with the journeys and spelled exactly once:
//! `Layout` builds the temp tree, `build_env` builds the cleared environment,
//! `write_fixtures` writes both stub Harnesses, `write_mux_config` writes the private
//! mux's own `wezterm.lua`. What is not shared is *ownership*: a [`Harness`](crate::Harness) kills
//! its mux server and deletes its temp tree in `Drop`, which is exactly right for a test and
//! exactly wrong here — `gentle-qa up` must exit and leave the sandbox standing. So a [`Playground`]
//! **detaches**: it records everything a later invocation needs in a session file, and the only
//! place anything is ever killed or deleted is [`Playground::down`], against the pid and the root
//! that file names.
//!
//! # The prime test rule still holds, structurally
//!
//! The four doors [`crate::Harness`] closes are closed here by the same four mechanisms, and one
//! more is added because this code runs from a user's shell rather than from `cargo test`:
//!
//! * every child is started with [`Command::env_clear`] and `build_env`'s explicit environment,
//!   so an ambient `WEZTERM_UNIX_SOCKET`, `HOME`, or `AGENTLEMANCER_DATA_DIR` cannot leak in;
//! * `$WEZTERM_UNIX_SOCKET`, `$HOME`, `$XDG_*` and `$AGENTLEMANCER_DATA_DIR` all point inside the
//!   playground's own root;
//! * the recording [`GhStandIn`] is first on every child's `PATH`
//!   (R27), so nothing the playground starts can reach a real `gh`, the network, or the
//!   operator's token; [`Playground::attach`] refuses a root that does not hold one;
//! * [`Playground::up`] refuses to go on unless the mux answers with **exactly one pane**, the
//!   shape only a freshly started private server has;
//! * [`assert_sandboxed`] re-checks, on every single invocation including the attaching ones, that
//!   each of those variables really does resolve inside the root — a belt-and-braces guard that
//!   turns "we built it right" into "we verified it again just now";
//! * [`Playground::down`] refuses a root that does not carry the [`MARKER_FILE_NAME`] this module
//!   wrote, so a mistyped `--session` can never delete a directory the playground did not create.
//!
//! # Waiting
//!
//! Nothing here sleeps as an assertion. [`Playground::wait_for_text`] polls every
//! [`POLL_INTERVAL`] to a deadline and, on expiry, reports the last screen it saw rather than a
//! bare timeout.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

use agentlemancer_core::domain::HarnessKind;
use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    AgentResolution, GhStandIn, Layout, OMP_STUB_BIN_NAME, OPENCODE_STUB_BIN_NAME, POLL_INTERVAL,
    Pane, Placement, STUB_BIN_NAME, apply_env, build_env, find_wezterm_dir, is_executable,
    parse_pane, wezterm_candidates, write_fixtures, write_mux_config,
};

/// The session file [`Playground::up`] writes into its own root, and every later invocation reads.
pub const SESSION_FILE_NAME: &str = "qa-session.json";

/// The file whose presence proves a directory is a playground root this module created.
///
/// [`Playground::down`] deletes a tree; it deletes **only** a tree carrying this marker.
pub const MARKER_FILE_NAME: &str = ".agentlemancer-qa-playground";

/// The schema version written into (and demanded back out of) the session file.
///
/// `2` since wave 21: [`SessionState::detached`] was added, so a version-1 file — one `gentle-qa up`
/// wrote before this module could ever have started a paneless process — is refused rather than
/// silently read as "nothing detached", the same one-way-door discipline every other schema
/// change in this workspace gets.
pub const SESSION_FILE_VERSION: u32 = 2;

/// Overrides the agentlemancer binary the playground drives, ahead of the release/debug search.
pub const AGENTLEMANCER_BIN_VAR: &str = "GENTLE_QA_AGENTLEMANCER";

/// How long [`Playground::wait_for_text`] waits, absent an explicit override.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);

/// How long [`Playground::down`] gives the mux server to leave after `SIGTERM`.
const KILL_GRACE: Duration = Duration::from_secs(3);

/// Which stub Harness a playground pane is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StubHarness {
    /// The `claude` stub — emits real hook events through the real `agentlemancer hook claude`.
    Claude,
    /// The `opencode` stub — emits **no** events at all, so only `ps`/argv attribution sees it.
    Opencode,
    /// The `omp` stub — emits **no** events at all, like opencode, so only `ps`/argv
    /// attribution sees it.
    Omp,
}

impl StubHarness {
    /// Every stub Harness — for `gentle-qa`'s own refusal prose (L10),
    /// so a third stub is named there without a
    /// second edit, the same discipline `agentlemancer_core::domain::HarnessKind::ALL` holds the real
    /// production enum to.
    pub const ALL: [Self; 3] = [Self::Claude, Self::Opencode, Self::Omp];

    /// The token a user types for this harness, and the one printed back in every report.
    #[must_use]
    pub const fn token(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Opencode => "opencode",
            Self::Omp => "omp",
        }
    }

    /// The token, parsed. `None` for anything else — the caller phrases the refusal.
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "claude" => Some(Self::Claude),
            "opencode" => Some(Self::Opencode),
            "omp" => Some(Self::Omp),
            _ => None,
        }
    }

    /// The stub binary's file name on the fixtures' `PATH`.
    #[must_use]
    pub const fn bin_name(self) -> &'static str {
        match self {
            Self::Claude => STUB_BIN_NAME,
            Self::Opencode => OPENCODE_STUB_BIN_NAME,
            Self::Omp => OMP_STUB_BIN_NAME,
        }
    }

    /// The Harness this stub stands in for, spelled as agentlemancer's own reports spell it.
    ///
    /// Taken from the domain type rather than typed out here, so a rename over there breaks this
    /// rather than silently making every `doctor`-based wait time out.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Claude => HarnessKind::ClaudeCode.wire_name(),
            Self::Opencode => HarnessKind::Opencode.wire_name(),
            Self::Omp => HarnessKind::Omp.wire_name(),
        }
    }
}

/// What `gentle-qa` itself started in a pane — never a guess about a pane it did not create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaneRole {
    /// The agentlemancer sidebar under test: the one pane `keys` and `click` may ever address.
    Sidebar,
    /// A plain `/bin/sh` designated as the Portal with the real `gentle portal <pane-id>`.
    Portal,
    /// A stub Harness standing in for a Session.
    Agent {
        /// Which stub is running there.
        harness: StubHarness,
        /// The Session id it was started with — what the sidebar's Card is *about*.
        session: String,
    },
}

impl PaneRole {
    /// The one-line spelling used in every pane map.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Sidebar => "sidebar".to_owned(),
            Self::Portal => "portal".to_owned(),
            Self::Agent { harness, session } => {
                format!("agent {} {session}", harness.token())
            }
        }
    }
}

/// One pane the playground started, and what it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneEntry {
    /// The mux's own pane id.
    pub pane: u64,
    /// What `gentle-qa` started there.
    pub role: PaneRole,
}

/// One stub agent process [`Playground::spawn_agent_detached`] started with **no pane at all** —
/// the Detached shape (`reconcile`'s Rule Dt, CONTEXT.md "detached").
///
/// Recorded here because [`Playground::down`]'s ordinary teardown only ever closes panes: a
/// process with no pane is only ever reachable by its own pid, so it needs the same
/// identity-checked-before-signalled discipline [`SessionState::mux_pid`] gets — a pid recorded
/// hours ago is a reusable name, and `down` must prove, from this invocation's own reading of the
/// process table, that the pid still is the process this playground started before it is ever
/// sent a signal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetachedAgent {
    /// The pid [`Command::spawn`] returned. The stub is a `#!` script, and exec'ing one replaces
    /// the running image in place rather than forking again, so this is also the pid running as
    /// the `claude`-named interpreter, and the pid `claude_home/sessions/<pid>.json` is named for.
    pub pid: u32,
    /// The Session id this process's stub was started with.
    pub session: String,
}

/// Everything a later `gentle-qa` invocation needs to reach a running playground — the session file.
///
/// Deliberately every path in full and absolute: an invocation from another working directory,
/// hours later, must resolve the same tree, and a relative path would resolve somewhere else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionState {
    /// [`SESSION_FILE_VERSION`], refused when it is anything else.
    pub version: u32,
    /// The playground root — the temp tree holding the socket, `$HOME`, and the data dir.
    pub root: PathBuf,
    /// The directory `wezterm` and `wezterm-mux-server` were found in.
    pub wezterm_dir: PathBuf,
    /// The agentlemancer binary under test.
    pub agentlemancer: PathBuf,
    /// The private mux server's pid — the **only** process [`Playground::down`] ever kills.
    pub mux_pid: u32,
    /// The `arrivals.mode` this playground's `config.toml` was written with.
    pub arrivals_mode: String,
    /// How many stub Sessions have ever been started, so a new one's id never repeats an old one's
    /// even after that one ended.
    pub agents_created: u32,
    /// Every pane `gentle-qa` started, in creation order.
    pub panes: Vec<PaneEntry>,
    /// Every paneless stub agent process `gentle-qa` started — see [`DetachedAgent`].
    pub detached: Vec<DetachedAgent>,
}

/// What [`Playground::up`] should build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpOptions {
    /// How many live stub Sessions to start, each in its own tab.
    pub agents: u32,
    /// How many Dead Cards to leave behind — Sessions that really ran and really ended.
    pub dead: u32,
    /// Whether to write `arrivals.mode = "portal"` and designate a Portal pane.
    pub portal: bool,
    /// The size every pane of this playground starts at, or `None` for the harness's own 100x50.
    ///
    /// A whole playground at 24 columns is how the sidebar's narrow-width promises
    /// (`agentlemancer_ui::render::MIN_WIDTH`) are probed, and it has to be set here because the mux
    /// server decides a pane's size at spawn time.
    pub size: Option<(u16, u16)>,
    /// How long any single wait may take.
    pub timeout: Duration,
    /// `[theme] name = "<value>"` in the sandbox `config.toml`, or `None` to omit the key
    /// (`agentlemancer::config`'s own default, `cold_crypt`, then applies).
    ///
    /// Written **verbatim** — including a name no shipped theme answers to, deliberately: a
    /// bogus value is how `gentle-qa up --theme bogus` drives `agentlemancer::config`'s `[theme]`
    /// carve-out (`ADR-0014`'s Consequences, corrected by QA round 2 — `[theme]` degrades to
    /// that key's own default and agentlemancer *starts* rather than refusing, so this is no longer a
    /// startup-refusal path; `agentlemancer doctor`'s `theme.setting` row and the sidebar's own
    /// standing notice are what this drives now), which nothing else in this driver can reach.
    pub theme_name: Option<String>,
    /// `[theme] tier = "<value>"`, or `None` to omit the key. Same verbatim rule as
    /// [`Self::theme_name`].
    pub theme_tier: Option<String>,
    /// `[theme] per_state = <bool>`, or `None` to omit the key.
    pub theme_per_state: Option<bool>,
    /// Extra lines written **verbatim** inside the `[theme]` table, after `name`/`tier`/
    /// `per_state` — repeatable (`gentle-qa up --theme-line '<raw toml line>'`), in the order given.
    ///
    /// The residual instrument gap [`Self::theme_name`]'s "written verbatim" rule closes only
    /// half of: `--theme`/`--tier`/`--per-state` can drive an *unrecognized value* for a known
    /// key (a string this build does not ship, e.g. `--theme bogus`), but every one of them
    /// still writes a TOML value of the *right kind* — a quoted string, a bare boolean. A wrong
    /// **type** for a key (`per_state = "true"`, a string instead of a boolean) or an **unknown
    /// key** inside `[theme]` (`contrast = "more"`) could not be driven by this fixture at all
    /// before this field existed, even though `agentlemancer::config` has separate, tested behaviour
    /// for both (the `[theme]` carve-out's per-key fallback, and the unknown-key report). One raw
    /// line each closes that gap: `--theme-line 'per_state = "true"'`,
    /// `--theme-line 'contrast = "more"'`.
    pub theme_lines: Vec<String>,
    /// Sets `NO_COLOR=1` in the **sidebar process's own** child environment — nothing else the
    /// playground starts sees it, and it is not folded into `build_env`'s shared allow-list.
    ///
    /// That list stays closed on purpose: it is re-verified on *every* invocation by
    /// [`assert_sandboxed`], and every value in it exists because some door in the module docs
    /// names it. `NO_COLOR` opens no such door — it is a driver probe, not a hermeticity
    /// requirement — so it is composed into the one child that asked for it
    /// (`sidebar_shell_command`) rather than widening a list every other child would then also
    /// inherit.
    pub no_color: bool,
}

impl Default for UpOptions {
    fn default() -> Self {
        Self {
            agents: 0,
            dead: 0,
            portal: false,
            size: None,
            timeout: DEFAULT_TIMEOUT,
            theme_name: None,
            theme_tier: None,
            theme_per_state: None,
            theme_lines: Vec::new(),
            no_color: false,
        }
    }
}

/// The `config.toml` text [`Playground::up`] writes into the sandbox, built once so it can be
/// pinned by a unit test independent of a real mux server.
///
/// `arrivals_mode` is threaded in separately rather than read off `options` because it is
/// derived (`options.portal`), not itself a field — keeping this function's input the same shape
/// as the two things that decide the file's contents.
#[must_use]
fn config_toml_text(arrivals_mode: &str, options: &UpOptions) -> String {
    let mut text = format!("[arrivals]\nmode = \"{arrivals_mode}\"\n");
    let has_theme_key = options.theme_name.is_some()
        || options.theme_tier.is_some()
        || options.theme_per_state.is_some()
        || !options.theme_lines.is_empty();
    if has_theme_key {
        text.push_str("\n[theme]\n");
        if let Some(name) = &options.theme_name {
            let _ = writeln!(text, "name = \"{name}\"");
        }
        if let Some(tier) = &options.theme_tier {
            let _ = writeln!(text, "tier = \"{tier}\"");
        }
        if let Some(per_state) = options.theme_per_state {
            let _ = writeln!(text, "per_state = {per_state}");
        }
        // Verbatim, in the order given — see the field's own doc comment for why this exists.
        for line in &options.theme_lines {
            let _ = writeln!(text, "{line}");
        }
    }
    text
}

/// The sidebar pane's actual program line: never `agentlemancer` run directly — always wrapped in a
/// shell that outlives it.
///
/// The private mux server tears a pane down the instant its foreground process exits. With no
/// GUI client ever attached to this mux, `exit_behavior` (`WezTerm`'s "hold the pane open and show
/// the exit status" setting) is a *client-side rendering* feature with nothing here to act on —
/// measured live: a pane running `agentlemancer` directly, given a config that makes it refuse to
/// start, vanishes from `wezterm cli list` in well under one poll interval, taking every byte it
/// ever drew with it. That is exactly the pane a QA driver most needs to read (a bogus `[programs]`
/// path, an unrecognized `hints` value, or any other startup crash — **not** a bogus `--theme` any
/// more: the `[theme]` carve-out, `ADR-0014`, means that one degrades and starts instead), so the
/// pane's real, long-lived owner is a shell: it runs
/// agentlemancer to completion, prints its exit status, and only then hands the pane to an interactive
/// shell that never exits on its own. Whatever agentlemancer drew before it exited — its own stderr
/// included, since a startup refusal (an invalid `config.toml`, chief among them) exits before the
/// terminal is ever put in raw mode — stays on screen and reachable by `gentle-qa screen` for as long
/// as the playground stands, on the happy path exactly as before: agentlemancer runs, is read for
/// "q quit", and keeps running.
///
/// `no_color` composes `NO_COLOR=1` ahead of the invocation rather than through [`build_env`]'s
/// shared allow-list — see [`UpOptions::no_color`]'s doc comment for why that list stays closed.
#[must_use]
fn sidebar_shell_command(agentlemancer: &str, no_color: bool) -> String {
    let env_prefix = if no_color { "NO_COLOR=1 " } else { "" };
    format!(
        "{env_prefix}'{agentlemancer}'; status=$?; \
         printf '\\n[gentle-qa] agentlemancer exited %s\\n' \"$status\"; exec /bin/sh"
    )
}

/// Whether `text` — a captured pane screen — is agentlemancer's ready-to-drive first frame.
///
/// The ordinary shape is `agentlemancer_ui::render::FOOTER_HINT`, which ends in "q quit". But a
/// cosmetic value that did not take (`gentle-qa up --theme bogus`, `--theme-line 'mode = "loud"'`,
/// a bad `harnesses.cc.avatar`) drives the cosmetic carve-outs (`ADR-0014`,
/// `ADR-0051`): agentlemancer starts anyway, and a *standing notice* occupies the footer's text line
/// for as long as the notice stands, which is forever here — nothing in the sandbox ever clears it
/// (`agentlemancer_ui::render::footer_message`: the most severe notice's summary pre-empts the
/// hint, not the other way round). Gating readiness on "q quit" alone means that shape of first
/// frame can never be recognized as ready, and `up` times out even though the sidebar is up,
/// running, and perfectly readable.
///
/// Two shapes are recognized besides the hint, and nothing else:
///
/// - a line ending in "refused" — every `[theme]` value or theme-file refusal summary is the
///   literal tail `"<table> refused"` (`"theme refused"`), matched by shape so a third cosmetic
///   table needs no change here. A line is a fully-wrapped footer row: [`str::lines`], not a
///   substring search over the whole screen, so a `"refused"` written by a stub Harness onto its
///   own pane elsewhere in the mux could never be mistaken for the sidebar's own footer;
/// - one of `agentlemancer::config::Config::theme_notices`' summaries (`ADR-0051`): the invalid
///   mode and the head of an invalid or unknown harness
///   customization (its config path is the variable part, and a narrow pane cuts its tail). They
///   wrap, even mid-word, in a narrow pane, so they are compared with every whitespace character
///   removed from both sides.
///
/// Public so `crates/agentlemancer/tests/immersive_config.rs` can hold it to the notices the built
/// binary really writes, which this crate cannot name without depending on the binary.
#[must_use]
pub fn footer_is_ready(text: &str) -> bool {
    // Plain's hint and immersive's keycaps read `q quit`; ascii's keycaps `[q] quit`.
    text.contains("q quit")
        || text.contains("[q] quit")
        || text
            .lines()
            .any(|line| line.trim_end().ends_with("refused"))
        || shows_presentation_notice(text)
}

/// `config::Config::theme_notices`' summaries that stand in the footer: whole texts.
const PRESENTATION_NOTICES: [&str; 1] = ["invalid theme mode; using immersive"];

/// The summaries with a variable tail: an exact prefix and the head every config path of one has
/// (`theme.harnesses…`, the whole table's or a harness's or a field's). The path ends in
/// `; using default` / `; ignored`, which a narrow pane cuts off with an ellipsis (24 columns draws
/// `theme.harnesses.cc.avat…`), so the tail is not asked for.
const CUSTOMIZATION_NOTICES: [&str; 2] = [
    "invalid theme customization theme.harnesses",
    "unknown theme customization theme.harnesses",
];

/// Whether `text` holds one of the [`PRESENTATION_NOTICES`] or a [`CUSTOMIZATION_NOTICES`] prefix,
/// wrapping and indentation aside.
fn shows_presentation_notice(text: &str) -> bool {
    let squeeze =
        |value: &str| -> String { value.chars().filter(|c| !c.is_whitespace()).collect() };
    let screen = squeeze(text);
    PRESENTATION_NOTICES
        .iter()
        .chain(CUSTOMIZATION_NOTICES.iter())
        .any(|notice| screen.contains(&squeeze(notice)))
}

/// A running playground: a private mux, a real agentlemancer sidebar, and the stubs around it.
///
/// Holds no child handles and no [`tempfile::TempDir`] — that is the whole point. Dropping one
/// stops nothing and deletes nothing.
pub struct Playground {
    /// The `wezterm` binary every `wezterm cli` call goes through.
    wezterm: PathBuf,
    /// The environment every child is started with, ambient values excluded.
    env: BTreeMap<String, OsString>,
    /// How long a single wait may take.
    timeout: Duration,
    /// The session file's contents, rewritten whenever a pane is added.
    state: SessionState,
    /// [`AgentlemancerBinChoice::describe`]'s answer from the binary selection [`Self::up`] made —
    /// `None` for every other constructor, since the choice is not re-derived on attach (the
    /// binary a running playground drives is whatever its session file already names).
    bin_choice_report: Option<String>,
}

impl Playground {
    // -- lifecycle ----------------------------------------------------------------------

    /// [`Self::up`], but answering `Ok(None)` — rather than `Err` — when this machine cannot run
    /// it: no runnable login shell (`agentlemancer_system::login_shell::is_available`), or no
    /// `wezterm` + `wezterm-mux-server` pair.
    ///
    /// `crate::Harness::start_with`'s own two-gate skip convention (`ADR-0021`, D7 — "skip
    /// loudly without wezterm/wezterm-mux-server/zsh unless `AGENTLEMANCER_E2E_REQUIRE=1`", binding
    /// every journey in this crate, not only `Harness`-based ones), reproduced here rather than
    /// shared by refactoring `Harness::start_with` itself: that function is `Harness`'s own
    /// constructor and builds a `Harness`, not a `Playground` (design review round 2, DR4 — the
    /// login shell gate was missing from the first draft of this method entirely, checking only
    /// `wezterm`). The login shell is checked **first**, matching `start_with`'s own order, even
    /// though no code path in [`Self::up`] itself execs through it today (`Playground` always
    /// spawns stubs with [`AgentResolution::OnPath`], directly via `wezterm cli spawn` — see
    /// `ADR-0021` D4's own honest negative) — D7's own text names `/bin/zsh` as one of the three
    /// binaries every journey in this crate must skip loudly without, independent of whether that
    /// particular journey's own control flow happens to reach it, exactly as it already does for
    /// every `Harness`-based journey regardless of what each one actually spawns.
    ///
    /// [`crate::REQUIRE_VAR`] turns either skip into a failure, the same variable and the same
    /// meaning `crate::Harness::start_with` already gives it.
    ///
    /// # Errors
    ///
    /// See [`Self::up`] — every failure it can return once a login shell and a `WezTerm` pair are
    /// both known to be present — plus either missing-prerequisite error itself, when
    /// [`crate::REQUIRE_VAR`] is set to a non-empty value.
    pub fn up_or_skip(options: &UpOptions) -> Result<Option<Self>> {
        if !agentlemancer_system::login_shell::is_available() {
            let reason = format!(
                "no runnable login shell at {}: agentlemancer spawns every Summon and Resurrect \
                 through it (ADR-0010), so no journey here could exercise a real spawn",
                agentlemancer_system::login_shell::LOGIN_SHELL
            );
            if std::env::var_os(crate::REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
                bail!(
                    "{reason}; ${} is set, so this is a failure and not a skip",
                    crate::REQUIRE_VAR
                );
            }
            eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
            return Ok(None);
        }

        if find_wezterm_dir().is_none() {
            let searched = wezterm_candidates()
                .iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let reason = format!(
                "no `wezterm` + `wezterm-mux-server` pair found: expected both in ${}, on PATH, \
                 or in {}, found neither in any of [{searched}]",
                crate::WEZTERM_DIR_VAR,
                crate::MACOS_WEZTERM_DIR
            );
            if std::env::var_os(crate::REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
                bail!(
                    "{reason}; ${} is set, so this is a failure and not a skip",
                    crate::REQUIRE_VAR
                );
            }
            eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
            eprintln!(
                "agentlemancer-e2e: install WezTerm, or point ${} at its binaries; set ${}=1 to make \
                 this a failure instead",
                crate::WEZTERM_DIR_VAR,
                crate::REQUIRE_VAR
            );
            return Ok(None);
        }

        Self::up(options).map(Some)
    }

    /// Builds a whole sandbox and leaves it running: temp tree, fixtures, private mux server, an
    /// agentlemancer sidebar, and whatever [`UpOptions`] asked for around it.
    ///
    /// On any failure after the mux server started, the sandbox is torn down again before the
    /// error is returned — a half-built playground would be a leak nobody knows the name of — and
    /// the error carries the pane dump taken *before* teardown.
    ///
    /// # Errors
    ///
    /// No `WezTerm` pair on the machine, no built agentlemancer binary, any filesystem failure building
    /// the tree, a mux server that will not start or whose socket never answers, a socket that
    /// answers with something other than a fresh private mux, or a sidebar/stub that never reached
    /// its ready state inside the deadline.
    pub fn up(options: &UpOptions) -> Result<Self> {
        let wezterm_dir = find_wezterm_dir().ok_or_else(|| {
            let searched = wezterm_candidates()
                .iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            anyhow!(
                "no `wezterm` + `wezterm-mux-server` pair found; looked in [{searched}]. \
                 Install WezTerm, or point ${} at its binaries.",
                crate::WEZTERM_DIR_VAR
            )
        })?;
        let bin_choice = find_agentlemancer_bin()?;
        let agentlemancer = bin_choice.chosen.clone();

        let dir = tempfile::Builder::new()
            .prefix("agentlemancer-qa-")
            .tempdir()
            .context("a temp dir for the playground must be creatable")?;
        let root = std::fs::canonicalize(dir.path())
            .with_context(|| format!("resolving {}", dir.path().display()))?;
        // Kept on purpose: the sandbox has to outlive this process. `down` is the one deleter.
        let _ = dir.keep();

        let layout = Layout::new(&root);
        layout.create()?;
        std::fs::write(root.join(MARKER_FILE_NAME), MARKER_TEXT)
            .with_context(|| format!("writing the ownership marker in {}", root.display()))?;
        write_fixtures(&layout, &agentlemancer)?;
        // Appended *after* the config's own defaults, so a size given here wins over them — the
        // mux server decides a pane's size at spawn time, so this is the only place it can be set.
        let size = options.size.map_or_else(String::new, |(cols, rows)| {
            format!("config.initial_cols = {cols}\nconfig.initial_rows = {rows}\n")
        });
        write_mux_config(&layout, &size)?;

        // The playground is the sandbox made driveable by hand, so the stubs stay on `PATH`
        // exactly as every journey but `j8` has them (`AgentResolution::OnPath`).
        let env = build_env(&layout, &wezterm_dir, AgentResolution::OnPath);
        assert_sandboxed(&root, &env)?;

        let arrivals_mode = if options.portal {
            "portal"
        } else {
            "append-right"
        };
        let config_dir = layout.xdg_config().join("agentlemancer");
        std::fs::create_dir_all(&config_dir)
            .with_context(|| format!("creating {}", config_dir.display()))?;
        std::fs::write(
            config_dir.join("config.toml"),
            // The tests-only presentation (P7, ADR-0051): an invalid value fails here.
            crate::inject_presentation(
                &config_toml_text(arrivals_mode, options),
                crate::presentation_from_env()?,
            ),
        )
        .context("writing the playground's own config.toml")?;

        let mux_log = std::fs::File::create(layout.mux_log())
            .with_context(|| format!("creating {}", layout.mux_log().display()))?;
        let mux_errors = mux_log
            .try_clone()
            .context("the mux server's log handle must be cloneable")?;
        let mut command = Command::new(wezterm_dir.join("wezterm-mux-server"));
        command
            .arg("--config-file")
            .arg(layout.config())
            .stdin(Stdio::null())
            .stdout(Stdio::from(mux_log))
            .stderr(Stdio::from(mux_errors));
        apply_env(&mut command, &env);
        // Spawned and deliberately never waited on: when this process exits, the server is
        // reparented and keeps running, which is the whole reason this module exists.
        let mux = command
            .spawn()
            .with_context(|| format!("starting the mux server in {}", wezterm_dir.display()))?;

        let mut playground = Self {
            wezterm: wezterm_dir.join("wezterm"),
            env,
            timeout: options.timeout,
            state: SessionState {
                version: SESSION_FILE_VERSION,
                root: root.clone(),
                wezterm_dir,
                agentlemancer,
                mux_pid: mux.id(),
                arrivals_mode: arrivals_mode.to_owned(),
                agents_created: 0,
                panes: Vec::new(),
                detached: Vec::new(),
            },
            bin_choice_report: Some(bin_choice.describe()),
        };

        match playground.furnish(options) {
            Ok(()) => Ok(playground),
            Err(error) => {
                let dump = playground.pane_map().unwrap_or_default();
                let _ = playground.down();
                Err(error.context(format!(
                    "the playground could not be brought up, and has been torn down again. \
                     What the mux held at that moment:\n{dump}"
                )))
            }
        }
    }

    /// Everything `up` does *after* the mux answers — split out so a failure in any of it can be
    /// torn down by one caller rather than by five.
    fn furnish(&mut self, options: &UpOptions) -> Result<()> {
        self.await_private_mux()?;

        let work = Layout::new(&self.state.root).work();
        let agentlemancer = self.state.agentlemancer.to_string_lossy().into_owned();
        let command = sidebar_shell_command(&agentlemancer, options.no_color);
        let sidebar = self.spawn_pane(Placement::NewTab, &work, &["/bin/sh", "-c", &command])?;
        self.wait_for_text(
            sidebar,
            "agentlemancer's first frame (its footer)",
            footer_is_ready,
        )?;
        self.state.panes.push(PaneEntry {
            pane: sidebar,
            role: PaneRole::Sidebar,
        });

        if options.portal {
            let portal = self.spawn_pane(Placement::SplitOf(sidebar), &work, &["/bin/sh"])?;
            let said = self.run_agentlemancer(&["portal", &portal.to_string()])?;
            if !said.contains(&portal.to_string()) {
                bail!(
                    "`gentle portal {portal}` did not report the pane it recorded; it said: {said}"
                );
            }
            self.state.panes.push(PaneEntry {
                pane: portal,
                role: PaneRole::Portal,
            });
        }

        for _ in 0..options.agents {
            self.spawn_agent(StubHarness::Claude, false)?;
        }
        for _ in 0..options.dead {
            self.spawn_agent(StubHarness::Claude, true)?;
        }
        self.save()
    }

    /// Re-opens a playground from its session file, and proves its mux still answers.
    ///
    /// Nothing is started and nothing is written: this is the constructor every command but `up`
    /// and `down` uses. The sandbox guarantees are re-checked here rather than assumed from the
    /// file.
    ///
    /// # Errors
    ///
    /// Everything [`Self::attach_for_teardown`] refuses, a root holding no [`GhStandIn`] program
    /// (one built before the stand-in existed, whose children would fall through to a real
    /// `gh`), plus a mux socket that no longer answers — which is a hard error *here* because a
    /// `screen` or a `keys` against a dead mux has nothing to report but that fact.
    pub fn attach(session_file: &Path, timeout: Duration) -> Result<Self> {
        let playground = Self::attach_for_teardown(session_file, timeout)?;
        let gh = playground.gh().program();
        if !is_executable(&gh) {
            bail!(
                "the playground holds no stand-in gh at {}, so its children would reach a real \
                 `gh`; `gentle-qa down --session {}` it and bring up a fresh one",
                gh.display(),
                session_file.display()
            );
        }
        playground.panes().with_context(|| {
            format!(
                "the private mux for {} did not answer — it may already be down; \
                 `gentle-qa down --session {}` still works in that case and removes what is left",
                session_file.display(),
                session_file.display()
            )
        })?;
        Ok(playground)
    }

    /// [`Self::attach`] **without** the liveness probe — the constructor `down` uses.
    ///
    /// A playground whose mux has already died is exactly the case that most needs tearing down:
    /// its temp tree is still on disk, and a constructor that refused to open it would strand that
    /// tree forever with no command able to touch it. Every *other* guard still applies — the
    /// marker, the environment, the binaries — so this is one probe skipped, not a way in.
    ///
    /// # Errors
    ///
    /// A session file that cannot be read or parsed, one written by another version, a root that
    /// cannot be resolved or no longer carries the ownership marker, an environment that would
    /// resolve outside that root, or recorded binaries that are not executables.
    pub fn attach_for_teardown(session_file: &Path, timeout: Duration) -> Result<Self> {
        let text = std::fs::read_to_string(session_file).with_context(|| {
            format!(
                "reading the session file {} — `gentle-qa up` prints the path of the one it wrote",
                session_file.display()
            )
        })?;
        let mut state: SessionState = serde_json::from_str(&text)
            .with_context(|| format!("parsing {}", session_file.display()))?;
        if state.version != SESSION_FILE_VERSION {
            bail!(
                "{} was written by session-file version {}, and this `gentle-qa` speaks version {}: \
                 tear that playground down with the `gentle-qa` that made it, or start a fresh one",
                session_file.display(),
                state.version,
                SESSION_FILE_VERSION
            );
        }
        // Resolved before any check reads it, exactly as `up` resolves the root it creates. Every
        // guard below is a path comparison, and `Path::starts_with` compares components without
        // resolving them — so `/root/../elsewhere` would pass a `starts_with("/root")` test it has
        // no business passing. Canonicalizing here is what makes those comparisons mean what they
        // say (and `build_env` derives every value from this root, so none of them can carry a
        // `..` of its own).
        state.root = std::fs::canonicalize(&state.root).with_context(|| {
            format!(
                "resolving the playground root {} named by {} — if the tree is already gone, so \
                 is the playground",
                state.root.display(),
                session_file.display()
            )
        })?;
        check_marker(&state.root)?;
        check_binaries(&state)?;
        let layout = Layout::new(&state.root);
        let env = build_env(&layout, &state.wezterm_dir, AgentResolution::OnPath);
        assert_sandboxed(&state.root, &env)?;

        Ok(Self {
            wezterm: state.wezterm_dir.join("wezterm"),
            env,
            timeout,
            state,
            bin_choice_report: None,
        })
    }

    /// Closes every pane, stops every detached agent process, stops the private mux server, and
    /// removes the playground's tree.
    ///
    /// The one place in this crate that kills anything outside a test process — and it signals a
    /// pid only after **asking that pid who it is**.
    ///
    /// [`SessionState::mux_pid`] is a number recorded minutes or hours ago, and a pid is a reusable
    /// name: by the time `down` runs, that number may belong to something else entirely. The
    /// sibling [`crate::Harness`] cannot have that problem, because it signals through a live
    /// [`std::process::Child`] handle the kernel will not recycle; a session file has no handle to
    /// hold, so the identity has to be re-established. The discriminator is the one this tool
    /// itself created: the mux server was launched with `--config-file <root>/wezterm.lua`, a path
    /// inside a temp tree carrying this module's own marker, so a process whose command line names
    /// it can only be this playground's server ([`classify_mux_command`]). Anything else — a
    /// stranger, or no process at all — is **not signalled**, and the report says so.
    ///
    /// [`SessionState::detached`] gets the identical discipline
    /// (`Self::stop_detached_agent`): each recorded pid is re-identified from *this*
    /// invocation's own reading of the process table before anything is sent to it, because a
    /// paneless process has no pane to close it through — a signal, correctly identified first, is
    /// the only way `down` can ever reach one.
    ///
    /// Panes are *closed* through `wezterm cli kill-pane` rather than signalled, and before the
    /// server is stopped, for the reason [`crate::Harness`]'s own teardown documents: `wezterm cli`
    /// starts a server when the socket it was told to use is gone, and a still-running agentlemancer
    /// polling a dead socket would daemonize a replacement.
    ///
    /// The tree is removed either way. A mux, or a detached agent, that could not be identified or
    /// would not die is a line in the report — not a reason to strand a temp tree on the disk
    /// forever.
    ///
    /// # Errors
    ///
    /// A tree that carries no ownership marker (nothing is signalled and nothing is deleted), or a
    /// removal that failed.
    pub fn down(&self) -> Result<String> {
        check_marker(&self.state.root)?;
        let mut report = String::new();

        if let Ok(panes) = self.panes() {
            for pane in &panes {
                let _ = self.cli(&["kill-pane", "--pane-id", &pane.pane_id.to_string()]);
            }
            let _ = writeln!(report, "closed {} pane(s)", panes.len());
        }
        let deadline = Instant::now() + KILL_GRACE;
        while Instant::now() < deadline {
            match self.panes() {
                Ok(panes) if panes.is_empty() => break,
                Err(_) => break,
                Ok(_) => std::thread::sleep(POLL_INTERVAL),
            }
        }

        for agent in &self.state.detached {
            report.push_str(&self.stop_detached_agent(agent));
        }

        report.push_str(&self.stop_mux());

        std::fs::remove_dir_all(&self.state.root)
            .with_context(|| format!("removing {}", self.state.root.display()))?;
        let _ = writeln!(report, "removed {}", self.state.root.display());
        Ok(report)
    }

    /// [`Self::down`]'s signalling half: identify the pid, then stop it — or say why it was left
    /// alone. Never returns an error, because none of its outcomes is a reason to skip the removal.
    fn stop_mux(&self) -> String {
        let pid = self.state.mux_pid;
        let config = Layout::new(&self.state.root).config();
        let mut report = String::new();

        match self.mux_identity() {
            MuxIdentity::Gone => {
                let _ = writeln!(
                    report,
                    "mux server pid {pid} is not running; nothing was signalled"
                );
                return report;
            }
            MuxIdentity::Foreign { command } => {
                let _ = writeln!(
                    report,
                    "pid {pid} is NOT this playground's mux server any more — it is now {command:?}, \
                     which does not name {}. Nothing was signalled; that pid was reused, and \
                     killing a stranger is the one thing teardown must never do.",
                    config.display()
                );
                return report;
            }
            MuxIdentity::Ours => {}
        }

        match signal(pid, "TERM") {
            Ok(()) => {
                let _ = writeln!(report, "mux server pid {pid} asked to stop");
            }
            Err(error) => {
                let _ = writeln!(
                    report,
                    "mux server pid {pid} could not be signalled ({error:#}); it may have stopped \
                     between being identified and being asked"
                );
                return report;
            }
        }
        let deadline = Instant::now() + KILL_GRACE;
        while Instant::now() < deadline && signal(pid, "0").is_ok() {
            std::thread::sleep(POLL_INTERVAL);
        }
        // Re-identified before the harder signal, not merely re-probed for existence: the whole
        // point of the grace period is that the pid may have exited inside it, and a pid that
        // exited is a pid that may already have been handed to somebody else.
        match self.mux_identity() {
            MuxIdentity::Ours => {
                let _ = signal(pid, "KILL");
                let _ = writeln!(
                    report,
                    "mux server pid {pid} did not stop when asked and was killed"
                );
            }
            MuxIdentity::Gone => {}
            MuxIdentity::Foreign { command } => {
                let _ = writeln!(
                    report,
                    "pid {pid} stopped and was reused by {command:?} before the grace period ran \
                     out; it was left alone"
                );
            }
        }
        report
    }

    /// Asks the operating system what [`SessionState::mux_pid`] currently is.
    ///
    /// A failure to *ask* (no `ps`, an unreadable answer) is reported as
    /// [`MuxIdentity::Foreign`] rather than as this playground's own server: teardown's rule is
    /// that a pid is signalled only when its identity was **established**, and "the question could
    /// not be asked" is not an answer.
    fn mux_identity(&self) -> MuxIdentity {
        let config = Layout::new(&self.state.root).config();
        match process_command_line(self.state.mux_pid) {
            Ok(command) => classify_mux_command(&config, command.as_deref()),
            Err(error) => MuxIdentity::Foreign {
                command: format!("(its command line could not be read: {error:#})"),
            },
        }
    }

    /// [`Self::down`]'s detached-agent half — [`Self::stop_mux`]'s identical discipline, one
    /// [`DetachedAgent`] at a time: identify the pid fresh, then stop it, or say why it was left
    /// alone. Never returns an error, for the same reason `stop_mux` does not: none of its
    /// outcomes is a reason to skip the rest of teardown.
    fn stop_detached_agent(&self, agent: &DetachedAgent) -> String {
        let pid = agent.pid;
        let needle = detached_needle(&self.state.root, &agent.session);
        let mut report = String::new();

        match self.detached_identity(agent) {
            MuxIdentity::Gone => {
                let _ = writeln!(
                    report,
                    "detached agent pid {pid} (Session {}) is not running; nothing was signalled",
                    agent.session
                );
                return report;
            }
            MuxIdentity::Foreign { command } => {
                let _ = writeln!(
                    report,
                    "pid {pid} is NOT the detached agent this playground started for Session {} \
                     any more — it is now {command:?}, which does not name {needle:?}. Nothing \
                     was signalled; that pid was reused.",
                    agent.session
                );
                return report;
            }
            MuxIdentity::Ours => {}
        }

        match signal(pid, "TERM") {
            Ok(()) => {
                let _ = writeln!(
                    report,
                    "detached agent pid {pid} (Session {}) asked to stop",
                    agent.session
                );
            }
            Err(error) => {
                let _ = writeln!(
                    report,
                    "detached agent pid {pid} could not be signalled ({error:#}); it may have \
                     stopped between being identified and being asked"
                );
                return report;
            }
        }
        let deadline = Instant::now() + KILL_GRACE;
        while Instant::now() < deadline && signal(pid, "0").is_ok() {
            std::thread::sleep(POLL_INTERVAL);
        }
        // Re-identified before the harder signal, the same reason `stop_mux` re-identifies: the
        // pid may have exited inside the grace period, and an exited pid may already have been
        // handed to somebody else.
        match self.detached_identity(agent) {
            MuxIdentity::Ours => {
                let _ = signal(pid, "KILL");
                let _ = writeln!(
                    report,
                    "detached agent pid {pid} did not stop when asked and was killed"
                );
            }
            MuxIdentity::Gone => {}
            MuxIdentity::Foreign { command } => {
                let _ = writeln!(
                    report,
                    "pid {pid} stopped and was reused by {command:?} before the grace period ran \
                     out; it was left alone"
                );
            }
        }
        report
    }

    /// Asks the operating system what one [`DetachedAgent::pid`] currently is —
    /// [`Self::mux_identity`]'s sibling.
    fn detached_identity(&self, agent: &DetachedAgent) -> MuxIdentity {
        let needle = detached_needle(&self.state.root, &agent.session);
        match process_command_line(agent.pid) {
            Ok(command) => classify_by_command_line(&needle, command.as_deref()),
            Err(error) => MuxIdentity::Foreign {
                command: format!("(its command line could not be read: {error:#})"),
            },
        }
    }

    // -- what a driver reads ------------------------------------------------------------

    /// The path of this playground's session file — what every later invocation is given.
    #[must_use]
    pub fn session_file(&self) -> PathBuf {
        self.state.root.join(SESSION_FILE_NAME)
    }

    /// The session file's contents.
    #[must_use]
    pub const fn state(&self) -> &SessionState {
        &self.state
    }

    /// [`AgentlemancerBinChoice::describe`]'s answer, when this playground is the one that just made
    /// the choice (`Self::up`) — `None` on every attached playground, which drives whatever
    /// binary its session file already names.
    #[must_use]
    pub fn bin_choice_report(&self) -> Option<&str> {
        self.bin_choice_report.as_deref()
    }

    /// The folder every Session of this playground lives in — the Crypt the sidebar renders.
    #[must_use]
    pub fn work_dir(&self) -> PathBuf {
        Layout::new(&self.state.root).work()
    }

    /// The recording stand-in `gh` first on every child's `PATH` (R27), in this
    /// playground's own root: its argv log, its answer, its directory.
    #[must_use]
    pub fn gh(&self) -> GhStandIn {
        GhStandIn::at(&Layout::new(&self.state.root).gh_dir())
    }

    /// The pane map: one line per pane the mux holds, in pane-id order.
    ///
    /// The columns are the three things a person identifies a pane by — its **tab**, its
    /// **folder**, and its **occupant** — plus the geometry that makes "at the right edge"
    /// checkable without a GUI. `role` is what `gentle-qa` itself started there and nothing else: a
    /// pane agentlemancer created (a Resurrect, a Summon) is `role=unknown`, honestly, rather than
    /// guessed at.
    ///
    /// # Errors
    ///
    /// A `wezterm cli list` that failed or could not be parsed.
    pub fn pane_map(&self) -> Result<String> {
        let mut listing = self.listing()?;
        // Sorted by pane id, not left in the mux's own order: a pane that moves tabs moves in that
        // order too, and two pane maps a driver compares should differ only where the world did.
        listing.sort_by_key(|(pane, _)| pane.pane_id);
        let panes: Vec<Pane> = listing.iter().map(|(pane, _)| pane.clone()).collect();
        let mut report = String::from(
            "== panes ==  (pane / tab / window / left_col / active / role / folder / title)\n",
        );
        for (pane, folder) in &listing {
            let role = self
                .state
                .panes
                .iter()
                .find(|entry| entry.pane == pane.pane_id)
                .map_or_else(|| "unknown".to_owned(), |entry| entry.role.label());
            let _ = writeln!(
                report,
                "pane {:<4} tab {:<3} win {:<3} left {:<4} active={:<5} role={:<28} folder={} \
                 title={:?}",
                pane.pane_id,
                pane.tab_id,
                pane.window_id,
                pane.left_col,
                pane.is_active,
                role,
                folder.as_deref().unwrap_or("(none reported)"),
                pane.title,
            );
        }
        for entry in &self.state.panes {
            if !panes.iter().any(|pane| pane.pane_id == entry.pane) {
                let _ = writeln!(
                    report,
                    "pane {:<4} (gone — its pane closed)          role={}",
                    entry.pane,
                    entry.role.label()
                );
            }
        }
        Ok(report)
    }

    /// The pane the agentlemancer sidebar runs in — the only pane input is ever sent to.
    ///
    /// # Errors
    ///
    /// A session file with no sidebar entry, which can only mean it was written by something that
    /// is not this module.
    pub fn sidebar(&self) -> Result<u64> {
        self.state
            .panes
            .iter()
            .find(|entry| entry.role == PaneRole::Sidebar)
            .map(|entry| entry.pane)
            .ok_or_else(|| anyhow!("this session file names no sidebar pane"))
    }

    /// The visible text of one pane's screen, plain — no SGR/ANSI escapes.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli get-text` — most often a pane id that no longer exists.
    pub fn screen(&self, pane: u64) -> Result<String> {
        self.cli(&["get-text", "--pane-id", &pane.to_string()])
    }

    /// The same screen, with `wezterm cli get-text --escapes`: the raw SGR/ANSI a real terminal
    /// would have received, colour and style codes included.
    ///
    /// A second method rather than a flag on [`Self::screen`], because every other caller of
    /// `screen` — [`Self::wait_for_text`] chief among them — matches against plain text, and
    /// widening that signature would make every one of those call sites carry a `false` it never
    /// varies.
    ///
    /// # Errors
    ///
    /// See [`Self::screen`].
    pub fn screen_escaped(&self, pane: u64) -> Result<String> {
        self.cli(&["get-text", "--pane-id", &pane.to_string(), "--escapes"])
    }

    // -- what a driver does -------------------------------------------------------------

    /// Sends a decoded keyspec to the **sidebar**, in one write.
    ///
    /// One write is deliberate: everything a single `keys` invocation carries reaches agentlemancer's
    /// input as fast as a terminal can deliver it, which is what makes "rapid repeated keys" a
    /// probe a QA agent can actually run. Spacing keystrokes out is spelled the other way — one
    /// `gentle-qa keys` invocation each.
    ///
    /// # Errors
    ///
    /// A session with no sidebar, or a failed `wezterm cli send-text`.
    pub fn send_to_sidebar(&self, bytes: &str) -> Result<()> {
        let sidebar = self.sidebar()?;
        self.cli(&[
            "send-text",
            "--pane-id",
            &sidebar.to_string(),
            "--no-paste",
            bytes,
        ])?;
        Ok(())
    }

    /// Sends one scripted line to a stub Harness's pane and waits for that stub's own echo.
    ///
    /// Refuses any pane the session file does not record as an [`PaneRole::Agent`]: a QA agent
    /// interacts with agentlemancer, never with somebody else's shell.
    ///
    /// # Errors
    ///
    /// A pane that is not a recorded stub, a command the stub has no word for, a failed send, or
    /// an echo that never appeared inside the deadline (except for `end`, whose pane closes and
    /// which is therefore confirmed by the pane going away, and `screen`, which emits no echo at
    /// all — its effect is checked separately with `gentle-qa screen`).
    pub fn agent_command(&self, pane: u64, command: &str) -> Result<String> {
        let Some(entry) = self.state.panes.iter().find(|entry| entry.pane == pane) else {
            bail!(
                "pane {pane} is not one this playground started; `gentle-qa screen` prints the pane \
                 map, and only a `role=agent …` pane takes scripted commands"
            );
        };
        let PaneRole::Agent { harness, session } = &entry.role else {
            bail!(
                "pane {pane} is the playground's {} — scripted commands only go to a stub \
                 Harness's pane. Input for agentlemancer itself goes through `gentle-qa keys`/`gentle-qa click`.",
                entry.role.label()
            );
        };
        let expectation = stub_echo(*harness, command, session)?;

        self.cli(&[
            "send-text",
            "--pane-id",
            &pane.to_string(),
            "--no-paste",
            &format!("{command}\r"),
        ])?;

        match expectation {
            StubEcho::Line(needle) => {
                self.wait_for_text(pane, &format!("the stub's echo {needle:?}"), |text| {
                    text.contains(&needle)
                })?;
                Ok(format!("pane {pane} answered {needle:?}"))
            }
            StubEcho::PaneCloses => {
                self.wait_for(&format!("pane {pane} to close"), || {
                    Ok((!self.panes()?.iter().any(|found| found.pane_id == pane)).then_some(()))
                })?;
                Ok(format!("pane {pane} ended and closed"))
            }
            StubEcho::ScreenDrawn => Ok(format!(
                "pane {pane} sent {command:?}; it emits no echo — check its effect with \
                 `gentle-qa screen --pane {pane}`"
            )),
        }
    }

    /// Starts one more stub Session in the playground's own [`Self::work_dir`], and — when
    /// `dead` — ends it again so its Card is Dead.
    ///
    /// A thin delegator (`ADR-0021`, D3): every existing caller wants exactly this folder, and
    /// [`Self::spawn_agent_in`] carries the whole contract. This wrapper exists so none of them
    /// has to say `&self.work_dir()` themselves, and so a caller that does not care about the
    /// folder cannot be made to say so.
    ///
    /// # Errors
    ///
    /// See [`Self::spawn_agent_in`].
    pub fn spawn_agent(&mut self, harness: StubHarness, dead: bool) -> Result<String> {
        let work = self.work_dir();
        self.spawn_agent_in(harness, dead, &work)
    }

    /// Starts one more stub Session with its folder at `folder`, and — when `dead` — ends it
    /// again so its Card is Dead.
    ///
    /// A Dead Card here is a Session that **really ran and really ended**: the stub is started,
    /// prompted, observed on the sidebar, and then told to end. Nothing writes `state.json` behind
    /// the running agentlemancer's back, which is why a Card seeded this way cannot be quietly undone
    /// by agentlemancer's own next save.
    ///
    /// `folder` is passed straight through as the stub's own `cwd` (`ADR-0021`'s confirmed fact:
    /// the claude stub derives its transcript name, its `session` record's `cwd`, and every hook
    /// event's `cwd` from `$PWD` alone — no stub change was needed to make this possible). It need
    /// not be [`Self::work_dir`] or any descendant of it; a caller seeding a Session inside a git
    /// worktree built by [`crate::git_fixture::GitFixture`] passes that worktree's own path.
    ///
    /// This is this crate's previous `spawn_agent` body, unchanged in every other respect — only
    /// its one internal `let work = self.work_dir();` became this method's own `folder` parameter
    /// (`ADR-0021`, D3; design review round 1, DR2: kept as real, working code rather than a stub,
    /// since it is the body every one of [`Self::spawn_agent`]'s three pre-existing callers —
    /// Claude live, Claude dead, and Opencode — still runs, and no acceptance test in this arc
    /// exercises those three paths on its own).
    ///
    /// # Errors
    ///
    /// A failed spawn, a stub that never became ready, a Card that never reached the sidebar (at
    /// `folder`, not [`Self::work_dir`]), or (for `dead`) one that never went Dead. `dead` with
    /// [`StubHarness::Opencode`] is refused: the opencode stub writes nothing to any catalog, so an
    /// ended one leaves no Session behind to be Dead *about*.
    pub fn spawn_agent_in(
        &mut self,
        harness: StubHarness,
        dead: bool,
        folder: &Path,
    ) -> Result<String> {
        if dead && (harness == StubHarness::Opencode || harness == StubHarness::Omp) {
            bail!(
                "a Dead opencode or omp Card cannot be made this way: neither stub emits plugin \
                 events nor writes a catalog of its own, so once it ends there is no persisted \
                 Session left for a Card to be about. Use `--harness claude` for Dead Cards, or \
                 keep the Session alive."
            );
        }
        self.state.agents_created += 1;
        let session = format!("qa-{}", self.state.agents_created);

        let stub = Layout::new(&self.state.root)
            .fixtures()
            .join("bin")
            .join(harness.bin_name())
            .to_string_lossy()
            .into_owned();
        let argv: Vec<&str> = match harness {
            StubHarness::Claude => vec![&stub, "--e2e-session", &session],
            StubHarness::Opencode => vec![&stub, "--session", &session],
            StubHarness::Omp => vec![&stub, "--resume", &session],
        };
        let pane = self.spawn_pane(Placement::NewTab, folder, &argv)?;
        self.state.panes.push(PaneEntry {
            pane,
            role: PaneRole::Agent {
                harness,
                session: session.clone(),
            },
        });
        self.save()?;

        // The ready line is matched without its Session id, and every Card below is confirmed
        // through `doctor` rather than through the sidebar. Both for one reason: a playground may
        // be 24 columns wide (`UpOptions::size`), where a pane wraps the stub's ready line
        // mid-word and the sidebar truncates a Card title with an ellipsis — so a substring of
        // either is a wait that can never come true. `doctor` prints the Session id whole.
        match harness {
            StubHarness::Claude => {
                self.wait_for_text(pane, "the stub to be ready", |text| {
                    text.contains("fixture ready")
                })?;
                self.cli(&[
                    "send-text",
                    "--pane-id",
                    &pane.to_string(),
                    "--no-paste",
                    &format!("prompt qa session {session}\r"),
                ])?;
            }
            StubHarness::Opencode => {
                self.wait_for_text(pane, "the opencode stub to be ready", |text| {
                    text.contains("opencode fixture ready")
                })?;
                // The plugin's own `session.created`, through the real reporter. The stub emits
                // nothing on purpose (it exists to exercise argv attribution alone), and without
                // this event a freshly started opencode Session has no Card at all — its database
                // row does not exist yet and nothing else carries the Session's id and folder
                // (`agentlemancer_agents::opencode`'s own docs). So the playground plays the plugin's
                // part, and plays it through `agentlemancer hook opencode` rather than by writing the
                // event file itself: the format is a one-way door owned by its writer.
                self.hook_opencode(&session, "session.created")?;
            }
            StubHarness::Omp => {
                self.wait_for_text(pane, "the omp stub to be ready", |text| {
                    text.contains("omp fixture ready")
                })?;
            }
        }
        // Settled, not merely present: a claude Session's Card exists from its `SessionStart`, and
        // handing a QA driver a playground whose Cards are still mid-turn would make the first
        // thing they read a transient. `Idle` is where a prompted stub comes to rest; an opencode
        // Session has no state signal at all by design, so "the Card exists" is all there is.
        let settled = match harness {
            StubHarness::Claude => "state=Idle",
            StubHarness::Opencode | StubHarness::Omp => "state=",
        };
        self.wait_for_card(harness, &session, settled)?;

        if !dead {
            let note = match harness {
                StubHarness::Claude => format!("its Card is titled \"qa session {session}\""),
                StubHarness::Opencode => "its Card renders as the folder name, because opencode \
                     stores no title — `gentle-qa doctor --explain <id>` is where the Session id shows"
                    .to_owned(),
                StubHarness::Omp => "its Card renders as the folder name, because omp \
                     stores no title in the header — `gentle-qa doctor --explain <id>` is where the Session id shows"
                    .to_owned(),
            };
            return Ok(format!(
                "pane {pane}: {} Session {session} is live; {note}",
                harness.token()
            ));
        }
        self.agent_command(pane, "end")?;
        self.wait_for_card(harness, &session, "state=Dead")?;
        Ok(format!(
            "pane {pane} (now closed): {} Session {session} ran and ended — its Card is Dead",
            harness.token()
        ))
    }

    /// Spawns a **second** opencode process naming an *existing* Session — the Contested shape
    /// (`reconcile`'s Rule C, CONTEXT.md "Contested"). Two panes now each run a process whose argv
    /// carries `--session <existing>`, exactly the shape [`Self::spawn_agent`] already gives the
    /// first one, so the world genuinely has two bodies for one Session and the Card badges it
    /// rather than guessing which body is real; Jump, Call and Slay all refuse and name both
    /// panes.
    ///
    /// opencode only — argv attribution is the only channel that can tie a *process* to a
    /// *Session* rather than to a harness, and it deliberately excludes Claude Code
    /// (`ADR-0002`'s 2026-08-09 addendum, point 4): `claude --resume <id>` forks a new Session id,
    /// so the id on its command line names the predecessor, never the running process. This
    /// method has no `harness` parameter for that reason — there is only one harness it could
    /// ever be.
    ///
    /// `existing` is validated against the sandbox's own Catalog first, through the real
    /// `agentlemancer doctor` — mirroring the production guard the argv channel itself carries
    /// (`opencode::session_in_argv`'s own docs: "a session id matching no Catalog Session
    /// contributes nothing"). A typo'd id here would otherwise start a pane that argv-names
    /// nobody the world already knows about, and silently produce no badge at all rather than an
    /// error — exactly the silent-ghost outcome a QA driver must never get.
    ///
    /// # Errors
    ///
    /// `existing` names no Session `doctor` currently knows about (the error names every id it
    /// does know), a failed spawn, a stub that never became ready, or a Card that never actually
    /// turned Contested inside the deadline.
    pub fn spawn_agent_contested(&mut self, existing: &str) -> Result<String> {
        let report = self.doctor(Some(existing))?;
        if report.contains("no known session id starts with") {
            bail!(
                "{existing:?} names no Session this sandbox's own Catalog knows about — \
                 `spawn-agent --session-id` can only make an *existing* Session contested \
                 (mirroring the production guard: an id matching no Catalog Session contributes \
                 nothing, `ADR-0002`'s 2026-08-09 addendum). What `gentle-qa doctor` currently \
                 knows:\n{report}"
            );
        }

        let work = self.work_dir();
        let stub = Layout::new(&self.state.root)
            .fixtures()
            .join("bin")
            .join(StubHarness::Opencode.bin_name())
            .to_string_lossy()
            .into_owned();
        let pane = self.spawn_pane(Placement::NewTab, &work, &[&stub, "--session", existing])?;
        self.state.panes.push(PaneEntry {
            pane,
            role: PaneRole::Agent {
                harness: StubHarness::Opencode,
                session: existing.to_owned(),
            },
        });
        self.save()?;

        self.wait_for_text(pane, "the opencode stub to be ready", |text| {
            text.contains("opencode fixture ready")
        })?;
        self.wait_for_contested(existing)?;

        let claimants: Vec<u64> = self
            .state
            .panes
            .iter()
            .filter(|entry| {
                matches!(&entry.role, PaneRole::Agent { session, .. } if session == existing)
            })
            .map(|entry| entry.pane)
            .collect();
        Ok(format!(
            "pane {pane}: a second opencode process now names Session {existing} too — panes {} \
             both claim it; its Card should badge `contested` and refuse Jump/Call/Slay naming \
             both",
            claimants
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    /// Starts one stub Claude Code process with **no pane and no tty at all** — the Detached
    /// shape (`reconcile`'s Rule Dt, CONTEXT.md "detached"), the real-world case ADR-0006 was
    /// written from: a background or scripted agent with no controlling terminal.
    ///
    /// The process is the same `stub_source` script every other claude Card comes from, started
    /// with `--e2e-detached` (`crate::stub_source`'s own docs) so it idles in a plain sleep loop
    /// instead of waiting on a stdin nothing will ever write to. It is started directly —
    /// **never** through `wezterm cli spawn` — which is the only way to get a process with no
    /// pane at all; its `#!` interpreter is the same symlink named `claude` every other stub
    /// execs through (`Layout::interpreter`'s own docs), so the process still carries `claude` as
    /// `argv[0]` and is still recognized by
    /// `agentlemancer_agents::recognition::recognize_agent_process` however it is run — that
    /// recognition is what lets `agentlemancer::gather`'s tty-less widening
    /// carry it into a tick's snapshot at all (a machine runs hundreds of unrelated tty-less
    /// processes, and only a recognized one is worth the cost of carrying).
    ///
    /// Recognition alone is not liveness, though: `reconcile`'s Rule L1 also needs a *claimed*
    /// pid, the same way a real detached Claude Code does through Claude Code's own
    /// `sessions/<pid>.json` status file. This method writes that file itself, naming the pid
    /// [`Command::spawn`] returned (the same pid the interpreter keeps — a `#!` exec replaces the
    /// running image rather than forking again).
    ///
    /// The process's own `$WEZTERM_PANE` is never set (it is not started inside a pane), so the
    /// `SessionStart` hook it fires carries no pane claim either (`crate::reporter`'s own
    /// controlling-terminal guard would have stripped one anyway) — the Card is alive with no
    /// pane from the very first tick, never briefly placed and then evicted.
    ///
    /// Claude Code only: opencode's own detached shape would go through the argv channel instead
    /// (`Self::spawn_agent_contested`'s sibling channel), which this fixture does not build —
    /// Claude Code is the real-world case this method exists for.
    ///
    /// # Errors
    ///
    /// A failed spawn, a failed write of the status file, or a Card that never actually turned
    /// Detached inside the deadline.
    pub fn spawn_agent_detached(&mut self) -> Result<String> {
        self.state.agents_created += 1;
        let session = format!("qa-{}", self.state.agents_created);
        let work = self.work_dir();
        let layout = Layout::new(&self.state.root);
        let stub = layout.fixtures().join("bin").join(STUB_BIN_NAME);

        let mut command = Command::new(&stub);
        command
            .arg("--e2e-session")
            .arg(&session)
            .arg("--e2e-detached")
            .current_dir(&work)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Its own process group: a signal aimed at whatever foreground group `gentle-qa` itself
            // sits in must never reach a process that is supposed to survive until `down` says
            // otherwise.
            .process_group(0);
        apply_env(&mut command, &self.env);
        let child = command
            .spawn()
            .with_context(|| format!("starting the detached stub {}", stub.display()))?;
        let pid = child.id();

        let status_dir = layout
            .claude_home()
            .join(agentlemancer_agents::claude_code::STATUS_DIR_NAME);
        std::fs::create_dir_all(&status_dir)
            .with_context(|| format!("creating {}", status_dir.display()))?;
        let status_path = status_dir.join(format!(
            "{pid}.{}",
            agentlemancer_agents::claude_code::STATUS_EXTENSION
        ));
        std::fs::write(
            &status_path,
            serde_json::json!({ "sessionId": session }).to_string(),
        )
        .with_context(|| format!("writing {}", status_path.display()))?;

        self.state.detached.push(DetachedAgent {
            pid,
            session: session.clone(),
        });
        self.save()?;

        self.wait_for_detached(&session)?;

        Ok(format!(
            "pid {pid}: a claude Session {session} is now alive with no pane and no tty at all — \
             its Card should badge `detached`, refuse Jump/Call, and needs `gentle-qa down` (never a \
             raw `kill`) to clean up"
        ))
    }

    /// Waits until `agentlemancer doctor --explain <session>` reports its Card contested — the
    /// [`Self::spawn_agent_contested`] settle condition, split out as [`Self::wait_for_card`]'s
    /// sibling so it can be a `&self` method a `&mut self` caller invokes as a plain statement
    /// rather than a closure that would need to capture `self` twice over.
    fn wait_for_contested(&self, session: &str) -> Result<()> {
        self.wait_for(&format!("doctor to report {session:?} contested"), || {
            Ok(self
                .doctor(Some(session))?
                .contains("contested: panes")
                .then_some(()))
        })
    }

    /// [`Self::wait_for_contested`]'s sibling for [`Self::spawn_agent_detached`]'s settle
    /// condition — `doctor`'s own exact wording for Rule Dt (`crates/agentlemancer/src/doctor.rs`).
    fn wait_for_detached(&self, session: &str) -> Result<()> {
        self.wait_for(&format!("doctor to report {session:?} detached"), || {
            Ok(self
                .doctor(Some(session))?
                .contains("detached: alive with no terminal of its own")
                .then_some(()))
        })
    }

    /// Waits until `agentlemancer doctor --explain <session>` reports a Card for that Session whose
    /// `Derived` line carries `needle` — `"state="` for "it exists at all", `"state=Dead"` for one
    /// particular verdict.
    ///
    /// The id-based confirmation the rest of this module leans on. `doctor` is a whole real tick
    /// against the real ports, and it prints Session ids and states in full at any pane width,
    /// where the sidebar renders titles that wrap and truncate.
    fn wait_for_card(&self, harness: StubHarness, session: &str, needle: &str) -> Result<()> {
        let derived = format!("{} / {session}: {needle}", harness.wire_name());
        self.wait_for(&format!("doctor to report {derived:?}"), || {
            Ok(self.doctor(Some(session))?.contains(&derived).then_some(()))
        })
    }

    /// Appends one opencode-shaped plugin event through the **real** `agentlemancer hook opencode`.
    ///
    /// The plugin's own four-field payload (`type`/`session`/`directory`/`pane`), minus the pane:
    /// that field is `$WEZTERM_PANE` forwarded from inside the Session's own process, which this
    /// one is not, and a pane claimed from outside is the exact dishonesty the reporter's
    /// controlling-terminal guard exists to prevent. The Card's pane is attributed from the
    /// process table instead, which is where a real resumed opencode Session's comes from anyway.
    fn hook_opencode(&self, session: &str, kind: &str) -> Result<()> {
        let payload = serde_json::json!({
            "type": kind,
            "session": session,
            "directory": self.work_dir().to_string_lossy(),
        });
        let mut command = Command::new(&self.state.agentlemancer);
        command
            .arg("hook")
            .arg("opencode")
            .arg("--events-root")
            .arg(Layout::new(&self.state.root).events())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_env(&mut command, &self.env);
        let mut child = command.spawn().with_context(|| {
            format!(
                "running {} hook opencode",
                self.state.agentlemancer.display()
            )
        })?;
        {
            let stdin = child
                .stdin
                .as_mut()
                .ok_or_else(|| anyhow!("the reporter's stdin must be a pipe"))?;
            stdin
                .write_all(payload.to_string().as_bytes())
                .context("writing the plugin payload")?;
        }
        let output = child.wait_with_output().context("awaiting the reporter")?;
        // The reporter exits 0 by contract, fire-and-forget, so stderr is the only place a
        // refusal can show.
        let complaint = String::from_utf8_lossy(&output.stderr);
        if complaint.trim().is_empty() {
            return Ok(());
        }
        bail!("the reporter refused the {kind} payload for {session}: {complaint}")
    }

    /// Runs `agentlemancer doctor` against this sandbox and returns its stdout.
    ///
    /// # Errors
    ///
    /// A binary that could not be run. `doctor` itself always exits 0 by contract, degraded
    /// readings included, so a non-zero status is reported verbatim rather than interpreted.
    pub fn doctor(&self, explain: Option<&str>) -> Result<String> {
        match explain {
            Some(prefix) => self.run_agentlemancer(&["doctor", "--explain", prefix]),
            None => self.run_agentlemancer(&["doctor"]),
        }
    }

    // -- plumbing -----------------------------------------------------------------------

    /// Writes the session file. Called after anything that changes what a later invocation needs.
    fn save(&self) -> Result<()> {
        let text =
            serde_json::to_string_pretty(&self.state).context("rendering the session file")?;
        std::fs::write(self.session_file(), text)
            .with_context(|| format!("writing {}", self.session_file().display()))
    }

    /// Runs one `wezterm cli` subcommand against the private mux and returns its stdout.
    ///
    /// `--no-auto-start` for the reason [`crate::Harness::cli`] gives: a vanished socket must be
    /// an error, never a freshly started server nobody set up.
    ///
    /// # Errors
    ///
    /// The invocation, its status, and its stderr verbatim.
    pub fn cli(&self, args: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.wezterm);
        command.arg("cli").arg("--no-auto-start").args(args);
        apply_env(&mut command, &self.env);
        let output = command.output().with_context(|| {
            format!("running {} cli {}", self.wezterm.display(), args.join(" "))
        })?;
        if !output.status.success() {
            bail!(
                "`wezterm cli {}` failed with {}: {}",
                args.join(" "),
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Every pane the private mux currently holds.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli list`, or output that is not the JSON array of pane objects.
    pub fn panes(&self) -> Result<Vec<Pane>> {
        let stdout = self.cli(&["list", "--format", "json"])?;
        let value: serde_json::Value = serde_json::from_str(&stdout)
            .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
        let entries = value
            .as_array()
            .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
        entries.iter().map(parse_pane).collect()
    }

    /// Every pane, each paired with the folder the mux reports for it.
    ///
    /// The folder is deliberately *not* a field of [`Pane`]: that type is the journeys' assertion
    /// surface, where a missing field must be a refusal (`parse_pane`), while a pane's `cwd` is a
    /// best-effort answer the mux may have none of — a remote host, or a pane that never reported
    /// one. Absent here means [`None`], never a guessed path.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli list`, or output that is not the JSON array of pane objects.
    fn listing(&self) -> Result<Vec<(Pane, Option<String>)>> {
        let stdout = self.cli(&["list", "--format", "json"])?;
        let value: serde_json::Value = serde_json::from_str(&stdout)
            .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
        let entries = value
            .as_array()
            .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
        entries
            .iter()
            .map(|entry| {
                let pane = parse_pane(entry)?;
                let folder = entry
                    .get("cwd")
                    .and_then(serde_json::Value::as_str)
                    .map(strip_file_url);
                Ok((pane, folder))
            })
            .collect()
    }

    /// Runs the agentlemancer binary under test with this playground's own environment.
    ///
    /// # Errors
    ///
    /// A binary that could not be run, or one that exited non-zero (with its stderr carried in).
    pub fn run_agentlemancer(&self, args: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.state.agentlemancer);
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_env(&mut command, &self.env);
        let output = command
            .output()
            .with_context(|| format!("running {} {args:?}", self.state.agentlemancer.display()))?;
        if !output.status.success() {
            bail!(
                "`agentlemancer {args:?}` exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Starts `argv` in a new pane of the private mux, in `cwd`, and answers its pane id.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli spawn`/`split-pane`, or output that is not a pane id.
    pub fn spawn_pane(&self, placement: Placement, cwd: &Path, argv: &[&str]) -> Result<u64> {
        let cwd = cwd.to_string_lossy().into_owned();
        let anchor;
        let mut invocation: Vec<&str> = match placement {
            Placement::NewTab => vec!["spawn", "--pane-id", "0"],
            Placement::NewWindow => vec!["spawn", "--new-window"],
            Placement::SplitOf(pane) => {
                anchor = pane.to_string();
                vec!["split-pane", "--pane-id", &anchor, "--top-level", "--right"]
            }
            Placement::SidebarOf(pane) => {
                anchor = pane.to_string();
                vec![
                    "split-pane",
                    "--pane-id",
                    &anchor,
                    "--left",
                    "--cells",
                    "40",
                ]
            }
        };
        invocation.extend(["--cwd", &cwd, "--"]);
        invocation.extend(argv);
        let stdout = self.cli(&invocation)?;
        stdout
            .trim()
            .parse()
            .with_context(|| format!("expected a pane id on stdout, found {stdout:?}"))
    }

    /// Polls `probe` every [`POLL_INTERVAL`] until it answers `Some`, or the deadline passes.
    ///
    /// # Errors
    ///
    /// The expectation and the deadline, when the condition never came true.
    pub fn wait_for<T>(
        &self,
        what: &str,
        mut probe: impl FnMut() -> Result<Option<T>>,
    ) -> Result<T> {
        let deadline = Instant::now() + self.timeout;
        loop {
            let last = match probe() {
                Ok(Some(found)) => return Ok(found),
                Ok(None) => None,
                Err(error) => Some(error),
            };
            if Instant::now() >= deadline {
                let detail = match last {
                    Some(error) => format!("; the last probe failed with: {error:#}"),
                    None => String::new(),
                };
                bail!(
                    "timed out after {:?} waiting for {what}{detail}",
                    self.timeout
                );
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    /// Waits until one pane's screen satisfies `matches`, and answers the text that did.
    ///
    /// On expiry the failure carries the **last screen seen**, so a timeout says what the pane
    /// looked like rather than only that time ran out.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_text(
        &self,
        pane: u64,
        what: &str,
        mut matches: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        let deadline = Instant::now() + self.timeout;
        // Deliberately uninitialized: both arms below assign before anything reads it, and an
        // initial empty screen would be a value nothing ever looks at.
        let mut last: String;
        loop {
            match self.screen(pane) {
                Ok(text) => {
                    if matches(&text) {
                        return Ok(text);
                    }
                    last = text;
                }
                Err(error) => last = format!("(pane {pane} could not be read: {error:#})"),
            }
            if Instant::now() >= deadline {
                bail!(
                    "timed out after {:?} waiting for {what} on pane {pane}. \
                     The last screen seen there:\n{last}",
                    self.timeout
                );
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    /// Blocks until the private mux answers, and **proves it is the private one**.
    ///
    /// A freshly started `wezterm-mux-server` has exactly one pane — its own initial one — so any
    /// other count means the socket is not this playground's, and nothing is spawned, sent, or
    /// killed. [`crate::Harness::start`]'s own proof, kept verbatim because the risk is identical
    /// and larger here: this code runs from a user's own terminal.
    fn await_private_mux(&self) -> Result<()> {
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Ok(panes) = self.panes()
                && !panes.is_empty()
            {
                if panes.len() > 1 {
                    bail!(
                        "refusing to go on: `wezterm cli` answered with {} panes where a freshly \
                         started private mux server has exactly one, so the socket at {} is not \
                         this playground's. Nothing has been spawned, sent, or killed. \
                         Found: {panes:#?}",
                        panes.len(),
                        Layout::new(&self.state.root).socket().display(),
                    );
                }
                return Ok(());
            }
            if Instant::now() >= deadline {
                let log = std::fs::read_to_string(Layout::new(&self.state.root).mux_log())
                    .unwrap_or_default();
                bail!(
                    "the private mux server never answered on {}. Its log:\n{log}",
                    Layout::new(&self.state.root).socket().display()
                );
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }
}

/// Turns the mux's `file://host/path` spelling of a pane's folder into the path a person reads.
///
/// Anything that is not a `file://` URL is answered verbatim: a remote pane's `ssh://…` is a true
/// thing to print, and rewriting it into a local-looking path would be a lie about where it is.
#[must_use]
pub fn strip_file_url(cwd: &str) -> String {
    match cwd.strip_prefix("file://") {
        // What is left is `host/path`, with an empty host for a local pane; the path starts at
        // the first `/`.
        Some(rest) => match rest.find('/') {
            Some(at) => rest[at..].to_owned(),
            None => cwd.to_owned(),
        },
        None => cwd.to_owned(),
    }
}

/// What a stub prints back when it has carried out one scripted line.
enum StubEcho {
    /// The line to wait for on the stub's own screen.
    Line(String),
    /// Nothing to wait for on screen: the stub exits and its pane closes.
    PaneCloses,
    /// Nothing is printed at all: the whole effect is the file drawn onto the pane's own screen
    /// (`ADR-0013`), which is checked separately with `gentle-qa screen --pane <id>`, never by an
    /// echo here.
    ScreenDrawn,
}

/// The stub script vocabulary, per harness — the *existing* one
/// ([`crate::stub_source`], [`crate::opencode_stub_source`]), never a word invented here.
fn stub_echo(harness: StubHarness, command: &str, session: &str) -> Result<StubEcho> {
    let (verb, rest) = command.split_once(' ').unwrap_or((command, ""));
    match (harness, verb) {
        (StubHarness::Claude, "prompt") if !rest.is_empty() => {
            Ok(StubEcho::Line(format!("idle after {rest}")))
        }
        (StubHarness::Claude, "busy") if !rest.is_empty() => {
            Ok(StubEcho::Line(format!("working on {rest}")))
        }
        (StubHarness::Claude, "tool") if !rest.is_empty() => {
            Ok(StubEcho::Line(format!("e2e: tool {rest}")))
        }
        (StubHarness::Claude, "ask") if rest.is_empty() => {
            Ok(StubEcho::Line("e2e: asking".to_owned()))
        }
        (StubHarness::Claude, "permission") if rest.is_empty() => {
            Ok(StubEcho::Line("e2e: permission requested".to_owned()))
        }
        (StubHarness::Claude, "screen") if !rest.is_empty() => Ok(StubEcho::ScreenDrawn),
        (StubHarness::Claude, "wipe") if rest.is_empty() => {
            Ok(StubEcho::Line("e2e: wiped".to_owned()))
        }
        (StubHarness::Claude, "burst") => {
            let (count, name) = rest.split_once(' ').unwrap_or(("", ""));
            if count.parse::<u32>().is_err() || name.is_empty() {
                bail!("`burst` takes a count and a tool name: `burst 40 Bash`, found {command:?}");
            }
            Ok(StubEcho::Line(format!("burst {count} {name} done")))
        }
        (StubHarness::Claude | StubHarness::Opencode | StubHarness::Omp, "end")
            if rest.is_empty() =>
        {
            Ok(StubEcho::PaneCloses)
        }
        (StubHarness::Claude, _) => bail!(
            "the claude stub has no word {verb:?}. Its whole vocabulary: \
             `prompt <text>`, `busy <text>`, `tool <name>`, `ask`, `permission`, \
             `burst <n> <name>`, `screen <path>`, `wipe`, `end` (session {session})"
        ),
        (StubHarness::Opencode, _) => bail!(
            "the opencode stub has one word, `end` — it emits no events at all on purpose \
             (ADR-0002's addendum), so there is nothing else to drive it with (session {session})"
        ),
        (StubHarness::Omp, _) => bail!(
            "the omp stub has one word, `end` — it emits no events at all on purpose, \
             so there is nothing else to drive it with (session {session})"
        ),
    }
}

// -- terminal focus reports -----------------------------------------------------------------

/// `CSI I` — what a terminal sends when it gains keyboard focus, and the bytes `terminal.rs`
/// parses as `Event::FocusGained` (`crossterm`, enabled by `EnableFocusChange` at startup).
///
/// Delivered exactly like a keyspec ([`Playground::send_to_sidebar`]): one `wezterm cli
/// send-text --no-paste` write, no trailing newline — a focus report is not a line of input, and
/// appending one would be a byte the real terminal never sends.
pub const FOCUS_GAINED_BYTES: &str = "\u{1b}[I";

/// `CSI O` — a terminal losing keyboard focus, parsed as `Event::FocusLost`. See
/// [`FOCUS_GAINED_BYTES`].
pub const FOCUS_LOST_BYTES: &str = "\u{1b}[O";

// -- the keyspec ---------------------------------------------------------------------------

/// The named keys a keyspec word may be, and the bytes a terminal delivers for each.
///
/// The single source for both [`decode_key`] and the `gentle-qa keys` help text, so the documented
/// vocabulary cannot drift from the accepted one.
pub const KEY_NAMES: &[(&str, &str)] = &[
    ("enter", "\r"),
    ("return", "\r"),
    ("esc", "\u{1b}"),
    ("escape", "\u{1b}"),
    ("tab", "\t"),
    ("backspace", "\u{7f}"),
    ("space", " "),
    ("up", "\u{1b}[A"),
    ("down", "\u{1b}[B"),
    ("right", "\u{1b}[C"),
    ("left", "\u{1b}[D"),
    ("shift+up", "\u{1b}[1;2A"),
    ("shift+down", "\u{1b}[1;2B"),
];

/// The literal-escape prefix: `lit:enter` types the five letters rather than pressing Enter.
pub const LITERAL_PREFIX: &str = "lit:";

/// Turns one keyspec word into the bytes a terminal delivers for it.
///
/// The rule, in order: a [`LITERAL_PREFIX`] word is its own remainder verbatim; a word in
/// [`KEY_NAMES`] (case-insensitively) is that key; `ctrl+<letter>` is that control code; anything
/// else is typed character by character, exactly as written.
///
/// # Errors
///
/// A `ctrl+` word whose remainder is not a single ASCII letter — the only shape that is *almost*
/// a named key and would otherwise be typed as text, which is the one silent surprise worth
/// refusing.
pub fn decode_key(word: &str) -> Result<String> {
    if let Some(literal) = word.strip_prefix(LITERAL_PREFIX) {
        return Ok(literal.to_owned());
    }
    let lower = word.to_ascii_lowercase();
    if let Some((_, bytes)) = KEY_NAMES.iter().find(|(name, _)| *name == lower) {
        return Ok((*bytes).to_owned());
    }
    if let Some(rest) = lower.strip_prefix("ctrl+") {
        let mut chars = rest.chars();
        return match (chars.next(), chars.next()) {
            (Some(letter), None) if letter.is_ascii_alphabetic() => {
                let code = (letter.to_ascii_lowercase() as u8) - b'a' + 1;
                Ok(char::from(code).to_string())
            }
            _ => bail!(
                "`ctrl+` takes one ASCII letter, found {word:?} — write `lit:{word}` to type it \
                 as text instead"
            ),
        };
    }
    Ok(word.to_owned())
}

/// Decodes a whole keyspec — several words, concatenated into one write.
///
/// # Errors
///
/// See [`decode_key`], or an empty keyspec (which would send nothing and report success, the one
/// outcome a driver must never mistake for "the key did nothing").
pub fn decode_keyspec(words: &[String]) -> Result<String> {
    if words.is_empty() {
        bail!("no keys given: `gentle-qa keys` needs at least one word");
    }
    let mut bytes = String::new();
    for word in words {
        bytes.push_str(&decode_key(word)?);
    }
    Ok(bytes)
}

/// Renders bytes the way a report should show them: printable characters as themselves, everything
/// else as an escape.
#[must_use]
pub fn show_bytes(bytes: &str) -> String {
    let mut shown = String::new();
    for ch in bytes.chars() {
        match ch {
            '\r' => shown.push_str("\\r"),
            '\n' => shown.push_str("\\n"),
            '\t' => shown.push_str("\\t"),
            '\u{1b}' => shown.push_str("\\e"),
            '\u{7f}' => shown.push_str("\\x7f"),
            other if (other as u32) < 0x20 => {
                let _ = write!(shown, "\\x{:02x}", other as u32);
            }
            other => shown.push(other),
        }
    }
    shown
}

// -- the mouse -----------------------------------------------------------------------------

/// Which button a synthesized click presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickButton {
    /// Left — select; on the selected agent, arm it; on the armed one, as `enter` (agentlemancer's own
    /// key map, `ADR-0035` Y4).
    Left,
    /// Right — select, then come here.
    Right,
}

/// The SGR mouse report a terminal sends for one click, press and release.
///
/// Written by hand because the bytes are injected straight into the pane's pty: `wezterm cli
/// send-text` delivers input, and nothing on that path encodes a mouse. SGR (`CSI < b ; col ; row
/// M`) is the encoding `crossterm` parses, its coordinates are 1-based where `crossterm`'s events
/// are 0-based, and `ctrl` is the +16 modifier bit — so `row`/`col` here are the 0-based cells
/// agentlemancer's own hit-testing works in, and the conversion happens once, here.
#[must_use]
pub fn mouse_report(row: u16, col: u16, button: ClickButton, ctrl: bool) -> String {
    let code = match button {
        ClickButton::Left => 0,
        ClickButton::Right => 2,
    } + u16::from(ctrl) * 16;
    let (x, y) = (col.saturating_add(1), row.saturating_add(1));
    format!("\u{1b}[<{code};{x};{y}M\u{1b}[<{code};{x};{y}m")
}

// -- guards --------------------------------------------------------------------------------

/// What [`MARKER_FILE_NAME`] contains — prose, so a human who finds one knows what it is.
const MARKER_TEXT: &str = "This directory is an agentlemancer QA playground (crates/agentlemancer-e2e, \
                           `gentle-qa`). It holds a private WezTerm socket, a private $HOME, and a \
                           private agentlemancer data dir. `gentle-qa down --session <root>/qa-session.json\
                           ` removes it.\n";

/// Refuses a root that this module did not create.
fn check_marker(root: &Path) -> Result<()> {
    if root.join(MARKER_FILE_NAME).is_file() {
        return Ok(());
    }
    bail!(
        "{} carries no {MARKER_FILE_NAME}, so it is not a playground this tool created — \
         refusing to touch it",
        root.display()
    )
}

/// Re-checks, on every invocation, that the environment handed to children resolves **inside** the
/// playground root.
///
/// The belt-and-braces guard: `build_env` already points every one of these into the temp tree, so
/// this can only fail if that ever stops being true — which is exactly the regression worth
/// failing loudly on, since its symptom would otherwise be a QA run quietly driving the user's own
/// `WezTerm`, `~/.claude`, or agentlemancer data dir.
///
/// # Errors
///
/// Names the variable, its value, and the root it was supposed to be under. Nothing is started.
pub fn assert_sandboxed(root: &Path, env: &BTreeMap<String, OsString>) -> Result<()> {
    for key in [
        "HOME",
        "XDG_DATA_HOME",
        "XDG_CONFIG_HOME",
        "AGENTLEMANCER_DATA_DIR",
        "WEZTERM_UNIX_SOCKET",
    ] {
        let value = env
            .get(key)
            .ok_or_else(|| anyhow!("the sandbox environment must set ${key}, and it is not set"))?;
        let path = PathBuf::from(value);
        if !path.starts_with(root) {
            bail!(
                "refusing to run: ${key} is {} which is outside the playground root {} — \
                 this tool must never touch a real WezTerm, ~/.claude, or agentlemancer data dir",
                path.display(),
                root.display()
            );
        }
    }
    Ok(())
}

/// Who [`SessionState::mux_pid`] turned out to be, at the moment teardown asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxIdentity {
    /// This playground's own mux server: its command line names this root's `wezterm.lua`.
    Ours,
    /// A pid that is running, but is somebody else — pid reuse, or a mistyped session file.
    Foreign {
        /// What that process's command line says, for the report.
        command: String,
    },
    /// No process with that pid.
    Gone,
}

/// Decides whether a command line belongs to this playground's mux server.
///
/// The discriminator is the `--config-file <root>/wezterm.lua` path teardown itself launched the
/// server with: it is absolute, it contains a temp-dir name no other process has a reason to
/// mention, and it lives inside a tree carrying this module's marker. Matched as a plain substring
/// of the whole command line, which is how it appears there — [`classify_by_command_line`]'s
/// pattern, specialized to the one needle the mux server is identified by.
///
/// `None` (no such process) is [`MuxIdentity::Gone`]; a blank answer is treated the same way,
/// since `ps` prints nothing for a pid it cannot see.
#[must_use]
pub fn classify_mux_command(config: &Path, command: Option<&str>) -> MuxIdentity {
    classify_by_command_line(&config.to_string_lossy(), command)
}

/// Decides whether a command line names one particular recorded process — [`classify_mux_command`]
/// generalized to any pid [`SessionState`] records, since `Playground::stop_detached_agent`'s
/// teardown needs the identical discipline for a [`DetachedAgent`] that `Playground::stop_mux`
/// already applies to [`SessionState::mux_pid`]: nothing is signalled unless *this* invocation's
/// own reading of the process table still shows `needle` as a substring of the whole command line.
///
/// `None` (no such process) is [`MuxIdentity::Gone`]; a blank answer is treated the same way, since
/// `ps` prints nothing for a pid it cannot see.
#[must_use]
pub fn classify_by_command_line(needle: &str, command: Option<&str>) -> MuxIdentity {
    let Some(command) = command else {
        return MuxIdentity::Gone;
    };
    let command = command.trim();
    if command.is_empty() {
        return MuxIdentity::Gone;
    }
    if command.contains(needle) {
        return MuxIdentity::Ours;
    }
    MuxIdentity::Foreign {
        command: command.to_owned(),
    }
}

/// The substring that identifies one [`DetachedAgent`]'s command line: the stub's own absolute
/// path (unique — it lives inside this playground's own temp root) followed by the exact
/// arguments [`Playground::spawn_agent_detached`] started it with.
fn detached_needle(root: &Path, session: &str) -> String {
    let stub = Layout::new(root).fixtures().join("bin").join(STUB_BIN_NAME);
    format!("{} --e2e-session {session} --e2e-detached", stub.display())
}

/// One pid's full command line, through `ps`, or `None` when there is no such process.
///
/// `-ww` on purpose: `ps` truncates a command line to the terminal width by default, and a
/// truncated answer could drop the very argument the identity check is looking for — turning
/// "this is our server" into "this is a stranger" for no reason but a narrow window.
///
/// # Errors
///
/// No `ps` at either of its two usual paths, or one that could not be run at all. A pid that
/// simply does not exist is `Ok(None)`, not an error.
fn process_command_line(pid: u32) -> Result<Option<String>> {
    let mut last = None;
    for ps in ["/bin/ps", "/usr/bin/ps"] {
        if !is_executable(Path::new(ps)) {
            continue;
        }
        let output = Command::new(ps)
            .args(["-ww", "-o", "command=", "-p"])
            .arg(pid.to_string())
            .output()
            .with_context(|| format!("running {ps} -ww -o command= -p {pid}"))?;
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            return Ok((!text.is_empty()).then_some(text));
        }
        // `ps` exits non-zero for a pid it cannot find, which is an answer rather than a failure.
        let complaint = String::from_utf8_lossy(&output.stderr);
        if complaint.trim().is_empty() {
            return Ok(None);
        }
        last = Some(format!("{ps} said: {}", complaint.trim()));
    }
    match last {
        Some(reason) => bail!("{reason}"),
        None => bail!("no `ps` found at /bin/ps or /usr/bin/ps"),
    }
}

/// Refuses a session file whose recorded binaries are not executables this tool may run.
///
/// [`assert_sandboxed`]'s companion, and deliberately a *different* claim: those two paths are
/// legitimately **outside** the playground root (the agentlemancer under test lives in `target/`,
/// `wezterm` in an application bundle), so "inside the root" cannot be the test. What is checked is
/// that a path read back out of a file on disk, and then **executed**, is at least a real
/// executable that still exists — a session file naming a binary that has since been replaced by a
/// directory, or deleted, should say so rather than surface as a puzzling spawn failure five
/// commands later.
///
/// # Errors
///
/// Names the path and which of the two it is.
fn check_binaries(state: &SessionState) -> Result<()> {
    let wezterm = state.wezterm_dir.join("wezterm");
    if !is_executable(&wezterm) {
        bail!(
            "the session file names {} as its `wezterm`, which is not an executable file — that \
             playground cannot be driven or torn down with this WezTerm installation",
            wezterm.display()
        );
    }
    if !is_executable(&state.agentlemancer) {
        bail!(
            "the session file names {} as the agentlemancer under test, which is not an executable \
             file any more (a rebuild that removed it, or a cleaned `target/`)",
            state.agentlemancer.display()
        );
    }
    Ok(())
}

/// Sends one signal to one pid, through `/bin/kill`.
///
/// Shelling out rather than linking: this workspace forbids `unsafe` and takes no `libc`
/// dependency, and `kill` is the same boring tool the rest of agentlemancer's process work goes
/// through. `"0"` sends no signal at all and is how "is it still there?" is asked.
fn signal(pid: u32, sig: &str) -> Result<()> {
    let mut last = None;
    for kill in ["/bin/kill", "/usr/bin/kill"] {
        if !is_executable(Path::new(kill)) {
            continue;
        }
        let output = Command::new(kill)
            .arg(format!("-{sig}"))
            .arg(pid.to_string())
            .output()
            .with_context(|| format!("running {kill} -{sig} {pid}"))?;
        if output.status.success() {
            return Ok(());
        }
        last = Some(format!(
            "{kill} -{sig} {pid} exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    match last {
        Some(reason) => bail!("{reason}"),
        None => bail!("no `kill` found at /bin/kill or /usr/bin/kill"),
    }
}

/// What [`find_agentlemancer_bin`] found and how it decided — everything `gentle-qa up`'s `agentlemancer:` line
/// needs to make the choice visible rather than assert it.
#[derive(Debug, Clone)]
pub struct AgentlemancerBinChoice {
    /// The binary this playground will drive.
    pub chosen: PathBuf,
    /// Whether [`AGENTLEMANCER_BIN_VAR`] decided it — when `true`, [`Self::release`] and
    /// [`Self::debug`] were never searched for, and are both `None`.
    pub overridden: bool,
    /// The release binary's resolved path and modified time, when one is built.
    pub release: Option<(PathBuf, SystemTime)>,
    /// The debug binary's resolved path and modified time, when one is built.
    pub debug: Option<(PathBuf, SystemTime)>,
}

impl AgentlemancerBinChoice {
    /// One line naming the chosen binary and, when both profiles exist, both candidates' own
    /// paths and modified times — so a stale release build being preferred over a fresh debug one
    /// is a fact printed on screen, never a silent implicit choice (the regression this rule
    /// fixes: a pre-wave release binary was chosen over a freshly built debug one with nothing
    /// said about it).
    #[must_use]
    pub fn describe(&self) -> String {
        if self.overridden {
            return format!(
                "{} (${AGENTLEMANCER_BIN_VAR} override)",
                self.chosen.display()
            );
        }
        let describe_one = |candidate: &Option<(PathBuf, SystemTime)>| match candidate {
            Some((path, mtime)) => format!("{} (mtime {})", path.display(), describe_mtime(*mtime)),
            None => "(not built)".to_owned(),
        };
        format!(
            "{} — release: {}, debug: {}",
            self.chosen.display(),
            describe_one(&self.release),
            describe_one(&self.debug),
        )
    }
}

/// How long ago a modified time was, for [`AgentlemancerBinChoice::describe`] — relative rather than a
/// calendar timestamp, because "which is newer" is the question this whole rule answers, and an
/// elapsed duration answers it without the reader doing the subtraction. `humantime`/`chrono`
/// would answer the same question with a dependency this one-line need does not justify (Boring
/// Tech First).
fn describe_mtime(mtime: SystemTime) -> String {
    match SystemTime::now().duration_since(mtime) {
        Ok(elapsed) => format!("{}s ago", elapsed.as_secs()),
        Err(_) => "mtime is in the future".to_owned(),
    }
}

/// Picks between two build profiles by modified time: the newer one wins, and an exact tie (or
/// only one profile existing) keeps release-first — [`find_agentlemancer_bin`]'s whole decision rule,
/// pulled out as a pure function so it is testable without a real `target/` tree.
///
/// # Errors
///
/// Neither candidate exists.
fn pick_newer(
    release: Option<&(PathBuf, SystemTime)>,
    debug: Option<&(PathBuf, SystemTime)>,
) -> Option<PathBuf> {
    match (release, debug) {
        (Some((release_path, release_mtime)), Some((debug_path, debug_mtime))) => {
            Some(if debug_mtime > release_mtime {
                debug_path.clone()
            } else {
                release_path.clone()
            })
        }
        (Some((path, _)), None) | (None, Some((path, _))) => Some(path.clone()),
        (None, None) => None,
    }
}

/// The agentlemancer binary the playground drives: [`AGENTLEMANCER_BIN_VAR`] first, else whichever of
/// release/debug is newer by modified time (release winning an exact tie), and the path is always
/// resolved with [`std::fs::canonicalize`].
///
/// Newer-by-mtime rather than release-always: a release binary built for an earlier wave and never
/// rebuilt sat newer-*sounding* than it was, and `gentle-qa up` chose it over a debug build made
/// minutes ago with nothing on screen to say so — the exact regression [`AgentlemancerBinChoice`]'s doc
/// comment names. The env-var override stays the one unconditional escape hatch, ahead of this
/// rule entirely, and `gentle-qa up`'s `agentlemancer:` line prints [`AgentlemancerBinChoice::describe`] so the
/// choice — override, one profile, or the mtime comparison — is never implicit.
///
/// # Errors
///
/// Every path that was tried, and the `cargo build` that fixes it.
pub fn find_agentlemancer_bin() -> Result<AgentlemancerBinChoice> {
    if let Some(named) = std::env::var_os(AGENTLEMANCER_BIN_VAR) {
        let path = PathBuf::from(named);
        if is_executable(&path) {
            return Ok(AgentlemancerBinChoice {
                chosen: path,
                overridden: true,
                release: None,
                debug: None,
            });
        }
        bail!(
            "${AGENTLEMANCER_BIN_VAR} names {}, which is not an executable file",
            path.display()
        );
    }
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let resolve = |profile: &str| -> Option<(PathBuf, SystemTime)> {
        let candidate = target.join(profile).join("agentlemancer");
        if !is_executable(&candidate) {
            return None;
        }
        let resolved = std::fs::canonicalize(&candidate).ok()?;
        let mtime = std::fs::metadata(&resolved).ok()?.modified().ok()?;
        Some((resolved, mtime))
    };
    let release = resolve("release");
    let debug = resolve("debug");

    let Some(chosen) = pick_newer(release.as_ref(), debug.as_ref()) else {
        let searched = [
            target.join("release").join("agentlemancer"),
            target.join("debug").join("agentlemancer"),
        ];
        return Err(anyhow!(
            "no built `agentlemancer` binary: looked at [{}]. Run `cargo build --workspace` (or \
             `--release`), or point ${AGENTLEMANCER_BIN_VAR} at one.",
            searched
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };

    Ok(AgentlemancerBinChoice {
        chosen,
        overridden: false,
        release,
        debug,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        AgentlemancerBinChoice, ClickButton, DetachedAgent, FOCUS_GAINED_BYTES, FOCUS_LOST_BYTES,
        KEY_NAMES, MARKER_FILE_NAME, MuxIdentity, PaneEntry, PaneRole, SESSION_FILE_VERSION,
        SessionState, StubHarness, UpOptions, assert_sandboxed, check_binaries, check_marker,
        classify_by_command_line, classify_mux_command, config_toml_text, decode_key,
        decode_keyspec, footer_is_ready, mouse_report, pick_newer, show_bytes,
        sidebar_shell_command, strip_file_url, stub_echo,
    };
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    fn words(spec: &[&str]) -> Vec<String> {
        spec.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_keyspec_is_the_bytes_a_terminal_would_have_delivered() {
        let bytes = match decode_keyspec(&words(&["j", "j", "enter"])) {
            Ok(bytes) => bytes,
            Err(error) => panic!("a plain keyspec must decode, got {error:#}"),
        };

        assert_eq!(bytes, "jj\r", "enter is the carriage return a tty delivers");
        assert_eq!(show_bytes(&bytes), "jj\\r");
    }

    #[test]
    fn every_named_key_decodes_to_something_and_nothing_named_is_empty() {
        for (name, expected) in KEY_NAMES {
            assert!(!expected.is_empty(), "{name} decodes to nothing");
            match decode_key(name) {
                Ok(bytes) => assert_eq!(&bytes, expected, "{name}"),
                Err(error) => panic!("{name} must decode, got {error:#}"),
            }
        }
    }

    #[test]
    fn a_word_that_is_not_a_key_name_is_typed_and_lit_forces_it() {
        // The overlays take text — a rename types letters, and one of those letters may spell a
        // key name. `lit:` is the way out, and it must survive round-tripping.
        match decode_key("hello") {
            Ok(bytes) => assert_eq!(bytes, "hello"),
            Err(error) => panic!("plain text must decode, got {error:#}"),
        }
        match decode_key("lit:enter") {
            Ok(bytes) => assert_eq!(bytes, "enter", "lit: types the word, never the key"),
            Err(error) => panic!("a literal must decode, got {error:#}"),
        }
    }

    #[test]
    fn ctrl_is_the_control_code_and_a_malformed_one_is_refused_rather_than_typed() {
        match decode_key("ctrl+c") {
            Ok(bytes) => assert_eq!(bytes, "\u{3}"),
            Err(error) => panic!("ctrl+c must decode, got {error:#}"),
        }
        match decode_key("ctrl+shift") {
            Ok(bytes) => panic!("a malformed ctrl+ must be refused, got {bytes:?}"),
            Err(error) => assert!(format!("{error}").contains("one ASCII letter"), "{error}"),
        }
    }

    #[test]
    fn an_empty_keyspec_is_refused_because_sending_nothing_must_never_read_as_success() {
        match decode_keyspec(&[]) {
            Ok(bytes) => panic!("an empty keyspec must be refused, got {bytes:?}"),
            Err(error) => assert!(format!("{error}").contains("at least one word"), "{error}"),
        }
    }

    #[test]
    fn a_click_is_an_sgr_report_in_one_based_coordinates() {
        // agentlemancer's hit-testing works in 0-based cells; SGR is 1-based. The conversion lives in
        // exactly one place, and this pins it.
        assert_eq!(
            mouse_report(0, 0, ClickButton::Left, false),
            "\u{1b}[<0;1;1M\u{1b}[<0;1;1m"
        );
        assert_eq!(
            mouse_report(4, 2, ClickButton::Right, false),
            "\u{1b}[<2;3;5M\u{1b}[<2;3;5m"
        );
        assert_eq!(
            mouse_report(4, 2, ClickButton::Left, true),
            "\u{1b}[<16;3;5M\u{1b}[<16;3;5m",
            "ctrl is the +16 modifier bit"
        );
    }

    #[test]
    fn the_stub_vocabulary_is_the_stubs_own_and_an_unknown_word_names_all_of_it() {
        for command in [
            "prompt raise the parser",
            "busy still going",
            "tool Bash",
            "ask",
            "permission",
            "burst 40 Bash",
            "screen /tmp/qa-fixture.txt",
            "wipe",
            "end",
        ] {
            if let Err(error) = stub_echo(StubHarness::Claude, command, "qa-1") {
                panic!("{command:?} is in the stub's own script, got {error:#}");
            }
        }
        match stub_echo(StubHarness::Claude, "explode", "qa-1") {
            Ok(_) => panic!("an invented word must be refused"),
            Err(error) => {
                let said = format!("{error}");
                assert!(said.contains("permission"), "{said}");
                assert!(said.contains("burst"), "{said}");
                assert!(said.contains("screen"), "{said}");
                assert!(said.contains("wipe"), "{said}");
            }
        }
        match stub_echo(StubHarness::Opencode, "prompt hi", "qa-2") {
            Ok(_) => panic!("the opencode stub answers no prompts"),
            Err(error) => assert!(format!("{error}").contains("one word"), "{error}"),
        }
    }

    #[test]
    fn a_pane_folder_is_the_path_a_person_reads_and_a_remote_one_stays_honest() {
        assert_eq!(
            strip_file_url("file:///private/var/folders/x/work/proj"),
            "/private/var/folders/x/work/proj"
        );
        assert_eq!(
            strip_file_url("file://somehost/home/you/git/agentlemancer"),
            "/home/you/git/agentlemancer"
        );
        assert_eq!(
            strip_file_url("ssh://elsewhere/home/you"),
            "ssh://elsewhere/home/you",
            "a pane that is not local must not be printed as though it were"
        );
    }

    #[test]
    fn the_session_file_round_trips() {
        let state = SessionState {
            version: SESSION_FILE_VERSION,
            root: PathBuf::from("/tmp/agentlemancer-qa-x"),
            wezterm_dir: PathBuf::from("/opt/wezterm"),
            agentlemancer: PathBuf::from("/tmp/target/debug/agentlemancer"),
            mux_pid: 4321,
            arrivals_mode: "portal".to_owned(),
            agents_created: 2,
            panes: vec![
                PaneEntry {
                    pane: 3,
                    role: PaneRole::Sidebar,
                },
                PaneEntry {
                    pane: 5,
                    role: PaneRole::Agent {
                        harness: StubHarness::Claude,
                        session: "qa-1".to_owned(),
                    },
                },
            ],
            detached: vec![DetachedAgent {
                pid: 9999,
                session: "qa-2".to_owned(),
            }],
        };

        let text = match serde_json::to_string(&state) {
            Ok(text) => text,
            Err(error) => panic!("the session file must render, got {error}"),
        };
        match serde_json::from_str::<SessionState>(&text) {
            Ok(read) => assert_eq!(read, state),
            Err(error) => panic!("the session file must parse back, got {error}"),
        }
    }

    #[test]
    fn a_directory_without_the_marker_is_never_touched() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error}"),
        };

        match check_marker(dir.path()) {
            Ok(()) => panic!("an unmarked directory must be refused"),
            Err(error) => assert!(format!("{error}").contains(MARKER_FILE_NAME), "{error}"),
        }
        if let Err(error) = std::fs::write(dir.path().join(MARKER_FILE_NAME), "x") {
            panic!("the marker must be writable, got {error}");
        }
        if let Err(error) = check_marker(dir.path()) {
            panic!("a marked directory is this tool's own, got {error:#}");
        }
    }

    #[test]
    fn a_pid_is_signalled_only_when_its_own_command_line_proves_who_it_is() {
        // A pid recorded in a file is a reusable name. This is the whole containment guarantee of
        // teardown: only a process whose command line names *this* playground's mux config is
        // ever signalled.
        let config = Path::new("/tmp/agentlemancer-qa-abc/wezterm.lua");

        assert_eq!(
            classify_mux_command(
                config,
                Some(
                    "/Applications/WezTerm.app/Contents/MacOS/wezterm-mux-server --config-file /tmp/agentlemancer-qa-abc/wezterm.lua"
                ),
            ),
            MuxIdentity::Ours
        );
        assert_eq!(
            classify_mux_command(config, None),
            MuxIdentity::Gone,
            "no such process is never something to signal"
        );
        assert_eq!(
            classify_mux_command(config, Some("   ")),
            MuxIdentity::Gone,
            "`ps` prints nothing for a pid it cannot see"
        );

        // The case the guarantee exists for: the pid was reused, and by something that looks a
        // great deal like what we started — another playground's server, or the user's own.
        match classify_mux_command(
            config,
            Some("wezterm-mux-server --config-file /tmp/agentlemancer-qa-zzz/wezterm.lua"),
        ) {
            MuxIdentity::Foreign { command } => assert!(command.contains("agentlemancer-qa-zzz")),
            other => panic!("another playground's server is not ours, got {other:?}"),
        }
        match classify_mux_command(config, Some("/usr/bin/ssh someone@example.com")) {
            MuxIdentity::Foreign { command } => assert!(command.contains("ssh")),
            other => panic!("a stranger must never be signalled, got {other:?}"),
        }
    }

    #[test]
    fn classify_by_command_line_is_classify_mux_commands_own_generalization() {
        // A detached agent's teardown reuses the identical discipline `classify_mux_command`
        // gives the mux server — this pins the shared body directly, with a needle that looks
        // like `spawn_agent_detached`'s own (a stub path plus its exact startup args), rather
        // than a `wezterm.lua` config path.
        let needle =
            "/tmp/agentlemancer-qa-abc/fixtures/bin/claude --e2e-session qa-3 --e2e-detached";

        assert_eq!(
            classify_by_command_line(
                needle,
                Some(
                    "/tmp/agentlemancer-qa-abc/fixtures/libexec/claude \
                     /tmp/agentlemancer-qa-abc/fixtures/bin/claude --e2e-session qa-3 --e2e-detached"
                ),
            ),
            MuxIdentity::Ours,
            "the interpreter's own path leads the command line; the needle still matches as a \
             substring"
        );
        assert_eq!(classify_by_command_line(needle, None), MuxIdentity::Gone);
        assert_eq!(
            classify_by_command_line(needle, Some("  ")),
            MuxIdentity::Gone,
            "`ps` prints nothing for a pid it cannot see"
        );
        match classify_by_command_line(needle, Some("/usr/bin/ssh someone@example.com")) {
            MuxIdentity::Foreign { command } => assert!(command.contains("ssh")),
            other => panic!("a stranger must never be signalled, got {other:?}"),
        }
    }

    #[test]
    fn a_session_file_naming_binaries_that_are_gone_is_refused_rather_than_executed() {
        let dir = match tempfile::tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error}"),
        };
        let state = SessionState {
            version: SESSION_FILE_VERSION,
            root: dir.path().to_path_buf(),
            wezterm_dir: dir.path().join("no-such-wezterm-dir"),
            agentlemancer: dir.path().join("no-such-agentlemancer"),
            mux_pid: 1,
            arrivals_mode: "append-right".to_owned(),
            agents_created: 0,
            panes: Vec::new(),
            detached: Vec::new(),
        };

        match check_binaries(&state) {
            Ok(()) => panic!("a missing `wezterm` must be refused"),
            Err(error) => assert!(format!("{error}").contains("wezterm"), "{error}"),
        }
    }

    #[test]
    fn an_environment_pointing_outside_the_root_refuses_before_anything_starts() {
        let root = Path::new("/tmp/agentlemancer-qa-root");
        let mut env: BTreeMap<String, OsString> = [
            ("HOME", "/tmp/agentlemancer-qa-root/home"),
            ("XDG_DATA_HOME", "/tmp/agentlemancer-qa-root/xdg-data"),
            ("XDG_CONFIG_HOME", "/tmp/agentlemancer-qa-root/xdg-config"),
            ("AGENTLEMANCER_DATA_DIR", "/tmp/agentlemancer-qa-root/data"),
            ("WEZTERM_UNIX_SOCKET", "/tmp/agentlemancer-qa-root/sock"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), OsString::from(value)))
        .collect();

        if let Err(error) = assert_sandboxed(root, &env) {
            panic!("an environment wholly inside the root must pass, got {error:#}");
        }

        // The one that matters: the developer's own running WezTerm.
        env.insert(
            "WEZTERM_UNIX_SOCKET".to_owned(),
            OsString::from("/Users/someone/.local/share/wezterm/sock"),
        );
        match assert_sandboxed(root, &env) {
            Ok(()) => panic!("a socket outside the root must refuse"),
            Err(error) => {
                let said = format!("{error}");
                assert!(said.contains("WEZTERM_UNIX_SOCKET"), "{said}");
                assert!(said.contains("never touch"), "{said}");
            }
        }
    }

    #[test]
    fn an_untouched_up_writes_only_the_arrivals_table() {
        let text = config_toml_text("append-right", &UpOptions::default());
        assert_eq!(text, "[arrivals]\nmode = \"append-right\"\n");
        assert!(
            !text.contains("[theme]"),
            "no theme flag must mean no [theme] table at all: {text}"
        );
    }

    #[test]
    fn the_sidebar_never_runs_agentlemancer_directly_and_holds_the_pane_open_after_it_exits() {
        let plain = sidebar_shell_command("/tmp/x/agentlemancer", false);
        assert!(
            plain.starts_with('\''),
            "no NO_COLOR means no env prefix before the quoted binary: {plain}"
        );
        assert!(plain.contains("'/tmp/x/agentlemancer'"), "{plain}");
        assert!(
            plain.contains("exec /bin/sh"),
            "the pane's owner must outlive agentlemancer, however it exits: {plain}"
        );
        assert!(
            plain.contains("$?"),
            "the exit status must be captured and shown: {plain}"
        );

        let coloured = sidebar_shell_command("/tmp/x/agentlemancer", true);
        assert!(
            coloured.starts_with("NO_COLOR=1 '/tmp/x/agentlemancer'"),
            "{coloured}"
        );
    }

    #[test]
    fn the_ordinary_footer_hint_reads_ready() {
        let frame = "some card rows\n\n  j/k move  ? keys  q quit\n";
        assert!(footer_is_ready(frame), "{frame}");
    }

    #[test]
    fn a_standing_cosmetic_refusal_notice_also_reads_ready() {
        // `gentle-qa up --theme bogus` (`ADR-0014`'s carve-out): agentlemancer starts, but the
        // notice's summary — never "q quit" — occupies the footer's text line for as long as the
        // notice stands, which in this sandbox is forever. `footer_is_ready` must recognize
        // *that* shape too, matched by the "<table> refused" tail every refusal summary shares,
        // not a hardcoded table name.
        let theme = "some card rows\n\n  ! theme refused\n";
        assert!(footer_is_ready(theme), "{theme}");

        // A future cosmetic table gets this for free — matched by shape, not by name.
        let future = "some card rows\n\n  ! contrast refused\n";
        assert!(footer_is_ready(future), "{future}");
    }

    #[test]
    fn each_presentation_notice_reads_ready_however_the_pane_wraps_it() {
        // `ADR-0051`'s standing notices (`Config::theme_notices`): the invalid mode, an invalid
        // and an unknown harness customization. Each is
        // the footer's whole text, on one line at 40 columns and wrapped — mid-word too — at 24.
        for notice in [
            "invalid theme mode; using immersive",
            "invalid theme customization theme.harnesses.cc.avatar; using default",
            "unknown theme customization theme.harnesses.xx; ignored",
        ] {
            let one_line = format!("some card rows\n\n  ! {notice}\n");
            assert!(footer_is_ready(&one_line), "{one_line}");

            let mut wrapped = String::from("some card rows\n\n");
            let letters: Vec<char> = format!("! {notice}").chars().collect();
            for row in letters.chunks(22) {
                wrapped.push_str("  ");
                wrapped.extend(row);
                wrapped.push('\n');
            }
            assert!(footer_is_ready(&wrapped), "{wrapped}");
        }

        // The 24-column footer as measured (`gentle-qa up --cols 24 --theme-line
        // 'harnesses.cc.avatar = "nope"'`): the path's tail is cut with an ellipsis.
        let cut = "some card rows\n\n! invalid theme\ncustomization\ntheme.harnesses.cc.avat…\n";
        assert!(footer_is_ready(cut), "{cut}");
    }

    #[test]
    fn an_unready_frame_reads_unready() {
        let blank = "";
        assert!(!footer_is_ready(blank), "{blank:?}");

        // A shell prompt before agentlemancer has drawn anything at all.
        let prompt = "$ ";
        assert!(!footer_is_ready(prompt), "{prompt:?}");

        // "refused" appearing mid-sentence, never as a footer line's own tail, must not be
        // mistaken for the standing-notice shape — a stub Harness's own pane could say almost
        // anything (`gentle-qa agent <pane> screen <path>`), and this function only ever looks at the
        // sidebar's own captured screen, one wrapped line at a time.
        let mid_sentence = "the request was refused by the server, try again later\n";
        assert!(!footer_is_ready(mid_sentence), "{mid_sentence:?}");

        // A notice's words in another order, or only part of one, are not the notice.
        for partial in [
            "the theme controls words, they said\n",
            "invalid theme customization\n",
            "; using default invalid theme customization\n",
            "unknown theme customization xx\n",
        ] {
            assert!(!footer_is_ready(partial), "{partial:?}");
        }
    }

    #[test]
    fn a_theme_flag_writes_only_the_keys_given() {
        let options = UpOptions {
            theme_name: Some("votive".to_owned()),
            ..UpOptions::default()
        };
        let text = config_toml_text("append-right", &options);
        assert!(text.contains("[theme]\nname = \"votive\"\n"), "{text}");
        assert!(!text.contains("tier"), "{text}");
        assert!(!text.contains("per_state"), "{text}");
    }

    #[test]
    fn every_theme_flag_together_writes_every_key_and_a_bogus_name_survives_verbatim() {
        // The bogus name is the point: `gentle-qa up --theme bogus` must reach agentlemancer's own
        // `[theme]` carve-out (degrade-and-start, `ADR-0014`, QA round 2) untouched, which means
        // this function is not the place that validates it.
        let options = UpOptions {
            theme_name: Some("bogus".to_owned()),
            theme_tier: Some("nerdfont".to_owned()),
            theme_per_state: Some(false),
            ..UpOptions::default()
        };
        let text = config_toml_text("portal", &options);
        assert_eq!(
            text,
            "[arrivals]\nmode = \"portal\"\n\n[theme]\nname = \"bogus\"\ntier = \"nerdfont\"\n\
             per_state = false\n"
        );
    }

    #[test]
    fn theme_lines_are_written_verbatim_after_the_flag_derived_keys_and_open_the_table_alone() {
        // The residual instrument gap: a wrong TYPE (`per_state = "true"`, a string) or an
        // unknown key (`contrast = "more"`) inside `[theme]` — neither drivable by
        // `--theme`/`--tier`/`--per-state` alone, since those three always write a value of the
        // right TOML kind.
        let options = UpOptions {
            theme_name: Some("seance".to_owned()),
            theme_lines: vec![
                "per_state = \"true\"".to_owned(),
                "contrast = \"more\"".to_owned(),
            ],
            ..UpOptions::default()
        };
        let text = config_toml_text("append-right", &options);
        assert_eq!(
            text,
            "[arrivals]\nmode = \"append-right\"\n\n[theme]\nname = \"seance\"\n\
             per_state = \"true\"\ncontrast = \"more\"\n"
        );

        // And a run with *no* --theme/--tier/--per-state flag at all, only --theme-line: the
        // table still opens, on the strength of the extra lines alone.
        let lines_only = UpOptions {
            theme_lines: vec!["contrast = \"more\"".to_owned()],
            ..UpOptions::default()
        };
        let text = config_toml_text("append-right", &lines_only);
        assert_eq!(
            text,
            "[arrivals]\nmode = \"append-right\"\n\n[theme]\ncontrast = \"more\"\n"
        );
    }

    #[test]
    fn focus_report_bytes_are_exactly_csi_i_and_csi_o_with_no_trailing_newline() {
        assert_eq!(FOCUS_GAINED_BYTES, "\u{1b}[I");
        assert_eq!(FOCUS_LOST_BYTES, "\u{1b}[O");
        for bytes in [FOCUS_GAINED_BYTES, FOCUS_LOST_BYTES] {
            assert!(
                !bytes.ends_with('\n'),
                "{bytes:?} must carry no trailing newline"
            );
            assert!(
                !bytes.ends_with('\r'),
                "{bytes:?} must carry no trailing newline"
            );
        }
    }

    #[test]
    fn pick_newer_prefers_the_fresher_mtime_and_release_wins_a_tie() {
        let older = SystemTime::UNIX_EPOCH + Duration::from_secs(100);
        let newer = SystemTime::UNIX_EPOCH + Duration::from_secs(200);
        let release_path = PathBuf::from("/target/release/agentlemancer");
        let debug_path = PathBuf::from("/target/debug/agentlemancer");

        assert_eq!(
            pick_newer(
                Some(&(release_path.clone(), older)),
                Some(&(debug_path.clone(), newer))
            ),
            Some(debug_path.clone()),
            "the newer debug build must win"
        );
        assert_eq!(
            pick_newer(
                Some(&(release_path.clone(), newer)),
                Some(&(debug_path.clone(), older))
            ),
            Some(release_path.clone()),
            "the newer release build must win"
        );
        assert_eq!(
            pick_newer(
                Some(&(release_path.clone(), older)),
                Some(&(debug_path.clone(), older))
            ),
            Some(release_path.clone()),
            "an exact tie must keep the release-first preference"
        );
        assert_eq!(
            pick_newer(None, Some(&(debug_path.clone(), older))),
            Some(debug_path),
            "only a debug build must still be chosen"
        );
        assert_eq!(
            pick_newer(Some(&(release_path.clone(), older)), None),
            Some(release_path),
            "only a release build must still be chosen"
        );
        assert_eq!(
            pick_newer(None, None),
            None,
            "neither build is not a choice"
        );
    }

    #[test]
    fn an_overridden_choice_names_the_env_var_and_shows_neither_candidate() {
        let choice = AgentlemancerBinChoice {
            chosen: PathBuf::from("/somewhere/agentlemancer"),
            overridden: true,
            release: None,
            debug: None,
        };
        let described = choice.describe();
        assert!(
            described.contains("/somewhere/agentlemancer"),
            "{described}"
        );
        assert!(described.contains("override"), "{described}");
        assert!(!described.contains("release:"), "{described}");
    }

    #[test]
    fn an_undecided_choice_names_both_candidates_and_which_was_not_built() {
        let choice = AgentlemancerBinChoice {
            chosen: PathBuf::from("/target/debug/agentlemancer"),
            overridden: false,
            release: None,
            debug: Some((
                PathBuf::from("/target/debug/agentlemancer"),
                SystemTime::now(),
            )),
        };
        let described = choice.describe();
        assert!(
            described.starts_with("/target/debug/agentlemancer"),
            "{described}"
        );
        assert!(described.contains("release: (not built)"), "{described}");
        assert!(
            described.contains("debug: /target/debug/agentlemancer"),
            "{described}"
        );
        assert!(described.contains("mtime"), "{described}");
    }
}
