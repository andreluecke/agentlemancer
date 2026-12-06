# ADR-0002: Agent state via permanently installed passive hooks that append to disk

**Status**: Accepted; amended 2026-08-08, 2026-08-09, 2026-08-10, 2026-08-11, 2026-10-20 and 2026-11-12

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

Claude Code state (Busy / Waiting / Idle) and session identity come from hooks (`SessionStart`, `UserPromptSubmit`, `Stop`, `SessionEnd`, `Notification`) installed **permanently and globally** into `~/.claude/settings.json` by an explicit `agentlemancer integration install claude` command (with a clean `uninstall`). The hook command is a tiny, defensive, fire-and-forget reporter: it appends an event (session id, cwd, `WEZTERM_PANE`, event type) to a per-session file in agentlemancer's data dir and unconditionally exits 0, fast — it never blocks, never decides, never signals a live process. agentlemancer watches those files; when agentlemancer isn't running the hooks cost a few milliseconds per event and the files double as backfill, so a later-started agentlemancer reconstructs current state from disk. opencode follows the same explicit-install pattern with an event-bus plugin (`permission.asked` → Waiting, `session.idle` → Idle) in `~/.config/opencode/plugins/`. Corroborating zero-config signals — `~/.claude/sessions/<pid>.json` (undocumented), transcript mtime, tty-based process liveness, opencode's SQLite for titles/catalog — patch hook gaps and cover sessions started before installing the integration.

Two amendments from the principles review (2026-08-07):

- **The hook contract is a one-way door** (Reversibility): the command lines written into users'
  settings keep firing across every future agentlemancer upgrade, so old hooks will emit events into a
  new agentlemancer's data dir. The event-file format is therefore **versioned and add-only** from day
  one — fields and event kinds may be added, never renamed, retyped, or removed — and gets the
  same review bar as a public trait.
- **A live agent whose signals are insufficient is `Unknown`, never a guess** (prime directive:
  never lie about state): Waiting and Idle are only ever derived from fresh, sufficient signals;
  a hand-started session without the integration, hooks from an older agentlemancer, or a broken
  corroborating signal yield `Unknown`, shown as such.

## Considered options

- **Screen scraping with herdr's Apache-2.0 manifest library** (poll `wezterm cli get-text`, match per-agent TOML regex rules). Technically attractive and battle-tested, but rejected on license provenance: the herdr repo was AGPL-3.0 until 2026-08-03 and was not approved for reuse under that evaluation; the relicense was too recent to clear re-evaluation. Writing our own manifests from scratch stays available as a future corrective layer (the format idea is not protectable) but means owning silent-breakage pattern maintenance forever.
- **cmux's approach** (wrapper shim on PATH injecting `--session-id` and per-launch `--settings` hooks). Its code is GPL-3.0 + commercial dual-license, so only the mechanism was considered. The per-launch injection exists because cmux ships invasive *blocking* hooks (remote permission approval) that must never outlive cmux; our hooks are passive, so global installation is safe, simpler, and — unlike the shim — covers hand-started sessions with nothing on PATH.
- **Undocumented `~/.claude/sessions/<pid>.json` `status` field as sole source**: zero-config but internal format (the field appeared between minor versions); demoted to corroboration.
- **Hooks known limitation** (why herdr abandoned them for state): they can miss transitions like escape interrupts and permission-approval results. Accepted, mitigated by the corroborating signals; a scraping layer can be added behind the adapter interface if gaps prove annoying in practice.

## Addendum (2026-08-08): opencode has no exit event, and never will under this contract

The opencode plugin contract shipped is marker v3: it reports `session.created`, `permission.asked`, and `session.idle` — `session.created` was added in v3 over v2's two-event allow-list, for the same reason `SessionStart` exists on the Claude Code side (identity and cwd as soon as a Session begins, not only once it goes idle or asks for permission).

Research directly against the opencode plugin-API source, done while implementing the v3 contract, established that there is **no per-Session exit event to add**, at any version: `session.deleted` fires when a Session is deleted *from opencode's own storage* (an explicit user delete), not when the process that was running it exits; `global.disposed` fires on plugin teardown but carries no session id, so it cannot be attributed to any one Session even if it were wired up; and opencode's plugin host does not deliver location-less events to plugins at all, which rules out any other event shape that might otherwise have named a Session on its way out. In short: nothing in the opencode plugin API tells a plugin "this Session's process just exited", ever, at any known or plausible future marker version — the gap is structural to the host, not a version this plugin has not yet been updated for.

The consequence, recorded here because ADR-0002's own body still frames "corroborating signals patch hook gaps": for opencode, the gap this specific hatch cannot patch is not corroboration's job to close. **opencode session death is detected through `core::reconcile`'s attribution-refined Rule L2**, not through a hook or plugin event — the pane a quit opencode Session leaves behind is judged dead by asking whether any process still on that pane's tty is attributed to opencode, once hooks stop supplying a fresher claim. See `crates/agentlemancer-core/src/reconcile.rs`'s Rule L2 documentation for the mechanism, its accepted false-`Dead` risk, and the nested-multiplexer carve-out that keeps a `tmux`/`screen`/`ssh`-fronted opencode Session from being caught by the same refinement.

## Addendum (2026-08-09): the event's `pane` is `$WEZTERM_PANE`, it lies for detached sessions, and the reporter now guards it

ADR-0002's body lists `WEZTERM_PANE` among the fields the reporter appends. What that field **is** was never stated, and the omission turned out to matter: `pane` is the value of `$WEZTERM_PANE` in the reporting process's own environment, and nothing else. It is not an observation of where the agent runs, and no hook can make it one. `WezTerm` exports the variable into the process it starts in a pane, and **every descendant inherits it unchanged, forever**, whether or not it has anything to do with that pane.

For an agent running in the pane, the inheritance is exactly right and this is why the field works at all. For an agent that **detached** — Claude Code's `bg-pty-host`, a background or scripted run, anything launched from a pane and then run with no controlling terminal — the inherited value describes a pane the process never occupied, and the hook reports it with the same confidence as the real occupant's. Observed live on the author's machine while investigating: **five Claude Code Sessions claiming one pane**, of which one was the pane's own process, three had exited, and the freshest claimant was a detached run with no tty at all.

That is not a cosmetic inaccuracy. `core::reconcile`'s Rule L2 treats the freshest claimant of a pane as the pane's truth (the *lapse*), so a detached Session's inherited claim evicts the pane's real occupant from its own liveness: the Card reads `Dead` while its agent is visibly on screen.

