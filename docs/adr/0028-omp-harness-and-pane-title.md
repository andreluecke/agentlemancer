# ADR-0028: The omp harness and the pane-title input channel

**Status**: Accepted; amended 2026-10-12, 2026-11-12 and 2026-11-16
**Date**: 2026-10-05

## Context

agentlemancer observed two CLI coding-agent harnesses — Claude Code and opencode — through their
own on-disk state, process-table recognition, and explicitly installed hooks/plugins.
The omp harness is a third: a CLI coding agent that persists its sessions under
`$PI_CODING_AGENT_DIR/sessions/` (or `~/.omp/agent/sessions/` by default) as depth-2
`<ts>_<uuid>.jsonl` files, whose title is rewritten in place on line 1 via `pwrite`,
and whose folder is the header's `cwd` on line 2.

Two new input channels are introduced, both scoped to omp:

1. **The fd channel.** omp holds its current session file open (an `O_APPEND` fd on the
   depth-2 `.jsonl`). Reading the pid's open fds (Linux `/proc/<pid>/fd`, macOS
   `lsof -n -P -a -p <pid> -Fn`) yields the session id the pid currently owns. This
   is a `SessionSignal` with `SignalSource::OmpFd`, a corroborating source that can
   override a stale argv hint (`names_session`) when the two disagree.

2. **The pane-title channel.** omp sets its pane title via OSC 0 to a documented
   grammar: `π <spinner> <label>` = working (Busy), `π > <label>` = idle (Idle),
   `π ! <label>` = attention (Waiting), `π: <label>` = no state (Unknown). The title
   is read through the `Mux` port (`PaneObservation.pane_title`) and mapped to a
   `Claim` by a pure function in `agentlemancer-core`. The title is a **corroborating
   source**, not a reported one: it decides a state only when nothing was reported,
   and only for a Card whose identity is **proven** — the pane's live omp process
   holds exactly one depth-2 session file open and that file is this Card's Session.

## Decision

### One ADR, two channels

The pane-title channel is not a general capability — it is built for omp's documented
grammar and is not read for Claude Code or opencode. The two are one decision: "a third
harness and a new input channel, scoped to that harness."

### Process recognition

`agent_comm(Omp) = "omp"`; `versioned_binary_dir(Omp) = None`. Only an **interactive**
omp is an omp Session process: `__omp_worker_*` helpers, `-p`/`--print`, `--mode`,
`--no-session`, and omp's TUI subcommands (`omp git`, `omp ps`, …) are excluded.
The comm fallback must not resurrect excluded processes. The rule in
`recognize_agent_process` is:

```text
recognize_from_args(args)
    .or_else(|| recognize_harness(comm)
        .filter(|h| !(matches!(h, HarnessKind::Omp)
                     && is_excluded_process(args))))
```

The exclusion filter is **Omp-only**: it applies only when `recognize_harness`
returns `Some(HarnessKind::Omp)`. A `claude` or `opencode` row whose arguments
merely mention `omp` or carry one of the negative markers is a different program
and stays attributed to its own `ucomm` — the gate is the harness identity, not
an assumed absence of markers in other harnesses' argv. The R-G23 differential
regression proves Claude Code and opencode behaviour is unchanged.

### R-G23: exact-`ucomm` source and the spaced-`comm` fix

A kernel-truncated `ucomm` that lands mid-word (`omp daemon brok`, macOS
`Claude Helper (R`) mis-splits a `pid=,ucomm=,args=` row when no single-word name is
present. The fix is a *parse* fix, not a recognition change: `parse_row` now locates
the `ucomm` column's true width from an exact source before falling back to the
inferred width.

**On Linux** the exact source is `/proc/<pid>/comm`, read per listed pid: one file
read per pid, no extra `ps` call, so the probe stays exactly one process-table call
per listing (J16's cadence). A pid whose file is unreadable (it exited since the
listing) is absent from the exact map and its row falls back to the inferred width.

**On every other OS** (macOS) the exact source is the side listing
`ps -t <tty> -o pid=,ucomm=` (per-tty) or `ps -A -o pid=,ucomm=` (tty-less), which
costs one extra `ps` call per tty and per tty-less listing. This is the OS-level
cost of the same guarantee; it is paid only on the OS that cannot read `/proc`.

The `ucomm_field_width` inference (widest args-column start across rows) remains as
the fallback for pids absent from the exact source; it is exact whenever any row's
`ucomm` is a single word.

