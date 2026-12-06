//! The end-to-end harness: a real `agentlemancer` binary, driven inside a **private headless
//! `WezTerm`**, observed only through `wezterm cli`.
//!
//! Everything else in this workspace is tested against fakes and temp directories. This crate is
//! the one place a whole agentlemancer runs — its poll loop, its `wezterm cli` calls, its `ps`
//! lookups, its terminal — and the price of that reach is that isolation has to be *built*
//! rather than assumed.
//!
//! # The prime test rule, and how it is enforced
//!
//! > Nothing here may ever touch the user's real `WezTerm`, real `~/.claude`, real opencode
//! > files, or real agentlemancer data directory.
//!
//! Four mechanisms, each closing one door, and **none of them a fallback**: when a mechanism
//! cannot be established the harness refuses to start rather than degrading onto a real
//! resource.
//!
//! | Door | Closed by |
//! |---|---|
//! | the running `WezTerm` | a private `wezterm-mux-server` with its **own socket** in a per-test temp dir; `$WEZTERM_UNIX_SOCKET` points every child — `wezterm cli`, agentlemancer, fixtures — at that socket, and `wezterm cli` honours it over any running GUI |
//! | `~/.claude` and opencode's files | `$HOME`, `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME` are rebound into the temp dir, so `crate::paths`' own defaults resolve inside it |
//! | agentlemancer's data dir | `$AGENTLEMANCER_DATA_DIR` (documented in `agentlemancer::paths`) names a temp directory outright |
//! | the ambient environment leaking any of the above back in | every child is started with [`Command::env_clear`] and an explicit environment — a stray `WEZTERM_UNIX_SOCKET` from the developer's own pane cannot survive |
//!
//! The mux server is a *child of the test process*: it is killed and reaped in [`Harness`]'s
//! `Drop`, before the temp directory is removed.
//!
//! # Why the journeys are `#[ignore]`
//!
//! They need `wezterm` and `wezterm-mux-server` on the machine and take seconds, not
//! milliseconds. `cargo test --workspace` must stay fast and hermetic, so the journeys are
//! `#[ignore]`d and run on purpose:
//!
//! ```text
//! cargo build --workspace                              # the binary under test
//! cargo test -p agentlemancer-e2e -- --ignored --test-threads=1
//! ```
//!
//! `--test-threads=1` is not a correctness requirement — every journey owns its own mux server,
//! socket, and temp tree — but each journey starts real processes and a shared machine is
//! calmer one at a time.
//!
//! # Skipping is loud, and refusable
//!
//! With no `wezterm` binaries reachable, [`Harness::start`] prints a skip line naming every
//! place it looked and answers `Ok(None)`; the journey returns without asserting. That is the
//! honest answer on a machine that cannot run the suite — but it must never be the honest answer
//! *in CI*, where a missing binary would turn the whole gate green for nothing. Setting
//! [`REQUIRE_VAR`] turns the skip into a failure, and the Docker image and the workflow both set
//! it.
//!
//! # Waiting
//!
//! Nothing here sleeps as an assertion. [`Harness::wait_for`] polls a condition every
//! [`POLL_INTERVAL`] until a deadline ([`TIMEOUT_VAR`], default
//! [`DEFAULT_TIMEOUT_MILLIS`]) and, on expiry, fails with a dump of every pane's id, geometry,
//! and screen text — the state the assertion was waiting on, rather than a bare timeout.

pub mod bounded;
pub mod git_fixture;
pub mod live_omp;
pub mod live_sandbox;
pub mod playground;
pub mod snappy_tick;

mod config_inject;
pub use config_inject::inject_presentation;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agentlemancer_core::domain::{
    CardId, CardState, CryptId, HarnessKind, SessionId, TrackingState, TrackingStateParts,
};
use agentlemancer_store::Store;
use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::Value;
use tempfile::TempDir;

/// Names the directory holding `wezterm` and `wezterm-mux-server`, ahead of `PATH`.
pub const WEZTERM_DIR_VAR: &str = "AGENTLEMANCER_E2E_WEZTERM_DIR";

/// Overrides how long [`Harness::wait_for`] waits, in milliseconds.
pub const TIMEOUT_VAR: &str = "AGENTLEMANCER_E2E_TIMEOUT_MILLIS";

/// When set to anything non-empty, a missing `WezTerm` — or a missing login shell, which
/// agentlemancer now execs every agent through (`ADR-0010`) — is a failure rather than a skip.
pub const REQUIRE_VAR: &str = "AGENTLEMANCER_E2E_REQUIRE";

/// The tests-only theme injection (P7, ADR-0051): `plain` or
/// `immersive` makes every config this harness and the playground write say `[theme] mode = "<v>"`,
/// unless the test spells its own mode or `theme`. Read only here — the production binary never
/// reads it, and no child of the harness inherits it (every child's environment is built from
/// scratch). Unset leaves every config as the test wrote it; any other value fails setup.
pub const PRESENTATION_VAR: &str = "AGENTLEMANCER_E2E_PRESENTATION";

/// A config that pins the plain look (`[theme] mode = "plain"`), for the journeys whose assertions
/// read what only plain draws — M's project and harness columns, the curated agent pane, the
/// preview's words (ADR-0052). Written through
/// [`Harness::write_config`], it is kept as written whatever [`PRESENTATION_VAR`] says (a `mode`
/// the test spelled itself is never overridden).
pub const PLAIN_LOOK: &str = "[theme]\nmode = \"plain\"\n";

/// The theme mode [`PRESENTATION_VAR`] injects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    /// `[theme] mode = "plain"`: today's look and the plain words.
    Plain,
    /// `[theme] mode = "immersive"`: the immersive look and the necromancer words.
    Immersive,
}

impl Presentation {
    /// The value `[theme] mode` is written with.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Immersive => "immersive",
        }
    }

    /// The words the binary speaks in this mode (ADR-0051: the mode chooses them).
    #[must_use]
    pub const fn words(self) -> agentlemancer_core::lexicon::Words {
        match self {
            Self::Plain => agentlemancer_core::lexicon::Words::Plain,
            Self::Immersive => agentlemancer_core::lexicon::Words::Necromancer,
        }
    }
}

/// [`PRESENTATION_VAR`] read: `None` only when the variable is absent.
///
/// # Errors
///
/// Any value other than `plain` or `immersive` — an empty one included: an explicit value is never
/// read as "leave the config alone" — named with the variable; setup fails before any mux server
/// starts.
pub fn presentation_from_env() -> Result<Option<Presentation>> {
    presentation_from_value(std::env::var_os(PRESENTATION_VAR).as_deref())
}

/// The words the binary speaks in this run, for a reader with no [`Harness`] in hand (a
/// predicate helper that takes only the screen): [`Harness::words`]'s answer from the same
/// variable — the plain words for `plain`, the necromancer words otherwise. An invalid value reads
/// as the default; [`Harness::start`] has already refused it by then.
#[must_use]
pub fn run_words() -> agentlemancer_core::lexicon::Words {
    match presentation_from_env() {
        Ok(Some(presentation)) => presentation.words(),
        Ok(None) | Err(_) => agentlemancer_core::lexicon::Words::Necromancer,
    }
}

/// The one of two spellings this run's words use, for a sentence `agentlemancer-core` writes whole
/// per vocabulary with no lexicon entry (a refusal, a confirmation's last lines): the caller gives
/// the necromancer column and the plain column exactly as core spells them.
#[must_use]
pub fn per_words<'a>(necromancer: &'a str, plain: &'a str) -> &'a str {
    match run_words() {
        agentlemancer_core::lexicon::Words::Necromancer => necromancer,
        agentlemancer_core::lexicon::Words::Plain => plain,
    }
}

/// `value` — the variable's content, `None` when it is absent — as [`presentation_from_env`]
/// reads it.
fn presentation_from_value(value: Option<&std::ffi::OsStr>) -> Result<Option<Presentation>> {
    match value {
        None => Ok(None),
        Some(value) => match value.to_str() {
            Some("plain") => Ok(Some(Presentation::Plain)),
            Some("immersive") => Ok(Some(Presentation::Immersive)),
            _ => bail!(
                "${PRESENTATION_VAR} is \"{}\"; expected `plain` or `immersive` (or unset to \
                 leave each test's config as it is written)",
                value.display()
            ),
        },
    }
}

/// The last place [`Harness::start`] looks for `WezTerm`: macOS keeps the binaries inside the
/// application bundle, where a login shell's `PATH` never points.
pub const MACOS_WEZTERM_DIR: &str = "/Applications/WezTerm.app/Contents/MacOS";

/// How long a [`Harness::wait_for`] condition has to come true, absent [`TIMEOUT_VAR`].
pub const DEFAULT_TIMEOUT_MILLIS: u64 = 15_000;

/// How often a [`Harness::wait_for`] condition is re-checked.
pub const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The key line the info overlay's chrome draws at every width and in both presentations
/// (`INFO_KEYS` in `agentlemancer-ui`'s `render`): what tells the overlay open from the list,
/// whatever it opens on — plain's complete facts, or the immersive narrow `I`'s sheet.
pub const INFO_OVERLAY_KEYS: &str = "j/k scroll   esc close";

/// Whether `screen` is the info overlay ([`INFO_OVERLAY_KEYS`] is drawn).
#[must_use]
pub fn info_overlay_open(screen: &str) -> bool {
    screen.contains(INFO_OVERLAY_KEYS)
}

/// A screen line without its leading rule cells (`──`, or ascii `--`) and spaces.
fn without_rule(line: &str) -> &str {
    line.trim_start_matches(['\u{2500}', '-', ' '])
}

/// Whether the overlay is the immersive narrow `I` still on its sheet: a screen with the compact
/// sheet's `Stats` or `Quest` label, the Journal's rule (`── Journal · …`) or its no-room line, or
/// the facts' rule. Plain's facts are `label: value` lines and carry none of them.
fn info_has_sheet(screen: &str) -> bool {
    screen.lines().any(|line| {
        let line = line.trim();
        line.starts_with("Stats ")
            || line.starts_with("Quest ")
            || without_rule(line).starts_with("Journal")
            || without_rule(line).starts_with("every fact")
    })
}

/// The row of the `── every fact` rule that opens the complete facts, if it is on screen.
fn info_rule_row(screen: &str) -> Option<usize> {
    screen
        .lines()
        .position(|line| without_rule(line).starts_with("every fact"))
}

/// `j` presses per step while [`Harness::read_info`] looks for the facts' rule: well under any
/// pane's height, so the rule cannot be scrolled past unseen.
const INFO_PAGE: usize = 10;

/// The screen row an overlay's body starts on (`overlay_layout`: title, blank, body).
const INFO_BODY_TOP: usize = 2;

/// The most scroll steps (and polls) [`Harness::read_info`] spends on one reading.
const INFO_MAX_STEPS: usize = 60;

/// Unchanged polls after which a scroll is taken to have reached the overlay's end.
const INFO_SETTLE_POLLS: usize = 5;

/// How long teardown waits for every pane to close before stopping the mux server anyway.
pub const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// The name of the stub Harness on the fixtures' `PATH`.
///
/// Literally `claude`, because that is what `ClaudeCode::resume_argv` execs and what
/// `agentlemancer_agents::recognition::recognize_agent_process` matches a process's `argv[0]`
/// against.
pub const STUB_BIN_NAME: &str = "claude";

/// The name of the opencode stub Harness on the fixtures' `PATH`.
///
/// Literally `opencode` — what `Opencode::resume_argv`/`summon_argv` exec, and what
/// `agentlemancer_agents::recognition::recognize_agent_process` matches against, mirroring
/// [`STUB_BIN_NAME`].
/// Unlike the Claude Code stub, this one emits **no hook events at all**: it exists to exercise
/// the argv-attribution channel (`ADR-0002`'s 2026-08-09 addendum) on its own, with no plugin
/// event to lean on.
pub const OPENCODE_STUB_BIN_NAME: &str = "opencode";

/// The name of the omp stub Harness on the fixtures' `PATH`.
///
/// Literally `omp` — what `Omp::resume_argv`/`summon_argv` exec, and what
/// `agentlemancer_agents::recognition::recognize_agent_process` matches against, mirroring
/// [`STUB_BIN_NAME`] and [`OPENCODE_STUB_BIN_NAME`]. Like the opencode stub, this one emits
/// **no hook events at all**: omp's Integration is a separate extension file, not a hook in the
/// user's shell config.
pub const OMP_STUB_BIN_NAME: &str = "omp";

/// The Crypt folder every journey's Sessions live in, under the harness root.
const WORK_DIR_NAME: &str = "work";

/// The project folder inside `WORK_DIR_NAME` — also the Crypt's rendered title.
pub const PROJECT_NAME: &str = "proj";

/// The columns every journey's tab starts with (the private mux's `initial_cols`): agentlemancer alone
/// in it draws **M** (`ADR-0035`), the list capped at 92 with no detail pane. A journey that
/// needs the detail pane starts its mux with a wider window ([`window_cols_lua`]) and runs
/// agentlemancer, alone or resized in a split, wide enough that
/// [`agentlemancer_ui::render::pane_width`] reveals it (105 for the short form, 125 for the facts).
pub const MUX_COLS: u16 = 100;

/// The Lua that opens a harness's private mux window `cols` wide instead of [`MUX_COLS`], for
/// [`Harness::start_with_mux_lua`] and [`Harness::start_counting_wezterm_crossings_with_mux_lua`]:
/// appended after the default `initial_cols`, it wins, and every tab spawned into the window
/// starts this wide (Arc 17, Q7 (a): the journeys that need the detail pane).
#[must_use]
pub fn window_cols_lua(cols: u16) -> String {
    format!("config.initial_cols = {cols}")
}

/// The file inside the sandbox `$HOME` that [`AgentResolution::LoginShellOnly`] writes.
///
/// `.zshrc` and deliberately **not** `.zshenv` or `.zprofile`: only an *interactive* login shell
/// reads it, so a harness that put the stub directory here and nowhere else proves the `-i` in
/// `agentlemancer_system::login_shell`'s spelling is doing work. It is also where the incident
/// machine's own `opencode` `PATH` entry lives (`ADR-0010`).
pub const LOGIN_SHELL_RC: &str = ".zshrc";

/// How the stub Harnesses are made findable to a **spawn** — the harness's model of the
/// difference `ADR-0010` is about.
///
/// Not a knob for convenience: a spawn's harness is resolved by whatever the mux server's own
/// `PATH` says, and these two variants are "the mux server was started somewhere that knew" and
/// "it was not". The second is what a Dock-launched `WezTerm` gives a real user, as closely as a
/// sandbox can reproduce it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentResolution {
    /// The stub directory is on every child's `PATH`, including the mux server's — how every
    /// journey but `j8` runs, and how the suite ran before `ADR-0010`.
    OnPath,
    /// The stub directory is on **no** child's `PATH` at all, and the sandbox `$HOME`'s
    /// [`LOGIN_SHELL_RC`] puts it there instead: a spawn can only find the stub by going through
    /// a login *and interactive* shell.
    LoginShellOnly,
}

/// Where the fixture is told to place a new pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// A tab of its own, beside every other tab of the mux's single window.
    NewTab,
    /// A split of the named pane's whole window, at its right edge — same tab.
    SplitOf(u64),
    /// A plain 40-cell split at the named pane's **left**, in its tab (`split-pane --pane-id p
    /// --left --cells 40`): agentlemancer as the sidebar of a plain-split tab (`docs/wezterm.md`'s
    /// toggle, `ADR-0033`), not a `--top-level` one.
    SidebarOf(u64),
    /// A pane in a window of its own (`spawn --new-window`): the mux's second (or later) window.
    NewWindow,
}

/// One pane, as `wezterm cli list --format json` reports it.
///
/// Only the fields a journey asserts on. `left_col` is what makes "the new pane is at the
/// window's right edge" checkable without a GUI: it is the pane's column offset inside its tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    /// The pane's own id.
    pub pane_id: u64,
    /// The tab it currently belongs to — what Call changes.
    pub tab_id: u64,
    /// The window it currently belongs to.
    pub window_id: u64,
    /// Its left edge, in cells, inside its tab.
    pub left_col: u64,
    /// Its top edge, in rows, inside its tab.
    pub top_row: u64,
    /// Whether it is the active pane **of its own tab** — what Jump changes.
    pub is_active: bool,
    /// The pane's reported title.
    pub title: String,
}

/// One pane's shape in its tab, as `wezterm cli list --format json` reports it: what the cockpit's
/// journeys (`ADR-0033`: zoom, the width cut) assert on, read apart from [`Pane`] so a listing
/// that stops reporting either field fails the journey that needs it rather than defaulting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneShape {
    /// The pane's own id.
    pub pane_id: u64,
    /// The tab it belongs to.
    pub tab_id: u64,
    /// Its width in cells (`size.cols`).
    pub cols: u64,
    /// Whether it is its tab's zoomed pane (`is_zoomed`).
    pub is_zoomed: bool,
}

/// What this mux does with `split-pane --move-pane-id <p> --pane-id <anchor>` when `<p>` is
/// **already in the anchor's tab** — measured per run, never assumed, because the two `WezTerm`
/// generations this suite has met answer it differently.
///
/// The two variants are the only two answers ever observed here; anything else is a *third*
/// behaviour, and [`Harness::same_tab_move`] refuses rather than folding it into one of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SameTabMove {
    /// **wezterm 20240203-110809-5046fc22**, recorded 2026-08: a genuine hazard. `wezterm cli`
    /// exits non-zero ("invalid `pane_index` …; cannot split!") **and tears the source pane out of
    /// its tab anyway** — gone from `wezterm cli list`, yet still running and still addressable by
    /// id. `ADR-0005` calls this "the orphan", and it is why `agentlemancer_system::wezterm`'s
    /// `GuardedMove` makes the invocation unspellable rather than merely avoided.
    ErrorsAndOrphans,
    /// **wezterm 20260810-043511-e723cf50 (nightly)**, measured 2026-08-11: the same call
    /// *succeeds*, answers the moved pane's own id, and really performs the move inside the tab.
    /// Nothing errors and nothing is orphaned (`docs/wezterm-notes.md`'s dated field report).
    MovesWithinTheTab,
}

/// A `wezterm-gui` window attached to a harness's private mux as a **client** of its `unix` domain (`wezterm connect
/// unix`), killed on drop — the one thing that makes `wezterm cli list-clients` name a focused pane and the one shape
/// in which `activate-tab` then `activate-pane` loses the focus (Arc 22 slice 4's desk, F-1/F-2). Needs a display.
pub struct GuiClient {
    child: Child,
}

impl Drop for GuiClient {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// A private headless `WezTerm`, a private data dir, and the fixtures that drive them.
///
/// Field order is load-bearing: `mux` is declared before the temp directory, so the mux server is
/// reaped before the tree holding its socket and logs is removed.
pub struct Harness {
    /// The private `wezterm-mux-server`, killed in `Drop`.
    mux: Child,
    /// The temp tree itself, held only so that dropping the harness removes it. Every path is
    /// taken from `root_path` below, which is why this binding is never read.
    _root: TempDir,
    /// The temp tree's path with every symlink resolved.
    ///
    /// Load-bearing, not tidiness. On macOS a temp dir is handed out as `/var/folders/…`, which
    /// is a symlink to `/private/var/folders/…`; a shell started in it reports the *resolved*
    /// path as `$PWD`, while a path the harness wrote into a fixture file keeps the unresolved
    /// one. agentlemancer would then see two spellings of one folder and — correctly, given what it
    /// was told — build two Groups with the same title. Resolving once, here, is what makes the
    /// folder the fixtures claim and the folder their processes run in the same string.
    root_path: PathBuf,
    /// The `wezterm` binary every `wezterm cli` call goes through.
    wezterm: PathBuf,
    /// The agentlemancer binary under test.
    agentlemancer: PathBuf,
    /// The environment handed to every child, ambient values excluded.
    env: BTreeMap<String, OsString>,
    /// How long [`Harness::wait_for`] waits.
    timeout: Duration,
    /// [`PRESENTATION_VAR`], read once at the start.
    presentation: Option<Presentation>,
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Harness {
    /// Builds the temp tree, writes the fixtures, and starts the private mux server.
    ///
    /// `Ok(None)` means the suite was skipped because no `WezTerm` binaries could be found; the
    /// reason is already on stderr. [`REQUIRE_VAR`] turns that case into an error instead.
    ///
    /// # Errors
    ///
    /// A missing agentlemancer binary (with the `cargo build` that fixes it), any filesystem failure
    /// building the tree, a mux server that will not start, or a mux server whose socket never
    /// answers within the deadline. Every one of them leaves nothing running.
    pub fn start() -> Result<Option<Self>> {
        Self::start_with_mux_lua("")
    }

    /// [`Self::start`], with the stub Harnesses reachable **only through a login shell**
    /// ([`AgentResolution::LoginShellOnly`]).
    ///
    /// The sandbox's own version of the 2026-08-10 incident (`ADR-0010`): the mux server is given
    /// a `PATH` that does not contain the stubs, exactly as a Dock-launched `WezTerm` is given one
    /// that does not contain `~/.opencode/bin`, and the sandbox `$HOME`'s [`LOGIN_SHELL_RC`]
    /// exports it instead. A Resurrect then works only if agentlemancer really does spawn through a
    /// login shell.
    ///
    /// # Errors
    ///
    /// See [`Self::start`].
    pub fn start_resolving_agents_through_the_login_shell() -> Result<Option<Self>> {
        Self::start_with("", AgentResolution::LoginShellOnly)
    }

    /// [`Self::start`], with `lua` appended to the private mux server's own `wezterm.lua`.
    ///
    /// The extra source is inserted **before** the config table is returned, with `config`
    /// already in scope, so it may register `wezterm.on` handlers or schedule timers, or override
    /// a default such as the window's width ([`window_cols_lua`]). `tests/portal_animation_mechanics.rs` uses it
    /// to reach `pane:inject_output`, a function that is only spellable from `WezTerm`'s own Lua;
    /// the journeys that need the detail pane, to open a wider window. Every isolation
    /// guarantee of [`Self::start`] still holds, including the "a fresh private mux has exactly
    /// one pane" proof, so a spike cannot buy its Lua hook by weakening the prime test rule.
    ///
    /// # Errors
    ///
    /// See [`Self::start`]. Lua that does not compile is not detected here: the mux server logs
    /// it and carries on with a default config, which surfaces as the spike's own assertion
    /// failing.
    pub fn start_with_mux_lua(lua: &str) -> Result<Option<Self>> {
        Self::start_with(lua, AgentResolution::OnPath)
    }

    /// [`Self::start_with_mux_lua`], with `shims` on every child's `PATH` ahead of the stub
    /// Harnesses and `WezTerm` (after the stand-in `gh`): a journey writes its own `git` or
    /// `wezterm` wrapper there — before or after the start, only the directory must exist — to
    /// make one call of a real program fail while every other runs the real one.
    ///
    /// # Errors
    ///
    /// See [`Self::start_with_mux_lua`].
    pub fn start_with_mux_lua_and_path_shims(lua: &str, shims: &Path) -> Result<Option<Self>> {
        Self::start_with_child_environment(
            lua,
            AgentResolution::OnPath,
            &[shims.to_path_buf()],
            &BTreeMap::new(),
        )
    }

    /// The directory holding the `wezterm` and `wezterm-mux-server` this run uses, or `None`
    /// where [`Self::start`] would skip: what a `wezterm` wrapper journeys write must `exec`.
    #[must_use]
    pub fn wezterm_dir() -> Option<PathBuf> {
        find_wezterm_dir()
    }

    /// [`Self::start`], with a recording `wezterm` first on agentlemancer's `PATH` after the stand-in
    /// `gh`: every `wezterm cli` crossing a child makes is logged with its class and pane before
    /// the real binary runs ([`WeztermCrossings`]). The harness's own `cli` calls name the real
    /// binary by path and are never counted.
    ///
    /// # Errors
    ///
    /// See [`Self::start`]; or a recorder that could not be written.
    pub fn start_counting_wezterm_crossings() -> Result<Option<(Self, WeztermCrossings)>> {
        Self::start_counting_wezterm_crossings_with_mux_lua("")
    }

    /// [`Self::start_counting_wezterm_crossings`], with `lua` appended to the private mux
    /// server's own `wezterm.lua` as [`Self::start_with_mux_lua`] appends it.
    ///
    /// # Errors
    ///
    /// See [`Self::start_counting_wezterm_crossings`] and [`Self::start_with_mux_lua`].
    pub fn start_counting_wezterm_crossings_with_mux_lua(
        lua: &str,
    ) -> Result<Option<(Self, WeztermCrossings)>> {
        let Some(wezterm_dir) = find_wezterm_dir() else {
            // The ordinary start reports the missing WezTerm (a skip, or a failure under
            // `REQUIRE_VAR`); it cannot answer a harness here.
            return match Self::start_with_mux_lua(lua)? {
                None => Ok(None),
                Some(_) => bail!("WezTerm was found by the start but not by the recorder"),
            };
        };
        let crossings = WeztermCrossings::install(&wezterm_dir.join("wezterm"))?;
        let harness = Self::start_with_child_environment(
            lua,
            AgentResolution::OnPath,
            &[crossings.bin_dir()],
            &BTreeMap::new(),
        )?;
        Ok(harness.map(|harness| (harness, crossings)))
    }

    /// [`Self::start_with_mux_lua`] and
    /// [`Self::start_resolving_agents_through_the_login_shell`]'s shared body: the one place a
    /// harness is built, so the two knobs cannot drift into two setups.
    ///
    /// # Errors
    ///
    /// See [`Self::start`]. A missing login shell is reported the same way a missing `WezTerm` is
    /// — a loud skip, or a failure under [`REQUIRE_VAR`] — because agentlemancer now spawns every
    /// agent through it (`ADR-0010`), so a machine without one cannot run the spawn journeys at
    /// all and must not pretend it did.
    fn start_with(lua: &str, resolution: AgentResolution) -> Result<Option<Self>> {
        Self::start_with_child_environment(lua, resolution, &[], &BTreeMap::new())
    }

    /// Starts the ordinary isolated harness with additional fixture-owned executables and
    /// environment. Arc 6 uses this before the mux starts, so every child sees the same shims.
    pub(crate) fn start_with_child_environment(
        lua: &str,
        resolution: AgentResolution,
        path_prefix: &[PathBuf],
        extra_env: &BTreeMap<String, OsString>,
    ) -> Result<Option<Self>> {
        // An invalid presentation fails setup before anything starts (P7).
        let presentation = presentation_from_env()?;
        if !agentlemancer_system::login_shell::is_available() {
            let reason = format!(
                "no runnable login shell at {}: agentlemancer spawns every Summon and Resurrect \
                 through it (ADR-0010), so no journey here could exercise a real spawn",
                agentlemancer_system::login_shell::LOGIN_SHELL
            );
            if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
                bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
            }
            eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
            return Ok(None);
        }

        let Some(wezterm_dir) = find_wezterm_dir() else {
            let searched = wezterm_candidates()
                .iter()
                .map(|dir| dir.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let reason = format!(
                "no `wezterm` + `wezterm-mux-server` pair found: expected both in ${WEZTERM_DIR_VAR}, \
                 on PATH, or in {MACOS_WEZTERM_DIR}, found neither in any of [{searched}]"
            );
            if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
                bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
            }
            eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
            eprintln!(
                "agentlemancer-e2e: install WezTerm, or point ${WEZTERM_DIR_VAR} at its binaries; \
                 set ${REQUIRE_VAR}=1 to make this a failure instead"
            );
            return Ok(None);
        };

        let agentlemancer = find_agentlemancer_bin()?;
        let root = TempDir::new().context("a temp dir for the harness must be creatable")?;
        let root_path = std::fs::canonicalize(root.path())
            .with_context(|| format!("resolving {}", root.path().display()))?;
        let layout = Layout::new(&root_path);
        layout.create()?;
        if let Some(presentation) = presentation {
            // The initial config, so a journey that writes none still runs in this presentation.
            let dir = layout.xdg_config().join("agentlemancer");
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
            std::fs::write(
                dir.join("config.toml"),
                inject_presentation("", Some(presentation)),
            )
            .context("writing the initial config.toml")?;
        }

        let wezterm = wezterm_dir.join("wezterm");
        let mux_server = wezterm_dir.join("wezterm-mux-server");
        let env = build_env_with(&layout, &wezterm_dir, resolution, path_prefix, extra_env);
        write_fixtures(&layout, &agentlemancer)?;
        write_login_shell_rc(&layout, resolution)?;
        write_mux_config(&layout, lua)?;

        let log = std::fs::File::create(layout.mux_log())
            .with_context(|| format!("creating {}", layout.mux_log().display()))?;
        let errors = log
            .try_clone()
            .context("the mux server's log handle must be cloneable")?;
        let mut command = Command::new(&mux_server);
        command
            .arg("--config-file")
            .arg(layout.config())
            .stdin(Stdio::null())
            .stdout(Stdio::from(log))
            .stderr(Stdio::from(errors));
        apply_env(&mut command, &env);
        let mux = command
            .spawn()
            .with_context(|| format!("starting {}", mux_server.display()))?;

        let harness = Self {
            mux,
            _root: root,
            root_path,
            wezterm,
            agentlemancer,
            env,
            timeout: timeout(),
            presentation,
        };
        harness.await_mux()?;
        Ok(Some(harness))
    }

