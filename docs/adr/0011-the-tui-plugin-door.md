# ADR-0011: The TUI plugin door: agentlemancer installs a second opencode plugin, and the install stays automatic

**Status**: Accepted; amended 2026-08-11 and 2026-10-12

> 2026-10-12 (Arc 14): amended by the addendum at the end, "the TUI plugin owns the Session, and
> `tui-v2` says so" — the TUI plugin is now `tui-v2` and reports the shown Session's turn edges, and
> the server plugin reports only from a process that owns its lifecycle (`opencode run`,
> `opencode --mini`). This record's body is left as written.

Taken 2026-08-10, immediately after ADR-0002's third addendum of that day recorded the split
verdict it rests on. One decision, in three halves:

1. **agentlemancer ships a second opencode Integration** — a **TUI plugin**, generated whole like the
   server plugin, marked `agentlemancer-integration tui-v1` — which reports the Session the TUI is
   *showing*: at load, and again whenever the user switches Session inside the same pane.
2. **Its install is fully automatic, and stays inside the Fail-at-Install-Time contract.** The
   step ADR-0002's addendum believed had to be handed to the user ("now go press `shift+i` in
   opencode") **does not exist**. The addendum's premise was wrong in one specific, checkable
   way, and this ADR records the probe that corrects it.
3. **Route changes are detected by a slow poll of `route.current`, never by a hook**, because
   opencode's TUI plugin API structurally has no route hook — and the poll is written so that
   every failure it can have costs a signal and nothing else.

The user sanctioned shipping the TUI plugin with a manual activation step if one survived. None
did. Nothing in this ADR asks the user to type anything into opencode.

## Context

ADR-0002's 2026-08-10 addendum "the event bus is silent on a load" established the prize and the
price. The prize: a TUI plugin's `api.route.current` names the loaded Session ~3 ms after the
module's first line, on a resume as well as a fresh start, and moves on every in-TUI picker
switch (4/4) — the one channel that closes the resumed-Session gap from the reporting side, which
the server plugin's init input, opencode's store, and its whole event bus each refused to close.

The price, as that addendum stated it, was an install agentlemancer's own contract could not perform:

> It is not satisfiable, today, for a package directory *plus* an edit to the user's
> `opencode.json` *plus* an activation record in `<state>/opencode/plugin-meta.json` — a state
> file of another program that agentlemancer would have to either forge or ask the user to produce by
> hand inside the TUI (`shift+i`, type a path).

Two of those three claims are false, and this wave's probe is what says so.

## The install-path probe (2026-08-10): the door is unlocked

Run against `opencode 1.18.16` (`~/.opencode/bin/opencode`, a single Bun-compiled native binary)
in a temp tree holding `$HOME`, `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`, `$XDG_STATE_HOME`,
`$XDG_CACHE_HOME`, `$XDG_RUNTIME_DIR` and `$TMPDIR`, with every child run under `env -i` carrying
exactly those variables. **The real `~/.config/opencode` and `~/.local/share/opencode` were never
opened or written** — verified after the fact: every mtime under both predates the probe's first
minute. The TUI was driven under a private pty, never inside the user's own `WezTerm`. No
network call and no model call was made; no Session was created.

### 1. TUI plugins are configured in `tui.json`, not `opencode.json`

This is the whole correction. Read out of opencode's own binary, `opencode plugin`'s config
writer picks its target file by plugin kind, verbatim:

```js
function G(e){if(e==="server")return"opencode";return"tui"}
function h(o,t){return[z.join(o,`${t}.json`),z.join(o,`${t}.jsonc`)]}
```

— `server` targets add themselves to `<config>/opencode.json`, and **`tui` targets add themselves
to `<config>/tui.json`**. A second, separate loader (`TuiConfig.loadState`) reads `tui.json` /
`tui.jsonc` out of the global config dir, `$OPENCODE_TUI_CONFIG`, and every project `.opencode`
dir, and resolves each entry of its `plugin` array through `ConfigPlugin.resolvePluginSpec`.