### Stale-argv corroboration

`names_session` (filled from `session_in_argv` by `gather`, or from the terminal breadcrumb
below) is a **hint**: it
contributes to liveness but never overrides an open-fd signal that names a
*different* Session for the same pid. Exactly one distinct depth-2 Session among
a pid's fds corroborates (or overrides) the argv hint; zero leaves the hint
uncorroborated; two or more distinct depth-2 Sessions is ambiguous and yields no
fd claim; depth-3 subagent fds are ignored. Unreadable fds degrade to the
uncorroborated hint, never to a guess.

### The terminal breadcrumb (Arc 13 operator ruling Q14, 2026-10-06)

A fresh `omp` — no `--resume` — has, after its first reply, a written but **unopened** Session
file (omp opens it from the second write on, both OSes measured), no argv hint, and with no
Integration no hook claim: nothing tied the live process to its Session, and the Card read
`Dead` while omp ran (QA-OMP-FRESH-FIRST-REPLY-DEAD). omp itself keeps a per-terminal record,
`<agentDir>/terminal-sessions/<terminalId>` — `terminalId` is the tty device path without
`/dev/`, `/` replaced by `-` (`pts-7` on Linux, `ttys005` on macOS) — rewritten at startup
(before the file exists, marked `fresh`) and on every resume, `/new`, fork and move; line 1 is
the cwd, line 2 the Session file.

`gather` reads it as a **third hint**, with exactly the argv hint's standing: it fills
`names_session` for a process attributed as an interactive omp that is the **only** such
process on its tty and whose argv names no Session (an argv hint is never replaced). The file
line counts only as a top-level `<ts>_<uuid>.jsonl` under this agent dir's `sessions/`, by the
fd channel's own rule (`agentlemancer_agents::omp::breadcrumb`, its `session` field). Downstream nothing is new:
the hint gives liveness and Rule V's C-tty pane, the fd channel's unique proven owner overrides
it, ambiguity leaves it standing, and it never proves identity, so the pane title never
testifies on it — with no other channel speaking the Card reads `Unknown`. A crumb naming a
Session outside the Catalog contributes nothing, so no Card is minted from it (Q4).

A crumb is not liveness: it outlives its process. The guards above are what make it this
process's own: recognition already excludes `--no-session`, `-p` and `--mode` omps (which write
no crumb, or not this tty's), and a second omp on the tty makes the crumb nobody's. Residual,
accepted: an omp whose stdin is not a tty keys its crumb by environment (`wezterm-<pane>` and
the like) instead, so the tty's crumb may be a predecessor's.

### The fd channel: `OpenFileProbe` seam, canonicalisation, Unreadable semantics

The fd channel sits behind the fifth port, `OpenFileProbe`, in `agentlemancer-core::ports`.
The production adapters are `ProcFd` (Linux, `readlink` of `/proc/<pid>/fd/*`) and
`Lsof` (macOS, `lsof -n -P -a -p <pid> -Fn` shell-out), both in
`agentlemancer-system::open_files`. Both return paths **as the operating system spelled
them**, without canonicalisation: lsof reports `/private/tmp/…` where omp's own
records say `/tmp/…`, and the consumer (`agentlemancer-agents::omp::fd_evidence`)
canonicalises both the sessions root and every reported path before comparison,
done once, so the two probes cannot disagree. A path that cannot be canonicalised
(already gone) is compared as reported.

`OpenFilesError::Unreadable` means the pid's file table was missing, gone, or
inaccessible — or could not be read whole. On Linux, every `read_dir` failure
(a missing `<proc_root>/<pid>/fd` directory, a missing procfs root, an
inaccessible entry, an unreadable link) maps to `Unreadable`, because
"this pid holds nothing open" is a claim only a fully readable table can make.
On macOS, `lsof` exiting non-zero (it saw the pid but could not list its files)
maps to `Unreadable`. `OpenFilesError::Unavailable` means the probe itself could
not run: `lsof` is not on `PATH`, or the spawn timed out. Both degrade the pid to
"no fd evidence", never to a guess.

### Root resolution without XDG

`PI_CODING_AGENT_DIR` when it names an absolute path, otherwise `~/.omp/agent`
(measured default). omp uses XDG only after `omp config
migrate`, which flattens away `agent/`; `$XDG_DATA_HOME/omp/agent` is never the
live store of an un-migrated installation and is not guessed. `--profile` and
`--session-dir` relocations are known gaps: their Sessions are simply not in the
Catalog, an honest absence, never a guess.

