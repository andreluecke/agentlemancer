//! The only place a default path is decided.
//!
//! Every library crate takes its roots injected — `ClaudeCode` never resolves `$HOME`, `Store`
//! never picks a data dir, `Opencode` takes its database and plugin directories as separate
//! arguments. That is what lets their tests point at temp directories and never at the
//! developer's own state. The consequence is that *somebody* must know where those things
//! really live, and this module is that somebody: one file, resolving each root once, so a
//! default cannot be spelled two ways in two call sites.
//!
//! Nothing here creates, reads, or validates anything. A path is an answer about *where to
//! look*; whether anything is there is the adapter's answer, given as `HarnessReach` on the
//! tick it looked (a harness may be installed while agentlemancer runs).
//!
//! Each root is split in two: a pure `*_in` function that composes the path from values, and a
//! thin wrapper that reads the environment and calls it. The split is what makes the table
//! below testable at all — `std::env::set_var` is `unsafe` in this edition (and forbidden
//! workspace-wide), and mutating the environment under `cargo test`'s parallelism could make
//! another test read the developer's real `~/.claude`.
//!
//! # Platform
//!
//! macOS and Linux, as the rest of the workspace (`agentlemancer_agents`, "Platform"). `$HOME` is
//! the one variable everything falls back to; when it is unset there is no honest default at
//! all, and [`HomeUnknown`] says so instead of resolving relative paths that would land
//! wherever the process happened to be started.
//!
//! # The defaults, and where each one comes from
//!
//! | Root | Default | Source |
//! |---|---|---|
//! | agentlemancer's data dir | `$AGENTLEMANCER_DATA_DIR` when absolute, else `agentlemancer` under `$XDG_DATA_HOME`, `~/Library/Application Support` (macOS) or `~/.local/share` | ours; the data-dir layout is a one-way door (`agentlemancer_store`) |
//! | agentlemancer's config file | `$AGENTLEMANCER_CONFIG_DIR/config.toml` when the override is absolute, else `agentlemancer/config.toml` under `$XDG_CONFIG_HOME` or `~/.config` — same on macOS and Linux | ours (`crate::config`); precedent: opencode's plugin dir, below, which is `~/.config` on macOS too |
//! | Claude Code home | `$CLAUDE_CONFIG_DIR` when absolute, else `~/.claude` | ADR-0002; Claude Code 2.1.312 resolves `CLAUDE_CONFIG_DIR \|\| ~/.claude` for `projects/`, `sessions/` and `settings.json` |
//! | opencode data dir | `$XDG_DATA_HOME/opencode`, else `~/.local/share/opencode` | verified below |
//! | opencode config dir | `$XDG_CONFIG_HOME/opencode`, else `~/.config/opencode` | verified below |
//! | opencode cache dir | `$XDG_CACHE_HOME/opencode`, else `~/.cache/opencode` (macOS too) | `opencode debug paths`; `xdg-basedir`, like its data dir (ADR-0049) |
//! | opencode managed config dir | `/etc/opencode` (macOS `/Library/Application Support/opencode`) | `config/paths.ts`, measured with `OPENCODE_TEST_MANAGED_CONFIG_DIR` (ADR-0049) |
//! | opencode plugin dir | `<opencode config dir>/plugins` | verified below |
//! | opencode TUI package dir | `<agentlemancer data dir>/integrations/opencode-tui` | ours (`ADR-0011`) — never inside opencode's own config directory |
//! | `WezTerm` data dir | `$XDG_DATA_HOME/wezterm`, else `~/.local/share/wezterm` | verified live, see [`wezterm_data_dir`] |
//! | omp agent dir | `$PI_CODING_AGENT_DIR` when absolute, else `~/.omp/agent` | measured (ADR-0028) — omp uses XDG only after `omp config migrate`, which flattens away `agent/` |
//!
//! ## opencode's paths, verified 2026-08 (the wave-4 deferred item)
//!
//! Checked against opencode's own documentation and source rather than remembered
//! (Working Practices: "other programs' internals are re-verified, not remembered"):
//!
//! - **Plugin directory is plural, `plugins/`.** <https://opencode.ai/docs/plugins/> lists
//!   "`~/.config/opencode/plugins/` - Global plugins". opencode's loader globs
//!   `{plugin,plugins}/*.{ts,js}`, so the singular spelling also loads; the documented plural
//!   is what agentlemancer writes, because that is the directory a user expects to find it in.
//!   Only files directly inside it are loaded — never a nested one.
//! - **Data directory is `~/.local/share/opencode` on macOS *and* Linux**, honouring
//!   `XDG_DATA_HOME`. opencode derives it through `xdg-basedir` with no platform branch, and
//!   <https://opencode.ai/docs/troubleshooting/> states "**macOS/Linux**:
//!   `~/.local/share/opencode/`" for session data. It does **not** use
//!   `~/Library/Application Support` — that path belongs to the separate desktop app.
//!   agentlemancer's *own* data dir does use `~/Library/Application Support` on macOS, because that
//!   is the platform convention for an application that has no reason to follow opencode.
//! - **Known limitation, recorded rather than papered over:** opencode names its database
//!   `opencode.db` only on its stable channels; other channels use `opencode-<channel>.db`,
//!   and `$OPENCODE_DB` overrides both. `agentlemancer_agents::opencode` looks for `opencode.db`
//!   (its `DATABASE_FILE_NAME`), so a user on a non-stable channel gets
//!   `HarnessReach::Absent` naming the path agentlemancer looked at — an honest "not found here",
//!   never a fabricated empty Catalog. Teaching the adapter the other names is an adapter
//!   change, not a path change, and is left as a named deferral.