**The guard (`crates/agentlemancer/src/reporter.rs`): the reporter includes `pane` only when its own process has a controlling terminal.** The check is one non-blocking, read-only `open` of `/dev/tty` whose handle is dropped without reading a byte — no dependency, no subprocess, no path that can panic. `ENXIO` (the kernel's own "this process has no controlling terminal") is read as an absence and suppresses the pane; **any other failure is inconclusive and changes nothing**, because a possibly-wrong pane is the known status quo while a hook that crashed or hung over its own diagnostics would break the one promise this ADR makes. The suppression covers the opencode plugin's `pane` field too: the plugin forwards `process.env.WEZTERM_PANE` by hand, which is the same variable with the same provenance.

**The wire format does not move.** `pane` has been optional since v1 and an omitted pane is a valid v1 event, already read by every agentlemancer as the honest absence it is. This is a narrowing of when a field is *populated*, not a change to what the field means — inside the add-only contract, not an exception to it.

**What this cannot catch, stated as a limitation rather than left to be discovered.** A Session hosted *inside* an attached process — a sub-session, or an agent spawned by the agent occupying the pane — inherits both the environment variable and the controlling terminal. Its claim passes this guard and is still not an observation. Nothing available to a hook can separate that case from the pane's own agent reporting: they are two processes in one terminal session, on one tty, holding one environment. `core::reconcile`'s Rule L2 carries the residual as a named, accepted failure direction.

**The companion fix, same date, on the observing side** (`agentlemancer_system::ps`, `agentlemancer::gather`): the tick's process table now also includes tty-less processes attributed to an Agent Program, gathered with `ps -A -o tty=,pid=,ucomm=,args=` and filtered to the rows whose tty column is the no-tty marker. Until then, the ttys worth inspecting were learned from the panes alone, so a detached agent's process was never in the table and the pid its own store names could never be confirmed — Rule L1 had nothing to look at, and a detached-but-alive Session had no liveness path whatsoever. These observations carry no tty, so they join no pane: they can be found by pid (Rule L1) and they can never become a pane's occupant (Rule L2), a pane candidate (Rule V), or a Slay target (Rule P).

## Addendum (2026-08-09): a process's own argv is a sixth signal, and it is opencode's only start signal

The addendum above ends by naming what opencode's plugin contract structurally cannot report:
there is no per-Session exit event, at any marker version. The 2026-08-09 live-run investigation
found the mirror-image gap on the way *in*, and it is the more expensive one.

**A resumed opencode Session emits no plugin event at all.** `session.created` fires when a Session
is created, not when an existing one is resumed; `permission.asked` and `session.idle` fire only
once the agent has something to say. So `opencode --session <id>` on a Session whose only hook
event predates a `WezTerm` restart produces: no C-hook pane (the remembered pane id is gone), no
C-tty pane (opencode's store names no pid — `Evidence::Touched` only), and therefore no liveness at
all. Observed live: a Card that stayed `Dead` while its agent sat at its prompt on screen, so every
come-here press ran `opencode --session ses_01dc78c5…` again — **two live processes, one Session,
panes 8 and 9**.

Throughout that incident the process table said so plainly. `ps` reported `opencode --session
ses_01dc78c5…` in `args` the whole time; `agentlemancer::gather` read that row, attributed it to
opencode, printed it in `gent doctor` — and discarded the one field in it that named the Session.

**The decision: an Agent Program's own resume invocation, parsed back out of `argv`, is an
observation of that Session, and `reconcile` reads it.** Concretely
(`crates/agentlemancer-core/src/reconcile.rs`, Rule L1's second leg and Rule V's C-tty):

- `AgentProgramAdapter::session_in_argv` parses a process's command line back into the `SessionId`
  its own `resume_argv` would have written there. One program, one place: the flag is spelled once
  in the adapter that execs it, and read back by the same adapter.
- `agentlemancer::gather` — the single attribution funnel that already fills
  `ProcessObservation::program` — asks *only* the adapter whose program the process was already
  attributed to, and records the answer in `ProcessObservation::names_session` as a program-
  qualified `CardId`. Attribution first, parse second: a process whose `argv[0]` is not that
  program's own binary is never even asked.
- `reconcile` treats a `names_session` naming a Card as a **confirmed pid link** — the same value
  Rule L1 already builds from `Evidence::Process`, and therefore L1-grade liveness and a Rule V
  C-tty pane candidate on that process's tty. It is `fresh` unconditionally, because unlike a
  file's pid it has no stamp to age: the process table is this tick's own reading.

**Why this ranks with L1 rather than below a hook claim, stated rather than assumed.** Wave 17's
lesson was that *claims* lie and *observations* do not: a hook's `pane` field is whatever
`$WEZTERM_PANE` held in some process's environment, which the addendum above had to guard because a
descendant inherits it forever. `argv` is not of that kind. It is the kernel's own record of how a
process was invoked, read from the process table in the same pass that establishes the process is
running, about a process the same pass attributed to the program by exact path-component match.
Three independent parties — the OS, the recognizer, and the program's own flag — and no inheritance
channel. It may therefore mint a pane link, which a stale hook claim on its own may not.

**Four guards, because this is another program's surface (Hyrum's Law).**

1. **Positive recognition or nothing.** The parse is an exact token match on the program's own
   resume flag followed by a non-empty argument, over `argv` split on whitespace — never a
   substring search, never a regex over the line, never "the last argument that looks like an id".
   Anything unrecognized is `None`, which is the honest absence and costs exactly what today
   costs.
2. **A session id matching no Catalog Session contributes nothing.** `names_session` never adds a
   candidate Card and never auto-Tracks: it can only speak about a Session some *other* family
   already knows about. A typo'd `--session` on somebody's command line is invisible.
3. **Ambiguity mints nothing *on this channel*.** Two processes naming the same Session on two
   ttys — exactly the double-spawn this addendum exists to end — resolve to two candidate ttys,
   and Rule V's C-tty answers `None`. What that does **not** mean is that the Card ends up with no
   pane at all: C-tty is one of Rule V's two chains, and a Session that also carries a *stale hook
   claim* on one of those panes can still have that claim re-earned by Rule V's own stale-link
   revalidation — which is reached precisely because C-tty declined. So the honest statement is
   narrower than "no pane is minted": **this channel contributes no pane candidate when it is
   ambiguous, and it never overrides a live claim on another chain** (the 2026-08-10 addendum
   below narrows the second half: a *dead* C-hook claim — too stale to mint and which this tick
   cannot re-earn — is no longer a claim this channel has to yield to). The residual is bounded
   and named: the
   pane so minted carries
   `PaneProvenance::Revalidated`, which corroborates the Session's *program* and never the Session,
   so Rule P refuses to mint an `AttributedProcess` through it and **Slay can never be aimed
   through this ambiguity**; Jump and Call could be, and both are now refused outright by Rule C
   (below).

   The case is real rather than theoretical — it was found by the wave-19 adversarial review's own
   repro — and it is what **Rule C, the Contested badge** (`core::reconcile`, CONTEXT.md
   "Contested", ADR-0007) exists to answer: when this channel places running processes for one
   Session in more than one pane, the Card says so, and Jump, Call and Slay refuse with the panes
   named rather than silently picking one of two bodies.
4. **Claude Code is deliberately excluded, and this is a rejection rather than an omission.**
   `claude --resume <id>` does carry a session id, and `claude_code::session_in_argv` still answers
   `None`. Resuming a Claude Code Session **forks a new Session id**: the id on the command line is
   the *predecessor*, and the running process belongs to the successor. Reading it would hang a
   live process's liveness — and a pane link — on the Card of a Session that genuinely ended,
   which is the immortal-`Idle` lie `reconcile`'s Rule L2 lapse was written to remove, re-entering
   through a new door. If a future Claude Code prints the successor's id in its own argv (or a
   flag that does not fork appears), this becomes a two-line change in one adapter; until then the
   answer is `None` and the reason is here.

**A named residual of reading `argv` as text.** The process table hands the command line over
space-joined (`ProcessObservation::args`), and this parse splits it on whitespace — so a session id
containing a space, or one a shell quoted, is not the token that follows the flag and is therefore
**not recognized**. That is the safe direction and the only one available: `ps` does not preserve
argument boundaries, so no parser reading its output can reconstruct them, and the alternative to
declining would be recognizing a *prefix* of somebody's id. Both supported programs mint opaque
whitespace-free ids (`ses_01dc78c5…`, a UUID), so the case is not reachable today; if one ever
stops, the symptom is this channel going quiet for those Sessions — the behaviour that existed
before it, never a wrong Session.

**Failure direction, chosen deliberately.** This channel can only ever *add* liveness and pane
links, never remove them, so its failure mode is a Card that reads alive when its process is a
zombie of the same command line — bounded by the process table being this tick's own reading, and
strictly better than the `Dead` it replaces, which invited a duplicate spawn. What it cannot do is
fabricate a *state*: every state above `Unknown` still needs its own fresh claim from a different
family (Rule S), and this channel makes no claim about what the agent is doing.

## Addendum (2026-08-10): the controlling-terminal guard inspected the wrong process, and is narrowed to the field it was written for

The addendum above is right about `$WEZTERM_PANE` and wrong about the *scope* of its own guard,
and the wrongness shipped: **the guard was applied to the opencode plugin's `pane` field, which
is not the environment variable the guard reasons about.** Every opencode event agentlemancer has
written since wave 17 carries `"pane":null`; every opencode event written before it carries a
real pane. Observed live on 2026-08-10: `ses_018b44455…`, an opencode Session visibly working in
pane 10, reported `session.idle` with `pane: null` and was never given a Card at all.

