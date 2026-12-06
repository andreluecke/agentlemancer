//! Rendering and ownership-safe installation of agentlemancer's `WezTerm` Lua bridge module.
//!
//! The bridge is the arc's second Integration target (`D9`): a host-terminal Integration into
//! `WezTerm` rather than into a Harness. This module owns the one generated file — its embedded
//! Lua text, the one escaper that renders both hostile paths (`D10`), and the plan / apply /
//! uninstall cycle that shares `PlannedWrite` with the Harness installs while keeping the four
//! shipped Integration guarantees (positive marker recognition, drift revalidation, same-directory
//! atomic replacement, and marker-only uninstall).

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use agentlemancer_core::domain::PaneId;
use agentlemancer_core::ports::PlannedWrite;

use crate::spell::EntropySource;

/// Marker prefix positively identifying a module written by agentlemancer.
pub const MODULE_MARKER: &str = "-- agentlemancer bridge v";

/// This build's module version: the number its marker line names (`ADR-0036` made it 2, `ADR-0038` 3, `ADR-0046`
/// 4 — the tool's rename bumped it without changing the handler; 5 is the feed's removal and the domain gate of the
/// focus request, `ADR-0025`'s 2026-11-13 amendment; 6 is the per-install focus token, its 2026-12-03 amendment).
pub const MODULE_VERSION: u32 = 6;

/// Current module marker line: [`MODULE_MARKER`] followed by [`MODULE_VERSION`].
pub const MODULE_VERSION_LINE: &str = "-- agentlemancer bridge v6";

/// The first module version whose handler answers a focus request: one that carries this install's
/// [`FocusToken`], for a pane its own GUI hosts (`ADR-0036`, amended by `ADR-0025`'s 2026-11-13 and 2026-12-03
/// notes: v2–v4 acted by pane id whatever mux the id belonged to, and v2–v5 acted on a request any printed bytes
/// could carry).
pub const FOCUS_REQUEST_SINCE: u32 = 6;

/// What a marked window title ends with, before the `WezTerm` window's decimal id (`ADR-0038`
/// C1). The module appends it; doctor counts niri's windows whose title ends with it.
pub const TITLE_MARK: &str = " ·w";

/// The second line's niri form: the same call, asking the module to mark every window title
/// (`ADR-0038` C1). Printed by install on niri; a config with its own `format-window-title`
/// handler uses [`WINDOW_TITLE_CALL`] there instead.
pub const NIRI_APPLY_LINE: &str =
    "agentlemancer_bridge.apply_to_config(config, { niri_titles = true })";

/// The helper call a user's own `format-window-title` handler returns to mark its title — the
/// title it would have returned as the last argument, or none for `WezTerm`'s default.
pub const WINDOW_TITLE_CALL: &str =
    "return agentlemancer_bridge.window_title(tab, pane, tabs, panes, config, title)";

/// The one agentlemancer-owned `WezTerm` user variable the module listens for: its value is this install's
/// [`FocusToken`], a `:`, then the decimal id of the pane whose GUI window agentlemancer asks `WezTerm` to raise.
pub const FOCUS_USER_VAR: &str = "agentlemancer_focus";

/// The one placeholder in [`MODULE_TEMPLATE`]: [`render_module`] replaces it with an install's [`FocusToken`].
const TOKEN_PLACEHOLDER: &str = "__AGENTLEMANCER_FOCUS_TOKEN__";

/// The module line that carries the token, up to the token itself; the token and a closing `'` follow it.
const TOKEN_LINE_PREFIX: &str = "local AGENTLEMANCER_FOCUS_TOKEN = '";

/// The module file name under `<config_dir>/wezterm`.
pub const MODULE_FILE_NAME: &str = "agentlemancer-bridge.lua";

/// The exact second line the user adds to `.wezterm.lua` alongside the printed `dofile` line.
const APPLY_LINE: &str = "agentlemancer_bridge.apply_to_config(config)";

