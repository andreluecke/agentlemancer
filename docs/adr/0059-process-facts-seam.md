# ADR-0059: Two facts about a live process — its working folder and its start — on `OpenFileProbe`

**Status**: Accepted
**Date**: 2026-11-16 (bugfix-3, slice 2)
**Amends**:
- ADR-0028 "The fd channel: `OpenFileProbe` seam": the fifth port answers two facts about the process itself besides
  its open files. The fd channel's own contract is unchanged.
- ADR-0003's port list and ADR-0024's tick cost: no new port, and no read that runs for every process on every gather.

**Authority**: rulings H3 and H4, desk captures D1 and D2.

## Context

Two defects want a fact the process table does not give. #12 (b): a living Claude Code Session known only by its
status record has no folder, so every worktree removal refuses while it runs (ADR-0043's gate 6b); H3 rules that the
live process's own working folder decides its place, inside the removal scope only. #13: a new omp on a reused
terminal is named by the predecessor's breadcrumb until it rewrites it; H4 rules that a crumb older than the process
proves nothing, which needs the process's start time. Nothing in the tree reads either fact: `ProcessObservation` carries
the `ps` columns only, and `OpenFileProbe` lists a pid's open files only.

## Decision

`OpenFileProbe` (`agentlemancer_core::ports`) gains two methods, implemented by both production adapters in
`agentlemancer_system::open_files` and by every fake:

- `working_folder(pid) -> Result<PathBuf, ProcessFactError>`: absolute and UTF-8, as the OS spells it.
  - Linux (`ProcFd`): `readlink <proc_root>/<pid>/cwd`. It is computed in memory and never waits on the folder's
    filesystem, and it costs no subprocess.
  - macOS (`Lsof`): `lsof -n -P -a -d cwd -p <pid> -Fn`, the `n` line after the `fcwd` line, read as strict UTF-8.
- `started(pid) -> Result<ProcessStart, ProcessFactError>`: an interval on the wall clock, `ProcessStart { earliest,
  latest, whole_second }` in whole milliseconds, that holds the true start. `whole_second` is `true` when the OS gave
  the start only to the whole second (macOS) and `false` when the interval is a few hundredths of a second wide
  (Linux); it lets the one consumer's order rule (ADR-0028's 2026-11-16 amendment) read the interval without a platform
  branch.
  - Linux: field 22 of `/proc/<pid>/stat` (USER_HZ ticks since boot, read after the last `)` of the comm). It is
    placed on the wall clock through `/proc/uptime`, read between two `SystemTime::now()` readings `before` and
    `after`: `earliest = before − age − 10 ms` and `latest = after − age + 10 ms`, where `age = (uptime − start)`
    in 10 ms units.
    - The width is 20 ms plus the read's skew. That is below D2's smallest margin (317 ms) by more than a factor
      of 14.
    - `/proc/stat`'s `btime` is never used: it is whole seconds, and it placed every start 645 ms early on the development machine
      (D2).
    - `USER_HZ` is 100 on x86_64 and aarch64. On any other architecture the read is `Unavailable`.
  - macOS: `ps -o lstart= -p <pid>`, with `TZ=UTC0` and `LC_ALL=C` added to the inherited environment, parsed by a
    pure days-from-civil computation. The interval is `[S, S + 1 s)`: `earliest = S − 1 ms`, `latest = S + 1 000 ms`,
    `whole_second = true`.
    - **Known limit**: the one-second resolution, tested on replayed output only. A same-second order is read as
      "names" (operator ruling O1).
- `ProcessFactError` has three variants, each an absence that a consumer reads as unknown and never as a guess:
  - `Unreadable` covers a vanished, reaped or denied pid, and a probe that exits non-zero.
  - `Unusable` covers a relative, non-UTF-8, `(deleted)`, annotated or escaped name, and an unparseable start.
  - `Unavailable` covers a probe that could not run, a timeout, and an unknown `USER_HZ`.
- Both macOS calls run under `run_with_timeout`'s 1 000 ms bound, the bound `open_files` already uses. `Lsof::new`
  is unchanged, and `Lsof::with_ps` names the `ps` program.

**Where they run.** Each fact is read only where a consumer needs it:
- The working folder is read at a worktree removal's decision, for the pids `Reconciled::working_folder_pids` links
  to a living Claude Code Session that has no absolute recorded folder (ADR-0043's 2026-11-16 amendment).
- The start time is read in `gather`'s breadcrumb wiring, only for the omp a crumb is about to name (ADR-0028's
  2026-11-16 amendment).

Neither runs for every process or on every gather. Neither is stored, cached across a decision, or drawn.

**Why this port.** Lens **YAGNI, With a Seam Test**: `OpenFileProbe` is already the real, two-adapter, per-pid,
on-demand seam over `/proc/<pid>/…` and `lsof -p <pid>`. The `fcwd` row is the same tool's answer. The alternatives
both fail the efficiency rule:
- a field on `ProcessObservation` would be read for every process on every gather (ADR-0024);
- a `ProcessInspector` method would put procfs reads into the adapter whose contract is "the table, once per tick".

The trait keeps its name, as `ProcessInspector` did: its contract, not its identifier, is what callers are held to.

## Rejected alternatives

- **The status record's `cwd` or `procStart`.** It is Claude Code's own claim, written at launch. H3 and a
  non-goal of bugfix-3 rule it out as a folder. The kernel's own answer is the stronger evidence, and it holds for any
  pid.
- **A new port.** It would be a third seam over the same OS tables (YAGNI).
- **`btime` placement.** Its bias exceeds the margin the rule needs (D2).
- **A tolerance constant.** The interval already carries every clock's resolution. An extra margin would be a number
  the capture does not support.

## Residuals

- A realtime step between a file's write and the read moves the file's mtime against a Linux start (slews do not).
  ADR-0028's amendment states the consequence.
- Pid reuse between a tick and a read makes the read answer for another process. Every consumer then reads the safe
  side: a later start names nothing, and an unrelated working folder only ever adds a refusal or reports a Session
  whose process is gone.
- macOS's one-second start makes a same-second order undecidable. Its consumer reads a crumb at or after the start's
  second as written after the start (operator ruling O1, 2026-11-16); the residual is in ADR-0028's
  amendment.

## Consequences

- The Blast Radius "Reads only" row (`docs/blast-radius.md`) gains `/proc/<pid>/cwd`, `/proc/<pid>/stat`, `/proc/uptime`, `lsof -d cwd` and
  `ps -o lstart=`.
- Every `OpenFileProbe` implementation gains two methods, with no default body, so a forgotten adapter does not
  compile.
- No dependency, no `unsafe`, no config key, no persisted shape, and no Integration change.
