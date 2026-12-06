# ADR-0025: The Lua bridge

**Status**: Accepted; amended 2026-09-08, 2026-10-17, 2026-10-18, 2026-11-13 and 2026-12-03
**Date**: 2026-09-07

## Decision

agentlemancer adds an opt-in, one-way focus bridge from the WezTerm GUI. The user can arm a Session in
the ordinary sidebar and then focus a destination pane anywhere in the WezTerm instance. A bridge
record identifies the gesture's target; the existing `cast_at` path remains the sole authority for
eligibility and for producing an arrival.

This is not a second mux, a state source, or a command channel. It is a narrow remedy for a fact
`wezterm cli list` cannot expose across tabs and GUI windows: which pane the user just focused.

## Sidebar arming

A plain left click on a Card selects and arms it through the existing `UiState::arm` state. Clicking
the same armed Card again emits the same Jump that `enter` emits and disarms. Clicking another Card
replaces the arming. `ctrl-t` arms the selected sidebar Card; `esc` disarms before dismissing a
flash or cancelling a running Spell. Right click and ctrl+left remain Call, Card action-strip clicks
retain their actions, and header and wheel behavior does not change. Opening an overlay from the
bare sidebar clears its arming, including the previously-exempt `None` to Finder transition;
rebuilding an already-open Finder preserves the Finder's own arming as before.

**Revised 2026-10-17 by `ADR-0035` Y4 (Arc 17).** The paragraph above stands as the record of what
Arc 7 shipped. Since `ADR-0035`, a left click on a Card that is not the selection only **selects**
it — no arming, and an arming on another Card stays; a click on the selected Card, not armed,
**arms** it; a click on the armed Card **Jumps** and disarms, as before. Clicking another Card
therefore replaces the arming on its second click, not its first. The action strips are gone
(`ADR-0035`, X4 (4)); right click, ctrl+left, `ctrl-t`, `esc` and the overlays' disarming are
unchanged.

**Revised 2026-10-18 by `ADR-0037` (Arc 18).** A worktree row clicks like a Card: a click selects
it, a click on the selected one arms it, a click on the armed one goes there (ADR-0031 T5's
go-to-worktree) and disarms. An armed worktree (`ArmedSubject::Chamber`) is **never Cast**:
neither touch resolver — the polling `touched_pane` nor `bridge_touched_pane` under "Touch
authority" below — answers a pane for it, and `cast_at` fails closed, so pane focus and focus
records leave it armed. Its arming ends on `esc`, a right click on it, the click that goes there,
a click on another selectable row, or as a Card's arming ends; `ctrl-t` on a worktree row arms
nothing. It wears `surface.armed_chamber` and `⇨` (`$` in ascii) and the footer reads
`armed ψ <short>`. "Header and wheel behavior does not change" no longer holds for the header: a
click on a project header only selects it unless it lands on its fold arrow (the arrow's cell or
the cell after it), which toggles the fold; `enter` still toggles it.

The armed Session is visible in the existing remedy-first footer. A remedy or news clause outranks
it; it outranks background Spell status. Both vocabularies reuse `Term::Armed` (`armed` / `picked`)
and the already-scrubbed `Armed::title`; this decision adds no lexicon entry and no second footer.
Both footer tiers are exactly the Finder banner's existing pair, `<armed-label> <scrubbed-title>`;
the compact tier repeats rather than inventing a second spelling. Arming remains memory-only.

## Feed format

The feed is `<data_dir>/bridge/focus.jsonl`. `agentlemancer-store` owns the add-only `bridge` directory
name. `agentlemancer_event_log::bridge` owns the only Rust parser and serializer for the third persisted
wire format:

```json
{"v":1,"kind":"focus","pane":7,"tab":8,"window":9,"at":1700000000000}
```

Every record is one UTF-8 JSON object followed by `\n`. Keys and kinds may be added but existing
keys are never renamed, removed, or retyped; additive changes retain `v:1`. Unknown keys are
ignored. An unknown version or kind, missing/wrong field, or invalid JSON becomes a positional
`SkippedBridgeLine`, never an error for the whole read and never a fabricated record. Its finding
uses agentlemancer-authored words rather than hostile input bytes. `at` is informational and only doctor
renders it as an age.

`FocusFeed` is incremental by byte offset and delivers complete lines only. Its monotonic position
is `FeedMark { generation, offset }`; each delivered record carries the mark at its first byte.
Startup begins at the current end after counting existing newlines, so history is not delivered. A
live file shorter than the remembered offset is replacement history: generation advances, offset
becomes its current length, its newlines are counted, and only later appends can be delivered.

Before processing bridge records on a wake, the shell stamps a fresh arming with the reader's
current end. `UiState::arm` therefore remains unchanged and initializes `feed_mark` to `None`; an
unstamped arming fails closed. The stamp operation may also discover replacement and advance the
reader's generation, which is why it mutates the reader.

