# ADR-0038: Bridge v3 — a Jump raises another window on niri through a title marker

**Status**: Accepted; amended 2026-11-13
**Date**: 2026-10-18 (Arc 18)
**Amends**:
- ADR-0036 B1: the module may run `niri msg` on a Jump to another window, and may register a
  `format-window-title` handler when the user asks for it; version line `-- agentlemancer bridge v3`.
- ADR-0036 B4: the flash says the window was **raised** once the focus feed confirms it.
- ADR-0036 "Rejected alternatives", the compositor call ("agentlemancer cannot map a WezTerm window to a
  compositor window id"): the title marker is that map, on niri.
- ADR-0036 "Consequences and limits" ("it takes no text, starts no process and writes nowhere"):
  on niri, with the marker present, the handler starts two `niri` processes.
- ADR-0025 D16 and its Blast Radius row (`docs/blast-radius.md`): the module may run `niri msg` and
  mark window titles, only as below.

**Authority**: the operator's ruling Q7 (Arc 18) and the arc's measurements on the operator's niri.

Code facts below were read at `c4fb1d3`.

## Context

On the operator's niri, a Jump to an agent in another WezTerm window switched that window's tab
but did not raise it. Bridge v2's `GuiWindow:focus()` ran and had no effect in their long-running
WezTerm, though it raised the window every time in fresh private WezTerms on the same nightly; the
cause is unknown. niri's own IPC raises a window by its niri id
(`niri msg action focus-window --id N`) and is not subject to xdg-activation's checks. agentlemancer
cannot map a WezTerm window to a niri id: Wayland has no global window id, niri's window list
gives one `pid` for every window of a WezTerm GUI, and the titles repeat. A
`format-window-title` handler that appends ` ·w<window id>` made each title unique, and matching
it raised the right window every time. WezTerm calls only the first registered
`format-window-title` handler.

## Decision

**C1 — the marker (opt-in).** The module exports `window_title(tab, pane, tabs, panes, config,
title)`: `title`, or WezTerm's default title, followed by ` ·w<tab.window_id>`. It is a pure
function — no I/O, no registration — so a user may call it from their own handler. Calling
`agentlemancer_bridge.apply_to_config(config, { niri_titles = true })` registers one
`format-window-title` handler that returns it. Nothing else changes a window title, and without
either the titles are WezTerm's own.

**C2 — the raise (v3).** The `user-var-changed` handler keeps v2's gate and `target:activate()`.
Then, only when `NIRI_SOCKET` is set in WezTerm's environment and a title has been marked, it runs
`niri msg --json windows` once under coreutils' `timeout` (0.5 s, killed 0.2 s later): the call
blocks WezTerm's GUI thread about 6 ms when niri answers and at most about 0.7 s when it hangs,
once per Jump to another window. It finds the one window whose `pid` is this WezTerm's and whose
title ends with the target window's marker, and starts `niri msg action focus-window --id <id>` in
the background. **Then, in every case, it calls v2's `GuiWindow:focus()`**: v3 adds the niri
action and never substitutes it, because a background child's exit status is never observed — a
niri action that fails after it started still leaves v2's attempt, and both aim at the same window.
No match, several matches or a failed lookup start no niri action. Every step runs under its own
`pcall`. The version line is `-- agentlemancer bridge v3`; install upgrades v1 and v2 in place, and
doctor calls them outdated.

**C3 — the confirmed words.** After writing the request, the shell waits up to 3 s for a focus
record naming the target pane and its window. If one arrives while the Jump's flash is still the one
showing, the flash says the window was **raised**; otherwise it keeps saying what was asked
(ADR-0036 B4). The focus-feed format is unchanged; its `window` field is now read.

**C4 — install and doctor.** Install writes the same file and prints the same two lines; when
`NIRI_SOCKET` is set it also prints the `{ niri_titles = true }` form and the helper call for a
config with its own handler. Doctor's module row names v3. When `NIRI_SOCKET` is set in agentlemancer's
environment, doctor runs `niri msg --json windows` once, time-bounded and read-only, and says how
many WezTerm windows carry the marker. It prints no title.

## Consequences and limits

- **A title marker is visible**: in the window's title bar, niri's overview and any tool that lists
  windows. It is opt-in for that reason.
- **A program that can write the escape** can now make WezTerm run `timeout` and `niri msg` and
  stall its GUI thread for at most about 0.7 s per request while niri hangs. Both invocations are
  fixed argv; the only foreign value is a window id parsed from niri's own answer. This adds a
  process start and that bound to what ADR-0036 already accepted, and nothing it controls.
- **Only niri.** Other compositors keep v2's `focus()`. A second WezTerm GUI process has its own
  window ids; the `pid` match keeps its windows from matching.
- The operator's config registers its own `format-window-title` handler after the bridge loads, so
  they use the helper, not `niri_titles = true`. Their dotfiles change only with their
  consent.
- No one-way door moves except the module itself (a generated Integration file, marker-bearing,
  replaced in place): the hook contract, `state.json`, the data-dir layout and the focus-feed
  format are unchanged, and `agentlemancer_focus` keeps its name.
- The e2e mux is headless and runs no GUI handler, so the handler is executed under the real
  `wezterm`'s own Lua instead: the generated module, a test config that replaces `wezterm.mux`
  with recording fakes and fires `wezterm.emit`, and a recording stand-in `niri`
  (`crates/agentlemancer-e2e/tests/bridge_lua.rs`; spiked 2026-10-18). Its effect on a real
  compositor is the live smoke in slice 0, recorded in this ADR when it is accepted.

## Live smoke (slice 0, 2026-10-18)

- **Private WezTerm on the operator's niri.** A private in-process GUI (`HOME`,
  `XDG_RUNTIME_DIR` under `/tmp/x`, `--class agm-bridge`) loaded the installed v3 module with
  `{ niri_titles = true }`; a recording wrapper named `niri` led its `PATH`. Its two windows were
  titled `bash ·w0` and `bash ·w1`. A sandboxed agentlemancer in window 0 Jumped (`enter` on a worktree
  row) to a bash pane in window 1: the wrapper recorded `msg --json windows` and
  `msg action focus-window --id 98`, niri's focused window became 98, and the flash read `Jump:
  your bash pane in /tmp/x/repo/ (pane 1) is active in another window, which WezTerm raised`.
- **Found by it:** the real `format-window-title` handler receives `TabInformation` as
  **userdata**, not a table (logged in a probe GUI), so the first `window_title` — which required
  `type(tab) == 'table'` — left every title unmarked while `bridge_lua.rs`'s table fakes passed.
  `window_title` now reads `tab.window_id` under `pcall` and accepts any value that answers it.
- **The operator's own WezTerm**, where v2's `focus()` had not raised a window: with their consent
  `~/git/dotfiles/wezterm/local.lua`'s `format-window-title` handler passes every title through
  `agentlemancer_bridge.window_title` (the Spark titles kept as the explicit title), the module was
  upgraded to v3 by `gent integration install wezterm`, and their agentlemancer ran this build. Doctor
  read `raise: niri — 7 of 7 WezTerm windows carry agentlemancer's title marker`. A Jump to an agent in
  another window raised it, and the flash said `… which WezTerm raised` (operator, 2026-10-18).