/// The embedded Lua source of the module. It holds no path; the one thing substituted into it is the install's
/// [`FocusToken`] ([`render_module`]), 32 lowercase hex digits that need no escaping.
///
/// The handler's `update-status` registration does one thing: the **geometry heal** (`ADR-0025`'s addendum), gated on
/// the focused window, never in fullscreen, never more than once per five seconds
/// (`wezterm.GLOBAL.agentlemancer_bridge_healed_at`) and never on a zoomed pane. It is the module's only reach into
/// `WezTerm`'s own state besides the request below: the same focused branch reads the active tab's
/// `panes_with_info()` and, when two un-zoomed panes' rects intersect — the shape `WezTerm` nightly `20260810` leaves
/// behind after a pane is removed from a tab holding a `--top-level` split: the sidebar's terminal size inflated to its
/// whole region (`docs/wezterm-notes.md`, "2026-09-08") — nudges the window one step wider and, 100 ms later, back. A window
/// resize is the one thing measured to make the GUI recompute every tab from its true size, and the GUI is the one
/// place that can do it: no `wezterm cli` verb resizes a window. The restore runs under its own `pcall` in the timer.
/// It never assigns `status_update_interval` and never calls anything that writes into a pane. **The module writes no
/// focus feed** (since v5, `ADR-0025`'s 2026-11-13 amendment): the cockpit's only source of a focused pane id is
/// `wezterm cli list-clients`.
///
/// **The focus request (bridge v2, `ADR-0036`; the domain gate is v5's, the token v6's).** A second registration,
/// `user-var-changed`, answers the one agentlemancer-owned variable ([`FOCUS_USER_VAR`]). Before anything else it
/// compares the value's start with this install's token followed by `:` (and refuses every request when its own
/// token is not 32 hex digits, as in the unrendered template); a value without exactly that prefix does nothing, so
/// bytes printed into a pane by any program that has not read the module file cannot ask for anything.
/// The rest of the value must be a pane id of decimal digits, and the handler acts on it **only when both the pane
/// that sent it and the pane it names answer `get_domain_name() == 'local'`**, the source judged first, before
/// `wezterm.mux.get_pane` is asked. The numeric id is a pane id as `wezterm cli` numbers it, by the mux that hosts the
/// cockpit's own pane; in a GUI that is a client of a mux server (`wezterm connect`) that id is the server's, and
/// `wezterm.mux.get_pane` resolves it in the GUI's own mux, where it may name an unrelated local pane. A source in the
/// `local` domain is the one case in which the id is the GUI's own. An error, a missing method or any other domain
/// name on either pane does nothing at all (fail closed). Then it activates the target and raises its GUI window
/// (`GuiWindow:focus()`), each under its own `pcall`, the whole body under one more. Anything else — another
/// variable, a wrong or missing token, a malformed value, an unknown pane, a window with no GUI — does nothing. It is
/// the one thing no `wezterm cli` verb can do on a compositor that only lets the GUI raise its own window (Wayland).
///
/// **The niri raise (bridge v3, `ADR-0038`).** Between the two, under its own `pcall`, and only when `NIRI_SOCKET` is
/// set in `WezTerm`'s environment and a window title has been marked ([`TITLE_MARK`]): one `niri msg --json windows`
/// under coreutils' `timeout -k 0.2 0.5` (so a hung niri holds the GUI thread at most about 0.7 s), and — when exactly
/// one window of this GUI's pid has a title ending with the target window's marker — `niri msg action focus-window`
/// started in the background. `focus()` still runs after it in every case, because a background child's exit is never
/// observed. `window_title` (pure but for one `wezterm.GLOBAL` flag) marks a title;
/// `apply_to_config(config, { niri_titles = true })` registers the one `format-window-title` handler that does it for
/// every window.
///
/// **Bridge v6 (`ADR-0025`'s 2026-12-03 amendment).** The request carries the install's token; an installed v4 or
/// v5 module reads `outdated` in `gentle doctor` and install rewrites it in place.
pub const MODULE_TEMPLATE: &str = r#"-- agentlemancer bridge v6
-- Geometry heal: two panes of the focused tab reported on top of each other
-- (WezTerm's top-level-split defect, agentlemancer docs/wezterm.md) are healed by
-- nudging the window one step wider and back, which makes the GUI recompute
-- every tab from its true size. Never in fullscreen, at most once per 5 s.
-- Focus request: agentlemancer sets the user variable agentlemancer_focus to this
-- file's token, a colon and a pane id when it Jumps to a pane in another window;
-- that pane is activated and its GUI window raised, but only when the token matches
-- and both the pane that sent the request and the pane it names belong to this
-- GUI's own (local) domain. Any other variable or value is ignored. The token is
-- this install's secret: keep this file private (install writes it mode 0600).
-- Window titles (opt-in, for niri): apply_to_config(config, { niri_titles = true })
-- or agentlemancer_bridge.window_title(...) in your own format-window-title handler
-- ends each title with " ·w<window id>". With NIRI_SOCKET set, the raise then
-- also asks niri to focus the window whose title carries the target's marker.
local wezterm = require 'wezterm'
local M = {}

local AGENTLEMANCER_FOCUS_TOKEN = '__AGENTLEMANCER_FOCUS_TOKEN__'
local AGENTLEMANCER_HEAL_NUDGE_PIXELS = 20
local AGENTLEMANCER_HEAL_SECONDS = 5
local AGENTLEMANCER_FOCUS_VAR = 'agentlemancer_focus'
local AGENTLEMANCER_TITLE_MARK = ' ·w'

local function agentlemancer_panes_intersect(a, b)
  if a.is_zoomed or b.is_zoomed then
    return false
  end
  return a.left < b.left + b.width and b.left < a.left + a.width
    and a.top < b.top + b.height and b.top < a.top + a.height
end

-- A pane hosted by this GUI itself: its ids are the GUI's own. A pane of a client
-- domain (wezterm connect) carries the server's ids; an error or a missing method
-- is not hosted either (fail closed).
local function agentlemancer_hosted(pane)
  local ok, name = pcall(function()
    return pane:get_domain_name()
  end)
  return ok and name == 'local'
end

local function agentlemancer_default_title(tab, tabs)
  local active = tab.active_pane or {}
  local zoomed = ''
  if active.is_zoomed then
    zoomed = '[Z] '
  end
  local index = ''
  if type(tabs) == 'table' and #tabs > 1 then
    index = string.format('[%d/%d] ', tab.tab_index + 1, #tabs)
  end
  return zoomed .. index .. (active.title or '')
end

function M.window_title(tab, pane, tabs, panes, config, title)
  local read, window_id = pcall(function()
    return tab.window_id
  end)
  if not read or type(window_id) ~= 'number' then
    return title
  end
  if type(title) ~= 'string' then
    local ok, default = pcall(agentlemancer_default_title, tab, tabs)
    if not ok then
      return title
    end
    title = default
  end
  if not wezterm.GLOBAL.agentlemancer_titles_marked then
    wezterm.GLOBAL.agentlemancer_titles_marked = true
  end
  return title .. AGENTLEMANCER_TITLE_MARK .. string.format('%d', window_id)
end

local function agentlemancer_niri_raise(target)
  local socket = os.getenv('NIRI_SOCKET')
  if not socket or socket == '' or not wezterm.GLOBAL.agentlemancer_titles_marked then
    return
  end
  local mark = AGENTLEMANCER_TITLE_MARK .. string.format('%d', target:window():window_id())
  local ok, stdout = wezterm.run_child_process({ 'timeout', '-k', '0.2', '0.5', 'niri', 'msg', '--json', 'windows' })
  if not ok then
    return
  end
  local windows = wezterm.json_parse(stdout)
  if type(windows) ~= 'table' then
    return
  end
  local me = wezterm.procinfo.pid()
  local found = nil
  local matches = 0
  for _, window in ipairs(windows) do
    if type(window) == 'table' and window.pid == me and type(window.id) == 'number'
      and type(window.title) == 'string' and window.title:sub(-#mark) == mark then
      found = window.id
      matches = matches + 1
    end
  end
  if matches == 1 then
    wezterm.background_child_process({ 'niri', 'msg', 'action', 'focus-window', '--id', string.format('%d', found) })
  end
end

function M.apply_to_config(_config, opts)
  if type(opts) == 'table' and opts.niri_titles == true then
    wezterm.on('format-window-title', function(tab, pane, tabs, panes, config)
      local ok, title = pcall(M.window_title, tab, pane, tabs, panes, config)
      if ok then
        return title
      end
    end)
  end
  wezterm.on('update-status', function(window, pane)
    pcall(function()
      if window:is_focused() then
        local tab = window:active_tab()
        local dims = window:get_dimensions()
        local now = os.time()
        local healed_at = wezterm.GLOBAL.agentlemancer_bridge_healed_at or 0
        if not dims.is_full_screen and now - healed_at >= AGENTLEMANCER_HEAL_SECONDS then
          local overlapping = false
          local infos = tab:panes_with_info()
          for i = 1, #infos do
            for j = i + 1, #infos do
              if agentlemancer_panes_intersect(infos[i], infos[j]) then
                overlapping = true
              end
            end
          end
          if overlapping then
            wezterm.GLOBAL.agentlemancer_bridge_healed_at = now
            window:set_inner_size(dims.pixel_width + AGENTLEMANCER_HEAL_NUDGE_PIXELS, dims.pixel_height)
            wezterm.time.call_after(0.1, function()
              pcall(function()
                window:set_inner_size(dims.pixel_width, dims.pixel_height)
              end)
            end)
          end
        end
      end
    end)
  end)
  wezterm.on('user-var-changed', function(window, pane, name, value)
    pcall(function()
      if name ~= AGENTLEMANCER_FOCUS_VAR or type(value) ~= 'string' then
        return
      end
      -- The token first: only a program that read this file can ask for a raise.
      local token = AGENTLEMANCER_FOCUS_TOKEN
      if #token ~= 32 or not token:match('^%x+$') then
        return
      end
      local prefix = token .. ':'
      if value:sub(1, #prefix) ~= prefix then
        return
      end
      local id = value:sub(#prefix + 1)
      if #id > 15 or not id:match('^%d+$') or not agentlemancer_hosted(pane) then
        return
      end
      local target = wezterm.mux.get_pane(tonumber(id))
      if target and agentlemancer_hosted(target) then
        pcall(function()
          target:activate()
        end)
        pcall(function()
          agentlemancer_niri_raise(target)
        end)
        pcall(function()
          target:window():gui_window():focus()
        end)
      end
    end)
  end)
end

return M
"#;

/// One-file install plan plus the exact user-facing load instructions it earned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeInstallPlan {
    /// Empty when already installed, otherwise exactly one module write.
    pub writes: Vec<PlannedWrite>,
    /// First line to add to `.wezterm.lua`.
    pub dofile_line: String,
    /// Second line to add to `.wezterm.lua`.
    pub apply_line: String,
    /// Mechanism hint explaining the existing update interval.
    pub interval_hint: String,
}

impl BridgeInstallPlan {
    /// Whether this build's module is already installed byte-for-byte.
    #[must_use]
    pub fn is_already_installed(&self) -> bool {
        self.writes.is_empty()
    }
}

/// Filesystem owner for the one generated bridge module.
#[derive(Debug, Clone)]
pub struct BridgeIntegration {
    config_dir: PathBuf,
}

impl BridgeIntegration {
    /// Creates an adapter from the already-resolved agentlemancer-owned config root.
    #[must_use]
    pub fn new(config_dir: PathBuf) -> Self {
        Self { config_dir }
    }

    /// The directory the module lives in: `<config_dir>/wezterm`.
    fn module_dir(&self) -> PathBuf {
        self.config_dir.join("wezterm")
    }

    /// Absolute path of the module: `<config_dir>/wezterm/`[`MODULE_FILE_NAME`] — the one
    /// resolver shared by install, `gentle doctor`, Jump and uninstall.
    #[must_use]
    pub fn module_path(&self) -> PathBuf {
        self.module_dir().join(MODULE_FILE_NAME)
    }

    /// Validates ownership and returns exactly what install would write and print.
    ///
    /// Nothing is written, created or removed while planning. The config directory must be valid UTF-8
    /// before any plan exists (`D10` — the one typed
    /// refusal), an absent or marker-carrying destination plans one write, matching bytes plan
    /// nothing, and a foreign regular file, a symlink or a directory refuses by name with the
    /// destination untouched. The destination is [`Self::module_path`]; an older marked module
    /// there is rewritten in place.
    ///
    /// The planned module carries a [`FocusToken`]: the one the installed module already carries
    /// ([`module_focus_token`]), so a reinstall keeps it and matching bytes still plan nothing, or a
    /// fresh one drawn from `entropy` when there is none — an absent destination or an older module.
    ///
    /// # Errors
    ///
    /// Refuses non-UTF-8 paths, foreign entries, symlinks, directories, I/O failures, and an
    /// entropy source that cannot supply a token.
    pub fn plan_install(
        &self,
        entropy: &mut dyn EntropySource,
    ) -> Result<BridgeInstallPlan, BridgeError> {
        self.config_dir
            .to_str()
            .ok_or_else(|| BridgeError::NonUtf8Path {
                path: self.config_dir.to_string_lossy().into_owned(),
            })?;

        let path = self.module_path();
        let writes = match inspect_destination(&path)? {
            Destination::Absent => vec![PlannedWrite {
                path,
                before: None,
                after: render_module(&FocusToken::generate(entropy)?),
            }],
            Destination::File(bytes) => {
                if !has_marker(&bytes) {
                    return Err(foreign_entry(
                        &path,
                        "a regular file without an agentlemancer marker",
                    ));
                }
                let text = String::from_utf8(bytes).map_err(|_| {
                    foreign_entry(
                        &path,
                        "a regular file carrying the agentlemancer marker but not valid UTF-8",
                    )
                })?;
                let token = match module_focus_token(text.as_bytes()) {
                    Some(token) => token,
                    None => FocusToken::generate(entropy)?,
                };
                let after = render_module(&token);
                if text == after {
                    Vec::new()
                } else {
                    vec![PlannedWrite {
                        path,
                        before: Some(text),
                        after,
                    }]
                }
            }
            Destination::Symlink => return Err(foreign_entry(&path, "a symbolic link")),
            Destination::Directory => return Err(foreign_entry(&path, "a directory")),
            Destination::Other => return Err(foreign_entry(&path, "a non-regular file")),
        };

        Ok(BridgeInstallPlan {
            writes,
            dofile_line: self.dofile_line()?,
            apply_line: APPLY_LINE.to_owned(),
            interval_hint: interval_hint().to_owned(),
        })
    }

    /// The exact `dofile` line a user pastes into `.wezterm.lua`, rendered through
    /// [`quote_lua_path`] so it carries no raw control or bidi-format byte (`D10`).
    ///
    /// # Errors
    ///
    /// Propagates [`quote_lua_path`]'s refusal; unreachable after [`Self::plan_install`] has
    /// validated the config directory as UTF-8.
    fn dofile_line(&self) -> Result<String, BridgeError> {
        let module = quote_lua_path(&self.module_path())?;
        Ok(format!("local agentlemancer_bridge = dofile({module})"))
    }

    /// Revalidates and atomically applies a previously shown plan.
    ///
    /// Re-inspects the destination immediately before writing — through `symlink_metadata`, so a
    /// symlink is never followed — and compares both its entry kind and its bytes with the
    /// plan's `before`: an absent destination stays absent, a regular file holding exactly the
    /// planned bytes stays writable, and a symlink, a directory, any other entry, an
    /// absent-turned-present or present-turned-absent state, or a file whose bytes moved since
    /// the plan was shown is refused as stale with the file byte-identical. A plan that would
    /// touch a file other than this adapter's own module — [`Self::module_path`], re-resolved
    /// here — is refused the same way. Each write
    /// lands by creating its parent, writing a collision-safe sibling temp file in the same
    /// directory (reserved with `create_new` and mode `0600`, never replacing an entry another
    /// owner already created, synced to disk) and renaming over the destination, so the final name
    /// never holds a partial write, only its owner can read the token it carries, its inode is
    /// always replaced (the atomic-replacement witness), and only the temp this invocation created
    /// is ever removed.
    ///
    /// # Errors
    ///
    /// Refuses drift and any same-directory temp-write or rename failure.
    pub fn apply(&self, plan: &BridgeInstallPlan) -> Result<(), BridgeError> {
        for write in &plan.writes {
            if write.path != self.module_path() {
                return Err(BridgeError::PlanStale {
                    path: write.path.clone(),
                });
            }
            let expected = match &write.before {
                None => Destination::Absent,
                Some(text) => Destination::File(text.as_bytes().to_vec()),
            };
            if inspect_destination(&write.path)? != expected {
                return Err(BridgeError::PlanStale {
                    path: write.path.clone(),
                });
            }
            let Some(parent) = write.path.parent() else {
                return Err(BridgeError::Io {
                    path: write.path.clone(),
                    source: std::io::Error::other("the planned write has no parent"),
                });
            };
            std::fs::create_dir_all(parent).map_err(|source| BridgeError::Io {
                path: parent.to_path_buf(),
                source,
            })?;
            let temp = write_sibling_temp(parent, MODULE_FILE_NAME, write.after.as_bytes())?;
            if let Err(source) = std::fs::rename(&temp, &write.path) {
                let _ = std::fs::remove_file(&temp);
                return Err(BridgeError::Io {
                    path: write.path.clone(),
                    source,
                });
            }
        }
        Ok(())
    }

    /// Removes only a regular marked module, idempotently.
    ///
    /// Nothing to remove succeeds; a regular file at [`Self::module_path`] carrying the marker
    /// prefix is removed; a foreign regular file, a symlink or a directory is refused by name and
    /// kept, and a symlink is never followed anywhere.
    ///
    /// # Errors
    ///
    /// Refuses foreign entries, symlinks, directories, and removal failures.
    pub fn uninstall(&self) -> Result<(), BridgeError> {
        let path = self.module_path();
        match inspect_destination(&path)? {
            Destination::Absent => Ok(()),
            Destination::File(bytes) if has_marker(&bytes) => {
                std::fs::remove_file(&path).map_err(|source| BridgeError::Io {
                    path: path.clone(),
                    source,
                })?;
                Ok(())
            }
            Destination::File(_) => Err(foreign_entry(
                &path,
                "a regular file without an agentlemancer marker",
            )),
            Destination::Symlink => Err(foreign_entry(&path, "a symbolic link")),
            Destination::Directory => Err(foreign_entry(&path, "a directory")),
            Destination::Other => Err(foreign_entry(&path, "a non-regular file")),
        }
    }
}

/// The module version a file's first line names, or `None` when it names none.
///
/// The one reading of the version line, shared by `gentle doctor`'s module row and by Jump's choice
/// to send a focus request (`ADR-0036`): the first line must be exactly [`MODULE_MARKER`]
/// followed by decimal digits that fit a `u32` — no trailing space, no carriage return. Anything
/// else (a foreign file, a hand-edited marker such as `vold`, an empty file) names no version.
#[must_use]
pub fn module_version(bytes: &[u8]) -> Option<u32> {
    let digits = marker_suffix(first_line(bytes))?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse().ok()
}

/// One install's focus-request secret: 128 random bits as 32 lowercase hex digits.
///
/// Install embeds it in the module ([`render_module`]), which is written mode `0600`; the cockpit
/// reads it back from the installed module ([`installed_focus_token`]) and prefixes every focus
/// request with it ([`focus_request_escape`]). The module ignores a request without it, so bytes a
/// remote host, a file or any other program prints into a pane cannot ask for a raise.
#[derive(Clone, PartialEq, Eq)]
pub struct FocusToken(String);

impl FocusToken {
    /// The token spelling `bytes` in lowercase hex.
    #[must_use]
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        use std::fmt::Write as _;

        let mut hex = String::with_capacity(32);
        for byte in bytes {
            let _ = write!(hex, "{byte:02x}");
        }
        Self(hex)
    }

    /// A fresh token from `entropy` — the source a Spell's boundary nonce is drawn from.
    ///
    /// # Errors
    ///
    /// [`BridgeError::Entropy`] when the source fails.
    pub fn generate(entropy: &mut dyn EntropySource) -> Result<Self, BridgeError> {
        entropy
            .nonce()
            .map(Self::from_bytes)
            .map_err(|source| BridgeError::Entropy { source })
    }

    /// The token as 32 lowercase hex digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A token spelled as [`Self::from_bytes`] spells one, or `None`.
    fn parse(text: &[u8]) -> Option<Self> {
        (text.len() == 32
            && text
                .iter()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| Self(String::from_utf8_lossy(text).into_owned()))
    }
}

/// Never prints the secret.
impl std::fmt::Debug for FocusToken {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("FocusToken(..)")
    }
}

/// The module this build writes for an install whose token is `token`: [`MODULE_TEMPLATE`] with
/// the token in place of its one placeholder.
#[must_use]
pub fn render_module(token: &FocusToken) -> String {
    MODULE_TEMPLATE.replacen(TOKEN_PLACEHOLDER, token.as_str(), 1)
}

/// The token a module's bytes carry: `None` unless its version line names
/// [`FOCUS_REQUEST_SINCE`] or later and a line is exactly the module's token line with a well-formed
/// token in it.
#[must_use]
pub fn module_focus_token(bytes: &[u8]) -> Option<FocusToken> {
    if module_version(bytes)? < FOCUS_REQUEST_SINCE {
        return None;
    }
    bytes.split(|byte| *byte == b'\n').find_map(|line| {
        line.strip_prefix(TOKEN_LINE_PREFIX.as_bytes())?
            .strip_suffix(b"'")
            .and_then(FocusToken::parse)
    })
}

/// The token of the module installed at `path`, read as [`module_focus_token`] reads it; `None`
/// for an absent or unreadable file, an older module, or one without a well-formed token — and
/// then Jump sends no focus request (`ADR-0036`). Read at each request, so an install or upgrade
/// counts at the next one.
#[must_use]
pub fn installed_focus_token(path: &Path) -> Option<FocusToken> {
    std::fs::read(path)
        .ok()
        .as_deref()
        .and_then(module_focus_token)
}

/// Whether `bytes` are exactly the module this build writes for the token they carry — what
/// `gentle doctor` calls a module that matches this build.
#[must_use]
pub fn is_current_module(bytes: &[u8]) -> bool {
    module_focus_token(bytes).is_some_and(|token| render_module(&token).as_bytes() == bytes)
}

/// The escape that asks the installed module to raise `pane`'s GUI window: `ESC ] 1337 ;
/// SetUserVar =` [`FOCUS_USER_VAR`] `=` the base64 of `<token>:<pane's decimal id>`, then `BEL`.
///
/// agentlemancer's own bytes, built from a [`FocusToken`] and a [`PaneId`] alone, so no foreign
/// text can reach it: `ESC` and `BEL` are its only control bytes, and the rest is printable ASCII.
#[must_use]
pub fn focus_request_escape(token: &FocusToken, pane: PaneId) -> String {
    format!(
        "\u{1b}]1337;SetUserVar={FOCUS_USER_VAR}={}\u{7}",
        base64(format!("{}:{}", token.as_str(), pane.as_u64()).as_bytes())
    )
}

/// Standard base64 with padding (RFC 4648 §4), for the one short value [`focus_request_escape`]
/// encodes — not worth a dependency.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = chunk
            .iter()
            .enumerate()
            .fold(0usize, |group, (index, byte)| {
                group | (usize::from(*byte) << (16 - 8 * index))
            });
        for index in 0..4 {
            if index <= chunk.len() {
                let sextet = (group >> (18 - 6 * index)) & 0x3f;
                out.push(char::from(ALPHABET[sextet]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Renders a path as one Lua single-quoted string.
///
/// The one escaper (`D10`) both hostile paths pass through: `\` and `'` are escaped literally,
/// newline and carriage return get the named Lua escapes, every other byte below `0x20` and the
/// `0x7F` byte get a three-digit decimal `\ddd` escape, and every bidi-format scalar
/// (U+200E/U+200F, U+202A–U+202E, U+2066–U+2069) becomes the `\ddd` escapes of its UTF-8 bytes —
/// so the literal decodes to the exact on-disk bytes while carrying no raw control or bidi
/// character.
///
/// # Errors
///
/// Refuses a path that is not valid UTF-8.
pub fn quote_lua_path(path: &Path) -> Result<String, BridgeError> {
    let text = path.to_str().ok_or_else(|| BridgeError::NonUtf8Path {
        path: path.to_string_lossy().into_owned(),
    })?;
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\u{20}'..='\u{7e}' => out.push(ch),
            '\u{7f}' => out.push_str("\\127"),
            c if (c as u32) < 0x20 => push_decimal_escape(&mut out, c as u8),
            c if is_bidi_format_scalar(c) => {
                let mut buffer = [0u8; 4];
                for byte in c.encode_utf8(&mut buffer).as_bytes() {
                    push_decimal_escape(&mut out, *byte);
                }
            }
            c => out.push(c),
        }
    }
    out.push('\'');
    Ok(out)
}

/// Whether a bidi-format scalar must be rendered as byte escapes rather than raw.
///
/// The same set `scrub_title_text` removes (`wave 30`): the literal may not smuggle a raw
/// U+202E into a terminal alone.
fn is_bidi_format_scalar(ch: char) -> bool {
    matches!(
        ch as u32,
        0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
    )
}

/// Appends `\` plus the three-digit decimal escape of one byte.
fn push_decimal_escape(out: &mut String, byte: u8) {
    out.push('\\');
    out.push((b'0' + byte / 100) as char);
    out.push((b'0' + (byte / 10) % 10) as char);
    out.push((b'0' + byte % 10) as char);
}

/// What occupies the module destination, read without following anything.
#[derive(Debug, PartialEq, Eq)]
enum Destination {
    /// Nothing at the path.
    Absent,
    /// A regular file, with its unmodified bytes.
    File(Vec<u8>),
    /// A symbolic link, never followed.
    Symlink,
    /// A directory.
    Directory,
    /// Anything else that is not read or removed.
    Other,
}

/// Inspects the destination via `symlink_metadata` so a symlink is reported as itself, never
/// resolved to its target.
fn inspect_destination(path: &Path) -> Result<Destination, BridgeError> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Destination::Absent);
        }
        Err(error) => {
            return Err(BridgeError::Io {
                path: path.to_path_buf(),
                source: error,
            });
        }
    };
    let file_type = metadata.file_type();
    if file_type.is_symlink() {
        Ok(Destination::Symlink)
    } else if file_type.is_dir() {
        Ok(Destination::Directory)
    } else if file_type.is_file() {
        let bytes = std::fs::read(path).map_err(|source| BridgeError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Ok(Destination::File(bytes))
    } else {
        Ok(Destination::Other)
    }
}

/// How many distinct sibling temp names an apply may try before refusing.
const TEMP_NAME_ATTEMPTS: usize = 1000;

/// Reserves a new sibling temp file with `create_new` and mode `0600`, writes one module into it
/// and syncs it, so the rename that follows publishes complete bytes only its owner can read.
///
/// Distinct names are tried in turn — `.tmp`, then `.tmp.N` — so an entry a user or another
/// process already created is never truncated and never renamed over, and only the file this
/// call actually reserved is ever created. Returns the reserved path on success.
///
/// # Errors
///
/// Returns the writing failure after removing the temp this call reserved, or the exhaustion of
/// every distinct name.
fn write_sibling_temp(
    parent: &Path,
    file_name: &str,
    contents: &[u8],
) -> Result<PathBuf, BridgeError> {
    for attempt in 0..TEMP_NAME_ATTEMPTS {
        let name = if attempt == 0 {
            format!(".{file_name}.tmp")
        } else {
            format!(".{file_name}.tmp.{attempt}")
        };
        let candidate = parent.join(name);
        let mut file = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(source) => {
                return Err(BridgeError::Io {
                    path: candidate,
                    source,
                });
            }
        };
        if let Err(source) = file.write_all(contents).and_then(|()| file.sync_all()) {
            let _ = std::fs::remove_file(&candidate);
            return Err(BridgeError::Io {
                path: candidate,
                source,
            });
        }
        drop(file);
        return Ok(candidate);
    }
    Err(BridgeError::Io {
        path: parent.to_path_buf(),
        source: std::io::Error::other(format!(
            "no distinct sibling temp name remains after {TEMP_NAME_ATTEMPTS} attempts"
        )),
    })
}