### Omp::new and the reporter argv

`Omp::new(agent_dir, agentlemancer_bin, events_root)` is pure: nothing is read, created,
or validated at construction. `agentlemancer_bin` and `events_root` are pinned into the
generated extension's `ARGV` constant (the one-way-door command line,
`crate::hook::argv` serialised), so the extension's reporter spawn is a single
`spawn(ARGV[0], ARGV.slice(1))` with no path resolution at event time.

### The generated extension is an ES module

The extension file is `<agentDir>/extensions/agentlemancer.js`, auto-discovered by omp.
It is an **ES module**: omp's extension loader uses `import()` and refuses
CommonJS (`require` / `module.exports`). The body default-exports a factory
`(pi) => void` and imports `spawn` from `node:child_process` at the top. Marker
line `agentlemancer-integration omp-v1` on line 1.

### The pane title in Rule S

The pane title is a **corroborating source**, not a reported one. It has the same
standing as `SignalSource` activity hints: it may decide a state when nothing was
reported, and may never contradict a report into `Unknown`. It decides anything
**only** for a Card whose identity is proven. On a hint-only pane every title,
`π !` included, yields `Unknown`.

The title is **another program's bytes** under ADR-0026's inert boundary: it
reaches agentlemancer through the `Mux` port and may reach the user's terminal through
a notice. It is minted as `InertText::from_untrusted` at the interpolation, never
rendered raw. The title's content beyond the leading `π` marker is not
interpreted; only the marker decides the state.

**Any omp extension can override the pane title.** The title channel carries no
identity guarantee: a hostile or buggy extension can set any title on any pane.
This is why the title is never liveness and is identity-gated — the title decides
a Card's state only when the fd channel has proven that the pane's live omp
process holds exactly one depth-2 session file open and that file is this Card's
Session. A title on a hint-only pane (no fd proof) yields `Unknown` regardless of
its content.

### The generated extension (full)

One generated file, no config edit: `<agentDir>/extensions/agentlemancer.js`,
auto-discovered by omp. Marker line `agentlemancer-integration omp-v1`. The body is a
fire-and-forget reporter: every handler is inside try/catch, no timers, no `await`,
never subscribes `tool_call`. The reporter is spawned detached and unref'd so the
child outlives omp if omp exits first. Subagent events (`kind === "sub"`) are
never reported. The extension is an ES module (see above); a CommonJS file is
refused by omp's loader and would silently stop reporting.

### No omp lineage in v1

`parentSession` is recorded as a fact, not acted on. `/branch` and `/fork` are
deliberate splits into two conversations, each its own Card.

### Rename is unsupported

`rename_session` returns `RenameError::Unsupported`. The local alias still applies.

### Pre-landing native check and Linux/macOS parity condition

The fd channel's correctness on macOS is verified natively (eight scenarios,
measured on omp 18.6.0 darwin-arm64, macOS
26.6.2): in all eight scenarios `lsof` proves identity exactly when
`/proc/<pid>/fd` does on Linux (same-script Linux control), at ~3.4 ms per
process. The pre-landing check (criterion 15) re-proves this with the arc's own
binary on the operator's MacBook: an interactive omp Session with at least two
exchanges must follow its pane title identically to Linux steps 2 and 5; a
freshly `--resume`d one reads `Unknown` until its next reply.

`crates/agentlemancer/tests/omp_macos_native_replay.rs` is criterion 15's hermetic
build-side instrument: it replays recorded `lsof` output through the same
`Lsof` probe and `fd_evidence` consumer that production uses on macOS,
asserting the identical resolution a live `lsof` would produce. It is not
the operator's native MacBook check and does not confirm or waive it. The
operator's check (brief's "Pre-landing macOS native check") runs the arc
binary on a real macOS machine with an interactive omp, an `omp -p` run,
an omp helper, a Claude Code session, and an opencode session, and confirms
that the interactive omp is the pane's one omp Session process, the excluded
modes and helpers are not, Claude Code and opencode Cards are attributed
exactly as with the pre-arc binary, and the title behaviour matches Linux.

**Neither operating system's title channel lands until the operator confirms
this check.** The design review does not perform or waive it. If the macOS check
fails, the title channel lands on **neither** operating system — the state then
comes from the Integration's events alone, on both.

## Consequences

