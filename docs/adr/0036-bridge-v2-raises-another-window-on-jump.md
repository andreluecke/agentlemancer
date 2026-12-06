# ADR-0036: Bridge v2 — a Jump asks WezTerm to raise another window

**Status**: Accepted; amended 2026-10-18, 2026-11-13 and 2026-12-03
**Date**: 2026-10-18 (Arc 17 follow-up)
**Amends**:
- ADR-0025 "WezTerm module": the module registers a second callback, `user-var-changed`, and its
  version line becomes `-- agentlemancer bridge v2`.
- ADR-0025 "Rejected alternatives", `user-var-changed`: still rejected as a *gesture or identity*
  source; used here only as agentlemancer's own request channel.
- ADR-0025 D16 ("the module may resize the focused window, and nothing else"): the module may also
  activate one named pane and raise its GUI window, and only in answer to agentlemancer's request.

## Context

A Jump to a pane in another WezTerm window did nothing visible on niri (Wayland). `wezterm cli
activate-pane` makes the pane active in its window but cannot raise that window: on Wayland only
the GUI can raise its own window, and no `wezterm cli` verb asks it to. agentlemancer still flashed
`Jump: focused your … pane`, which was false.

This was measured on WezTerm `20260917-114457-b09b56c2` in a private in-process GUI. A Lua
`GuiWindow:focus()` called from a `user-var-changed` handler **does** raise the window, across niri
workspaces too. The handler runs when a program writes `ESC ] 1337 ; SetUserVar=<name>=<base64>
BEL` to its own tty, and WezTerm hands the handler the decoded value.

## Decision