The earlier addendum put its entry in `opencode.json`, observed that nothing loaded, and
concluded that a config entry alone cannot activate a TUI plugin. The narrower and true
statement: **an entry in the wrong config file cannot activate anything.**

### 2. A `tui.json` entry alone loads the plugin, first run, with no dialog and no activation record

Written by hand into a temp `<config>/opencode/tui.json`, pointing at an absolute path:

```json
{
  "$schema": "https://opencode.ai/tui.json",
  "theme": "opencode",
  "keybinds": { "app_exit": "ctrl+c" },
  "plugin": [ "/tmp/agm-w29-…/pkg/agentlemancer-tui" ]
}
```

the plugin loaded on the very next `opencode` start, with `<state>/opencode/plugin-meta.json`
**not existing beforehand**, and its factory received the API:

```json
{"tag":"loaded","realRoute":{"name":"home"},"pane":"42"}
```

`plugin-meta.json` appeared *after* that load, holding `"first_time"`, `"load_count": 1`, a
`fingerprint`, and a `"state"` classification of `first`/`same`/`updated`. Read out of the
binary, it is written by `PluginMeta.touch`/`touchMany` at load time and read only to compute
that classification. **It is the loader's own bookkeeping, not a gate.** Nothing agentlemancer writes
needs to go near it, and nothing agentlemancer does not write is missing.

Also confirmed in the same run: the user's own `theme` and `keybinds` in that file were read
normally alongside agentlemancer's entry, so the edit co-exists with a hand-maintained config; and
`process.env.WEZTERM_PANE` was present in the TUI plugin's own process (`"42"`), which is the
claimant ADR-0002's controlling-terminal addendum says may be trusted — the pane's own occupant.

### 3. There is a CLI verb, and agentlemancer does not need it

`opencode plugin <module>` (alias `plug`) exists — "install plugin and update config" — and
`pQ`/`Xq` in the binary accept a **local path** spec (`file://`, absolute, or `./`-relative)
without touching npm at all. Run in the temp tree against a plain package directory:

```
┌  Install plugin /tmp/agm-w29-…/pkg/agentlemancer-tui
◇  Plugin package ready
◇  Detected tui target
◇  Plugin config updated
●  Added to /tmp/agm-w29-…/config/opencode/tui.json
◆  Installed /tmp/agm-w29-…/pkg/agentlemancer-tui
●  Scope: global (/tmp/agm-w29-…/config/opencode)
```

and the file it produced, verbatim:

```json
{
  "plugin": [
    "/tmp/agm-w29-…/pkg/agentlemancer-tui"
  ]
}
```

So a fully-scripted fallback exists. **agentlemancer will not use it**, and the reason is this ADR's
own install contract rather than squeamishness: shelling out to `opencode` means the user is
shown a plan agentlemancer cannot guarantee, since what actually lands is decided by another program's
version; it runs another program's write path over the user's config; and it would be the only
install in agentlemancer that cannot say, before writing, exactly what the bytes will be. Writing the
same JSON ourselves is *more* honest, not less, and it is the same shape as the `settings.json`
edit that Claude Code's Integration already performs. The verb's existence is recorded because it
is the remedy a user has if they ever want to install the package by hand, and because the file
it writes is the specification agentlemancer's own edit matches.

### 4. There is no route-change hook, and this is structural

The TUI plugin API handed to a factory, enumerated live:

```
["app","attention","command","keys","keymap","mode","route","ui","tuiConfig",
 "kv","state","theme","client","event","renderer","slots","plugins","lifecycle"]
```

and `route`'s entire surface, from opencode's own API factory in the binary, verbatim:

```js
route:{register(g){return U.routes.register(g)},navigate(g,w){ra(U.route,g,w)},get current(){return sa(U.route)}}
```

Three members: `register`, `navigate`, and a `current` **getter**. There is no `on`, no
`subscribe`, no `onChange`. The remaining candidate — the shared event bus, `api.event.on` — is
where `tui.session.select` lives, and the binary shows the TUI as its **consumer**, not its
publisher:

