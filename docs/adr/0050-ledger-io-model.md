# ADR-0050: The ledger's I/O model — one dedicated lane thread, appended bytes, file events

**Status**: Accepted; amended 2026-10-28, 2026-10-29, 2026-10-30, 2026-10-31, 2026-11-08 and 2026-11-13
**Date**: 2026-10-28
**Amends**: nothing. `docs/PRINCIPLES.md`'s "no async runtime — a poll loop, threads, and
channels" stands unamended.

> 2026-12-03, moved from CONTEXT.md: a reader's generation is qualified by Harness. The Claude Code reader bumps it
> whenever it rebuilds a Session's sources from the first byte (a replacement, a truncation, an in-place rewrite) or
> a source disappears; an append keeps it. The opencode reader's generation follows the database file's identity: row
> updates, deletes and reverts, WAL commits and equal timestamps keep it; a replacement of the database file, or the
> reader forgetting the Session, renews it. This record's body is left as written.

## Context

Reading a Session's ledger means reading its transcript, which grows to megabytes (the operator's
largest Claude transcript is 11.9 MB; omp sessions reach 21 MB). I17: "Reading the whole file is a
lot of I/O" — make it efficient, including the animations. Whether to use an async runtime such as
Tokio was left open for the design; the operator ruled it (Q19, park f4) after the pros and cons:
Tokio saves no file or SQLite I/O (blocking work runs on `spawn_blocking` anyway) and would add a
dependency, an ADR and a lane migration. P10 (a comparative Tokio fixture) is closed by that ruling:
the choice rests on maintenance, not on a speed claim. ADR-0024 says nothing may block the tick or
the input loop; ADR-0034's preview and `gh` lanes are the shape.

## Decision

1. **One dedicated ledger thread and channel** (`crates/agentlemancer/src/ledger_lane.rs`), patterned
   on the preview lane: before every decision it drains its channel into a pure `LedgerSchedule`
   (core); each step is at most one `LedgerReader::read` of one chunk (`LEDGER_CHUNK_BYTES`, 1 MiB);
   answers reach the run loop as `Wake::Ledger`, generation- and request-qualified. Dropping the
   lane sends `Shutdown` and never joins: a cold scan is at most one chunk from noticing, and the
   terminal restore never waits for it. No second gather and no async driver.