**B1 — the module (v2).** `MODULE_TEMPLATE` gains one registration:
`wezterm.on('user-var-changed', function(window, pane, name, value)`. Its whole body is one `pcall`.
Inside, the only path is a gate. The name must be `agentlemancer_focus` (`bridge::FOCUS_USER_VAR`, an
agentlemancer-owned name), and the value must be a string of at most 15 decimal digits. Past the gate,
`wezterm.mux.get_pane(tonumber(value))` looks up the pane (the module's one mux read). Then
`target:activate()` and `target:window():gui_window():focus()` each run under their own `pcall`, so
a refusal of one never skips the other. Anything else — another variable, a malformed value, an
unknown pane, a window with no GUI — does nothing. The handler opens nothing, writes nothing, sends
nothing into a pane, has no loop or timer, and so never blocks. The version line is
`-- agentlemancer bridge v2` (`MODULE_VERSION = 2`; `FOCUS_REQUEST_SINCE = 2`).

**B2 — one reading of the version line.** `bridge::module_version` takes a file's first line. That
line must be exactly `-- agentlemancer bridge v` followed by decimal digits that fit a `u32`; anything
else names no version. Doctor and Jump both read the version this way
(`installed_module_version`, `handles_focus_requests`).

**B3 — Jump.** After `activate-pane` succeeds, the shell compares the target's window with the window
of agentlemancer's own pane, using this tick's `wezterm cli list`. When they differ, and the installed
module names v2 or later, `crate::terminal::request_window_raise` writes
`bridge::focus_request_escape(pane)` to agentlemancer's **own** stdout and flushes it. The installed
version is read when the Jump runs, not at startup. The write happens on the UI thread while the
action runs, after one frame and before the next, so the escape never interleaves with a frame.
The escape is agentlemancer's own bytes, built from a `PaneId` alone: `ESC`, then
`]1337;SetUserVar=agentlemancer_focus=`, then the base64 of the decimal id, then `BEL`. It is the one
escape agentlemancer writes past the writer policy, and it goes only to agentlemancer's own pane. `execute`
receives it as `Effects::window_raise` (`WindowRaise::Bridge(&dyn Fn(PaneId) -> io::Result<()>)`
or `Unavailable`). The one-shot CLI (`gent raise`, `gent project`) passes `Unavailable`.

**B4 — honest outcome words.** The Jump flash claims only what happened:

| Where the pane is | Bridge | Flash (full tier) |
|---|---|---|
| agentlemancer's own window, or windows agentlemancer cannot tell apart (its own pane is not listed) | any | `focused <pane>` — as before; nothing is written |
| another window | v2 | `<pane> is active in another window; asked WezTerm to raise that window` |
| another window | v2, write failed | `… asking WezTerm to raise that window failed: <reason>` |
| another window | none or older | `<pane> is active in another window, which agentlemancer cannot raise — `gent integration install wezterm` lets it` |

The other-window rows never say "focused". The bridge has no acknowledgement channel, so `asked` is
the strongest true word.

**B5 — upgrade and doctor.** Install already rewrites any file that carries the agentlemancer marker, so
an installed v1 is upgraded in place by `gent integration install wezterm`. The plan shows the v1
bytes as `current content`, and the replacement is atomic. Doctor's `module:` row names the
version. A matching module reads `present, bridge v2, matches this build`. A module whose version
line names an older version reads `present, bridge v1 — outdated: this build writes v2, which lets
Jump raise another window; `gent integration install wezterm` rewrites it in place`. A hand edit, a
newer version, or an unversioned marker still reads `differs`.

## Consequences and limits

- **Corrected 2026-12-03 (see the amendment at the end).** This bullet first said that any program
  in any WezTerm pane can write the same escape, that this is only the power `wezterm cli
  activate-pane` already gives every program with the mux socket, and that agentlemancer accepts
  it. That reasoning was wrong. The mux socket needs local code execution; the escape does not.
  Any bytes that reach a local pane's terminal can carry it: a remote host's output over `ssh`, a
  `cat` or `curl` of a hostile file, an agent echoing text it fetched. Through v5, such bytes could
  activate any local pane by its small sequential id and raise its window, so the user's next
  keystrokes landed in a pane the bytes chose — for example an agent waiting on a `y/n` prompt.
  Bridge v6 closes this with a per-install token. The handler still takes no text, starts no
  process and writes nowhere.
- A raise is a request. Whether the compositor honours it is the compositor's business; no row or
  flash claims it.
- No one-way door moves. The hook contract, `state.json` and the data-dir layout are unchanged. The
  feed format is unchanged and stays `v:1`. The variable name `agentlemancer_focus` is now a contract
  between the binary and every installed v2 module, and it is never renamed. (Its value gained the
  token prefix in v6; see the amendment at the end.)
- The e2e mux is headless and has no GUI to run the handler. The journeys that Jump therefore prove
  that the activation and its wording are unchanged where windows match. The Lua handler is pinned
  by text (`a14c`), and its effect by the live smoke below.

## Live smoke (2026-10-18)

The smoke ran in a private in-process WezTerm GUI (`wezterm --config-file /tmp/x/gui.lua start
--class agm-bridge`, `HOME`/`XDG_RUNTIME_DIR` under `/tmp/x`). Its config dofile'd the generated v2
module, and a sandboxed agentlemancer (`env -i`, its own config and data dirs) installed that module. In
mux terms, agentlemancer ran in window 0 (niri window 81). A bash pane in a git worktree agentlemancer tracks
ran in window 1 (niri window 82). With niri focus on 81, `enter` on the worktree row Jumped to that
pane:

- with the v2 module: `niri msg --json focused-window` moved from 81 to 82 (twice). The flash read
  `Jump: your bash pane in /tmp/x/repo/ (pane 2) is active in another window; asked WezTerm to
  raise that window`;
- control, the installed file's version line set to v1: focus stayed on 81, which also shows that
  `activate-pane` alone raises nothing. The flash named the install command;
- a malformed value (`abc`) and an unknown pane id (`999`), written from a shell in the GUI: focus
  stayed on 81, and the GUI log showed no Lua error.

`gent doctor` on the sandbox read `outdated` for the shipped v1 bytes. `gent integration install wezterm
--yes` upgraded them in place to bytes identical to a fresh v2 install, and doctor then read
`present, bridge v2, matches this build`.

## Revised 2026-10-18: bridge v3 (`ADR-0038`, Arc 18)

On the operator's niri, `focus()` switched the other window's tab without raising it. Bridge v3
keeps every decision above and adds, on niri and only for a window title the user let the module
mark, a bounded `niri msg` lookup and a background `niri msg action focus-window` before the same
`focus()`. That supersedes the rejected "compositor call" below for niri: the title marker is the
map from a WezTerm window to a niri window. B4's asked words stand; a focus record confirming the
raise within 3 s upgrades them to "raised". See `ADR-0038`. The handler is no longer pinned by
text: `a14c` is retired, and `crates/agentlemancer-e2e/tests/bridge_lua.rs` runs the generated
handler under the real `wezterm`'s Lua instead (ADR-0038 "As built").

## Rejected alternatives

- **Raising from the CLI** (`wezterm cli activate-pane` alone, or a `--window` variant): it cannot
  raise a window on Wayland. That was measured, and it is the defect.
- **A compositor call** (`niri msg action focus-window`): it is compositor-specific, and agentlemancer
  cannot map a WezTerm window to a compositor window id.
- **Emitting on every Jump:** writing nothing when the windows match keeps today's behaviour and
  wording for the common case. Emitting without a v2 module would be a request that nothing
  answers.
- **Restricting the handler to agentlemancer's pane** (by foreground process name): it is fragile, and
  it buys nothing against a program that can already reach the mux socket. (Corrected 2026-12-03:
  the threat is printed bytes, not the mux socket, and the answer is the token, not the writer's
  name.)

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-12): bridge v5 raises only a pane its own GUI hosts

**Status**: Accepted.

**Context.** The desk found that in a GUI attached to a mux server (`wezterm connect unix`) `wezterm.mux.get_pane(<id>)` looks up the GUI's own pane ids, not the ids `wezterm cli list` reports. B1's gate
(a pane id of decimal digits) therefore let a request name another pane of the same GUI, and B4's confirmation (a feed record naming the pane in its window) could never match — the footer said *asked*
and stayed there.