    /// Empties the mux, *then* stops it. Order is the whole point.
    ///
    /// `wezterm cli` **starts a mux server** when the socket it was told to use is not there, and
    /// agentlemancer's own poll loop calls `wezterm cli list` about once a second. Killing the server
    /// out from under a running agentlemancer therefore left a daemonized `wezterm-mux-server` behind
    /// on every run — pointed at this test's socket, so never at anything of the user's, but a
    /// leak all the same. Closing every pane first ends each agentlemancer (`kill-pane` hangs up its
    /// pty), and only once nothing is left to ask does the server go.
    ///
    /// Best effort by necessity: `Drop` has nobody to report to. Bounded by
    /// [`SHUTDOWN_GRACE`] so a wedged pane delays a test run rather than hanging it.
    fn shutdown(&mut self) {
        if let Ok(panes) = self.panes() {
            for pane in panes {
                let _ = self.cli(&["kill-pane", "--pane-id", &pane.pane_id.to_string()]);
            }
        }
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        while Instant::now() < deadline {
            match self.panes() {
                // Nothing left to poll the mux, or no mux left to poll: either way the window
                // where an auto-start could happen is closed.
                Ok(panes) if panes.is_empty() => break,
                Err(_) => break,
                Ok(_) => std::thread::sleep(POLL_INTERVAL),
            }
        }
        let _ = self.mux.kill();
        let _ = self.mux.wait();
    }