**The mistake, precisely.** The guard's premise is that a *claim* about a pane is only honest
when the process making it is in a terminal session at all — because `$WEZTERM_PANE` is inherited
by every descendant forever, so a detached descendant's copy describes somebody else's pane. That
premise is about **the reporter's own environment**, and the reporter is the wrong process to ask
about the plugin's field. The plugin's `pane` is `process.env.WEZTERM_PANE` read **inside
opencode itself** — in the process that *is* the pane's occupant, at the moment the event fires.
It is the claimant's own reading, forwarded; the reporter is a courier that never had it.

And the courier is detached by construction. The generated plugin spawns the reporter with
Node's `detached: true`, which is `setsid(2)`: the reporter is a session leader with no
controlling terminal, so `open("/dev/tty")` answers `ENXIO` **every single time**, and the guard
fires on **every opencode event that has ever been reported**. The addendum above described this
as "the suppression covers the opencode plugin's `pane` field too: the plugin forwards
`process.env.WEZTERM_PANE` by hand, which is the same variable with the same provenance". The
variable is the same. The *process whose environment it was read from* is not, and that is the
only thing the guard measures.

**The correction: the guard applies to `pane_from_env()` and to nothing else.**

- `pane_from_env()` — `$WEZTERM_PANE` in **the reporter's own** environment, which is what a
  Claude Code hook has and all it has — is guarded exactly as the 2026-08-09 addendum specifies,
  for exactly the reason it gives. Nothing about the Claude Code path changes; the five-Sessions-
  one-pane incident that motivated the guard is still fixed, because that incident was a detached
  *Claude Code* run whose only pane claim came from its own inherited environment.
- `Payload::pane` — the field, populated today only by agentlemancer's own opencode plugin running
  in-process with the claimant — is **trusted**, and is what the event carries when the guarded
  environment reading yields nothing.

In code (`crates/agentlemancer/src/reporter.rs`) the composition inverts: `claimed_pane(terminal,
pane_from_env()).or(parsed.pane)` rather than `claimed_pane(terminal, pane_from_env().or(
parsed.pane))`. The environment still wins when it is trustworthy, so an attached reporter
behaves exactly as it always has.