2. **Demand, selected first**: the shell sends the selected agent's Card, then the `I` or detail
   subject's, renewed on every accepted tick; a renewal of a clean source costs no read while file
   events work. Nothing else is demanded in this slice (no surface draws another Card's ledger).
3. **File events mark demand dirty** (`notify`, as `watch.rs` uses it): the lane watches,
   non-recursively, the set the reader's `watch_plan` names — the nearest existing ancestor of
   the transcript's folder, the Session's folder and its `subagents/` folder, and `projects/`
   while no transcript exists — so a folder created after a clean reading is heard from the
   directory above it. The plan is recomputed before every read (a watch is armed before the bytes
   it covers are read: no gap) and after any create, remove or rename; an overflow marks every
   demanded Card dirty; a directory that vanished is re-planned once, then said once as unavailable.
   An event makes the Card due; content is never polled. A watcher that cannot run is said once,
   and every renewed demand then re-reads.
4. **Appended bytes only, after the whole prefix is proved** (`agentlemancer_agents::ledger_jsonl`):
   a cursor per file keeps its complete-line offset, the partial suffix (bounded by a 16 MiB
   line), the file's device, inode and length, and a running FNV-1a 64 hash of every byte it has
   consumed. A refresh re-reads and re-hashes the whole consumed prefix (counted as verification
   bytes, chunked across steps within the lane's 1 MiB budget) before reusing it; a changed
   identity, a shrink or a hash mismatch — an equal-size rewrite, a rewrite that also grows the
   file — rebuilds from zero as a new generation. Metadata and fixed windows are never proof. A
   reading is installed only when complete, so totals read `pending` meanwhile.
   **Validity**: every answer carries the demand request and the lane epoch it was begun under; a
   change heard advances the epoch and the book marks the held reading stale at once; only an answer
   begun at or after it installs and clears it (ADR-0049 decision 5). **A cycle keeps one stamp
   (Rule Lc)**: a cold build or a chunked verification is several reads, and a build's chunks do not
   re-prove the bytes they already consumed (re-proving at every chunk would make a backfill
   quadratic), so every read of a cycle carries the Validity stamped at its first read. A change
   heard after the cycle began therefore drops the cycle's settling answer, and the Card — dirtied
   since the cycle began — is scheduled again with no further event: that next cycle starts from
   the settled cursor and is a full continuity pass (step 4 above), which rebuilds on the
   mismatch. The cost is one extra pass over the consumed prefix when a source changes during a
   cold build; a source that changes faster than one pass stays `pending` or `stale`, which is the
   truth. A cycle a Card leaves undemanded (its watch is gone with its demand) restarts from
   nothing; a failed source read discards the cursor. A rebuild under way is told to the book as
   a notice that stales the held reading without raising its floor.
5. **Measured, not claimed** (operator ruling R4, within the arc's requirements P6/P8 as written):
   `ledger_efficiency::desk_comparison` compares the retained `main` release with the candidate over
   the operator's frozen estate (three 60 s runs each) with four named sources. (a) **Per-path read
   categories** (transcript cold / appended / verification, catalog, other) come from a
   **fixture-owned counting source injected through the reader's seam**: the reader reads every file
   and listing through the narrow read-only `SourceFs` trait (production: `RealFs`, `std::fs`), and
   the desk instrument drives the real Claude reader and the real lane driver in-process, read-only,
   over the same estate with its own `CountingFs`, classifying every byte by path and by
   `(identity, offset)` and cross-checking the reader's own `ReadCost`; the Catalog is the own
   process's `rchar` around the real adapter. That is P6/P8 step 2's "fixture-owned reader
   counters": no production telemetry, no env-gated counter in the shipped binary, no Cargo feature,
   no tracer (`strace` is neither on the development machine nor in the worker image). (b) The two binaries are
   compared black-box: `/proc/<pid>/stat` CPU, `/proc/<pid>/io` `rchar` and `read_bytes`, the
   existing tick trace. (c) Input P95 is measured black-box by the e2e harness (a key to the private
   mux, its latency to the visible effect), with unanswered keys. (d) **A frame/wake recorder beyond
   the tick trace is not required in slice 1**: no slice before 6 changes a frame; the instrument's
   output says so, and slice 6 adds the recorder and re-runs against the retained main binary. The
   Session the cockpit selected, demanded and was mutated; windows end on observations rather than
   sleeps. No tick-trace schema change; no helper program is launched outside the harness's sealed
   environment. The instrument is tested against fixture programs (a good one, a whole-history
   rereader, a deaf cockpit) and its counting source against a test reader that reports less than it
   read. The provisional limits are recalibrated by the operator from that baseline.
6. **The lane's decisions are core's, and every transition is acknowledged**
   (`agentlemancer_core::ledger_driver`): a stepwise `LedgerDriver` (the schedule, an `AnswerGate`,
   the chunking) that the shell's thread, the core regression tests and the desk instrument all
   drive; the thread, the channel and the `notify` watcher stay in the shell. The gate decides
   whether a settled read is sent: the outcome differs from the last sent, or its epoch is above the
   last sent's, or **an acknowledgement is owed** — a `Building` notice was sent and nothing has
   answered it. Without the last clause a rebuild over an unchanged multi-chunk transcript turned
   `Read` into `Stale` and its identical settling answer was suppressed as "nothing new" (the same
   after a deselect and reselect, or with `Watching(false)`). Tested with a held reader at core and
   at the lane.

## Rejected alternatives

- **Tokio** (or any async runtime): ruled out (Q19) — no I/O saved for files or SQLite, a new
  dependency and a migration of the existing lanes.
- **Reading on the gather worker**: a cold backfill would delay the Catalog (the arc's requirement:
  "never delay the Catalog for backfill").
- **Re-reading whole files on each refresh by default**: I17's cost. (Whole-prefix *verification* on a
  refresh is not this: it is what safe continuity costs until P2 is proved, ruled below.)
- **A 4 KiB verification window (the first draft)**: the arc's requirements say metadata equality and fixed
  sentinels are not proof of arbitrary middle rewrites, and a rewrite that grows the file (an early
  record changed, the last 4 KiB intact, a line appended) is read as an append by it.
- **Per-thread counters, write-syscall "frames" and context-switch "wakes" as the desk instrument's
  evidence (the earlier drafts)**: each names a proxy as the thing it measures; a thread cannot
  separate verification from appended-content reads and a context switch is not a frame. Replaced by
  the ruled sources of decision 5.
- **`strace` or another tracer for per-path numbers**: installed neither on the development machine nor in the worker
  image; an operator tracing task is no substitute for fixture-owned counters.
- **A production read counter, an env-gated counter or a Cargo feature for the measurement**:
  forbidden by the arc's requirements P6/P8.
- **The lane's decisions inside the shell thread**: could not be driven in-process by the desk
  instrument or held by a core regression test (decision 6).

## Consequences

- One more thread, idle (blocked on its channel) whenever nothing is due.
- **The provisional ≤ 4 KiB logical-verification limit cannot be met with safe continuity** and is
  reported to the operator at the slice-1 calibration, as the arc's requirements order ("not hidden by weakening
  correctness"): a refresh of a transcript of size *S* verifies *S* bytes (page cache; chunked so
  keys stay answered), plus the appended bytes. The lane reads only on a heard change (or, with no
  watcher, a renewed demand), at most once per 250 ms per Card; an unchanged transcript costs
  nothing. If L1.5 proves P2 natively, a window can be re-asked for: it is one step of the cursor.
- A rewrite *during* a cold backfill is not re-proved chunk by chunk (that would be quadratic); it is
  a heard change, so the finished build is `stale` at once and the next refresh finds it.
- Shutdown latency is bounded by one chunk's read and parse.

## Addendum 2026-10-28 — slice 2: a reader set and SQLite snapshots

**Status**: Accepted.

1. **One lane, several readers.** The lane drives a `LedgerReaders` set (at most one reader per
   Harness; a duplicate is refused) through `LedgerReaderSet`, which every single reader also is; the
   driver picks the reader by the target's harness and arms its watch plan under that harness. One
   thread, one channel, one watcher, one schedule: selected demand is first across Harnesses. Demand
   is sent only for commissioned Harnesses (Claude Code, opencode); omp has none.
2. **SQLite: bounded steps of short read-only snapshots.** A read opens `opencode.db` read-only with a
   zero busy timeout after a stat has shown a regular file (a FIFO is `unreadable source`, terminal,
   never a blocked open), takes a deferred read transaction whose first statement is `PRAGMA
   data_version`, and pages the Session's rows by index-ordered keyset cursors — messages `(time_created,
   id)`, parts `rowid`, each `SEARCH … USING INDEX` with no sort (measured on the native DDL) — a
   step stopping when its budget (`request.budget`, the port's own contract) is spent, at most one row
   over. A Session that fits the budget is one step and the connection is dropped before `read`
   returns. A larger one answers `InProgress`; between steps only an **idle** connection (no
   transaction, no statement, no lock) and the fold's accumulators are held, and the next step's
   `data_version` and the database's file identity must be unchanged — otherwise the build restarts
   whole in a fresh snapshot (at most three times, then retriable `unreadable source`; at most two
   builds are held). Nothing partial is published. Config layers and the catalog cache are read with
   slice 1's source boundary (`O_NONBLOCK` open, `fstat`, regular files only, 1 MiB and 64 MiB caps, the
   catalog in budget-sized chunks and parsed once by identity). The restart guard covers only the SQL
   phases, while the connection is held: the connection is dropped before the Side phase reads the
   config layers and the catalog, and a commit to the database during that phase is caught not by the
   reader but by the lane (the heard change stamps a later epoch and the in-flight answer is rejected
   as `OlderEpoch`). No write to the database or its `-wal`, no pragma that writes,
   checkpoint, migration, index or copy; SQLite's own `-shm` coordination file, which a read-only open
   of a WAL database creates or updates, is the one permitted side effect (ADR-0049's 2026-10-29
   ruling). A locked database is `unreadable source` at once, retriable.
   Rows carry no change proof (M7: equal-stamp mutation), so no timestamp cursor outlives a build.
3. **File events**: the database, its `-wal` and `-journal`, each config layer and the catalog cache
   are watch-plan sources; their events dirty demand under Rule Ls. No content polling.

Consequences: a demanded opencode read costs the Session's own `data` bytes each time (reported in
`ReadCost`, doctor's `read <B> bytes` and `I`'s coverage), never another Session's, at most one budget
per step (measured on the real call's I/O by A2); whether that meets the provisional P8 limits is the
operator's calibration (P8 step 3: "no unlimited DB exception" — none is taken). Another
Session's commit during the SQL steps of a multi-step build restarts it (`data_version` is database-wide); the
remedy, a larger budget, is the operator's to rule on. The lane-wide notices ("ledger watcher
unavailable", "ledger stopped") now name the ledger, not Claude Code.

## Addendum 2026-10-29 — slice 3: the calibration, the bounded continuity check, the change filter

**Status**: Accepted.

**The final limits** (the operator's calibration of slice 1's baseline, L1.6: main
`72be5fd` 0.400 % still CPU, P95 13 ms; candidate `edb8c49` 0.400 %, 14 ms, ready 441–561 ms): idle CPU
at most +0.20 points of one core over the retained main baseline (+0.10 until Arc 20 slice 6; I34,
ADR-0054); input P95 at most 100 ms; the
selected agent's ledger ready within 1 s warm and 5 s backfill; no ledger re-read of unchanged bytes;
continuity verification at most 4 KiB per demanded unchanged transcript per refresh. `desk_comparison`
enforces them and fails by the limit's name.

**The bounded continuity check (Rule Jb).** Slice 1 measured one heard change with unchanged bytes
re-reading a whole 390,755-byte transcript (Rule Jc's whole-prefix proof). P2 is proved for Claude Code
2.1.303 and 2.1.312 (L1.5: `/compact`, exit, resume and a model change only append; one inode; earlier
bytes intact). For a harness whose append-only behaviour is proved natively, a refresh now proves the
same `(dev, ino)`, a length not below the consumed end, and the last `min(4096, consumed)` bytes before
it byte for byte; anything else rebuilds. The proof is per harness, in code, never configured:

| harness | proof | why |
|---|---|---|
| Claude Code | bounded tail (≤ 4 KiB) | P2 proved (L1.5) |
| omp | whole prefix | P2 not proved; L3.5 is the desk's. omp rewrites line 1 (its title slot) in place, same length, so P2 for omp is "line 1 keeps its length, every byte after it only appends" |
| opencode | SQLite snapshots | not a JSONL source |

**The accepted residual** of a proved harness: a rewrite of consumed bytes outside the last 4 KiB, same
inode, same or larger size, is not seen; the reading keeps the old record and adds what was appended,
in the same generation. A rewrite of the tail, a truncation, a same-inode truncate-and-regrow that
changes the last 4 KiB it had consumed, and a replacement all rebuild (a regrow that keeps that tail
is an append, the residual). The residual exists only because the harness was proved not to do it.

**The lane's change filter (Rule Lw).** Measured 2026-10-29 (SQLite 3.46.1, `/proc/self/fdinfo`): a
read-only connection to a WAL database opens the database read-only but its `-wal` and `-shm`
read-write; closing it raises a close-after-write on the `-wal`, a watched source — so every read by
the lane, and every Catalog read of the same database, dirtied the Card and a quiet database read
`stale 0s` forever (seen at slice 2's desk, reproduced in J47's step 6). The lane counts a modification, a create, a
remove or a rename as a change and **no access event, a close after write included**: a writer of
content always raises a modification. `watch.rs`'s own files keep their filter. Relevance is now a
source, an ancestor of one, or a direct child of a plan's `containers` (Claude Code's `subagents/`,
omp's Session folder and its folders) — the old "child of the last source" rule is gone.

**Three readers on one lane**: nothing new in the driver; the lane's boundary enum (`LaneError`)
keeps the ended lane, the watcher's start and folder failures and a reader's failure (by its
`LedgerReadError` variant) apart, and the shell decides by variant, never by text.

**Rule Ar — a source discovered while reading is armed before the reading is published** (slice 3,
round 2). A fork's ancestor is named by the fork's own records, so a cold read finds it *during* the
read; the plan the driver armed before that read cannot hold it. The driver's invariant — the watch is
armed before the bytes it covers are read, so a change after the arming is heard and one before it is
in the read — then fails for exactly the bytes the fork's own-scope facts depend on: both the Claude
Code and the omp reader completed a cold fork with the parent's relevance `false` before the read and
`true` after it, and a later parent change never invalidated the fork's facts. The rule lives in
`LedgerDriver::step`, the one place every reader passes through: after every successful read the driver
asks the reader's plan again; a plan that grew is armed at once; a `Complete` of a pass in which the
plan grew is **withheld** — its discovered sources were read before their arming — and the next pass,
a verification pass over unchanged bytes (Claude Code ≤ 4 KiB per source under Rule Jb; omp's whole
prefix, once, on a cold fork) over the armed plan, is the reading that is published. A plan that moves
in three consecutive passes ends as a retriable failure (`MAX_REARMS = 2`); a reading is never published
over a plan that did not hold still. The omp plan also names the places an absent ancestor can appear:
`sessions/`, **every existing slug folder** (the locator searches them all, so a parent created in an
existing sibling slug is heard) and the child's own slug folder, each as a container. There is no
accepted residual for sibling discovery: an ancestor that was `Gone` and reappears anywhere the locator
would find it invalidates the fork's facts, and until it does they read `unknown`, never a wrong number.

**The desk comparison's per-path accounting for SQLite** (slice 3, round 2). The arc requires the bytes
of the SQLite database, WAL and the model files by path; there is no tracer (no `strace`, and a custom
VFS or `LD_PRELOAD` interposer needs `unsafe`, which the workspace forbids). The instrument therefore
attributes **by exclusion**: the same window run on identical scratch copies, once whole and once with
one path excluded, and the difference of the thread's `rchar` is that path's. It is published per path,
labelled as a counterfactual, and its sum is cross-checked against the aggregate `rchar` less the
counting source's bytes.

## Addendum 2026-10-29 — slice 4: omp under the bounded check; an ownership proof is its own cost

**Status**: Accepted.

**omp is proved.** L3.5 (slice 3's desk) proved P2 for omp 18.13.1: resume, rename, compaction, fork and a
model change only append; one inode per session file; earlier bytes intact. omp therefore moves to the
bounded continuity check, and the table above reads:

| harness | proof | why |
|---|---|---|
| Claude Code | bounded tail (≤ 4 KiB) | P2 proved (L1.5) |
| omp | bounded tail (≤ 4 KiB) | P2 proved (L3.5, omp 18.13.1) |
| opencode | SQLite snapshots | not a JSONL source |

omp's accepted residual is Claude Code's: a same-length rewrite of consumed bytes outside the last
4 KiB — the title slot on line 1 included — is not seen, the reading keeps its facts and its
generation. Rule Ar's verification pass after a cold fork is ≤ 4 KiB per source for omp too, and the
desk comparison judges omp's refresh by the same 4 KiB limit.

**What the bound sees of a truncate-and-regrow.** A same-inode truncate-and-regrow is judged by the
same window as every other rewrite: when the file regrows past the consumed end and the last
`min(4096, consumed)` bytes before that end differ, the proof fails and the reading rebuilds; when
they are byte-identical, the regrow is an append and the residual above applies — same generation,
the old record kept, the new bytes after the consumed end read. A truncation below the consumed end,
a replacement (new `(dev, ino)`) and a rewrite inside the window always rebuild. Whole-prefix reads
are not restored to catch the residual: the proof is per harness, in code, and exists because omp
was proved not to do it (L3.5). Pinned by `a6_a_regrow_that_keeps_the_tail_is_the_accepted_residual`
beside `a6_a_tail_rewrite_a_truncation_a_regrow_and_a_replacement_rebuild`.

**Rule Fp — an ownership proof.** The slice-3 desk run (L3.4) failed its cross-check by exactly one
parent transcript: a fork's read re-read its parent whole to prove which records were copies, and
booked those bytes as the fork's content. Reproduced on the hermetic estate with the live fork pair.
Bytes of another Session's files read to prove ownership (Rule Fk, Rule Mo) are now
their own `ReadCost::ownership_bytes`, never content or verification. Each reader holds **one proof per
ancestor file**, shared by every Session it serves, with an epoch that moves on every rebuild of the
proof; a fork's generation moves when the proof's epoch does. A parent whose bytes are unchanged since
its last proof therefore costs a bounded check per fork read, never a whole read; a parent's own
Session read is not a proof (its fold keeps no record identities). The desk cross-check knows the
category: every byte is booked once (`content + verification + ownership == new + re-read`), content
never exceeds the new bytes and verification never exceeds the re-read ones.

## Amendment 2026-10-30 — slice 5: the drawn rows are demanded (ADR-0052)

**Status**: Accepted.

Rule 2 becomes: the selected agent first, then the `I`/detail subject, then — only while an immersive
list at M or wider draws them, with no overlay over the list — every agent row that frame's layout
places (attention copies and tree rows, quiet and shown Dead rows), top to bottom, each Card once.
Folded, scrolled-off and `d`-hidden rows, an S-wide list and the plain mode add nothing. Each demanded
Card keeps `REFRESH_MIN`, its watch plan and the unchanged-bytes rule; `ledger_efficiency`'s limits stay
the gate, and the desk reruns L3.4 with the wider demand.

A ledger failure or recovery raises a notice only for the selected agent or the open info overlay's
subject (ratified by the operator, 2026-10-31). A Card read **only because its row is drawn** fails
quietly on the row (`♥ ?`, `$?`) and `I` names the reason; a Card the shell never demanded keeps
today's notice. The row says unknown and `I` says why, so nothing fails silently.

## Amendment 2026-10-31 — slice 5b: an overlay keeps the list's demand (ADR-0053)

**Status**: Accepted.

Rule 2's "with no overlay over the list" is withdrawn: the demand is the open `I`'s subject, then the
list's selected agent, then — only while the list is immersive at M or wider — the agent rows the list
places beneath whatever overlay is open, computed exactly as the bare list. Opening or closing `I`, the
Finder or any overlay therefore abandons no cycle and re-names no Card: a first read under way
continues. Folded, scrolled-off and `d`-hidden rows, an S-wide list and the plain mode still add
nothing. The lane, the schedule and the failure-notice rule are unchanged.

## Amendment 2026-10-31 — slice 6 (ADR-0054, ruling I29)

`LedgerStep::InProgress`'s `total` is `Option<u64>`: `None` when the reader has no byte size for what it
reads (opencode reads rows). The driver sends `LedgerWake::Progress { card, generation, read, total }`
for each `InProgress` step of a Card for which no `Ok` reading was ever sent — at most once per chunk it
already reads, from the step's own numbers; no source is opened, read or stat'ed for it. The book keeps
it only on a `Pending` entry that holds no reading; an install, a lost lane or a dropped entry ends it.
Demand, schedule, gate and failure rules are unchanged.

## Addendum 2026-11-08 — Arc 21 slice 2: timing composition on the lane, and omp's continuity (C6)

**Status**: Accepted. The limits of this ADR are unchanged; the
desk's T9.8 rechecks them.

**Sources.** A demanded Card's sources are its Harness's native files (as before) **and** its event history
in the data dir's event root (`<program>-<session>.jsonl` and its archives). The lane thread owns both: a
`TimingInputs` beside the `LedgerReaders` reads each Card's history incrementally (`EventLog::read_session`,
bounded, the existing decoder, generations and order keys), normalises it to core's `TimingEvent`s and
composes the four timing stats from the reader's native evidence and that history (ADR-0049's addendum of
this date). No history file, no gather- or input-thread scan, no UI-side accuracy. Doctor runs the same
composition.

**Watching.** The watch plan is the union of the reader's plan and the Card's event file and event root,
armed before a reading that discovered them is published (Rule Ar). An event-only append marks the entry
stale and recomposes from the kept native evidence with no native re-read; an identical demand renewal reads
nothing.

**Validity.** A reading carries a `timing_revision` beside its `SourceGeneration`; the book installs an answer
whose `(generation, timing_revision)` is newer than the held one. Rule Lc, owed acknowledgements, stale-answer
rejection, deselect/reselect, recovery and bounded shutdown are unchanged.

**Event history: order, coverage, reset.** The per-Session cursor is keyed by *generation* with the file's
identity (device, inode) and the spawn-run tail, so a rotation's rename continues at its offset. Delivered
events keep their whole `order_key` — `(generation, run head, pid offset, line)` — and the history is **inserted
in key order**, never appended (a pid-inverted line delivered in a later read sorts before an earlier one of its
run), so a read split anywhere equals a one-shot read. Coverage is state, carried to the composition: every
skipped line and every lost generation (absent between the oldest and the live one, or a file once read now
gone — the live generation is the highest archive + 1, so a deleted newest archive shows as a changed identity
and a vanished one) makes opencode's waiting `Partial` (`missing hook history`) for as long as the cursor is held;
a replaced or truncated file — the live one **or an archive** — and a deleted newest archive void **every**
generation's cursor: the step answers `restarted` with no events and the cold cursor, and the next steps replay the
**whole Session** from zero (a new incarnation), so an unchanged archive's events, waits and skipped lines are
replayed with the changed file's exactly as a cold read of the same files reads them (an incremental read equals the
cold read; per-generation stores replacing one generation were the rejected alternative). The only surviving state is
the identity of a file this cursor read that is now gone: its content is unrecoverable, so it stays counted as a lost
generation (a cold start cannot know it — the named residual). A pruned head is not a hole (the first-line rule
covers it), and no history is composed until a replay is complete: the entry keeps its last installed reading, stale. Claude Code
needs no coverage state: a lost hook line leaves an execution unmatched, which reads `Estimated`, never `Exact`.

**The opencode family read** stays inside the reader's one bounded `Build` per root: after the root's own phases,
breadth-first discovery by `session_parent_idx` pages (`FAMILY_PAGE` 64, `MAX_FAMILY_MEMBERS` 256, a bound reads
model and tool `Partial`), then each member's indexed message and part pages. Every discovered id and row is
charged to the step's budget as `content_bytes` and resumes at a stored cursor; the whole family shares the root's
`data_version` proof — a moved version, a child inserted, deleted or reverted between steps, restarts the whole
build (the cap `MAX_RESTARTS` and the identity check at `Done` are unchanged) — and no other Session's rows are
scanned. A proved root's ownership covers its children; an unproved root leaves the family unknown.

**Accounting.** Event-log bytes and opencode's descendant rows are `content_bytes`; event-file identity checks
and continuity re-reads are `verification_bytes`; only ancestry proofs are `ownership_bytes`.

**omp continuity (C6): the bounded check stays.** omp 18.18 rewrote a live session file once (D4 O9): the
header gained `title`/`titleSource` and six earlier assistant lines gained `"errorId":0`. Every byte after
the first rewritten line shifts, so the 4 KiB window ending at the consumed offset differs and Rule Jb rebuilds
— a new generation, never an append read over shifted bytes. Proved over D4's own bytes (the s04b snapshot,
then the final file written over the same inode) by journey J56 through the real lane and by the reader's
inline tests. The residual is unchanged: a same-length rewrite wholly before the last 4 KiB.

## Amendment 2026-11-13 — Arc 22 slice 4's desk (OP-14): the comparison's seats are symmetric, and its verdict depends on a calibration

**Status**: Accepted.

`desk_comparison` observed its two seats asymmetrically: only the candidate's was settled (`Observe::Ledger` and the walk of every drawn row), the baseline's was not (`Observe::TickTrace`), and the gate's still-window
CPU compares them; the baseline measured against itself missed the +0.20 limit (+0.667 plain, +0.333 immersive, the desk). The instrument is corrected and no limit relaxes and no window shortens:

- **Both seats are settled alike** (`Observe::Ledger`, `Settle::EveryDrawnRow`). The retained baseline (`main` at `4635f4cf`) carries the ledger and its `I` overlay, so the walk is defined for it.
- **A calibration is part of the gate.** The baseline binary runs in both seats over the same estate, `RUNS` and length, and must meet every limit `limit_violations` judges; the standing ignored control
  `desk_calibration_the_gauge_passes_a_binary_against_itself` runs it, and `desk_comparison` runs it first and withholds its verdict, naming the misses, when it fails. The standing control needs the baseline
  binary alone (`$AGENTLEMANCER_E2E_CANDIDATE_BIN` is neither required nor read).
- **Both seats walk the same selected-Session protocol.** The first tree Card of the three-harness fixture estate is omp's, which the instrument cannot append to; each seat demands **the first tree Card whose
  Session the instrument can mutate** (read from the cockpit's own `I`; a frozen estate is observed and never written), and the sweep restores the selection to it. No limit changes and no window shortens.