```js
X.on("tui.session.select",(L,{workspace:z})=>{ … b.navigate({type:"session",sessionID:L.properties.sessionID}) })
```

That corroborates, from the source side, what ADR-0002's addendum measured from the outside: 846
log lines that did not grow by one across three user-driven picker switches. **Navigation
publishes nothing.** The addendum was right to refuse to claim "fires on change"; the honest
finding is stronger and negative — there is nothing that could fire.

### 5. The generated package, end to end, in a real opencode

The probe did not stop at a hand-written approximation. `agentlemancer-agents`' own generator wrote the
package — `cargo run -p agentlemancer-agents --example emit_tui_package` emits the **same bytes**
`agentlemancer integration install opencode` writes, which is what keeps this evidence from drifting
away from the code — a session was created offline against a headless `opencode serve` on
localhost (no model call, no network), and the TUI was resumed against it:

```
opencode --session ses_0126df11fffeh3vjpEZu4nGPqU
```

The stand-in reporter recorded, in full, everything the plugin sent it across a 16-second run —
that is eight poll ticks:

```
ARGV: hook opencode --events-root /tmp/agm-w29-…/log/events
{"type":"agentlemancer.session.attached","session":"ses_0126df11fffeh3vjpEZu4nGPqU","directory":"/private/tmp/agm-w29-…/proj","pane":"42"}
```

**One event**, naming the Session the pane was resumed with, through the *same* hook command line
the server plugin uses, carrying the pane out of `$WEZTERM_PANE` — and then eight ticks of
silence, because the answer did not change. A bare `opencode` in the same tree, on the `home`
route, emitted **nothing at all** across its whole run, which is the other half of the contract:
one Session named, or no event.

That is the resumed-Session gap, closed, from the reporting side, by the bytes agentlemancer ships.

### 6. What a failing TUI plugin does to the TUI, measured

Three deliberate failures, each driven end to end under the pty:

| Failure | What opencode did |
|---|---|
| `tui.json` names a directory that does not exist | TUI started and rendered normally; the entry resolved to itself and loaded nothing |
| The plugin's `tui()` factory **throws** | TUI started and rendered normally; nothing on screen, no exit |
| An **unwrapped** throw inside a `setInterval` callback, 4 times over 12 s | TUI kept rendering; no crash, no visible error |

(One more, from the same tree and worth knowing: `opencode --session <id>` for an id the store
does not hold prints `Error: Session not found: …` and exits **before any plugin loads**. A
Resurrect aimed at a Session opencode has forgotten therefore produces no event at all, rather
than an event about the wrong thing.)

These are recorded as facts about the host's tolerance, **not as permission**. agentlemancer's plugin
still wraps every callback and swallows every failure, for the reason the prime directive gives:
a promise that "agentlemancer dying must affect nothing" cannot be delegated to another program's
error handling, which is free to change in the next release. What the measurements do buy is a
bounded worst case for the one hazard the addendum named — the blast radius moving onto the
render thread — and it is smaller than feared.

## Decision

### The generated TUI plugin, `tui-v1`

A package directory agentlemancer owns, in **agentlemancer's own data dir**, never inside opencode's config
dir (opencode already manages a `package.json`, `node_modules` and a `.gitignore` there; agentlemancer
adds nothing to that tree but the one config line):

```text
<data_dir>/integrations/opencode-tui/package.json   # marked, generated whole
<data_dir>/integrations/opencode-tui/tui.js         # marked, generated whole
```

`package.json` declares `exports["./tui"]` — the entry `ConfigPlugin` looks for — and nothing
else. `tui.js` imports `node:child_process` and nothing else: **no dependency**, so nothing is
ever installed into the user's machine on agentlemancer's behalf, and the package needs no
`node_modules`.

What it does, and the whole of what it does:

- On load, and on every poll tick, read `api.route.current`. Its shape is not inferred: opencode's
  own mapper builds it, verbatim from the binary —
  `if(U.data.type==="session")return{name:"session",params:{sessionID:…}}`.
- `{name:"session",params:{sessionID}}` yields exactly one Session id; `{name:"home"}` yields
  none. **One Session named, or nothing at all** — the `single(…)` discipline, structural here
  rather than parsed, since a route cannot name two Sessions.
- When that id **differs from the last one reported**, spawn the reporter detached,
  fire-and-forget, with the same four fields every opencode event carries:

| Field | Value |
|---|---|
| `type` | `agentlemancer.session.attached` |
| `session` | `route.current.params.sessionID` |
| `directory` | `api.state.path.directory` when it is a non-empty string, else `process.cwd()` — both observations, neither a guess. The first is the same field, under the same name, that the server plugin receives in its own input; it was read live in the probe (`{"home":…,"state":…,"config":…,"worktree":…,"directory":"/private/tmp/…/proj"}`, `ready: true` at load) |
| `pane` | `process.env.WEZTERM_PANE` |

  This is ADR-0002's designed-but-ungated **contract v4**, resurrected verbatim, sourced from
  `route.current` instead of an argv the server plugin never sees. The wire does not move: four
  fields, one new `type` value, in agentlemancer's own namespace, add-only.
- Never an event whose `session` is null, and never a **truncated** id: an id longer than
  `MAX_SESSION_CHARS` (256, the same number `HookEventV1::MAX_NOTE_CHARS` uses) is dropped
  entirely rather than cut. A note is a hint and may be truncated; **an identity may not** —
  a shortened id is a different id, which is to say a lie about which Card this is.
- On `api.lifecycle.onDispose`, clear the timer. The timer is `unref`'d, so it can never be the
  reason opencode is still running.

### The poll, and why 2 seconds is the honest number

There is nothing to subscribe to (finding 4), so the choice is a poll or nothing, and the
interval is a real trade-off stated rather than tuned:

- **What it costs, per tick:** one property read and one string comparison, on the render thread.
  No allocation that survives the call, no I/O, no `await`, and **no spawn unless the answer
  changed**. At 2 s that is ~30 reads a minute in a process that redraws far more often than that
  for its own reasons.
- **What the latency buys nothing to shorten:** the event only matters when a *human* switched
  Session in a picker and is now reading the screen. Two seconds is under agentlemancer's own attention
  window and comparable to its poll tick; a faster poll would not change what any Card shows.
- **Why not slower:** between the switch and the next tick, agentlemancer believes the pane still hosts
  the previous Session — a claim that is now wrong, and `Jump`, `Call` and `Slay` aim by it. The
  interval is therefore the width of a window in which agentlemancer can be *wrong about a pane*, and
  it is kept to a couple of seconds for exactly that reason, not for freshness.
- **Dedupe is on the value, not the tick.** One event per (Session, arrival) — a poll flood is
  structurally impossible, and a user switching A → B → A emits three events, which is correct:
  each one re-earns the pane for the Session that now occupies it.

The event files are additionally protected by ADR-0006's rotation caps regardless of what any
plugin does, which is the belt this braces.

### The install: two targets, one plan, one order

`gent integration install opencode` now plans **three writes** rather than one:

1. `<opencode config>/plugins/agentlemancer.js` — the server plugin, `v3`, unchanged.
2. `<data_dir>/integrations/opencode-tui/{package.json,tui.js}` — the TUI package, `tui-v1`.
3. `<opencode config>/tui.json` — the user's file, merged: agentlemancer's absolute package path added
   to the `plugin` array, everything else preserved.

**They are one plan, not two independently-reversible steps**, and the decision is forced by what
a half-applied install means rather than by a preference for transactions. `crate::install::apply`
already classifies *every* write against disk before performing *any* of them, so drift in the
user's `tui.json` aborts with the package tree untouched, and vice versa — the all-or-nothing
property this needs already exists and is already tested. What does not exist is a rollback of a
write that succeeded before a later one failed on I/O, and inventing one is refused for the reason
the module docs already give: a rollback that can itself fail halfway is worse than an idempotent
re-run.

