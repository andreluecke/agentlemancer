# WezTerm notes: measurements and history

This file records what was measured about WezTerm while agentlemancer was built, the sidebar designs
that were replaced and why, and how the Lua bridge grew. Every entry is dated and names the WezTerm
build it was measured on. It is a record, not instructions: to set WezTerm up, read
[wezterm.md](wezterm.md). An entry is not deleted when a newer WezTerm changes the answer; a newer,
dated entry is added, because agentlemancer cannot know which build a given user runs.

Words used below:

- **The sidebar toggle** is the binding in [wezterm.md](wezterm.md#open-and-toggle-the-sidebar).
- **A top-level split** is `wezterm cli split-pane --top-level`: it splits the whole tab at its root,
  not one pane. **A plain split** splits one pane.
- **The heal** is what makes WezTerm recompute a tab's layout from the true window size: a window
  resize.
- **A private mux** is a `wezterm-mux-server` on its own socket with a temporary `HOME`, never the GUI
  in use. "Headless" means no GUI was attached.
- **The maintainer** is this project's maintainer; several entries were measured on their own WezTerm
  GUI and configuration.
- **J** numbers (J38, J65, …) name end-to-end journeys in `crates/agentlemancer-e2e/tests/`; search for
  the number to find the test.

## WezTerm builds

The end-to-end suite was last green, in full, on nightly `20261108-035604-458a100c` (2026-11-16, in
`docker/e2e.Dockerfile`'s image, which prints the resolved build into its log so a red run names the
version that produced it). The last tagged release, `20240203-110809-5046fc22`, has been neither
tested nor supported since 2026-08: the suite has run only on nightly since then.

One measured difference between the two: on `20240203`, `wezterm cli split-pane --move-pane-id` within
one tab fails and leaves the pane running but missing from `wezterm cli list`; nightly moves it cleanly
([2026-08-11](#2026-08-11--nightly-20260810-043511-e723cf50-no-longer-orphans-a-same-tab---move-pane-id)).
agentlemancer never makes that call on any build
([ADR-0005](adr/0005-focus-slot-shadowrealm-and-refusal-hints.md)).

Nightly is a moving target: an upstream change can alter behaviour with no change in agentlemancer.
The snippets in [wezterm.md](wezterm.md) were written against `wezterm.org`'s Lua reference
(`SplitPane`, `action_callback`, `run_child_process`, `background_child_process`,
`toast_notification`, the `Pane`/`Window`/`wezterm.mux` objects) and against the `wezterm cli`
sequences this project's end-to-end tests check on a real WezTerm
(`crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs`). Where a snippet depends on a measured
behaviour, the entries below say what was measured; those are the places to look first if a future
nightly behaves differently.

## The sidebar toggle: how it was measured

The toggle in [wezterm.md](wezterm.md#open-and-toggle-the-sidebar) is the one
[ADR-0033](adr/0033-the-cockpit.md) settles on: stock WezTerm, no patch, measured in a real GUI on niri
on WezTerm `20260917`.

**Which tab shape takes which branch, and why** (measured):

- **The top-left pane spans the tab's full height**: a one-pane tab, `X|(Y/Z)`, or a tab whose
  sidebar was placed by this toggle (the sidebar is then itself the full-height top-left pane). The
  toggle makes a **plain `split-pane --left --cells 40`** of that top-left pane. The new pane is full
  height by construction, and the tab is sound at once: no heal, and a later zoom of agentlemancer is
  full width. A plain split leaves the old content's neighbour active (measured), so the toggle
  activates the sidebar afterwards, as a `--top-level` split already does.
- **Otherwise**, `(X|W)/Y`, where the top-left pane is half the tab's height: a plain split of it
  would give a half-height sidebar, so the toggle splits with **`--top-level`**, the only form that
  gives a full-height column there. A `--top-level` split leaves the tab's stored size stale (the
  layout tree is wider than the window), so the toggle follows it with the **dummy-zoom heal**: a
  1-row dummy pane under agentlemancer, zoomed while the window is nudged one cell wider and back, so
  WezTerm recomputes the tab from the true window size; then the dummy is killed.

**Why the toggle calls the CLI, not `pane:split`.** An earlier version of the toggle used the Lua method
`pane:split { ..., top_level = true, ... }`. Measured on WezTerm `20240203`, `pane:split` silently
**ignores** `top_level`: the pane opened beside the active pane, half of it, not as a sidebar, with no
error, no Lua exception and nothing in the GUI log. On nightly `20260810-043511-e723cf50` it honours
`top_level` (measured 2026-08-11, below). The toggle still goes through `wezterm.run_child_process`
calling `wezterm cli`, because `split-pane --move-pane-id` is the only way to move a pane *into* a
split, and the placement and heal were measured in that form.

**A callback that throws fails silently.** Measured on WezTerm `20240203`: `wezterm.mux.get_pane`
throws for a pane id the mux no longer knows ("pane id N not found in mux") rather than returning
nil, and a throwing callback kills the keypress with nothing on screen. The only trace is an `ERROR`
line and a Lua traceback in WezTerm's own GUI log, which `gentle doctor`'s "WezTerm config callbacks"
section quotes. The toggle calls `get_pane` only under `pcall`, for the pane it has just placed.

**How the snippet differs from the measured sequence.** The toggle is the placement and heal measured
for ADR-0033, in the same order. The measurement's trace calls are dropped, its globals are locals,
the spawn argv is inlined, every outcome except the four healthy ones (`plain`, `sound`, `healed`,
`healed via span`) is toasted, and every result the measured version discarded is checked: a CLI
binary that cannot be started, each refused `split-pane`, `zoom-pane`, `activate-pane` and `kill-pane`
(with WezTerm's reason), a split that names no pane, a placed sidebar that is already gone, the span
resize and the final width restore timing out, and a killed dummy still in the tab after the 1000 ms
poll bound. Each is named in the outcome, so a heal that did not finish cleanly is never reported as
healthy: `healed, window width not restored` and `dummy not removed` are toasted like `split failed`.
The checks run only after the step they check, so the measured split, zoom, resize, kill and restore
sequence is unchanged. The hide branch and the sidebar search are the ones measured in the
maintainer's own configuration.

**What the heal costs, and where it stops** (measured):

- **A visible blank flash** on a `--top-level` placement: a blank, tab-sized pane with a block
  cursor at its top left, ~60–260 ms on screen. The heal takes 227–434 ms end to end in a visible,
  focused window (125–234 ms hidden). The plain branch has no heal and no flash.
- **In a multi-tab window the tab title reads `sleep`** for that moment (the zoomed dummy runs
  `/bin/sleep`).
- **One column is lost** if the dummy dies before the second resize lands (the tree ends one cell
  narrower than the window).
- **A second stale tab in the same window** (one a heal never ran in) becomes an overrun when the
  window is nudged; the heal then resizes the window to the tree's span while the dummy is zoomed,
  which ends sound but leaves agentlemancer wider than 40 columns (39, 60 or 80 in the three runs). A
  span wider than the output could still be clamped by the compositor (not measured).
- **Bounded**: every wait polls the GUI's own state every 10 ms with a 1000 ms deadline; a resize
  that never lands (a window the compositor will not resize) kills the dummy anyway, leaving the
  layout as it was. The worst-case flash is then about 2 s (two deadlines), plus up to 1 s waiting
  for the killed dummy to leave the tab. If the mux refuses the kill, or the dummy is still in the
  tab at that deadline, the toggle toasts `dummy not removed` rather than a healthy outcome: the
  zoomed blank `sleep` pane then stays until you close it (or until its hour-long `sleep` ends).
  If the compositor does not return the window to its saved width within the last deadline, the
  outcome carries `window width not restored` and is toasted; the window then stays at the width
  it reached.
- **Fullscreen heals too** (`set_inner_size` still changes WezTerm's dimensions there), so there is
  no fullscreen skip.
- **A focus reading for the dummy.** In a focused window `wezterm cli list-clients` can name the
  dummy pane for a moment, and a reading can name it for up to about 1 s after it is gone. The next
  accepted tick forgets every pane its own list does not hold, so the dummy keeps no go-to ranking
  number (ADR-0033); the bridge records nothing (since v5 it keeps no focus feed).

History: a 2026-08-10 field report found the move half of an earlier form of this toggle fragile
(`No space for split!!!` on `--top-level` moves after a few unhealed departures, silently, since
the move was fire-and-forget) and recommended spawn/kill instead, with `wezterm cli kill-pane
--pane-id`. The per-tab choice and the heal above retire that recommendation: in the measured runs
both spawn and move-in ended sound, in every tab shape tried.

## Superseded sidebar designs

Each of these was offered as a sidebar binding once. They are kept so the measurements below can be
read against the design they measured. The recommended toggle is in
[wezterm.md](wezterm.md#open-and-toggle-the-sidebar).

### A declarative `SplitPane` binding

The guide's first snippet until 2026-12-03:

```lua
config.keys = config.keys or {}
table.insert(config.keys, {
  key = 'a',
  mods = 'CTRL|SHIFT',
  action = wezterm.action.SplitPane {
    direction = 'Left',
    size = { Cells = 40 },
    top_level = true, -- split the whole tab, not the focused pane
    command = { args = { '/ABSOLUTE/PATH/TO/agentlemancer' } },
  },
})
```

Why it was replaced:

- **It opens a new sidebar on every press and never hides one.** Nothing finds an existing sidebar.
- **`top_level` in an already-split tab** is the shape that loses 41 columns when the sidebar is closed
  ([2026-08-11](#2026-08-11--nightly-20260810-043511-e723cf50-leaks-41-columns-per---top-level-toggle))
  and that reports a terminal size wider than the sidebar's room
  ([2026-09-08](#2026-09-08--the-bridges-live-smoke-a-banish-out-of-a---top-level-tab-inflates-the-sidebar-two-defences)).
  In a one-pane tab neither happens. Lua's `pane:split` ignored `top_level` on `20240203` and honours it
  on nightly `20260810-043511-e723cf50`; the declarative `SplitPane` action was never measured on its
  own on either build.
- **Three or more top-level panes in one tab** overlapped through `wezterm cli --top-level` (see
  [ADR-0004](adr/0004-arrivals-placement-call-as-move-banish-as-sigterm.md)'s "Corrected 2026-08-08"
  note). One sidebar plus your panes is two top-level panes; it is a risk only when more `top_level`
  splits are stacked on it.
- **It execs agentlemancer directly**, without `/bin/zsh -l -i -c`. agentlemancer then runs `git`, `gh`
  and `wezterm` with WezTerm's own `PATH`, which on a WezTerm started from a desktop launcher or the
  macOS Dock is not the one your shell startup files build. The command must be an absolute path for
  the same reason. The agents were never affected: agentlemancer starts every agent through `/bin/zsh -l
  -i -c` itself ([ADR-0010](adr/0010-login-shell-spawn-resolution.md)).

### One sidebar per tab

A fresh agentlemancer per tab, spawned and killed independently. It costs one poll loop per open
sidebar. It is supported, not just tolerated: `state.json`'s writer is safe to share across instances
(atomic temporary file plus rename, no partial writes), and concurrent edits resolve last-write-wins
with the losing instance's file watcher reconverging promptly. Its `--top-level` spawn has the leak
and inflation costs of the entries below in an already-split tab, which the recommended toggle's heal
avoids.

```lua
local wezterm_bin = '/ABSOLUTE/PATH/TO/wezterm'
local agentlemancer_bin = '/ABSOLUTE/PATH/TO/agentlemancer'

local function spawn_agentlemancer_here(window, pane)
  local ok, _, stderr = wezterm.run_child_process {
    wezterm_bin, 'cli', 'split-pane',
    '--top-level', '--left', '--cells', '40',
    '--pane-id', tostring(pane:pane_id()),
    '--', '/bin/zsh', '-l', '-i', '-c', "exec '" .. agentlemancer_bin .. "'",
  }
  if not ok then
    window:toast_notification('agentlemancer', 'sidebar spawn failed: ' .. stderr, nil, 4000)
  end
end

-- Kills the tab's sidebar by pane id and gives each other pane back the width it had.
local function kill_agentlemancer_here(window, pane)
  local victims, others = {}, {}
  for _, info in ipairs(window:active_tab():panes_with_info()) do
    local exe = info.pane:get_foreground_process_name()
    if exe and (exe:match 'agentlemancer$' or exe:match '/gentle$') then
      table.insert(victims, info.pane:pane_id())
    else
      table.insert(others, { id = info.pane:pane_id(), cols = info.pane:get_dimensions().cols })
    end
  end
  if #victims == 0 then
    return false
  end

  for _, id in ipairs(victims) do
    wezterm.run_child_process { wezterm_bin, 'cli', 'kill-pane', '--pane-id', tostring(id) }
  end

  for _, keep in ipairs(others) do
    local now = nil
    for _, info in ipairs(window:active_tab():panes_with_info()) do
      if info.pane:pane_id() == keep.id then
        now = info.pane:get_dimensions().cols
      end
    end
    if now and now > keep.cols then
      wezterm.run_child_process {
        wezterm_bin, 'cli', 'adjust-pane-size',
        '--pane-id', tostring(keep.id), '--amount', tostring(now - keep.cols), 'Left',
      }
    end
  end
  return true
end

config.keys = config.keys or {}
table.insert(config.keys, { key = 'a', mods = 'CTRL|SHIFT', action = wezterm.action_callback(spawn_agentlemancer_here) })
table.insert(config.keys, { key = 'a', mods = 'CTRL|SHIFT|ALT', action = wezterm.action_callback(kill_agentlemancer_here) })
```

What the kill half records:

- **Kill by pane id, never `window:perform_action(CloseCurrentPane, info.pane)`.** An earlier version
  used `CloseCurrentPane`, and on a real machine (2026-08-25), with focus in another pane, it closed the
  *focused* pane and the sidebar survived, absorbing its width. `wezterm cli kill-pane --pane-id`,
  measured in a private mux, killed the intended pane while a different pane was active.
- **Collect the ids before killing anything**, because closing a pane changes the list being
  iterated.
- **Record the other panes' widths first.** WezTerm does not remember the proportions before a split:
  measured, two equal panes (59/60 of 120) became 38/81 after a 40-cell sidebar was added and removed,
  all the freed columns going to one neighbour. `adjust-pane-size` puts them back.
- **Match both binary names.** Until 2026-12-03 the kill matched only `agentlemancer$`, so a sidebar
  started as `gentle` survived it; the snippet above matches `/gentle$` too, as the toggle's search
  does.

### The window-nudge toggle (2026-09-04)

The toggle written the day the GUI heal was found
([Follow-up 3](#follow-up-3--the-leak-heals-on-a-window-resize-gui-measured-live-full-height-is-reachable-after-all)),
replaced by the per-tab toggle of [ADR-0033](adr/0033-the-cockpit.md). It kept one sidebar, remembered
by pane id in `wezterm.GLOBAL`:

- **Hide** (the sidebar is in the focused tab): `wezterm cli move-pane-to-new-tab --new-window
  --workspace agentlemancer-hidden`, then a nudge of the window it left: 20 px wider, and back 100 ms
  later, skipped in fullscreen.
- **Show** (it is elsewhere): `split-pane --move-pane-id <sidebar> --pane-id <focused pane> --top-level
  --left --cells 40`, then the same nudge of the window it came from, unless that was the hidden
  workspace's window, which closes itself once empty.
- **Start** (no sidebar known, or its pane gone): a new top-level split running agentlemancer through
  `/bin/zsh -l -i -c`.

It was measured end to end on the maintainer's GUI the same day: full height, no leak, across tabs,
and it ran in the maintainer's configuration afterwards. Its known costs: the hidden sidebar keeps
running and polling (which is also what makes showing it instant); one window jiggle per departure;
no nudge when a pane other than the sidebar left a top-level tab, which is how the 2026-09-08
inflation stayed on screen; and the design rests on WezTerm's resize path staying the full
recomputation it was at HEAD on 2026-09-04. Its code was removed from these notes on 2026-12-03: it
called a spawn helper that no other snippet defined, so it did not run when copied.

## The Portal and Raise keys: how they were chosen

- **2026-08-09, absolute paths.** `wezterm.background_child_process` and `wezterm.run_child_process`
  exec the program directly, with no shell, so no `.zshrc`, no `.zprofile` and none of the `PATH`
  they export. The `PATH` a callback inherits is WezTerm's own, which on a macOS WezTerm started from
  Finder or the Dock is the bare system one. A bare `'gentle'` there was not found, the callback did
  nothing, and the only symptom was a key that never designated anything. This is why every snippet
  spells binaries as absolute paths, `wezterm` included, and why the Portal key keeps its toast:
  `background_child_process` reports nothing either way
  ([ADR-0007](adr/0007-arrival-integrity-spawn-receipts-auto-designation.md)).
- **2026-08-10, the Raise key by physical key.** On a German QWERTZ layout `SHIFT+.` types `:`, so
  `{ key = '.', mods = 'CMD|SHIFT' }` never fired and the raw `:` reached the pane. `phys:Period` names
  the key's position and works on every layout; the `:` bindings cover hosts where the physical
  spelling misbehaves. The unshifted Portal key is unaffected: unshifted `.` is the same character on
  these layouts.
- **The Raise key waits for `gentle raise`.** With `background_child_process`, `gentle raise`'s
  refusals ("this opencode has not named its Session: send it one message…") were thrown away, and the
  maintainer's report was "I press the key and nothing happens". `run_child_process` waits for the
  command, which answers in well under a second, and the toast shows its words.
- **The modifiers.**

  | | macOS | Linux |
  |---|---|---|
  | Portal | `CMD+.`: free in WezTerm; macOS claims Cmd+. as "cancel" only inside its own dialogs | `CTRL+ALT+.`: free in WezTerm's default key table; `SUPER` usually belongs to the window manager (niri, GNOME, KDE). A suggestion, not a measurement |
  | Raise | `CMD+SHIFT+.`, by physical key | `CTRL+ALT+SHIFT+.`, by physical key |
  | Why not the other modifier | Option: on non-US layouts (German especially) Option composes characters (Option+. types "…", and Option is how `[ ] { } \| ~ @` are typed at all), so treating it as a plain modifier (`send_composed_key_when_left_alt_is_pressed = false`) would break everyday typing | `CTRL+SHIFT+<key>`: WezTerm's own defaults live there (`CTRL+SHIFT+F` is Search, `CTRL+SHIFT+P` the palette) |
  | Avoid | `CMD+F` (WezTerm's Search), `CMD+SHIFT+F` (project search in most editors), dead keys like `^` on German layouts (they wait to compose accents; bindings on them are unreliable) | the same dead keys, and whatever your window manager binds |

- **Font zoom on non-US layouts** (an aside found while choosing keys). WezTerm's default font-zoom-in
  binds `CMD+=` on macOS and `CTRL+=` on Linux, a US-layout assumption (`+` is Shift+`=` there). On
  layouts where `+` is its own key (German), zoom-in never fires while zoom-out works. One binding
  fixes it:

  ```lua
  table.insert(config.keys, { key = '+', mods = wezterm.target_triple:find('darwin') and 'CMD' or 'CTRL', action = wezterm.action.IncreaseFontSize })
  ```

- **A Portal name in the status bar: possible in WezTerm, not wired.** A pane can hand key/value state
  to the GUI with an OSC 1337 `SetUserVar` sequence; Lua reads it with `pane:get_user_vars()`, and
  setting one fires `update-status`, where `window:set_right_status()` could show "portal: pane 12"
  (`wezterm.org/config/lua/pane/get_user_vars.html`,
  `wezterm.org/config/lua/window-events/update-status.html`). Nothing emits that sequence from the
  Portal pane: agentlemancer does not write into other programs' panes
  ([ADR-0001](adr/0001-external-observer-not-terminal-host.md)), and the pane's own program has no
  reason to know it was designated.

## The Lua bridge: how it grew

The module `gentle integration install wezterm` writes is described as it is today in
[wezterm.md](wezterm.md#the-lua-bridge-raising-another-window-on-a-jump). Its versions:

- **2026-09-08, the geometry heal** ([ADR-0025](adr/0025-the-lua-bridge.md)'s addendum). The first
  module appended one JSON line to `<data_dir>/bridge/focus.jsonl` whenever the active pane changed,
  which fed the first cast through the bridge (left-click a Card, then click a pane). After that cast
  inflated the sidebar
  ([2026-09-08](#2026-09-08--the-bridges-live-smoke-a-banish-out-of-a---top-level-tab-inflates-the-sidebar-two-defences)),
  its `update-status` handler also began to heal: when two un-zoomed panes of the focused tab report
  rects that intersect, it nudges the window 20 px wider and back 100 ms later, the one thing measured
  to make the GUI recompute every tab
  ([Follow-up 3](#follow-up-3--the-leak-heals-on-a-window-resize-gui-measured-live-full-height-is-reachable-after-all)).
  A module from before then lacks the heal. Today `gentle doctor` reads any agentlemancer module with
  an older version line as `outdated` and any other file that is not this build's bytes as `differs`.
- **2026-10-18, v2, raising another window** ([ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)).
  On Wayland (niri, measured) `wezterm cli activate-pane` makes a pane in another window active but
  cannot bring that window forward
  ([2026-10-18](#2026-10-18--activate-pane-cannot-raise-another-window-on-niri-guiwindowfocus-from-user-var-changed-can)).
  agentlemancer began writing `ESC ] 1337 ; SetUserVar=agentlemancer_focus=<base64 of the pane id> BEL`
  to its own terminal, and the module's `user-var-changed` handler activated that pane and called
  `focus()` on its GUI window. A v1 module read `outdated`.
- **2026-10-18, v3, niri** ([ADR-0038](adr/0038-bridge-v3-raises-a-window-on-niri.md)). On niri,
  v2's `focus()` switched the other window's tab but did not raise it, while `niri msg action
  focus-window --id N` does. v3 added the ` ·w<id>` title marker and the niri call.
- **2026-11-13, v5, no focus feed and local panes only** ([ADR-0025](adr/0025-the-lua-bridge.md)'s
  amendment). The focus feed was removed: the ids the GUI's Lua sees are local to the GUI, and in a
  `wezterm connect` client they are not the ids `wezterm cli` reports, so the cockpit's only source of
  a focused pane is `wezterm cli list-clients`. For the same reason the raise handler acts only when
  both the pane that sent the request and the pane it names answer `get_domain_name() == 'local'`.
- **2026-12-03, v6, the per-install token** (the 2026-12-03 amendments of
  [ADR-0025](adr/0025-the-lua-bridge.md) and [ADR-0036](adr/0036-bridge-v2-raises-another-window-on-jump.md)).
  Setting a user variable takes only printed bytes, so through v5 a remote host's output over `ssh`, a
  `cat` or `curl` of a hostile file, or an agent echoing fetched text could write the escape into a
  local pane and switch the active pane under your keystrokes. The request now carries a token only
  the installed module and agentlemancer know.

## Field reports

Findings measured against a real WezTerm, each stamped with the build it was measured on. Nothing
here is a snippet; it is the evidence the snippets and agentlemancer's own guards rest on.

### 2026-08-11 — nightly `20260810-043511-e723cf50` no longer orphans a same-tab `--move-pane-id`

**What changed.** `wezterm cli split-pane --move-pane-id <p> --pane-id <anchor> …` where `<p>` is
**already in the anchor's tab** used to be a hazard: on `20240203-110809-5046fc22` it exits
non-zero ("invalid `pane_index` …; cannot split!") **and tears `<p>` out of its tab anyway** — the
pane keeps running and stays addressable by id, but it vanishes from `wezterm cli list`. That is
"the orphan" of ADR-0005, and the reason `agentlemancer_system::wezterm`'s `GuardedMove` makes the
invocation unspellable. On nightly `20260810-043511-e723cf50` the same call simply **works**: it
exits 0, prints the moved pane's own id, and performs a real move inside the tab.

**Measured, in a private headless mux server on its own socket** (never the running GUI), panes
`1` and `2` sharing tab `3`, `1` moved with `2` as the anchor:

```text
$ wezterm cli split-pane --move-pane-id 1 --pane-id 2 --right
exit=0  stdout="1"  stderr=""

# before                              # after
pane 1 tab 3 left 0  cols 49          pane 2 tab 3 left 0  cols 49
pane 2 tab 3 left 50 cols 50          pane 1 tab 3 left 50 cols 50

$ wezterm cli get-text --pane-id 1    # exit=0 — nothing was orphaned; nothing was lost
```

The two panes swapped places: a genuine move, not a no-op and not a refusal. Adding `--top-level`
changes nothing (same exit 0, same swap), and the *founding*-anchor shape production actually
emits — re-moving a pane anchored at the pane that created the tab — remains a silent, harmless
no-op on both builds, exactly as before.

**What this does NOT change.** agentlemancer's guard stays exactly as it is. Users still run
`20240203` builds, agentlemancer has no way to know which build the mux server on the other end of
`wezterm cli` is, and the failure mode on the older one is the single worst thing this program can
do: a live agent's pane, still running, that the sidebar can no longer see. A defence that is
unnecessary on one build and load-bearing on another is kept.

**Where this is pinned.** `crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs`'s
`spike_q5b_..._orphans_on_2024_and_moves_on_nightly` accepts either measured build, says which one
it observed, and **fails on a third, unknown behaviour** — `Harness::same_tab_move` is the one
place the known answers are enumerated. `investigate_overlay.rs`'s
`q5b_the_orphan_shape_needs_a_non_founding_anchor` needs the orphan to exist in order to contrast
it with production's anchor, so on a build without the hazard it skips that half loudly, in the
measured words, and still runs production's own shape in full.

### 2026-08-11 — nightly `20260810-043511-e723cf50` leaks 41 columns per `--top-level` toggle

Reproduced headless in a private mux, starting from two 89-column panes in a 179-column tab:
every spawn/remove cycle of a `split-pane --top-level --left --cells 40` sidebar loses exactly
41 columns (40 cells + divider) of tab content width for good — dead space accumulates on the
right until `Error: No space for split!`. Isolation, each in its own 4-5 cycle run: the reflow
nudge is innocent (identical with and without); the removal verb is innocent (`kill-pane`,
self-exit, and `move-pane-to-new-tab` all leak identically); Lua `pane:split{top_level=true}`
leaks the same way — so the culprit is `--top-level` itself, and only in an **already-split**
tab (a single-pane tab restores perfectly, which is why a plain agentlemancer+one-pane tab never
shows it). A plain `--left --cells 40` split never leaks and restores the layout exactly.

Two side facts from the same run: Lua `pane:split` **honours `top_level` on this nightly**
(the 20240203 silent drop is fixed), and the overlap artifact (new pane momentarily reporting
the whole region's width — the text-bleed the nudge worked around) is **still live on nightly
but only for `--top-level`**; a plain split reports `40x45` immediately. Consequence: the
sidebar toggle (the guide's snippet and the maintainer's own configuration) then split **without**
`--top-level` from the tab's top-left pane, and the nudge was retired. Known cost: in a tab whose
left column is split vertically the sidebar was only as tall as the top-left pane (the 2026-09-04
entry below takes this up). The defect is WezTerm's: removing a top-level split node from a tab whose
root was already a split does not return the columns to the tab. This project files no upstream
request ([ADR-0025](adr/0025-the-lua-bridge.md)); Follow-up 3 below names the source lines.

### 2026-09-04 — a full-height sidebar is reachable: the `--top-level` leak is a *close* cost, not an *open* cost

Filed against the maintainer's own report — "when I have multiple panes vertically stacked and I open
agentlemancer, it only splits the pane at the top; it should open like a sidebar, i.e. with the full
height." Measured headless in a private mux on the same nightly as the entry above
(`20260810-043511-e723cf50`), every reading waited on state rather than slept, in the reported
geometry: a 179x50 tab holding **three vertically stacked panes**.

**What each split does in that shape.**

| split | sidebar geometry | on close |
|---|---|---|
| plain `--left --cells 40` (what the config does today) | `40x24` — only the top pane's height | restores exactly, no leak |
| `--top-level --left --cells 40` | `40x50` — **the full tab height** | leaks 41 columns per cycle |

So `--top-level` already produces exactly the sidebar the report asks for. The height is not the
problem; the *close* is.

**The leak, re-measured and sharper than the entry above.** Span of the tab's used width across
open/close cycles, from a 179-column baseline: `179 → 179 → 138 → 97 → 56 → "Error: No space for
split!"`. The first cycle restores perfectly; every cycle after it costs exactly 41 columns (40
cells + divider), and **the fourth toggle makes the tab unusable**. Identical in the two-pane
side-by-side shape of the 2026-08-11 entry, so the shape does not matter.

Three further facts, each of which closes off a workaround:

- **The leak is fixed at the width the split was *born* with, not the width it holds at close.**
  Three strategies were run to six cycles each in their own fresh mux server — close directly;
  shrink the sidebar to 1 column first (verified: it really is `1x50` at close); grow the
  neighbour instead — and all three produced *byte-identical* loss: `0, 41, 82, 123, refused`.
- **`adjust-pane-size` cannot reclaim the dead columns.** It redistributes the divider inside the
  surviving region and never grows the region: after a leak to 96 of 179, growing either pane by
  60 in either direction left the total at 96 both times.
- **The loss is at the *window* level, not the tab's.** A tab spawned fresh into the same window
  after a leak started at a span of 15, not 179 — so opening a new tab is not an escape hatch.

**The remedy: never destroy the pane.** Since the cost is paid on close, a toggle that *hides*
instead of closing pays nothing. Two were measured over eight cycles each:

- **`adjust-pane-size` between 40 and 1 column** — span stayed 179 on every one of eight cycles,
  the sidebar returned to exactly `40x50` each time, and the final layout was pristine (three
  stacked panes at 138 columns, zero dead space).
- **`zoom-pane` on a neighbour** — also leaked nothing, but its hidden state is invisible to
  `wezterm cli list` (the pane keeps reporting `40x50`), and zoom hides *every* other pane in the
  tab, not just the sidebar. The resize toggle is the better instrument.

**Verified with a real agentlemancer, not a shell.** A release `agentlemancer run` in a full-height
top-level sidebar, private `$HOME`/`$XDG_*`/`$AGENTLEMANCER_DATA_DIR`, survived eight
squeeze-to-1-column-and-back cycles: the pane stayed alive throughout, the tab never lost a
column, and the sidebar rendered correctly at 40 columns afterwards (`no Raised Sessions`).

**Known costs of the remedy.** The hidden state is a 1-column sliver,
not an absent pane; agentlemancer keeps running — and keeps polling — while hidden, which is a change
in kind from a toggle that kills it; the first open still uses `--top-level`, so a user who
genuinely closes the sidebar rather than hiding it still pays 41 columns that one time; and all of
this is headless — the GUI is unmeasured, though the 2026-08-11 entry was headless too and matched
the live report.

**Incidental, and it is a finding of its own**: the first attempt to run agentlemancer in this fixture
passed a bad flag, and WezTerm closed the pane the instant the process exited — the refusal was
unreadable, exactly the failure a `config.toml` refusal in an exec-spawned pane had then. The
fixture only became able to see it by wrapping the launch in a shell that outlives it, which is the
same remedy the project then planned for that refusal.

#### Follow-up the same day — cross-tab, and the minimum pane width

Four further questions, all measured in the same fixture with two tabs of three stacked panes each.

**A pane cannot be narrower than 1 column.** `adjust-pane-size Left` with `--amount` 39, 60 and 200
all bottom out at exactly `1x50`. **Width 0 is unreachable**, so a "hidden" sidebar is always a
one-column sliver, never absent.

**A sidebar can be moved into whichever tab you are in**, at full height, with
`split-pane --move-pane-id <sidebar> --pane-id <that tab's pane> --top-level --left --cells 40`.
It is one pane and one process moving, which makes the singleton property structural rather than
something the config has to police.

**But leaving a tab costs that tab exactly what closing would.** Five round trips between two tabs,
`--top-level` at each landing: tab1 `179 → 179 → 138 → 97 → 56`, tab2 `179 → 179 → 138 → 97`, and
the fourth trip was refused with `No space for split!`. **Both** tabs degrade, 41 columns per
departure after the first. Moving a top-level sidebar is exactly as destructive as closing it.

**A plain (non-`--top-level`) move leaks nothing.** The identical fixture with `--left --cells 40`
in place of `--top-level --left --cells 40` ran **ten moves** with both tabs pinned at span 179 and
both final layouts at zero dead space. The sidebar is `40x24` throughout — the top pane's height,
not the tab's.

**The trade.** On this nightly you may have any two of these three:

| approach | full height | follows you across tabs | leak |
|---|---|---|---|
| plain split, one tab (today's config) | no — `40x24` | no | none |
| plain split + `--move-pane-id` | no — `40x24` | **yes** | **none**, 10 moves clean |
| `--top-level`, hidden by resizing 40↔1 | **yes** — `40x50` | no | **none**, 8 cycles clean |
| `--top-level` + `--move-pane-id` | **yes** | **yes** | 41 columns per departure; dead after ~4 |

There is no combination on `20260810-043511-e723cf50` that gets all three. Both leak-free options
are leak-free because nothing is ever removed from a tab that already had a split — which is the
2026-08-11 entry's finding restated: the defect is in *removal*, and every way of avoiding it comes
down to not removing.

#### Follow-up 2 — today's nightly does not fix it, and the Shadowrealm is the best hide

**Nightly `20260904-143531-d4f5c487` leaks exactly as `20260810` does.** Downloaded from the
project's own release (sha256 verified against the published checksum), extracted to a scratch
directory and run headless against the same fixtures — the installed WezTerm was never touched.
Open/close span sequence: `179 → 179 → 138 → 97 → 56 → refused`, **byte-identical** to the older
build, and the cross-tab round trips degrade identically. The minimum pane width is still 1. Three
and a half weeks of nightlies changed nothing here, so **an upgrade is not the remedy** and this
entry should not be re-tested on version alone.

**Parking the sidebar in the Shadowrealm is a real hide, and it removes the sliver.**
`move-pane-to-new-tab --pane-id <sidebar> --new-window --workspace shadowrealm` moves it out of the
tab entirely — the pane reports `ws 'shadowrealm'` in its own window, so nothing is left behind, no
one-column remnant. `split-pane --move-pane-id <sidebar> --pane-id <a pane in this tab> --left
--cells 40` brings it back. Emptied Shadowrealm windows **close themselves**: after five park/restore
round trips the mux listed exactly one window (`[0]`), so parking accumulates no debris. A real
implementation must still *join* an existing Shadowrealm window rather than create one per hide —
which is what `ADR-0009`'s "one listing → one join-or-create decision" already does.

**But the leak follows the landing split, not the hiding verb.** Same fixture, five park/restore
round trips each:

- landing with `--top-level`: `179 → 138 → 97 → 56`, refused on the fourth. Full height, dead tab.
- landing with a plain `--left`: **span 179 on all five trips**, final layout at zero dead space.
  Sidebar `40x24`.

So the Shadowrealm answers the *ugliness* of the one-column sliver and nothing about the leak. The
complete picture on both nightlies:

| approach | full height | follows you across tabs | genuinely hidden | leak |
|---|---|---|---|---|
| plain split, one tab, killed to close (today's config) | no | no | yes | none |
| plain split + `--move-pane-id` between tabs | no | yes | n/a | none |
| **plain split + Shadowrealm park** | no | yes | **yes** | **none** |
| `--top-level` + hide by resizing 40↔1 | **yes** | no | no — 1-column sliver | none |
| `--top-level` + move or park | **yes** | yes | yes | **fatal after ~3** |

**Full height remains the one thing that cannot be had**, on either build, by any route measured.
Everything else — following you across tabs, a genuine hide, a structural singleton (one pane,
one process, moved rather than respawned) — is available today at zero cost, because none of it
ever removes a `--top-level` node from an already-split tab.

#### Follow-up 3 — the leak heals on a window resize (GUI), measured live: full height is reachable after all

**Measured on the maintainer's WezTerm GUI, 2026-09-04**, not headless: after reproducing the leak
in a tab of stacked panes (`split-pane --top-level --left --cells 40` then `kill-pane`, twice —
dead space on the left), **dragging the window edge by a few pixels brought every lost column
back**. One resize, all tabs, no patch.

**Why, from the source (WezTerm HEAD 2026-09-04, read-only).** The leak is a *stale stored size*:
`Tab::split_and_insert` (`mux/src/tab.rs`) pre-shrinks the tree to make room for a top-level
split and never restores `self.size`, and `remove_pane_if` later reclaims relative to that stale
value. `TabInner::resize` (`mux/src/tab.rs:1138-1178`) computes the delta between the requested
size and `self.size`, grows the tree by the delta, then overwrites `self.size` — so a resize to
the true size grows the tree by exactly the missing columns and resets the stored size. The GUI
calls `tab.resize(size)` for **every tab in the window** whenever the window's dimensions change
(`wezterm-gui/src/termwindow/resize.rs:296-299`). Nothing in the headless mux ever does, which is
why every entry above measured the leak as permanent and why a fresh tab inherited the stale size
(`wezterm cli spawn` sizes a new tab from the active tab's stored size). This is also consistent
with the 2026-08-10 field report in [The sidebar toggle: how it was measured](#the-sidebar-toggle-how-it-was-measured)
— `No space for split!!!` on the move-back after a few toggles is what a tab looks like after two
or three unhealed departures — though that was not re-measured.

**Lua can trigger the heal.** There is no Lua method that resizes a *tab*; `MuxTab` exposes
`get_size` but no `resize` (`lua-api-crates/mux/src/tab.rs`). The GUI window does:
`window:get_dimensions()` and `window:set_inner_size(w, h)` (`wezterm-gui/src/scripting/guiwin.rs`).
A nudge must exceed one cell width to change the column count; 20 px does. Two things are
**unmeasured**: whether `set_inner_size` applies in fullscreen (the toggle built on this skipped
fullscreen), and how visible the one-cell jiggle is.

**What this changes in the table above.** The last row's "fatal after ~3" becomes "41 columns per
departure, healed by one nudge". So a `--top-level` sidebar that is parked in a hidden workspace
and moved into whichever tab you are in gets all four properties: **full height, follows you,
genuinely hidden, no leak** — provided every departure is followed by a nudge of the window it
left. "Full height remains the one thing that cannot be had" was true of the headless fixture and
of the CLI surface alone; it is not true of the GUI with a Lua heal.

**Park in a dedicated workspace, not `shadowrealm`.** The realm carries semantics: `gentle
shadowrealm release` renames it back to the default workspace and would drag the sidebar into
view, and the Card badge reads the workspace name. `agentlemancer-hidden` keeps the sidebar out of both.
Only one sidebar pane ever exists, so at most one hidden window exists at a time, and emptied
windows close themselves (Follow-up 2) — no join-or-create decision is needed here.

**The composed toggle.** The same day this was built into a toggle and verified end to end on the
maintainer's GUI: full height, no leak, across tabs. It is described, without its code, under
[The window-nudge toggle](#the-window-nudge-toggle-2026-09-04) above; ADR-0033's per-tab placement and
dummy-zoom heal replaced it.

**Also from the same source read**: at HEAD 2026-09-04, `pane:split{ top_level = true }` is threaded
end to end (`lua-api-crates/mux/src/pane.rs` → `mux/src/lib.rs::split_pane` → `mux/src/tab.rs`).
That agrees with the 2026-08-11 measurement above: nightly `20260810-043511-e723cf50` honours
`top_level` in `pane:split`, and the silent drop was a `20240203` behaviour. (This paragraph first
called the nightly result unverified; the 2026-08-11 entry had already measured it.)

### 2026-09-08 — the bridge's live smoke: a Banish out of a `--top-level` tab inflates the sidebar; two defences

**Measured on the maintainer's WezTerm GUI (nightly `20260810-043511-e723cf50`)**, the first cast
through the Lua bridge (ADR-0025): left-click a Card, then click a pane in the sidebar's own tab.
The gesture worked — the feed carried the sidebar, the target, then the arrival — and the sidebar
was then painted across the two panes to its right, "almost fullscreen, layered on top", and stayed
so through closing and rearranging those panes. `wezterm cli list --format json` said why:

| pane (tab 9) | `left_col` | `size.cols` |
|---|---:|---:|
| 40, agentlemancer (`--top-level --left --cells 40`) | 0 | **138** |
| 27 | 41 | 68 |
| 42 | 110 | 69 |

The sidebar's layout slot is 40 columns — its neighbour starts at 41 — but its *terminal* size is
138, the width of the whole region to its right (68 + 1 + 69). A TUI can only ask its pty, so
agentlemancer drew 138 columns, and the GUI paints a pane's whole screen at its rect, over whatever sits
there.

**Reproduced headless** in a private mux server (179×45, never the GUI):
`split-pane --top-level --left --cells 40` into an already-split tab reports the region's width
**immediately** (209 of 250 — the 2026-08-11 "overlap artifact", only ever for `--top-level`); a
plain `--left --cells 40` reports 40 at once; the cast's own steps (`split-pane --right` off the
target, `move-pane-to-new-tab` of the target into the Shadowrealm, `activate-pane`) change the
sidebar's number not at all; and `adjust-pane-size` on the sidebar redistributes its *neighbours*
and leaves the sidebar at 209. In the GUI the momentary inflation is corrected by the GUI's own tab
recompute — until a pane is **removed** from that tab, which the Banish half of every cast does:
that is the 2026-08-11 removal defect, nothing recomputes afterwards, and the nudge in the
maintainer's configuration fired only on the *sidebar's* own departure, never on agentlemancer's
Banish.

**Healed live**: dragging the window edge (Follow-up 3's mechanism) restored the sidebar to 40
columns at once.

**Two defences, both shipped 2026-09-08 (ADR-0025's addendum).**

1. **agentlemancer draws no wider than its room.** `Mux::list_panes_with_draw_limit` reads, off the
   same `wezterm cli list` the tick already makes, whether the own pane's reported rect runs into a
   same-tab pane at overlapping rows (`agentlemancer_system::wezterm::draw_limit_among`, the live shape
   above pinned as a test). The shell clamps every frame and every mouse hit-test to the room in
   front of that neighbour and says so once, as a notice carrying the resize remedy. The rule may
   only under-report: another tab, a stack that shares columns but not rows, a zoomed tab, a listing
   without `top_row` — no clamp, the pty's width as before.
2. **The bridge module heals the mux** ([The Lua bridge: how it grew](#the-lua-bridge-how-it-grew)): an intersecting pair of rects in the
   focused tab earns one window nudge, rate-limited, never in fullscreen. This is the only thing in
   agentlemancer that can reach the GUI, which is why it lives in the Lua and not in the binary.

**Still open.** The nudge's visibility and its behaviour in fullscreen are unmeasured; a `--top-level`
sidebar remains the only shape that produces the inflation; and the underlying removal defect is
WezTerm's (Follow-up 3 names the lines); this project files no upstream request
([ADR-0025](adr/0025-the-lua-bridge.md)).

### 2026-10-18 — `activate-pane` cannot raise another window on niri; `GuiWindow:focus()` from `user-var-changed` can

**Measured on WezTerm nightly `20260917-114457-b09b56c2` under niri (Wayland)**, in a private
in-process GUI (`wezterm --config-file /tmp/x/gui.lua start --class agm-bridge`, never the
maintainer's). `wezterm cli activate-pane --pane-id <p>` for a pane in a second GUI window changes that
window's active pane and `list-clients`' focus, but `niri msg --json focused-window` stays on the
window that had focus: the CLI cannot raise a window. A `user-var-changed` handler that calls
`wezterm.mux.get_pane(id):activate()` and then `:window():gui_window():focus()` **does** raise it,
across niri workspaces too. The handler runs when a program writes `ESC ] 1337 ;
SetUserVar=<name>=<base64> BEL` to its own tty; WezTerm passes the decoded value.

**Shipped as bridge v2 (ADR-0036)**, and smoked the same day through agentlemancer itself: a Jump from
agentlemancer in niri window 81 to a pane in niri window 82 moved the compositor's focus 81 → 82 with
the v2 module, and left it on 81 when the installed module's version line said v1 (agentlemancer then
writes nothing). A malformed value and an unknown pane id did nothing and logged no Lua error.

### 2026-11-12 — what a Spell's panes rely on: the client's environment, the split geometry, the per-tab `is_active`

Measured on `wezterm 20261108-035604-458a100c` in a private `wezterm-mux-server` (temp `HOME`, its own socket), for
the first form of ADR-0057's `pane` Step.

- **A spawned pane's environment is the `wezterm cli` client's, not the mux server's.** `env -i WEZTERM_UNIX_SOCKET=…
  CLIENT_ONLY=c "Q=it's $x;y" wezterm cli spawn …` (and `split-pane …`) gave the pane `CLIENT_ONLY` and `Q` byte for byte,
  WezTerm's own `COLORTERM`, `PWD`, `SHELL`, `SSH_AUTH_SOCK`, `TERM`, `TERM_PROGRAM`, `TERM_PROGRAM_VERSION`, `WEZTERM_EXECUTABLE`,
  `WEZTERM_EXECUTABLE_DIR`, `WEZTERM_PANE`, `WEZTERM_UNIX_SOCKET` — and **not** a variable set only in the mux server's environment.
  A `pane` Step therefore passes its per-process environment as the environment of the one `wezterm cli` child that asks for the pane
  (`Mux::spawn_layout`), never in argv (world-readable) and never by mutating the mux. A future WezTerm that stops doing this fails J65's
  environment witness loudly.
- **Split geometry.** On an 80 × 24 tab: `split-pane --right --percent 30` gave the newcomer 24 columns at `left_col` 56 (the anchor 55
  wide); `--left 30` 24 columns at 0; `--bottom 25` 6 rows at `top_row` 18; `--top 25` 6 rows at 0; `--right 90` 72 and `--right 10` 8; no
  percent, half (40 of 80, 12 of 24). The rule: the newcomer gets ⌊N × p ⁄ 100⌋ or ⌈…⌉ cells of the anchor's N cells on that axis (±1),
  the anchor keeps the rest less one divider cell. `--percent 0` made a 1-cell pane; `--percent 100` and `150` were refused ("No space for
  split!"); a split of a vanished `--pane-id 999` was refused (`pane_id 999 invalid`, exit 1). A Spell's `percent` is therefore bounded
  **10–90**, every value of which was accepted.
- **A command's end does not end a `pane`.** `spawn -- /bin/zsh -l -i -c "/bin/zsh -c 'exit 3'; exec /bin/zsh -l -i"` left the pane listed
  after the command's exit 3 — the Kept shell. A pane whose process *does* end (`then = "close"`) can be gone before it is titled
  (`set-tab-title` is then refused for a pane that is no longer listed).
- **A Ctrl-C does not end a kept `pane`; one during the first login startup does.** With the first form
  `"'/bin/zsh' '-c' '<command>'; exec '/bin/zsh' '-l' '-i'"`, a Ctrl-C while the command ran made the outer
  `zsh -l -i -c` abandon the rest of its `-c` text and exit 130, and the default `exit_behavior` (`Close` in this
  nightly) closed the pane (3 of 3 runs). The shipped form `{ '/bin/zsh' '-c' '<command>' } always { exec '/bin/zsh' '-l' '-i' }`
  keeps it: the `always` block runs however the command ended and `exec`s the login shell in the pane's own pid (one
  Ctrl-C 3/3, two 10/10, a trapped INT). A Ctrl-C while your login shell is still starting ends the pane before its
  command runs.
- **`is_active` is per tab.** In `wezterm cli list` it means "active in its own tab": `activate-pane --pane-id A` moves it to A within A's
  tab; two panes in two tabs were both `is_active`, and a pane stayed `is_active` after `activate-tab` was refused. Nothing in the listing
  names a window's active tab, so a Spell's final focus is said done only for an accepted `activate-pane` *and* a fifteen-read-back
  aggregation that shows it its tab's active pane throughout — never from one read-back alone.
- **`activate-tab` then `activate-pane` does not hold the focus with a GUI client attached (2026-11-13, a manual check).** With a
  `wezterm connect` GUI attached the pair lost the focus in 20 of 20 runs although a single listing said `Active`
  (upstream WezTerm #4390 and #4693); without a client the defect never shows. The Final focus and a new-tab follow are
  therefore exactly one `wezterm cli activate-pane --pane-id <pane>`, and the Final focus takes up to fifteen read-backs
  100 ms apart (one `list` and one `list-clients` each) before it is called focused: a pane that is not its tab's active
  pane, is no longer listed, or is shown by a client as another pane *of its own window* focused until the last read-back
  (or again after it had agreed) is not focused; a client that named another pane of its window only in a *leading* run and
  then agreed through the last read-back is focused (2026-11-15: the 2026-11-13 rule "in any of them" read a
  client's catch-up lag as a lost focus; the measurement stands, its operational conclusion is superseded), and an
  unreadable read-back is counted, never a reading. A client naming a pane of *another* window is the cross-window state the raise request exists to change and rules
  nothing out. The earlier text here — that `activate-tab` is needed to change which tab is drawn — was true of a
  clientless mux only.

### 2026-11-13 — the Spell bar's clicks, widths and what a private mux shows of them

Measured on the same nightly in a private `wezterm-mux-server` (temp `HOME`, its own socket) by J72–J75 for ADR-0058's
2026-11-13 amendment.

- **A click on the bar is an ordinary SGR report.** `wezterm cli send-text` of an SGR press report (left or right) reaches
  the cockpit exactly as a Card's click does (J34's path): the first arms a slot, the second casts the digit once, a right click, `esc`,
  a click on a list row and any other key disarm — all four read back from `get-text` — and at 79 columns and in plain the same bytes arm and
  cast nothing. The bar's rows are the footer's last, so a slot's row is the screen's last (compact) or its last two (hotbar) at every width
  from 80 to 187 columns; the left column keeps the keycaps whole.
- **`get-text` trims every row's trailing blanks.** A castable slot's written space (`1❄ `, `9☾ `) therefore vanishes when it is the bar's
  last cell; an oracle that looks for `9☾ ` at the end of the row can never see it. A wide glyph (`🔥`, `🌿`, a flag) is one character of the
  line and its second cell is not addressable in `get-text --escapes` either, so a per-cell colour read of a slot sees only the first cell of
  such a glyph.
- **A pane alone in its tab cannot be resized.** `adjust-pane-size --pane-id N --amount k Right|Left` on a pane with no neighbour never
  changes its width (15 s, `cli list` unchanged): a width-sweeping journey needs the cockpit beside another pane, as J72's `SidebarOf`
  placement has.
- **`send-text` does not give an inactive tab's pane the terminal's focus.** After a new tab is opened the cockpit in the old tab keeps
  receiving typed and clicked bytes while the UI's focus state stays *unfocused* (no focus-in report arrives). The Spell arming is therefore
  cleared by the focus-*loss event*, not on every frame that finds the pane unfocused — a click that arms a slot in such a pane stays armed.