    /// Blocks until the private mux answers `cli list`, and **proves it is the private one**.
    ///
    /// The proof is the prime test rule made structural rather than assumed. Everything after
    /// this point spawns processes, sends keystrokes, and kills panes; if `wezterm cli` were
    /// somehow talking to the developer's own running `WezTerm` instead of this test's mux
    /// server, all of that would land there. A freshly started `wezterm-mux-server` has exactly
    /// one pane — its own initial one — so *any* other count means the socket is not ours, and
    /// the harness refuses to go on rather than guessing which panes are safe to touch.
    ///
    /// # Errors
    ///
    /// The mux server's own log, verbatim, when the socket never answers inside the deadline; or
    /// a refusal naming every pane found, when the answer is not a fresh private mux's.
    fn await_mux(&self) -> Result<()> {
        let deadline = Instant::now() + self.timeout;
        loop {
            if let Ok(panes) = self.panes()
                && !panes.is_empty()
            {
                if panes.len() > 1 {
                    bail!(
                        "refusing to run: `wezterm cli` answered with {} panes where a freshly \
                         started private mux server has exactly one, so the socket at {} is not \
                         this test's. Nothing has been spawned, sent, or killed. Found: {panes:#?}",
                        panes.len(),
                        self.layout().socket().display(),
                    );
                }
                return Ok(());
            }
            if Instant::now() >= deadline {
                let log = std::fs::read_to_string(self.layout().mux_log()).unwrap_or_default();
                bail!(
                    "the private mux server never answered on {}: expected `wezterm cli list` to \
                     report its initial pane within {:?}, found nothing. Its log:\n{log}",
                    self.layout().socket().display(),
                    self.timeout
                );
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    /// The temp-tree layout every path below is derived from.
    #[must_use]
    fn layout(&self) -> Layout {
        Layout::new(&self.root_path)
    }

    /// agentlemancer's isolated data directory — `$AGENTLEMANCER_DATA_DIR` for every child.
    #[must_use]
    pub fn data_dir(&self) -> PathBuf {
        self.layout().data()
    }

    /// The event-log root inside [`Self::data_dir`].
    #[must_use]
    pub fn events_root(&self) -> PathBuf {
        self.layout().events()
    }

    /// The recording stand-in `gh` first on every child's `PATH` (R27): read what it was
    /// asked with [`GhStandIn::calls`], point it at a fixture answer with
    /// [`GhStandIn::set_answer`].
    #[must_use]
    pub fn gh(&self) -> GhStandIn {
        GhStandIn::at(&self.layout().gh_dir())
    }

    /// The isolated `~/.claude` every Session's transcript is written into.
    #[must_use]
    pub fn claude_home(&self) -> PathBuf {
        self.layout().claude_home()
    }

    /// The folder every journey's Sessions live in — the Crypt rendered as `PROJECT_NAME`.
    #[must_use]
    pub fn work_dir(&self) -> PathBuf {
        self.layout().work()
    }

    /// The isolated `$XDG_CONFIG_HOME` every child of this harness sees — where a real opencode
    /// reads its `opencode/opencode.json` and agentlemancer installs its opencode Integration.
    #[must_use]
    pub fn xdg_config_dir(&self) -> PathBuf {
        self.layout().xdg_config()
    }

    /// The isolated `$XDG_DATA_HOME` every child of this harness sees — where a real opencode
    /// keeps `opencode/opencode.db`.
    #[must_use]
    pub fn xdg_data_dir(&self) -> PathBuf {
        self.layout().xdg_data()
    }

    /// Isolated `config_dir()/spells` used by the running sidebar.
    #[must_use]
    pub fn spells_dir(&self) -> PathBuf {
        self.layout()
            .xdg_config()
            .join("agentlemancer")
            .join("spells")
    }

    /// Writes one executable Spell into the isolated Spellbook.
    ///
    /// # Errors
    ///
    /// Any failure creating the folder, writing the bytes, or setting executable permissions.
    pub fn write_spell(&self, name: &str, body: &str) -> Result<PathBuf> {
        let dir = self.spells_dir();
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join(name);
        agentlemancer_testkit::write_executable(&path, body)?;
        Ok(path)
    }

    /// The agentlemancer binary under test.
    #[must_use]
    pub fn agentlemancer_bin(&self) -> &Path {
        &self.agentlemancer
    }

    /// The stub `claude` the fixtures run and Resurrect execs off `PATH`.
    #[must_use]
    pub fn stub_bin(&self) -> PathBuf {
        self.layout().stub()
    }

    /// The stub `opencode` — emits no hook events, and Resurrect execs it off `PATH` exactly as
    /// it would the real thing.
    #[must_use]
    pub fn opencode_stub_bin(&self) -> PathBuf {
        self.layout().opencode_stub()
    }

    /// The isolated omp agent root — the value of `$PI_CODING_AGENT_DIR` in every child.
    ///
    /// This is where `Omp::observe` reads its `sessions/` tree and where the Integration's
    /// extension file lives. Journeys that need to seed omp Sessions write under here.
    #[must_use]
    pub fn omp_agent_dir(&self) -> PathBuf {
        self.layout().omp_agent_dir()
    }

    /// The stub `omp` the fixtures run — emits no hook events, its name is `omp` on `PATH`.
    ///
    /// The shebang interpreter is named `omp` so `argv[0]` reports the harness's own binary
    /// name, exactly as a real install does.
    #[must_use]
    pub fn omp_stub_bin(&self) -> PathBuf {
        self.layout().omp_stub()
    }

    // -- driving the mux ----------------------------------------------------------------

    /// Runs one `wezterm cli` subcommand against the private mux and returns its stdout.
    ///
    /// `--no-auto-start` on purpose: if the private socket ever went away, the default is to
    /// *start a server* — and a harness that silently ran against a freshly spawned one would be
    /// testing something nobody set up.
    ///
    /// # Errors
    ///
    /// The invocation, its exit status, and its stderr verbatim, when it could not be run or did
    /// not succeed.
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
    /// A `wezterm cli list` that failed, or output that is not the JSON array of pane objects
    /// this parses.
    pub fn panes(&self) -> Result<Vec<Pane>> {
        let stdout = self.cli(&["list", "--format", "json"])?;
        let value: Value = serde_json::from_str(&stdout)
            .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
        let entries = value
            .as_array()
            .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
        entries.iter().map(parse_pane).collect()
    }

    /// One pane by id.
    ///
    /// # Errors
    ///
    /// A failed listing, or no pane with that id this tick.
    pub fn pane(&self, pane: u64) -> Result<Pane> {
        self.panes()?
            .into_iter()
            .find(|found| found.pane_id == pane)
            .ok_or_else(|| anyhow!("no pane {pane} in the private mux"))
    }

    /// Every pane's [`PaneShape`], as the mux reports it now.
    ///
    /// # Errors
    ///
    /// A failed listing, or a pane object missing `size.cols` or `is_zoomed`.
    pub fn shapes(&self) -> Result<Vec<PaneShape>> {
        let stdout = self.cli(&["list", "--format", "json"])?;
        let value: Value = serde_json::from_str(&stdout)
            .with_context(|| format!("parsing `wezterm cli list --format json`: {stdout}"))?;
        let entries = value
            .as_array()
            .ok_or_else(|| anyhow!("expected a JSON array of panes, found {stdout}"))?;
        entries.iter().map(parse_pane_shape).collect()
    }

    /// One pane's [`PaneShape`].
    ///
    /// # Errors
    ///
    /// See [`Self::shapes`]; or no pane with that id.
    pub fn shape(&self, pane: u64) -> Result<PaneShape> {
        self.shapes()?
            .into_iter()
            .find(|found| found.pane_id == pane)
            .ok_or_else(|| anyhow!("no pane {pane} in the private mux"))
    }

    /// Resizes `pane` — a pane at its tab's **left** edge with a neighbour to its right, such as
    /// a [`Placement::SidebarOf`] — to exactly `cols` cells with `adjust-pane-size`, each step
    /// confirmed on `cli list`, never on time.
    ///
    /// # Errors
    ///
    /// A failed call, a step the mux never showed, or a width not reached within a few steps.
    pub fn resize_to(&self, pane: u64, cols: u64) -> Result<()> {
        const STEPS: usize = 6;
        for _ in 0..STEPS {
            let now = self.shape(pane)?.cols;
            if now == cols {
                return Ok(());
            }
            let (direction, amount) = if now < cols {
                ("Right", cols - now)
            } else {
                ("Left", now - cols)
            };
            self.cli(&[
                "adjust-pane-size",
                "--pane-id",
                &pane.to_string(),
                "--amount",
                &amount.to_string(),
                direction,
            ])?;
            self.wait_for(&format!("pane {pane} to leave {now} columns"), |harness| {
                Ok((harness.shape(pane)?.cols != now).then_some(()))
            })?;
        }
        bail!(
            "pane {pane} never reached {cols} columns in {STEPS} steps: {:?}",
            self.shape(pane)?
        )
    }

    /// The visible text of one pane's screen.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli get-text`.
    pub fn text(&self, pane: u64) -> Result<String> {
        self.cli(&["get-text", "--pane-id", &pane.to_string()])
    }

    /// One pane's screen read as agentlemancer's sidebar ([`SidebarScreen`]): its plain text and the
    /// line wearing the selection tint. A header's, a worktree row's and an agent row's
    /// selection is the tint alone (Arc 18, R3), so the selection is read from
    /// `get-text --escapes` beside the plain `get-text` — the two read again until they describe
    /// the same frame, line for line.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli get-text`, or two reads that never agreed.
    pub fn sidebar(&self, pane: u64) -> Result<SidebarScreen> {
        const ATTEMPTS: usize = 20;
        let pane_arg = pane.to_string();
        for _ in 0..ATTEMPTS {
            let text = self.text(pane)?;
            let escaped = self.cli(&["get-text", "--pane-id", &pane_arg, "--escapes"])?;
            if let Some(screen) = SidebarScreen::read(text, &escaped) {
                return Ok(screen);
            }
            std::thread::sleep(POLL_INTERVAL);
        }
        bail!("pane {pane}'s plain and escaped screens never showed one frame in {ATTEMPTS} reads")
    }

    /// What `wezterm --version` reports for the binaries this harness drives.
    ///
    /// Best effort by design, and never an error: it exists to *name the generation* in a message
    /// a human is about to read, and a version that could not be asked must not turn a real
    /// finding into a harness failure. The unaskable cases say so in words rather than passing
    /// themselves off as a version.
    #[must_use]
    pub fn wezterm_version(&self) -> String {
        let mut command = Command::new(&self.wezterm);
        command.arg("--version");
        apply_env(&mut command, &self.env);
        match command.output() {
            Ok(output) => {
                let reported = String::from_utf8_lossy(&output.stdout).trim().to_owned();
                if reported.is_empty() {
                    "a `wezterm --version` that answered nothing".to_owned()
                } else {
                    reported
                }
            }
            Err(error) => format!("a `wezterm --version` that would not run ({error})"),
        }
    }

    /// Runs one `split-pane --move-pane-id` invocation whose source pane is **already in the
    /// destination's tab**, and says which of the two known mux generations answered.
    ///
    /// `invocation` is spelled by the caller, in full, so each spike keeps pinning its own argv
    /// shape (with or without `--top-level`) rather than a shape this helper chose for it.
    ///
    /// The answer is read off the *outcome*, not off `wezterm --version`: what a test needs to
    /// know is what this mux actually does, and a version string is a claim about that at best.
    ///
    /// # Errors
    ///
    /// A failed listing — or, deliberately, a **third** behaviour: anything that is neither known
    /// answer is refused, naming the version, the exit outcome, whether the pane is still listed,
    /// whether it still answers `get-text`, and the whole pane tree. That refusal is the point of
    /// running this from a spike at all — it is how the suite finds out the world moved again.
    pub fn same_tab_move(
        &self,
        invocation: &[&str],
        moved: u64,
        anchor: u64,
    ) -> Result<SameTabMove> {
        let outcome = self.cli(invocation);
        let listing = self.panes()?;
        let moved_now = listing.iter().find(|pane| pane.pane_id == moved);
        let anchor_now = listing.iter().find(|pane| pane.pane_id == anchor);
        let addressable = self.text(moved).is_ok();
        match (&outcome, moved_now, anchor_now) {
            (Err(error), None, _)
                if addressable && format!("{error:#}").contains("cannot split") =>
            {
                Ok(SameTabMove::ErrorsAndOrphans)
            }
            (Ok(_), Some(moved_pane), Some(anchor_pane))
                if moved_pane.tab_id == anchor_pane.tab_id =>
            {
                Ok(SameTabMove::MovesWithinTheTab)
            }
            (outcome, moved_now, anchor_now) => bail!(
                "a THIRD `--move-pane-id`-within-one-tab behaviour, on {}: neither the 20240203 \
                 error-and-orphan nor the 20260810 clean move. `wezterm cli {}` answered {:?}; \
                 pane {moved} is now {moved_now:?} and the anchor {anchor} is {anchor_now:?}; \
                 get-text on {moved} {}. This is a spike refusing to guess — measure it, then \
                 teach `SameTabMove` the new answer.\n{}",
                self.wezterm_version(),
                invocation.join(" "),
                outcome.as_ref().map_err(|error| format!("{error:#}")),
                if addressable {
                    "still answers"
                } else {
                    "no longer answers"
                },
                self.diagnostics(),
            ),
        }
    }

    /// Sends `text` to a pane exactly as typed — no bracketed paste.
    ///
    /// `--no-paste` is what makes a single character a keystroke rather than a paste the harness
    /// might treat differently. Enter is `"\r"`, the byte a terminal actually delivers.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli send-text`.
    pub fn send(&self, pane: u64, text: &str) -> Result<()> {
        self.cli(&[
            "send-text",
            "--pane-id",
            &pane.to_string(),
            "--no-paste",
            text,
        ])?;
        Ok(())
    }

    /// Sends one line and the Enter that submits it.
    ///
    /// # Errors
    ///
    /// See [`Self::send`].
    pub fn send_line(&self, pane: u64, line: &str) -> Result<()> {
        self.send(pane, &format!("{line}\r"))
    }

    /// Starts `argv` in a new pane of the private mux, in `cwd`, and answers its pane id.
    ///
    /// Anchored on the mux's initial pane (`--pane-id 0`) rather than on `$WEZTERM_PANE`, which
    /// the harness deliberately never sets: a harness whose placement depended on the developer's
    /// own pane would behave differently inside and outside `WezTerm`.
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

    // -- the program under test, and its fixtures ---------------------------------------

    /// Starts agentlemancer in a pane and waits for its first frame.
    ///
    /// # Errors
    ///
    /// A spawn that failed, or a sidebar whose footer never appeared inside the deadline.
    pub fn start_agentlemancer(&self, placement: Placement) -> Result<u64> {
        let bin = self.agentlemancer.to_string_lossy().into_owned();
        let pane = self.spawn_pane(placement, &self.work_dir(), &[&bin])?;
        // Plain's hint and immersive's keycaps read `q quit`; the ascii keycaps `[q] quit`
        // (Arc 20 slice 6) — the same key offered, in either look.
        self.wait_for_text(pane, "agentlemancer's first frame (its footer)", |text| {
            text.contains("q quit") || text.contains("[q] quit")
        })?;
        Ok(pane)
    }

    /// Starts agentlemancer in a pane and waits for its first frame **showing `footer`**.
    ///
    /// The footer shows a startup notice in place of the key hint (existing behaviour; `ADR-0051`'s
    /// notices among them), so a config that makes a notice — an invalid `[theme] mode` — never
    /// shows `q quit`; the test that configured the notice names
    /// the words it expects and the start waits for exactly those. No start waits for a looser
    /// predicate: [`Harness::start_agentlemancer`] keeps its wait for the hint.
    ///
    /// # Errors
    ///
    /// A spawn that failed, or a sidebar whose footer never showed `footer` inside the deadline.
    pub fn start_agentlemancer_expecting_footer(
        &self,
        placement: Placement,
        footer: &str,
    ) -> Result<u64> {
        let bin = self.agentlemancer.to_string_lossy().into_owned();
        let pane = self.spawn_pane(placement, &self.work_dir(), &[&bin])?;
        self.wait_for_text(pane, "agentlemancer's first frame (its footer)", |text| {
            text.contains(footer)
        })?;
        Ok(pane)
    }

    /// Starts one stub Harness in a pane, as Session `session`, and waits until it is ready.
    ///
    /// The stub is exec'd by its own path, whose final component is `claude` — which is what
    /// makes `agentlemancer_system::ps` attribute the process to Claude Code, exactly as it would a
    /// real one.
    ///
    /// # Errors
    ///
    /// A spawn that failed, or a stub whose ready line never appeared inside the deadline.
    pub fn start_fixture(&self, placement: Placement, session: &str) -> Result<u64> {
        let stub = self.stub_bin().to_string_lossy().into_owned();
        let pane = self.spawn_pane(
            placement,
            &self.work_dir(),
            &[&stub, "--e2e-session", session],
        )?;
        self.wait_for_text(pane, &format!("the stub agent for {session}"), |text| {
            text.contains(&format!("fixture ready: {session}"))
        })?;
        Ok(pane)
    }

    /// [`Self::start_fixture`] with an explicit Session folder for context-sensitive journeys.
    ///
    /// # Errors
    ///
    /// The same spawn and readiness failures as [`Self::start_fixture`].
    pub fn start_fixture_in(
        &self,
        placement: Placement,
        session: &str,
        folder: &Path,
    ) -> Result<u64> {
        let stub = self.stub_bin().to_string_lossy().into_owned();
        let pane = self.spawn_pane(placement, folder, &[&stub, "--e2e-session", session])?;
        self.wait_for_text(pane, &format!("the stub agent for {session}"), |text| {
            text.contains(&format!("fixture ready: {session}"))
        })?;
        Ok(pane)
    }

    /// Spawns the omp stub in a new pane as `omp --resume <session>` — the argv hint the
    /// adapter's `session_in_argv` accepts — and waits for its ready line.
    ///
    /// The stub emits no hook events and holds **no** session file open until told: it reads
    /// control lines from its pane — `open` (append-open the depth-2
    /// `<agent root>/sessions/*/*_<session>.jsonl`, the identity-proven shape), `close`,
    /// `title <text>` (writes `OSC 0;<text> BEL`, omp's own title sequence), `crumb` (writes
    /// omp's per-terminal breadcrumb `<agent root>/terminal-sessions/<tty id>` naming that file,
    /// as a real omp does at startup), `end`. The session
    /// file must be pre-written under [`Self::omp_agent_dir`] by the caller before `open`.
    ///
    /// # Errors
    ///
    /// A spawn that failed, or a stub whose ready line never appeared inside the deadline.
    pub fn start_omp_fixture(&self, placement: Placement, session: &str) -> Result<u64> {
        let stub = self.omp_stub_bin().to_string_lossy().into_owned();
        let pane = self.spawn_pane(placement, &self.work_dir(), &[&stub, "--resume", session])?;
        self.wait_for_text(pane, &format!("the omp stub for {session}"), |text| {
            text.contains("e2e omp fixture ready")
        })?;
        Ok(pane)
    }

    /// Spawns the omp stub in a new pane as a **fresh** omp — no `--resume`, so its argv names
    /// no Session — that still knows which Session it stands for (`--e2e-session <session>`, a
    /// flag no real omp has and `session_in_argv` does not read). Same control lines as
    /// [`Self::start_omp_fixture`]; `crumb` is the only record tying this process to its Session.
    ///
    /// # Errors
    ///
    /// A spawn that failed, or a stub whose ready line never appeared inside the deadline.
    pub fn start_fresh_omp_fixture(&self, placement: Placement, session: &str) -> Result<u64> {
        let stub = self.omp_stub_bin().to_string_lossy().into_owned();
        let pane = self.spawn_pane(
            placement,
            &self.work_dir(),
            &[&stub, "--e2e-session", session],
        )?;
        self.wait_for_text(pane, &format!("the fresh omp stub for {session}"), |text| {
            text.contains("e2e omp fixture ready")
        })?;
        Ok(pane)
    }

    /// Waits until the realtime clock is past the **start interval** of a process known to be running at `up`
    /// (a `SystemTime` read after the process's ready line was on screen, so its true start is not later).
    ///
    /// A breadcrumb names its Session only when its mtime is after the process's start (ADR-0028's 2026-11-16
    /// amendment, ADR-0059): strictly after the start interval's `latest` for a fine start (Linux, about 20 ms
    /// above the start), strictly after its `earliest` for a whole-second one (macOS: the start's own second is
    /// enough). A journey whose positive case is a *fresh* omp's own crumb waits here conservatively, past the
    /// widest interval either OS can give, so the write is decidable on both by a margin; the rule itself does not
    /// require it on macOS. This is a wait on the clock, never a sleep: it returns the instant `SystemTime::now()`
    /// exceeds `up + START_INTERVAL_CLEARED`, so a file written after it has an mtime above any `latest` the
    /// interval can have (one second plus a few tens of milliseconds of reading skew and mtime granularity).
    ///
    /// # Errors
    ///
    /// The clock did not reach the gate inside the suite's deadline.
    pub fn wait_past_process_start(&self, up: std::time::SystemTime) -> Result<()> {
        /// One second (macOS's `lstart` resolution) plus 250 ms, far above Linux's ~20 ms interval and the
        /// kernel's coarse-clock lag.
        const START_INTERVAL_CLEARED: Duration = Duration::from_millis(1_250);
        let gate = up + START_INTERVAL_CLEARED;
        self.wait_for("the clock to clear the stub's start interval", |_| {
            Ok((std::time::SystemTime::now() > gate).then_some(()))
        })
    }

    /// Appends one hook event through the **real** `agentlemancer hook` subcommand.
    ///
    /// Used only to lay down a *past* — the events a Session left behind before this test's
    /// agentlemancer ever started. Nothing here re-spells the event-file format: the one-way door is
    /// written by its owner.
    ///
    /// # Errors
    ///
    /// A reporter that could not be run, or that wrote a diagnostic to stderr (it always exits
    /// 0 by contract, so stderr is the only place a failure shows).
    pub fn hook(&self, session: &str, kind: &str, pane: Option<u64>) -> Result<()> {
        let payload = serde_json::json!({
            "session_id": session,
            "cwd": self.work_dir().to_string_lossy(),
            "hook_event_name": kind,
        });
        self.run_hook("claude", session, kind, &payload, pane)
    }

    /// [`Self::hook`] with an explicit event folder matching a context-sensitive fixture.
    ///
    /// # Errors
    ///
    /// See [`Self::hook`].
    pub fn hook_in(
        &self,
        session: &str,
        kind: &str,
        pane: Option<u64>,
        folder: &Path,
    ) -> Result<()> {
        let payload = serde_json::json!({
            "session_id": session,
            "cwd": folder.to_string_lossy(),
            "hook_event_name": kind,
        });
        self.run_hook("claude", session, kind, &payload, pane)
    }

    /// Appends one **opencode-shaped** hook event through the real `agentlemancer hook opencode`
    /// subcommand — the plugin's own four-field payload (`type`/`session`/`directory`/`pane`,
    /// `agentlemancer_agents::opencode`'s own docs), never the Claude Code shape [`Self::hook`] writes.
    ///
    /// `pane` is deliberately not a parameter: every real caller of this method wants a *stale*
    /// event — evidence of a Session's folder, never of its liveness — which is exactly the shape
    /// of the one event opencode's plugin fires that this journey can lay down ahead of time
    /// (`session.created`; ADR-0002's 2026-08-09 addendum, "a resumed opencode Session emits no
    /// plugin event at all" — there is no exit event to write either).
    ///
    /// # Errors
    ///
    /// See [`Self::hook`].
    pub fn hook_opencode(&self, session: &str, kind: &str) -> Result<()> {
        let payload = serde_json::json!({
            "type": kind,
            "session": session,
            "directory": self.work_dir().to_string_lossy(),
        });
        self.run_hook("opencode", session, kind, &payload, None)
    }

    /// The shared plumbing behind [`Self::hook`] and [`Self::hook_opencode`]: run
    /// `agentlemancer hook <harness>`, feed it `payload` on stdin, and treat any stderr as a refusal
    /// (the reporter's own fire-and-forget contract — it always exits `0`, so stderr is the only
    /// place a failure shows).
    fn run_hook(
        &self,
        harness: &str,
        session: &str,
        kind: &str,
        payload: &Value,
        pane: Option<u64>,
    ) -> Result<()> {
        let mut command = Command::new(&self.agentlemancer);
        command
            .arg("hook")
            .arg(harness)
            .arg("--events-root")
            .arg(self.events_root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_env(&mut command, &self.env);
        if let Some(pane) = pane {
            command.env("WEZTERM_PANE", pane.to_string());
        }

        let mut child = command
            .spawn()
            .with_context(|| format!("running {} hook {harness}", self.agentlemancer.display()))?;
        {
            let stdin = child
                .stdin
                .as_mut()
                .ok_or_else(|| anyhow!("the reporter's stdin must be a pipe"))?;
            stdin
                .write_all(payload.to_string().as_bytes())
                .context("writing the hook payload")?;
        }
        let output = child.wait_with_output().context("awaiting the reporter")?;
        let complaint = String::from_utf8_lossy(&output.stderr);
        if !complaint.trim().is_empty() {
            bail!("the reporter refused the {kind} payload for {session}: {complaint}");
        }
        Ok(())
    }

    /// Writes agentlemancer's own `config.toml`, in the isolated `$XDG_CONFIG_HOME` every child of
    /// this harness sees — with [`PRESENTATION_VAR`]'s mode injected ([`inject_presentation`]) when
    /// it is set and `toml` spells no mode of its own.
    ///
    /// Must be called **before** `start_agentlemancer`: the config is read once at startup
    /// (`agentlemancer::run::Shell::open`) and never reloaded.
    ///
    /// # Errors
    ///
    /// Any filesystem failure creating the directory or writing the file.
    pub fn write_config(&self, toml: &str) -> Result<()> {
        self.write_config_verbatim(&inject_presentation(toml, self.presentation))
    }

    /// [`Self::write_config`] without the injection: `toml` exactly as given, for a journey whose
    /// subject is the config's own spelling — the parser's cases, or the mode left absent.
    ///
    /// # Errors
    ///
    /// Any filesystem failure creating the directory or writing the file.
    pub fn write_config_verbatim(&self, toml: &str) -> Result<()> {
        let dir = self.layout().xdg_config().join("agentlemancer");
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join("config.toml");
        std::fs::write(&path, toml).with_context(|| format!("writing {}", path.display()))
    }

    /// The presentation [`PRESENTATION_VAR`] chose for this run, `None` when unset.
    #[must_use]
    pub const fn presentation(&self) -> Option<Presentation> {
        self.presentation
    }

    /// The words the binary speaks under this run's injected presentation: the plain words for
    /// `plain`, the necromancer words otherwise (unset leaves the default mode, immersive).
    #[must_use]
    pub const fn words(&self) -> agentlemancer_core::lexicon::Words {
        match self.presentation {
            Some(presentation) => presentation.words(),
            None => agentlemancer_core::lexicon::Words::Necromancer,
        }
    }

    /// Clears `command`'s inherited environment and gives it this harness's own — the sealed
    /// environment every pane and child of the harness runs with — for a helper the test spawns
    /// as its own direct child rather than in a pane.
    pub fn seal_env(&self, command: &mut Command) {
        apply_env(command, &self.env);
    }

    /// Attaches a GUI client to this harness's private mux ([`GuiClient`]), or `Ok(None)` when no display is
    /// reachable (`$WAYLAND_DISPLAY` and `$DISPLAY` both unset or empty) — the caller says so loudly. Returns once
    /// `wezterm cli list-clients` lists the client.
    ///
    /// # Errors
    ///
    /// A config that could not be written, a `wezterm` that could not start, or a client that never listed itself.
    pub fn start_gui_client(&self) -> Result<Option<GuiClient>> {
        let shown = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        if !shown("WAYLAND_DISPLAY") && !shown("DISPLAY") {
            return Ok(None);
        }
        let config = self.root_path.join("gui-client.lua");
        let socket = self.root_path.join("sock");
        std::fs::write(
            &config,
            format!(
                "local wezterm = require 'wezterm'\nreturn {{ check_for_updates = false, unix_domains = {{ {{ name = 'unix', socket_path = '{}' }} }} }}\n",
                socket.display()
            ),
        )
        .with_context(|| format!("writing {}", config.display()))?;
        let runtime = self.root_path.join("gui-runtime");
        {
            use std::os::unix::fs::DirBuilderExt as _;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&runtime)
                .with_context(|| format!("creating {}", runtime.display()))?;
        }
        let mut command = Command::new(&self.wezterm);
        self.seal_env(&mut command);
        // The display connection is the one thing the sealed environment must not hide from a GUI — and nothing else
        // of the parent's: `$XDG_RUNTIME_DIR` stays the harness's own private directory (see `gui_display_env`).
        for (name, value) in gui_display_env(|name| std::env::var_os(name), &runtime) {
            command.env(name, value);
        }
        let child = command
            .arg("--config-file")
            .arg(&config)
            .args(["connect", "unix"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("starting `wezterm connect unix`")?;
        let client = GuiClient { child };
        self.wait_for("the GUI client in `wezterm cli list-clients`", |harness| {
            let listed = harness.cli(&["list-clients", "--format", "json"])?;
            Ok((listed.contains("focused_pane_id")).then_some(()))
        })?;
        Ok(Some(client))
    }

    /// Runs the agentlemancer binary under test with this harness's own environment, and returns its
    /// stdout.
    ///
    /// For the subcommands a user types outside the sidebar — `portal`, `hints reset` — so a
    /// journey exercises the real command line rather than reaching into the sidecar by hand.
    ///
    /// # Errors
    ///
    /// A binary that could not be run, or one that exited non-zero (whose stderr is carried into
    /// the error, since that is where every command but `hook` puts its reason).
    pub fn run_agentlemancer(&self, args: &[&str]) -> Result<String> {
        let mut command = Command::new(&self.agentlemancer);
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_env(&mut command, &self.env);
        let output = command
            .output()
            .with_context(|| format!("running {} {args:?}", self.agentlemancer.display()))?;
        if !output.status.success() {
            bail!(
                "`agentlemancer {args:?}` failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// [`Self::run_agentlemancer`], keeping the child's whole [`std::process::Output`] — its exit
    /// status and both streams — instead of failing on a non-zero exit: for a journey that asserts
    /// a refusal's code and words (Arc 19 slice 2, J42).
    ///
    /// # Errors
    ///
    /// The binary could not be run at all.
    pub fn run_agentlemancer_output(&self, args: &[&str]) -> Result<std::process::Output> {
        let mut command = Command::new(&self.agentlemancer);
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        apply_env(&mut command, &self.env);
        command
            .output()
            .with_context(|| format!("running {} {args:?}", self.agentlemancer.display()))
    }

    /// Writes one Claude Code transcript, the way Claude Code itself would.
    ///
    /// The directory name comes from `agentlemancer_agents::claude_code::project_dir_name` — the
    /// adapter's own published rule — so a fixture can never disagree with the reader about
    /// where a transcript lives. `prompt` becomes the first user line, which is what the adapter
    /// derives a title from when a Session has no native summary yet.
    ///
    /// # Errors
    ///
    /// Any filesystem failure creating or writing the transcript.
    pub fn write_transcript(&self, session: &str, prompt: &str) -> Result<()> {
        let folder = self.work_dir();
        let dir = self
            .claude_home()
            .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
            .join(agentlemancer_agents::claude_code::project_dir_name(&folder));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let cwd = folder.to_string_lossy().into_owned();
        let lines = format!(
            "{}\n{}\n",
            serde_json::json!({ "type": "session", "cwd": cwd }),
            serde_json::json!({
                "type": "user",
                "cwd": cwd,
                "message": { "content": prompt },
            }),
        );
        let path = dir.join(format!(
            "{session}.{}",
            agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
        ));
        std::fs::write(&path, lines).with_context(|| format!("writing {}", path.display()))
    }

    /// [`Self::write_transcript`] with an explicit recorded Session folder.
    ///
    /// # Errors
    ///
    /// See [`Self::write_transcript`].
    pub fn write_transcript_in(&self, session: &str, prompt: &str, folder: &Path) -> Result<()> {
        let dir = self
            .claude_home()
            .join(agentlemancer_agents::claude_code::TRANSCRIPTS_DIR_NAME)
            .join(agentlemancer_agents::claude_code::project_dir_name(folder));
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let cwd = folder.to_string_lossy().into_owned();
        let lines = format!(
            "{}\n{}\n",
            serde_json::json!({ "type": "session", "cwd": cwd }),
            serde_json::json!({
                "type": "user",
                "cwd": cwd,
                "message": { "content": prompt },
            }),
        );
        let path = dir.join(format!(
            "{session}.{}",
            agentlemancer_agents::claude_code::TRANSCRIPT_EXTENSION
        ));
        std::fs::write(&path, lines).with_context(|| format!("writing {}", path.display()))
    }

    /// Writes agentlemancer's `state.json` so `sessions` are already tracked before it starts.
    ///
    /// Through the real [`Store`], never by hand: `state.json`'s schema is a one-way door owned
    /// by `agentlemancer-store`, and a fixture spelling it out would be a second, drifting copy.
    ///
    /// # Errors
    ///
    /// A store that could not be opened in the temp data dir, or a save that failed.
    pub fn track(&self, sessions: &[&str]) -> Result<()> {
        self.track_as(HarnessKind::ClaudeCode, sessions)
    }

    /// [`Self::track`], for opencode Sessions — the same pinned single Crypt, same pinned row
    /// order, `CardId::harness` the only difference.
    ///
    /// # Errors
    ///
    /// See [`Self::track`].
    pub fn track_opencode(&self, sessions: &[&str]) -> Result<()> {
        self.track_as(HarnessKind::Opencode, sessions)
    }

    /// [`Self::track`], for omp Sessions.
    ///
    /// # Errors
    ///
    /// See [`Self::track`].
    pub fn track_omp(&self, sessions: &[&str]) -> Result<()> {
        self.track_as(HarnessKind::Omp, sessions)
    }

    /// [`Self::track`] for Sessions of several Harnesses at once (Arc 21 slice 2's J56: the three
    /// native trees in one cockpit), in the order given — one `state.json`, one pinned Crypt.
    ///
    /// # Errors
    ///
    /// See [`Self::track`].
    pub fn track_cards(&self, cards: &[(HarnessKind, &str)]) -> Result<()> {
        let cards: Vec<CardId> = cards
            .iter()
            .map(|(harness, session)| CardId {
                harness: *harness,
                session: SessionId::new((*session).to_owned()),
            })
            .collect();
        self.save_tracking(cards)
    }

    /// [`Self::track`]'s and [`Self::track_opencode`]'s shared plumbing.
    ///
    /// **Overwrites `state.json` wholesale**, exactly as `Store::save` always does — a second call
    /// (of either public method) replaces what the first one wrote rather than merging with it, so
    /// a journey that needs Sessions of several programs tracked together calls
    /// [`Self::track_cards`] once instead.
    fn track_as(&self, harness: HarnessKind, sessions: &[&str]) -> Result<()> {
        let cards: Vec<CardId> = sessions
            .iter()
            .map(|session| CardId {
                harness,
                session: SessionId::new((*session).to_owned()),
            })
            .collect();
        self.save_tracking(cards)
    }

    /// Saves `cards` as the tracked set, in one pinned Crypt, in this order.
    fn save_tracking(&self, cards: Vec<CardId>) -> Result<()> {
        let group = CryptId::new(self.work_dir());
        let tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: cards.iter().cloned().collect::<BTreeSet<_>>(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group.clone()],
            collapsed: BTreeSet::new(),
            // Pinned, so the journeys' row order is the order they wrote rather than whatever
            // a first reconcile happened to mint.
            card_order: BTreeMap::from([(group, cards)]),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });
        let store = Store::open(self.data_dir()).context("opening the temp tracking store")?;
        store.save(&tracking).context("saving the temp state.json")
    }

    /// Seeds one real row of opencode's own `session` table, in the isolated
    /// `$XDG_DATA_HOME/opencode/opencode.db` every child of this harness reads and writes.
    ///
    /// The wave-28 `gentle raise` journey's own setup: `agentlemancer_core::pane_identity::session_in_pane`
    /// accepts an argv-named Session only when some Harness's Catalog actually lists it
    /// (`ADR-0002`'s guard 2, module docs on `PaneIdentity::NotInCatalog`), and — per this same
    /// ADR's 2026-08-10 addendum — a real `opencode --session <id>` resume never writes that row
    /// itself; only the Session's first message does. This seeds exactly what that first message
    /// would have left behind, through the same table and column names
    /// `agentlemancer_agents::opencode::Opencode::observe` reads (its own published constants), never a
    /// second, hand-drifted spelling of the schema.
    ///
    /// # Errors
    ///
    /// Any filesystem or `SQLite` failure creating the data directory, the database, or the row.
    pub fn seed_opencode_catalog(&self, session: &str) -> Result<()> {
        use agentlemancer_agents::opencode::{
            DATABASE_FILE_NAME, DIRECTORY_COLUMN, ID_COLUMN, OPTIONAL_UPDATED_COLUMN,
            SESSION_TABLE, TITLE_COLUMN,
        };

        let dir = self.layout().xdg_data().join("opencode");
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let path = dir.join(DATABASE_FILE_NAME);
        let connection = rusqlite::Connection::open(&path)
            .with_context(|| format!("opening {} for the fixture row", path.display()))?;
        connection
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS {SESSION_TABLE} (\
                 {ID_COLUMN} TEXT PRIMARY KEY, {DIRECTORY_COLUMN} TEXT, {TITLE_COLUMN} TEXT, \
                 {OPTIONAL_UPDATED_COLUMN} INTEGER)"
            ))
            .context("creating the fixture opencode session table")?;
        connection
            .execute(
                &format!(
                    "INSERT INTO {SESSION_TABLE} \
                     ({ID_COLUMN}, {DIRECTORY_COLUMN}, {TITLE_COLUMN}, \
                     {OPTIONAL_UPDATED_COLUMN}) VALUES (?1, ?2, ?3, ?4)"
                ),
                rusqlite::params![
                    session,
                    self.work_dir().to_string_lossy(),
                    "a raise fixture session",
                    0_i64,
                ],
            )
            .context("inserting the fixture opencode session row")?;
        Ok(())
    }

    /// The raw bytes of agentlemancer's own `state.json`, or `None` when it has never been written.
    ///
    /// For a byte-identical comparison across an action that must write nothing — reading through
    /// the real [`Store`] would normalize away exactly the difference such an assertion exists to
    /// catch.
    ///
    /// # Errors
    ///
    /// Any read failure other than the file's absence.
    pub fn state_bytes(&self) -> Result<Option<Vec<u8>>> {
        let path = self.data_dir().join(agentlemancer_store::STATE_FILE_NAME);
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Moves the sidebar's selection onto the first Crypt header, from any selection or none.
    ///
    /// Sends [`keys_to_first_crypt_header`] for the screen as it is now, then waits for a header
    /// line to wear the selection ([`SidebarScreen::marked`]). The attention sections
    /// (`ADR-0031` "The list") draw their Cards above every header, so the presses are counted
    /// from the screen rather than confirmed one by one; the header is confirmed. A Card can
    /// enter or leave a section between the read and the keys (a turn ending, a Done seen), so
    /// while no header is selected the keys are sent again, counted from the screen then: they
    /// reach the header from any selection, so a second send can only correct the first.
    ///
    /// # Errors
    ///
    /// A failed read or send, or a header that never became the selection inside the deadline.
    pub fn select_first_crypt_header(&self, sidebar: u64) -> Result<()> {
        const RESEND: Duration = Duration::from_secs(2);
        self.send(sidebar, &keys_to_first_crypt_header(&self.text(sidebar)?))?;
        let mut sent = Instant::now();
        self.wait_for("the Crypt header to become the selection", |harness| {
            let screen = harness.sidebar(sidebar)?;
            if screen.marked() == Marked::CryptHeader {
                return Ok(Some(()));
            }
            if sent.elapsed() >= RESEND {
                harness.send(sidebar, &keys_to_first_crypt_header(screen.text()))?;
                sent = Instant::now();
            }
            Ok(None)
        })
    }

    /// Presses `j` once and waits for the selection to move: the selected line's index or text
    /// changes ([`SidebarScreen::selected_line`]). Answers the screen after the move.
    ///
    /// # Errors
    ///
    /// A failed read or send, or a press that never showed its move.
    fn press_down(&self, sidebar: u64) -> Result<SidebarScreen> {
        let before = self
            .sidebar(sidebar)?
            .selected_line()
            .map(|(at, line)| (at, line.to_owned()));
        self.send(sidebar, "j")?;
        self.wait_for_sidebar(sidebar, "the selection to move one row down", |screen| {
            screen
                .selected_line()
                .map(|(at, line)| (at, line.to_owned()))
                != before
        })
    }

    /// What the cockpit's own `I` shows of the selected row, read the way a user reads it: the
    /// keys `keys` are sent and then `I` (`i` on a row with no Session), the overlay's facts read,
    /// `esc` pressed and the list read again.
    ///
    /// The cockpit handles keys in the order they arrive, so the overlay is the subject of the
    /// selection **after** `keys`: nothing is waited for between them, and no rendered line of the
    /// list decides what the selection holds. A line's text is not an identity (two Sessions may
    /// share a title the list truncates alike, and an age ticks under an unmoved row), the
    /// overlay's subject lines are ([`subject_of`]).
    ///
    /// # Errors
    ///
    /// A failed read or send, an overlay that never opened or closed, or one whose identity lines
    /// are missing or may be cut off ([`subject_of`]).
    pub fn look_at_selection(&self, sidebar: u64, keys: &str) -> Result<Looked> {
        self.send(sidebar, &format!("{keys}I"))?;
        let facts =
            self.wait_for_info(sidebar, "the info overlay of the selected row", |_| true)?;
        self.send(sidebar, "\u{1b}")?;
        self.wait_for("the info overlay to close", |harness| {
            Ok((!info_overlay_open(&harness.text(sidebar)?)).then_some(()))
        })?;
        let screen = self.sidebar(sidebar)?;
        let subject = subject_of(&facts)?;
        Ok(Looked {
            screen,
            facts,
            subject,
        })
    }

    /// Presses `key` (`j` down, `k` up) once and answers what it did, given the row `from` it was
    /// pressed on ([`Self::look_at_selection`]): [`Step::Moved`] when the selection's subject is
    /// another, [`Step::Edge`] when it is the same — the list's edge, where the cockpit clamps the
    /// selection (`ADR-0014`; at the top edge `k` is ignored). **No wait decides an edge**: the
    /// `I` sent after the key is handled after it, so the subject read is the selection the key
    /// left, and a walk ends only at an edge the cockpit itself clamped — never by comparing a
    /// screen's lines, which a row that reads like its neighbour or an age that ticks defeats.
    ///
    /// Adjacent selectable rows never share a subject: a Session has one agent row per place and
    /// two copies of one are never neighbours, and a header, a worktree and an agent differ in the
    /// lines `subject_of` reads and their order.
    ///
    /// # Errors
    ///
    /// See [`Self::look_at_selection`].
    pub fn step_selection(&self, sidebar: u64, key: char, from: &Looked) -> Result<Step> {
        let now = self.look_at_selection(sidebar, &key.to_string())?;
        Ok(if now.subject == from.subject {
            Step::Edge(now)
        } else {
            Step::Moved(now)
        })
    }

    /// Moves the sidebar's selection down from the selected row onto the next agent row of the
    /// projects' tree (every agent has one, `ADR-0037`), crossing any worktree rows
    /// and Crypt headers in between. Every `j` is confirmed by the selection moving
    /// ([`SidebarScreen::selected_line`]); the walk ends on the first press that lands on an
    /// agent's row ([`Marked::Card`]).
    ///
    /// # Errors
    ///
    /// A failed send, a press that never showed its move, or no Card within reach.
    pub fn step_to_next_tree_card(&self, sidebar: u64) -> Result<()> {
        const MAX_ROWS_BETWEEN_CARDS: usize = 24;
        for _ in 0..MAX_ROWS_BETWEEN_CARDS {
            if self.press_down(sidebar)?.marked() == Marked::Card {
                return Ok(());
            }
        }
        bail!("no Card within {MAX_ROWS_BETWEEN_CARDS} rows of the selection")
    }

    /// Moves the sidebar's selection onto the agent row at `index` (0-based, top to bottom) under
    /// the first worktree row of the projects' tree that holds any, from any selection or none.
    /// Every agent is a row of the tree, whatever its state (`ADR-0037`) — a Waiting, Done or
    /// Busy one is listed in its section too ([`Self::select_attention_row`]). Agent rows under a
    /// worktree are in `Chamber::cards` order (`ADR-0031` "The list", R6), never a persisted
    /// order.
    ///
    /// The first Crypt header is reached and confirmed ([`Self::select_first_crypt_header`]), then
    /// the first Card ([`Self::step_to_next_tree_card`]), then `index` more rows, each press
    /// confirmed by the selection moving.
    ///
    /// # Errors
    ///
    /// A failed send, or a header or Card that never became the selection.
    pub fn select_tree_card(&self, sidebar: u64, index: usize) -> Result<()> {
        self.select_first_crypt_header(sidebar)?;
        self.step_to_next_tree_card(sidebar)?;
        for _ in 0..index {
            self.press_down(sidebar)?;
        }
        Ok(())
    }

    /// Selects the one agent the sidebar lists, wherever it is listed: its attention row when a
    /// section draws it ([`Self::select_attention_row`]), else its agent row under its worktree
    /// ([`Self::select_tree_card`]). For a sidebar that lists exactly one agent.
    ///
    /// # Errors
    ///
    /// A failed read or send, or a selection that never moved inside the deadline.
    pub fn select_only_card(&self, sidebar: u64) -> Result<()> {
        if attention_rows(&self.text(sidebar)?).is_empty() {
            self.select_tree_card(sidebar, 0)
        } else {
            self.select_attention_row(sidebar, 0)
        }
    }

    /// Moves the sidebar's selection onto the attention row at `index` (0-based, top to bottom
    /// over the Needs you and then the Working section), from any selection or none
    /// ([`keys_to_attention_row`]), and waits until an attention row wears the selection
    /// ([`SidebarScreen::attention_selected`]) with that row drawn. The `j` presses past the
    /// first row are trusted: every caller confirms correctness through the effect of the action
    /// it then takes.
    ///
    /// # Errors
    ///
    /// A failed send, or no attention row selected inside the deadline.
    pub fn select_attention_row(&self, sidebar: u64, index: usize) -> Result<()> {
        self.send(sidebar, &keys_to_attention_row(index))?;
        self.wait_for_sidebar(
            sidebar,
            "an attention row to become the selection",
            |screen| screen.attention_selected() && attention_rows(screen.text()).len() > index,
        )?;
        Ok(())
    }

    /// [`Self::select_attention_row`] onto the attention row whose title starts with `title`, its
    /// index read off the screen as it is now ([`attention_index`]): the sections order by state,
    /// then oldest change first, which a journey does not decide.
    ///
    /// # Errors
    ///
    /// A failed read or send, no such row drawn, or no attention row selected inside the deadline.
    pub fn select_attention_titled(&self, sidebar: u64, title: &str) -> Result<()> {
        let screen = self.text(sidebar)?;
        let index = attention_index(&screen, title)
            .with_context(|| format!("no attention row titled {title:?}:\n{screen}"))?;
        self.select_attention_row(sidebar, index)
    }

    /// Moves the sidebar's selection onto the worktree row labelled `label` (`⌂ main`,
    /// `ψ <folder>`, `agentlemancer_ui::render`'s `draw_chamber_row`), from any selection or none:
    /// the first Crypt header, then down one `j` at a time, each press confirmed by the
    /// selection moving, until the worktree row whose label is exactly `label` wears it.
    ///
    /// # Errors
    ///
    /// A failed read or send, a press that never showed its move, or no such row within reach.
    pub fn select_worktree_row(&self, sidebar: u64, label: &str) -> Result<()> {
        const MAX_ROWS: usize = 48;
        self.select_first_crypt_header(sidebar)?;
        let mut screen = self.sidebar(sidebar)?;
        for _ in 0..MAX_ROWS {
            if screen.worktree_selected(label) {
                return Ok(());
            }
            screen = self.press_down(sidebar)?;
        }
        bail!("no worktree row labelled {label:?} within {MAX_ROWS} rows of the first header")
    }

    /// Every command line the stub `claude` has been invoked with, in order.
    ///
    /// One line per invocation: `argv0=… pane=… cwd=… args=…`. This is how Resurrect's spawn is
    /// asserted — the stub records what it was handed and the journey reads it back.
    ///
    /// # Errors
    ///
    /// Never fails on an absent log (nothing has run yet is `Ok(vec![])`); any other read error
    /// is reported.
    pub fn stub_invocations(&self) -> Result<Vec<String>> {
        let path = self.layout().argv_log();
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Every process on this machine whose command line contains `needle`, as `ps` reports it.
    ///
    /// `ps -A -o args=` — the same listing `agentlemancer_system::ps` reads, asked directly, so a
    /// journey can pin the **shape** of a spawned process's command line rather than only its
    /// effects. `needle` is expected to be a Session id or another string unique to this
    /// harness's own sandbox; the listing itself is machine-wide, because a process's tty is not
    /// what this is about.
    ///
    /// # Errors
    ///
    /// A `ps` that could not be run or that failed.
    pub fn processes_matching(&self, needle: &str) -> Result<Vec<String>> {
        let mut command = Command::new("ps");
        command.args(["-A", "-o", "args="]);
        apply_env(&mut command, &self.env);
        let output = command.output().context("running ps -A -o args=")?;
        if !output.status.success() {
            bail!(
                "`ps -A -o args=` failed with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| line.contains(needle))
            .map(str::trim)
            .map(str::to_owned)
            .collect())
    }

    /// Whether the stub for `session` recorded the SIGTERM marker it writes before exiting.
    ///
    /// The marker is the whole point of the Slay journey: a stub that was `SIGKILL`ed could
    /// not have written it, so its presence proves the signal agentlemancer sent was `SIGTERM`.
    #[must_use]
    pub fn terminated(&self, session: &str) -> bool {
        self.layout().marker(session).is_file()
    }

    // -- waiting ------------------------------------------------------------------------

    /// Polls `probe` every [`POLL_INTERVAL`] until it answers `Some`, or the deadline passes.
    ///
    /// The harness's waiting primitive ([`wait_until`] is the same loop for a probe that needs no
    /// mux). `what` is the *expectation*, phrased for the
    /// failure message: on expiry it is reported alongside a dump of every pane and its screen,
    /// so a timeout says what the world looked like rather than only that time ran out.
    ///
    /// # Errors
    ///
    /// The expectation, the deadline, and the pane dump, when the condition never came true. A
    /// probe that itself errors is retried until the deadline (a `wezterm cli` call can lose a
    /// race with a pane closing), and its last error is reported.
    pub fn wait_for<T>(
        &self,
        what: &str,
        probe: impl FnMut(&Self) -> Result<Option<T>>,
    ) -> Result<T> {
        self.wait_for_within(what, self.timeout, probe)
    }

    /// [`Self::wait_for`] with its own deadline, for a state a real agent reaches on a model's
    /// time rather than the suite's.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_within<T>(
        &self,
        what: &str,
        within: Duration,
        mut probe: impl FnMut(&Self) -> Result<Option<T>>,
    ) -> Result<T> {
        poll_until(
            what,
            within,
            || probe(self),
            || format!("\n{}", self.diagnostics()),
        )
    }

    /// Waits until one pane's screen satisfies `matches`, and answers the text that did.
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
        self.wait_for(what, |harness| {
            let text = harness.text(pane)?;
            Ok(matches(&text).then_some(text))
        })
    }

    /// [`Self::wait_for_text`] over [`Self::sidebar`]'s reading: waits until the sidebar —
    /// its text and its selection together — satisfies `matches`, and answers that reading.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_sidebar(
        &self,
        pane: u64,
        what: &str,
        mut matches: impl FnMut(&SidebarScreen) -> bool,
    ) -> Result<SidebarScreen> {
        self.wait_for(what, |harness| {
            let screen = harness.sidebar(pane)?;
            Ok(matches(&screen).then_some(screen))
        })
    }

    /// [`Self::wait_for_text`] with its own deadline instead of the harness's — for a step whose
    /// duration is another program's (a real model answering), not agentlemancer's.
    ///
    /// # Errors
    ///
    /// The expectation, the deadline and the pane dump, when the condition never came true.
    pub fn wait_for_text_within(
        &self,
        pane: u64,
        what: &str,
        within: Duration,
        mut matches: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        let deadline = Instant::now() + within;
        loop {
            if let Ok(text) = self.text(pane)
                && matches(&text)
            {
                return Ok(text);
            }
            if Instant::now() >= deadline {
                bail!(
                    "timed out after {within:?} waiting for {what}\n{}",
                    self.diagnostics()
                );
            }
            std::thread::sleep(POLL_INTERVAL);
        }
    }

    /// Waits until one pane satisfies `matches`, and answers the pane that did.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_pane(
        &self,
        what: &str,
        mut matches: impl FnMut(&Pane) -> bool,
    ) -> Result<Pane> {
        self.wait_for(what, |harness| {
            Ok(harness.panes()?.into_iter().find(&mut matches))
        })
    }

    /// Reads the open info overlay (`i`, `I`) the way a user reaches a fact: the screen whose body
    /// starts at the complete facts. Plain's overlay opens on them, and is answered as drawn. The
    /// immersive narrow `I` opens on the compact sheet, the actions and the Journal, with the
    /// complete facts after a `── every fact` rule (`ADR-0052`), so this scrolls the
    /// overlay with its own `j`/`k` until the rule has just left the top: the screen then shows
    /// today's complete facts from their first line, as plain's first screen does.
    ///
    /// Presses nothing unless the screen is the info overlay ([`info_overlay_open`]), and nothing
    /// in an overlay that has no sheet.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli` call.
    pub fn read_info(&self, pane: u64) -> Result<String> {
        let mut current = self.text(pane)?;
        if !info_overlay_open(&current) || !info_has_sheet(&current) {
            return Ok(current);
        }
        let mut passed = false;
        for _ in 0..INFO_MAX_STEPS {
            let presses = match info_rule_row(&current) {
                // The rule is at the body's first row: one more line takes it off the top.
                Some(row) if row <= INFO_BODY_TOP => {
                    passed = true;
                    "j".to_owned()
                }
                Some(row) => "j".repeat(row - INFO_BODY_TOP),
                // The rule went by (a burst overshot): one line back brings it into view.
                None if passed => "k".to_owned(),
                None => "j".repeat(INFO_PAGE),
            };
            if !info_overlay_open(&current) {
                break;
            }
            self.send(pane, &presses)?;
            let next = self.settled_text(pane, &current)?;
            if next == current {
                break;
            }
            let done = passed && info_rule_row(&next).is_none();
            current = next;
            if done {
                break;
            }
        }
        Ok(current)
    }

    /// Waits until the open info overlay, read by [`Self::read_info`], satisfies `matches`, and
    /// answers the screen that did.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_info(
        &self,
        pane: u64,
        what: &str,
        matches: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        self.wait_for_info_within(pane, what, self.timeout, matches)
    }

    /// [`Self::wait_for_info`] with its own deadline.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for_within`].
    pub fn wait_for_info_within(
        &self,
        pane: u64,
        what: &str,
        within: Duration,
        mut matches: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        self.wait_for_within(what, within, |harness| {
            if !info_overlay_open(&harness.text(pane)?) {
                return Ok(None);
            }
            let facts = harness.read_info(pane)?;
            Ok(matches(&facts).then_some(facts))
        })
    }

    /// Reads the whole open info overlay, every page: scrolls to the top, to the complete facts
    /// ([`Self::read_info`]), then down a page at a time to the end, and answers the pages joined
    /// in document order (neighbouring pages overlap, so a line may repeat).
    ///
    /// One screen holds the complete facts of a Card only while they are short; the four timing
    /// lines and their notes, a wrapped narrow `I` and a ledger error's `last read` rows are not.
    /// Presses nothing unless the screen is the info overlay.
    ///
    /// # Errors
    ///
    /// A failed `wezterm cli` call.
    pub fn read_info_pages(&self, pane: u64) -> Result<String> {
        let mut current = self.text(pane)?;
        if !info_overlay_open(&current) {
            return Ok(current);
        }
        for _ in 0..INFO_MAX_STEPS {
            self.send(pane, &"k".repeat(INFO_PAGE))?;
            let next = self.settled_text(pane, &current)?;
            if next == current || !info_overlay_open(&next) {
                break;
            }
            current = next;
        }
        let mut pages = self.read_info(pane)?;
        current.clone_from(&pages);
        for _ in 0..INFO_MAX_STEPS {
            self.send(pane, &"j".repeat(INFO_PAGE))?;
            let next = self.settled_text(pane, &current)?;
            if next == current || !info_overlay_open(&next) {
                break;
            }
            pages.push('\n');
            pages.push_str(&next);
            current = next;
        }
        Ok(pages)
    }

    /// [`Self::wait_for_info`] over every page of the overlay: `matches` sees the one screen of
    /// [`Self::read_info`] first, and only when that does not satisfy it the whole overlay read by
    /// [`Self::read_info_pages`] — so identity and facts that no single viewport holds together
    /// still match, and a read that fits one screen costs no scrolling.
    ///
    /// # Errors
    ///
    /// See [`Self::wait_for`].
    pub fn wait_for_info_pages(
        &self,
        pane: u64,
        what: &str,
        mut matches: impl FnMut(&str) -> bool,
    ) -> Result<String> {
        self.wait_for_within(what, self.timeout, |harness| {
            if !info_overlay_open(&harness.text(pane)?) {
                return Ok(None);
            }
            let one = harness.read_info(pane)?;
            if matches(&one) {
                return Ok(Some(one));
            }
            let all = harness.read_info_pages(pane)?;
            Ok(matches(&all).then_some(all))
        })
    }

    /// The pane's screen once a change from `from` has stopped moving (two equal polls in a row),
    /// or `from` itself after [`INFO_SETTLE_POLLS`] unchanged polls — a scroll already at its end
    /// draws nothing.
    fn settled_text(&self, pane: u64, from: &str) -> Result<String> {
        let mut last = self.text(pane)?;
        let mut quiet = 0;
        for _ in 0..INFO_MAX_STEPS {
            std::thread::sleep(POLL_INTERVAL);
            let text = self.text(pane)?;
            if text != last {
                last = text;
                quiet = 0;
            } else if last != from {
                return Ok(last);
            } else {
                quiet += 1;
                if quiet >= INFO_SETTLE_POLLS {
                    return Ok(last);
                }
            }
        }
        Ok(last)
    }

    /// Every pane's id, tab, window, geometry, activity, and screen — the timeout dump.
    #[must_use]
    pub fn diagnostics(&self) -> String {
        let mut report = String::from("--- private mux ---\n");
        match self.panes() {
            Ok(panes) => {
                for pane in panes {
                    let _ = writeln!(
                        report,
                        "pane {} (window {}, tab {}, left_col {}, top_row {}, active {}, title {:?})",
                        pane.pane_id,
                        pane.window_id,
                        pane.tab_id,
                        pane.left_col,
                        pane.top_row,
                        pane.is_active,
                        pane.title,
                    );
                    let text = self.text(pane.pane_id).unwrap_or_default();
                    for line in text.lines() {
                        if !line.trim().is_empty() {
                            let _ = writeln!(report, "  | {line}");
                        }
                    }
                }
            }
            Err(error) => {
                let _ = writeln!(report, "the pane list could not be read: {error:#}");
            }
        }
        report
    }
}

// -- the temp tree -------------------------------------------------------------------------

/// Every path under the harness root, in one place, so no two call sites can spell one twice.
struct Layout {
    root: PathBuf,
}

impl Layout {
    fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    fn socket(&self) -> PathBuf {
        self.root.join("sock")
    }

    fn config(&self) -> PathBuf {
        self.root.join("wezterm.lua")
    }

    fn mux_log(&self) -> PathBuf {
        self.root.join("mux.log")
    }

    fn home(&self) -> PathBuf {
        self.root.join("home")
    }

    fn claude_home(&self) -> PathBuf {
        self.home().join(".claude")
    }

    /// The omp agent root — `$PI_CODING_AGENT_DIR` — isolated into the temp tree so no child
    /// (sidebar, doctor, fixture) can read the operator's real omp store.
    fn omp_agent_dir(&self) -> PathBuf {
        self.root.join("omp-agent")
    }

    fn xdg_data(&self) -> PathBuf {
        self.root.join("xdg-data")
    }

    fn xdg_config(&self) -> PathBuf {
        self.root.join("xdg-config")
    }

    fn data(&self) -> PathBuf {
        self.root.join("data")
    }

    fn events(&self) -> PathBuf {
        self.data().join(agentlemancer_store::EVENTS_DIR_NAME)
    }

    fn work(&self) -> PathBuf {
        self.root.join(WORK_DIR_NAME).join(PROJECT_NAME)
    }

    fn fixtures(&self) -> PathBuf {
        self.root.join("fixtures")
    }

    fn stub_dir(&self) -> PathBuf {
        self.fixtures().join("bin")
    }

    fn stub(&self) -> PathBuf {
        self.stub_dir().join(STUB_BIN_NAME)
    }

    /// The stub's shebang interpreter — a **symlink to the system shell, named `claude`**.
    ///
    /// The kernel replaces `argv[0]` with the interpreter's own path when it runs a `#!` script,
    /// so a plain `#!/bin/sh` stub would appear in `ps` as `/bin/sh …` and
    /// `agentlemancer_agents::recognition::recognize_agent_process` would — correctly — attribute
    /// it to no Harness. Naming the interpreter `claude` puts the harness's own binary name back in
    /// `argv[0]`, which is exactly the shape a real install has. A *copy* of the shell will not
    /// do on macOS: an unsigned copy of `/bin/sh` is killed on exec, while a symlink runs the
    /// signed original and still reports the link's path as `argv[0]`.
    fn interpreter(&self) -> PathBuf {
        self.fixtures().join("libexec").join(STUB_BIN_NAME)
    }

    fn opencode_stub(&self) -> PathBuf {
        self.stub_dir().join(OPENCODE_STUB_BIN_NAME)
    }

    /// [`Self::interpreter`]'s own twin, named `opencode` for exactly the same reason.
    fn opencode_interpreter(&self) -> PathBuf {
        self.fixtures().join("libexec").join(OPENCODE_STUB_BIN_NAME)
    }

    fn omp_stub(&self) -> PathBuf {
        self.stub_dir().join(OMP_STUB_BIN_NAME)
    }

    /// [`Self::interpreter`]'s own twin, named `omp` for exactly the same reason.
    fn omp_interpreter(&self) -> PathBuf {
        self.fixtures().join("libexec").join(OMP_STUB_BIN_NAME)
    }

    fn argv_log(&self) -> PathBuf {
        self.fixtures().join("argv.log")
    }

    fn markers(&self) -> PathBuf {
        self.fixtures().join("markers")
    }

    fn marker(&self, session: &str) -> PathBuf {
        self.markers().join(format!("{session}.term"))
    }

    /// The [`GhStandIn`]'s control directory: its program, its argv log, its answer.
    fn gh_dir(&self) -> PathBuf {
        self.fixtures().join("gh")
    }

    fn create(&self) -> Result<()> {
        for dir in [
            self.home(),
            self.claude_home(),
            self.xdg_data(),
            self.xdg_config(),
            self.data(),
            self.work(),
            self.stub_dir(),
            self.fixtures().join("libexec"),
            self.markers(),
            self.omp_agent_dir(),
        ] {
            std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Ok(())
    }
}

// -- the stand-in `gh` ---------------------------------------------------------------------

/// gh's measured "not logged in" stderr, byte for byte the text
/// `crates/agentlemancer-system/tests/github_cli.rs` pins: what [`GhStandIn`] prints when no answer is
/// set.
pub const GH_NOT_LOGGED_IN: &str = "To get started with GitHub CLI, please run:  gh auth login\n\
Alternatively, populate the GH_TOKEN environment variable with a GitHub API authentication token.\n";

/// The exit code gh answers with when it is not logged in, and so [`GhStandIn`]'s default.
pub const GH_NOT_LOGGED_IN_EXIT: u8 = 4;

/// A recording stand-in `gh`, written by every [`Harness`] and every
/// [`playground::Playground`] into its own temp tree and put **first** on every child's `PATH`
/// (R27), so no journey can reach a real `gh` in `/usr/bin`, the network, or the
/// operator's token.
///
/// The program is a `/bin/sh` script at `<dir>/bin/gh` with its control directory's absolute
/// path baked in, so it works under any environment, `PATH` unset included. It never reads
/// stdin (it starts with `exec </dev/null`), sets its own `PATH=/usr/bin:/bin`, uses nothing but
/// shell builtins plus `cat` and `rm`, and never runs another `gh`.
///
/// Every call first appends one record to `<dir>/argv.log` (read it back with [`Self::calls`]):
/// the argument count in decimal, then each argument, every field terminated by a NUL byte. No
/// argument can contain a NUL, so tabs, newlines and empty arguments all survive. A record is
/// built in a per-process file and appended with one `cat`, so concurrent calls do not
/// interleave.
///
/// It then answers:
///
/// * **an answer is set** — `<dir>/answer/stdout` exists: that file on stdout, then
///   `<dir>/answer/stderr` on stderr if it exists, and the exit code in `<dir>/answer/exit`
///   (0 when absent). [`Self::set_answer`] writes all three; [`Self::clear_answer`] removes them.
/// * **otherwise** — nothing on stdout, [`GH_NOT_LOGGED_IN`] on stderr, exit
///   [`GH_NOT_LOGGED_IN_EXIT`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GhStandIn {
    /// The control directory: `bin/gh`, `argv.log` and `answer/` live directly inside it.
    dir: PathBuf,
}

impl GhStandIn {
    /// The stand-in whose control directory is `dir`, without writing anything — for a tree
    /// [`Self::install`] already populated.
    #[must_use]
    pub fn at(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// Writes the stand-in program into `dir` (created if missing), with no answer set and an
    /// empty log.
    ///
    /// # Errors
    ///
    /// A directory or the program that could not be written or made executable.
    pub fn install(dir: &Path) -> Result<Self> {
        let stand_in = Self::at(dir);
        let bin = stand_in.bin_dir();
        std::fs::create_dir_all(&bin).with_context(|| format!("creating {}", bin.display()))?;
        let answer = stand_in.answer_dir();
        std::fs::create_dir_all(&answer)
            .with_context(|| format!("creating {}", answer.display()))?;
        agentlemancer_testkit::write_executable(&stand_in.program(), &gh_stand_in_source(dir))?;
        Ok(stand_in)
    }

    /// The stand-in's control directory.
    #[must_use]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The directory holding the program, the one put first on every child's `PATH`.
    #[must_use]
    pub fn bin_dir(&self) -> PathBuf {
        self.dir.join("bin")
    }

    /// The program itself, named [`agentlemancer_system::github::GH_BIN`].
    #[must_use]
    pub fn program(&self) -> PathBuf {
        self.bin_dir().join(agentlemancer_system::github::GH_BIN)
    }

    /// The argv log [`Self::calls`] reads.
    #[must_use]
    pub fn log(&self) -> PathBuf {
        self.dir.join("argv.log")
    }

    /// Where [`Self::set_answer`] writes.
    fn answer_dir(&self) -> PathBuf {
        self.dir.join("answer")
    }

    /// Every argv the stand-in was started with, oldest first, program name excluded. An empty
    /// list when it was never called.
    ///
    /// # Errors
    ///
    /// A log that exists but cannot be read, is not in the format [`GhStandIn`] documents, or
    /// holds an argument that is not UTF-8.
    pub fn calls(&self) -> Result<Vec<Vec<String>>> {
        let log = self.log();
        let bytes = match std::fs::read(&log) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", log.display()));
            }
        };
        parse_gh_argv_log(&bytes).with_context(|| format!("parsing {}", log.display()))
    }

    /// Makes every later call print `stdout` on stdout and `stderr` on stderr, and exit `exit`,
    /// until [`Self::clear_answer`] or another `set_answer`.
    ///
    /// Each file is replaced whole (written aside, then renamed), `stdout` — the switch — last.
    /// A call already running while this runs may still see the previous answer; set the answer
    /// before the step that makes the call it is meant to answer.
    ///
    /// # Errors
    ///
    /// A file that could not be written or renamed into place.
    pub fn set_answer(&self, stdout: &str, stderr: &str, exit: u8) -> Result<()> {
        let answer = self.answer_dir();
        std::fs::create_dir_all(&answer)
            .with_context(|| format!("creating {}", answer.display()))?;
        for (name, contents) in [
            ("stderr", stderr.to_owned()),
            ("exit", format!("{exit}\n")),
            ("stdout", stdout.to_owned()),
        ] {
            let aside = answer.join(format!(".{name}.new"));
            let target = answer.join(name);
            std::fs::write(&aside, contents)
                .with_context(|| format!("writing {}", aside.display()))?;
            std::fs::rename(&aside, &target)
                .with_context(|| format!("renaming {} to {}", aside.display(), target.display()))?;
        }
        Ok(())
    }

    /// Back to the default answer: [`GH_NOT_LOGGED_IN`], exit [`GH_NOT_LOGGED_IN_EXIT`].
    ///
    /// # Errors
    ///
    /// An answer file that exists but could not be removed.
    pub fn clear_answer(&self) -> Result<()> {
        let answer = self.answer_dir();
        for name in ["stdout", "stderr", "exit"] {
            let path = answer.join(name);
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error).with_context(|| format!("removing {}", path.display()));
                }
            }
        }
        Ok(())
    }
}