So the residual risk is handled by **ordering**, which is where the two-target danger actually
lives:

> **The package tree is written before `tui.json`, and `tui.json` is removed before the package
> tree.** Install writes what nothing points at yet; uninstall stops pointing before it removes.

In every partial state either order can leave, opencode sees one of exactly two things: a config
that names nothing agentlemancer wrote (inert), or a config naming a complete package. The dangerous
state — a config naming a directory that is missing or half-written — is unreachable by
construction. It is also, measured (finding 5), the *least* harmful of the failures rather than a
crash; the ordering rule is what makes that measurement not have to matter.

`plan → show → apply` is otherwise untouched: every one of the three writes is printed whole, with
its current content and its exact replacement, before anything is written. Uninstall removes
exactly what install wrote — agentlemancer's `plugin` entry out of `tui.json` (the file itself is left
in place, with the user's own settings intact, and is not rewritten at all if it holds no agentlemancer
entry), then the generated package files, recognized by `GENERATED_MARKER_PREFIX` exactly as the
server plugin is. A `tui.json` that is not strict JSON is `ConfigUnparseable` and aborts
untouched — the same refusal `settings.json` already gets, for the same reason: agentlemancer will not
guess at the shape of a file it is about to rewrite.

### Two markers, because there are two contracts

`GENERATED_MARKER` stays **`agentlemancer-integration v3`**: the server plugin's content contract does
not change in this wave — same three events, same four fields. The TUI package carries its own
**`agentlemancer-integration tui-v1`**, and the two versions move independently, because they describe
different generated artifacts. Both share `GENERATED_MARKER_PREFIX`, so `is_generated` — the one
predicate install and uninstall agree on — recognizes either, of any age.

### The fold: identity and liveness, never a state

`HookEventKind::SessionAttached` → `TransitionKind::Started`, exactly as ADR-0002's v4 contract
specified and for exactly its reason. `reconcile` maps `Started` to **no `Claim` at all**, which
is what "was already running" has to mean: liveness at that instant, a pane claim, an identity —
and a Card that reads `Unknown` until a real transition speaks. The kind stays its own spelling
so the event log and `doctor` can still tell "was just created" from "was already showing" apart;
the meaning is shared so `reconcile` keeps weighing meanings rather than spellings.

## Consequences

- **The resumed-Session gap closes from the reporting side.** An opencode Session resurrected
  through `--session` announces itself within milliseconds — identity, folder, pane — instead of
  depending on a process-table sample and a command-line recognition rule. The 2026-08-09
  argv signal stays exactly where it is; it is now corroboration rather than the only witness.
- **A Session reached through the in-TUI picker becomes visible at all.** Before this, switching
  to Session B inside a pane left agentlemancer believing that pane still hosted Session A —
  stale, wrong, and aimed at by Jump, Call and Slay.
- **agentlemancer maintains two opencode Integrations.** Both are installed and removed by one command
  and reported by one `doctor` section, but they are two generated artifacts with two markers,
  and a future wave that changes one must not silently move the other.
- **agentlemancer reads the observed program's UI position.** `route.current` is navigation state, not
  an announcement, and that is a wider Hyrum's-Law coupling than the four fields the server plugin
  reads. It is accepted deliberately, with the narrowest possible use: the Session id, and nothing
  else. `api.state.session.get/status/messages` sit right beside it and would let this plugin read
  the observed conversation; the payload contract stays at four fields precisely because that
  width exists.
- **Code runs on the user's render thread.** Every callback is wrapped, every failure swallowed,
  the timer `unref`'d and disposed. The cost of a swallowed failure is a gap in agentlemancer's
  signals, which agentlemancer shows as `Unknown` — never a cost pushed back onto opencode.
- **A `v3`-only installation keeps working untouched.** The server plugin is unchanged; a user who
  never re-runs install simply never gets the new event, and nothing they have degrades.