**Decision.**
- **B1′ — the gate, on both panes.** The handler acts only when `agentlemancer_hosted(pane)` holds for **the pane that sent the request** (the handler's own `pane` argument) — judged *before* `wezterm.mux.get_pane`
  is called — **and** for the pane the request names: `pcall(function() return pane:get_domain_name() end)` succeeds and returns `'local'`. An error, a missing method or any other domain name on either pane does
  nothing at all — no `activate`, no niri raise, no `focus()`. The function is the one place the discriminator lives. Why the source: the numeric id is a pane id as the mux that hosts the cockpit's own pane numbers it;
  for a client-domain source that is the *server's* id, and `wezterm.mux.get_pane` resolves it in the GUI's own mux, where it can name an unrelated local pane — a gate on the target alone lets exactly that through
  (measured in the container under WezTerm's own Lua: source `unix`, target `local` ⇒ activate, raise and focus). The module is `-- agentlemancer bridge v5`;
  `FOCUS_REQUEST_SINCE` becomes 5, so `handles_focus_requests` is true only for v5 or later and an older module reads as unable to raise (B4's *cannot raise — `gent integration install wezterm` lets it*).
  **Not measured here**: the installed WezTerm (20261108-035604-458a100c) exposes no Mux outside a running GUI, so `MuxPane:get_domain_name` on a client pane is for the desk's G3 run to measure.
  Fail-closed residual: a local-domain cockpit naming a client-domain pane of the same GUI is not acted on.
- **B3 stands.** The request is the one escape to agentlemancer's **own** terminal, flushed on the UI thread after the mux activated the pane. No byte is written into any other pane's tty.
- **B4′ — the outcome words.** *Asked* is unchanged. **No consumer says "raised"**: a `list-clients` reading's `focused_pane_id` persists when WezTerm loses OS focus, so it can show what the *client reports*, never that
  a window is in front (the design critic's D2; `agentlemancer_core::ports::FocusReading`). Two consecutive fresh readings naming the target within 4 000 ms of the request add `its client reports that pane focused`
  (Jump: `<described> is active in another window; its client reports that pane focused`, compact `client reports <pane> focused`); without them the flash says `…; its client does not report that pane focused`
  (compact `client does not report <pane> focused`). The retired words `…, which WezTerm raised` and `raised <pane>'s window` are said by nothing.
- The module no longer writes the feed (ADR-0025's amendment of this date); an installed v1–v4 is rewritten in place.

## Amendment 2026-12-03: bridge v6 authenticates the request with a per-install token

**Status**: Accepted.

**Context.** The first bullet of "Consequences and limits" judged the escape by the mux socket. The
escape needs no socket. Bytes printed into any local pane reach the `user-var-changed` handler,
and the v5 gates (a decimal pane id; both panes in the `local` domain) do not tell agentlemancer's
request from a remote host's output or a hostile file's contents. Pane ids are small sequential
integers, so such bytes could pick a pane, activate it and raise its window while the user was
typing. This is the threat ADR-0026 exists to stop.

**Decision.**
- **B1″ — the token.** Install draws 128 random bits from `/dev/urandom` (the source a Spell's
  boundary nonce comes from) and renders them, as 32 lowercase hex digits, into the module's
  `AGENTLEMANCER_FOCUS_TOKEN`. A reinstall keeps the token the installed module carries, so a
  matching module still plans nothing. The module is written mode `0600` and synced before the
  rename that publishes it.
- **B2′ — the request's value.** The escape is `ESC ] 1337 ; SetUserVar = agentlemancer_focus =`
  base64 of `<token>:<pane id>`, then `BEL`. The cockpit (Jump, a Spell's `summon` Step and
  `gentle summon`) reads the token from the installed module at each request, through the same
  read as the module's version line. When it cannot read one (no module, an older one, an
  unreadable file, a malformed token line), it sends no request and says the window cannot be
  raised.
- **B1‴ — the handler.** Before anything else, the handler compares the start of the value with its
  own token followed by `:`. A value without exactly that prefix does nothing at all. A module whose
  own token is not 32 hex digits (the unrendered template) answers nothing. Then the v5 gates run
  unchanged.
- The module is `-- agentlemancer bridge v6`, and `FOCUS_REQUEST_SINCE` is 6. `gentle doctor` reads an
  installed v4 or v5 as `outdated`, and `gentle integration install wezterm` rewrites it in place.

**Consequences.** A program can still trigger a raise if it can read the user's
`~/.config/agentlemancer/wezterm/agentlemancer-bridge.lua`, or the cockpit's pane user variable
through WezTerm's own Lua or mux. Both need local code execution as the user, which can already
run `wezterm cli activate-pane`. Printed bytes alone can no longer do it. The variable name is
unchanged; its value format is a contract between the binary and every installed v6 module.