use std::env;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

/// The environment variable holding the user's home directory.
const HOME_VAR: &str = "HOME";

/// The XDG variable for user-specific data files.
const XDG_DATA_HOME_VAR: &str = "XDG_DATA_HOME";

/// The variable that names agentlemancer's data directory outright, overriding every default.
///
/// The one escape hatch in this module, and it exists for two named readers:
///
/// - **Hermetic testing.** The end-to-end suite (`agentlemancer-e2e`) runs a real agentlemancer against a
///   private `WezTerm` mux and must never read or write the developer's own data dir. Every
///   other root is already isolatable through `$HOME` and the XDG variables; without this one,
///   agentlemancer's own `state.json` and event log would be the single thing a test could not move
///   off the real machine's state.
/// - **Ops.** A user who keeps agentlemancer's data on another volume, or runs two instances against
///   two data dirs on purpose, can say so without editing a build.
///
/// Honoured only when it names an **absolute** path ([`absolute`]), for the same reason the XDG
/// roots are: a relative data dir would be a different directory for every process depending on
/// where it was started, and the hook command lines an Integration writes pin the resolved path
/// forever. A relative or empty value is treated as unset — the defaults below still apply — so
/// a typo degrades to the normal location rather than to a directory nobody chose.
///
/// Unlike `$XDG_DATA_HOME`, this names agentlemancer's directory *itself*, not a root to append
/// `agentlemancer` to: it is an override, not a convention.
pub const DATA_DIR_VAR: &str = "AGENTLEMANCER_DATA_DIR";

/// The XDG variable for user-specific configuration files.
const XDG_CONFIG_HOME_VAR: &str = "XDG_CONFIG_HOME";

/// The XDG base-directory variable for caches (opencode's models.dev catalog lives under it).
const XDG_CACHE_HOME_VAR: &str = "XDG_CACHE_HOME";

/// opencode's four configuration variables (ADR-0049): the reader assumes opencode started under
/// the environment the cockpit did.
const OPENCODE_CONFIG_VAR: &str = "OPENCODE_CONFIG";
const OPENCODE_CONFIG_DIR_VAR: &str = "OPENCODE_CONFIG_DIR";
const OPENCODE_CONFIG_CONTENT_VAR: &str = "OPENCODE_CONFIG_CONTENT";
const OPENCODE_DISABLE_PROJECT_CONFIG_VAR: &str = "OPENCODE_DISABLE_PROJECT_CONFIG";

/// The variable that names agentlemancer's own configuration directory outright, overriding every
/// default — mirroring [`DATA_DIR_VAR`]'s discipline exactly, for the same two named readers
/// (hermetic testing, ops), and the same reason: an absolute path only ([`absolute`]), so a
/// relative or empty value degrades to the normal location rather than to a directory nobody
/// chose.
///
/// Like [`DATA_DIR_VAR`], this names agentlemancer's *own* configuration directory — the one
/// `config.toml` lives directly inside — not a root to append `agentlemancer` to.
pub const CONFIG_DIR_VAR: &str = "AGENTLEMANCER_CONFIG_DIR";

/// agentlemancer's own directory name inside whichever data or config root applies.
pub const DIR_NAME: &str = "agentlemancer";

/// The hand-edited config file's name inside agentlemancer's own configuration directory.
const CONFIG_FILE_NAME: &str = "config.toml";

/// Claude Code's state directory inside the user's home (ADR-0002).
const CLAUDE_DIR_NAME: &str = ".claude";

/// opencode's directory name inside the XDG data and config roots.
const OPENCODE_DIR_NAME: &str = "opencode";

/// opencode's plugin directory inside its config directory — plural, as documented.
const OPENCODE_PLUGIN_DIR_NAME: &str = "plugins";

/// `WezTerm`'s own directory name inside the XDG data root.
const WEZTERM_DIR_NAME: &str = "wezterm";

/// The environment variable that names omp's agent directory outright, overriding every
/// default — `PI_CODING_AGENT_DIR` is omp's own variable for the agent root.
///
/// The name is frozen by omp, not by agentlemancer; agentlemancer only reads it.
const PI_CODING_AGENT_DIR_VAR: &str = "PI_CODING_AGENT_DIR";

/// The environment variable that names Claude Code's state directory outright, in place of
/// `~/.claude` — Claude Code's own variable; agentlemancer only reads it.
const CLAUDE_CONFIG_DIR_VAR: &str = "CLAUDE_CONFIG_DIR";

/// The directory agentlemancer's own generated Integration artifacts live under, inside agentlemancer's
/// data dir (`ADR-0011`) — today just the opencode TUI plugin package
/// (`agentlemancer_agents::opencode::TUI_PACKAGE_DIR_NAME`), never inside the Harness's own
/// config directory.
const INTEGRATIONS_DIR_NAME: &str = "integrations";

/// `$HOME` was not set, so no default path can be resolved honestly.
///
/// Its own error type rather than an `Option`, because every caller must say the same thing:
/// there is no fallback that is not a guess. Resolving `~/.claude` relative to the current
/// directory would make agentlemancer read — and an install *write* — somewhere nobody chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeUnknown;