- A third `HarnessKind` variant (`Omp`) joins `ClaudeCode` and `Opencode`; all
  exhaustive matches on `HarnessKind` gain an arm.
- A new `SignalSource` variant (`OmpFd`) joins `StatusFile`, `Transcript`, and
  `SessionStore`.
- `PaneObservation` gains a `pane_title: Option<String>` field, populated by the
  `Mux` adapter's `parse_pane`.
- New `HookEventKind` variants for omp's extension events; the `from_wire`/`wire_name`
  round-trip test iterates over the full variant set.
- The fd probe (Linux `/proc/<pid>/fd`, macOS `lsof`) is a new system-layer
  capability behind the fifth port `OpenFileProbe` (`agentlemancer-system::open_files`),
  which yields the same evidence type on both OSes.
- The `parse_row` spaced-`ucomm` fix is architect-only (R-G23): on Linux the exact
  source is `/proc/<pid>/comm` per listed pid (one file read, no extra `ps`); on
  every other OS it is the `ps -o pid=,ucomm=` side listing (one extra `ps` per
  tty and per tty-less listing). The differential regression proves Claude Code and
  opencode behaviour is unchanged.
- `PI_CODING_AGENT_DIR` is honoured; `--profile` and `--session-dir` are known
  gaps (honest absence, not a guess).
- The generated extension is an ES module; CommonJS is refused by omp's loader.

## Addendum (2026-10-12, Arc 14): the marker moves to `omp-v2`, and an interrupted turn says so

Everything above this line is the Arc 13 record, unamended. Arc 14 changed exactly two things about
the generated extension, both additive:

1. **The marker line is `agentlemancer-integration omp-v2`.** `omp-v1` was the Arc 13 four-field
   contract, and recognition has always been the shared `GENERATED_MARKER_PREFIX`, so
   `gent integration install omp` rewrites an installed v1 in place instead of refusing it, and
   uninstall removes either generation.
2. **An `agent_end` may carry `"aborted":true`** — and only that field, appended after the four it
   always had — when the last assistant message of the turn has `stopReason === "aborted"`, the
   literal omp 18.8.6 writes for an interrupted turn. Nothing else about that turn is read, no new
   subscription, timer or `await` is added, and every other shape (no `messages`, a non-array, a
   hostile getter, a later message that completed normally, a different spelling) leaves the
   payload byte-identical to what `omp-v1` wrote. A field that is absent is not a field that is
   false: the interrupt is proven or not spoken of at all, which is what lets Done refuse an
   interrupted turn instead of celebrating it.