**What is still true, and is now the honest limit of the guard.** The payload field is only as
good as the program that fills it, and today exactly one program fills it: agentlemancer's own
generated plugin, whose four-field payload is specified in `agentlemancer_agents::opencode` and whose
`pane` is read in the opencode process. A hand-written hook, or a future program's payload, could
put anything there — the same standing assumption every other field on the wire already carries
(`session`, `cwd`, `kind` are all taken on the producer's word), and the same one Hyrum's Law
tells us to re-verify rather than remember. What the reporter must not do is *pretend* to have
verified it: the guard measured the courier and reported the result as though it were about the
claimant, which is the shape of lie the prime directive's second clause names.

**Why the tests did not catch it, recorded because the gap is the more expensive lesson.** The
reporter's own unit test `a_detached_reporter_drops_the_payloads_pane_too_and_still_appends_its_
event` pinned the bug as intended behaviour — it was written from the wrong premise, so it passed
for three waves. The end-to-end suite could not have contradicted it, because **the e2e opencode
stub does not spawn the reporter the way the real plugin does**: the playground invokes
`agentlemancer hook opencode` as an ordinary child of the test process, attached, with the pane
deliberately omitted from the payload. Neither half of the real shape — a detached reporter, a
payload that carries the pane — existed anywhere in the suite, so the suite stayed green through
a regression that made every opencode event paneless in production. The fidelity gap is closed in
the same change as the bug: the stub now detaches the reporter (a real `setsid`) and forwards
`$WEZTERM_PANE` in the payload exactly as the plugin does, and a journey pins that its events
still arrive carrying panes.

**The wire format still does not move.** `pane` remains optional and add-only; this is once again
a change to *when a field is populated*, in the direction of populating it more often — every
event this restores was already representable, and every agentlemancer already reads it.

## Addendum (2026-08-10): the opencode plugin reports on load — contract v4, and the probe it is gated on

The 2026-08-09 addendum above closed the resumed-Session gap from the *observing* side (a
process's own argv, the sixth signal). This one asks whether the *reporting* side can close it
too, and answers with a contract plus an explicit gate — because what opencode hands a plugin at
initialization is a fact about somebody else's program, and this ADR does not guess at those.

**The asymmetry that remains.** Claude Code's `SessionStart` fires on a resume as well as a fresh
start, so a resumed Claude Code Session announces itself: identity, folder, pane, timestamp, in the
event log, within milliseconds. opencode's plugin fires nothing on a resume (`session.created`
means *created*), so a resumed opencode Session's only evidence is the process table — sampled
about once a second, alive only as long as the process is, and dependent on a command-line
recognition rule rather than on the program's own announcement.

**What the plugin API exposes at initialization** (opencode's own plugin documentation, checked
2026-08-10): `{ project, directory, worktree, client, $ }`. **No Session.** Two substitutes were
considered and one of them is rejected on principle:

- `await client.session.list()` — **rejected**. It answers the stored catalog, which agentlemancer
  already reads for itself, read-only, straight out of `opencode.db`, without touching the observed
  program at all; and it says nothing about which of those Sessions is *live*. Choosing "the most
  recently updated one in this directory" would be a guess wearing an observation's clothes. It
  would also put an HTTP call into the observed program's own startup path, which the plugin's
  fire-and-forget contract forbids outright.
- **The host process's own `argv`** — the one thing available at load that names a Session and is
  an observation rather than an inference: a resume spells `--session <id>`, and
  `agentlemancer_agents::opencode::session_in_argv` already recognizes exactly that, exactly that way,
  on the Rust side.

### The v4 contract

On load, the generated plugin reports **the Session named on its own host process's command line,
and only that**, as a new event kind:

| Field | Value |
|---|---|
| `type` | `agentlemancer.session.attached` |
| `session` | the id from `--session <id>` / `--session=<id>`, when **exactly one** is named |
| `directory` | the plugin input's `directory`, exactly as every other event |
| `pane` | `process.env.WEZTERM_PANE`, exactly as every other event |

The four fields do not change, so nothing new travels on the wire but a `type` value — add-only,
inside the one-way door rather than an exception to it.

**The spelling is agentlemancer's own namespace, deliberately.** `agentlemancer.session.attached` is not a
name opencode's event bus publishes and never will be, so it cannot collide with an event opencode
adds later, and it does not read as a lie about where it came from: it says a plugin agentlemancer wrote
loaded in a process attached to this Session. Naming it `session.resumed` would have claimed to be
opencode's word for something opencode does not say.

**Exactly one Session, or nothing at all.** No `--session`, an empty id, a flag with nothing after
it, or *two* occurrences — a command line that names two Sessions names none — all emit **nothing**.
The plugin never writes an event whose `session` is null: a liveness claim that names no Session
belongs to no Card, and the whole reason `global.disposed` is not reported is that it names none.
This is the same `single(...)` discipline `core::reconcile` applies wherever ambiguity could aim
something, and the same parse `session_in_argv` performs — stated once here so the JavaScript and
the Rust cannot drift into two rules.

**What the fold does with it.** `HookEventKind::SessionAttached` → `TransitionKind::Started`. That
is not a state claim and must never become one: `reconcile` already maps `Started` to no `Claim` at
all, which is exactly what "was already running" has to mean — liveness at that instant, a pane
claim, an identity, and a Card whose state stays `Unknown` until a real transition says otherwise.
The **kind** stays distinct so that "was just created" and "was already running" remain tellable
apart in the event log and in `doctor`; the **meaning** is shared so `reconcile` keeps weighing
meanings rather than spellings.

**Install.** `GENERATED_MARKER` moves `v3` → `v4`. A `v3` plugin in the field keeps working
untouched — recognition keys on `GENERATED_MARKER_PREFIX`, never the version — and gaining the new
event requires the user to re-run `agentlemancer integration install opencode`, exactly as `v2` → `v3`
did.

### The gate, and the outcome in which v4 does not ship

Whether the process that *loads the plugin* is the process whose argv carries `--session` is
**unverified**. Today's `opencode` on this machine is a single native binary, which makes it
likely; a packaging in which the CLI spawns a separate server process — and plugins load in the
server — would make it false, and a contract built on a hope is exactly what this ADR's other
addenda were written to avoid.

So the wave runs a probe first, in the style of this workspace's other mechanics spikes: a
throwaway plugin in a temporary plugin directory, pointed at a temporary opencode data dir, that
writes `process.argv`, the init input's own keys, and the `OPENCODE_*` environment to a file, then
`opencode --session <id>` against it. Two outcomes, both honest:

1. **Something at load names the Session** (the argv, or an init-input field the probe discovers) —
   v4 ships as specified above, sourced from whatever the probe actually found, with the finding
   recorded here.
2. **Nothing at load names it** — **v4 does not ship**: no marker bump, no new `HookEventKind`, no
   dead spelling added to a vocabulary that is add-only forever. This addendum then stands as the
   record of a *second* structural absence in opencode's plugin API, beside the exit event: it can
   say "this Session was just created" and it cannot say "this Session is the one I am running".
   The resumed-Session gap stays closed the way the 2026-08-09 addendum closed it, from the
   observing side, and agentlemancer has lost nothing it had.

### The probe's result (2026-08-10): outcome 2 — v4 does not ship

Run against `opencode 1.18.16` (a single native Bun-compiled binary, `~/.opencode/bin/opencode`),
with a throwaway plugin in a temp `XDG_CONFIG_HOME/opencode/plugins` dir, a temp
`XDG_DATA_HOME/opencode` data dir, and every other `XDG_*`/`HOME` pointed at the same temp tree —
the real `~/.config/opencode` and `~/.local/share/opencode` were never opened. The probe plugin
dumped `process.argv`, the `OPENCODE_*` environment, and the init input's own keys to a log file,
both at module top-level (import time) and inside the exported factory. Two invocation shapes were
exercised against a Session created in the temp tree, `ses_014cc183dffeUcYVAj9r0b2dY1`:

- **`opencode run "…" --session <id>` (headless, single-shot)** — the plugin's `process.argv` was
  `["bun", "/$bunfs/root/src/index.js", "run", "…", "--session", "ses_…", "--print-logs", …]`: the
  full top-level command line, `--session` and all. Named the Session.
- **`opencode --session <id>` (the interactive TUI — what `Opencode::resume_argv`
  (`crates/agentlemancer-agents/src/opencode.rs`) actually invokes, confirmed by driving a real
  headless-captured TUI session end to end, including a reply rendered from the resumed Session's
  own history) — the plugin's `process.argv` was
  `["bun", "/$bunfs/root/src/cli/tui/worker.js"]`. Repeated with a bare `opencode` (the summon path)
  and a second Session: identical shape, `["bun", ".../cli/tui/worker.js"]`. **No `--session`,
  no CLI tokens at all** — the plugin loads inside a worker whose own argv is just the worker
  script's path, not the process that parsed `--session` off the real command line.

The `OPENCODE_*` environment at load, in both TUI runs, was exactly `{OPENCODE_PRINT_LOGS,
OPENCODE_LOG_LEVEL, OPENCODE_PID}` — no session id, under any spelling. The init input's keys were
exactly `{client, project, directory, worktree, experimental_workspace, serverUrl, $}`, matching
this addendum's table above precisely (confirmed against the installed
`@opencode-ai/plugin` type declarations, not just the docs) — no Session anywhere in it, on
either invocation shape. And no event fired naming the resumed Session before the first user
turn — the only events observed between plugin load and a first reply were `plugin.added`,
`catalog.updated`, `integration.updated`, and `reference.updated`, none of which carries a
`sessionID` — consistent with this addendum's "opencode's plugin fires nothing on a resume."

**This is exactly the packaging risk this section named, materialized, not hypothetical.** It is
not that opencode spawns a separate *server* process for the TUI; it is a worker (`cli/tui/worker.js`,
loaded via what looks like a `Bun.spawn`/`Worker`-style boundary, since its `process.argv` is
freshly minted rather than inherited) — same structural consequence either way: the process that
*parses* `--session` off the command line and the process that *loads the plugin* are not the same
process, for the one invocation shape agentlemancer's adapter actually uses. `opencode run` — where the
probe's first pass looked like a success — is not in agentlemancer's own vocabulary at all; `Opencode`
never emits it (`resume_argv` and `summon_argv` are documented as opencode's *only* two mechanisms,
both TUI). Trusting the headless result would have shipped a contract that works in a shape
agentlemancer never invokes and fails in the one it does — the exact hazard the gate exists to catch
before a marker version, once bumped, would have to be trusted by every future agentlemancer reading a
plugin off disk.

**Per outcome 2's own terms: v4 does not ship.** `GENERATED_MARKER` stays `v3`. No
`HookEventKind::SessionAttached`, no `agentlemancer.session.attached` wire spelling, no change to
`crate::opencode`'s `REPORTED_EVENTS` or payload shape, no change to `events_fold`, `install.rs`,
`integration.rs`, or the e2e opencode stub. This addendum's contract section above (the field
table, the `agentlemancer.session.attached` name, the fold rule) stands as a *designed-but-ungated*
record — sound as a contract, blocked on a premise this probe now shows is false for the only
opencode packaging agentlemancer has ever run against.

**What would make it possible.** Either opencode changes what it hands a plugin at init to
include the Session it is loading for (the honest fix — a `sessionID` alongside `directory` on
`PluginInput`, populated on a resume as well as a fresh start), or it changes what the *worker*
inherits so the worker's own `process.argv` (or an environment variable set before the worker is
spawned) carries the parsed `--session` value forward rather than starting from a bare script
path. Either is a change to opencode, not to agentlemancer, and this ADR does not carry a request to
opencode's maintainers on its own — it only records, precisely, what would close the gap if
someone did. Until then the resumed-Session gap stays closed exactly the way the 2026-08-09
addendum closed it (the process table's own record of `--session`, sampled, imperfect, but real),
and the plugin keeps reporting exactly `v3`'s three events: `session.created`, `permission.asked`,
`session.idle`.

## Addendum (2026-08-10): a dead C-hook claim does not vote

**The incident, live.** An opencode Session resurrected through `--session` (no hook events at
all: a resume fires none, and contract v4 did not ship) was banished into the Shadowrealm. The
machine's own report, minutes later: `wezterm cli list` showed its pane 23 on `/dev/ttys018` in
workspace `shadowrealm`, and `ps` showed `opencode --session ses_0150f8a11…` on that same tty.
`gent doctor` said `state=Idle reason=SignalsAgree pane=none (no pane verified this tick)`.

**Why.** That Session's event file held exactly two events, both from its birth six and a half
hours earlier, both naming the pane it was *born* in — pane 1, still on screen, still in the same
repository, by then hosting a login shell. C-hook accepted it (its test is "the pane is here and
its `cwd` matches the event's"), too stale to mint but *not* absent, and Rule V read the two
chains as **disagreeing**: fresh C-tty on pane 23 against stale C-hook on pane 1. Disagreement
minted nothing. With no pane, Rule W had nothing to badge, so the Card lost its `shadowrealm`
badge, and Jump, Call and Slay all refused a Session the user could see was alive —
`gent shadowrealm release` was the only way back.

**The rule, corrected.** *A stale link alone never mints* now runs to its end: a C-hook claim too
stale to mint on its own **and** which this tick's own evidence cannot re-earn (Rule V's four
revalidation legs) is not a statement about where the Session is, so it may not veto C-tty either.
It is dropped, and C-tty is judged exactly as if it stood alone — by its own freshness and nothing
else. Passing the revalidation legs is what earns a stale claim its veto; failing them is what
drops it out of the resolution. Two *live* chains disagreeing still mint nothing, unchanged: that
is what doubt is for, and a six-hour-old memory of a pane somebody else now occupies is not doubt.

**Blast radius.** One arm of `verified_pane` in `core::reconcile` (Rule V), pinned by
`a_forgotten_hook_claim_does_not_veto_this_ticks_own_sighting_of_the_agent` and its negative twin;
`gent doctor` grew the `shadowrealm:` line it turned out not to have, so the report a user brings to
"where did my agent go?" can answer it; and the argv-only banished shape — a Session whose *only*
evidence is its command line, banished and brought back with one key — is now an e2e journey
(`crates/agentlemancer-e2e/tests/shadowrealm_workspace.rs`), which is the shape every existing
Shadowrealm test missed by using hook-claimed panes whose pane ids survive the move untouched.

## Addendum (2026-08-10): opencode's store is not touched by a resume — no fresh-touch auto-Raise

The 2026-08-10 v4 probe above asked whether the *plugin* can name the Session it loaded for, and
answered no. This one asks the same question of the **store**: when a Session is started or resumed
in the TUI, does opencode write anything to disk *for that Session* before the first user message?
If it did, a fresh touch-stamp would be a zero-config arrival signal — a Session the user just
resumed would Raise itself without a plugin, a hook, or a pane. The question was put to a real
opencode, and the answer is **no, on every path**. Item 3 of wave 28 therefore ships as this record
and no code.

### How it was asked

Same discipline as the v4 probe, against the same build — `opencode 1.18.16`,
`~/.opencode/bin/opencode`. A temp root held `$HOME`, `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`,
`$XDG_STATE_HOME`, `$XDG_CACHE_HOME` and a private `wezterm-mux-server` socket; every child ran
under `env -i` with exactly those variables, so **the real `~/.config/opencode` and
`~/.local/share/opencode` were never opened**, and the real `WezTerm` was never spoken to. The TUI
was driven for real through `wezterm cli send-text` / `get-text` in that private mux — including the
in-TUI session picker — and every observation is a `stat` of every file under the temp
`…/share/opencode` plus a `sqlite3` dump of a *copy* of `opencode.db` + `-wal` + `-shm` (the copy
matters: the store is in WAL mode, so reading the `.db` file alone shows a schema with no rows).
The tree, the mux server, and both panes were destroyed afterwards.

### What was observed

1. **A freshly started TUI creates no Session row at all.** `opencode` in an empty data dir created
   `opencode.db` with 38 migrations and **zero rows in `session`**; the row appeared only when the
   first user message was submitted (`time_created = 1786385995362`, the submit instant, and
   `time_updated` 252 ms later). There is nothing on disk to Raise until the user has spoken —
   which is also why `session.created` had to become a plugin event in contract v3.
2. **A resume by argv touches nothing that names the Session.** With the TUI quit and the tree
   quiescent (two snapshots five seconds apart, byte-identical), `opencode --session
   ses_01318e99dffebSjzWRSq1fWVds` was spawned into a fresh pane and given 15 seconds; the TUI
   rendered that Session's own history. The diff of the whole store across that resume was
   **exactly four file mtimes** — `log/opencode.log`, `opencode.db`, `opencode.db-shm`,
   `opencode.db-wal` — and **nothing else**: the `session` row's `time_updated` was unchanged
   (`1786386004477`, from the previous turn), no row was added to any table, and the `event`,
   `session_input`, `session_message` and `part` counts were identical.
3. **The file-level touch is a startup artifact and names no Session.** A bare `opencode` (the
   Summon path, naming no Session at all) produced the *same* four mtimes with the same
   signature — the `-wal` collapsing from hundreds of kilobytes to 32 KB as opencode checkpoints
   the write-ahead log on open. A whole-file mtime therefore cannot distinguish a resume from a
   fresh start, cannot say *which* Session was resumed, and would fire once per opencode launch
   anywhere on the machine. It is not a per-Session observable and could never be read as one.
4. **The in-TUI session picker writes nothing whatsoever.** `ctrl+x l` → arrow → `enter`, switching a
   running opencode from one stored Session to another (verified on screen: the other Session's
   history rendered), changed **not one byte and not one mtime** — the snapshot diff across the
   switch was empty, `log/opencode.log` included.
5. **A running, idle opencode writes nothing either.** Two snapshots 60 seconds apart, with the TUI
   up and attached to a Session, were byte-identical. The store carries no heartbeat, so
   `time_updated` freshness could not have stood in for liveness even where it exists.
6. **opencode's own log does not record which Session was resumed.** Every line in
   `log/opencode.log` naming a `ses_…` id belongs to a *turn* (`created`, `loop`, `stream`,
   `process`). The resumed run (`run=1c5a64e0`) logged its whole boot — `creating instance`,
   `fromDirectory`, `bootstrapping`, config loading, watcher backend, `booting location services` —
   without the id it was launched with appearing once. This is the v4 probe's finding from the other
   side: the process that parses `--session` is not the process that does the work.

Noted in passing, and deliberately *not* proposed: the store has an `event` table
(`id`, `session_id`, sequence, `type`, JSON payload) that persists opencode's own event stream —
`session.updated`, `message.updated`, `message.part.updated`. It gains rows only for real activity,
never for a resume (finding 2), so it answers this question no better than `time_updated` does; and
reading another program's event journal would be a far wider Hyrum's-Law coupling than the four
columns `crate::opencode` reads today. Recorded so a later wave does not have to re-discover it, not
as a hatch.

### The decision

**No fresh-touch auto-Raise ships**, because there is no touch to read: on the two paths that matter
(argv resume, picker switch) opencode writes nothing about the Session, and on the third (a new TUI)
there is no Session on disk to notice until the user's first message — at which point
`session.created` has already reported it through the plugin. `SessionListing::last_active` keeps
exactly the meaning `crate::opencode` documents for it: the last time opencode itself recorded
*activity*, which is a turn, never an attachment.

The rule that would have shipped is recorded here as decided-but-ungated, so a future wave inherits
the ruling rather than re-litigating it: had a per-Session resume touch existed, **an ambient touch
would never have out-ranked a Bury, and not for M minutes either — permanently, until an explicit
Raise.** Rule T already says buried stays buried until the user says otherwise (CONTEXT.md "Bury"),
and a time-boxed exception would be the only place in agentlemancer where a user's own choice expires by
the clock — a sidebar that changes its mind M minutes after the user closed a Card, with nobody
having pressed anything. The Card such a touch produced would also have read `Unknown`, never a
state: a touch says a Session exists and was met, and nothing at all about what its agent is doing.

**What would make it possible.** opencode stamping the `session` row (or writing any per-Session
record) when a Session is attached to — a resume, or a picker switch — rather than only when a turn
runs. That is a change to opencode, not to agentlemancer. Until then the resumed-opencode gap stays
closed exactly where the 2026-08-09 addendum closed it: the process table's own record of
`--session`, which is also what `gent raise <pane-id>` (wave 28) points at deliberately, one pane at a
time.

## Addendum (2026-08-10): the event bus is silent on a load — and the *other* plugin surface names the Session

Two channels have now been asked whether a Session loaded in the opencode TUI can be known before
its first user message, and both said no: the plugin's **initialization input** (the v4 probe) and
the **store** (the fresh-touch probe). This addendum probes the third and last one the plugin API
offers — the **event subscription itself**, and every other hook the `@opencode-ai/plugin` type
declarations expose — because the question deserves the observation rather than an inference from
the first two: opencode *does* know which Session it just loaded; the question is whether it ever
says so to a plugin.

The answer is two answers, and separating them is the whole point of this record:

- Through the **server plugin** — the kind agentlemancer installs, the file `agentlemancer.js` in
  `~/.config/opencode/plugins` — **nothing**. Not one event, not one hook, on any load path. This
  is the third dead end, and it closes the channel this ADR's contract actually runs on.
- Through the **TUI plugin** — a *different plugin kind*, in the same API package, which agentlemancer
  does not install and today could not install fire-and-forget — **the loaded Session is named,
  at load, before any message, and again on every in-TUI switch**. That is a positive, and it is
  recorded as a positive, together with the reason it does not become contract v5 in this wave.

### How it was asked

Same discipline as the two probes above, against the same build — `opencode 1.18.16`,
`~/.opencode/bin/opencode`. A temp root held `$HOME`, `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME`,
`$XDG_STATE_HOME`, `$XDG_CACHE_HOME`, `$XDG_RUNTIME_DIR` and a private `wezterm-mux-server` on its
own socket; every child ran under `env -i` with exactly those variables. **The real
`~/.config/opencode`, `~/.local/share/opencode` and the user's own WezTerm were never opened or
spoken to** (verified after teardown: the real `opencode.db` mtime was older than the probe's first
minute), and no credential was copied — opencode's built-in OpenCode Zen provider answered
unauthenticated, so two real Sessions were created by really typing into a really rendered TUI.
The tree, the mux server, and every pane were destroyed afterwards.

The throwaway plugin subscribed to **everything the plugin API offers**, not an allow-list: the
`event` hook with **no filter** (every event's `type`, `id` and full `properties`, timestamped and
sequence-numbered to a log file), plus every hook in the `Hooks` interface of the installed
`@opencode-ai/plugin@1.18.14` `.d.ts` — `config`, `dispose`, `chat.message`, `chat.params`,
`chat.headers`, `permission.ask`, `command.execute.before`, `tool.execute.before`,
`tool.execute.after`, `shell.env`, `tool.definition`, and all six `experimental.*` hooks. It also
dumped `process.argv`, the `OPENCODE_*`/`WEZTERM_*` environment and the init input's keys at module
scope and inside the factory, enumerated the `client` object's whole method surface, and could be
poked from outside (a watched trigger directory) to run one-off client queries at event time —
which is the shape the question asks about, a single query in response to a user-driven switch,
not the startup-path polling the v4 addendum rejects.

### What the event bus does on a load: nothing, three times over

1. **The in-TUI session picker (`ctrl+x l` → arrow → `enter`) fires no event at all.** With a
   running opencode showing Session B, the picker was opened, moved and confirmed onto Session A;
   the screen re-rendered A's own history (`say only the word ALPHA` / `ALPHA`). The probe log was
   **846 lines by the end of the run and did not grow by one line** across the switch — not
   between `ctrl+x l` and the picker appearing, not between `enter` and the settled screen. Three
   switches were driven (B→A, A→B, B→A), each verified on screen, each **zero events, zero hooks**.
2. **`opencode --session <id>` at launch fires nothing that names it**, reproducing the v4 probe
   exactly with the full hook set attached rather than the four fields. Between plugin load and
   settle, the only events were `plugin.added` (once per *opencode's own internal* plugin,
   ~50 of them), `catalog.updated`, `reference.updated`, `integration.updated` — every one with
   `properties` that carries no `sessionID` under any spelling. The plugin's own `process.argv` was
   again `["bun", "/$bunfs/root/src/cli/tui/worker.js"]`, and the init input's keys were again
   exactly `{client, project, worktree, directory, experimental_workspace, serverUrl, $}`.
3. **Every hook that carries a `sessionID` is a hook about a turn.** `chat.message`, `chat.params`,
   `chat.headers`, `experimental.chat.system.transform`, `experimental.text.complete`,
   `tool.definition`, `tool.execute.*` all fired, correctly and with the right id — but only from
   the instant a message was submitted, never on a load or a switch. `dispose` fired on quit and
   its input is `{}`, which is what this ADR has said since v1. The first event naming a Session on
   a *new* Session is still `session.created`, and it still arrives at submit time.

**And the `client` cannot be asked either.** `client.session.list()` works in-process and returns
the stored catalog (`[{id: ses_012b7c0a…, title: "Say only BRAVO", time:{…}}, {id: ses_012b85a8…,
title: "Say only the word ALPHA", …}]`) — the same rows agentlemancer already reads out of
`opencode.db`, saying nothing about which one is loaded, which is exactly why the v4 addendum
rejected it. `client.session.status()` answered `{}`. `client.path.get()` and
`client.project.current()` answer directories, never a Session. There is **no "current session"
endpoint** anywhere in the SDK's surface. And `client.tui.selectSession` does not exist on the v1
client a plugin is handed at all — verbatim: `TypeError: client.tui.selectSession is not a
function`. It is a v2-SDK method that POSTs `/tui/select-session`, whose event `tui.session.select`
the SDK documents as *"Session ID to navigate to"* — a command **into** the TUI, not a report out
of it; the in-TUI picker publishes no such event (it was subscribed to for the whole run and never
fired once).

**A detail worth keeping.** `serverUrl` is `http://localhost:4096/`, and **nothing is listening
there** — a plain `fetch` to it from inside the same process fails with `Unable to connect`. The
plugin's `client` is an in-process transport wearing a URL. So this is not a door an *external*
observer could use either: there is no HTTP server on the machine to ask.

### What the TUI plugin surface does: it names the Session, at load and on every switch

`@opencode-ai/plugin` declares a second plugin kind that agentlemancer has never used —
`TuiPluginModule = { id?, tui: TuiPlugin }`, whose `TuiPluginApi` includes
`route.current: {name: "home"} | {name: "session", params: {sessionID}}`, a `state.session` view,
and its own `event` bus. Getting one to load took finding the rule in opencode's own loader
(a module must `default export` an object with **`server()` or `tui()`, never both** — verbatim
from the binary — and files globbed out of `{plugin,plugins}/*.{ts,js}` are loaded **strictly as
`server`**: `Plugin file:///…/zztui.js must default export an object with server()`). A TUI plugin
is therefore a *package directory* — `package.json` with an `exports["./tui"]` entry — named in
config's `plugin` array **and installed through the TUI's own Plugins dialog** (`ctrl+p` →
Plugins → `shift+i`), which persists an activation record at `<state>/opencode/plugin-meta.json`;
the config entry alone did not load it, and after the in-TUI install it loaded on every subsequent
start with `meta.state: "same"` and an incrementing `load_count`.

Loaded that way, it answers the question:

- **Its host process is the one that parsed the command line.** `process.argv` at TUI-plugin load
  is `["bun", "/$bunfs/root/src/index.js", "--session", "ses_012b7c0abffeHk4Em7Z1J6qRzq"]` — the
  real top-level argv, `--session` and all. This is the precise thing the v4 probe found missing:
  the *server* plugin loads in `cli/tui/worker.js` with a freshly minted argv, the *TUI* plugin
  loads in `src/index.js` with the real one. Both statements are true of the same opencode at the
  same instant, and the difference is which plugin kind you are.
- **`route.current` names the Session at load, three launches out of three**, ~3 ms after the
  module's first line, with no message sent and nothing on screen yet:
  `{"name":"session","params":{"sessionID":"ses_012b7c0abffeHk4Em7Z1J6qRzq"}}`, then
  `…"ses_012b85a8affeXlZ3pDGkmSqGr8"`, then the first id again — each matching the `--session`
  the pane was spawned with.
- **A bare `opencode` reports `{"name":"home"}`** — no Session, honestly, on the Summon path.
- **Every in-TUI picker switch moves it**, four for four, within the probe's 300 ms sampling of the
  accessor: `home` → `ses_012b7c0a…`, and `ses_012b7c0a…` ⇄ `ses_012b85a8…` across three switches,
  each corroborated on screen.
- **Its `event` bus is the same bus and works** — `session.updated`, `session.status`,
  `session.idle` all arrived during a real turn — which is what makes the silence meaningful: the
  bus was live and `tui.session.select` still never fired on a user-driven switch. **The Session
  is knowable from `route.current`, not from an event.**
- **`process.env.WEZTERM_PANE` is present in that process** (`"12"` on the last run), and it is
  the pane's own occupant rather than a descendant — the claimant the 2026-08-10 controlling-
  terminal addendum says may be trusted.

### The honest assessment against this ADR's contract, and why v5 does not ship in this wave

What is *sound* about a v5 built on `route.current` is easy to state, and three of the four hard
parts are already solved by the v4 contract above, which can be reused verbatim:

- **One Session named, or nothing at all.** `route.current.name === "session"` yields exactly one
  id; `"home"` yields none. The `single(...)` discipline is structural here rather than parsed —
  a route cannot name two Sessions.
- **The fold is already decided.** Identity + a trusted pane + liveness at that instant, and no
  state: `HookEventKind::SessionAttached` → `TransitionKind::Started` → no `Claim`, a Card that
  reads `Unknown` until a real transition speaks. "Was already running" must never become a state
  claim, and `reconcile` already refuses to make it one.
- **The wire does not move.** The same four fields (`type`, `session`, `directory`, `pane`), one
  new `type` value in agentlemancer's own namespace, add-only.

What is *not* sound is the install, and it is not a detail:

1. **It is a second plugin, not a new version of the existing one.** opencode forbids one module
   from exporting both `server()` and `tui()`. agentlemancer would ship and maintain **two**
   integrations for one program: the existing `agentlemancer.js` (which must stay — it is the only
   source of `session.created`, `permission.asked` and `session.idle`, and none of those reach a
   TUI plugin's remit any better) plus a package tree for the TUI half.
2. **It cannot be installed the way this ADR requires installs to work.** "Validate first, show
   exactly what is written, abort untouched on anything unexpected, uninstall cleanly" is
   satisfiable for one generated file in a documented directory. It is not satisfiable, today, for
   a package directory *plus* an edit to the user's `opencode.json` *plus* an activation record in
   `<state>/opencode/plugin-meta.json` — a state file of another program that agentlemancer would have
   to either forge or ask the user to produce by hand inside the TUI (`shift+i`, type a path). An
   integration whose install ends in "now go press these keys in opencode" is not the
   Fail-at-Install-Time contract; and writing another program's undocumented activation state to
   avoid that is the do-no-harm clause's problem, not a workaround for it.
3. **The blast radius moves onto the render thread.** The existing plugin runs in the TUI's
   *worker*; a TUI plugin runs in the process that draws the user's screen. The detached,
   unreferenced, exit-0 reporter spawn survives that move on paper — but "agentlemancer dying must
   affect nothing" is a much sharper promise when the failure mode is the user's TUI stuttering
   or dying rather than a background subscription going quiet.
4. **`route.current` is navigation state, not an announcement.** It is a wider Hyrum's-Law
   coupling than the four fields the current plugin reads: agentlemancer would be reading the observed
   program's *UI position*. The probe also read it by sampling it every 300 ms; a push-based
   subscription exists in principle (the API is built on the Solid reactivity `@opentui/solid`
   provides) but was **not** exercised here, so "fires on change" is, for now, an untested claim
   and this addendum does not make it.

**So: no code, again, and for a stated reason rather than a shrug.** `GENERATED_MARKER` stays
`v3`. No `HookEventKind::SessionAttached`, no `agentlemancer.session.attached` spelling, no second
integration. What has changed is what the next wave gets to decide *with*: the question is no
longer "can opencode tell us?" — it can, and this addendum says exactly where and in what shape —
but "is a second, user-activated, package-shaped TUI plugin a price agentlemancer's install contract is
willing to pay for one signal?" That is a decision about ADR-0002's own one-way door, and it needs
its own contract, not a discovery buried in a probe.

**The correction this makes to the two addenda above.** Their findings stand exactly as written —
the server plugin's init input names no Session, and the store is not touched by a resume. What
must not be carried forward from them is the *generalization*: "an in-TUI-loaded Session is
unknowable to any observer until its first message" is **false**, and this probe is why. The true
statement is narrower and is now the one on the record: *an in-TUI-loaded Session is unknowable to
an external observer and to the server-plugin channel agentlemancer installs; it is knowable in-process,
through a plugin kind whose install agentlemancer has not accepted.* Until that is accepted or refused
on purpose, the user-facing remedy is unchanged and stays honest: the Finder and `enter`, one
message, or `gent raise <pane-id>` aimed at the pane the user can see.

### Superseded the same day, in part: see ADR-0011

**`docs/adr/0011-the-tui-plugin-door.md` answers the question this section leaves open, and
corrects two of the four objections above.** Its own probe found that TUI plugins are configured
in **`tui.json`**, not `opencode.json` — this section's entry was in the wrong file, which is why
nothing loaded — and that `plugin-meta.json` is *written by* the loader as bookkeeping rather than
read as a gate. So objection 2 is false: the install is a package tree plus one JSON edit,
performable inside the plan → show → apply contract, with nothing forged and nothing typed into
opencode by hand. Objection 4's "untested claim" is now settled **negative**: `route` exposes
exactly `register`, `navigate` and a `current` getter, so there is nothing to subscribe to, and
ADR-0011 polls and says so. Objections 1 (a second plugin) and 3 (the render thread) stand, and
ADR-0011 pays for them rather than arguing them away. Everything this addendum *observed* stands
exactly as written.

### Noted in passing, deliberately not proposed

- **opencode sets the WezTerm pane title to `OC | <session title>`** — observed on every TUI pane
  in the probe (`OC | Say only the word ALPHA`). It is a real signal an external observer already
  collects, and it is *not* an identity: a title is not an id, opencode derives it from the first
  message, the user can rename it, and two Sessions may carry the same one. Matching a pane to a
  Card by title would be a guess wearing an observation's clothes — the same objection that
  retired `client.session.list()` as an identity source. Recorded so a later wave does not
  re-discover it and mistake it for a door.
- **`api.state.session.get(id)` / `.status(id)` / `.messages(id)`** exist on the TUI plugin API and
  would let a plugin read far more of the observed conversation than agentlemancer's four-field payload
  ever forwards. If a TUI plugin is ever accepted, that width is a reason to keep the payload
  contract exactly where it is, not an invitation to widen it.

## Addendum (2026-08-11): Claude Code's native title records — three kinds, two standings, one ignored

Wave 30 taught the claude-code adapter to read the Session name Claude Code actually writes today.
Until then it read one record type, `summary`, which **no current transcript contains**: every Card
for a Claude Code Session fell through to the derived-prompt title or to the folder name, and a
`/rename` was invisible. This addendum records what is on disk, measured, and why the rules that
now read it are the ones they are.

### What is on disk

Four record kinds carry a name; three are read.

| `type` | text field | standing | what it is |
| --- | --- | --- | --- |
| `ai-title` | `aiTitle` | modern | the name Claude Code generated for the Session |
| `custom-title` | `customTitle` | modern | the name the user gave it with `/rename` |
| `agent-name` | `agentName` | **ignored** | an immediate echo of whichever of the two above just changed |
| `summary` | `summary` | legacy fallback | `{"type":"summary","summary":"…","leafUuid":"…"}` — the uuid names the conversation *leaf* the text describes, so it names a branch, not the Session |

Each is one whole JSONL line of its own, like every other record, and each is re-emitted whenever
the name changes — the file is append-only, so a later record is by construction the more current
name. Observed shape, verbatim from a real transcript:

```
{"type":"ai-title","aiTitle":"wezterm-layout-save-restore","sessionId":"e99325c0-…"}
{"type":"agent-name","agentName":"wezterm-layout-save-restore","sessionId":"e99325c0-…"}
```

### The census

Two passes, both read-only, both over the developer's own `~/.claude` (observation, never from a
test — every test in the crate builds its own temp tree).

**First pass (2026-08-10, the wave's own probe).** 12 transcripts: 7 carried `ai-title`, 3 carried
`agent-name` and in every case it echoed the title record beside it, 1 carried a `custom-title`
written by a `/rename`, and **0** carried a legacy `summary`. Versions 2.1.223 - 2.1.226.

**Second pass (2026-08-11, this ruling's).** The full tree — 139 `*.jsonl` under
`~/.claude/projects` and `~/.claude/sessions`, Claude Code 2.1.226 — of which **9** hold any native
title record at all:

- **441** `ai-title` records across 8 files;
- **91** `custom-title` records across 2 files;
- **220** `agent-name` records across 3 files;
- **0** `summary` records, anywhere. (The record types present at all: `direct`, `thinking`, `text`,
  `queue-operation`, `last-prompt`, `ai-title`, `mode`, `permission-mode`, `agent-name`, `create`,
  `file-history-snapshot`, `custom-title`, `unavailable`, `file-history-delta`, `file`, `update`,
  `image`, `frame-link`.)
- **Every one of the 220 `agent-name` records was immediately preceded by an `ai-title` or
  `custom-title` record carrying the identical string.** Zero counterexamples: no `agentName` value
  anywhere failed to match a title record in its own file, and none was non-adjacent to the one it
  echoed.

The counts also say why a title is a *tail* fact: 441 `ai-title` records in 8 files means Claude
Code re-titles a long conversation dozens of times, and the current name is wherever the
conversation last happened to be — routinely hundreds of kilobytes into the file.

### The rules, and why

**Modern kinds are last-wins.** `ai-title` and `custom-title` say the same kind of thing — this is
the Session's name now — so the later record is the more current one, full stop. That single rule is
what makes a user's `/rename` beat the generated title written before it, without the adapter having
to rank the two kinds against each other or know which one Claude Code will write next.

**`agent-name` is deliberately ignored.** It was read at first, on the reasonable-looking theory
that "the effective current name" is exactly what a Card wants. The census says it carries no
information: 220 of 220 records restated the line above them. And it carries a *risk* — the name is
the one field in this set whose subject might not be the Session. If Claude Code ever writes a
subagent's name under that type, last-wins would rename the Card after something that is not the
Session, and agentlemancer would be confidently displaying the wrong name (prime directive: never lie
about state). A record that adds nothing and could mislead is not worth reading. If it ever means
something else, this is where the reason it was dropped is written down.

**`summary` is legacy, honoured only in the absence of a modern record**, and among summaries the
*first* one read wins. It is not a competitor to the modern pair: it names a branch leaf, so a later
summary is another branch's leaf and not a newer name for the Session — position must not make it
win. Keeping it strictly below the modern kinds, wherever it falls, is also what preserves the
pre-wave reading of the old transcripts that still have one: unchanged, exactly.

**The window bound: a window that cannot see the middle must not promise the middle.** Transcripts
reach megabytes and `observe` runs every tick, so the scan reads
`TRANSCRIPT_SCAN_LIMIT_BYTES` (64 KiB) from the **head** and, for a longer file, the same again from
the **tail** — never the middle. The head is where a Session states its `cwd` and its first real
prompt; the tail is where its current name lives. The honest consequence, documented at the constant
and in the module docs rather than hidden: a title record falling *between* the two windows is not
merely outranked, it is **never read**, so the Card keeps whatever the head last stated — which, in a
long transcript renamed in that unread middle, is a name the user has already replaced. "Last wins"
therefore means last *in the windows*, and the docs no longer say otherwise.

The tail window opens at a byte offset, which lands mid-line, so its first line is dropped
unconditionally rather than "when it fails to parse": half a record can still parse as valid JSON of
some *other* shape, which is exactly how a fabricated title would get in. The read backs up one byte
first so that a record starting exactly on the boundary survives — and when backing up would run
past the start of the file, it simply begins at byte 0 and drops nothing, because byte 0 opens a line
by definition. (That last clause is wave 30's own fix: the guard tested the window's nominal start
rather than the backed-up one, so a file exactly one byte longer than the window threw its whole
first line away while the doc promised it survived.)

**Deferred, named:** the scan re-reads and re-parses both windows of every transcript on every
Catalog refresh. The prefilter shipped in this wave (a substring test for `ai-title` /
`custom-title` / `summary` before the tail's JSON parse) buys most of it back cheaply; memoizing the
per-file facts by `(path, size, mtime)` is the real fix and lands with the lineage wave, which needs
the same cache for the same files.

## Addendum (2026-10-20, bugfix-1): the ordering law amended, and the `pid` key — ADR-0039

The event format's one-way door pinned "line order is the authoritative event ordering" on
`HookEventV1`. omp's extension spawns one detached reporter per event and the reporters race on
their appends, so line order is not always omp's order. ADR-0039 amends the law: **line order,
corrected within an omp spawn run by the reporter's pid.** (bugfix-2: opencode records too,
ADR-0039's addendum.)

- **The `pid` key** — add-only, `v` stays 1: an integer, or the key absent; a missing key, or an
  explicit `null` (the leniency `pane` has), reads `None`, any other non-integer value skips the
  line, and the key is written only when present and only as an integer, so a line without
  it is byte-identical to every line ever written. The reporter stamps it on every Harness's
  records when, on Linux, it proves it started promptly: it samples `at` **first** (before the
  payload is read, a few milliseconds earlier than before), then `/proc/uptime`, then
  `/proc/self/stat` field 22; the conservative bound `uptime centiseconds + 1 − starttime` must be
  0–100 ticks. Another OS, an unreadable `/proc`, a slow start: no `pid`.
- **The spawn run** — a line continues the run of the line before it in the same file and
  generation when both are records of the same eligible Harness — omp, or since bugfix-2 opencode
  (ADR-0039's addendum), never one of each — with `pid`, their pids differ by at most 1024, and the
  run's `at` values span at most 1000 ms. The read computes each line's place
  (`agentlemancer_event_log::SpawnRunPlace`) from the lines before it and carries the run's tail in the
  in-memory `Cursor`; `DeliveredEvent::order_key` is `(generation, head line, pid offset, line)`.
  Every guard can only refuse to reorder; `at` is that refusal and never a sort key.
- Every line in no run — every older line, every Claude Code line, every line without `pid` —
  keeps exactly its line order. An older agentlemancer reading a newer line ignores the key and reads
  line order.

## Addendum (2026-10-20, bugfix-2, Accepted): the escape interrupt, measured — ADR-0040

Accepted with ADR-0040. The known limitation
above ("can miss … escape interrupts and
permission-approval results. Accepted, mitigated by the corroborating signals") was measured on
Claude Code 2.1.303 with a recorder on all 33 hook events the binary knows: Esc or "No" on a
permission dialog, an `AskUserQuestion` form or a plan approval fires **no hook at all** until
the next prompt, and
Claude Code's own hooks reference says `Stop`, `PostToolUseFailure` and `PermissionDenied` do not
fire for it. The Card read Waiting for 30 minutes, then `Unknown · no signal`. The mitigation is
ADR-0040's Rule Tr, built from the two corroborating sources this record already named: Claude
Code's transcript (its refusal ending) and its status file (`idle` with `statusUpdatedAt`), both
required, each stamped after the newest hook. The hook contract, the installed events and the
event format are unchanged.

## Addendum (2026-11-12, Arc 22 slice 2): `session_in_argv` reads the Harness's options only — ADR-0057's amendment

C7 (the operator's desk capture) measured that a Summon prompt placed on a Harness's command line is read by `session_in_argv`
as if it were the Harness's own flags: an opencode prompt `explain --session <a Dead Session's id> please` named that Session
(its Card came back alive for the new process's life) and an omp prompt `explain --resume <id> please` did the same for ≈13 s.
The ruling (OP-7, 2026-11-12): the readers stop at the **end of options** — after the first standalone `--` word after the
executable (omp; Claude Code's reader reads nothing) and from the first `--prompt=` word on (opencode). `omp`'s
`--no-session` void reads the same options. The positive-recognition-or-nothing contract above is unchanged: no flag, an
unbounded id, two Sessions in the options and a flag with nothing after it name nothing, now counted over the options only.
`HarnessAdapter::session_in_argv`'s signature is unchanged; one core function (`OptionsEnd::options`) finds the boundary and
each owning crate declares its Harness's shape. Residual: a hand-launched two-word `opencode --prompt <p>` has no boundary
word, and a real opencode option after the prompt word is no longer read (ADR-0057's amendment).