impl fmt::Display for HomeUnknown {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "${HOME_VAR} is not set: expected a home directory to resolve agentlemancer's data dir \
             and the Harnesses' own directories from, found nothing — \
             set ${HOME_VAR}, or run agentlemancer from a normal login session"
        )
    }
}

impl std::error::Error for HomeUnknown {}

/// The user's home directory.
///
/// # Errors
///
/// [`HomeUnknown`] when `$HOME` is unset or empty. An empty value is treated as unset: a path
/// built on it would be relative, and a relative `~/.claude` is a different directory for every
/// process that starts elsewhere.
pub fn home() -> Result<PathBuf, HomeUnknown> {
    home_in(env::var_os(HOME_VAR))
}

/// agentlemancer's own data directory — the parent of `state.json` and the event log.
///
/// [`DATA_DIR_VAR`] when it names an absolute path; otherwise `agentlemancer` under
/// `$XDG_DATA_HOME` when *that* names an absolute path, else under the platform's own root
/// (`~/Library/Application Support` on macOS, `~/.local/share` elsewhere). Not created here.
///
/// ONE-WAY DOOR by consequence: this path is pinned into every installed hook command line
/// (`agentlemancer_agents::hook`), so moving it means re-running `agentlemancer integration install`.
/// That applies to the override too — an Integration installed while `$AGENTLEMANCER_DATA_DIR` was
/// set keeps reporting into *that* directory afterwards, which is exactly what a hermetic test
/// wants and exactly what a user changing it in a shell profile must know.
///
/// # Errors
///
/// [`HomeUnknown`] when the override is unusable, no usable `$XDG_DATA_HOME` is set, and
/// `$HOME` is unset.
pub fn data_dir() -> Result<PathBuf, HomeUnknown> {
    resolve_data_dir(
        env::var_os(DATA_DIR_VAR),
        env::var_os(XDG_DATA_HOME_VAR),
        env::var_os(HOME_VAR),
        cfg!(target_os = "macos"),
    )
}

/// agentlemancer's own configuration directory — the parent of `config.toml`.
///
/// [`CONFIG_DIR_VAR`] when it names an absolute path; otherwise `agentlemancer` under
/// `$XDG_CONFIG_HOME` when *that* names an absolute path, else under `~/.config` — on macOS as
/// well as Linux. Unlike agentlemancer's *data* dir this has no macOS branch: hand-edited config
/// belongs in `~/.config` on every platform (module docs; precedent: opencode's plugin dir,
/// verified above, which is `~/.config/opencode/plugins` on macOS too).
///
/// # Errors
///
/// [`HomeUnknown`] when the override is unusable, no usable `$XDG_CONFIG_HOME` is set, and
/// `$HOME` is unset.
pub fn config_dir() -> Result<PathBuf, HomeUnknown> {
    resolve_config_dir(
        env::var_os(CONFIG_DIR_VAR),
        env::var_os(XDG_CONFIG_HOME_VAR),
        env::var_os(HOME_VAR),
    )
}

/// The flat user-owned Spellbook directory under agentlemancer's resolved configuration directory.
///
/// # Errors
///
/// The same unresolved-home case as [`config_dir`].
pub fn spells_dir() -> Result<PathBuf, HomeUnknown> {
    Ok(config_dir()?.join("spells"))
}

/// agentlemancer's own config file, `<config_dir>/config.toml` (`crate::config`).
///
/// # Errors
///
/// See [`config_dir`].
pub fn config_path() -> Result<PathBuf, HomeUnknown> {
    Ok(config_path_in(&config_dir()?))
}

/// agentlemancer's config file inside an already-resolved configuration directory — for a caller
/// that resolved the directory once ([`config_dir`]) and must not resolve it twice.
#[must_use]
pub fn config_path_in(config_dir: &Path) -> PathBuf {
    config_dir.join(CONFIG_FILE_NAME)
}

/// Claude Code's state directory: `$CLAUDE_CONFIG_DIR` when it names an absolute path, otherwise
/// `~/.claude` (ADR-0002).
///
/// Claude Code 2.1.312 resolves its transcripts, status files and `settings.json` under
/// `CLAUDE_CONFIG_DIR || ~/.claude`, so a user who sets the variable has no `~/.claude` worth
/// reading. A relative value is treated as unset, as every override here is ([`absolute`]): it
/// names a folder relative to wherever Claude Code was started, which agentlemancer cannot know.
/// Not XDG-derived: Claude Code never consults XDG.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$CLAUDE_CONFIG_DIR` is set and `$HOME` is unset.
pub fn claude_home() -> Result<PathBuf, HomeUnknown> {
    resolve_claude_home(env::var_os(CLAUDE_CONFIG_DIR_VAR), env::var_os(HOME_VAR))
}

