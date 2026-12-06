# ADR-0024: The snappy tick

**Status**: Accepted; amended 2026-09-06, 2026-10-15, 2026-11-11, 2026-11-12 and 2026-12-03
**Date**: 2026-09-06

## Decision

Tick subprocess work leaves the UI thread. One long-lived worker owns a production gatherer and
receives owned requests over a channel; it returns one `Wake::Gathered` containing one
`GatherEnvelope<Gathered>`. `Gathered` contains the complete `TickSnapshot`, Finder enrichment
facts, and diagnostic probe costs. No partial pane, process, repository, or screen result is ever
published. Event-log read and rotation, Portal-sidecar read, tracking-store save, reconciliation,
planning, drawing, and deliberate action execution remain on the UI thread.

The worker and action path use independently constructed adapter bundles over the same external
world. The worker exclusively owns its bundle and its successful-sample caches; the UI bundle stays
on `Shell` for action-time revalidation. This avoids making the existing boxed ports cloneable,
changing any port signature, lending a self-referential `Shell` field to a long-lived thread, or
moving deliberate actions onto the worker. The adapters are observers of WezTerm, the process
table, harness stores, and git rather than owners of those systems, so constructing the production
adapters twice does not duplicate observed state. `RepoProbe` remains concrete and cloneable.

`Shell::pass()` keeps its synchronous signature and meaning for existing injected tests. A running
sidebar installs the worker and uses `pass()` to perform the UI-owned bookkeeping and post a gather
without waiting; a test `Shell` without a worker follows the pre-arc in-line path. Startup installs
the worker, requests the first gather, and draws immediately. Until the first snapshot is accepted,
the list contains no Cards and exactly one diagnostic line: `observing the first tick...`. The line
is mechanism wording, identical in both lexicons, and introduces neither a `Term`, a `Phrase`, nor a
`StateReason`.

## Scheduling and staleness

`agentlemancer_core::tick_schedule` owns the pure state machine. `TickSchedule` permits one gather in
flight. A tick arriving during that gather records an owed follow-up; any number of such ticks cost
exactly one subsequent gather while preserving their count for diagnostics. File-change requests
also cause a follow-up, but they do not multiply concurrent work. `drain_wakes` retains the exact
number of `Wake::Tick` values in each drained batch and passes that cardinality to
`TickSchedule::request_batch`; reducing a batch to one boolean would preserve coalescing while
under-reporting its cost.

Every request carries the current `ActionGeneration`. `TickSchedule::finish_action_batch` receives
the attempted `Command` slice itself and advances once when it contains `Spawn`, `MovePane`,
`SignalAgent`, `SaveTracking`, `RenameNative`, or `RemoveWorktree`, whether execution succeeds or
fails. An `Activate`-only batch, refusal, armed confirmation, and UI-only navigation do not advance
it. Completion compares only this
generation, never a clock. An unchanged generation accepts the whole snapshot. A changed generation
drops it whole, leaves the previous `Derived` value on screen, increments the stale-drop count, and
returns an already-stamped replacement request for immediate posting.

Worker cache effects are provisional until that comparison. Completion returns a typed instruction
to commit an accepted request's discovery and repository samples, or discard a stale request's
samples before its immediate replacement runs. The command channel preserves that order, so a
dropped envelope cannot seed either worker-owned cadence.

UI-owned event bookkeeping happens before a request is posted. Events read while a later-stale
gather is in flight have therefore already entered the order-tolerant fold; dropping the worker's
snapshot neither rolls that fold back nor rereads the lines. The replacement request gathers world
facts against the current fold. This is how a drop loses no event and folds none twice.

Input is replayed in arrival order against the latest accepted snapshot. If a `Wake::Gathered` and
input share one drained batch, the complete accepted snapshot is installed first; ticks request work
without running it in line. A stale completion installs nothing. This preserves `TickContext`'s
one-instant invariant while allowing the UI to act on truth up to one accepted tick old; action seams
continue to revalidate `VerifiedPane` and `AttributedProcess`.

## Probe cadence

The worker receives monotonic elapsed milliseconds as data. These readings are `Instant`-shaped and
never derived from `SystemTime`; wall-clock `Timestamp` remains only a domain and trace fact.
Production derives them from one run-local `Instant`. J16 cannot wait five or ten seconds and call
that an acceptance witness, so a sandbox-only environment variable points the real binary at a
fixture-owned elapsed-value file. The same `ElapsedSource` feeds the production request constructor;
the alternate source changes only supplied monotonic data and is never a second scheduling path.