// -- the recording `wezterm` ---------------------------------------------------------------

/// One `wezterm cli` crossing a child of the harness made, as [`WeztermCrossings`] recorded it
/// when it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crossing {
    /// The crossing's class, by the e2e shim's own classifier (`snappy_tick`'s
    /// `classify_wezterm`): `wezterm_list`, `screen` (the engine's `get-text`), `preview` (the
    /// cockpit preview's `get-text --start-line`, `ADR-0034`), `zoom`, or `unknown`.
    pub class: String,
    /// The `--pane-id` it named, if any.
    pub pane: Option<u64>,
}

/// A recording `wezterm` ([`Harness::start_counting_wezterm_crossings`]): a `/bin/sh` program
/// that classifies its argv with the e2e shim's classifier, appends one line `<class> <pane>` to
/// its log in a single write, and `exec`s the real binary — so a journey counts the preview's
/// reads per pane, and the ticks' `cli list` calls, without timing anything.
#[derive(Debug)]
pub struct WeztermCrossings {
    /// The program and its log; removed when this is dropped.
    dir: TempDir,
}

impl WeztermCrossings {
    /// Writes the recorder, `exec`ing `real`.
    ///
    /// # Errors
    ///
    /// The directory or the program could not be written or made executable.
    fn install(real: &Path) -> Result<Self> {
        let dir = TempDir::new().context("a temp dir for the recording wezterm")?;
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).with_context(|| format!("creating {}", bin.display()))?;
        let log = dir.path().join("crossings.log");
        let program = bin.join("wezterm");
        let source = format!(
            "#!/bin/sh\n\
             class_probe=unknown\n\
             {classify}\
             pane=''\n\
             previous=''\n\
             for a in \"$@\"; do\n\
             \x20 if [ \"$previous\" = --pane-id ]; then pane=$a; fi\n\
             \x20 previous=$a\n\
             done\n\
             printf '%s %s\\n' \"$class_probe\" \"$pane\" >> {log}\n\
             exec {real} \"$@\"\n",
            classify = snappy_tick::classify_wezterm(),
            log = sh_single_quoted(&log.to_string_lossy()),
            real = sh_single_quoted(&real.to_string_lossy()),
        );
        agentlemancer_testkit::write_executable(&program, &source)?;
        Ok(Self { dir })
    }

    /// The directory holding the recorder, put on the harness's `PATH`.
    fn bin_dir(&self) -> PathBuf {
        self.dir.path().join("bin")
    }

    /// Every crossing recorded so far, oldest first.
    ///
    /// # Errors
    ///
    /// A log that exists but cannot be read, or a line that is not `<class> <pane>`.
    pub fn all(&self) -> Result<Vec<Crossing>> {
        let log = self.dir.path().join("crossings.log");
        let text = match std::fs::read_to_string(&log) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).with_context(|| format!("reading {}", log.display())),
        };
        // A line still being written has no newline yet; only whole lines are read.
        let whole = text.rfind('\n').map_or("", |end| &text[..end]);
        whole
            .lines()
            .map(|line| {
                let (class, pane) = line
                    .split_once(' ')
                    .ok_or_else(|| anyhow!("a crossing line without a pane field: {line:?}"))?;
                let pane = if pane.is_empty() {
                    None
                } else {
                    Some(
                        pane.parse()
                            .with_context(|| format!("a crossing's pane id: {line:?}"))?,
                    )
                };
                Ok(Crossing {
                    class: class.to_owned(),
                    pane,
                })
            })
            .collect()
    }
}

/// `text` as one single-quoted `/bin/sh` word.
fn sh_single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The stand-in program [`GhStandIn::install`] writes, with `dir` baked in.
fn gh_stand_in_source(dir: &Path) -> String {
    format!(
        r#"#!/bin/sh
# agentlemancer end-to-end fixture — a recording stand-in gh (R27). It never runs a real gh.
PATH=/usr/bin:/bin
exec </dev/null
dir={dir}
record="$dir/.argv.$$"
printf '%s\0' "$#" > "$record"
for arg in "$@"; do printf '%s\0' "$arg" >> "$record"; done
cat "$record" >> "$dir/argv.log"
rm -f "$record"
if [ -f "$dir/answer/stdout" ]; then
    cat "$dir/answer/stdout"
    if [ -f "$dir/answer/stderr" ]; then cat "$dir/answer/stderr" >&2; fi
    code=0
    if [ -f "$dir/answer/exit" ]; then read -r code < "$dir/answer/exit" || true; fi
    exit "$code"
fi
printf '%s' {not_logged_in} >&2
exit {not_logged_in_exit}
"#,
        dir = sh_single_quoted(&dir.to_string_lossy()),
        not_logged_in = sh_single_quoted(GH_NOT_LOGGED_IN),
        not_logged_in_exit = GH_NOT_LOGGED_IN_EXIT,
    )
}

/// [`GhStandIn::calls`]'s parser: records of a decimal count, then that many arguments, every
/// field NUL-terminated.
fn parse_gh_argv_log(bytes: &[u8]) -> Result<Vec<Vec<String>>> {
    let mut fields = bytes.split(|byte| *byte == 0);
    let mut calls = Vec::new();
    loop {
        let Some(count) = fields.next() else {
            bail!("the log does not end with a NUL terminator");
        };
        if count.is_empty() {
            // Only the empty slice after the final terminator may be empty here.
            if fields.next().is_some() {
                bail!("an argument count is empty");
            }
            return Ok(calls);
        }
        let count: usize = std::str::from_utf8(count)
            .ok()
            .and_then(|count| count.parse().ok())
            .ok_or_else(|| {
                anyhow!(
                    "an argument count is not a number: {:?}",
                    String::from_utf8_lossy(count)
                )
            })?;
        let mut argv = Vec::with_capacity(count);
        for _ in 0..count {
            let Some(arg) = fields.next() else {
                bail!("a record ends before its {count} arguments");
            };
            argv.push(
                String::from_utf8(arg.to_vec())
                    .context("an argument the stand-in recorded is not UTF-8")?,
            );
        }
        calls.push(argv);
    }
}

/// The environment every child of this harness runs with — and nothing else.
///
/// `env_clear` plus this map is the isolation: a developer running the suite from inside their
/// own `WezTerm` pane has `WEZTERM_UNIX_SOCKET` pointing at their real GUI, and inheriting it
/// would aim the whole suite at the terminal they are reading this in.
fn build_env(
    layout: &Layout,
    wezterm_dir: &Path,
    resolution: AgentResolution,
) -> BTreeMap<String, OsString> {
    build_env_with(layout, wezterm_dir, resolution, &[], &BTreeMap::new())
}

/// [`build_env`] with fixture-owned PATH shims and controls installed before the mux starts.
fn build_env_with(
    layout: &Layout,
    wezterm_dir: &Path,
    resolution: AgentResolution,
    path_prefix: &[PathBuf],
    extra_env: &BTreeMap<String, OsString>,
) -> BTreeMap<String, OsString> {
    // Exhaustive, no `_` arm: whether the stub directory is on `PATH` is the whole difference
    // `AgentResolution` names, and a third mode must decide it here.
    let stub_dir = match resolution {
        AgentResolution::OnPath => vec![layout.stub_dir()],
        // The sandbox's Dock-launched WezTerm: the mux server never learns where the agents are,
        // so only a login shell that reads the sandbox's own rc file can find them (`ADR-0010`).
        AgentResolution::LoginShellOnly => Vec::new(),
    };
    // The stand-in `gh` goes first, ahead of even a journey's own prefix, in every resolution:
    // no child of this harness can ever reach a real `gh` (R27).
    let path = std::env::join_paths(
        [GhStandIn::at(&layout.gh_dir()).bin_dir()]
            .into_iter()
            .chain(path_prefix.iter().cloned())
            .chain(stub_dir)
            .chain([
                wezterm_dir.to_path_buf(),
                PathBuf::from("/usr/bin"),
                PathBuf::from("/bin"),
                PathBuf::from("/usr/sbin"),
                PathBuf::from("/sbin"),
            ]),
    )
    .unwrap_or_default();

    let mut env: BTreeMap<String, OsString> = BTreeMap::new();
    let mut set = |key: &str, value: OsString| {
        env.insert(key.to_owned(), value);
    };
    set("PATH", path);
    set("HOME", layout.home().into_os_string());
    set("XDG_DATA_HOME", layout.xdg_data().into_os_string());
    set("XDG_CONFIG_HOME", layout.xdg_config().into_os_string());
    // The production override, documented in `agentlemancer::paths`: agentlemancer's own `state.json` and
    // event log are the one root neither `$HOME` nor XDG can move.
    set("AGENTLEMANCER_DATA_DIR", layout.data().into_os_string());
    // omp's agent root: `agentlemancer::paths::omp_agent_dir` honours this, so every child — the
    // sidebar, the doctor, the fixture — resolves the same temp root and can never read the
    // operator's real omp store.
    set(
        "PI_CODING_AGENT_DIR",
        layout.omp_agent_dir().into_os_string(),
    );
    set("WEZTERM_UNIX_SOCKET", layout.socket().into_os_string());
    set("TERM", OsString::from("xterm-256color"));
    set("LANG", OsString::from("C.UTF-8"));
    set("SHELL", OsString::from("/bin/sh"));
    // What the stub agent needs to behave like a Harness.
    set(
        "AGENTLEMANCER_E2E_ARGV_LOG",
        layout.argv_log().into_os_string(),
    );
    set(
        "AGENTLEMANCER_E2E_EVENTS_ROOT",
        layout.events().into_os_string(),
    );
    set(
        "AGENTLEMANCER_E2E_CLAUDE_HOME",
        layout.claude_home().into_os_string(),
    );
    set(
        "AGENTLEMANCER_E2E_MARKERS",
        layout.markers().into_os_string(),
    );

    // Two ambient values are carried over rather than invented: `wezterm` and `git` read them,
    // and a wrong answer is worse than the real one. Neither can point at agentlemancer state.
    for key in ["USER", "LOGNAME", "TMPDIR"] {
        if let Some(value) = std::env::var_os(key) {
            env.insert(key.to_owned(), value);
        }
    }
    for (key, value) in extra_env {
        env.insert(key.clone(), value.clone());
    }
    env
}

/// The display connection a GUI client of the private mux may inherit, and the private runtime directory it runs with:
/// `(name, value)` pairs to add to the sealed environment.
///
/// `$XDG_RUNTIME_DIR` is **always** `private_runtime`, the harness's own directory — never the operator's, whose
/// sockets (the real `WezTerm`'s, the session bus, the compositor's) a sealed child must not be able to reach by name. The
/// Wayland connection travels as an **absolute** `$WAYLAND_DISPLAY` (a relative one is joined onto the parent's runtime
/// directory here, and an absolute one kept), which `wayland-client` resolves without the runtime directory; an X11
/// `$DISPLAY` is kept as is. A display variable that is unset or empty adds nothing.
fn gui_display_env(
    parent: impl Fn(&str) -> Option<OsString>,
    private_runtime: &Path,
) -> Vec<(&'static str, OsString)> {
    let mut pairs = vec![("XDG_RUNTIME_DIR", private_runtime.as_os_str().to_owned())];
    if let Some(display) = parent("WAYLAND_DISPLAY").filter(|value| !value.is_empty()) {
        let display_path = PathBuf::from(&display);
        let absolute = if display_path.is_absolute() {
            Some(display_path)
        } else {
            parent("XDG_RUNTIME_DIR")
                .filter(|runtime| !runtime.is_empty())
                .map(|runtime| PathBuf::from(runtime).join(display_path))
        };
        if let Some(absolute) = absolute {
            pairs.push(("WAYLAND_DISPLAY", absolute.into_os_string()));
        }
    }
    if let Some(display) = parent("DISPLAY").filter(|value| !value.is_empty()) {
        pairs.push(("DISPLAY", display));
    }
    pairs
}

/// Clears a command's inherited environment and applies the harness's own.
fn apply_env(command: &mut Command, env: &BTreeMap<String, OsString>) {
    command.env_clear();
    for (key, value) in env {
        command.env(key, value);
    }
}

/// The minimal `wezterm.lua` the private mux server runs with.
///
/// `--config-file` means the user's own `~/.wezterm.lua` is never read — a config that sets a
/// `default_prog`, a startup workspace, or its own unix domain would otherwise leak into every
/// journey. The socket path is written into the config because it is the **server** that decides
/// where to listen; `$WEZTERM_UNIX_SOCKET` only tells the *clients* where to knock.
///
/// `extra` is appended verbatim just before the config is returned, for
/// [`Harness::start_with_mux_lua`]; it is the empty string for every journey that runs in the
/// default [`MUX_COLS`] window.
fn write_mux_config(layout: &Layout, extra: &str) -> Result<()> {
    let socket = layout.socket();
    let config = format!(
        "local wezterm = require 'wezterm'\n\
         local config = {{}}\n\
         config.check_for_updates = false\n\
         config.default_prog = {{ '/bin/sh' }}\n\
         config.unix_domains = {{ {{ name = 'unix', socket_path = '{}' }} }}\n\
         config.initial_cols = {MUX_COLS}\n\
         config.initial_rows = 50\n\
         config.scrollback_lines = 200\n\
         {extra}\n\
         return config\n",
        socket.display()
    );
    std::fs::write(layout.config(), config)
        .with_context(|| format!("writing {}", layout.config().display()))
}

/// Writes the sandbox `$HOME`'s [`LOGIN_SHELL_RC`], or nothing at all.
///
/// Only [`AgentResolution::LoginShellOnly`] writes one, and what it writes is the single line a
/// real install's own setup script writes into a user's rc file: the agent directory prepended to
/// `PATH`. Nothing else goes in it — no prompt, no plugins — because the point is to prove *where*
/// the resolution came from, not to imitate a whole shell configuration.
///
/// # Errors
///
/// A file that could not be written.
fn write_login_shell_rc(layout: &Layout, resolution: AgentResolution) -> Result<()> {
    // Exhaustive, no `_` arm: see `build_env`.
    match resolution {
        AgentResolution::OnPath => Ok(()),
        AgentResolution::LoginShellOnly => {
            let path = layout.home().join(LOGIN_SHELL_RC);
            let contents = format!(
                "# Written by agentlemancer-e2e (ADR-0010): the stub Harnesses are on no child's\n\
                 # PATH, so only a login *and interactive* shell can find them.\n\
                 export PATH=\"{}:$PATH\"\n",
                layout.stub_dir().display()
            );
            std::fs::write(&path, contents).with_context(|| format!("writing {}", path.display()))
        }
    }
}

/// Writes the three stub Harnesses and their own name-matched interpreter symlinks — `claude`
/// (emits real hook events), `opencode` (emits none, `ADR-0007`), and `omp` (emits none,
/// like opencode: its Integration is a separate extension file) — and the [`GhStandIn`].
fn write_fixtures(layout: &Layout, agentlemancer: &Path) -> Result<()> {
    GhStandIn::install(&layout.gh_dir())?;
    let shell = system_shell();

    let interpreter = layout.interpreter();
    std::os::unix::fs::symlink(&shell, &interpreter)
        .with_context(|| format!("linking {} -> {}", interpreter.display(), shell.display()))?;
    let script = stub_source(&interpreter, agentlemancer);
    let stub = layout.stub();
    agentlemancer_testkit::write_executable(&stub, &script)?;

    let oc_interpreter = layout.opencode_interpreter();
    std::os::unix::fs::symlink(&shell, &oc_interpreter).with_context(|| {
        format!(
            "linking {} -> {}",
            oc_interpreter.display(),
            shell.display()
        )
    })?;
    let oc_script = opencode_stub_source(
        &oc_interpreter,
        agentlemancer,
        resolve_detacher().as_deref(),
    );
    let oc_stub = layout.opencode_stub();
    agentlemancer_testkit::write_executable(&oc_stub, &oc_script)?;

    let omp_interpreter = layout.omp_interpreter();
    std::os::unix::fs::symlink(&shell, &omp_interpreter).with_context(|| {
        format!(
            "linking {} -> {}",
            omp_interpreter.display(),
            shell.display()
        )
    })?;
    let omp_script = omp_stub_source(&omp_interpreter, agentlemancer);
    let omp_stub = layout.omp_stub();
    agentlemancer_testkit::write_executable(&omp_stub, &omp_script)?;
    Ok(())
}

/// Absolute-path candidates [`resolve_detacher`] probes for a `setsid` binary, in the order
/// util-linux installs commonly put it.
const SETSID_CANDIDATES: [&str; 2] = ["/usr/bin/setsid", "/bin/setsid"];

/// Absolute-path candidates [`resolve_detacher`] probes for `perl`.
const PERL_CANDIDATES: [&str; 2] = ["/usr/bin/perl", "/bin/perl"];

/// Absolute-path candidates [`resolve_detacher`] probes for `python3`.
const PYTHON3_CANDIDATES: [&str; 2] = ["/usr/bin/python3", "/bin/python3"];

/// The shell fragment that detaches a process exactly as agentlemancer's own generated opencode
/// plugin detaches the reporter — `spawn(..., { detached: true })`, which is `setsid(2)`: a fresh
/// session, with no controlling terminal at all.
///
/// Resolved **once, here, at stub-generation time** — a concrete absolute binary path (or, for
/// the `perl`/`python3` fallbacks, a whole literal command line) baked straight into the
/// generated opencode stub script, rather than re-probed by the shell on every invocation or
/// looked up through the harness's own deliberately narrow `PATH`
/// (`build_env`'s `/usr/bin:/bin:/usr/sbin:/sbin`, which is exactly why every candidate here is
/// an absolute path in one of those directories).
///
/// Probed in the order the fidelity investigation ran them: a `setsid` binary first (util-linux
/// ships one on Linux), `perl`'s own `POSIX::setsid` second — verified live on macOS, which has
/// no `setsid` binary at all: `perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV or die $!;'` produces
/// a real `ENXIO` on `/dev/tty` for the process it execs into — then `python3`'s `os.setsid()`.
///
/// `None` when nothing on this machine can do it. `opencode_stub_source` still generates a
/// working stub in that case (its `hook` command reports the absence rather than doing nothing
/// silently); the fidelity journey this exists for calls this function itself, **before**
/// starting a harness at all, and skips loudly rather than running a journey that could never
/// have exercised what it exists to catch.
#[must_use]
pub fn resolve_detacher() -> Option<String> {
    if let Some(bin) = first_executable(&SETSID_CANDIDATES) {
        return Some(bin);
    }
    if let Some(bin) = first_executable(&PERL_CANDIDATES) {
        return Some(format!(
            "{bin} -MPOSIX -e 'POSIX::setsid(); exec @ARGV or die $!;'"
        ));
    }
    if let Some(bin) = first_executable(&PYTHON3_CANDIDATES) {
        return Some(format!(
            "{bin} -c 'import os,sys; os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])'"
        ));
    }
    None
}