## As built (Arc 18 close-out, 2026-10-19)

C1–C4 shipped as decided in slice 0 (`213c535`, `5cae2f0`): `MODULE_VERSION` 3 (version line
`-- agentlemancer bridge v3`), `FOCUS_REQUEST_SINCE` still 2, the install instructions adding the niri
form only when `NIRI_SOCKET` is set at install time, doctor's `module:` row calling v1 and v2
`outdated`, and its `raise: niri — …` row from `agentlemancer_system::niri` (`NiriCli`, an exact child
environment of the socket and `PATH`, killed at its bound). Four review rounds, 5 → 2 → 1 → 0
findings, all fixed:

- **C3 is one pure lifecycle**, `RaiseWatch` in `crates/agentlemancer/src/run.rs` (`start`, `cancel`,
  `deliver`, `holds_reader`; `RAISE_CONFIRM_MILLIS` = 3 000): confirmed up to the deadline and only
  once, dropped one millisecond past it, by a key, or by any newer flash — at the next delivery
  even without a matching record (s0-niri F-2).
- **The executable oracle** `crates/agentlemancer-e2e/tests/bridge_lua.rs` holds fifteen `#[ignore]`d
  checks: activation, then the niri action, then `focus()` on one match; a throwing spawn, a real
  action exiting 1, a throwing `focus()` and a refused activation each still reaching `focus()`; a
  missing, failing, garbled or stalled lookup and zero or two matches starting no action; foreign
  variables and malformed numeric requests (`+42`, `42.0`, `0x2a`, a 16-character value …) doing
  nothing, with the event's own source pane instrumented so no pane write escapes it; and the
  title helper and the one `niri_titles` registration. Its titles go through doctor's own parser
  (`parse_window_marks`). The text pins it replaced, `a14c` and `a20`, are retired.