At the hook log's one-mebibyte threshold an unarmed read renames the live file over the sole
`focus.jsonl.1` archive and advances to a new generation at offset zero. No `.2` exists and the
live file is never truncated in place. Rotation is suppressed while any Session is armed. A Lua
append whose already-open descriptor straddles the rename can land in the archive after the reader
has moved on; this narrow loss only makes doctor's last-focus observation older, because rotation
cannot occur during a gesture. No timing test attempts to manufacture that race.

## Touch authority

`bridge_touched_pane` is a pure UI rule over an optional `Armed`, ordered `MarkedFocus` records,
and the current `UiView`. The first record qualifies exactly when:

- the arming has a feed mark and the record's mark is at or after it;
- the pane belongs to `Armed::born_before`;
- `UiView::pickable_panes` includes it;
- this tick's `UiView::panes` includes it.

Unlike polling `touched_pane`, it requires neither a quiet pane set nor an inactive-to-active
transition. Those are compensations for the CLI's coarse active bit, not properties of an explicit
GUI record. The bridge does not construct a `PaneObservation`, grant liveness, mint a Card, alter a
state or reason, enter `TickSnapshot`, or reach `reconcile`.

The shell reads one coalesced `Wake::Bridge` on the UI thread against the latest installed snapshot.
The first qualifying record is handed once to unchanged `cast_at`. Its Card-or-costless check,
`TargetUnobserved` plan refusal, action-time mux guard, shake, pending state, and `settle_cast`
behavior therefore remain the three existing defense lines. A refused target remains armed. The
polling touch path remains available independently.

## Wake and ownership

Startup creates `<data_dir>/bridge`, opens `FocusFeed`, and establishes a third non-recursive watch.
An immediate file notification maps to the level-triggered, coalesced `Wake::Bridge`; no gather or
subprocess is required. Failure to establish the watch uses the existing `WatchFailed` notice. The
UI thread is allowed to stat and read this one small agentlemancer-owned file, just as it retains event
log bookkeeping after ADR-0024 moved subprocess crossings to the worker.

## WezTerm module

`gent integration install wezterm` plans and writes exactly
`<config_dir>/wezterm/agentlemancer-bridge.lua`. agentlemancer never reads, parses, or writes `.wezterm.lua`.
After showing and confirming the plan, it prints these two lines with the absolute module path
escaped by the same Lua string escaper used for the feed path:

```lua
local agentlemancer_bridge = dofile('<module path>')
agentlemancer_bridge.apply_to_config(config)
```

The command also explains that the user's existing `status_update_interval` bounds observation
latency. `wezterm` is an independent Integration target, not a `HarnessKind` and not a
`HarnessAdapter`. Its `BridgeInstallPlan` shares `PlannedWrite`, while the binary reuses the
plan/show/confirm/apply flow. Uninstall retains the existing Integration asymmetry: explain,
confirm, then remove.

The generated module begins `-- agentlemancer bridge v1` and exports `apply_to_config(config)`. It
registers one `update-status` callback. Under `pcall`, that callback ignores an unfocused GUI
window, obtains the active pane/tab/window ids, compares the pane id with
`wezterm.GLOBAL.agentlemancer_bridge_last_pane`, and on change opens the feed in append mode, writes one
serializer-equivalent line, and closes it. Steady state performs no I/O. It never changes
`status_update_interval`, sets config overrides, invokes agentlemancer, writes into a pane, or uses the
mux-writing API. `wezterm.GLOBAL` deliberately prevents a config reload from re-emitting the
current pane.

Both absolute paths must be valid UTF-8 before a plan exists. The single-quoted Lua escaper handles
backslash, quote, newline, carriage return, all remaining bytes below 0x20, and 0x7f. Installation
positively recognizes only a regular file whose first line starts `-- agentlemancer bridge v`; foreign
files, directories, and symlinks are refused without following or changing them. Apply revalidates
every `PlannedWrite.before`, writes a temporary file in the same directory, and renames it over the
destination. Uninstall removes only a marked regular file and is otherwise idempotent or a typed
refusal.

**Revised 2026-10-18 by `ADR-0036` (bridge v2).** The paragraphs above stand as the record of what
Arc 7 shipped. The module's version line is now `-- agentlemancer bridge v2`. The module registers a
second callback, `user-var-changed`, for the one agentlemancer-owned variable `agentlemancer_focus`, whose
value is a pane id. Under `pcall`, the callback activates that pane and raises its GUI window
(`GuiWindow:focus()`) — the module's one mux read and its one reach past D16's resize. A Jump to a
pane in another WezTerm window asks for it by writing the `SetUserVar` escape to agentlemancer's own
terminal. Install upgrades a v1 in place like any marked file.