## What this corrects in ADR-0002

Its 2026-08-10 addendum "the event bus is silent on a load" stands in full on its *findings* — the
server plugin's init input names no Session, the store is not touched by a resume, the event bus
publishes nothing on a load or a switch, and `route.current` is the one channel that answers. What
does not survive is its **assessment of the install**, points 2 and 4 of that section:

- "It cannot be installed the way this ADR requires installs to work" — **false**, and this ADR's
  probe says exactly why: the config file is `tui.json`, and `plugin-meta.json` is written by the
  loader rather than read as a gate. Nothing has to be forged, and nothing has to be typed into
  opencode.
- "a push-based subscription exists in principle … so 'fires on change' is, for now, an untested
  claim" — the claim is now **settled negative**: `route` exposes `register`, `navigate` and a
  `current` getter, and nothing else. There is nothing to subscribe to, and this ADR polls and
  says so.

Point 1 (it is a second plugin, not a new version of the first) and point 3 (the blast radius
moves onto the render thread) stand, and are paid for above rather than argued away.

## Addendum (2026-08-11): what the live QA run found, and the two rules it forced

A real-opencode QA run verified the happy path — a resume becoming a Card in about two seconds
with no message typed, install and uninstall airtight, the dedupe holding — and found two design
defects that the door itself created or exposed. Both are fixed here rather than deferred, because
each one makes agentlemancer say something false.

### A birth certificate is not a current address (HIGH)

**The repro.** A pane launched as `opencode --session A`; the user then switches to `B` in the
in-TUI picker. The plugin does exactly what this ADR designed — `attached(B, pane 6)` — and the
result was that **neither** Session held the pane, permanently.

**Why.** Rule L2's argv identity is read from the kernel's record of how the process was
*invoked*, so it says `A` forever and can never be rewritten. `B`'s attached event says `B`. The
two contradict; "one pane, one claimant" takes the pane from both; and no future tick can break
the tie, because the argv is immutable for the life of the process. Meanwhile
`RefusalReason::PaneNotVerified`'s prose promised "the next tick may verify one" — false forever.

**The rule.** Wave 27's doctrine one level up: *a dead claim does not vote*, and **a birth
certificate is not a current address**. An `argv`-derived pane candidate yields its pane to
another Session's own C-hook claim on it, when that claim is one this tick would act on (fresh, or
revalidated, and not itself outclaimed). Only the `argv` channel yields — a pid a program's own
*store* named is a stamped claim about a Session, and its own freshness already governs it.
Alongside it, "the pane's freshest claimant is the pane's truth" now applies to Rule V's C-hook
candidates as it already did to Rule L2 and to revalidation's leg 3, which is what makes the
switch *back* work instead of re-contesting the pane into nobody's hands.

**(a) What happens to `A`.** Nothing takes its life; something takes its *place*. Rule L1 reads
the links themselves and is untouched, so `A` stays alive on its own process — which is the truth,
because opencode holds every Session of a window in one process and `A`'s history is still loaded
one keystroke away — and with no state signal of its own it reads `Unknown`. It has **no pane**,
so Jump, Call and Slay refuse it, correctly in all three directions: there is nowhere to go,
nothing to bring, and the process that would be signalled is the one drawing somebody else's
screen. **The residual, stated rather than hidden:** agentlemancer cannot distinguish "a background tab
of this process" from "this Session's process is gone and a same-`argv` process lingers". Both read
alive-and-paneless — `Unknown` rather than `Dead`, no pane rather than a wrong one, which is the
cautious direction in both halves.

**(b) Ordering.** No tick times, and no synthetic stamp for the argv: the argv is not compared *by
time* at all, because it is not a statement about the present to begin with. What is compared is
hook claim against hook claim on the same pane, through the same `last_seen_at` that Rule L2's
lapse and revalidation's leg 3 already use.