- **doctor's niri probe** reads a present non-string `app_id` or `title` as not understood and
  echoes no byte of it (s0-niri F-4; `crates/agentlemancer-system/tests/niri_cli.rs`).
- **`window_title` accepts userdata**: the live smoke above found the real handler handing it
  `TabInformation` as userdata, so it reads `tab.window_id` under `pcall` instead of requiring a
  table.

Found by the reviews and left for later, unchanged by the arc: the
shared timeout runner's `kill` child inherits agentlemancer's environment
(`crates/agentlemancer-system/src/lib.rs`), and `crates/agentlemancer/tests/bridge_integration.rs`'s `World`
lets doctor run the ambient `gh --version`.

## Rejected alternatives

- **A handler the bridge always registers**: WezTerm runs only the first `format-window-title`
  handler, so it would silently replace, or be silently replaced by, the user's own.
- **Matching by title without the `pid`**: a second WezTerm GUI process reuses window ids.
- **Finding the cause of `focus()`'s failure first**: it needs niri's debug log and a compositor
  restart on the operator's desk, and the IPC path works whatever the cause.
- **Saying "raised" when the request is written**: nothing confirms the compositor honoured it
  until a focus record arrives.

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-12): C3's confirmation becomes a report of what the `list-clients` client shows

**Status**: Accepted.

C3 confirmed a raise when a focus record named the target pane in its window after the request. The feed is retired (ADR-0025's amendment of this date), and the witness that replaces it is weaker: a `list-clients`
reading's `focused_pane_id` **persists when WezTerm loses OS focus** (`FocusReading`'s own contract), so no reading proves a window is in front. The words are limited to what the witness supports: **two consecutive fresh
`wezterm cli list-clients` readings, both `Known(<target pane>)`, within 4 000 ms of the request** (`agentlemancer_core::raise::RaiseReport`, time as data; "fresh" = the reading's gather was requested after the
request was written, by `GatherRequestId`; any other fresh reading resets the run; an unreadable `list-clients` reports nothing) are said as *the client reports the pane focused*, and otherwise at the deadline as
*the client does not report it* — never as *raised*. The deadline moves from 3 000 ms (three `status_update_interval`s) to 4 000 ms (four 1 s ticks, so two readings fit with a tick of slack). Past it, with the
Jump's flash still up, the flash is replaced by the not-reported words of ADR-0036's amendment; a Spell's transcript says the same of its Final focus's raise. The niri path (C1, C2) is unchanged and runs only
for a pane the v5 gate accepts.