/// Whether a regular file's first line starts with [`MODULE_MARKER`] (`D9`).
fn has_marker(bytes: &[u8]) -> bool {
    marker_suffix(first_line(bytes)).is_some()
}

/// The bytes before the first newline (all of them when there is none).
fn first_line(bytes: &[u8]) -> &[u8] {
    let end = bytes
        .iter()
        .position(|&byte| byte == b'\n')
        .unwrap_or(bytes.len());
    &bytes[..end]
}

/// What follows the ownership prefix [`MODULE_MARKER`] on a first line, or `None` when the line
/// does not start with it.
fn marker_suffix(line: &[u8]) -> Option<&[u8]> {
    line.strip_prefix(MODULE_MARKER.as_bytes())
}

/// Builds the typed refusal naming what occupied the destination.
fn foreign_entry(path: &Path, found: &str) -> BridgeError {
    BridgeError::ForeignEntry {
        path: path.to_path_buf(),
        found: found.to_owned(),
    }
}

/// The mechanism hint printed beside the two `.wezterm.lua` lines.
///
/// Explains the existing interval and never claims the module changes it (mechanism wording,
/// identical in both vocabularies — `D9`).
fn interval_hint() -> &'static str {
    "The handler runs once per status_update_interval (default 1000 ms) while a WezTerm window is \
focused; that interval bounds how quickly it heals overlapping panes, and the module never changes it."
}