/// The first of `candidates` that names an executable file, as a display string ready to embed
/// in a generated shell script.
fn first_executable(candidates: &[&str]) -> Option<String> {
    candidates
        .iter()
        .map(Path::new)
        .find(|path| is_executable(path))
        .map(|path| path.display().to_string())
}

/// The shell the stub runs under: `bash` when it is there, `/bin/sh` otherwise.
///
/// `bash` first because both platforms have it and its `trap`-during-`read` behaviour is the one
/// the Slay journey depends on; `/bin/sh` is the honest fallback rather than a hard
/// requirement.
fn system_shell() -> PathBuf {
    let bash = PathBuf::from("/bin/bash");
    if bash.is_file() {
        return bash;
    }
    PathBuf::from("/bin/sh")
}

/// The stub Harness: a Claude Code stand-in that emits **real** hook events.
///
/// It is not a mock of the reporter — it invokes the actual `agentlemancer hook claude` subcommand
/// with the payload shape `crate::reporter` parses, from inside a real `WezTerm` pane, so
/// `$WEZTERM_PANE` reaches the event exactly as it would for a real agent. What it stubs is the
/// *agent*: it writes a Claude Code-shaped transcript, waits for lines on its own tty, and
/// answers three commands —
///
/// | line | what it does |
/// |---|---|
/// | `prompt <text>` | appends the prompt to its transcript, then `UserPromptSubmit` + `Stop` |
/// | `busy <text>` | the same, but `UserPromptSubmit` alone — the Session stays working |
/// | `tool <name>` | `PostToolUse` naming `<name>` as the tool — the heartbeat (ADR-0006) |
/// | `ask` | `PreToolUse` naming `AskUserQuestion` — the questionnaire (ADR-0006) |
/// | `permission` | `PermissionRequest` — a plan-approval or permission prompt (ADR-0006) |
/// | `screen <path>` | `cat`s a file onto this pane's own screen, emitting **no event at all** — the only fixture command whose whole effect is what a `wezterm cli get-text` would see (`ADR-0013`) |
/// | `wipe` | clears the screen and prints `e2e: wiped`, so a screen that *was* showing something is provably showing it no longer |
/// | `burst <n> <name>` | `n` `PostToolUse` heartbeats naming `<name>`, back to back, printing `burst <n> <name> done` once they are all written — real volume, without `n` round trips through `wezterm cli send-text` |
/// | `end` | `SessionEnd`, then exits, which closes its pane |
///
/// On `SIGTERM` it writes a marker file *before* exiting. That marker is what proves Slay
/// asked rather than forced: a process that had been `SIGKILL`ed could not have written it.
///
/// A fourth, startup-only flag rather than a line of the script above: `--e2e-detached`. It is
/// read once, with `--e2e-session`, and changes nothing about `SessionStart` or the transcript —
/// both still happen exactly as above, which is what lets a Card exist for the Session at all.
/// What it skips is the interactive `read` loop: instead the process idles in a plain sleep loop
/// with the same `SIGTERM` trap already installed, so it neither waits on nor is disturbed by a
/// stdin that nothing will ever write to (`playground::Playground::spawn_agent_detached` starts
/// this variant with no pane and no pty at all — the Detached shape, `reconcile`'s Rule Dt).
fn stub_source(interpreter: &Path, agentlemancer: &Path) -> String {
    format!(
        r#"#!{interpreter}
# agentlemancer end-to-end fixture — a stand-in Claude Code session.
#
# Generated by `agentlemancer_e2e::stub_source`; every path it needs arrives in the environment the
# harness gave the mux server, and `$WEZTERM_PANE` arrives from the pane itself (absent entirely
# for a `--e2e-detached` run, which is started with no pane at all).

agentlemancer='{agentlemancer}'
log="$AGENTLEMANCER_E2E_ARGV_LOG"
events="$AGENTLEMANCER_E2E_EVENTS_ROOT"
claude_home="$AGENTLEMANCER_E2E_CLAUDE_HOME"
markers="$AGENTLEMANCER_E2E_MARKERS"

printf 'argv0=%s pane=%s cwd=%s args=%s\n' "$0" "${{WEZTERM_PANE:-none}}" "$PWD" "$*" >> "$log"

session=''
detached=''
while [ $# -gt 0 ]; do
  case "$1" in
    --resume) shift; session="$1" ;;
    --e2e-session) shift; session="$1" ;;
    --e2e-detached) detached=1 ;;
  esac
  [ $# -gt 0 ] || break
  shift
done
[ -n "$session" ] || session="e2e-unnamed-$$"

project=$(printf '%s' "$PWD" | tr '/.' '--')
transcript="$claude_home/projects/$project/$session.jsonl"
mkdir -p "$claude_home/projects/$project"
printf '{{"type":"session","cwd":"%s"}}\n' "$PWD" >> "$transcript"

emit() {{
  printf '{{"session_id":"%s","cwd":"%s","hook_event_name":"%s"%s}}' \
    "$session" "$PWD" "$1" "$2" | "$agentlemancer" hook claude --events-root "$events" >/dev/null 2>&1
}}

trap 'printf "SIGTERM\n" > "$markers/$session.term"; emit SessionEnd ""; exit 0' TERM

emit SessionStart ""
printf 'e2e fixture ready: %s\n' "$session"

if [ "$detached" = "1" ]; then
  # No pane, no tty, nobody will ever write to this process's stdin — idle until the `SIGTERM`
  # trap above fires, exactly the shape a real detached/background agent leaves behind.
  while :; do
    sleep 3600 &
    wait "$!"
  done
fi

{loop}"#,
        interpreter = interpreter.display(),
        agentlemancer = agentlemancer.display(),
        loop = STUB_COMMAND_LOOP,
    )
}

/// The stub's command loop, verbatim — the half of [`stub_source`] that interpolates nothing.
///
/// Split out of the generated script's `format!` for one reason and no other: the table of
/// commands is long, and a fixture whose *body* forces its generator over a lint threshold would
/// otherwise start being edited for length rather than for fidelity. Nothing here is
/// substituted, so it is a plain string with plain braces — the `format!` above still owns every
/// path the script needs.
const STUB_COMMAND_LOOP: &str = r#"while IFS= read -r line; do
  case "$line" in
    prompt\ *)
      text=${line#prompt }
      printf '{"type":"user","cwd":"%s","message":{"content":"%s"}}\n' "$PWD" "$text" >> "$transcript"
      emit UserPromptSubmit ""
      emit Stop ""
      printf 'e2e: idle after %s\n' "$text"
      ;;
    busy\ *)
      text=${line#busy }
      printf '{"type":"user","cwd":"%s","message":{"content":"%s"}}\n' "$PWD" "$text" >> "$transcript"
      emit UserPromptSubmit ""
      printf 'e2e: working on %s\n' "$text"
      ;;
    tool\ *)
      name=${line#tool }
      frag=$(printf ',"tool_name":"%s"' "$name")
      emit PostToolUse "$frag"
      printf 'e2e: tool %s\n' "$name"
      ;;
    ask)
      emit PreToolUse ',"tool_name":"AskUserQuestion"'
      printf 'e2e: asking\n'
      ;;
    permission)
      emit PermissionRequest ""
      printf 'e2e: permission requested\n'
      ;;
    screen\ *)
      # Draw a file onto this pane's own screen, and emit nothing at all — the shape screen
      # corroboration is about (`ADR-0013`): what the agent is doing is visible and nowhere else.
      cat "${line#screen }"
      ;;
    wipe)
      # Clear the screen (`ED 2`) and home the cursor, so the next `wezterm cli get-text` sees
      # what is on the pane *now* and not what was drawn a moment ago.
      printf '\033[2J\033[He2e: wiped\n'
      ;;
    burst\ *)
      rest=${line#burst }
      count=${rest%% *}
      name=${rest#* }
      i=0
      while [ "$i" -lt "$count" ]; do
        frag=$(printf ',"tool_name":"%s"' "$name")
        emit PostToolUse "$frag"
        i=$((i + 1))
      done
      printf 'e2e: burst %s %s done\n' "$count" "$name"
      ;;
    end)
      emit SessionEnd ""
      printf 'e2e: ended %s\n' "$session"
      exit 0
      ;;
    *)
      printf 'e2e: ignored %s\n' "$line"
      ;;
  esac
done
"#;

/// The opencode stub Harness: records its own invocation and then sits at its own prompt
/// — and, by default, **never once calls `agentlemancer hook`** (`ADR-0007`,
/// `OPENCODE_STUB_BIN_NAME`'s own docs). Every journey that never sends the one exception below
/// still gets exactly that fixture: a process the plugin channel has nothing to say about, whose
/// only output is its own argv (which `Harness::stub_invocations` reads back), a ready line, and
/// an echo of whatever it was sent.
///
/// **The one exception, added for `ADR-0002`'s 2026-08-10 addendum ("the controlling-terminal
/// guard inspected the wrong process"):** `hook <kind>` dispatches one opencode-shaped event
/// through the **real** `agentlemancer hook opencode`, **detached** exactly as agentlemancer's own
/// generated plugin detaches the reporter — via `detacher` ([`resolve_detacher`], resolved once
/// at stub-generation time, never re-probed by this script) — and carrying this process's own
/// `$WEZTERM_PANE` in the payload's `pane` field, forwarded by hand exactly as
/// `agentlemancer_agents::opencode`'s `plugin_source` does. This is the shape the real plugin has and
/// no prior fixture in this suite gave it: a *detached* reporter, receiving a payload with a real
/// pane in it (`crates/agentlemancer-e2e/tests/opencode_detached_fidelity.rs`). `detacher` is `None`
/// when [`resolve_detacher`] found nothing on this machine; the generated `hook` command then
/// reports that absence on its own pane rather than silently doing nothing, though the journey
/// this exists for checks [`resolve_detacher`] itself first and skips loudly before ever building
/// a harness in that case.
///
/// `end` exits, so a journey may close the pane deliberately; otherwise it runs until its pane is
/// closed.
fn opencode_stub_source(
    interpreter: &Path,
    agentlemancer: &Path,
    detacher: Option<&str>,
) -> String {
    let hook_case = match detacher {
        Some(detacher) => detached_hook_case(detacher),
        None => NO_DETACHER_HOOK_CASE.to_owned(),
    };
    format!(
        r#"#!{interpreter}
# agentlemancer end-to-end fixture — a stand-in opencode session.
#
# By default this emits NO hook events at all — the incident
# `docs/adr/0002-hooks-on-disk-state-detection.md`'s 2026-08-09 addendum records: a resumed
# opencode Session's plugin fires nothing, so the only evidence of its liveness is the process
# table (`ps`) and the command line it was started with (`argv`,
# `HarnessAdapter::session_in_argv`, `docs/adr/0007-...`).
#
# The one exception is the scripted `hook <kind>` command below, added for the 2026-08-10
# addendum's own fidelity gap: it dispatches a real, DETACHED `agentlemancer hook opencode`
# invocation, carrying this process's own $WEZTERM_PANE in the payload exactly as the real
# plugin does. See `crates/agentlemancer-e2e/tests/opencode_detached_fidelity.rs`.
#
# Generated by `agentlemancer_e2e::opencode_stub_source`.

agentlemancer='{agentlemancer}'
events="$AGENTLEMANCER_E2E_EVENTS_ROOT"
log="$AGENTLEMANCER_E2E_ARGV_LOG"

printf 'argv0=%s pane=%s cwd=%s args=%s\n' "$0" "${{WEZTERM_PANE:-none}}" "$PWD" "$*" >> "$log"

session=''
while [ $# -gt 0 ]; do
  case "$1" in
    --session) shift; session="$1" ;;
  esac
  [ $# -gt 0 ] || break
  shift
done
[ -n "$session" ] || session="e2e-unnamed-$$"

printf 'e2e opencode fixture ready\n'

while IFS= read -r line; do
  case "$line" in
{hook_case}    end)
      printf 'e2e: ended\n'
      exit 0
      ;;
    *)
      printf 'e2e: ignored %s\n' "$line"
      ;;
  esac
done
"#,
        interpreter = interpreter.display(),
        agentlemancer = agentlemancer.display(),
        hook_case = hook_case,
    )
}

/// [`opencode_stub_source`]'s `hook <kind>` case when [`resolve_detacher`] found a way to detach —
/// the pipeline that spawns `agentlemancer hook opencode`, detached, with a payload carrying this
/// process's own `$WEZTERM_PANE`.
///
/// `detacher` is embedded as literal shell source, unquoted at the splice point: it is one or
/// more shell *words* (`/usr/bin/setsid`, or `/usr/bin/perl -MPOSIX -e '…'`), resolved and
/// already correctly quoted by [`resolve_detacher`] itself — quoting it again here would turn a
/// multi-word detacher into one mis-parsed argument.
fn detached_hook_case(detacher: &str) -> String {
    format!(
        r#"    hook\ *)
      rest=${{line#hook }}
      kind=${{rest%% *}}
      # `hook <kind> <session>` names another Session in THIS pane — the in-TUI picker switch
      # (ADR-0011). Add-only: with no second word the two are equal and the pane's own Session
      # is used, which is exactly what `hook <kind>` has always meant.
      who=${{rest#* }}
      [ "$who" != "$rest" ] || who="$session"
      payload=$(printf '{{"type":"%s","session":"%s","directory":"%s","pane":"%s"}}' \
        "$kind" "$who" "$PWD" "${{WEZTERM_PANE:-}}")
      printf '%s' "$payload" | {detacher} "$agentlemancer" hook opencode --events-root "$events" \
        >/dev/null 2>&1 &
      printf 'e2e: hook %s for %s dispatched detached\n' "$kind" "$who"
      ;;
"#
    )
}

/// The omp stub: a stand-in omp session that emits no events at all, like the opencode stub.
///
/// It accepts `--e2e-session <id>` (the same flag shape the real `omp --resume <id>` uses,
/// but named to avoid colliding with any real omp flag in a test environment), prints a
/// ready line, and then idles until `end` is typed or the pane closes.
fn omp_stub_source(interpreter: &Path, agentlemancer: &Path) -> String {
    format!(
        r#"#!{interpreter}
# agentlemancer end-to-end fixture — a stand-in omp session.
#
# Emits NO hook events at all: omp's Integration is a separate extension file
# (`<agentDir>/extensions/agentlemancer.js`), not a shell hook. The stub exists to
# exercise the argv-attribution and pane-title channels on their own.
#
# Generated by `agentlemancer_e2e::omp_stub_source`.

agentlemancer='{agentlemancer}'
log="$AGENTLEMANCER_E2E_ARGV_LOG"

printf 'argv0=%s pane=%s cwd=%s args=%s\n' "$0" "${{WEZTERM_PANE:-none}}" "$PWD" "$*" >> "$log"

session=''
while [ $# -gt 0 ]; do
  case "$1" in
    --e2e-session) shift; session="$1" ;;
    --resume|-r) shift; session="$1" ;;
  esac
  [ $# -gt 0 ] || break
  shift
done
[ -n "$session" ] || session="e2e-unnamed-$$"

# No session file is open until the journey says `open`: omp itself holds its depth-2
# file open only from the Session's second write on (measured on Linux and macOS), and the
# pane-title channel must read Unknown until then. `open` append-opens the file on fd 9
# (O_APPEND, like omp), `close` drops it, `title <text>` writes omp's OSC 0 title.
open_session() {{
  for candidate in "$PI_CODING_AGENT_DIR"/sessions/*/*_"$session".jsonl; do
    if [ -f "$candidate" ]; then
      exec 9>>"$candidate"
      printf 'e2e: opened\n'
      return 0
    fi
  done
  printf 'e2e: no session file to open\n'
}}

# omp's per-terminal breadcrumb (`packages/coding-agent/src/session/session-paths.ts`):
# `<agentDir>/terminal-sessions/<tty without /dev/, / -> ->`, line 1 the cwd, line 2 the
# Session file. A real omp writes it at startup; the stub writes it when told.
write_crumb() {{
  device=$(tty) || {{ printf 'e2e: no tty for a crumb\n'; return 0; }}
  id=$(printf '%s' "${{device#/dev/}}" | tr / -)
  for candidate in "$PI_CODING_AGENT_DIR"/sessions/*/*_"$session".jsonl; do
    if [ -f "$candidate" ]; then
      mkdir -p "$PI_CODING_AGENT_DIR/terminal-sessions"
      printf '%s\n%s\n' "$PWD" "$candidate" > "$PI_CODING_AGENT_DIR/terminal-sessions/$id"
      printf 'e2e: crumb %s\n' "$id"
      return 0
    fi
  done
  printf 'e2e: no session file for a crumb\n'
}}

printf 'e2e omp fixture ready\n'

while IFS= read -r line; do
  case "$line" in
    open) open_session ;;
    crumb) write_crumb ;;
    close)
      exec 9>&-
      printf 'e2e: closed\n'
      ;;
    title\ *)
      printf '\033]0;%s\007' "${{line#title }}"
      printf 'e2e: titled\n'
      ;;
    end)
      printf 'e2e: ended\n'
      exit 0
      ;;
    *)
      # Never echo the line itself: a stray escape in it would retitle the pane.
      printf 'e2e: ignored a %s-byte line\n' "${{#line}}"
      ;;
  esac
done
"#,
        interpreter = interpreter.display(),
        agentlemancer = agentlemancer.display(),
    )
}

/// [`opencode_stub_source`]'s `hook <kind>` case when [`resolve_detacher`] found nothing: reports
/// the absence on the pane rather than silently doing nothing. The fidelity journey this stub
/// exists for checks [`resolve_detacher`] itself before ever reaching this branch, so in practice
/// this only guards a hand-run `gentle-qa`/manual invocation on a machine with none of `setsid`,
/// `perl`, or `python3`.
const NO_DETACHER_HOOK_CASE: &str = "    hook\\ *)
      kind=${line#hook }
      kind=${kind%% *}
      printf 'e2e: no detacher available; hook %s not sent\\n' \"$kind\"
      ;;
";

// -- discovery -----------------------------------------------------------------------------

/// How long a [`Harness::wait_for`] condition has, from [`TIMEOUT_VAR`] or the default.
fn timeout() -> Duration {
    let millis = std::env::var(TIMEOUT_VAR)
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_TIMEOUT_MILLIS);
    Duration::from_millis(millis)
}

/// Every directory a `WezTerm` installation is looked for in, in order.
///
/// [`WEZTERM_DIR_VAR`] first (an operator saying where it is), then `PATH` (what the user means
/// by `wezterm`), then [`MACOS_WEZTERM_DIR`] last — the application bundle a login shell's `PATH`
/// never points at, which is why it is a fallback rather than a first guess. An empty `PATH`
/// entry means "the current directory" to POSIX and is skipped rather than searched, exactly as
/// `agentlemancer_system::wezterm::WeztermCli::on_path` skips it.
fn wezterm_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(dir) = std::env::var_os(WEZTERM_DIR_VAR) {
        candidates.push(PathBuf::from(dir));
    }
    if let Some(path) = std::env::var_os("PATH") {
        candidates.extend(std::env::split_paths(&path).filter(|dir| !dir.as_os_str().is_empty()));
    }
    candidates.push(PathBuf::from(MACOS_WEZTERM_DIR));
    candidates
}

/// The first [`wezterm_candidates`] entry holding **both** `wezterm` and `wezterm-mux-server`.
///
/// Both, never either: `wezterm cli` from one installation talking to a mux server from another
/// is a protocol mismatch that would surface as an unexplained timeout deep inside a journey.
fn find_wezterm_dir() -> Option<PathBuf> {
    wezterm_candidates().into_iter().find(|dir| {
        is_executable(&dir.join("wezterm")) && is_executable(&dir.join("wezterm-mux-server"))
    })
}

/// [`Harness::wait_for_within`]'s loop for a probe that needs no mux: polls `probe` every
/// [`POLL_INTERVAL`] until it answers `Some`, or `within` passes.
///
/// # Errors
///
/// The expectation and the deadline, when the condition never came true; a probe that errors is
/// retried until the deadline and its last error is reported.
pub fn wait_until<T>(
    what: &str,
    within: Duration,
    probe: impl FnMut() -> Result<Option<T>>,
) -> Result<T> {
    poll_until(what, within, probe, String::new)
}

/// The one polling loop: `world` describes the world for the timeout message.
fn poll_until<T>(
    what: &str,
    within: Duration,
    mut probe: impl FnMut() -> Result<Option<T>>,
    world: impl FnOnce() -> String,
) -> Result<T> {
    let deadline = Instant::now() + within;
    // Deliberately uninitialized: every arm below assigns before it is read, and an initial
    // `None` would be a value nothing ever looks at.
    let mut last_error: Option<anyhow::Error>;
    loop {
        match probe() {
            Ok(Some(found)) => return Ok(found),
            Ok(None) => last_error = None,
            Err(error) => last_error = Some(error),
        }
        if Instant::now() >= deadline {
            let detail = match last_error {
                Some(error) => format!("; the last probe failed with: {error:#}"),
                None => String::new(),
            };
            bail!(
                "timed out after {within:?} waiting for {what}{detail}{}",
                world()
            );
        }
        std::thread::sleep(POLL_INTERVAL);
    }
}

/// The `wezterm` binary for a test that runs only `WezTerm`'s own Lua — no mux server, no GUI:
/// `bridge_lua.rs` evaluates the generated bridge module through `wezterm --config-file … ls-fonts`
/// (`ADR-0038`). Found where [`Harness::start`] finds `WezTerm`, and skipped as
/// loudly: `Ok(None)` after a SKIPPED line, or an error while [`REQUIRE_VAR`] is set.
///
/// # Errors
///
/// No `WezTerm` found while [`REQUIRE_VAR`] is set.
pub fn wezterm_binary() -> Result<Option<PathBuf>> {
    if let Some(dir) = find_wezterm_dir() {
        return Ok(Some(dir.join("wezterm")));
    }
    let reason = format!(
        "no `wezterm` + `wezterm-mux-server` pair found: expected both in ${WEZTERM_DIR_VAR}, on \
         PATH, or in {MACOS_WEZTERM_DIR}"
    );
    if std::env::var_os(REQUIRE_VAR).is_some_and(|value| !value.is_empty()) {
        bail!("{reason}; ${REQUIRE_VAR} is set, so this is a failure and not a skip");
    }
    eprintln!("agentlemancer-e2e: SKIPPED — {reason}");
    Ok(None)
}

/// Whether a path is a regular file this process may execute.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// The agentlemancer binary this suite drives.
///
/// Found from the **test executable's own path** rather than from a guessed profile: an
/// integration test runs as `<target>/<profile>/deps/journeys-<hash>`, so its grandparent is the
/// directory Cargo put every workspace binary in — which is right for `debug`, `release`, a
/// custom `CARGO_TARGET_DIR`, and a cross-compilation target dir alike. The manifest-relative
/// `target/debug` is only a fallback for the case where `current_exe` cannot be read.
///
/// # Errors
///
/// Every path that was tried, plus the `cargo build --workspace` that fixes it — because the
/// usual cause is running `cargo test -p agentlemancer-e2e` in a tree where the binary has not been
/// built (Cargo builds another package's `[[bin]]` for its own tests, never for ours).
pub fn find_agentlemancer_bin() -> Result<PathBuf> {
    let mut searched = Vec::new();

    if let Ok(exe) = std::env::current_exe()
        && let Some(profile_dir) = exe.parent().and_then(Path::parent)
    {
        let candidate = profile_dir.join("agentlemancer");
        if is_executable(&candidate) {
            return Ok(candidate);
        }
        searched.push(candidate);
    }

    let fallback = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug")
        .join("agentlemancer");
    if is_executable(&fallback) {
        return Ok(fallback);
    }
    searched.push(fallback);

    Err(anyhow!(
        "no built `agentlemancer` binary: expected one at [{}], found none — run \
         `cargo build --workspace` first (Cargo builds another package's binary for that \
         package's own tests, never for this crate's)",
        searched
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// One pane object from `wezterm cli list --format json`.
fn parse_pane(value: &Value) -> Result<Pane> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("expected a pane object, found {value}"))?;
    let number = |key: &str| -> Result<u64> {
        object
            .get(key)
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow!("expected a number at `{key}` in {value}"))
    };
    Ok(Pane {
        pane_id: number("pane_id")?,
        tab_id: number("tab_id")?,
        window_id: number("window_id")?,
        left_col: number("left_col")?,
        top_row: number("top_row")?,
        is_active: object
            .get("is_active")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        title: object
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

/// One pane object's [`PaneShape`]: every field required, none defaulted.
fn parse_pane_shape(value: &Value) -> Result<PaneShape> {
    let number = |found: Option<&Value>, key: &str| -> Result<u64> {
        found
            .and_then(Value::as_u64)
            .ok_or_else(|| anyhow!("expected a number at `{key}` in {value}"))
    };
    Ok(PaneShape {
        pane_id: number(value.get("pane_id"), "pane_id")?,
        tab_id: number(value.get("tab_id"), "tab_id")?,
        cols: number(
            value.get("size").and_then(|size| size.get("cols")),
            "size.cols",
        )?,
        is_zoomed: value
            .get("is_zoomed")
            .and_then(Value::as_bool)
            .ok_or_else(|| anyhow!("expected a boolean at `is_zoomed` in {value}"))?,
    })
}

// -- reading the sidebar's rows ------------------------------------------------------------

/// What the cockpit's `I` showed of the selected row ([`Harness::look_at_selection`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looked {
    /// The sidebar as the list drew it after `I` closed.
    pub screen: SidebarScreen,
    /// The overlay's facts, read from their first line ([`Harness::read_info`]).
    pub facts: String,
    /// The row's identity: its subject lines ([`subject_of`]).
    pub subject: String,
}

/// The overlay's own identity labels: the `harness:` line (which names the Session), `project:`
/// and `path:`.
const SUBJECT_LABELS: [&str; 3] = ["harness", "project", "path"];

/// The label of a fact row as the overlay draws it (`label: value`, or `label:` alone when the
/// word wrap left the value for the next row), or `None` for a row that is a wrapped value's
/// continuation. A label is lower-case words, digits, `-` and `_`, so a hard-broken path or an id
/// is never one (it holds no `:` followed by a space and starts with `/` or an id's characters).
fn fact_label(row: &str) -> Option<&str> {
    let (label, rest) = row.split_once(':')?;
    let named = label.starts_with(|ch: char| ch.is_ascii_lowercase())
        && label.len() <= 32
        && label.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, ' ' | '-' | '_')
        });
    (named && (rest.is_empty() || rest.starts_with(' '))).then_some(label)
}

/// The identity lines of an info overlay's facts, **whole**, in the order drawn: the `harness:`
/// line (which names the Session), `project:` and `path:` — whatever of them the subject has.
///
/// The overlay word-wraps every fact to its width and hard-breaks a word wider than the pane, so
/// a long folder path is `path:` alone on one row and its chunks on the rows after it, and a
/// Session's id may be wrapped away from its `harness:` line. Reading the first row only (the
/// first form of this function) made two worktrees whose paths share a prefix longer than the
/// overlay is wide one and the same subject. Each identity line is therefore its row and every
/// continuation row after it, up to the next fact's row or a blank one, joined by one space
/// (deterministic for one width, and the rows' boundaries are kept).
///
/// # Errors
///
/// An identity line that runs to the last row of `facts`: its continuation may be cut off by the
/// screen, so the read is incomplete and no identity is made of it.
pub fn identity_lines(facts: &str) -> Result<Vec<String>> {
    let rows: Vec<&str> = facts.lines().map(str::trim).collect();
    let mut lines = Vec::new();
    let mut at = 0;
    while let Some(row) = rows.get(at).copied() {
        at += 1;
        let Some(label) = fact_label(row).filter(|label| SUBJECT_LABELS.contains(label)) else {
            continue;
        };
        let mut whole = row.to_owned();
        loop {
            match rows.get(at).copied() {
                Some(next) if !next.is_empty() && fact_label(next).is_none() => {
                    whole.push(' ');
                    whole.push_str(next);
                    at += 1;
                }
                Some(_) => break,
                None => bail!(
                    "the `{label}:` fact runs to the last row read, so its wrapped continuation \
                     may be cut off by the screen: {facts}"
                ),
            }
        }
        lines.push(whole);
    }
    Ok(lines)
}

/// The identity of the row an info overlay's facts describe: its [`identity_lines`], one per
/// line, in the order drawn. An agent's names its Session, a worktree's opens on its path and a
/// project's on its title, so the kinds differ even where a path repeats; nothing that changes
/// under an unmoved selection is among them. The `folder:` line is not: a worktree's carries an
/// age (`present · 0s ago`), an agent's repeats its project's path, and no kind needs it. Nor is
/// the `title:`, which a rename changes.
///
/// # Errors
///
/// The facts name no subject (no harness, project or path line), or an identity line may be cut
/// off ([`identity_lines`]).
pub fn subject_of(facts: &str) -> Result<String> {
    let lines = identity_lines(facts)?;
    if lines.is_empty() {
        bail!("the info overlay names no subject (no harness, project or path line): {facts}");
    }
    Ok(lines.join("\n"))
}