**(c) and (d).** A fresh attached event for the **same** Session the argv names is corroboration,
not contradiction — there is no rival, nothing is superseded, and the two chains agreeing mint
`Linked` exactly as before. The switch **back** re-verifies `A` through the newest event, and `B`
yields the pane rather than contesting it. Both are pinned by tests written on the QA repro shape.

**The uncomfortable case, chosen deliberately.** A switch the user made *hours* ago leaves a claim
that is stale but which revalidation re-earns; that claim still takes the pane, and the running
process's `argv` does not rescue the Session it was launched with. An old statement about what is
on the screen outranks a statement that was never about the screen at all. `PaneNotVerified`'s
prose is honest again either way: the next picker switch really can verify it.

### Burial provenance (MEDIUM)

A Session buried by ADR-0008's **first-start** pass — a snapshot of one instant, not a user
choice — stayed invisible forever once it later came alive, because Rule T excluded buried Cards
unconditionally while CONTEXT.md promises "only the user Buries". `state.json` gains an add-only,
optional `adopted` array recording which burials were the pass's own; Rule T auto-Raises one on
live evidence and never a user's. **Absent means "the user's own"** — the only default that cannot
undo something a person did, at the named cost that the defect persists on pre-existing files
until such a Session is Raised once by hand. Full reasoning in ADR-0008's own 2026-08-11 addendum,
where the tension it repairs was first written down.

## Addendum (2026-10-12, Arc 14): the TUI plugin owns the Session, and `tui-v2` says so

Intent A7: **state reporting moves into the TUI plugin.** Two findings from the Arc 14 spike made
the v1 split untenable: the server plugin forwards a task-tool subagent's
own `session.created`/`session.idle` from inside its parent's process and pane, so a subagent got
its own Card (P9); and after an Esc-Esc interrupt the server plugin's `session.idle` lands *after*
the turn's own end, saying a second, later thing about the same turn (P4). Both are the same
fault: two observers of one Session, neither of which knows about the other.

**One process reports one Session, and in the full TUI that process is the TUI worker.**

What is written above this line is the 2026-08-10 record, unamended: where it says `tui-v1`, that
was the generation decided then, and this addendum is the thing that moved it.

1. **`tui-v2`** (`agentlemancer-integration tui-v2`) reports the shown Session's *turn*, not just its
   arrival: identity plus the level it can read at attach time, then one edge per level *change*,
   with the Session's task-tool subagents folded into the root's aggregate level and never
   reported under their own ids. Dedup is against the level already spoken for — in flight, else
   committed — and a failed emission rolls its baseline back, so a level is neither repeated nor
   lost.
2. **The server plugin keeps its `v3` marker and its shipped behaviour byte-for-byte in the
   process that owns its lifecycle** — `opencode run` and `opencode --mini`. In any other process
   (`serve`, `web`, `attach`, an `--attach` client, and the TUI worker) its `agentlemancer` export
   returns `{}`: no `event` hook, so nothing is spawned and nothing is claimed. The argv rule that
   decides is adapted from herdr (commit `a124eed7`, Apache-2.0; attribution in `NOTICE`).
   `GENERATED_MARKER` deliberately did not move with it (operator park `f48`): what a `v3` file
   *writes* is unchanged — only *where* they are written moved. Doctor therefore reports a
   pre-upgrade server plugin as differing rather than outdated, and one
   `gent integration install opencode` rewrites both halves.
3. **Both halves are one install again.** Install rewrites an installed `tui-v1` or `tui-v2`
   generated package in place — recognition is the shared `GENERATED_MARKER_PREFIX`, never the
   version — refuses a foreign occupant at either generated file with nothing written, and
   uninstalls either generation, removing only agentlemancer's own `tui.json` entry.

The prime directive is what shaped the v2 body, since it now runs on the render thread with more
to do: every callback body wrapped whole, the hydrate of pending asks off the tick on a detached
promise chain, the timer and both reporter handles unref'd, and no read of `state.session.messages`
— the API sits beside a conversation the plugin has no business forwarding.