/// [`claude_home`] from the two environment values it reads.
fn resolve_claude_home(
    config_dir: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, HomeUnknown> {
    match absolute(config_dir) {
        Some(dir) => Ok(dir),
        None => Ok(claude_home_in(&home_in(home)?)),
    }
}

/// opencode's data directory, holding its `SQLite` session store.
///
/// `$XDG_DATA_HOME/opencode` when set, otherwise `~/.local/share/opencode` — on macOS too, see
/// the module documentation.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$XDG_DATA_HOME` is set and `$HOME` is unset.
pub fn opencode_data_dir() -> Result<PathBuf, HomeUnknown> {
    match absolute(env::var_os(XDG_DATA_HOME_VAR)) {
        Some(root) => Ok(root.join(OPENCODE_DIR_NAME)),
        None => Ok(opencode_data_fallback_in(&home()?)),
    }
}

/// opencode's cache directory, holding its models.dev catalog (`models.json`).
///
/// `$XDG_CACHE_HOME/opencode` when set (and absolute), otherwise `~/.cache/opencode` — on macOS
/// too: opencode resolves it with `xdg-basedir`, like its data directory.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$XDG_CACHE_HOME` is set and `$HOME` is unset.
pub fn opencode_cache_dir() -> Result<PathBuf, HomeUnknown> {
    match absolute(env::var_os(XDG_CACHE_HOME_VAR)) {
        Some(root) => Ok(root.join(OPENCODE_DIR_NAME)),
        None => Ok(opencode_cache_fallback_in(&home()?)),
    }
}

/// opencode's managed configuration directory: `/etc/opencode`, on macOS
/// `/Library/Application Support/opencode`. Read-only, and usually absent.
#[must_use]
pub fn opencode_managed_dir() -> PathBuf {
    opencode_managed_dir_on(cfg!(target_os = "macos"))
}

/// Everything opencode's ledger reader needs to know about where opencode keeps its data
/// (ADR-0049): the database, config and cache directories, `~/.opencode`, the managed directory
/// and the configuration variables.
///
/// # Errors
///
/// [`HomeUnknown`] when any root needs `$HOME` and it is unset.
pub fn opencode_ledger_roots()
-> Result<agentlemancer_agents::opencode::OpencodeLedgerRoots, HomeUnknown> {
    Ok(agentlemancer_agents::opencode::OpencodeLedgerRoots {
        data_dir: opencode_data_dir()?,
        config_dir: opencode_config_dir()?,
        cache_dir: opencode_cache_dir()?,
        home_dir: home()?,
        managed_dir: opencode_managed_dir(),
        env: opencode_config_env(),
    })
}

/// opencode's configuration variables as the cockpit's own environment holds them; an empty value
/// is unset.
#[must_use]
pub fn opencode_config_env() -> agentlemancer_agents::opencode::OpencodeConfigEnv {
    opencode_config_env_from(|name| env::var_os(name))
}

/// opencode's global plugin directory, where the Integration writes `agentlemancer.js`.
///
/// `$XDG_CONFIG_HOME/opencode/plugins` when set, otherwise `~/.config/opencode/plugins`.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$XDG_CONFIG_HOME` is set and `$HOME` is unset.
pub fn opencode_plugin_dir() -> Result<PathBuf, HomeUnknown> {
    Ok(opencode_plugin_in(&opencode_config_dir()?))
}

/// opencode's own configuration directory — the parent of [`opencode_plugin_dir`], and where
/// the TUI Integration's `tui.json`/`tui.jsonc` lives (`ADR-0011`'s install-path probe).
///
/// `$XDG_CONFIG_HOME/opencode` when set, otherwise `~/.config/opencode`.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$XDG_CONFIG_HOME` is set and `$HOME` is unset.
pub fn opencode_config_dir() -> Result<PathBuf, HomeUnknown> {
    let config = match absolute(env::var_os(XDG_CONFIG_HOME_VAR)) {
        Some(root) => root,
        None => home()?.join(".config"),
    };
    Ok(opencode_config_in(&config))
}

/// agentlemancer's own directory for the generated opencode TUI plugin package
/// (`<data_dir>/integrations/opencode-tui`, `ADR-0011`) — never inside opencode's own config
/// directory, which already manages a `package.json`, `node_modules`, and a `.gitignore` of its
/// own for its plugin SDK.
///
/// # Errors
///
/// See [`data_dir`].
pub fn opencode_tui_package_dir() -> Result<PathBuf, HomeUnknown> {
    Ok(opencode_tui_package_dir_in(&data_dir()?))
}

/// `WezTerm`'s own data directory — where its GUI log, mux socket, and pid file live.
///
/// `$XDG_DATA_HOME/wezterm` when set, otherwise `~/.local/share/wezterm` — on macOS as well as
/// Linux, following the same one-root-everywhere precedent as opencode's data dir above.
/// Verified live rather than assumed (module docs' "Working Practices" rule): this build's own
/// development machine (macOS) shows `wezterm-gui-log-*.txt`, `gui-sock-*`, and `pid` sitting
/// directly in `~/.local/share/wezterm`, and `wezterm.org`'s own troubleshooting guidance
/// confirms `WezTerm` follows XDG for this directory on every platform — it does **not** use
/// `~/Library/Application Support`, unlike agentlemancer's own data dir above.
///
/// Read-only by every caller (`crate::doctor`'s `WezTerm` GUI-log scan): agentlemancer never writes
/// into this directory, only into its own.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable `$XDG_DATA_HOME` is set and `$HOME` is unset.
pub fn wezterm_data_dir() -> Result<PathBuf, HomeUnknown> {
    match absolute(env::var_os(XDG_DATA_HOME_VAR)) {
        Some(root) => Ok(root.join(WEZTERM_DIR_NAME)),
        None => Ok(wezterm_data_fallback_in(&home()?)),
    }
}

/// The event log's root inside a data dir, `<data_dir>/events`.
///
/// Composed from `agentlemancer_store`'s own `EVENTS_DIR_NAME` rather than a second spelling of
/// "events": the data-dir layout is that crate's one-way door, and the constant is public so
/// the shell can name the folder without opening a `Store`. The reporter needs exactly that —
/// it must not create agentlemancer's data dir as a side effect of a hook firing.
#[must_use]
pub fn events_root_in(data_dir: &Path) -> PathBuf {
    data_dir.join(agentlemancer_store::EVENTS_DIR_NAME)
}

/// This binary's own path, for the hook command line an Integration writes.
///
/// An absolute path, so the reporter resolves without depending on whatever `PATH` an agent
/// session happens to have (`agentlemancer_agents::claude_code`, on `agentlemancer_bin`).
///
/// # Errors
///
/// The OS error from `std::env::current_exe` when the running binary cannot be located — the
/// honest answer, because writing a bare `agentlemancer` into a user's config would install a hook
/// that resolves to whatever their `PATH` says tomorrow, or to nothing.
pub fn agentlemancer_bin() -> std::io::Result<PathBuf> {
    env::current_exe()
}

/// Whether `binary`'s file name is one of this build's two names
/// ([`agentlemancer_agents::hook::BIN_BASENAMES`]).
#[must_use]
pub fn is_current_bin_name(binary: &Path) -> bool {
    binary
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| agentlemancer_agents::hook::BIN_BASENAMES.contains(&name))
}