**Revised 2026-10-18 by `ADR-0038` (bridge v3, Arc 18).** The version line is `-- agentlemancer bridge
v3`. The focus request, between activating the pane and `focus()`, may run `timeout -k 0.2 0.5
niri msg --json windows` and start `niri msg action focus-window --id N` — only with `NIRI_SOCKET`
in WezTerm's environment and a window title marked by the module's `window_title` helper or by
`apply_to_config(config, { niri_titles = true })`, which registers one `format-window-title`
handler. `focus()` still runs in every case. Install upgrades a v1 or v2 in place.

## Doctor

`gent doctor` adds `== Integration (wezterm) ==` with three independent claims:

- `module:` absent, matching this build, or differing, with its path;
- `feed:` never observed, no complete record yet, or the last valid pane and age, plus a skipped
  complete-line count;
- `polling: available`.

Doctor parses archive then live in feed order and sums skips across both. A matching module does not
prove it is loaded; a record proves only that one was written, not that the handler remains active.
No row says the bridge is live. The mechanism wording is identical in both vocabularies.

**Revised 2026-10-18 by `ADR-0036`.** The `module:` row also names the installed version, and a
module whose version line names an older version than this build's reads `outdated` with the
install command, not `differs`.

## Consequences and limits

The gesture works cross-tab and cross-window without waiting for a full polling tick, while a
machine with no module retains existing polling behavior. No dependency, async runtime, config key,
persisted state, `StateReason`, lexicon entry, port trait, or reconciliation rule is added.

The private e2e mux has no GUI and emits no `update-status`, so J17 writes records through the
format's Rust serializer and proves the entire consumer path, not Lua execution. The generated text
and wire template are pinned; the callback's behavior in a real WezTerm GUI is an operator close-out
smoke. A slow callback delays WezTerm's next `update-status`. The bridge makes no liveness claim and
has no acknowledgement channel.

## Rejected alternatives

- A second `Mux` adapter or pane census: the record is a gesture, not world state.
- `user-var-changed`: pane output has no trustworthy Session or user-gesture identity. (Still
  rejected as a gesture source; since `ADR-0036` the module listens to it only for agentlemancer's own
  focus request.)
- A private WezTerm patch: deployment and maintenance become the feature's prerequisite.
- Editing `.wezterm.lua`: violates Fail at Install Time and claims ownership of user code.
- A modifier or action-strip letter for arming: preserves old left-click Jump but does not provide
  the requested Card-click gesture.
- Rotation by truncate or in Lua: loses inode/ownership discipline and races active gestures.
- Applying polling transition conditions to bridge records: discards the explicit cross-tab fact
  the bridge exists to carry.

## Implementation boundaries

Estimated implementation fill remains below D14's approximately 800-line ceiling per interface:

| Interface | Estimated fill |
|---|---:|
| `agentlemancer-event-log::bridge` format and reader | 300 lines |
| `agentlemancer-ui` sidebar arming, touch rule, footer | 260 lines |
| `agentlemancer-system::bridge` renderer and one-file owner | 380 lines |
| binary watcher, feed consumer and Integration flow | 420 lines |
| doctor module/feed inspection | 240 lines |
| J17 record/click/Spell helpers | 180 lines |
| J17 World A ordered journey phases | 300 lines |
| J17 World B history and recovery phases | 180 lines |

## Addendum 2026-09-08 — the live smoke, and the module's one reach into WezTerm's state

The user ran the smoke this ADR left to them: the module loaded, the feed carried the sidebar, the
target and the arrival, and the cast landed — then the sidebar was painted across its two neighbours
and stayed so. `wezterm cli list` reported the `--top-level` sidebar pane 138 columns wide at
`left_col 0` with its neighbour starting at 41: the Banish half of the cast removed a pane from a
tab holding a top-level split, and this nightly leaves the sidebar's terminal size inflated to its
whole region afterwards (`docs/wezterm-notes.md`, "2026-09-08", with the headless reproduction and the
live heal — a window resize). Not a defect of the arming, the feed or the touch; a defect of the
host that the bridge's headline gesture reaches in the most common layout.

**Two decisions, both measured before being built.**

- **D15 — agentlemancer never paints another pane.** `Mux` gains `list_panes_with_draw_limit`
  (default: the plain listing and no limit), the `WezTerm` adapter answers it from the same
  `wezterm cli list` the tick already makes, and the shell draws and hit-tests every frame within
  the room in front of the intruded neighbour, saying so once as a notice with the remedy. The
  pure rule (`draw_limit_among`) may only under-report; the live shape is a pinned test. Rule D's
  one-listing-per-tick promise (`ADR-0024`) holds: no second crossing.