/// What one press of a selection key did ([`Harness::step_selection`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The selection moved; the row it landed on.
    Moved(Looked),
    /// The selection did not move: the list's edge; the row it holds.
    Edge(Looked),
}

/// Which kind of row holds the sidebar's selection, read from a [`SidebarScreen`].
///
/// Every row but a folded ancestor shows its selection as the selection tint alone (Arc 18
/// R3: a Crypt header and a worktree row lost their `> ` prefix; an agent row never had
/// one), so the kind is read off the tinted line's text: a Crypt header opens with its fold
/// arrow in column 0 ([`is_crypt_header`]), a worktree row has its label in column 3
/// ([`worktree_label`]), and every other selected line is an agent's — an attention row, an agent
/// row under its worktree, or a folded ancestor (whose selection is still its `> ` prefix). Only
/// meaningful for the bare sidebar: an overlay draws its own selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marked {
    /// A Crypt header is selected.
    CryptHeader,
    /// A worktree row is selected.
    Worktree,
    /// An agent's row is selected: an attention row, an agent row or a folded ancestor.
    Card,
    /// No line wears the selection: nothing is selected, or the selected row is armed (an agent's
    /// row wears `surface.armed` instead of the selection tint, `agentlemancer_ui::render`'s
    /// `card_tint`; a worktree's `surface.armed_chamber`, Arc 18).
    Nothing,
}

/// One frame of agentlemancer's sidebar as a journey reads it: its plain text and which line wears
/// the selection ([`Harness::sidebar`]).
///
/// The selection tint is colour, so it is read from `wezterm cli get-text --escapes`: the line
/// carrying the built-in theme's `surface.selection` or `surface.selection_idle` background (the
/// pane focused or not, `ADR-0014`) — the first such line, since a grown row's second line is
/// tinted too — or, failing that, a folded ancestor drawn with its `> ` prefix. Journeys draw
/// with the default theme, Cold Crypt (`agentlemancer_ui::theme::load::built_in`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarScreen {
    text: String,
    selected: Option<usize>,
}

impl SidebarScreen {
    /// The sidebar `text` (a plain `get-text`) shows, with its selection read off `escaped` (a
    /// `get-text --escapes` of the same pane), or `None` when the two do not describe the same
    /// frame line for line (the sidebar redrew between the two reads).
    #[must_use]
    pub fn read(text: String, escaped: &str) -> Option<Self> {
        let theme = agentlemancer_ui::theme::load::built_in();
        let tints = [
            theme.rgb(agentlemancer_ui::RoleName::SurfaceSelection),
            theme.rgb(agentlemancer_ui::RoleName::SurfaceSelectionIdle),
        ];
        let styled = styled_lines(escaped, &tints);
        let plain: Vec<&str> = text.lines().collect();
        let same_frame = (0..plain.len().max(styled.len())).all(|at| {
            let ours = plain.get(at).map_or("", |line| line.trim_end());
            let theirs = styled.get(at).map_or("", |(line, _)| line.trim_end());
            ours == theirs
        });
        if !same_frame {
            return None;
        }
        let selected = styled.iter().position(|(_, tinted)| *tinted).or_else(|| {
            plain
                .iter()
                .position(|line| is_selected_folded_ancestor(line))
        });
        Some(Self { text, selected })
    }

    /// The plain text of the frame.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The line wearing the selection: its index and its text, or `None` when none does.
    #[must_use]
    pub fn selected_line(&self) -> Option<(usize, &str)> {
        let at = self.selected?;
        self.text.lines().nth(at).map(|line| (at, line))
    }

    /// [`Marked`]: which kind of row the selection is on.
    #[must_use]
    pub fn marked(&self) -> Marked {
        match self.selected_line() {
            None => Marked::Nothing,
            Some((_, line)) if is_crypt_header(line) => Marked::CryptHeader,
            Some((_, line)) if worktree_label(line).is_some() => Marked::Worktree,
            Some(_) => Marked::Card,
        }
    }

    /// Whether the selected line is the worktree row labelled exactly `label` (`⌂ main`,
    /// `ψ <folder>`; see [`worktree_row`]).
    #[must_use]
    pub fn worktree_selected(&self, label: &str) -> bool {
        self.selected_line()
            .is_some_and(|(_, line)| is_worktree_row(line, label))
    }

    /// Whether the selected line is an attention row ([`attention_rows`]).
    #[must_use]
    pub fn attention_selected(&self) -> bool {
        self.selected_line().is_some_and(|(at, line)| {
            is_attention_line(line)
                && self
                    .text
                    .lines()
                    .take(at)
                    .all(|above| !is_crypt_header(above))
        })
    }
}

/// One character of a `get-text --escapes` capture with the truecolor foreground and background
/// it is drawn in (`None`: the default, or a colour that is not truecolor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyledChar {
    /// The character.
    pub ch: char,
    /// Its truecolor foreground.
    pub fg: Option<agentlemancer_ui::theme::Rgb>,
    /// Its truecolor background.
    pub bg: Option<agentlemancer_ui::theme::Rgb>,
}

/// Each line of a `get-text --escapes` capture, character by character, with the colours each
/// is drawn in. Both colours are followed through every SGR sequence (both the semicolon and the
/// colon form of a truecolor colour: `WezTerm` re-emits the colon form, ITU-T T.416); every other
/// escape sequence is dropped — a CSI, an OSC (`WezTerm` writes OSC 8 hyperlinks) and an escape
/// with intermediate bytes (`ESC ( B`, which `WezTerm` writes before an SGR reset).
#[must_use]
pub fn styled_chars(escaped: &str) -> Vec<Vec<StyledChar>> {
    let mut lines = vec![Vec::new()];
    let mut foreground = None;
    let mut background = None;
    let mut chars = escaped.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut body = String::new();
                    let mut last = None;
                    for next in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            last = Some(next);
                            break;
                        }
                        body.push(next);
                    }
                    if last == Some('m') {
                        foreground = sgr_colour(&body, foreground, Plane::Foreground);
                        background = sgr_colour(&body, background, Plane::Background);
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                Some(intermediate) if ('\u{20}'..='\u{2f}').contains(&intermediate) => {
                    for next in chars.by_ref() {
                        if !('\u{20}'..='\u{2f}').contains(&next) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => lines.push(Vec::new()),
            '\r' => {}
            other => {
                if let Some(line) = lines.last_mut() {
                    line.push(StyledChar {
                        ch: other,
                        fg: foreground,
                        bg: background,
                    });
                }
            }
        }
    }
    lines
}

/// Each line of a `get-text --escapes` capture as plain text, and whether any of its cells is
/// drawn on one of the `tints` ([`styled_chars`]).
fn styled_lines(escaped: &str, tints: &[agentlemancer_ui::theme::Rgb]) -> Vec<(String, bool)> {
    styled_chars(escaped)
        .into_iter()
        .map(|line| {
            (
                line.iter().map(|styled| styled.ch).collect(),
                line.iter()
                    .any(|styled| styled.bg.is_some_and(|bg| tints.contains(&bg))),
            )
        })
        .collect()
}

/// Which of a cell's two colours an SGR parameter sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plane {
    /// `38`, `39`, `30`–`37`, `90`–`97`.
    Foreground,
    /// `48`, `49`, `40`–`47`, `100`–`107`.
    Background,
}

impl Plane {
    /// The extended-colour code (`38`/`48`).
    const fn code(self) -> &'static str {
        match self {
            Self::Foreground => "38",
            Self::Background => "48",
        }
    }

    /// The default-colour code (`39`/`49`).
    const fn default_code(self) -> &'static str {
        match self {
            Self::Foreground => "39",
            Self::Background => "49",
        }
    }

    /// Whether `code` is one of this plane's palette colours.
    fn is_palette(self, code: u8) -> bool {
        match self {
            Self::Foreground => (30..=37).contains(&code) || (90..=97).contains(&code),
            Self::Background => (40..=47).contains(&code) || (100..=107).contains(&code),
        }
    }
}

/// The truecolor `plane` colour in force after the SGR sequence whose parameters are `body`,
/// given the one in force before it; `None` for the default or any colour that is not truecolor.
fn sgr_colour(
    body: &str,
    mut colour: Option<agentlemancer_ui::theme::Rgb>,
    plane: Plane,
) -> Option<agentlemancer_ui::theme::Rgb> {
    let params: Vec<&str> = body.split(';').collect();
    let mut index = 0;
    while let Some(param) = params.get(index) {
        let mut parts = param.split(':');
        let code = parts.next().unwrap_or_default();
        let colon_form = param.contains(':');
        match code {
            "" | "0" => colour = None,
            reset if reset == plane.default_code() => colour = None,
            "38" | "48" | "58" if colon_form => {
                if code == plane.code() {
                    colour = colon_rgb(&parts.collect::<Vec<_>>());
                }
            }
            "38" | "48" | "58" => match params.get(index + 1).copied() {
                Some("2") => {
                    if code == plane.code() {
                        colour = params.get(index + 2..index + 5).and_then(rgb_of);
                    }
                    index += 4;
                }
                Some("5") => {
                    if code == plane.code() {
                        colour = None;
                    }
                    index += 2;
                }
                _ => {}
            },
            other => {
                if other.parse::<u8>().is_ok_and(|n| plane.is_palette(n)) {
                    colour = None;
                }
            }
        }
        index += 1;
    }
    colour
}

/// A colon-form colour's sub-parameters after its `38`/`48`/`58`: `2`, an optional colour-space
/// id (empty or not), then the three channels.
fn colon_rgb(parts: &[&str]) -> Option<agentlemancer_ui::theme::Rgb> {
    match parts.split_first() {
        Some((&"2", rest)) if rest.len() >= 3 => rest.get(rest.len() - 3..).and_then(rgb_of),
        _ => None,
    }
}

/// Three decimal channels as a colour.
fn rgb_of(channels: &[&str]) -> Option<agentlemancer_ui::theme::Rgb> {
    match channels {
        [red, green, blue] => Some(agentlemancer_ui::theme::Rgb::new(
            red.parse().ok()?,
            green.parse().ok()?,
            blue.parse().ok()?,
        )),
        _ => None,
    }
}

/// The fold arrows `tier` draws: open, then closed (`glyphs.toml`'s `fold_open` and `fold_closed`).
fn fold_arrows_in(tier: agentlemancer_ui::GlyphTier) -> [&'static str; 2] {
    [
        tier.structure(agentlemancer_ui::Structure::FoldOpen),
        tier.structure(agentlemancer_ui::Structure::FoldClosed),
    ]
}

/// The fold arrows of every glyph tier, open and closed (`▾ ▸ ▾ ▸ v >`: the glyph table's, never a second copy): a row
/// reader recognises the arrow whichever tier the cockpit under test draws. An arrow-free row has a blank in its slot,
/// which no tier's arrow is, so the wider set reads no Unicode row differently.
fn fold_arrows() -> Vec<&'static str> {
    agentlemancer_ui::GlyphTier::ALL
        .into_iter()
        .flat_map(fold_arrows_in)
        .collect()
}

/// `rest` past a fold arrow and its blank, or past two blanks where a row has no arrow.
fn past_arrow_slot(rest: &str) -> Option<&str> {
    fold_arrows()
        .into_iter()
        .find_map(|arrow| rest.strip_prefix(arrow))
        .or_else(|| rest.strip_prefix(' '))
        .and_then(|rest| rest.strip_prefix(' '))
}

/// A worktree row from its label on (`⌂ main …`, `ψ <folder> …`), or `None` for any other line:
/// the armed mark's cell, the fold arrow's cell (blank when nothing is under the worktree), a
/// blank, then the label (Arc 18).
#[must_use]
pub fn worktree_label(line: &str) -> Option<&str> {
    after_first_cell(line)
        .and_then(past_arrow_slot)
        .filter(|rest| {
            agentlemancer_ui::GlyphTier::ALL.into_iter().any(|tier| {
                [
                    agentlemancer_ui::Structure::ChamberMain,
                    agentlemancer_ui::Structure::ChamberLinked,
                ]
                .into_iter()
                .any(|slot| {
                    rest.strip_prefix(tier.structure(slot))
                        .is_some_and(|after| after.starts_with(' '))
                })
            })
        })
}

/// Whether `line` is the worktree row labelled exactly `label`: the label, then the end of the
/// line or a blank before its cells.
fn is_worktree_row(line: &str, label: &str) -> bool {
    worktree_label(line)
        .and_then(|rest| rest.strip_prefix(label))
        .is_some_and(|after| after.is_empty() || after.starts_with(' '))
}

/// The line of `screen` that is the worktree row labelled exactly `label` (`⌂ main`,
/// `ψ <folder>`), selected or not ([`worktree_label`]).
#[must_use]
pub fn worktree_row<'a>(screen: &'a str, label: &str) -> Option<&'a str> {
    screen.lines().find(|line| is_worktree_row(line, label))
}

/// The fold arrow `line` opens with when it is a worktree row (`▾` open, `▸` folded), `None`
/// for a worktree row with nothing under it or any other line.
#[must_use]
pub fn worktree_arrow(line: &str) -> Option<&'static str> {
    worktree_label(line)?;
    let rest = after_first_cell(line)?;
    fold_arrows()
        .into_iter()
        .find(|arrow| rest.starts_with(arrow))
}

/// Whether `line` is a folded ancestor drawn selected: its `> ` prefix at the head's indent (Arc
/// 18, R3 keeps it), the armed mark's cell first.
fn is_selected_folded_ancestor(line: &str) -> bool {
    after_first_cell(line)
        .and_then(|rest| rest.strip_prefix("    "))
        .is_some_and(|rest| rest.starts_with("> "))
}

/// Whether `line` is a Crypt header, selected or not: its fold arrow — open or collapsed, in
/// whichever glyph tier is drawn (`▾`/`▸` at the unicode and nerdfont tiers, `v`/`>` at ascii,
/// all read from the glyph table) — in column 0, then a blank (Arc 18, R3).
#[must_use]
pub fn is_crypt_header(line: &str) -> bool {
    fold_arrows().into_iter().any(|arrow| {
        line.strip_prefix(arrow)
            .is_some_and(|rest| rest.starts_with(' '))
    })
}

/// The projects' tree of `screen`: everything from the first Crypt header down, without the
/// count line, the attention sections and the divider above it (`ADR-0035`). Empty
/// when no header is drawn.
#[must_use]
pub fn crypt_tree(screen: &str) -> String {
    screen
        .lines()
        .skip_while(|line| !is_crypt_header(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The header of the Needs you section (`agentlemancer_ui::render`'s `draw_section_header`): every
/// Waiting, then every Done agent.
pub const NEEDS_YOU: &str = "NEEDS YOU";

/// The header of the Working section: every Busy agent.
pub const WORKING: &str = "WORKING";

/// Every agent state, for reading a row's state back from its glyph ([`row_state`]).
const STATES: [CardState; 6] = [
    CardState::Dead,
    CardState::Busy,
    CardState::Waiting,
    CardState::Idle,
    CardState::Unknown,
    CardState::Done,
];

/// The glyph an agent row in `state` opens with, at the default (unicode) glyph tier every
/// journey draws in.
#[must_use]
pub const fn state_glyph(state: CardState) -> &'static str {
    agentlemancer_ui::GlyphTier::Unicode.state(state)
}

/// The section `line` heads, when it is a section header — else `None`: plain, the section's name
/// in column 0, one blank and the count of its rows (`NEEDS YOU 2`); immersive, the
/// name from column 1 on its bar, the tier's separator and the count (` NEEDS YOU · 2`, ascii
/// ` NEEDS YOU - 2`) — the separator of every glyph tier, read from the glyph table (bugfix-3 #15).
fn section_header(line: &str) -> Option<&'static str> {
    let count = |rest: &str| rest.starts_with(|first: char| first.is_ascii_digit());
    [NEEDS_YOU, WORKING].into_iter().find(|name| {
        line.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(' '))
            .is_some_and(count)
            || line
                .strip_prefix(' ')
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| {
                    agentlemancer_ui::GlyphTier::ALL.into_iter().any(|tier| {
                        rest.strip_prefix(tier.structure(agentlemancer_ui::Structure::Separator))
                            .is_some_and(count)
                    })
                })
    })
}

/// Whether `line` is the header of the section `name` ([`NEEDS_YOU`] or [`WORKING`]) counting
/// `count` rows, in either presentation: `NEEDS YOU 3` (plain) or ` NEEDS YOU · 3` (the immersive
/// bar).
#[must_use]
pub fn is_section_header(line: &str, name: &str, count: usize) -> bool {
    section_header(line) == Some(name)
        && line.trim_end().rsplit(' ').next() == Some(count.to_string().as_str())
}

/// The marks a row's first cell can hold besides a blank, in every glyph tier (the glyph table's, never a second
/// copy): the armed agent's, the armed worktree's and the immersive glow's edge on the selected row.
fn first_cell_marks() -> Vec<&'static str> {
    agentlemancer_ui::GlyphTier::ALL
        .into_iter()
        .flat_map(|tier| {
            [
                agentlemancer_ui::Structure::Armed,
                agentlemancer_ui::Structure::ArmedChamber,
                agentlemancer_ui::Structure::GlowEdge,
            ]
            .map(|slot| tier.structure(slot))
        })
        .collect()
}

/// A row past its first cell: that cell is a blank on every agent and worktree row, the armed
/// mark (`structure.armed`, `➤` at the unicode tier) on the armed agent's (Arc 17 follow-up), the
/// armed worktree's mark (`structure.armed_chamber`, `⇨`) on the armed worktree's (Arc 18),
/// or the immersive glow's edge (`▌`) on the selected row, each as the
/// glyph tier drawn spells it. `None` for a line whose first cell is none of them.
#[must_use]
pub fn after_first_cell(line: &str) -> Option<&str> {
    line.strip_prefix(' ').or_else(|| {
        first_cell_marks()
            .into_iter()
            .find_map(|mark| line.strip_prefix(mark))
    })
}

/// Whether `line` is a worktree row drawn **armed** (Arc 18): the armed worktree's mark
/// (`structure.armed_chamber`, `⇨` at the unicode tier, as the glyph tier drawn spells it) in its first cell.
#[must_use]
pub fn worktree_armed(line: &str) -> bool {
    worktree_label(line).is_some()
        && agentlemancer_ui::GlyphTier::ALL
            .into_iter()
            .any(|tier| line.starts_with(tier.structure(agentlemancer_ui::Structure::ArmedChamber)))
}

/// An agent row from its state glyph on: past its first cell ([`after_first_cell`]), its lead
/// blanks and, on an agent row under its worktree, its Lineage arrow.
fn agent_row_body(line: &str) -> &str {
    after_first_cell(line)
        .unwrap_or(line)
        .trim_start_matches(|first: char| {
            first == ' ' || fold_arrows().iter().any(|arrow| arrow.starts_with(first))
        })
}

/// Whether `line`, drawn above the first Crypt header, is an attention row's first line: one
/// blank (the armed mark, on the armed agent's; the glow's edge, on the immersive selected one),
/// then the state glyph (` g title …`). The count line, the plain section headers and the divider
/// start in column 0, an immersive section header is named by [`section_header`], a selected row's
/// second line starts with three blanks, `… n more` with two.
fn is_attention_line(line: &str) -> bool {
    section_header(line).is_none()
        && !is_mascot_line(line)
        && after_first_cell(line).is_some_and(|rest| rest.starts_with(|first: char| first != ' '))
}

/// The attention rows of `screen` (`ADR-0035`), top to bottom, each by its first
/// line: every row of the Needs you and Working sections above the first Crypt header.
#[must_use]
pub fn attention_rows(screen: &str) -> Vec<&str> {
    screen
        .lines()
        .take_while(|line| !is_crypt_header(line))
        .filter(|line| is_attention_line(line))
        .collect()
}

/// The index (0-based, top to bottom over both sections, as [`keys_to_attention_row`] counts) of
/// the attention row whose title starts with `title`, in any state.
#[must_use]
pub fn attention_index(screen: &str, title: &str) -> Option<usize> {
    attention_rows(screen).into_iter().position(|line| {
        after_first_cell(line)
            .and_then(|rest| rest.split_once(' '))
            .is_some_and(|(_, rest)| rest.trim_start().starts_with(title))
    })
}

/// The attention rows `screen` lists under the section headed `section` ([`NEEDS_YOU`] or
/// [`WORKING`]), top to bottom, each by its first line.
#[must_use]
pub fn section_rows<'a>(screen: &'a str, section: &str) -> Vec<&'a str> {
    let mut current = None;
    let mut rows = Vec::new();
    for line in screen.lines().take_while(|line| !is_crypt_header(line)) {
        if let Some(header) = section_header(line) {
            current = Some(header);
        } else if current == Some(section) && is_attention_line(line) {
            rows.push(line);
        }
    }
    rows
}

/// The attention row in `section` that is `title`'s agent drawn in `state`: ` g ` then the title
/// (which starts with `title`; an empty `title` matches any).
#[must_use]
pub fn section_row<'a>(
    screen: &'a str,
    section: &str,
    state: CardState,
    title: &str,
) -> Option<&'a str> {
    section_rows(screen, section)
        .into_iter()
        .find(|line| after_first_cell(line).is_some_and(|rest| row_is(rest, state, title)))
}

/// The agent rows under the worktrees of `screen` (`ADR-0037`: every agent has one, drawn
/// `   ▸ g title … age`), top to bottom: the tree's lines whose state glyph sits in column 5 —
/// the armed mark's cell (a blank, or the mark on the armed agent's), two blanks, the Lineage
/// arrow's cell (the arrow, or a blank) and a blank (Arc 18, R4). A folded ancestor's
/// line (its `> ` or blank prefix in column 5) and a grown row's second line are not rows.
#[must_use]
pub fn tree_rows(screen: &str) -> Vec<&str> {
    screen
        .lines()
        .skip_while(|line| !is_crypt_header(line))
        .filter(|line| is_tree_row_line(line))
        .collect()
}

/// Whether `line` has the shape of an agent row under its worktree ([`tree_rows`]), wherever it is
/// drawn: not a mascot line, its state glyph's cell in column 5.
fn is_tree_row_line(line: &str) -> bool {
    !is_mascot_line(line)
        && after_first_cell(line)
            .and_then(|rest| rest.strip_prefix("  "))
            .and_then(past_arrow_slot)
            .is_some_and(|rest| rest.starts_with(|first: char| first != ' ' && first != '>'))
}

/// Whether `line` is one of the immersive mascot sprite's lines (half blocks in
/// the list's empty bottom-left corner, from column 1 to 14). Its pixels can sit where an agent
/// row's state glyph does, so the row parsers leave such a line out; no list row has a half block
/// that far left (the selected row's glow edge is `▌`, a left half block).
fn is_mascot_line(line: &str) -> bool {
    line.chars()
        .take(16)
        .any(|cell| matches!(cell, '\u{2580}' | '\u{2584}' | '\u{2588}'))
}

/// The agent row under its worktree that is `title`'s agent drawn in `state`, whatever the state
/// (its title starts with `title`; an empty `title` matches any).
#[must_use]
pub fn tree_row<'a>(screen: &'a str, state: CardState, title: &str) -> Option<&'a str> {
    tree_rows(screen)
        .into_iter()
        .find(|line| row_is(agent_row_body(line), state, title))
}

/// Whether an agent in `state` is drawn by a quiet row: Idle, Unknown or Dead.
const fn is_quiet(state: CardState) -> bool {
    match state {
        CardState::Idle | CardState::Unknown | CardState::Dead => true,
        CardState::Waiting | CardState::Done | CardState::Busy => false,
    }
}

/// The quiet rows of `screen` (CONTEXT.md "Quiet row": the agent row of an Idle, Unknown or Dead
/// agent), top to bottom: the [`tree_rows`] drawn in a quiet state.
#[must_use]
pub fn quiet_rows(screen: &str) -> Vec<&str> {
    tree_rows(screen)
        .into_iter()
        .filter(|line| row_state(line).is_some_and(is_quiet))
        .collect()
}

/// The quiet row that is `title`'s agent drawn in `state` (its title starts with `title`; an
/// empty `title` matches any).
#[must_use]
pub fn quiet_row<'a>(screen: &'a str, state: CardState, title: &str) -> Option<&'a str> {
    quiet_rows(screen)
        .into_iter()
        .find(|line| row_is(agent_row_body(line), state, title))
}

/// How many quiet rows of `screen` are drawn in `state`.
#[must_use]
pub fn quiet_count(screen: &str, state: CardState) -> usize {
    quiet_rows(screen)
        .into_iter()
        .filter(|line| row_is(agent_row_body(line), state, ""))
        .count()
}

/// The row that is `title`'s agent drawn in `state`, in the place the row grammar lists an agent
/// in that state first (`ADR-0035`, `ADR-0037`): Busy in [`WORKING`], Waiting and Done
/// in [`NEEDS_YOU`] ([`section_row`]), Idle, Unknown and Dead as a quiet row under its worktree
/// ([`quiet_row`]). A Waiting, Done or Busy agent's own row under its worktree is
/// [`tree_row`]'s.
#[must_use]
pub fn agent_row<'a>(screen: &'a str, state: CardState, title: &str) -> Option<&'a str> {
    match state {
        CardState::Busy => section_row(screen, WORKING, state, title),
        CardState::Waiting | CardState::Done => section_row(screen, NEEDS_YOU, state, title),
        CardState::Idle | CardState::Unknown | CardState::Dead => quiet_row(screen, state, title),
    }
}

/// Every agent of `screen` by one row, each by its first line: the [`attention_rows`], then the
/// [`quiet_rows`] — or, when `screen` draws no attention row (`[list] sections = "hidden"`, or
/// nobody needs you or works), every [`tree_rows`] line. An agent that needs you or works also
/// has its row under its worktree (`ADR-0037`); it is counted once, by its attention row.
#[must_use]
pub fn agent_rows(screen: &str) -> Vec<&str> {
    let mut rows = attention_rows(screen);
    if rows.is_empty() {
        rows.extend(tree_rows(screen));
    } else {
        rows.extend(quiet_rows(screen));
    }
    rows
}

/// What an M attention row's reason column draws (` g title · project · harness
/// · reason · age`; ADR-0052, I24: ` g title · bar · gold · reason · age` in the immersive mode):
/// the text between the row's last harness word (`cc`, `oc`, `om`) — or, on a row that draws the
/// immersive bar (`♥`), its gold block — and its age, trimmed. `None` for a row with neither (S)
/// or no age. With the pane drawn, read it off [`list_column`]'s line, so no detail-pane text
/// follows the age.
#[must_use]
pub fn attention_reason(row: &str) -> Option<&str> {
    let after = if row.contains('♥') {
        after_gold(row)
    } else {
        HarnessKind::ALL
            .into_iter()
            .filter_map(|kind| {
                let word = format!(" {} ", kind.short_name());
                row.rfind(&word).map(|at| at + word.len())
            })
            .max()
    }?;
    let tail = row.get(after..)?;
    let (reason, _age) = tail.trim().rsplit_once(' ')?;
    Some(reason.trim())
}

/// The byte after an immersive M row's gold block (ADR-0052): the first word holding `$` after
/// the bar's heart (`$4.12`, `~$4.12`, `<$0.01`, `$?`).
fn after_gold(row: &str) -> Option<usize> {
    let heart = row.find('♥')?;
    let dollar = heart + row.get(heart..)?.find('$')?;
    Some(
        row.get(dollar..)?
            .find(' ')
            .map_or(row.len(), |end| dollar + end),
    )
}

/// The state an agent row's glyph draws — `row` is an [`attention_rows`] or a [`tree_rows`]
/// line — or `None` for any other line.
#[must_use]
pub fn row_state(row: &str) -> Option<CardState> {
    let body = agent_row_body(row);
    STATES
        .into_iter()
        .find(|state| strip_state_glyph(body, *state).is_some())
}

/// `rest` past the glyph an agent row in `state` opens with, in **every glyph tier** (the glyph
/// table's, never a second copy; bugfix-3 #15): the state's still glyph — for Busy, also any frame
/// of the turning glyph (ADR-0041, `[list] animation`; `GlyphTier::busy_frames`), because a row is
/// read off whichever frame the sidebar was drawn on; for Waiting, also the immersive quest marker
/// [`WAITING_MARKER`], which takes the glyph's cell (ADR-0052, I23). The tiers' state glyphs and
/// busy frames are distinct across states, so a row drawn in one tier never reads as another
/// state in another. No wildcard.
fn strip_state_glyph(rest: &str, state: CardState) -> Option<&str> {
    let still = || {
        agentlemancer_ui::GlyphTier::ALL
            .into_iter()
            .find_map(|tier| rest.strip_prefix(tier.state(state)))
    };
    match state {
        CardState::Busy => still().or_else(|| {
            agentlemancer_ui::GlyphTier::ALL
                .into_iter()
                .flat_map(|tier| tier.busy_frames().iter())
                .find_map(|frame| rest.strip_prefix(frame))
        }),
        CardState::Waiting => still().or_else(|| rest.strip_prefix(WAITING_MARKER)),
        CardState::Dead | CardState::Idle | CardState::Unknown | CardState::Done => still(),
    }
}

/// What an immersive Waiting row draws in its glyph's cell (ADR-0052, I23; `[glyphs.quest]
/// waiting`, the same in every tier). Spelled here so the reader compiles against the tree before
/// and after the slice that moves it.
pub const WAITING_MARKER: &str = "!";

/// Whether `rest` — an agent row past its lead blanks — opens with `state`'s glyph (or, Waiting,
/// the immersive marker in its cell), then one blank and a title starting with `title`.
fn row_is(rest: &str, state: CardState, title: &str) -> bool {
    let Some(rest) = strip_state_glyph(rest, state) else {
        return false;
    };
    rest.strip_prefix(' ')
        .is_some_and(|rest| rest.starts_with(title))
}