Tty-less discovery has a successful-sample cadence of 5 seconds. The first gather probes. A
successful result starts the interval and is marked `Fresh`; gathers inside it reuse the same rows
as `Reused`. A failed due probe retains the previous successful rows as `Reused`, reports the
existing `process table unreadable` degradation, and remains due on every gather until success. The
cadence has no world precondition. A reused positive row may preserve liveness, but a reused absence
cannot prove a detached Session dead; only a fresh absence can. Such an unresolved absence uses the
existing `Unknown` / `ReachDegraded(ProcessTable)` pair: the process surface could not freshly
answer this liveness question, but no probe failure is invented and no standing notice is shown
unless a due probe actually failed. `TickSnapshot` therefore carries `ttyless_processes_reach` and
`tty_processes_reach` separately from the existing combined process reach. The combined reach still
drives the existing degradation notice. Rule D chooses the applicable absence: a Card whose
verified hook pane's tty was freshly inspected may become Dead while tty-less discovery is reused
or failed, while a paneless Card is answered by the whole-table reach when discovery sampled
afresh. This provenance distinction is the sole reconciliation-rule change in this arc.

**Amended 2026-09-06, from the arc's own review (`R55-CORE-001`) and the three journeys it
regressed.** Two corrections, both measured rather than argued.

`tty_processes_reach` is **keyed by tty** (`TtyProcessReach`), not one aggregate `PortReach`. The
aggregate meant a failure inspecting *one* pane's tty held *every* Card out of `Dead` for as long
as that pane existed; a Card now asks about its own verified pane's tty, and a failure on another
pane's tty is not an answer about it. The witness the review named —
this Card's tty read while another pane's fails — is
`crates/agentlemancer-core/tests/tty_reach.rs`, driven in both directions.

