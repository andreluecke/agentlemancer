# WezTerm setup

What to add to your `~/.wezterm.lua` to open agentlemancer as a sidebar, designate the Portal and
Raise the pane you are looking at, and what the optional Lua bridge adds. agentlemancer never edits
`.wezterm.lua`. It drives WezTerm through `wezterm cli`, like any other program
([ADR-0001](adr/0001-external-observer-not-terminal-host.md)); the optional
[Lua bridge](#the-lua-bridge-raising-another-window-on-a-jump) is the only other channel. `gentle
doctor` also reads WezTerm's GUI log, read-only, to show Lua errors from your configuration.

The snippets below go after `config_builder()` and before `return config`:

```lua
local wezterm = require 'wezterm'
local config = wezterm.config_builder()
-- ... your other settings, and the snippets below ...
return config
```

The measurements these snippets rest on, and the designs they replaced, are in
[wezterm-notes.md](wezterm-notes.md).

## What agentlemancer needs from WezTerm

- **A nightly WezTerm build.** agentlemancer is developed and tested against nightly. The last tagged
  release, `20240203-110809-5046fc22`, which most distribution packages ship, is not supported. WezTerm's
  install pages name the nightly packages: [Linux](https://wezterm.org/install/linux.html) (a nightly
  AppImage, `wezterm-nightly` from the APT repository, the `wezfurlong/wezterm-nightly` Copr) and
  [macOS](https://wezterm.org/install/macos.html) (`brew install --cask wezterm@nightly`).
  `wezterm --version` prints the build; the end-to-end suite last passed on `20261108-035604-458a100c`.
- **`wezterm` where agentlemancer can find it:** on its `PATH`, or in `$WEZTERM_EXECUTABLE_DIR`, which
  WezTerm sets in every pane it starts.
- **`/bin/zsh`, with a zsh startup file.** agentlemancer starts every agent through
  `/bin/zsh -l -i -c`, whatever your `$SHELL` is ([ADR-0010](adr/0010-login-shell-spawn-resolution.md)).
  Set your agents' `PATH` in a zsh startup file (`~/.zprofile` or `~/.zshrc`), or name absolute paths
  under `[programs]` in `config.toml`; bash and fish startup files are not read. With no zsh startup
  file at all in `$HOME`, zsh opens its new-user menu in the agent's pane; an empty `~/.zshrc`
  prevents that.

Nightly changes without notice. If a snippet below stops working on a newer nightly, the dated entries
in [wezterm-notes.md](wezterm-notes.md#field-reports) say what was measured and on which build.

## Open and toggle the sidebar

To try agentlemancer once, run the README's one-liner
([Quick start](../README.md#quick-start)) in a tab that holds only one pane.

For every day, bind the toggle below to `CTRL+SHIFT+A`. It keeps one agentlemancer for the whole
WezTerm:

- In a tab without the sidebar, the key shows it there: a 40-column, full-height column on the left.
  The first press starts agentlemancer.
- In the tab that shows it, the key hides it. agentlemancer keeps running in a window of the hidden
  workspace `agentlemancer-hidden`, so showing it again is instant.

Set it up:

1. Replace the two paths at the top with what `command -v wezterm` and `command -v agentlemancer`
   print in your terminal. Callbacks run programs without a shell, so a bare `wezterm` or `~` is not
   found.
2. Paste the snippet into `~/.wezterm.lua`. WezTerm reloads the file when you save it.

```lua
-- agentlemancer sidebar toggle (CTRL+SHIFT+A).
-- Callbacks run programs without a shell, so both paths must be absolute: write what
-- `command -v wezterm` and `command -v agentlemancer` print in your terminal.
local wezterm_bin = '/ABSOLUTE/PATH/TO/wezterm'
local agentlemancer_bin = '/ABSOLUTE/PATH/TO/agentlemancer'

-- Where the hidden sidebar waits. Not 'shadowrealm': `gentle shadowrealm release` would bring it
-- back into view.
local HIDDEN_WORKSPACE = 'agentlemancer-hidden'

-- Runs `wezterm cli ...` and answers (ok, stdout, stderr), also when the binary cannot start.
local function cli(...)
  local argv = { wezterm_bin, 'cli' }
  for _, a in ipairs { ... } do argv[#argv + 1] = tostring(a) end
  local started, ok, out, err = pcall(wezterm.run_child_process, argv)
  if not started then return false, '', tostring(ok) end
  return ok, out or '', err
end
local function now_ms() return tonumber(wezterm.time.now():format '%s%.3f') * 1000 end

-- Right and bottom edge of the tab's laid-out panes.
local function tab_span(tab)
  local c, r = 0, 0
  for _, p in ipairs(tab:panes_with_info()) do
    c = math.max(c, p.left + p.width)
    r = math.max(r, p.top + p.height)
  end
  return c, r
end

-- The pane at (0,0), and whether it spans the tab's full height.
local function top_left(tab)
  local _, rows = tab_span(tab)
  for _, p in ipairs(tab:panes_with_info()) do
    if p.top == 0 and p.left == 0 then return p.pane, p.height == rows end
  end
end

-- Checks `cond` every 10 ms until it holds or `deadline_ms` passed, then calls k(met).
local function poll(cond, deadline_ms, k)
  local t0 = now_ms()
  local function tick()
    if cond() then return k(true) end
    if now_ms() - t0 > deadline_ms then return k(false) end
    wezterm.time.call_after(0.01, tick)
  end
  tick()
end

-- After a `--top-level` split WezTerm's stored tab size is stale. This puts a 1-row pane under
-- the sidebar, zooms it, widens the window by one cell and back (WezTerm then recomputes the tab
-- from the true window size), and closes the 1-row pane. Every wait gives up after 1 s.
local function heal_top_level_split(window, sidebar_id, done)
  local deadline_ms = 1000
  local found, sidebar_pane = pcall(wezterm.mux.get_pane, sidebar_id)
  local tab = found and sidebar_pane and sidebar_pane:tab()
  if not tab then return done('sidebar pane gone before the heal') end
  local function sound()
    local s = tab:get_size()
    local c, r = tab_span(tab)
    return s.cols == c and s.rows == r, s, c, r
  end
  local ok0, s0 = sound()
  local d = window:get_dimensions()
  if ok0 then return done('sound') end
  local ok, out, err = cli('split-pane', '--pane-id', sidebar_id, '--bottom', '--cells', 1, '--', '/bin/sleep', 3600)
  if not ok then return done('split failed: ' .. tostring(err)) end
  local dummy = tonumber(out:match '%d+')
  if not dummy then return done('split gave no pane id: ' .. out) end
  local function dummy_present()
    for _, p in ipairs(tab:panes_with_info()) do
      if p.pane:pane_id() == dummy then return true end
    end
    return false
  end
  local function finish(why)
    local killed, _, kill_err = cli('kill-pane', '--pane-id', dummy)
    local function after_kill(gone)
      if not killed then
        why = 'dummy not removed: ' .. tostring(kill_err)
      elseif not gone then
        why = 'dummy not removed'
      end
      local okk = sound()
      if window:get_dimensions().pixel_width ~= d.pixel_width then
        window:set_inner_size(d.pixel_width, d.pixel_height)
        poll(function() return window:get_dimensions().pixel_width == d.pixel_width end, deadline_ms, function(restored)
          local okf = sound()
          if not restored then why = why .. ', window width not restored' end
          done(okf and why or (why .. ', unsound'))
        end)
      else
        done(okk and why or (why .. ', unsound'))
      end
    end
    if not killed then return after_kill(false) end
    poll(function() return not dummy_present() end, deadline_ms, after_kill)
  end
  local zoomed, _, zoom_err = cli('zoom-pane', '--pane-id', dummy, '--zoom')
  if not zoomed then return finish('zoom failed: ' .. tostring(zoom_err)) end
  local cell = math.max(2, math.floor(s0.pixel_width / math.max(1, s0.cols) + 0.5))
  local function set_and_wait(px, k)
    window:set_inner_size(px, d.pixel_height)
    -- the compositor may round to its own pixel grid
    poll(function() return math.abs(window:get_dimensions().pixel_width - px) <= 2 end, deadline_ms, k)
  end
  set_and_wait(d.pixel_width + cell, function(met1)
    set_and_wait(d.pixel_width, function(met2)
      local okz, s, c = sound()
      if not (met1 and met2) then return finish('timeout') end
      if okz then return finish('healed') end
      -- another stale tab in the window: size the window to the tab's span
      local px = math.floor(d.pixel_width + (c - s.cols) * (s.pixel_width / s.cols) + 0.5)
      set_and_wait(px, function(met3)
        local ok3 = sound()
        if not met3 then return finish('span resize timeout') end
        finish(ok3 and 'healed via span' or 'span resize failed')
      end)
    end)
  end)
end

-- Starts the sidebar (`move_id` nil) or moves pane `move_id` in, 40 columns wide, full height.
local function place_sidebar(window, pane, move_id, done)
  local tab = pane:tab()
  if not tab then return done('no tab for the focused pane') end
  tab:set_zoomed(false) -- WezTerm refuses a split in a zoomed tab
  local anchor, full = top_left(tab)
  local argv = { 'split-pane' }
  if move_id then argv[#argv + 1] = '--move-pane-id'; argv[#argv + 1] = move_id end
  if full then
    -- the top-left pane spans the tab's height: a plain split of it is full height
    argv[#argv + 1] = '--pane-id'; argv[#argv + 1] = anchor:pane_id()
  else
    -- only a top-level split gives a full-height column here; it needs the heal
    argv[#argv + 1] = '--pane-id'; argv[#argv + 1] = pane:pane_id()
    argv[#argv + 1] = '--top-level'
  end
  for _, a in ipairs { '--left', '--cells', 40 } do argv[#argv + 1] = a end
  if not move_id then
    for _, a in ipairs { '--', '/bin/zsh', '-l', '-i', '-c', "exec '" .. agentlemancer_bin .. "'" } do
      argv[#argv + 1] = a
    end
  end
  local ok, out, err = cli(table.unpack(argv))
  if not ok then return done('split failed: ' .. tostring(err)) end
  local sidebar = move_id or tonumber(out:match '%d+')
  if not sidebar then return done('split gave no pane id: ' .. out) end
  if full then
    -- a plain split leaves the other pane active: focus the sidebar
    local activated, _, activate_err = cli('activate-pane', '--pane-id', sidebar)
    if not activated then return done('placed, not focused: ' .. tostring(activate_err)) end
    return done('plain')
  end
  heal_top_level_split(window, sidebar, done)
end

-- The one sidebar pane anywhere in the mux, hidden workspace included, or nil.
local function find_agentlemancer_sidebar()
  for _, mw in ipairs(wezterm.mux.all_windows()) do
    for _, t in ipairs(mw:tabs()) do
      for _, p in ipairs(t:panes()) do
        local exe = p:get_foreground_process_name()
        if exe ~= nil and (exe:match 'agentlemancer$' or exe:match '/gentle$') then return p end
      end
    end
  end
end

local function toggle_agentlemancer_sidebar(window, pane)
  local function report(outcome)
    if outcome ~= 'plain' and outcome ~= 'sound' and outcome ~= 'healed' and outcome ~= 'healed via span' then
      window:toast_notification('agentlemancer', 'sidebar: ' .. outcome, nil, 4000)
    end
  end
  local sidebar = find_agentlemancer_sidebar()
  if sidebar == nil then return place_sidebar(window, pane, nil, report) end
  for _, info in ipairs(window:active_tab():panes_with_info()) do
    if info.pane:pane_id() == sidebar:pane_id() then
      -- shown in this tab: hide it in its own window in the hidden workspace
      local ok, _, stderr = cli('move-pane-to-new-tab', '--pane-id', sidebar:pane_id(),
        '--new-window', '--workspace', HIDDEN_WORKSPACE)
      if not ok then report('hide failed: ' .. (stderr or '?')) end
      return
    end
  end
  place_sidebar(window, pane, sidebar:pane_id(), report)
end

config.keys = config.keys or {}
table.insert(config.keys, {
  key = 'a',
  mods = 'CTRL|SHIFT',
  action = wezterm.action_callback(toggle_agentlemancer_sidebar),
})
```

**Why agentlemancer starts through `/bin/zsh -l -i -c`.** agentlemancer itself runs `git`, `gh` and,
when it is on `PATH`, `wezterm`, with the `PATH` of its pane. A WezTerm started from a desktop launcher
or the macOS Dock gives a new pane WezTerm's own `PATH`, not the one your `.zprofile` and `.zshrc`
build. A zsh login, interactive shell gives agentlemancer the `PATH` your terminal has. The README's
one-liner starts it the same way.

**What you may see.**

- When the tab's top-left pane spans the tab's full height (a one-pane tab, or panes side by side),
  the toggle makes a plain split and nothing flashes.
- Otherwise the toggle splits the whole tab, which leaves WezTerm's stored tab size wrong, and corrects
  it by resizing the window by one cell and back. A blank pane flashes for up to about a quarter of a
  second, and in a window with several tabs the tab title reads `sleep` meanwhile.
- In a window with another tab whose layout is also out of date, the sidebar can end wider than 40
  columns.
- When a step fails, a toast names it: `sidebar: split failed: …`, `sidebar: hide failed: …`.
  `sidebar: dummy not removed` means a blank pane titled `sleep` stayed in the tab: close it.

The measured timings and costs are in
[wezterm-notes.md](wezterm-notes.md#the-sidebar-toggle-how-it-was-measured).

**If agentlemancer cannot start** (a `config.toml` it refuses, a corrupt `state.json`), it prints why
and waits for Enter before the pane closes.

**If the key does nothing**, a Lua error in the callback is the likely cause: WezTerm shows nothing on
screen and writes the error only to its own log. `gentle doctor`'s "WezTerm config callbacks" section
quotes it from that log.

**To stop the sidebar**, press `q` in it. The next press of the toggle starts a new one.

## The Portal key

Under `[arrivals] mode = "portal"`, Call and Resurrect land agents in the **Portal**, one pane you
designate (see [the mental model](../README.md#the-mental-model) and
[The Portal and the Shadowrealm](cli.md#the-portal-and-the-shadowrealm)). This key makes the focused
pane the Portal, whatever runs in it: an editor, a shell, an agent mid-turn. It only asks WezTerm which
pane is focused; it never touches the pane's contents.

```lua
-- One modifier set per platform: CMD on macOS; on Linux SUPER usually belongs to the window
-- manager, so CTRL|ALT.
local is_mac = wezterm.target_triple:find('darwin') ~= nil
local agentlemancer_mods = is_mac and 'CMD' or 'CTRL|ALT'

-- Replace with what `command -v gentle` prints in your terminal (`cargo install` puts it in
-- ~/.cargo/bin; write the path out, there is no shell here to expand `~`).
local gentle_bin = '/ABSOLUTE/PATH/TO/gentle'

local function designate_portal(window, pane)
  wezterm.background_child_process { gentle_bin, 'portal', tostring(pane:pane_id()) }
  -- The only sign the key fired: no toast means the path above is wrong.
  window:toast_notification('agentlemancer', 'portal set', nil, 4000)
end

config.keys = config.keys or {}
table.insert(config.keys, {
  key = '.',
  mods = agentlemancer_mods,
  action = wezterm.action_callback(designate_portal),
})
```

The key is `CTRL+ALT+.` on Linux and `CMD+.` on macOS; neither is bound in WezTerm's default key table.
`background_child_process` does not wait and reports nothing, so **keep the toast**: a toast that never
appears means the path is wrong. The sidebar also shows which pane was designated the next time it
polls.

Without a key, `gentle portal` in a shell designates the pane it runs in, `gentle portal <pane-id>` any
pane (`wezterm cli list` prints the ids), and `p` in the sidebar picks one.

Set `animation = true` under `[portal]` in `config.toml` (off by default) and the key also draws a
1.5-second ellipse in the pane it designated. It writes to the pane's display only, never to the
program's input.

## The Raise key

`gentle raise <pane-id>` gives the agent Session in that pane a Card
([ADR-0002](adr/0002-hooks-on-disk-state-detection.md)): use it for a Session you buried and want back,
or one agentlemancer never adopted because it was not running when agentlemancer first looked. This
snippet binds it to `CTRL+ALT+SHIFT+.` (`CMD+SHIFT+.` on macOS). Add it after the Portal key's snippet:
it uses that snippet's `gentle_bin` and `agentlemancer_mods`.

```lua
local function raise_pane(window, pane)
  -- Waits for `gentle raise` and shows what it said: which Session it raised, or why it refused.
  local ok, stdout, stderr = wezterm.run_child_process { gentle_bin, 'raise', tostring(pane:pane_id()) }
  local said = ((stdout or '') .. (stderr or '')):gsub('%s+$', '')
  if said == '' then said = ok and 'raised' or 'raise failed silently' end
  window:toast_notification('agentlemancer', said, nil, 5000)
end

-- By physical key: on layouts where SHIFT+. types ':' (German QWERTZ) a character binding never fires.
table.insert(config.keys, {
  key = 'phys:Period',
  mods = agentlemancer_mods .. '|SHIFT',
  action = wezterm.action_callback(raise_pane),
})
-- What SHIFT+. delivers on those layouts, for hosts where the physical binding misbehaves:
table.insert(config.keys, { key = ':', mods = agentlemancer_mods, action = wezterm.action_callback(raise_pane) })
table.insert(config.keys, { key = ':', mods = agentlemancer_mods .. '|SHIFT', action = wezterm.action_callback(raise_pane) })
```

The toast carries the command's own words: the Session it found in that pane and whether it raised
it, or what is missing (the pane holds no agent, holds an agent that has not named a Session yet, such
as a fresh `opencode` before its first message, or holds two Sessions at once). Raising a Session that
already has a Card changes nothing and says so.

## Highlighting the Portal pane

WezTerm has no option that colours or frames one pane differently from its siblings
([wezterm/wezterm#7641](https://github.com/wezterm/wezterm/issues/7641) asks for one), and the sidebar
does not mark the Portal either: it says which pane was designated when the Portal changes, and
`gentle doctor` reports the Portal it remembers.

`inactive_pane_hsb` dims every pane except the active one. WezTerm's active pane is whichever pane
currently has terminal keyboard focus; it changes every time you click or use a pane-navigation key.
That is not the Portal, which stays put, but it makes the pane you are typing in easy to spot:

```lua
config.inactive_pane_hsb = {
  saturation = 0.9,
  brightness = 0.7, -- the default is 0.8; lower makes the active pane stand out more
}
```

## The Lua bridge: raising another window on a Jump

`gentle integration install wezterm` writes one file, `agentlemancer-bridge.lua`, under `wezterm/` in
agentlemancer's config directory (see [Files and uninstall](../README.md#files-and-uninstall)). It shows
the file whole and asks first (`--yes` answers in advance), then prints the two lines to add to your
`.wezterm.lua`, with your path in place of the placeholder:

```lua
local agentlemancer_bridge = dofile('/ABSOLUTE/PATH/TO/agentlemancer-bridge.lua')
agentlemancer_bridge.apply_to_config(config)
```

Reload the configuration. Every handler in the module runs under `pcall`, so an error inside it cannot
break your configuration. What it does:

- **It raises another window on a Jump.** When a Jump's target pane is in another WezTerm window,
  `wezterm cli` can make that pane active but cannot bring its window forward on Wayland. agentlemancer
  then writes a request to its own terminal, `ESC ] 1337 ; SetUserVar=agentlemancer_focus=<base64 of
  "<token>:<pane id>"> BEL`. The module's `user-var-changed` handler activates that pane and calls
  `focus()` on its window, only when the token matches and both the pane that sent the request and the
  pane it names belong to this GUI's own local domain (not a `wezterm connect` client's panes). The
  Jump's flash says `… is active in another window; asked WezTerm to raise that window`; without the
  module it says agentlemancer cannot raise that window
  ([ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)).
- **The token** is 128 random bits (32 hex digits) that install writes into the module, mode `0600`; a
  reinstall keeps it. agentlemancer reads it from the installed module at each request; with no
  readable token it sends no request. It stops bytes printed into a pane (a remote host's output, a
  hostile file) from switching your active pane. Keep the file private: anyone who can read it can ask
  for a raise.
- **On niri**, `focus()` switches the other window's tab but does not raise it; niri's own
  `niri msg action focus-window` does ([ADR-0038](adr/0038-bridge-v3-raises-a-window-on-niri.md)).
  WezTerm cannot name a niri window, so the module can end every window title with WezTerm's window id
  (` ·w<id>`) and find the window by that marker:

  ```lua
  agentlemancer_bridge.apply_to_config(config, { niri_titles = true })
  ```

  WezTerm calls only the first registered `format-window-title` handler. If your configuration has its
  own, leave `niri_titles` out and end your handler with the module's helper, passing the title you
  would have returned (or nothing, for WezTerm's default):

  ```lua
  return agentlemancer_bridge.window_title(tab, pane, tabs, panes, config, title)
  ```

  With marked titles and `NIRI_SOCKET` in WezTerm's environment, a raise runs `niri msg --json windows`
  once (about 6 ms; at most about 0.7 s of WezTerm's GUI thread if niri hangs) and asks niri to focus
  the one window carrying the target's marker; it then calls `focus()` as well. The Jump's flash then
  says whether WezTerm's client reports the pane focused within 4 s, never that the window was raised:
  a client keeps its focused pane when WezTerm loses the OS focus, so no reading proves a window is in
  front.
- **It repairs overlapping panes.** After a pane leaves a tab that holds a top-level split, WezTerm can
  report two panes on top of each other; the sidebar's terminal then claims its neighbours' width. When
  two un-zoomed panes of the focused tab overlap, the module's `update-status` handler widens the window
  by 20 pixels and back 100 ms later, which makes WezTerm recompute every tab. At most once every five
  seconds, never in fullscreen; `status_update_interval` (default 1000 ms, which the module never
  changes) bounds how soon it runs. It resizes a window, never a pane or a process.

Casting (arm a Card with a second click or `ctrl-t`, then click any pane) works without the module.
The module keeps no record of focus; agentlemancer reads focus from `wezterm cli list-clients`.

`gentle doctor`'s `== Integration (wezterm) ==` section reports the module file:

| Reading | Meaning | What to do |
|---|---|---|
| `absent` | no module at the install path | install it, if you want the bridge |
| `present, bridge v6, matches this build` | this build's module | nothing |
| `bridge vN — outdated` | a module an older agentlemancer wrote | `gentle integration install wezterm`, then reload WezTerm's configuration |
| `differs` | not this build's bytes and not an older version: a hand edit, a newer agentlemancer's module, or a file agentlemancer did not write | `gentle integration install wezterm` rewrites a file that carries agentlemancer's marker (it shows the new file and asks first) and refuses one that does not: move that file away first |
| `could not be read` | a directory, a permission problem, or a special file at that path | fix or remove what is in the way |

It also prints a fixed `polling: available` row. It never claims the bridge is loaded: a matching file
does not prove WezTerm loaded it. `gentle integration uninstall wezterm` removes the one file, only if
it is agentlemancer's. How the module got here, version by version, is in
[wezterm-notes.md](wezterm-notes.md#the-lua-bridge-how-it-grew).

## Going to a worktree: what ranks the picker

`enter` on a worktree row goes there. With no pane in that worktree it opens a **new tab** running
WezTerm's own default program (`wezterm cli spawn --cwd <folder>`: your shell, never an agent). With one
pane it activates that pane, or Calls it back from the Shadowrealm. With two or more it opens a
picker: places grouped by window and tab, then `＋ new tab here` and `＋ in the Portal`
([ADR-0031](adr/0031-projects-and-worktrees-observed-from-git.md)).

The picker preselects the place you **focused most recently**. agentlemancer numbers focus changes in
the order it sees them, in memory only, from the focus reading each pass takes (`wezterm cli
list-clients`). A change in another window or tab is seen at most once per pass. A pane the latest pass
does not list is forgotten ([ADR-0033](adr/0033-the-cockpit.md)), which keeps the toggle's short-lived
1-row pane out of the ranking; a pane opened and focused before the next pass lists it is ranked from
that pass's reading.

When no reading has named any of the places, the first place in window, tab, pane order is
preselected and the picker's footer says `tab order — no focus seen yet`. Nothing about focus is
written to disk; a restart starts the numbering over.

## Uninstall

1. Press `q` in the sidebar. A hidden sidebar is in the `agentlemancer-hidden` workspace: `wezterm cli
   list` shows its pane id, and `wezterm cli kill-pane --pane-id <id>` ends it.
2. Delete the snippets you added from `~/.wezterm.lua`: the toggle, the Portal and Raise keys, and the
   bridge's two lines.
3. `gentle integration uninstall wezterm` removes the bridge module.

The rest of agentlemancer's files are listed in [Files and uninstall](../README.md#files-and-uninstall).