/// The state of `line` when it has the shape of an agent row — an attention row's first line or
/// an agent row under its worktree ([`tree_rows`]) — wherever it is drawn: its glyph (any tier),
/// one blank and a title. `None` for any other line; a footer line, which starts in column 0
/// (ascii's `* tip: …` among them), is never one.
fn drawn_row_state(line: &str) -> Option<CardState> {
    if !(is_attention_line(line) || is_tree_row_line(line)) {
        return None;
    }
    let body = agent_row_body(line);
    STATES.into_iter().find(|state| row_is(body, *state, ""))
}

/// Whether `screen` draws an agent row at all, **header or no header** (a short list scrolled to
/// its last row has scrolled its sections and its Crypt header away), in any glyph tier — the
/// motion gauge's "agent rows drawn" (bugfix-3 #15).
#[must_use]
pub fn draws_agent_row(screen: &str) -> bool {
    screen.lines().any(|line| drawn_row_state(line).is_some())
}

/// Whether `screen` draws an agent row in the Busy state — its turning glyph's still or any frame,
/// in any glyph tier — header or no header ([`draws_agent_row`]).
#[must_use]
pub fn draws_busy_row(screen: &str) -> bool {
    screen
        .lines()
        .any(|line| drawn_row_state(line) == Some(CardState::Busy))
}

/// Whether `screen` draws the header of the Needs you or the Working section, in either
/// presentation and any glyph tier (the immersive bar's separator is the tier's).
#[must_use]
pub fn draws_section_header(screen: &str) -> bool {
    screen.lines().any(|line| section_header(line).is_some())
}

/// The narrowest speech bubble's rule (`render::mascot`'s `BUBBLE_MIN`): the top rule is at least
/// this many of the tier's divider cells.
const BUBBLE_RULE_MIN: usize = 12;

/// The cell of the list the mascot's speech pointer is drawn in: the sprite's box starts in cell 1
/// and is 14 wide, the bubble one cell right of it, and the pointer in the cell before the bubble.
const POINTER_CELL: usize = 15;

/// Whether `screen` draws the immersive mascot's speech bubble (ADR-0054), in any
/// glyph tier: the tier's speech pointer (`Motion::Pointer`, `◂`, ascii `<`) in cell 15 of a line
/// directly under the bubble's top rule — the tier's divider (`Structure::Divider`, `─`, ascii `_`)
/// from cell 16 on, at least twelve cells (the narrowest bubble). Where
/// `render::mascot::draw_bubble` lays it; a `<` anywhere else (ascii's `<$0.01`) is
/// not a bubble.
#[must_use]
pub fn mascot_speaks(screen: &str) -> bool {
    // Streams adjacent borrowed lines; nothing is collected, repeated or copied.
    let mut above: Option<&str> = None;
    for line in screen.lines() {
        if above.is_some_and(|top| bubble_pair(top, line)) {
            return true;
        }
        above = Some(line);
    }
    false
}

/// Whether `pointer_line` and the `rule_line` directly above it are a bubble's pointer line and top rule in some
/// tier: borrowed suffixes from the character cell, borrowed prefix comparisons.
fn bubble_pair(rule_line: &str, pointer_line: &str) -> bool {
    agentlemancer_ui::GlyphTier::ALL.into_iter().any(|tier| {
        let pointer = tier.motion(agentlemancer_ui::theme::Motion::Pointer);
        let divider = tier.structure(agentlemancer_ui::Structure::Divider);
        from_cell(pointer_line, POINTER_CELL).starts_with(pointer)
            && starts_with_repeated(
                from_cell(rule_line, POINTER_CELL + 1),
                divider,
                BUBBLE_RULE_MIN,
            )
    })
}

/// The part of `line` from character cell `cell` on (empty past its end), borrowed.
fn from_cell(line: &str, cell: usize) -> &str {
    line.char_indices()
        .nth(cell)
        .map_or("", |(at, _)| &line[at..])
}

/// Whether `text` begins with `unit` repeated `times` times, with no allocation.
fn starts_with_repeated(mut text: &str, unit: &str, times: usize) -> bool {
    for _ in 0..times {
        match text.strip_prefix(unit) {
            Some(rest) => text = rest,
            None => return false,
        }
    }
    true
}

/// How many attention rows the sections (`NEEDS YOU`, `WORKING`) draw above the first Crypt
/// header: each is one line (the selected one may grow a second, indented three blanks).
#[must_use]
pub fn section_card_rows(screen: &str) -> usize {
    attention_rows(screen).len()
}

/// More `k` presses than the sidebar has rows above any header a journey selects, so they reach
/// the top row from any selection (at the top edge `k` is ignored).
const PRESSES_TO_TOP: usize = 30;

/// The keys that move the sidebar's selection onto its first Crypt header from any selection or
/// none, given the `screen` it shows: `k` to the top row (with no selection, any press lands on
/// the first selectable row), then one `j` past each attention row the sections draw above the
/// header ([`section_card_rows`]; section headers and the divider are never selected).
#[must_use]
pub fn keys_to_first_crypt_header(screen: &str) -> String {
    let mut keys = "k".repeat(PRESSES_TO_TOP);
    keys.push_str(&"j".repeat(section_card_rows(screen)));
    keys
}

/// The keys that move the sidebar's selection onto the attention row at `index` (0-based, top to
/// bottom over both sections) from any selection or none: `k` to the top row, which is the first
/// attention row whenever a section is drawn, then `index` presses of `j`.
#[must_use]
pub fn keys_to_attention_row(index: usize) -> String {
    let mut keys = "k".repeat(PRESSES_TO_TOP);
    keys.push_str(&"j".repeat(index));
    keys
}

/// One screen line of agentlemancer drawn `cols` wide, split at the list's right edge (`ADR-0037`):
/// when `cols` reveals the detail pane ([`agentlemancer_ui::render::pane_width`], from 105) the
/// list's first [`agentlemancer_ui::render::LIST_CAP`] cells and the rest — the blank separator, then
/// the pane; narrower, where no pane is drawn (the 93–104 columns right of the capped list are
/// blank), the whole line and nothing. Split with the renderer's own cell measure
/// (`agentlemancer_ui::render::split_list_column`): a wide title character is two cells and a combining
/// mark none, exactly as the list was drawn, so no detail text crosses into the column however the
/// titles are spelled (slice-2 review F-4).
fn split_at_list(line: &str, cols: u16) -> (&str, &str) {
    if agentlemancer_ui::render::pane_width(cols).is_some() {
        agentlemancer_ui::render::split_list_column(line, agentlemancer_ui::render::LIST_CAP)
    } else {
        (line, "")
    }
}

/// The list column of agentlemancer's `screen`, drawn `cols` wide: with the pane drawn each line's
/// first [`agentlemancer_ui::render::LIST_CAP`] cells, trailing blanks trimmed — the rows the list
/// draws, without the detail pane to their right (R20). Without the pane the list is drawn
/// alone, so there it is every line whole.
#[must_use]
pub fn list_column(screen: &str, cols: u16) -> String {
    screen
        .lines()
        .map(|line| split_at_list(line, cols).0.trim_end())
        .collect::<Vec<_>>()
        .join("\n")
}