/// Typed refusal from bridge rendering or filesystem ownership checks.
#[derive(Debug, thiserror::Error)]
pub enum BridgeError {
    /// A path could not be represented losslessly in Lua source.
    #[error("bridge path is not valid UTF-8: {path}")]
    NonUtf8Path {
        /// Lossy path used only to identify the refusal.
        path: String,
    },
    /// The destination exists but positive marker ownership was not established.
    #[error("bridge module entry at {} is not an agentlemancer regular file: found {found}; nothing was written", .path.display())]
    ForeignEntry {
        /// Refused destination.
        path: PathBuf,
        /// Regular foreign file, symlink, or directory.
        found: String,
    },
    /// The destination changed after the plan was shown.
    #[error("bridge install plan is stale at {}; nothing was written", .path.display())]
    PlanStale {
        /// Changed destination.
        path: PathBuf,
    },
    /// A filesystem operation failed.
    #[error("bridge filesystem operation failed at {}: {source}", .path.display())]
    Io {
        /// Path being operated on.
        path: PathBuf,
        /// Underlying failure.
        source: std::io::Error,
    },
    /// The entropy source could not supply a focus token.
    #[error(
        "bridge focus token could not be drawn from the entropy source: {source}; nothing was written"
    )]
    Entropy {
        /// Underlying failure.
        source: std::io::Error,
    },
}
