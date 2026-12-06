# ADR-0039: What supersedes a claim, and the order of an omp spawn run

**Status**: Accepted; amended 2026-10-20: decision 3 covers opencode records — see the addendum.
**Date**: 2026-10-20 (bugfix-1)
**Amends**:
- The event format's ordering law (ADR-0002's one-way door, pinned on `HookEventV1` in
  `crates/agentlemancer-event-log/src/lib.rs:126-130`: "line order … is the authoritative event
  ordering"): within an omp spawn run, the reporter's pid is.
- The event format's wire table: one add-only key, `pid`; `v` stays 1; `at` keeps its meaning (the
  reporter samples it before reading its payload instead of after).
- ADR-0006's `SupersededByUnreadableEvent` and Rule S (`reconcile.rs:290-295`): a claim is
  superseded by an event of a kind this build does not know, not by any later event.
- (bugfix-2, addendum, Accepted) The ordering law again: a spawn run is omp's **or opencode's**,
  never both.

**Authority**: the operator's rulings B2 and B3 (bugfix-1) and that fix's measurements of omp's
events.

Code facts below were read at `84652bb`.

## Context

Two defects in how agentlemancer reads omp's events, both visible whenever the pane title does not
cover the agent (titles off, no fd proof, two omp on one tty, ADR-0028's events-only fallback):

1. **Every non-`ask` tool reads `Unknown · event unreadable` for its whole run.** `hook_claim`
   drops a claim when any event follows it (`folded.last_position() != transition.position`,
   `reconcile.rs:2548`). The design meant an event the fold could not interpret (`domain.rs:686-687`,
   `events_fold.rs:938-942`, Rule S). omp's `tool_execution_start` for any tool but `ask` is
   recognized and deliberately stateless (Arc 13 Q6), and it is half of omp's lines. Measured on a
   live file: 32% of working time with no state from events alone.
2. **Parallel tool calls append out of omp's order.** The extension spawns one detached reporter
   per event; the reporters race on their appends. A sibling tool's end can land after an `ask`'s
   start and read Busy while the question is on screen.

The fix may not depend on reinstalling the extension (the operator, 2026-10-20: "we cannot rely on
users having the extension installed"). The installed `omp-v1` extension spawns agentlemancer's own
binary by the path pinned at install, so the reporter changes with agentlemancer; the extension's bytes
change only by a reinstall. Without the extension there are no omp events, and neither defect can
occur.

## Decision

1. **Only an unrecognized kind supersedes a claim.** The fold keeps the newest position of an
   event whose kind is `Unrecognized`; `hook_claim` and `silence_reason` drop a claim only when such
   an event sits after it. A recognized liveness-only event moves location and liveness, never a
   state, and no longer removes one.
2. **The reporter stamps `pid`** on every record it writes, for every Harness, when it can prove it
   started promptly: on Linux it samples `at`, then reads the boot clock from `/proc/uptime` and its
   own start stamp (`starttime`) from `/proc/self/stat`; when both parse and the conservative bound
   (uptime in centiseconds plus one, minus `starttime`) is 0 to 100 ticks, the record carries
   `pid`, and its `at` lies within 1 s after the start stamp. Otherwise — any other OS, an
   unreadable `/proc`, a slower start — the record has no `pid`. The pid is allocated by the
   kernel at fork, before the race, and system-wide in fork order.
3. **An omp spawn run is ordered by pid.** A line continues the run of the line immediately before
   it when both are omp records with `pid`, the `pid`s differ by at most 1024, and the run's `at`
   values, the line's included, span at most 1000 ms — so, ordinarily, a run's starts span at most
   2 s. Within a
   run, events sort by pid — the order their reporters were forked, which for one omp is the order
   it ran its handlers (measured: pids rose in spawn order 8/8 runs and 84/84 live spawns; handler
   order matched omp's event stream 6/6), and for two omp processes of one Session the order they
   spawned. Runs, and every line in none, sort by line order as before.
4. **Every guard refuses; none invents.** A missing key, another Harness between, a pid jump a
   wrap would explain, or a run growing past its span leaves the line in line order. `at` is never
   a sort key, only a refusal.

The order key is computed from the lines before a line, so the incremental read and the backfill
agree when the cursor carries the run's tail (`None` after any ineligible line). Nothing persisted
changes.

## Consequences and limits

- Lines written before this ADR, and every line from an older reporter, read exactly as before.
  An older agentlemancer reading a newer line ignores the key and reads line order.
- Claude Code's and opencode's lines carry `pid` and are never reordered by it (amended below:
  opencode's are, since bugfix-2).
- macOS, and any platform without `/proc`, keeps today's records and line order. The spike that
  measured the order on Linux, kept in the maintainers' private process records, is the
  measurement to run there before claiming it.
- A run straddling agentlemancer's start can leave a lower-pid sibling below Done's watermark (ADR-0029),
  so a turn end in that sibling would not count as unseen. The window is the race's milliseconds
  at the moment agentlemancer starts.
- **Residuals no guard closes from the pid alone**, accepted (E4), each a way the kernel
  can hand out a run's pids out of increasing order: (a) a wrap into a nearly full pid space —
  Linux's cyclic allocation lands within 1024 below the last pid only when about `pid_max − 1325`
  pids are alive or created between the two allocations (ordinarily within 2 s; about 31 400 tasks
  on a 32 768 system); (b) a wall-clock step between two spawns; (c) reporters in two pid
  namespaces appending to one Session's file; (d) a fork stalled in the kernel between allocating
  its pid and stamping its start, long enough for (a) meanwhile; (e) a reseeded allocator (a
  privileged `ns_last_pid` write, as checkpoint/restore tools do). Each can invert two events
  inside one run.
- A kernel that randomizes pids breaks the premise; the 1024 bound turns most such orders back
  into line order, not into a wrong one.

## Rejected alternatives

- **Map a non-`ask` tool start to Busy** (the dossier's B): one line, but a reordered start after
  an approval or an `ask` would override Waiting with Busy — the lie ADR-0006 exists to prevent.
- **A sequence number from the extension**: exact, but it reaches only users who reinstall.
- **The extension serializes its spawns**: a stalled reporter would delay every later event, and
  bounding that needs timers the extension rules out; also a reinstall.
- **Read ambiguity as Unknown**: honest, but every parallel batch would read Unknown on events
  alone, the defect this ADR removes in another shape.
- **Sort by `at`**: it is the door's informational stamp, sampled after the race; it bounds a run,
  it never orders one.
- **A `ppid` key to keep a run to one omp process** (round 1 of the Step 0 review): a reporter
  adopted after its omp exits reads its adopter's pid, so the key cannot prove the spawner, and the
  pid's global fork order does not need it.
- **Report `tool_execution_start` for `ask` only** (the dossier's A): reverses Arc 13 Q6 and needs a
  reinstall; with decision 1 the starts are harmless (ruling B4).

## As built (2026-10-20)

- **Decision 1** is `FoldedSession::unrecognized_after` (`crates/agentlemancer-core/src/events_fold.rs`),
  asked by `hook_claim` and `silence_reason`; ADR-0006 carries an addendum.
- **Decisions 2–4**: the reporter's `acquire_stamp` and its production seam `report_with`
  (`crates/agentlemancer/src/reporter.rs`); the run place, `order_key()` and the cursor's run tail in
  `crates/agentlemancer-event-log/src/lib.rs`, where a blank or unreadable line, a re-read from the start
  and a rotation each end a run; `DeliveryIndex` ordered by `(generation, head_line, offset, line)`;
  `hook_event` in `crates/agentlemancer/src/run.rs` the one place a delivered line becomes a position.
  An explicit `"pid":null` reads as absent, like `pane`. ADR-0002 carries an addendum.
- `gent doctor --explain` prints `pid N` on an event line that has one (E2).
- J18's live arm (`crates/agentlemancer-e2e/tests/omp_title_journey.rs`) decides "the tool start is the
  newest event" by the order key, so it holds through the reporters' race only because of
  decision 3.
- The slice reviews: slice 1 3 → 0; slice 2 4 → 2, all fixed, its next look the whole-arc review.
  The pure and production-seam reporter tests are what make a permanently missing `pid` fail;
  the real-binary tests accept a slow start's absence by design.

## Addendum (2026-10-20, bugfix-2, Accepted): opencode's spawn runs

**Authority**: the operator's ruling H2 (bugfix-2) and that fix's measurements of opencode's
attach.

opencode's TUI plugin spawns two reporters for one attach — the identity, and the level it read —
and they race like omp's (issue #4, re-diagnosed). When
the identity lands last it is the newest transition and the Card reads `Unknown · no signal ever`
for the whole turn: 1 of 6 new Sessions, live, opencode 1.18.29, with the reporters' pids in
spawn order 6 of 6. The fix may not need a reinstall (ruling H2), and the reporter already stamps
`pid` on every Harness's records (decision 2).

**Decision 3, amended.** *A spawn run is ordered by pid.* A line continues the run of the line
immediately before it when both are records of the same Harness — omp, or opencode — carrying
`pid`, the `pid`s differ by at most 1024, and the run's `at` values, the line's included, span at
most 1000 ms. A run never mixes Harnesses; Claude Code's lines, and those of a program this build
does not know, never join or head one. Within a run, events sort by pid — the order their
reporters were forked, which for one omp or opencode process is the order it ran its handlers
(omp: as above; opencode's TUI plugin spawns from its bus handlers synchronously and its attach
level on the same macrotask, opencode's server plugin from an unawaited hook inside `publish`;
measured 6/6 attach pairs and 4/4 `opencode run` files in spawn and handler order), and for two
processes of one Harness on one Session the order they spawned. Runs, and every line in none, sort
by line order as before. Decisions 1, 2 and 4 are unchanged.

**Consequences, corrected.**
- Claude Code's lines carry `pid` and are never reordered by it.
- opencode's records are ordered by it whichever writer wrote them: a record names no writer,
  the two writers share kinds, and both meet the precondition.
- Nothing persisted changes; records are byte-identical; an older agentlemancer reads opencode files in
  line order, as before. The plugin is unchanged; no reinstall.
- The straddle at agentlemancer's start (Done's watermark) applies to opencode's runs as to omp's.

**Residuals**, in addition to (a)–(e), which apply to opencode's runs unchanged:
(f) two opencode processes on one Session — two TUIs showing it, or a TUI and `opencode run -s` —
are ordered by their reporters' fork order, which is each process's reaction order to an event
they both received, not opencode's publish order; each process's own lines stay in its handler
order. (g) The TUI plugin's pid order is its own decision order, which includes its attach-time
read: a level read at attach is placed before every edge the plugin spawned after it, as the
plugin intended, and never re-dated to opencode's publish time.

**Rejected**: a writer key to keep the rule to the TUI plugin (a record change and a reinstall,
H2); one reporter per attach (a plugin change, H2 — and a `tui-v3` marker); server-backed
hydration and a retry loop (issue #4's proposal: it targets a mechanism that does not occur).

**Where it lands** (slice 2, built): `run_pid` → `Option<(HarnessKind, u32)>`, an exhaustive
match (omp and opencode eligible, Claude Code and an unknown `program` never), and `RunTail`'s
`harness`, which `continued_by` compares before the pid step and span, in
`crates/agentlemancer-event-log/src/lib.rs`; the ordering law's text there and every doc naming "an omp
spawn run" (event log, `events_fold.rs`, `run.rs`, `reporter.rs`, `doctor.rs`, `clock.rs`,
`live_omp.rs`, ADR-0002's and ADR-0006's bugfix-1 addenda). Regressions: `event_log.rs`'s
"bugfix-2 slice 2" section (the live inverted pair's keys `(0,1,0,1)`, `(0,1,-1,2)`, `(0,3,0,3)`;
omp and opencode never sharing a run; Claude and unknown programs never joining; the three guards;
rotation) and the grown split test; `opencode_edges.rs`'s four inversion tests; `run.rs`'s
`spawn_run_seam::an_inverted_opencode_attach_pair_reads_busy_with_pids_and_unknown_without`; the
plugin test host in `opencode_plugin_v2.rs` made faithful (status, permissions and questions follow
scripted events) with two new tests; J39 (`opencode_attach_order_journey.rs`, forced inversion
through real reporters) and J40 (`opencode_new_session_journey.rs`, six live `/new` Sessions).

## Clarification (2026-11-08, Arc 21 slice 2, Accepted 2026-11-09): `at` as timing evidence

The session ledger's timing recipes (ADR-0049's addendum of 2026-11-08) read an event's `at` as
**elapsed-time evidence** — opencode's permission edges are measured between two lines' `at` stamps, and
a Claude Code hook record's `duration_ms` is matched by its `tool_use_id`, never by its `at`. Ordering is
untouched: a Session's events are still ordered by line order corrected within a spawn run
(`DeliveredEvent::order_key`, **all four parts**: generation, run head, signed pid offset, then the physical
line), no reader resorts by `at`, and a timing fold consumes events in that order — a consumer that keeps
history across reads inserts each delivered event at its key's place rather than appending it, because a
pid-inverted line of one spawn run may be delivered after an earlier line it sorts before. A skewed `at`
therefore skews only the interval it bounds, which is the recipe's own estimated quality. No order-law change;
the event log's ordering text stands.