/// Where the other of this build's two binaries would be, beside `binary`: `gentle` for `agentlemancer`
/// and back. `None` for a binary of any other name.
///
/// An Integration names whichever binary installed it, so a file `gentle` wrote is another build's
/// to `agentlemancer doctor` unless the comparison knows both names. Pure, like the rest of this
/// module: whether the twin is there is the caller's question.
#[must_use]
pub fn twin_bin(binary: &Path) -> Option<PathBuf> {
    let name = binary.file_name()?.to_str()?;
    let [first, second] = agentlemancer_agents::hook::BIN_BASENAMES;
    let twin = if name == first {
        second
    } else if name == second {
        first
    } else {
        return None;
    };
    Some(binary.with_file_name(twin))
}

/// The home directory a `$HOME` value names, treating unset and empty alike.
fn home_in(value: Option<OsString>) -> Result<PathBuf, HomeUnknown> {
    match value {
        Some(value) if !value.is_empty() => Ok(PathBuf::from(value)),
        Some(_) | None => Err(HomeUnknown),
    }
}

/// agentlemancer's data directory from the values that can decide it, in precedence order — the
/// pure half of [`data_dir`].
///
/// Split out so the precedence itself is testable: `std::env::set_var` is `unsafe` in this
/// edition (and forbidden workspace-wide), so the only way to pin "the override wins, and an
/// unusable override falls through rather than failing" is to hand the values in (Pure Core,
/// Imperative Shell).
///
/// # Errors
///
/// [`HomeUnknown`] when neither the override nor `$XDG_DATA_HOME` is usable and `$HOME` is
/// unset or empty.
fn resolve_data_dir(
    explicit: Option<OsString>,
    xdg_data_home: Option<OsString>,
    home: Option<OsString>,
    macos: bool,
) -> Result<PathBuf, HomeUnknown> {
    if let Some(path) = absolute(explicit) {
        return Ok(path);
    }
    let root = match absolute(xdg_data_home) {
        Some(root) => root,
        None => data_root_fallback_in(&home_in(home)?, macos),
    };
    Ok(root.join(DIR_NAME))
}

/// agentlemancer's own configuration directory from the values that can decide it, in precedence
/// order — the pure half of [`config_dir`]. See [`resolve_data_dir`] for why this is split out.
///
/// No macOS branch, deliberately: unlike agentlemancer's data dir, its config directory is
/// `~/.config/agentlemancer` on every supported platform (module docs).
///
/// # Errors
///
/// [`HomeUnknown`] when neither the override nor `$XDG_CONFIG_HOME` is usable and `$HOME` is
/// unset or empty.
fn resolve_config_dir(
    explicit: Option<OsString>,
    xdg_config_home: Option<OsString>,
    home: Option<OsString>,
) -> Result<PathBuf, HomeUnknown> {
    if let Some(path) = absolute(explicit) {
        return Ok(path);
    }
    let root = match absolute(xdg_config_home) {
        Some(root) => root,
        None => home_in(home)?.join(".config"),
    };
    Ok(root.join(DIR_NAME))
}

/// The data root when there is no usable XDG data root: the platform convention —
/// `~/Library/Application Support` on macOS, `~/.local/share` elsewhere.
fn data_root_fallback_in(home: &Path, macos: bool) -> PathBuf {
    if macos {
        home.join("Library").join("Application Support")
    } else {
        home.join(".local").join("share")
    }
}

/// Claude Code's state directory inside a home directory.
fn claude_home_in(home: &Path) -> PathBuf {
    home.join(CLAUDE_DIR_NAME)
}

/// opencode's data directory when there is no usable XDG data root — `~/.local/share/opencode`
/// on every supported platform, macOS included (module docs).
fn opencode_data_fallback_in(home: &Path) -> PathBuf {
    home.join(".local").join("share").join(OPENCODE_DIR_NAME)
}