- **D16 — the module may resize the focused window, and nothing else.** "Never controls WezTerm"
  (D5, `bridge_module.rs`'s A14) is narrowed by exactly one verb: the `update-status` handler, in
  its focused branch, reads the active tab's `panes_with_info()` and, when two un-zoomed rects
  intersect, calls `window:set_inner_size` 20 px wider and back 100 ms later — never in fullscreen,
  at most once per five seconds, the restore under its own `pcall`. A14 now pins the heal's
  placement, gates and order as tightly as it pins the feed write. The module version line stays
  `v1`: the feed format is unchanged, and doctor's `differs` row is what tells a user to reinstall.

**Why not one of them alone.** The clamp is honest but leaves the mux wrong (a neighbour's own
size stays what the defect made it); the heal is a fix but lives in Lua a user may not have loaded,
and cannot run in fullscreen. Together, a user without the module sees a correct sidebar and a
notice; a user with it sees the tab recomputed within a second.

**Honest negatives.** The nudge's visibility and fullscreen behaviour are unmeasured. The cause is
WezTerm's own (`Tab::split_and_insert`/`remove_pane_if`'s stale stored size — `docs/wezterm-notes.md`,
Follow-up 3), and this project files no upstream request. The e2e mux is headless, so the heal is
pinned by text, not by a run; the clamp is pinned at the adapter (pure rule) and compiles through
the shell's one draw seam.

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-12): the feed is retired; `list-clients` is the one focus source

**Status**: Accepted.

The feed this ADR created carries the GUI's **own** pane, tab and window ids. In a GUI that is a client of a mux server (`wezterm connect`) those are not the ids `wezterm cli` reports, so every
consumer that matched them against the cockpit's listing — the arming's bridge touch, the go-to ranking's ordering and both raise confirmations — was matching two id spaces. The decision:

- **`wezterm cli list-clients` (`FocusReading`) is the cockpit's only source of a focused pane id.** The go-to ranking numbers every accepted tick's `Known` reading; the arming's touch (**Touch authority**
  above, D6) is a **transition**: the arming keeps the last reading it consumed and advances it on every accepted reading, a reading counts only when its gather was requested after the arming, and a transition is
  consumed even when its Cast is refused — a `Known` reading that differs from the previous `Known` one and names a born-before, pickable pane (`agentlemancer_ui::focus_touched_pane`, replacing
  `bridge_touched_pane`; the polled rule of ADR-0017 is unchanged and runs first), so a remembered level is never a repeated gesture; two consecutive fresh readings naming a raise's target are said as what the client
  reports, never as a raised window (ADR-0038's amendment). The invariant of ADR-0017 stands: the only permitted failure direction is
  to under-report.
- **The feed is retired.** Bridge v5 writes no `focus.jsonl` and registers no focus-recording handler; the reader, its rotation, the `Wake::Bridge` watch and doctor's `feed:` row go. Files an older module
  wrote are never deleted by agentlemancer; a v≤4 module that stays installed keeps appending until `gent integration install wezterm` rewrites it, and `gent doctor` reports it outdated. The
  data-dir layout loses an entry no program reads: the one-way-door census records it.
- Unchanged: the heal (the addendum below), the `agentlemancer_focus` request, the one escape written to the cockpit's own terminal.

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-12): no raise as a client

**Status**: Accepted.

The bridge raises a window only when its ids are true, i.e. when the GUI hosts the pane in-process. For a pane of a client domain it does nothing. How the Lua tells them apart is ADR-0036's amendment.

## Amendment 2026-12-03: bridge v6 — the focus request carries a per-install token

**Status**: Accepted.

Through v5 the module acted on any `agentlemancer_focus` user variable whose value was a pane id,
from any pane of the GUI's own domain. Setting a user variable takes nothing but printed bytes, so a
remote host's output, a hostile file shown with `cat`, or an agent echoing fetched text could
activate a local pane and raise its window (ADR-0036's corrected "Consequences and limits").

- **The module carries a secret.** Install renders a random 128-bit token (32 lowercase hex
  digits, from `/dev/urandom`) into the module. A reinstall keeps it. The module file is written
  mode `0600` and synced before the atomic rename. This is the module's one substitution; it still
  holds no path.
- **The request carries the secret.** The value is `<token>:<pane id>`. The cockpit reads the token
  from the installed module at each request, through the same read as the version line, and sends
  no request when it cannot read one.
- **The handler checks it first.** A value that does not start with the module's own token and `:`
  does nothing; then the domain gate above runs unchanged.
- The module is `-- agentlemancer bridge v6`. `gentle doctor` calls a v4 or v5 module `outdated`
  and compares a v6 module with this build's rendering for the token it carries;
  `gentle integration install wezterm` upgrades an older module in place.

Unchanged: no feed, the geometry heal, the one escape written to the cockpit's own terminal.
