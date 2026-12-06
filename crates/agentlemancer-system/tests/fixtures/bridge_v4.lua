-- agentlemancer bridge v4
-- Focus feed: one JSON line per change of a focused window's active pane.
-- Geometry heal: two panes of the focused tab reported on top of each other
-- (WezTerm's top-level-split defect, agentlemancer docs/wezterm.md) are healed by
-- nudging the window one step wider and back, which makes the GUI recompute
-- every tab from its true size. Never in fullscreen, at most once per 5 s.
-- Focus request: agentlemancer sets the user variable agentlemancer_focus to a pane id
-- when it Jumps to a pane in another window; that pane is activated and its
-- GUI window raised. Any other variable or value is ignored.
-- Window titles (opt-in, for niri): apply_to_config(config, { niri_titles = true })
-- or agentlemancer_bridge.window_title(...) in your own format-window-title handler
-- ends each title with " ·w<window id>". With NIRI_SOCKET set, the raise then
-- also asks niri to focus the window whose title carries the target's marker.
local wezterm = require 'wezterm'
local M = {}

local AGENTLEMANCER_FEED_FILE = __AGENTLEMANCER_FEED__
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
        local pane_id = window:active_pane():pane_id()
        local tab = window:active_tab()
        local tab_id = tab:tab_id()
        local window_id = window:window_id()
        if pane_id ~= wezterm.GLOBAL.agentlemancer_bridge_last_pane then
          local at = os.time() * 1000
          local line = string.format('{\"v\":1,\"kind\":\"focus\",\"pane\":%d,\"tab\":%d,\"window\":%d,\"at\":%d}\n', pane_id, tab_id, window_id, at)
          local file = io.open(AGENTLEMANCER_FEED_FILE, 'a')
          local wrote = false
          local closed = false
          if file then
            wrote = file:write(line)
            closed = file:close()
          end
          if wrote and closed then
            wezterm.GLOBAL.agentlemancer_bridge_last_pane = pane_id
          end
        end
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
      if name == AGENTLEMANCER_FOCUS_VAR and type(value) == 'string' and #value <= 15 and value:match('^%d+$') then
        local target = wezterm.mux.get_pane(tonumber(value))
        if target then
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
      end
    end)
  end)
end

return M