3. **Where that field lands, and what did not move.** An `agent_end` carrying `"aborted":true` folds
   to the **unit** `TransitionKind::TurnErrored` — `aborted` is event *detail*, never a transition
   payload and never a second kind (`ADR-0006`'s addendum), and `TurnErrored` mints no turn-end edge,
   so an interrupted omp turn is `Idle` and never `Done` (`ADR-0029`). This omp change sat on the
   arc's escalation list — it changes how an omp Session is observed — and the operator **ratified it
   explicitly** (park f25, `O-Q9-OMP`) as what A1's all-three-harness `Done` requires; no other omp
   observation change is licensed by this arc. Everything else in this record stands untouched: omp
   process recognition and the R-G23 spelling of its `ucomm`, the stale-argv corroboration bound, the
   fd channel and its canonicalisation, the hook-versus-fd claim arbitration, the pane-title grammar
   in Rule S, the breadcrumb, root resolution without XDG, the no-lineage and no-rename rulings, and
   the pre-landing native MacBook check. The only omp bytes this arc changed are in the generated
   extension's payload and this one fold rule.

## Addendum (2026-11-12, Arc 22 slice 2): omp's exclusion markers are read in its options only — ADR-0057's amendment

C7 measured that `omp -- explain --print in the manual` (a Summon prompt, C1's supported form) was excluded as a print-mode
process: `is_excluded_process` scanned every token of `ps … args=`, `recognize_agent_process` returned `None`, and the living
omp held a Session, a pending approval and hook events with **no Card**. The operator ruled (OP-7, 2026-11-12) that omp's
exclusion — the `__omp_worker_*`, `-p`, `--print`, `--mode`, `--mode=…` and `--no-session` markers and the subcommand rule —
reads the words **before** the first standalone `--` after the omp executable; what follows is the prompt. The marker set, the
subcommand list and every process before the boundary (a broker, a helper, `omp --mode rpc`, `omp git`, `omp -p -- hi`) read
as before. Process recognition, the R-G23 spelling of `ucomm`, the fd channel, the breadcrumb and everything else in this record
stand untouched; the only omp observation change of this note is the boundary.

## Amendment (2026-11-16, bugfix-3 slice 2): a breadcrumb older than the omp now on its terminal names nothing

**Authority**: ruling H4, issue #13, desk capture D2 (the predecessor's Dead Card was drawn `◌` in exactly the 6 of 48
launches whose gather read the crumb while it still named the predecessor); ADR-0059 for the start time.

**The rule.** "The terminal breadcrumb" above names a Session only when the crumb was written **after the process now
on its terminal started**:
- `gather`'s breadcrumb wiring keeps every guard above. Its candidate is the only interactive omp on its tty, and its
  argv names no Session.
- The wiring reads the crumb with its mtime (`agentlemancer_agents::omp::breadcrumb`). The mtime is read on the open
  handle before and after the bytes; it is unknown unless both readings agree.
- Then, for that omp's pid alone, the wiring reads the process's start interval (`OpenFileProbe::started`, ADR-0059).
- It fills `names_session` only when `Breadcrumb::written_after(&start)` holds. That one function is the whole rule,
  and the start says which bound applies (`ProcessStart::whole_second`, ADR-0059): `mtime > start.latest` when the
  start's interval is fine (Linux), `mtime > start.earliest` — at or after the start's second `S` — when the start is
  known only to the whole second (macOS). No consumer branches on the platform.
- An unknown mtime, an unreadable or unusable start, or an mtime at or before the applicable bound names nothing.

A fresh omp's own crumb still names its Session: J19's assertions and fixture lines are unchanged. Its stub writes the
crumb only when the realtime clock has cleared the Linux interval (`Harness::wait_past_process_start`, a wait on the
clock, never a sleep), because a crumb inside that interval is undecidable and names nothing — about 20 ms wide. D2
measured the real omp's own crumb at 317–1 333 ms after the start, so on Linux every real omp's first crumb is past the
interval. A predecessor's crumb, written before the start, is always older than `latest`, whatever the clocks'
resolution. Mtimes are only ever early: the kernel's coarse clock and the millisecond truncation both place them
earlier. The inside-the-interval case is pinned by the gather's inline tests, not by a journey: no
black-box fixture can place a write inside a 20 ms interval deterministically.

**The tolerance** is the start interval itself, and no constant is added:
- Linux: `/proc/<pid>/stat` field 22 placed through `/proc/uptime`. The interval is 20 ms wide plus the read's skew.
  It is never placed through `btime`, which put every start on the development machine 645 ms early (D2). A crumb inside it names nothing.
- macOS: `ps -o lstart=`, which gives `[S, S + 1 s)`. **Operator ruling O1 (2026-11-16): a crumb written in the same
  second as the start names its Session.** A crumb at or after `S` names; a crumb before `S` names nothing. This is
  the reverse of Linux's reading of an undecidable order, chosen so that a 1 s resolution never loses a fresh omp's own
  crumb (D2: 317–1 333 ms after the start).

**Residuals, accepted:**
- **macOS, same second (O1).** A predecessor's crumb written in the same wall-clock second as the new omp's start, but
  before it, is not provably before the start, so it names the new omp. The predecessor's Dead Card is then drawn living
  until the new omp rewrites its crumb: at most about 1.3 s by D2 (the exec → rewrite window is 292–1 258 ms). macOS is
  replayed output only (intent non-goal 5). Linux has no such residual: an undecidable order there names nothing.
- **`exec` into an older shell.** The start is the process's, not its last `exec`'s. `exec omp` typed at a shell that
  already ran when a predecessor wrote the tty's crumb therefore reads that crumb as newer. It names the predecessor
  until the new omp rewrites the crumb (at most 1.3 s by D2). The ADR-0010 wrapper, Summon, Resurrect and `omp` typed
  at a prompt all start a new process.
- **A realtime step.** A step between the crumb's write and the read moves the crumb against the start. A backward step
  larger than the stale crumb's age reads it as newer.
- **Coarse mtimes.** A filesystem with coarse mtimes only delays a fresh crumb.

**Unchanged:** process recognition, the crumb's format (the third `cwdstat` line and the `fresh` line are still
ignored), the fd channel and its override, the argv hint, Rule L2 and Rule V. Liveness changes only in that
`names_session` is filled less often, never more.