/// opencode's cache directory when there is no usable XDG cache root — `~/.cache/opencode` on
/// every supported platform, macOS included.
fn opencode_cache_fallback_in(home: &Path) -> PathBuf {
    home.join(".cache").join(OPENCODE_DIR_NAME)
}

/// opencode's managed configuration directory on a platform.
fn opencode_managed_dir_on(macos: bool) -> PathBuf {
    if macos {
        Path::new("/Library/Application Support").join(OPENCODE_DIR_NAME)
    } else {
        Path::new("/etc").join(OPENCODE_DIR_NAME)
    }
}

/// opencode's `truthy` (`flag.ts`): the value, lower-cased, is `true` or `1`.
fn truthy(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "true" | "1")
}

/// [`opencode_config_env`] over a lookup of environment values (an empty value is unset).
fn opencode_config_env_from(
    get: impl Fn(&str) -> Option<OsString>,
) -> agentlemancer_agents::opencode::OpencodeConfigEnv {
    let set = |name: &str| get(name).filter(|value| !value.is_empty());
    agentlemancer_agents::opencode::OpencodeConfigEnv {
        config: set(OPENCODE_CONFIG_VAR).map(PathBuf::from),
        config_dir: set(OPENCODE_CONFIG_DIR_VAR).map(PathBuf::from),
        content: set(OPENCODE_CONFIG_CONTENT_VAR).map(|v| v.to_string_lossy().into_owned()),
        disable_project: set(OPENCODE_DISABLE_PROJECT_CONFIG_VAR)
            .is_some_and(|v| truthy(&v.to_string_lossy())),
    }
}

/// `WezTerm`'s own data directory when there is no usable XDG data root — `~/.local/share/wezterm`
/// on every supported platform, macOS included (module docs, [`wezterm_data_dir`]).
fn wezterm_data_fallback_in(home: &Path) -> PathBuf {
    home.join(".local").join("share").join(WEZTERM_DIR_NAME)
}

/// opencode's own configuration directory inside a `$XDG_CONFIG_HOME`-shaped root.
fn opencode_config_in(xdg_config_home: &Path) -> PathBuf {
    xdg_config_home.join(OPENCODE_DIR_NAME)
}

/// opencode's plugin directory inside an opencode config directory.
fn opencode_plugin_in(opencode_config: &Path) -> PathBuf {
    opencode_config.join(OPENCODE_PLUGIN_DIR_NAME)
}

/// agentlemancer's own generated-TUI-package directory inside agentlemancer's data dir.
fn opencode_tui_package_dir_in(data_dir: &Path) -> PathBuf {
    data_dir
        .join(INTEGRATIONS_DIR_NAME)
        .join(agentlemancer_agents::opencode::TUI_PACKAGE_DIR_NAME)
}

/// omp's agent directory, holding its `sessions/` tree and `extensions/` tree.
///
/// `$PI_CODING_AGENT_DIR` when it names an absolute path, otherwise `~/.omp/agent` — the
/// measured default (ADR-0028). omp uses XDG only after `omp config migrate`, and even then
/// flattens away `agent/`, so `$XDG_DATA_HOME/omp/agent` is never the
/// live store of an un-migrated installation and is not guessed here.
///
/// # Errors
///
/// [`HomeUnknown`] when no usable root can be resolved.
pub fn omp_agent_dir() -> Result<PathBuf, HomeUnknown> {
    if let Some(dir) = absolute(env::var_os(PI_CODING_AGENT_DIR_VAR)) {
        return Ok(dir);
    }
    Ok(omp_agent_fallback_in(&home()?))
}

/// omp's agent directory when no usable `$PI_CODING_AGENT_DIR` is set:
/// `~/.omp/agent` (measured default).
fn omp_agent_fallback_in(home: &Path) -> PathBuf {
    home.join(".omp").join("agent")
}