/// What is drawn right of the list in agentlemancer's `screen`, drawn `cols` wide (R20): each
/// line past the list column (split as [`list_column`] splits), read inside the detail box —
/// the detail pane's title first (from its box's top border), then its lines inside the borders,
/// blanks trimmed at both ends, and the footer's tail, which spans the frame. Empty lines where
/// no pane is drawn beside the list.
#[must_use]
pub fn detail_column(screen: &str, cols: u16) -> String {
    screen
        .lines()
        .map(|line| pane_text(split_at_list(line, cols).1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One line right of the list as text (`ADR-0035`): the detail pane is a box, so its
/// top border reads as the title it carries, a line between the side borders as what is inside
/// them, and the bottom border as nothing — blanks trimmed at both ends. A line of no box (the
/// footer's tail) is only trimmed.
fn pane_text(right: &str) -> &str {
    let line = right.trim();
    if let Some(top) = line.strip_prefix('╭') {
        return top.trim_end_matches('╮').trim_end_matches('─').trim();
    }
    if line.starts_with('╰') {
        return "";
    }
    line.strip_prefix('│')
        .map_or(line, |inner| inner.strip_suffix('│').unwrap_or(inner))
        .trim()
}

/// The Finder of agentlemancer's `screen` without the full-screen Finder's detail pane
/// (R6): each line cut at the table's right edge, trailing blanks trimmed. The edge is read off
/// the Finder's own title line — the line starting `find` — whose close button `✕` the renderer
/// draws in the table's last cell (`render::finder_close_column`), so the cut is the table's
/// width at every frame width: the narrow Finder draws its `✕` at the frame's own edge and keeps
/// every cell. Cells are measured as the renderer measures them
/// (`agentlemancer_ui::render::display_cells`). The whole screen when no Finder title line is drawn.
#[must_use]
pub fn finder_table(screen: &str) -> String {
    let edge = screen
        .lines()
        .find(|line| line.starts_with("find"))
        .and_then(|line| {
            line.find('✕')
                .and_then(|byte| line.get(..byte))
                .map(|before| agentlemancer_ui::render::display_cells(before).saturating_add(1))
        });
    let Some(edge) = edge else {
        return screen.to_owned();
    };
    screen
        .lines()
        .map(|line| {
            let mut used: u16 = 0;
            let mut end = line.len();
            for (byte, ch) in line.char_indices() {
                let mut buffer = [0_u8; 4];
                let cells = agentlemancer_ui::render::display_cells(ch.encode_utf8(&mut buffer));
                if used.saturating_add(cells) > edge {
                    end = byte;
                    break;
                }
                used = used.saturating_add(cells);
            }
            line.get(..end).unwrap_or(line).trim_end()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The Finder row of `table` ([`finder_table`]) whose title is `title`, with its line index: a
/// line that starts with the whole title, or with a prefix of it the table cut with its own
/// truncation mark — the drawn prefix immediately followed by `…`. Never a looser substring: a
/// title elsewhere on a line (a query, a banner) is not its row.
#[must_use]
pub fn finder_row<'a>(table: &'a str, title: &str) -> Option<(usize, &'a str)> {
    table.lines().enumerate().find(|(_, line)| {
        if title.is_empty() {
            return false;
        }
        if line.starts_with(title) {
            return true;
        }
        line.find('…').is_some_and(|byte| {
            let prefix = &line[..byte];
            !prefix.is_empty() && prefix.len() < title.len() && title.starts_with(prefix)
        })
    })
}

/// What the detail pane's facts form says about the state of the agent it describes, right of the
/// list column (split as [`list_column`] splits) — three distinct answers, so a pane that could
/// not be read is never mistaken for no pane (slice-2 review F-4, r2 F-4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailState {
    /// No facts form describes an agent: no pane (below 105 columns), the short form (105 to 124,
    /// which labels nothing), a project, a worktree, nothing selected — no `harness` line (an
    /// agent pane's own, `ADR-0035`) is drawn right of the list column.
    NoAgentPane,
    /// The state word of the agent pane's `state` line (`Waiting`, `Busy`, …), its glyph and its
    /// reason left out.
    Reads(String),
    /// An agent pane is drawn (its `harness` line is) but no `state` line could be read.
    Unreadable,
}

impl DetailState {
    /// Whether this answer satisfies a journey's state predicate for the Card: with no agent
    /// pane there is nothing to check (the list column is checked on its own); a state read is
    /// judged by `predicate`; an unreadable agent pane fails **every** predicate, positive or
    /// negative, so a lost check can never pass as a met one.
    #[must_use]
    pub fn admits(&self, predicate: impl FnOnce(&str) -> bool) -> bool {
        match self {
            Self::NoAgentPane => true,
            Self::Reads(state) => predicate(state),
            Self::Unreadable => false,
        }
    }
}

/// The [`DetailState`] of agentlemancer's `screen`, drawn `cols` wide: [`DetailState::NoAgentPane`] in
/// S and M, which draw no detail pane. The plain agent pane's `state` line reads `state`, the
/// state's glyph, its word, then ` · <reason>` when the reason says more (`ADR-0035`);
/// the immersive sheet's state line (ADR-0052) reads the glyph — the Waiting marker in its cell —
/// and the word, beside the portrait, and the sheet is known by its bar's heart (`♥`).
#[must_use]
pub fn detail_state(screen: &str, cols: u16) -> DetailState {
    let details: Vec<&str> = screen
        .lines()
        .map(|line| pane_text(split_at_list(line, cols).1))
        .collect();
    let state = details.iter().find_map(|detail| {
        detail
            .strip_prefix("state ")
            .and_then(|value| value.split_whitespace().nth(1))
            .map(str::to_owned)
    });
    let sheet = details.iter().any(|detail| detail.contains('♥'));
    let sheet_state = || {
        details.iter().find_map(|detail| {
            let words: Vec<&str> = detail.split_whitespace().collect();
            words.windows(2).find_map(|pair| {
                STATES
                    .into_iter()
                    .find(|state| {
                        strip_state_glyph(pair[0], *state) == Some("")
                            && pair[1].trim_end_matches(',') == state_label(*state)
                    })
                    .map(|state| state_label(state).to_owned())
            })
        })
    };
    match state {
        Some(state) => DetailState::Reads(state),
        None if sheet => sheet_state().map_or(DetailState::Unreadable, DetailState::Reads),
        None if details.iter().any(|detail| detail.starts_with("harness ")) => {
            DetailState::Unreadable
        }
        None => DetailState::NoAgentPane,
    }
}

/// A state's canonical label (`ADR-0015`: never translated), as every pane spells it.
const fn state_label(state: CardState) -> &'static str {
    match state {
        CardState::Dead => "Dead",
        CardState::Busy => "Busy",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Unknown => "Unknown",
        CardState::Done => "Done",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AgentResolution, DetailState, GH_NOT_LOGGED_IN, GH_NOT_LOGGED_IN_EXIT, GhStandIn,
        LOGIN_SHELL_RC, Layout, MACOS_WEZTERM_DIR, Marked, NEEDS_YOU, SidebarScreen, WORKING,
        WeztermCrossings, agent_row, agent_rows, attention_index, attention_reason, attention_rows,
        build_env, build_env_with, crypt_tree, detail_column, detail_state, gui_display_env,
        is_crypt_header, keys_to_first_crypt_header, list_column, opencode_stub_source,
        parse_gh_argv_log, parse_pane, parse_pane_shape, quiet_count, quiet_row, quiet_rows,
        resolve_detacher, row_state, section_row, section_rows, tree_row, tree_rows,
        wezterm_candidates, worktree_armed, worktree_arrow, worktree_label, worktree_row,
        write_fixtures, write_login_shell_rc,
    };
    use agentlemancer_core::domain::CardState;
    use std::path::{Path, PathBuf};

    fn reads(state: &str) -> DetailState {
        DetailState::Reads(state.to_owned())
    }

    /// A GUI client's environment is the harness's sealed one plus the display connection and a private runtime
    /// directory: run through a recording child (`env`), HOME, the XDG roots, `PI_CODING_AGENT_DIR` and the mux socket
    /// are the harness's own — the operator's runtime directory, bus and agent root never reach it — while the Wayland
    /// socket arrives as an absolute path into the operator's runtime directory, and nothing else of it does.
    #[test]
    fn a_gui_clients_environment_keeps_the_harness_roots_and_only_the_display_connection() {
        let root = match tempfile::TempDir::new() {
            Ok(root) => root,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let layout = Layout::new(root.path());
        if let Err(error) = layout.create() {
            panic!("the layout must be creatable, got {error:?}");
        }
        let sealed = build_env(
            &layout,
            &PathBuf::from("/nowhere/wezterm"),
            AgentResolution::OnPath,
        );
        let private_runtime = root.path().join("gui-runtime");
        let operator = |name: &str| -> Option<std::ffi::OsString> {
            match name {
                "XDG_RUNTIME_DIR" => Some("/run/user/1000".into()),
                "WAYLAND_DISPLAY" => Some("wayland-1".into()),
                "DISPLAY" => Some(":7".into()),
                _ => None,
            }
        };
        let mut command = std::process::Command::new("/usr/bin/env");
        super::apply_env(&mut command, &sealed);
        for (name, value) in gui_display_env(operator, &private_runtime) {
            command.env(name, value);
        }
        let output = match command.output() {
            Ok(output) => output,
            Err(error) => panic!("`env` must run, got {error:?}"),
        };
        let seen: std::collections::BTreeMap<String, String> =
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter_map(|line| line.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect();
        let own = |key: &str| {
            sealed
                .get(key)
                .map(|value| value.to_string_lossy().into_owned())
        };
        for key in [
            "HOME",
            "XDG_DATA_HOME",
            "XDG_CONFIG_HOME",
            "PI_CODING_AGENT_DIR",
            "WEZTERM_UNIX_SOCKET",
            "AGENTLEMANCER_DATA_DIR",
        ] {
            assert_eq!(
                seen.get(key).cloned(),
                own(key),
                "{key} stays the harness's own in a GUI client"
            );
        }
        assert_eq!(
            seen.get("XDG_RUNTIME_DIR").map(String::as_str),
            private_runtime.to_str(),
            "the runtime directory is the harness's private one, never the operator's"
        );
        assert_eq!(
            seen.get("WAYLAND_DISPLAY").map(String::as_str),
            Some("/run/user/1000/wayland-1"),
            "the Wayland connection is the operator's socket by absolute path"
        );
        assert_eq!(seen.get("DISPLAY").map(String::as_str), Some(":7"));
        assert!(
            !seen
                .values()
                .any(|value| value.starts_with("/run/user/1000") && !value.ends_with("wayland-1")),
            "no other value reaches the operator's runtime directory: {seen:?}"
        );
        // An unset or empty display adds nothing, and a relative one without a runtime directory cannot be joined.
        let none = |_: &str| -> Option<std::ffi::OsString> { None };
        assert_eq!(
            gui_display_env(none, &private_runtime),
            [("XDG_RUNTIME_DIR", private_runtime.as_os_str().to_owned())]
        );
    }

    #[test]
    fn the_list_column_drops_the_detail_pane_and_detail_state_reads_only_the_pane() {
        // A frame with the detail pane as `wezterm cli get-text` returns it, 140 columns: the
        // list's 92 cells, the separator, then the detail pane's box. Frames with no pane have
        // none at all.
        // EDITED (Arc 17 slice 6): the pane is a box, titled on its top border; its
        // `state` line is aligned (`state`, the glyph, the word, the reason).
        // EDITED (Arc 18 slice 2, ADR-0037 "No L"): the list is capped at 92, the pane drawn from
        // 105 columns — was 80 cells at 120, and "M" at 119.
        let row = |list: &str, detail: &str| format!("{list:<92} {detail}");
        let l = [
            row("  ▾ proj❯ ◐1", "╭ fix the parser ─────────────────────╮"),
            row("WORKING 1", "│status                               │"),
            row(
                " ◐ fix the parser",
                "│  state       ◆ Waiting · permission │",
            ),
            row("", "│  harness     claude-code            │"),
            row("", "╰─────────────────────────────────────╯"),
        ]
        .join("\n");
        assert_eq!(
            list_column(&l, 140),
            "  ▾ proj❯ ◐1\nWORKING 1\n ◐ fix the parser\n\n"
        );
        assert_eq!(
            detail_column(&l, 140),
            "fix the parser\nstatus\nstate       ◆ Waiting · permission\nharness     claude-code\n"
        );
        assert_eq!(detail_state(&l, 140), reads("Waiting"));
        // The same text drawn without a pane (104 columns: the capped list, blank to its right)
        // is one list, every line whole.
        let whole: Vec<&str> = l.lines().map(str::trim_end).collect();
        assert_eq!(list_column(&l, 104), whole.join("\n"));
        assert_eq!(detail_state(&l, 104), DetailState::NoAgentPane);
        let sidebar = "▾ proj❯ ◐1\n ◐ fix the parser\n   ⌂ main · cc · state: Busy";
        assert_eq!(list_column(sidebar, 40), sidebar);
        assert_eq!(
            detail_state(sidebar, 40),
            DetailState::NoAgentPane,
            "no pane, no detail state"
        );
    }

    /// An M list as the row grammar draws it (`ADR-0035`, `ADR-0037`): the count line,
    /// the two sections, the selected row's grown second line, the divider, then the tree with
    /// every agent's row under its worktree. EDITED (Arc 18 slice 4, R3, R4): the header
    /// opens with its arrow in column 0 and no `> `, a worktree row with its arrow in column 1
    /// (none on `ψ empty`, which holds nothing), an agent row with its glyph in column 5 — the
    /// Lineage head `idle helper` with its arrow in column 3 — and a folded ancestor with its
    /// prefix in column 5.
    const GRAMMAR: &str = "◆1 ✓1\n\
        NEEDS YOU 2\n \
        ◆ answer the prompt          proj     cc  question   4s\n   \
        answer the prompt in full\n \
        ✓ ship the notes             proj     cc  Done       9s\n\
        WORKING 1\n \
        ◐ refactor the parser        proj     cc  Busy       2m\n\
        ────────────────────────────────────────\n\
        ▾ proj❯ ◆1 ✓1 ◐1\n \
        ▾ ⌂ main\n     \
        ✓ ship the notes  cc  Done       9s\n   \
        ▾ ● idle helper     5m\n       \
        └ folded ancestor\n \
        ▾ ψ feat\n     \
        ◆ answer the prompt  cc  question   4s\n     \
        ◐ refactor the parser  cc  Busy   2m\n     \
        ○ dead one        3h\n   \
        ψ empty\n \
        ▸ ψ folded                      ◆◐";

    /// A sidebar of one Busy agent: its WORKING attention row and its row under its worktree, the
    /// glyph `glyph`. EDITED (Arc 20 slice 5, ADR-0052, I23, I24): no marker cell; the immersive M
    /// rows draw the bar and the gold where plain draws the project and the harness.
    fn busy_screen(glyph: &str, immersive: bool) -> String {
        let (working, attention_blocks, tree_blocks) = if immersive {
            (" WORKING · 1", "♥ ?            $?", "♥ ?            $?")
        } else {
            ("WORKING 1", "proj     cc", "cc")
        };
        format!(
            "{working}\n \
             {glyph} refactor the parser        {attention_blocks}  Busy       2m\n\
             ────────────────────────────────────────\n\
             ▾ proj❯ ◐1\n \
             ▾ ⌂ main\n     \
             {glyph} refactor the parser  {tree_blocks}  Busy   2m"
        )
    }

    #[test]
    fn an_immersive_waiting_row_reads_by_its_marker_and_its_reason_follows_the_gold() {
        // ADR-0052, I23: the immersive Waiting row draws `!` in its glyph's cell; I24: its M row
        // draws the bar and the gold, and the reason follows the gold.
        let screen = " NEEDS YOU · 1\n \
                      ! answer the prompt   ♥▰▰▰▰▱ 61%*    ~$4.12     question     4s\n\
                      ────────────────────────────────────────\n\
                      ▾ proj❯ ◆1\n \
                      ▾ ψ feat\n     \
                      ! answer the prompt  ♥ ?            $?         question   4s";
        let row = section_row(screen, NEEDS_YOU, CardState::Waiting, "answer")
            .unwrap_or_else(|| panic!("the Waiting attention row by its marker"));
        assert_eq!(row_state(row), Some(CardState::Waiting));
        assert_eq!(attention_reason(row), Some("question"));
        assert!(tree_row(screen, CardState::Waiting, "answer").is_some());
        assert_eq!(
            attention_reason("  ◆ answer the prompt   proj     cc  permission   4s"),
            Some("permission"),
            "plain's harness column"
        );
    }

    #[test]
    fn detail_state_reads_the_immersive_sheets_state_line_beside_its_portrait() {
        let row = |list: &str, detail: &str| format!("{list:<92} {detail}");
        let screen = [
            row(" NEEDS YOU · 1", "╭ answer the prompt ──────────╮"),
            row("", "│ ▄██▄ ▀▀  claude-code · the Scribe │"),
            row("", "│ █▀▀█ ▄▄  ! Waiting · question · 4s ago │"),
            row("", "│   HP    ♥▰▰▰▰▱▱▱▱▱▱ 61%* │"),
            row("", "╰──────────────────────────────╯"),
        ]
        .join("\n");
        assert_eq!(
            detail_state(&screen, 140),
            DetailState::Reads("Waiting".to_owned())
        );
        let unreadable = [
            row("", "╭ answer the prompt ──────────╮"),
            row("", "│   HP    ♥ ? │"),
            row("", "╰──────────────────────────────╯"),
        ]
        .join("\n");
        assert_eq!(detail_state(&unreadable, 140), DetailState::Unreadable);
    }

    #[test]
    fn a_busy_row_reads_busy_on_every_frame_of_its_turning_glyph_and_no_other_glyph_does() {
        // ADR-0041 / `[list] animation`: the Busy glyph turns, and a row is read off whichever
        // frame the sidebar was drawn on (J39 sampled it at an arbitrary one).
        let tier = agentlemancer_ui::GlyphTier::Unicode;
        for immersive in [false, true] {
            for frame in tier.busy_frames() {
                let screen = busy_screen(frame, immersive);
                let mode = format!("immersive {immersive}, frame {frame}");
                let working = section_row(&screen, WORKING, CardState::Busy, "");
                assert_eq!(working.and_then(row_state), Some(CardState::Busy), "{mode}");
                assert!(
                    agent_row(&screen, CardState::Busy, "refactor").is_some(),
                    "{mode}"
                );
                let tree = tree_row(&screen, CardState::Busy, "refactor");
                assert_eq!(tree.and_then(row_state), Some(CardState::Busy), "{mode}");
            }
            for state in [
                CardState::Dead,
                CardState::Waiting,
                CardState::Idle,
                CardState::Unknown,
                CardState::Done,
            ] {
                let screen = busy_screen(tier.state(state), immersive);
                let mode = format!("immersive {immersive}, {state:?}'s glyph");
                assert!(agent_row(&screen, CardState::Busy, "").is_none(), "{mode}");
                assert!(tree_row(&screen, CardState::Busy, "").is_none(), "{mode}");
                let rows: Vec<&str> = attention_rows(&screen)
                    .into_iter()
                    .chain(tree_rows(&screen))
                    .collect();
                assert_eq!(rows.len(), 2, "{mode}");
                assert!(
                    rows.iter().all(|row| row_state(row) == Some(state)),
                    "{mode}"
                );
            }
        }
    }

    #[test]
    fn the_row_readers_follow_the_one_row_grammar() {
        assert_eq!(
            attention_rows(GRAMMAR)
                .iter()
                .map(|row| row_state(row))
                .collect::<Vec<_>>(),
            [
                Some(CardState::Waiting),
                Some(CardState::Done),
                Some(CardState::Busy)
            ],
            "every attention row's first line, never the grown second line"
        );
        assert_eq!(section_rows(GRAMMAR, NEEDS_YOU).len(), 2);
        assert_eq!(section_rows(GRAMMAR, WORKING).len(), 1);
        assert!(section_row(GRAMMAR, NEEDS_YOU, CardState::Done, "ship the notes").is_some());
        assert!(section_row(GRAMMAR, WORKING, CardState::Done, "ship the notes").is_none());
        assert!(section_row(GRAMMAR, NEEDS_YOU, CardState::Busy, "ship the notes").is_none());
        assert_eq!(
            tree_rows(GRAMMAR).len(),
            5,
            "every agent's row under its worktree, never a worktree row or a fold"
        );
        assert!(tree_row(GRAMMAR, CardState::Waiting, "answer the prompt").is_some());
        assert!(
            tree_row(GRAMMAR, CardState::Idle, "idle helper").is_some(),
            "read past its Lineage arrow"
        );
        assert!(is_crypt_header(GRAMMAR.lines().nth(8).unwrap_or_default()));
        assert_eq!(
            ["⌂ main", "ψ feat", "ψ empty", "ψ folded"]
                .map(|label| worktree_row(GRAMMAR, label).and_then(worktree_arrow)),
            [Some("▾"), Some("▾"), None, Some("▸")],
            "each worktree row's arrow, none on the one with nothing under it"
        );
        assert!(
            worktree_row(GRAMMAR, "ψ fea").is_none(),
            "the label exactly"
        );
        assert_eq!(
            quiet_rows(GRAMMAR).len(),
            2,
            "the Idle and the Dead agent's"
        );
        assert!(quiet_row(GRAMMAR, CardState::Idle, "idle helper").is_some());
        assert!(quiet_row(GRAMMAR, CardState::Dead, "idle helper").is_none());
        assert!(quiet_row(GRAMMAR, CardState::Done, "ship the notes").is_none());
        assert_eq!(quiet_count(GRAMMAR, CardState::Dead), 1);
        assert!(crypt_tree(GRAMMAR).contains("ship the notes"));
        assert_eq!(
            keys_to_first_crypt_header(GRAMMAR),
            format!("{}jjj", "k".repeat(30))
        );
        assert_eq!(attention_index(GRAMMAR, "refactor"), Some(2));
        assert!(agent_row(GRAMMAR, CardState::Busy, "refactor the parser").is_some());
        assert!(agent_row(GRAMMAR, CardState::Dead, "dead one").is_some());
        assert!(agent_row(GRAMMAR, CardState::Done, "dead one").is_none());
        assert_eq!(agent_rows(GRAMMAR).len(), 5, "each agent once");
        let hidden: String = GRAMMAR
            .lines()
            .skip_while(|line| !is_crypt_header(line))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            agent_rows(&hidden).len(),
            5,
            "with the sections hidden, each agent once, by its row under its worktree"
        );
        let reasons: Vec<Option<&str>> = attention_rows(GRAMMAR)
            .into_iter()
            .map(attention_reason)
            .collect();
        assert_eq!(reasons, [Some("question"), Some("Done"), Some("Busy")]);
    }

    /// D-5: a Crypt header is found in every glyph tier — the ascii tier draws its fold as `v`
    /// and `>` — with the arrows read from the glyph table, and `keys_to_first_crypt_header`
    /// counts to it. A line that only begins with the letter or the bracket is not one.
    #[test]
    fn a_crypt_header_is_found_in_every_glyph_tier() {
        for tier in agentlemancer_ui::GlyphTier::ALL {
            for arrow in crate::fold_arrows_in(tier) {
                let header = format!(
                    "{arrow} proj{} ◐1",
                    tier.structure(agentlemancer_ui::Structure::CryptTagEdge)
                );
                assert!(is_crypt_header(&header), "{tier:?}: {header:?}");
                let top = "2 Sessions\nWORKING 1\n ◐ fix the parser\n";
                let screen = format!("{top}{header}\n   work");
                let unicode = format!("{top}▾ proj❯ ◐1\n   work");
                assert_eq!(
                    keys_to_first_crypt_header(&screen),
                    keys_to_first_crypt_header(&unicode),
                    "{tier:?}: the presses count to the header above"
                );
                assert!(keys_to_first_crypt_header(&screen).ends_with('j'));
                assert_eq!(crypt_tree(&screen).lines().next(), Some(header.as_str()));
            }
        }
        for line in ["value", "vv x", ">x", "▾x", " v x", "WORKING 1"] {
            assert!(!is_crypt_header(line), "{line:?}");
        }
    }

    /// D-5, the class: the tree readers take every glyph the tier draws from the glyph table, so the motion run's
    /// ASCII look reads its rows as the Unicode look reads its own — the worktree row (`@ proj`, `y feat`) is a
    /// worktree and never a Card, the Lineage head's closed arrow (`>`) leaves its row an agent row, the selection's
    /// glow edge (`|`) and the armed marks (`&`, `$`) are first cells.
    #[test]
    fn the_tree_readers_read_an_ascii_tier_screen_as_they_read_a_unicode_one() {
        let ascii = "v proj:\n\
                     |v @ proj\n\
                     \x20    . first one\n\
                     \x20  > . second one\n\
                     \x20  v . open head\n\
                     \x20v y feat\n\
                     $> y folded\n\
                     &    * busy one";
        let unicode = "▾ proj❯\n\
                       ▌▾ ⌂ proj\n\
                       \x20    ○ first one\n\
                       \x20  ▸ ○ second one\n\
                       \x20  ▾ ○ open head\n\
                       \x20▾ ψ feat\n\
                       ⇨▸ ψ folded\n\
                       ➤    ◐ busy one";
        for (name, screen) in [("ascii", ascii), ("unicode", unicode)] {
            assert_eq!(
                tree_rows(screen).len(),
                4,
                "{name}: four agent rows\n{screen}"
            );
            assert_eq!(
                screen
                    .lines()
                    .filter(|line| worktree_label(line).is_some())
                    .count(),
                3,
                "{name}: three worktree rows"
            );
            assert!(
                worktree_armed(screen.lines().nth(6).unwrap_or_default()),
                "{name}"
            );
            assert!(
                !worktree_armed(screen.lines().nth(5).unwrap_or_default()),
                "{name}"
            );
            assert!(
                worktree_arrow(screen.lines().nth(1).unwrap_or_default()).is_some(),
                "{name}: the open worktree's arrow"
            );
        }
        // The worktree row is a worktree where the selection (the glow's edge) sits, in either tier.
        for line in ["|v @ proj", "▌▾ ⌂ proj"] {
            assert!(worktree_label(line).is_some(), "{line:?}");
        }
        // Not a worktree: an agent row whose title starts like a label's glyph.
        for line in ["     . y not a worktree", "     ○ ψ not either"] {
            assert!(worktree_label(line).is_none(), "{line:?}");
        }
    }

    #[test]
    fn the_row_readers_read_an_armed_row_through_its_mark() {
        // Arc 17 follow-up: the armed agent's row opens with the armed mark where every other
        // agent row has a blank — an attention row and a quiet row alike are still found.
        // EDITED (Arc 18 slice 4, R3, R4): the header and worktree row in their new lead,
        // the agent row's glyph in column 5.
        let armed = "NEEDS YOU 1\n\
                     ➤✓ ship the notes                cc  Done      3m\n\
                     ▾ proj❯\n\
                     \x20▾ ⌂ main\n\
                     ➤    ● idle helper                 cc        1h";
        assert_eq!(attention_rows(armed).len(), 1);
        assert!(section_row(armed, NEEDS_YOU, CardState::Done, "ship the notes").is_some());
        assert_eq!(attention_index(armed, "ship"), Some(0));
        assert_eq!(row_state(attention_rows(armed)[0]), Some(CardState::Done));
        assert!(quiet_row(armed, CardState::Idle, "idle helper").is_some());
        assert_eq!(quiet_count(armed, CardState::Idle), 1);
        assert_eq!(agent_rows(armed).len(), 2);
    }

    #[test]
    fn the_sidebar_screen_reads_the_selection_off_the_tint_and_its_row_kind_off_the_text() {
        // Arc 18, R3: a header's, a worktree row's and an agent row's selection is the
        // `surface.selection` (focused) or `surface.selection_idle` (unfocused) background alone;
        // `WezTerm` re-emits truecolor in the colon form, and a sequence may set the foreground
        // first. A folded ancestor's selection is still its `> ` prefix.
        let plain = "◆1\n▾ proj❯ ◆1\n ▾ ⌂ main\n     ◆ ask me  4s\n     > └ older";
        let escaped = |styles: [&str; 4]| {
            format!(
                "\u{1b}[0m◆1\r\n{}▾ proj❯ ◆1\u{1b}(B\u{1b}[0m\r\n{} ▾ ⌂ main\u{1b}[49m\r\n{}     ◆ \
                 ask me  4s\u{1b}(B\u{1b}[0m\r\n{}     \u{1b}]8;;x\u{1b}\\> └ older\u{1b}[0m",
                styles[0], styles[1], styles[2], styles[3]
            )
        };
        let read = |styles| SidebarScreen::read(plain.to_owned(), &escaped(styles));
        let worktree = read(["", "\u{1b}[48:2::23:29:39m", "", ""]);
        assert_eq!(
            worktree.as_ref().map(SidebarScreen::marked),
            Some(Marked::Worktree)
        );
        assert!(
            worktree
                .as_ref()
                .is_some_and(|s| s.worktree_selected("⌂ main"))
        );
        assert!(
            !worktree
                .as_ref()
                .is_some_and(|s| s.worktree_selected("⌂ mai"))
        );
        assert_eq!(
            read(["\u{1b}[38;2;1;2;3;48;2;23;29;39m", "", "", ""]).map(|s| s.marked()),
            Some(Marked::CryptHeader),
            "the semicolon form, after a foreground"
        );
        let agent = read(["", "", "\u{1b}[48:2:18:22:28m", ""]);
        assert_eq!(
            agent.as_ref().map(SidebarScreen::marked),
            Some(Marked::Card),
            "the unfocused tint"
        );
        assert_eq!(
            agent
                .as_ref()
                .and_then(|s| s.selected_line().map(|(at, _)| at)),
            Some(3)
        );
        assert!(
            !agent
                .as_ref()
                .is_some_and(SidebarScreen::attention_selected),
            "an agent row under a header is no attention row"
        );
        let ancestor = read(["", "", "", "\u{1b}[48;2;46;30;10m"]);
        assert_eq!(
            ancestor
                .as_ref()
                .and_then(|s| s.selected_line().map(|(at, _)| at)),
            Some(4),
            "the armed tint is no selection; the folded ancestor's `> ` is"
        );
        assert!(
            SidebarScreen::read(
                plain.replace("ask me", "ask us"),
                &escaped(["", "", "", ""])
            )
            .is_none(),
            "two reads of different frames are refused"
        );
        let attention = SidebarScreen::read(
            "NEEDS YOU 1\n ◆ ask me  4s\n▾ proj❯".to_owned(),
            "NEEDS YOU 1\r\n\u{1b}[48:2::23:29:39m ◆ ask me  4s\u{1b}[0m\r\n▾ proj❯",
        );
        assert!(attention.is_some_and(|s| s.attention_selected() && s.marked() == Marked::Card));
    }

    /// A list column exactly 92 cells wide — the capped list beside the pane — spelled with
    /// `glyph` (as many as fit, then blanks), measured by the renderer.
    fn ninety_two_cells_of(glyph: &str) -> String {
        let cells = agentlemancer_ui::render::display_cells(glyph);
        assert!(cells > 0, "{glyph:?} takes cells");
        let count = 92 / cells;
        let list = format!(
            "{}{}",
            glyph.repeat(usize::from(count)),
            " ".repeat(usize::from(92 - count * cells))
        );
        assert_eq!(
            agentlemancer_ui::render::display_cells(&list),
            92,
            "{glyph:?}"
        );
        list
    }

    #[test]
    fn the_list_column_is_split_at_the_list_cap_for_wide_and_combining_titles() {
        // F-4 (slice-2 review) and r2 F-3: with the pane drawn (140 columns), a list exactly 92
        // rendered cells wide, spelled with double-width characters, combining marks, a
        // variation-selector emoji, a ZWJ family, a flag, a keycap and a skin-tone modifier, then
        // the separator and an agent's detail pane. The list keeps every list character and
        // nothing of the pane; the pane's known state is read, never lost.
        // EDITED (Arc 17 slice 6): the pane is a box, titled on its top border, its
        // `state` line aligned.
        // EDITED (Arc 18 slice 2, ADR-0037 "No L"; was `..._split_at_ls_list_width_...` at 120
        // columns with an 80-cell list): the split is at the list's cap, 92 cells.
        let mut lists = vec![
            format!("{}{}", "界".repeat(8), " ".repeat(76)),
            format!("{}{}", "界".repeat(20), " ".repeat(52)),
            "界".repeat(46),
            "e\u{301}".repeat(92),
        ];
        for glyph in [
            "\u{2764}\u{FE0F}",
            "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
            "\u{1F1E9}\u{1F1EA}",
            "1\u{FE0F}\u{20E3}",
            "\u{1F44D}\u{1F3FD}",
        ] {
            lists.push(ninety_two_cells_of(glyph));
        }
        for list in lists {
            let screen = format!("{list} ╭ fix it ────────╮\n{list} │  state       ◆ Waiting │");
            assert_eq!(
                list_column(&screen, 140),
                format!("{}\n{}", list.trim_end(), list.trim_end()),
                "{list:?}"
            );
            assert!(
                !list_column(&screen, 140).contains("fix it")
                    && !list_column(&screen, 140).contains("state"),
                "{list:?}"
            );
            assert_eq!(detail_state(&screen, 140), reads("Waiting"), "{list:?}");
        }
    }

    #[test]
    fn an_unreadable_agent_pane_fails_positive_and_negative_state_predicates() {
        // r2 F-4: an agent pane is drawn (its harness line) but its state line is not read. The
        // journeys' negative predicates (`!= "Dead"`, `!= "Unknown"`) and positive ones must all
        // fail on it; only a screen with no agent pane waives the check.
        // EDITED (Arc 17 slice 6): an agent pane is told by its `harness` line (the
        // `title:` fact moved to `I`), inside the pane's box.
        // EDITED (Arc 18 slice 2): the list is 92 cells beside a pane drawn at 140 columns (was
        // 80 at 120).
        let wide = "界".repeat(46);
        let lost = format!("{wide} │  harness     claude-code │");
        let state = detail_state(&lost, 140);
        assert_eq!(state, DetailState::Unreadable);
        assert!(!state.admits(|state| state != "Dead"));
        assert!(!state.admits(|state| state != "Unknown"));
        assert!(!state.admits(|state| state == "Idle"));
        let project = format!("{wide} │  path        /w/agentlemancer │");
        assert!(detail_state(&project, 140).admits(|state| state != "Dead"));
        let dead = format!("{wide} │  harness     claude-code │\n{wide} │  state       ○ Dead │");
        assert!(!detail_state(&dead, 140).admits(|state| state != "Dead"));
    }

    #[test]
    fn the_login_shell_only_mode_really_does_hide_the_stubs_from_every_child() {
        // `j8` is worthless if this ever silently degrades to `OnPath`: the journey would then
        // pass whether or not agentlemancer spawns through a login shell. Pinned here, hermetically —
        // the stub directory must be absent from the env's `PATH` and present in the rc file, and
        // that rc file must be `.zshrc`, the one only an *interactive* login shell reads.
        let root = match tempfile::TempDir::new() {
            Ok(root) => root,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let layout = Layout::new(root.path());
        if let Err(error) = layout.create() {
            panic!("the layout must be creatable, got {error:?}");
        }
        let wezterm_dir = PathBuf::from("/nowhere/wezterm");

        let hidden = build_env(&layout, &wezterm_dir, AgentResolution::LoginShellOnly);
        let path = hidden
            .get("PATH")
            .map(|value| value.to_string_lossy().into_owned());
        let stub_dir = layout.stub_dir().display().to_string();
        match &path {
            Some(path) => assert!(
                !path.contains(&stub_dir),
                "the stub directory must be on no child's PATH: {path}"
            ),
            None => panic!("every child gets a PATH"),
        }

        let on_path = build_env(&layout, &wezterm_dir, AgentResolution::OnPath);
        match on_path
            .get("PATH")
            .map(|value| value.to_string_lossy().into_owned())
        {
            Some(path) => assert!(
                path.contains(&stub_dir),
                "every other journey still finds the stubs on PATH: {path}"
            ),
            None => panic!("every child gets a PATH"),
        }

        if let Err(error) = write_login_shell_rc(&layout, AgentResolution::LoginShellOnly) {
            panic!("the rc file must be writable, got {error:?}");
        }
        let rc = layout.home().join(LOGIN_SHELL_RC);
        assert_eq!(rc.file_name(), Some(std::ffi::OsStr::new(".zshrc")));
        match std::fs::read_to_string(&rc) {
            Ok(contents) => assert!(contents.contains(&stub_dir), "{contents}"),
            Err(error) => panic!("reading {} must succeed, got {error:?}", rc.display()),
        }
    }

    #[test]
    fn the_bundle_is_searched_last_and_never_shadows_a_wezterm_the_user_chose() {
        // The order matters on macOS, where a developer may well have a newer `wezterm` on
        // `PATH` than the one inside `/Applications`. Pinned here because the only other place
        // it is stated is a doc comment, and a doc comment does not fail a build.
        let candidates = wezterm_candidates();

        assert_eq!(
            candidates.last().map(PathBuf::as_path),
            Some(Path::new(MACOS_WEZTERM_DIR)),
            "the application bundle is the fallback, not the first guess"
        );
        assert!(
            !candidates.iter().any(|dir| dir.as_os_str().is_empty()),
            "an empty PATH entry means the current directory to POSIX and is never searched: \
             {candidates:?}"
        );
    }

    #[test]
    fn a_pane_is_read_as_the_fields_the_journeys_assert_on() {
        let value = match serde_json::from_str(
            r#"{"window_id":0,"tab_id":3,"pane_id":7,"left_col":50,"top_row":0,
                "is_active":true,"title":"claude","tty_name":"/dev/ttys019"}"#,
        ) {
            Ok(value) => value,
            Err(error) => panic!("the fixture must be JSON, got {error}"),
        };

        let pane = match parse_pane(&value) {
            Ok(pane) => pane,
            Err(error) => panic!("a well-formed pane must parse, got {error:#}"),
        };

        assert_eq!(pane.pane_id, 7);
        assert_eq!(pane.tab_id, 3, "what Call changes");
        assert_eq!(
            pane.left_col, 50,
            "what `at the right edge` is checked with"
        );
        assert!(pane.is_active, "what Jump changes");
    }

    #[test]
    fn a_pane_missing_a_field_a_journey_asserts_on_is_refused_rather_than_defaulted() {
        // A default would make an assertion pass against a `wezterm cli list` that stopped
        // reporting the field — the shape of drift this suite exists to catch.
        let value = match serde_json::from_str(r#"{"pane_id":7,"tab_id":3}"#) {
            Ok(value) => value,
            Err(error) => panic!("the fixture must be JSON, got {error}"),
        };

        match parse_pane(&value) {
            Ok(pane) => panic!("a pane with no geometry must be refused, got {pane:?}"),
            Err(error) => assert!(format!("{error}").contains("window_id"), "{error}"),
        }
    }

    #[test]
    fn a_pane_shape_reads_width_and_zoom_and_refuses_either_missing() {
        // J27/J28 assert on these two fields: a listing that stopped reporting one must fail
        // the journey, never read as 0 columns or "not zoomed".
        let parse = |json: &str| {
            let value: serde_json::Value = match serde_json::from_str(json) {
                Ok(value) => value,
                Err(error) => panic!("the fixture must be JSON, got {error}"),
            };
            parse_pane_shape(&value)
        };
        match parse(r#"{"pane_id":7,"tab_id":3,"size":{"cols":80,"rows":50},"is_zoomed":true}"#) {
            Ok(shape) => {
                assert_eq!((shape.pane_id, shape.tab_id, shape.cols), (7, 3, 80));
                assert!(shape.is_zoomed);
            }
            Err(error) => panic!("a whole pane must parse, got {error:#}"),
        }
        for (json, field) in [
            (r#"{"pane_id":7,"tab_id":3,"is_zoomed":false}"#, "size.cols"),
            (
                r#"{"pane_id":7,"tab_id":3,"size":{"cols":80,"rows":50}}"#,
                "is_zoomed",
            ),
        ] {
            match parse(json) {
                Ok(shape) => panic!("a pane without {field} must be refused, got {shape:?}"),
                Err(error) => assert!(format!("{error}").contains(field), "{error}"),
            }
        }
    }

    #[test]
    fn the_detail_column_is_what_is_drawn_right_of_the_capped_list() {
        // EDITED (Arc 18 slice 2, ADR-0037 "No L"; was `the_detail_column_is_what_l_draws_right_
        // of_the_list`, an 80-cell list at 120): the list's 92 cells beside a pane at 140.
        let row = format!("{:<92}   project proj", "> ▾ proj❯ ◆1");
        let screen = format!("{row}\n{}\n", "x".repeat(12));
        assert_eq!(detail_column(&screen, 140), "project proj\n");
        assert_eq!(list_column(&screen, 140), "> ▾ proj❯ ◆1\nxxxxxxxxxxxx");
    }

    #[test]
    fn the_recording_wezterm_logs_each_crossings_class_and_pane_then_runs_the_real_one() {
        // J27 and J30 count ticks and preview reads with this: the class must be the e2e shim's
        // own, the pane the one `--pane-id` named, and the real binary must still run.
        let crossings = match WeztermCrossings::install(Path::new("/bin/echo")) {
            Ok(crossings) => crossings,
            Err(error) => panic!("the recorder must install, got {error:#}"),
        };
        let program = crossings.bin_dir().join("wezterm");
        let run = |args: &[&str]| match std::process::Command::new(&program)
            .args(args)
            .env_clear()
            .output()
        {
            Ok(output) => String::from_utf8_lossy(&output.stdout).into_owned(),
            Err(error) => panic!("the recorder must run, got {error}"),
        };
        let echoed = run(&[
            "cli",
            "--no-auto-start",
            "get-text",
            "--pane-id",
            "4",
            "--start-line",
            "0",
        ]);
        assert_eq!(
            echoed,
            "cli --no-auto-start get-text --pane-id 4 --start-line 0\n"
        );
        run(&["cli", "--no-auto-start", "get-text", "--pane-id", "5"]);
        run(&["cli", "--no-auto-start", "list", "--format", "json"]);
        let seen: Vec<(String, Option<u64>)> = match crossings.all() {
            Ok(all) => all
                .into_iter()
                .map(|crossing| (crossing.class, crossing.pane))
                .collect(),
            Err(error) => panic!("the log must parse, got {error:#}"),
        };
        assert_eq!(
            seen,
            vec![
                ("preview".to_owned(), Some(4)),
                ("screen".to_owned(), Some(5)),
                ("wezterm_list".to_owned(), None),
            ]
        );
    }

    #[test]
    fn resolving_the_detacher_never_panics_and_is_stable() {
        // Which answer is correct depends on what this machine has installed — the point
        // pinned here is the part that must hold everywhere: it returns, and asking twice
        // agrees with itself (`opencode_stub_source` calls it exactly once, at fixture-generation
        // time, and bakes the answer into the generated script).
        assert_eq!(resolve_detacher(), resolve_detacher());
    }

    #[test]
    fn the_opencode_stub_source_carries_the_detacher_verbatim_and_forwards_the_real_pane() {
        let script = opencode_stub_source(
            Path::new("/tmp/interp"),
            Path::new("/tmp/agentlemancer"),
            Some("/usr/bin/setsid"),
        );

        assert!(
            script.contains("/usr/bin/setsid \"$agentlemancer\" hook opencode"),
            "the resolved detacher must sit directly ahead of the real `agentlemancer hook opencode` \
             invocation: {script}"
        );
        assert!(
            script.contains(r#""pane":"%s"}'"#),
            "the payload must carry a pane field, forwarded from this process's own \
             $WEZTERM_PANE: {script}"
        );
        assert!(
            script.contains("${WEZTERM_PANE:-}"),
            "the pane is read out of *this* process's own environment, exactly like the real \
             plugin: {script}"
        );
        assert!(
            script.contains("--session") && script.contains("session=\"$1\""),
            "the stub must parse its own --session flag so a dispatched hook names the right \
             Session: {script}"
        );
        assert!(
            !script.contains("--no-auto-start"),
            "this is the opencode stub's own shell script, not a wezterm cli invocation: {script}"
        );
    }

    #[test]
    fn the_opencode_stub_source_reports_the_absence_rather_than_silently_dropping_a_hook() {
        let script = opencode_stub_source(
            Path::new("/tmp/interp"),
            Path::new("/tmp/agentlemancer"),
            None,
        );

        assert!(
            script.contains("no detacher available"),
            "with nothing to detach through, the stub must say so rather than doing nothing \
             silently: {script}"
        );
        assert!(
            !script.contains("\"$agentlemancer\" hook opencode"),
            "with no detacher, the stub must never actually invoke the real reporter: {script}"
        );
    }

    /// A temp dir whose path holds a space and a single quote, so the stand-in's baked-in path
    /// is proved quoted.
    fn awkward_temp_dir() -> tempfile::TempDir {
        match tempfile::Builder::new().prefix("gh 'stand-in' ").tempdir() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    fn installed(dir: &Path) -> GhStandIn {
        match GhStandIn::install(dir) {
            Ok(stand_in) => stand_in,
            Err(error) => panic!("the stand-in must install, got {error:#}"),
        }
    }

    /// Runs the stand-in directly with **no environment at all**, `PATH` included. It was written
    /// by a child process ([`GhStandIn::install`]), so no fork of this process holds it open for
    /// writing: nothing to retry.
    fn run_gh(stand_in: &GhStandIn, args: &[&str]) -> std::process::Output {
        match std::process::Command::new(stand_in.program())
            .args(args)
            .env_clear()
            .stdin(std::process::Stdio::null())
            .output()
        {
            Ok(output) => output,
            Err(error) => panic!("the stand-in must run, got {error:?}"),
        }
    }

    fn calls(stand_in: &GhStandIn) -> Vec<Vec<String>> {
        match stand_in.calls() {
            Ok(calls) => calls,
            Err(error) => panic!("the argv log must parse, got {error:#}"),
        }
    }

    #[test]
    fn the_stand_in_gh_logs_every_argv_whole_and_answers_not_logged_in_by_default() {
        // R27: with nothing set, a journey's gh call must look exactly like a gh that is not
        // logged in — never a real gh, never a dependency on the caller's PATH — and every
        // argument must be recorded as it was passed, tabs, newlines and empty ones included.
        let root = awkward_temp_dir();
        let stand_in = installed(&root.path().join("gh"));
        assert_eq!(
            calls(&stand_in),
            Vec::<Vec<String>>::new(),
            "never called yet"
        );

        let first = ["api", "graphql", "-f", "query=a\tb\nc", "", "it's", "--jq"];
        let output = run_gh(&stand_in, &first);
        assert_eq!(output.status.code(), Some(i32::from(GH_NOT_LOGGED_IN_EXIT)));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "");
        assert_eq!(String::from_utf8_lossy(&output.stderr), GH_NOT_LOGGED_IN);

        let output = run_gh(&stand_in, &[]);
        assert_eq!(output.status.code(), Some(4));

        assert_eq!(
            calls(&stand_in),
            vec![
                first
                    .iter()
                    .map(|arg| (*arg).to_owned())
                    .collect::<Vec<_>>(),
                Vec::new(),
            ]
        );
    }

    #[test]
    fn a_child_under_every_journeys_environment_runs_the_stand_in_gh_never_a_later_one() {
        // R27's "no journey can ever reach a real gh", observed rather than read off the PATH
        // value (slice 6 r1 F-8): in each agent resolution, a child started exactly as the
        // harness starts one — its environment cleared and rebuilt by `apply_env`, and in
        // `LoginShellOnly` through the login *and interactive* shell that reads the sandbox's rc
        // file — runs `gh` **by name**; only the sandbox's recorder may answer. A poison `gh`
        // later on `PATH` (a journey's own prefix, standing for `/usr/bin`'s real one) records
        // any call that reaches it.
        let root = match tempfile::TempDir::new() {
            Ok(root) => root,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        };
        let layout = Layout::new(root.path());
        if let Err(error) = layout.create() {
            panic!("the layout must be creatable, got {error:?}");
        }
        if let Err(error) = write_fixtures(&layout, Path::new("/nowhere/agentlemancer")) {
            panic!("the fixtures must be writable, got {error:#}");
        }
        let stand_in = GhStandIn::at(&layout.gh_dir());
        let poison_dir = root.path().join("journey-prefix");
        let poison_log = root.path().join("poison.log");
        if let Err(error) = std::fs::create_dir_all(&poison_dir) {
            panic!("the prefix must be creatable, got {error:?}");
        }
        if let Err(error) = agentlemancer_testkit::write_executable(
            &poison_dir.join("gh"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\nexit 0\n",
                poison_log.display()
            ),
        ) {
            panic!("the poison gh must be writable, got {error:#}");
        }

        let mut expected = Vec::new();
        for resolution in [AgentResolution::OnPath, AgentResolution::LoginShellOnly] {
            let env = build_env_with(
                &layout,
                Path::new("/nowhere/wezterm"),
                resolution,
                std::slice::from_ref(&poison_dir),
                &std::collections::BTreeMap::new(),
            );
            if let Err(error) = write_login_shell_rc(&layout, resolution) {
                panic!("the rc file must be writable, got {error:#}");
            }
            let mode = format!("{resolution:?}");
            let script = format!("gh r27 {mode}");
            let mut command = match resolution {
                AgentResolution::OnPath => {
                    let mut command = std::process::Command::new("/bin/sh");
                    command.args(["-c", script.as_str()]);
                    command
                }
                AgentResolution::LoginShellOnly => {
                    let mut command =
                        std::process::Command::new(agentlemancer_system::login_shell::LOGIN_SHELL);
                    command
                        .args(agentlemancer_system::login_shell::LOGIN_SHELL_FLAGS)
                        .arg(&script);
                    command
                }
            };
            super::apply_env(&mut command, &env);
            let output = match command.stdin(std::process::Stdio::null()).output() {
                Ok(output) => output,
                Err(error) => panic!("{mode}: the child must start, got {error:?}"),
            };
            assert_eq!(
                output.status.code(),
                Some(i32::from(GH_NOT_LOGGED_IN_EXIT)),
                "{mode}: the stand-in answered: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            expected.push(vec!["r27".to_owned(), mode]);
            assert_eq!(calls(&stand_in), expected, "{resolution:?}");
        }
        assert_eq!(
            std::fs::read_to_string(&poison_log).unwrap_or_default(),
            "",
            "no child reached a later gh"
        );
    }

    #[test]
    fn the_argv_log_parser_refuses_a_torn_record_rather_than_inventing_arguments() {
        let parse = |bytes: &[u8]| parse_gh_argv_log(bytes).ok();
        assert_eq!(parse(b""), Some(Vec::new()));
        assert_eq!(parse(b"0\0"), Some(vec![Vec::new()]));
        assert_eq!(
            parse(b"2\0a\0\0"),
            Some(vec![vec!["a".to_owned(), String::new()]])
        );
        assert_eq!(parse(b"2\0a\0"), None, "a record missing an argument");
        assert_eq!(
            parse(b"1\0a"),
            None,
            "a final argument without its terminator"
        );
        assert_eq!(parse(b"x\0"), None, "a count that is not a number");
    }
}

/// The tests-only presentation variable's reading (P7, ADR-0051).
#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "A test's failed read is its failure.")]
mod presentation_tests {
    use std::ffi::OsStr;

    use super::{Presentation, presentation_from_value};

    #[test]
    fn only_an_absent_variable_leaves_the_config_alone() {
        assert_eq!(presentation_from_value(None).unwrap(), None);
        assert_eq!(
            presentation_from_value(Some(OsStr::new("plain"))).unwrap(),
            Some(Presentation::Plain)
        );
        assert_eq!(
            presentation_from_value(Some(OsStr::new("immersive"))).unwrap(),
            Some(Presentation::Immersive)
        );
    }

    #[test]
    fn an_empty_or_unknown_value_fails_setup_naming_the_variable_and_the_value() {
        for value in ["", " ", "Plain", "loud", "plain "] {
            let error = presentation_from_value(Some(OsStr::new(value)))
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("AGENTLEMANCER_E2E_PRESENTATION")
                    && error.contains(&format!("\"{value}\"")),
                "{value:?}: {error}"
            );
        }
    }
}