A paneless Card is no longer held out of `Dead` for the whole reuse window. As shipped, "a paneless
Card needs a `Fresh` tty-less sample" made every Card with no live hook-claimed pane read
`Unknown · processes unreadable` on the ~19 gathers in 20 that reuse — measured live, and the
actual cause of the three regressed journeys (`oc2`, the Shadowrealm argv-only journey, `J15`); the
aggregate reach was innocent of all three. It also *said* something untrue: nothing was unreadable,
the tty-less listing was merely reused. What a reused sample may never do is answer where it is the
only evidence there is, so that is what it now does not do: a paneless Card is settled by the
per-tty scope only when that scope looked at panes at all and answered for every one of them. The
remaining unproven case — a **detached** process born inside the reuse window — is exactly the lag
D5 already declares acceptable ("a detached Session's death or birth is observed when the first
gather that sampled it afresh is accepted"). **Honest cost, recorded rather than buried**: A13's
second timeline (`a_new_session_absent_from_an_older_reused_sample_stays_non_dead`) is now pinned
by a world with **no panes at all**, which production never has — the sidebar itself occupies one.
The protection it describes is therefore real in the fixture and vacuous in production, and that is
a worse fact than the paragraph it replaces would suggest. It is kept as written because the
alternative measured worse: a Dead Card that flaps to `Unknown · processes unreadable` twenty times
a minute is a lie told constantly, against a birth lag D5 had already accepted.

Per-tty process inspection remains separate and runs once per unique tty on every gather. Folding it
into the whole-table discovery listing is rejected: paying for that listing each tick defeats the
5-second cadence, while sharing its cadence gives pane liveness an unearned 5-second staleness.
`ProcessInspector` retains `processes_on_tty`, `processes_without_tty`, and `terminate` unchanged,
and target eligibility still reads every process on the tty.

Repository resolution uses a worker-owned, per-folder cache with a 10-second TTL. It holds answers
and **terminal** refusals; a retriable error (`Unavailable`, `Timeout`) is never cached and is
retried on the next gather. (Amended 2026-10-15: as first shipped the cache held answers only, so a
terminal refusal — git already spoke, `RepoProbeError::retriable` is false — was re-asked every
gather. Five broken worktree links on the operator's desk cost six `git` calls a second for the same
refusal. A terminal refusal now ages and invalidates exactly like an answer.) A changed complete
Session-folder set clears every entry immediately. The cache gives the UI a shared, clear-only
invalidator: every
attempted `RemoveWorktree` synchronously advances an invalidation generation before the outcome is
reported, success or failure. Accepted and provisional cache clones keep independent entry maps but
share that generation; no entry from an older generation can be served or committed, and each map
is physically cleared before its next read. The handle never reads an answer or runs git, and a
worker probe that began before invalidation may insert only if that generation is still current.
This makes clear-before-report true without waiting for the worker's current subprocess; merely
queuing an invalidation command would order a later gather but not the UI's report.
`detached_head_facts` bypasses this cache and remains the twice-run, fail-closed archive safety gate.

Finder enrichment crosses the same worker boundary but retains ADR-0016's separate per-opening
cache and publication rule. The UI computes the visible, Catalog-only, uncached folder plan without
spawning a process; the worker performs its `is_dir` and ancestor git probes and returns facts.
Every refresh mints a run-local `FinderOpeningId`, carried by both the request and its returned
facts. The common accepted-snapshot installer first atomically replaces current Raised-folder facts,
retaining publication for still-answered keys, then its worker mode records returned Finder facts
only when that identity still names the open `CatalogView`. Closing and reopening the Finder while
enrichment is in flight therefore discards the old opening's late facts instead of seeding the new
opening's empty cache. The synchronous fallback instead performs its existing budgeted Finder probe
after persistence, against installed state. This comparison is an identity check, not a clock check;
the worker boundary, opening policy and cache ownership do not move.
Rows may show their own returned facts immediately, while filtering and ranking publish them only on
a query-mutating key. The gather cache's TTL and invalidations do not widen or clear this Finder
cache.

Each `GatherInput` owns the request-time `FoldedEvents`, `TrackingState`, screen rotation cursor,
spawn receipts, extra folders, and the current Finder opening identity with its already-planned
folders. `ProductionGatherer` clones its
accepted `SuccessfulCadence` and `RepoCache` into request-local provisional state, and passes those
with the injected elapsed value through `GatherCadences` to `gather_measured`. That gives the worker
all inputs required for provisional reconcile, screen planning, cached repository resolution, and
Finder enrichment; no worker decision reaches back into `Shell`. An accepted envelope commits the
request-local caches and screen cursor, while a stale one discards all three.

Screen corroboration also runs on the worker. It performs the provisional pure reconcile needed by
`plan_probes`, retains the cap of four, the 200 ms budget and rotation cursor, reads selected panes,
and delivers the same snapshot plus its `screens` field. The UI then performs the authoritative
reconcile. Generation staleness drops screens with every other field.

## Instrumentation

`gent doctor` prints `== Tick cost ==` with fixed rows for `wezterm cli list`, per-pane `ps`, tty-less
listing, per-folder `git`, screen probes, and total. It runs one gather through production adapters
and reports observed wall milliseconds. `gather::MeasuredGather` is the one timing composition used
by both the worker and doctor: it starts before the production crossings, accumulates each class at
the call site, carries the same snapshot through provisional reconciliation and screen probing, and
finishes the total afterward. Doctor cannot construct `ProbeCosts` independently. The heading and
labels are mechanism wording identical in both lexicons; only the numbers vary. Tests assert the
rows, never a value. Doctor supplies empty successful-sample state to that same crossing, so its
one gather is uncached but follows the worker's timing call sites; the binary witness places PATH
markers on the mux and process adapters so fixed labels alone cannot satisfy it.

When `AGENTLEMANCER_TICK_TRACE` names a path, `agentlemancer-system::tick_trace::TickTraceWriter` validates a
regular-file target and owns it on a dedicated thread. The UI makes one nonblocking bounded-channel
enqueue attempt for each accepted snapshot and each handled key. A full queue drops that record and
accumulates the omission count into the next successfully queued record. Startup validation/open
failure and the first write failure share one `tick trace unavailable` diagnostic, surfaced once
through the existing footer notice; either disables tracing. With the variable absent, no writer is
constructed and no file is created. Nothing reads a trace.

The running-binary failure witness uses one sandbox-only startup seam because a regular file that
opened successfully cannot be made to fail its first write hermetically. J16 starts separate sidebar
processes through typed `TraceLaunch` modes: environment unset, ordinary append, a directory target
for ordinary validation/open refusal, and first-write failure. The last mode sets
`AGENTLEMANCER_E2E_TICK_TRACE_FAILURE=first_write`; `run.rs` honours it only when
`AGENTLEMANCER_E2E_TICK_CONTROL_ROOT` is also present, and then supplies the public production writer its
existing injected failing sink. It changes only the sink, not queueing, diagnostic polling, disable,
or rendering. Without the control root the variable is ignored and production always uses the
regular-file path. A confirmed shutdown drain is appended by the observation-only `J16Observer`, so
the fixture reads complete lines without inventing a `DrainTrace` command the running binary does not
consume.

Each successfully queued record is one standalone JSON line. Snapshot records carry gather start,
gather duration, every probe-class duration, coalesced ticks, stale drops, and prior queue
omissions — and, add-only since Arc 14 (`ADR-0029`, criterion 26), the tick's one
`wezterm cli list-clients` call by name: `list_clients_ms`, its measured wall cost, and
`list_clients`, the `FocusReading` arm it produced (`Known`, `NoClients`, `NoFocusField`,
`Ambiguous` or `Unreachable`, never the pane). Both ride beside `ProbeCosts` rather than inside
it, so no existing field moved. A stale snapshot emits no snapshot record. Key records end at the
first successful redraw attempt after handling, changed cells or not. Every key in one drained
batch shares that endpoint but earns its own enqueue attempt. A quit before drawing and a failed
draw are the only typed no-frame outcomes.

Trace shutdown asks the writer to drain and waits at most 500 ms for its completion channel. A
completion guarantees queued records were drained; timeout detaches and makes no such guarantee.
The pure `trace_shutdown(bool)` decision makes both outcomes testable without sleeping. The sole new
public item in `crates/agentlemancer` was `format_tick_trace_line`, an observation-only forwarding seam so
an external test exercised the production formatter rather than duplicating it. It has since been deleted:
that test calls `agentlemancer_system::tick_trace::format_trace_line` directly, and the binary's public
items are `real_main` and `compiled_in`. The writer itself
is the public production component in `agentlemancer-system`.

## Validation

The pure schedule, freshness provenance, and event/frame lifecycle are externally tested in
`agentlemancer-core`. The real repository cache and trace writer are externally tested in
`agentlemancer-system`; the formatter and real `doctor` binary are externally tested in `agentlemancer`; the
startup placeholder is tested through a rendered `agentlemancer-ui` frame. One licensed source test
covers all eleven `Wake` variants through the private `drain_wakes`, and one covers doctor section
rendering. Ignored journey J16 drives six production compositions through a sandboxed running
agentlemancer: blocked gather input, repo-cache use and both invalidation outcomes, trace emission,
unconditional discovery cadence, blocked Finder enrichment, and a failed action making an in-flight
snapshot stale while preserving exactly-once event folding.

J16 is a typed protocol rather than six opaque test methods. Its fixture writes sequenced
`ControlCommand`s, reads `ControlObservation`s, and models each held subprocess as
Open -> Armed -> Blocked(invocation) -> Released(invocation), so release cannot accidentally satisfy
a different call. A fixture-owned PATH prefix contains forwarding shims named `wezterm`, `ps`, and
`git`; each classifies the invocation, records it, optionally fails or blocks it, then execs the real
binary. The harness installs that PATH and the elapsed/control paths before the private mux starts.
`DiscoveryWorld::ALL` is the closed five-world inventory: no panes, panes present, every Session
paned, a paneless Raised Card, and an unreadable pane list. Snapshot observations carry separate
pane/process/repository/screen markers, and the production witness requires every accepted frame's
four markers to agree. Repo invalidation and outcome-report observations carry the same attempt id,
making their required order directly assertable for both success and failure.

The protocol has a production observation half rather than relying on fixture inference.
`run.rs` owns a private `J16Observer`, constructed only when
`AGENTLEMANCER_E2E_TICK_CONTROL_ROOT` is present. The fixture and subprocess shims own every control
mutation; this observer can only append typed lifecycle facts. The production request/result,
repo-invalidation/report, and event-fold compositions emit `GatherRequested`,
`SnapshotPublished`, `SnapshotDropped`, `RepoCacheInvalidated`, `RemovalReported`, and
`EventFolded` respectively. Snapshot publication derives its four fixture markers from the one
accepted `TickSnapshot`, and a removal attempt id is minted before the write and carried through
both invalidation and reporting. With the variable absent no observer is constructed and no control
path exists. J16 therefore fails at these production composition stubs, not at a second copy of the
composition inside the fixture.

Trace startup is controlled separately from the in-run command log because both startup validation
and sink construction happen before the first frame. `SnappyTickControl::trace_launcher` writes a
typed launcher for each `TraceLaunch`; the first-write launcher carries both the control root and the
sandbox failure selector. The production selector and `J16Observer::trace_drained` are explicit
`run.rs` stubs, so implementing the fixture does not require inventing a hidden sink or drain
protocol.

The Finder case additionally blocks one enrichment probe, closes and reopens the Finder, then
releases that exact invocation. Its rendered/cache observation requires the old opening's facts to
remain absent while same-opening facts still appear immediately and publish only on a
query-mutating key.

No Arc 6 test sleeps or asserts a duration. Cadence tests inject elapsed values; stale tests mutate a
generation; blocking tests use controlled state transitions. The operator records before/after
figures at close-out, and a critic re-measures rather than treating any number as a promise.

## Honest negatives

This design does not add a WezTerm Lua bridge, an async runtime, a configuration key, a persisted
field, a wire variant, a domain word, or a `StateReason`. It does not move deliberate actions or
owned-file bookkeeping off the UI thread. It does not gate tty-less discovery, cache
`detached_head_facts`, alter any port signature, fold the two process listings, or promise an
end-to-end latency. One running worker serializes tick subprocess work; it does not fan probes out.
The 5-second and 10-second values bound successful fact age, not world-change-to-frame latency.

The trace is best effort: queue pressure and a blocked writer can omit records, with omissions
counted only when a later record queues successfully; shutdown timeout cannot guarantee a drain.
Probe costs are observational and vary by machine. Independently constructed worker and action
adapters can hold separate adapter-local caches, but both observe the same external authority and no
cross-path decision relies on those caches being identical.

While correcting the dataflow for this decision, the pre-existing `Wake::Files` documentation typo
was corrected to the real `Wake::Events`; it was not a runtime defect introduced by this arc.

## Note 2026-11-11 — Arc 22 slice 1 (proposed with ADR-0057)

A Spell file adds threads beside the gather worker and the lanes, never more than one at a time and never
detached: `agentlemancer-spell-check` (the metadata revalidation, the file read, the TOML parse, the fixed
and the answered checks, their git reads and the definition gate's second read), `agentlemancer-spell-step`
(a `worktree.add` or `summon` step, and the read-only survival observation after a stop). A `run` step uses
the existing Spell supervisor and readers; its result file is read on the supervisor thread. Each answers
with one generation-tagged `Wake::Spell`; a stale answer is dropped. `esc` during a check cancels the cast at
once, but the thread keeps the one-Spell slot until its own answer is consumed — a cancelled operation is
owned until it has settled, so no replacement overlaps it. The input path only reserves, freezes the cast's
context in memory, keeps the answer form and draws. Before a Step's outcome is recorded the UI thread does
for an attempted creation what the `n` key does (`after_creation_write`) and, for a pane spawn, advances the
generation (`ActionBatch::PaneSpawned`), so a gather that began before the write cannot overwrite its
result. One shell accessor names the creation in flight — the `n` key's or a Spell's — for every creation and
removal gate.

## Note 2026-11-12 — Arc 22 slice 3: the Spell catalog's refresh

The Spellbook's rows and the key map draw the Spell catalog, which a thread (`agentlemancer-spell-catalog`) scans:
once at start, when `S` or `?` opens, every 2 000 ms while either is open, and on every cast's check. The tick only
decides that a refresh is due (time as data) and starts it; it never reads the folder. `S` opens from memory.

## Amendment 2026-12-03: J16's observer leaves release builds

J16's production half — the observer the sections above call `J16Observer`, its snapshot markers
and installed state, the failing first-write trace sink and the file-backed elapsed clock — no
longer lives in `run.rs`. It is `crates/agentlemancer/src/run/e2e_probe.rs` (its observer type is
`Probe`), compiled into every debug build (what `cargo build`, `cargo test` and the e2e journeys use)
and into a release build only with `--features agentlemancer/e2e-probe`. Without it `Probe` is
uninhabited, so the runtime's `Option<Probe>` is zero-sized and every observation site is dead
code: no `AGENTLEMANCER_E2E_*` variable is read, the clock is always the run-local `Instant`, and
the tick trace always opens its regular-file path. CI builds the release binary and fails if it
so much as names an `AGENTLEMANCER_E2E_` variable.

Everything else above stands: the observer still only appends typed facts and never controls, the
failure selector is still ignored without the control root, and where the text says `run.rs`
honours a variable or owns the observer, read `run/e2e_probe.rs`.