/// An environment value when it names an absolute path, else `None`.
///
/// A relative XDG root is ignored rather than resolved against the current directory: the XDG
/// specification says to treat it as unset, and honouring it would make agentlemancer's data dir
/// depend on where the user happened to `cd` before starting it.
fn absolute(value: Option<OsString>) -> Option<PathBuf> {
    let path = PathBuf::from(value?);
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use super::{
        HomeUnknown, absolute, claude_home_in, data_root_fallback_in, home_in, is_current_bin_name,
        opencode_cache_fallback_in, opencode_config_env_from, opencode_config_in,
        opencode_data_fallback_in, opencode_managed_dir_on, opencode_plugin_in,
        opencode_tui_package_dir_in, resolve_claude_home, resolve_config_dir, resolve_data_dir,
        truthy, twin_bin, wezterm_data_fallback_in,
    };
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};

    #[test]
    fn the_twin_of_each_binary_name_is_the_other_beside_it_and_no_other_name_has_one() {
        assert_eq!(
            twin_bin(Path::new("/x/release/gentle")),
            Some(PathBuf::from("/x/release/agentlemancer"))
        );
        assert_eq!(
            twin_bin(Path::new("/x/release/agentlemancer")),
            Some(PathBuf::from("/x/release/gentle"))
        );
        for other in ["/x/release/gentleman", "/x/release/agentlemancer.old", "/"] {
            assert_eq!(twin_bin(Path::new(other)), None, "{other}");
        }
    }

    fn os(value: &str) -> OsString {
        OsString::from(value)
    }

    #[test]
    fn an_unset_or_empty_home_is_refused_rather_than_resolved_relatively() {
        // A relative `~/.claude` would be a different directory for every process, and an
        // install would *write* into it. There is no honest fallback, so there is none.
        assert_eq!(home_in(None), Err(HomeUnknown));
        assert_eq!(home_in(Some(os(""))), Err(HomeUnknown));
        assert_eq!(home_in(Some(os("/home/u"))), Ok(PathBuf::from("/home/u")));
    }

    #[test]
    fn a_relative_xdg_root_is_ignored_exactly_as_the_spec_says() {
        assert_eq!(absolute(None), None);
        assert_eq!(absolute(Some(os("relative/data"))), None);
        assert_eq!(absolute(Some(os(""))), None);
        assert_eq!(
            absolute(Some(os("/home/u/.local/share"))),
            Some(PathBuf::from("/home/u/.local/share"))
        );
    }

    #[test]
    fn agentlemancers_own_data_dir_follows_xdg_first_then_the_platform() {
        let home = Path::new("/home/u");

        assert_eq!(
            resolve_data_dir(None, Some(os("/xdg/data")), None, false),
            Ok(PathBuf::from("/xdg/data/agentlemancer"))
        );
        assert_eq!(
            data_root_fallback_in(home, true),
            PathBuf::from("/home/u/Library/Application Support"),
            "macOS convention for an application of our own"
        );
        assert_eq!(
            data_root_fallback_in(home, false),
            PathBuf::from("/home/u/.local/share")
        );
        assert_eq!(
            resolve_data_dir(None, None, Some(os("/home/u")), false),
            Ok(PathBuf::from("/home/u/.local/share/agentlemancer"))
        );
    }

    #[test]
    fn opencodes_cache_and_managed_directories_follow_its_own_conventions() {
        assert_eq!(
            opencode_cache_fallback_in(Path::new("/home/u")),
            PathBuf::from("/home/u/.cache/opencode"),
            "~/.cache/opencode on every platform, macOS included"
        );
        assert_eq!(
            opencode_managed_dir_on(false),
            PathBuf::from("/etc/opencode")
        );
        assert_eq!(
            opencode_managed_dir_on(true),
            PathBuf::from("/Library/Application Support/opencode")
        );
    }

    #[test]
    fn opencodes_configuration_variables_are_read_as_opencode_reads_them() {
        use agentlemancer_agents::opencode::OpencodeConfigEnv;
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            opencode_config_env_from(move |name| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| os(value))
            })
        };
        assert_eq!(env(&[]), OpencodeConfigEnv::default());
        let set = env(&[
            ("OPENCODE_CONFIG", "/etc/c.json"),
            ("OPENCODE_CONFIG_DIR", "/etc/cd"),
            ("OPENCODE_CONFIG_CONTENT", "{}"),
            ("OPENCODE_DISABLE_PROJECT_CONFIG", "TRUE"),
        ]);
        assert_eq!(set.config, Some(PathBuf::from("/etc/c.json")));
        assert_eq!(set.config_dir, Some(PathBuf::from("/etc/cd")));
        assert_eq!(set.content.as_deref(), Some("{}"));
        assert!(set.disable_project);
        // An empty value is unset, and only `true` and `1` (any case) disable the project walk.
        let empty = env(&[
            ("OPENCODE_CONFIG", ""),
            ("OPENCODE_CONFIG_CONTENT", ""),
            ("OPENCODE_DISABLE_PROJECT_CONFIG", ""),
        ]);
        assert_eq!(empty, OpencodeConfigEnv::default());
        for (value, expected) in [("1", true), ("true", true), ("yes", false), ("0", false)] {
            assert_eq!(truthy(value), expected, "{value}");
        }
    }

    #[test]
    fn an_absolute_agentlemancer_data_dir_override_wins_over_every_default() {
        // Why the override exists at all: the end-to-end suite runs a real agentlemancer against a
        // private WezTerm and must never touch the developer's own `state.json` or event log.
        assert_eq!(
            resolve_data_dir(
                Some(os("/tmp/e2e/data")),
                Some(os("/xdg/data")),
                Some(os("/home/u")),
                true,
            ),
            Ok(PathBuf::from("/tmp/e2e/data")),
            "the override names the directory itself, never a root to append `agentlemancer` to"
        );
    }

    #[test]
    fn an_unusable_override_falls_through_to_the_defaults_rather_than_failing() {
        // A relative or empty value is a typo, and a typo must degrade to the normal location —
        // never to a directory nobody chose, and never to a refusal to start.
        for unusable in [None, Some(os("")), Some(os("relative/data"))] {
            assert_eq!(
                resolve_data_dir(
                    unusable.clone(),
                    Some(os("/xdg/data")),
                    Some(os("/home/u")),
                    false,
                ),
                Ok(PathBuf::from("/xdg/data/agentlemancer")),
                "{unusable:?}"
            );
            assert_eq!(
                resolve_data_dir(unusable.clone(), None, Some(os("/home/u")), true),
                Ok(PathBuf::from(
                    "/home/u/Library/Application Support/agentlemancer"
                )),
                "{unusable:?}"
            );
            assert_eq!(
                resolve_data_dir(unusable.clone(), None, None, false),
                Err(HomeUnknown),
                "{unusable:?}: with nothing left to resolve from, there is no honest default"
            );
        }
    }

    #[test]
    fn claude_codes_home_is_its_config_dir_variable_when_absolute_and_else_under_home() {
        assert_eq!(
            resolve_claude_home(Some(os("/srv/claude")), Some(os("/home/u"))),
            Ok(PathBuf::from("/srv/claude")),
            "Claude Code reads `CLAUDE_CONFIG_DIR || ~/.claude`"
        );
        assert_eq!(
            resolve_claude_home(Some(os("/srv/claude")), None),
            Ok(PathBuf::from("/srv/claude")),
            "an absolute variable needs no home"
        );
        for unusable in [None, Some(os("")), Some(os("relative/claude"))] {
            assert_eq!(
                resolve_claude_home(unusable.clone(), Some(os("/home/u"))),
                Ok(PathBuf::from("/home/u/.claude")),
                "{unusable:?} falls through to ~/.claude"
            );
            assert_eq!(resolve_claude_home(unusable, None), Err(HomeUnknown));
        }
    }

    #[test]
    fn the_agent_programs_own_directories_are_the_verified_spellings() {
        // The wave-4 deferred item, pinned. Sources are in the module documentation:
        // opencode's plugin directory is *plural*, and its data directory is
        // `~/.local/share/opencode` on macOS too — never `~/Library/Application Support`.
        assert_eq!(
            claude_home_in(Path::new("/home/u")),
            PathBuf::from("/home/u/.claude")
        );
        assert_eq!(
            opencode_config_in(Path::new("/home/u/.config")),
            PathBuf::from("/home/u/.config/opencode")
        );
        assert_eq!(
            opencode_plugin_in(&opencode_config_in(Path::new("/home/u/.config"))),
            PathBuf::from("/home/u/.config/opencode/plugins")
        );
        assert_eq!(
            opencode_tui_package_dir_in(Path::new("/home/u/.local/share/agentlemancer")),
            PathBuf::from("/home/u/.local/share/agentlemancer/integrations/opencode-tui"),
            "agentlemancer's own data dir, never inside opencode's config directory"
        );
        assert_eq!(
            opencode_data_fallback_in(Path::new("/home/u")),
            PathBuf::from("/home/u/.local/share/opencode")
        );
    }

    #[test]
    fn wezterms_own_data_dir_falls_back_to_the_xdg_default_on_every_platform() {
        // Verified live on this build's own development machine (module docs,
        // `wezterm_data_dir`): `WezTerm` follows XDG here, macOS included — never
        // `~/Library/Application Support`, unlike agentlemancer's own data dir.
        assert_eq!(
            wezterm_data_fallback_in(Path::new("/home/u")),
            PathBuf::from("/home/u/.local/share/wezterm")
        );
    }

    #[test]
    fn agentlemancers_config_dir_follows_xdg_first_then_home_config_on_every_platform() {
        // Unlike the data dir, there is no macOS branch: `~/.config/agentlemancer` everywhere
        // (module docs; precedent: opencode's own `~/.config` plugin dir).
        assert_eq!(
            resolve_config_dir(None, Some(os("/xdg/config")), Some(os("/home/u"))),
            Ok(PathBuf::from("/xdg/config/agentlemancer"))
        );
        assert_eq!(
            resolve_config_dir(None, None, Some(os("/home/u"))),
            Ok(PathBuf::from("/home/u/.config/agentlemancer"))
        );
        assert_eq!(
            resolve_config_dir(None, None, None),
            Err(HomeUnknown),
            "with nothing left to resolve from, there is no honest default"
        );
    }

    #[test]
    fn an_absolute_agentlemancer_config_dir_override_wins_over_every_default() {
        // Mirrors AGENTLEMANCER_DATA_DIR: the override names agentlemancer's own config directory
        // outright, never a root `agentlemancer` is appended to.
        assert_eq!(
            resolve_config_dir(
                Some(os("/tmp/e2e/config")),
                Some(os("/xdg/config")),
                Some(os("/home/u")),
            ),
            Ok(PathBuf::from("/tmp/e2e/config"))
        );
    }

    #[test]
    fn an_unusable_config_dir_override_falls_through_to_the_defaults_rather_than_failing() {
        // Same discipline as the data dir override: a typo degrades to the normal location, it
        // never becomes a directory nobody chose and never a refusal to start.
        for unusable in [None, Some(os("")), Some(os("relative/config"))] {
            assert_eq!(
                resolve_config_dir(
                    unusable.clone(),
                    Some(os("/xdg/config")),
                    Some(os("/home/u")),
                ),
                Ok(PathBuf::from("/xdg/config/agentlemancer")),
                "{unusable:?}"
            );
            assert_eq!(
                resolve_config_dir(unusable.clone(), None, Some(os("/home/u"))),
                Ok(PathBuf::from("/home/u/.config/agentlemancer")),
                "{unusable:?}"
            );
        }
    }

    #[test]
    fn only_this_builds_two_binary_names_are_current() {
        for current in ["/x/agentlemancer", "/x/gentle"] {
            assert!(is_current_bin_name(Path::new(current)), "{current}");
        }
        for other in ["/x/gentleman", "/x/gentle.old", "/"] {
            assert!(!is_current_bin_name(Path::new(other)), "{other}");
            assert_eq!(twin_bin(Path::new(other)), None, "{other}: no twin");
        }
    }
}
