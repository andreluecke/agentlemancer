# ADR-0049: The session ledger — what a Session has spent and done, read from the Harness's own files

**Status**: Accepted; amended 2026-10-28, 2026-10-29, 2026-11-06, 2026-11-08 and 2026-12-06
**Date**: 2026-10-28
**Amends**: nothing. ADR-0002's detection channels and ADR-0029/0041's Done and attendance are
untouched: the ledger is information, never a state.

## Context

Arc 20 (I7, I13, I19) needs each agent's level (turns), health (context left), gold (cost) and
stats (tool calls, tokens, cache, reasoning, model, model and tool time), in both themes,
efficiently. agentlemancer today reads a Claude transcript only in 64 KiB head and tail windows for
the Catalog and titles (`claude_code.rs:306`) — not a ledger (M14).

What Claude Code records (measured on redacted native cuts):
per-request `message.usage` (repeated across a request's streamed records — M2), no context window,
`tool_use` blocks, `system/turn_duration`, and a `cost-state` checkpoint written at exit whose
`startTime` stays the same across a resume (cumulative) and whose `modelUsage` includes the
Session's subagents.

## Decision

1. **Typed facts with a quality** (`agentlemancer_core::ledger`): every fact is `Exact`,
   `Estimated`, `Assumed`, `Partial`, `Unknown(reason)`, `Pending`, `Stale`, `NotApplicable` or
   `NotYetObserved`, with its source; integer tokens and counts, checked; **money and time as exact
   decimals** (`Decimal`, `Usd`, `Span`): a native `totalCostUSD` or `totalAPIDuration` is kept to its
   recorded digits through the fact and the checkpoint to `I`, nothing in the data path rounds, a
   positive value is never zero and a formatted word never reads `0` for one (`<$0.01`, `<1 ms`), and
   `I` shows the raw digits beside the formatted value; a negative, non-finite or unrepresentable
   (too large or too fine for 128 bits / 38 places) number is `Unknown(malformed record)`, and a
   total with a missing part is never exact (Rule F+). The reason words are fixed: `unsupported
   format`, `unreadable source`, `malformed record`, `not recorded`, `price unavailable`,
   `window unavailable`.
2. **A narrow read-only port beside `HarnessAdapter`**: `LedgerReader { harness, read, forget }`
   with an owned `LedgerRequest` and `LedgerStep`, and its own `LedgerReadError` (`Absent`,
   `Unreadable { retry }`, `Malformed { line }`, `Unsupported { line }`; `retry()` and `reason()`
   structural). `HarnessAdapter` gains nothing. A Harness without a commissioned reader reads
   `not yet observed` and is never demanded.
3. **Source precedence for Claude Code**. Every counted number and identity is read
   by **Rule Op**: absent → `not recorded`; a wrong JSON type → the line is malformed; a negative,
   fractional, beyond-`u64` or overflowing number → `malformed record`; a recorded zero stays `0`.
   Nothing is defaulted to zero and no record is dropped for lacking an identity. **Rule St**
   applies the same discipline to the containers a fact is read through: a record's `type`, a user
   or assistant record's `message`, `origin` and `origin.kind`, `promptSource`, `content` and a
   block's `type` — absent leaves the facts it would feed `not recorded` (an assistant record with
   no `message` says nothing of its usage or tools; an unmarked user record with no `content`
   cannot be classified as a turn), a request with no `message.model` keeps its recorded tokens
   (attributed by `message.id`) and only its cost and model are `not recorded`, and another JSON
   type is the line's own malformation. A record with a missing or wrong-typed structure is never
   read as an empty one. **Rule Mk** reads the complete marker set — `isSidechain`, `isMeta`,
   `isCompactSummary`, `isApiErrorMessage` — together with `type` and `sessionId` of **every** record of
   the main transcript and of every subagent transcript, with no short-circuit between them and
   before any ownership, classification or ignore decision: a wrong-typed one is the line's
   malformation whatever the record is (API error, synthetic, sidechain, ownerless, foreign-owned,
   tool result, any `type`). The implementation and the independent oracle state this one contract.
   - turns — human prompts (`origin.kind: human`, or `promptSource` `typed`/`sdk`), deduplicated by
     uuid; command, notification and interrupt records and tool results are not turns; an unmarked
     prompt-like record makes turns `unsupported`;
   - usage — one per `message.id` (its last record in the first file holding it); subagent
     transcripts count toward the Session's spend and tools (their tokens make totals estimated);
     records of another `sessionId` count for nothing (a fork never adds its ancestor's work);
   - the checkpoint is a **proved covered-prefix boundary** only when every own checkpoint shares a
     numeric `startTime`, no message straddles it, its numbers are finite and non-negative,
     `hasUnknownModelCost` is the boolean `false` and `modelUsage` is an object of objects; then
     cost = the checkpoint (exact) or the checkpoint plus the priced tail (estimated); without a
     checkpoint, the priced usage (estimated); an unpriced tail message or an unproved or
     unattributable boundary → unknown, the checkpoint kept inspectable. **For a subagent's usage the
     boundary is proved per message, over every fragment of its id** (a message is written more than
     once while it streams, and a subagent may append to one it already wrote): covered only when
     its **latest** fragment's timestamp is before the main transcript's last timestamped record
     before the checkpoint; tail only when its **earliest** is after the main transcript's first
     timestamped record after the checkpoint; anything else — a fragment on each side, no
     resumption yet, between, equal, unstamped — is unattributed, which makes the combined totals
     unknown while the checkpoint stays inspectable. A message that straddles the boundary is never
     charged again: whether the checkpoint holds the later fragment's delta is not provable. The
     earlier "launched before the checkpoint" rule lost a request a subagent wrote after it, and
     the first per-message rule (the last fragment alone) charged a covered message a second time
     when a fragment was repeated after the main transcript resumed; a launch and a last stamp are
     not coverage boundaries for usage. The boundary is structural: L1.5's controlled timed turn
     with a subagent proves or refutes it (P1);
   - context — the latest completed request's input + cache read + cache write, invalidated by a
     later `compact_boundary`; **the window is ASSUMED to be 1,000,000 tokens for every Claude
     model** (I9): Claude Code records none, only a status-line command could learn it (non-goal
     5); results can be off, and Claude Code is the ground truth — stated beside
     `CLAUDE_ASSUMED_WINDOW`, in `I` (`*` and the note), in doctor and in the README;
   - model and tool time — the checkpoint's `totalAPIDuration`/`totalToolDuration` only when nothing
     follows it; turn time — Σ `turn_duration`; never one derived from timestamps or from another.
4. **A reviewed, versioned price table** (`agentlemancer_agents::prices`, version `2026-10-28`):
   provider/model/tier rows whose rates are evidenced to the record's digits by Claude Code's own
   `modelUsage` (`claude-sonnet-5`, `claude-haiku-4-5-20251001`); an unmatched model, tier or
   component is `price unavailable`, never a guessed rate; a message is priced only from recorded
   operands (a refused or absent counter is `malformed record` / `not recorded`, not a price); no
   network.
5. **The book** (`LedgerBook`): memory only, keyed by harness-qualified `CardId`, lent to the UI
   through `CockpitFacts`. **One validity epoch** for demand, invalidation, acknowledgement and
   failure: an entry's floor is `(the request that created it, the highest lane epoch heard)`; an
   answer carries what it was begun under and installs only at or above both floors, and not
   below the newest generation held (Rule Li, errors included). A renewed demand is not an
   invalidation; a source change heard makes the current facts `stale` **at once**, and only an
   answer begun after it clears it — even with identical totals. **A cycle of reads** (a cold build or
   a chunked verification is several reads) **carries the validity stamped when it began**: a change
   heard between its chunks drops its settling answer and schedules the next cycle, which re-proves
   the whole consumed prefix; a rebuild under way marks the held reading stale without raising the
   floor **and owes an acknowledgement**: every transition that moves an entry away from what an
   installed answer showed (a heard change, a rebuild, a deselect and reselect, a renewal without a
   watcher) has a settling answer that is always delivered, identical totals and epoch included
   (ADR-0050 decision 6). A failure makes the current facts
   unknown at once and keeps the last reading under `last read`; a lane that ends leaves no
   reading current (held readings stale, unread entries unknown). An entry is dropped when its
   Session is no longer listed (in the Catalog or a Card). `reconcile`, `plan` and the event fold
   take no ledger value.
6. **First consumer** (Q17): `I` shows every fact with quality, source, coverage, reason and raw
   precision for a Session selected on any supported info surface — an agent, or a Finder row,
   **Raised, Buried or Catalog-only** (demand is resolved from the Catalog as well as from Cards,
   and reading a ledger never Raises a Session); `gent doctor` has a `== Ledger ==` source row per
   harness and a compact row per tracked Claude Code Session. Today's words otherwise; no row,
   detail or Finder-table change.

## Consequences

- The same fact set serves both themes (slice 4 adds rows and the plain words).
- Notices only on a source's failure and recovery transitions.
- Residuals for the operator's calibration after slice 1: `claude-opus-5-5` and `claude-sonnet-5-5`
  have no evidenced rate (their cost reads `price unavailable`); whole-prefix continuity verification
  cannot meet the provisional ≤ 4 KiB logical-verification limit (ADR-0050); L1.5's live capture
  proves or refutes the checkpoint, identity, timing and subagent-timestamp claims on 2.1.303+.
- macOS is unverified this arc; the ledger is file reads, so no macOS-specific path is added.

## Addendum 2026-10-28 — slice 2: the opencode reader

**Status**: Accepted. omp still reads `not yet observed` (until the next addendum).

opencode 1.18.29 records its ledger in SQLite (`opencode.db`, measured on the redacted native
cut): a `session` row with its own cumulative `cost` and
`tokens_*` columns; `message` rows (JSON `data`: role, `providerID`/`modelID`, `tokens`, `time
{created, completed}`); `part` rows (`tool` with `state.time {start, end}`, `step-finish` with tokens
and cost). Session totals equal Σ assistant message tokens and Σ step-finish tokens on every cut
session (M3: "message/step-finish repeat usage"), and a message's `tokens.total` is input + output +
reasoning + cache read + cache write.

1. **Totals are the session row's**, source `session row`: cost, input, output, reasoning, cache read,
   cache write, exact as recorded (`Decimal::from_native` keeps `0.024387522000000002`; a local model's
   recorded `0` stays exact `0`). A `message` or `step-finish` copy is never added. Child sessions
   (`parent_id`, task-tool subagent runs) are never added either; while one exists the totals read
   `partial` (unproved whether opencode rolls them up — ABSENT on the cut). **Ownership is proved by
   opencode's event history or it is unknown** (operator's ruling, 2026-10-28): `Session.fork` (1.18.29
   `session.ts:691-725`) copies every message with its original `time.created` and every part into
   the new Session under fresh ids, writes no `parent_id` and no reference to the origin, and opencode's
   projector adds each copied `step-finish` to the fork's row — so the row counts the ancestor's work,
   and nothing on a row says which messages are copies. **No timestamp, id stamp, tolerance or
   reconciliation is proof of a message's origin** (a copy of a message the origin created while the
   fork ran is dated after the fork and carries an id minted in the same millisecond; a clock that
   stepped backwards dates an own message before its Session; the sum of all `step-finish` parts equals
   the row whatever the partition). The one native identity is the `message.updated.1` history in the
   `event` table (index `event_aggregate_type_seq_idx`): every site that creates an assistant message
   writes it in progress and the process that holds it updates it again, no call updates a stored
   assistant message (`summary.ts:126` refuses any role but `user`), and `Session.fork`'s clone is one
   event under a fresh id — audited over the v1.18.29 sources. An assistant message with **two or more**
   events whose **first** is in progress is **proved own**; every other (one event, none, a first event
   already complete) cannot be told from a copy. The Session-owned facts — the five token totals, cost,
   tool calls, tool time, assistant time — are exact only when **every** assistant message is proved
   own (or there is none); otherwise **all** of them read `unknown · unsupported format`
   (`malformed record` for an unreadable event row) and `I` says `ownership: ownership not proved for
   <k> of <n> assistant messages (a fork's copy cannot be told from the Session's own work)`. No
   partition is attempted. A fork that copied any assistant message, a Session older than event
   sourcing and an own message before its second event therefore read unknown; the conversation facts
   (turns, context, model, window) are unaffected and a fork's copied messages stay in them.
2. **Reasoning is beside output**, proved by `tokens.total`; `I` says so.
3. **Active conversation** (`session.revert`): messages before `revert.messageID` are active. **One
   accepted human prompt is one turn, whatever its parts:** an active user message is a turn when it
   has at least one non-synthetic `text`, `file` or `agent` part (a typed prompt, an attachment-only
   prompt, an `@agent`-only prompt) and no `compaction` part; a message with only synthetic parts, a
   `compaction` message or one with no part yet is not; a part of any other type (`subtask`, `tool`, a
   future one) or a present non-boolean `synthetic` (`null` included: only an absent key is absent) makes `turns` unknown — never a narrowed count. Context and
   model are those of the latest active, non-summary assistant message, the context from its model's
   latest `step-finish` (input + cache read + cache write) and **unknown** after a selected model change,
   a compaction or a partial revert until a request under the new generation completes.
4. **Timing with its own scope** (M3): `tool time` = Σ of each tool part's own interval (not wall
   time; `partial` while a tool runs); `assistant time` (a new fact for every harness) = Σ of each
   completed assistant message's created → completed and how many, tools inside included; `model
   time` and `turn time` are `not recorded`. Never assistant time minus tool time.
5. **The window**: the effective `provider.<p>.models.<m>.limit.context` of opencode's config layers,
   read with `jsonc-parser` (the operator's ruling) in **opencode's own dialect only** — comments and
   trailing commas, every other `jsonc-parser` option written out and off (loose keys, missing commas,
   single quotes, hex, unary plus, bare decimal points, `NaN`/`Infinity`, JSON5 escapes), one parse
   configuration for every file layer and `OPENCODE_CONFIG_CONTENT`; any parse error is `window
   unavailable` with its reason, as opencode itself rejects the file — overrides the models.dev catalog cache
   (`<cache>/opencode/models.json`), matched by the recorded `(providerID, modelID)` pair. The layer
   order is **measured** (opencode 1.18.29, `opencode debug config`, one value per file, the winner
   removed and repeated; `config-precedence.json`), lowest to highest: global `config.json` <
   `opencode.json` < `opencode.jsonc`; `$OPENCODE_CONFIG`; the project's `opencode.json` < `.jsonc`
   from the git root (outer) to the Session's folder (inner wins); each `.opencode/opencode.json` <
   `.jsonc` **innermost directory first, so the outermost wins**; `~/.opencode`; `$OPENCODE_CONFIG_DIR`;
   `$OPENCODE_CONFIG_CONTENT`; the managed directory; `$OPENCODE_DISABLE_PROJECT_CONFIG` (`true` or
   `1`) drops both project walks — the project files and the project `.opencode` directories
   (`config.ts:420`, `paths.ts:22-36`) — from the lookup and the watch. Layers merge deeply (a layer naming the model
   without `limit.context` keeps the lower one); an effective `0` is no limit and consults no catalog.
   A broken or unreadable layer or catalog, no entry or no model: `window unavailable`, the cause
   named in `I` (`WindowMiss`). Never another provider's or model's window.
6. **Sources** gain `session row`, `message rows`, `tool parts`,
   `opencode config`, `models.dev catalog cache`; doctor's opencode row is `reader opencode-sqlite 1`
   with one compact row per tracked opencode Session.
7. **Reads are bounded multi-step builds.** No step reads more than its budget plus the larger of one
   row and 4 KiB — database rows, config layers, the inline config and the catalog alike: side files
   are read by `stat` and budgeted slices carried across steps, never whole (a per-file size cap is
   not a per-step budget). Steps hold one idle read-only connection and are proved consistent by
   `PRAGMA data_version` (another connection committed to the same file → restart) — while the
   connection is held, the SQL phases only; a commit during the later Side phase (config layers and
   catalog, no connection) is not the reader's to detect: the lane drops that answer as `OlderEpoch`
   (ADR-0050 decision 3) and reads again. A **replacement**
   during a build is a different transition: `data_version` is per connection and per file, so the old
   connection is dropped and a new one reads the new file; a finished build is `stat`ed again before
   it is published, and only the replacement's own reading ever is.

Consequences: opencode's remote (`.well-known`, account) layers and macOS managed preferences are
invisible to an observer and not read; its four configuration variables are read from the
**cockpit's** environment, which is opencode's only when both started from one shell. L2.5's live
protocol compares the effective window with opencode's own (`opencode models local --verbose`) on
the development machine (P4). Slice 1's decisions are unchanged.

The ownership rule's price (item 1) is accepted: opencode Sessions older than its event history
(four of the six on the cut) and a fork's totals read `unknown` rather than a number the Session may not
own; while an own assistant message has only its first event (the opening of a request) the owned facts
read `unknown` until its second arrives. The proof is audited on v1.18.29; a different opencode that
updates a stored assistant message by another path is a new review, not a silent assumption.

### Ruling 2026-10-29 — SQLite's coordination file is not a write to harness data

Opening a WAL-mode database read-only makes SQLite create or update the `<db>-shm` shared-memory
coordination file when it is absent or stale; there is no read-only way to read committed WAL frames
without it. **The operator ruled (F-5) that this is not a write to harness data and is permitted, for the
ledger's reader and the pre-existing Catalog alike.** The boundary stays exactly this: the database file and
its `-wal` are never written (not by a pragma, a checkpoint, a migration, a copy, an index or a
`VACUUM`), and the open is never `immutable=1` (it ignores the WAL and would show a committed
state that is not the database's). Nothing else of opencode's is created or changed.

Measured 2026-10-29 (SQLite 3.46.1, read-only URI open of a copy of a WAL database with committed,
uncheckpointed frames and no `-shm`): after one `SELECT`, `-shm` existed at 32768 bytes; the SHA-256 of the
database file and of the `-wal` were unchanged. The same independent probe reproduced it through the
public reader. `docs/PRINCIPLES.md`'s prime-directive text names this ruling (coder item). The acceptance
test A2 keeps asserting that the database and the WAL are byte-identical after every read; it does not
assert the absence of an `-shm`.

## Addendum 2026-10-29 — slice 3: the omp reader, and a fork never adds its ancestor's work

**Status**: Accepted. Every Harness now has a
reader; nothing reads `not yet observed`.

**omp** (18.x, measured on the redacted native cut O1–O7)
records a Session as `<agent_dir>/sessions/<slug>/<ts>_<id>.jsonl` plus its subagents' files under
`<ts>_<id>/`, each line a record: assistant `message`s with `usage {input, output, cacheRead,
cacheWrite, totalTokens, cost {…, total}}`, `provider`, `model` and `stopReason`; `toolResult`s, some
with `details.wallTimeMs`; `model_usage` records (separate priced requests); `compaction` and
`model_change` records. The reader (`omp/ledger.rs`, reader name `omp-session 1`) decides:

1. **Turns** are main-file user messages with `attribution: user`; `agent` (a task handed to a
   subagent) and every `toolResult` are not; any other attribution is `unsupported format`.
2. **Spend is omp's own** (`usage.cost.total`, exact, a recorded zero `0`), with tokens and tool calls,
   over assistant messages and `model_usage` records of the main and subagent files (omp's own
   `--warn-cost` counts "the session's spend, subagents included"). No reasoning count is recorded.
3. **Context** is the latest completed request's input + cache read + cache write (M4: 22,341),
   invalid after a `compaction` or a `model_change` to another provider/model until a request
   completes; the model is the latest request's, by full provider/model.
4. **The window** is `models.yml`'s custom `contextWindow` (read with `yaml-rust2`, the operator's
   2026-10-28 ruling) over `models.db`'s `model_cache` (read-only SQLite, the slice-2 rules), by full
   provider/model; versioned cache rows must agree (amended 2026-12-06: the newest row decides);
   unmatched, unreadable, malformed or disagreeing is `window unavailable` with its cause, and a
   malformed custom file blocks the cache.
5. **Timing**: tool time is Σ `wallTimeMs` (exact when every tool result has it, `partial` when some
   do); the assistant `duration` and the `timestamp`→`completedAt` pair have no proved scope (M4), so
   model, assistant and turn time read `not recorded`. L3.5 captures them for a later decision.

**A fork never adds its ancestor's work** (the operator's ruling of 2026-10-29, after the L1.5 live
check found Claude Code 2.1.312's `--fork-session` copying 40 of the parent's 47 uuid-bearing records
into the fork re-stamped with the fork's `sessionId`, and the fork's `cost-state` carrying the
parent's whole cost). Ownership is by identity, ADR-0012's authority:

- **Claude Code (Rule Fk).** The Session's candidates are the Catalog's own (a foreign `session_id` in
  the first 32 records); one whose transcript holds the Session's first uuid-bearing record is its
  ancestor (Lineage's first clause); every record whose `uuid` that transcript holds is the ancestor's.
  A fork's `cost-state` is an **inherited** checkpoint, shown in `I` as such and never its own spend;
  its own spend is the price table's estimate of its own records. An unreadable candidate, a candidate
  **with no file**, two ancestors, a message with fragments on both sides or a counted record without
  a uuid leave every own-scope fact `unknown` with the `ownership:` line — the same rule as omp's gone
  parent. A Session that names no other Session, and one whose every named Session survives and shares
  none of its records, read as before. Lineage's `rooted_here` is not borrowed: it decides whether a
  *Card* is hidden (ADR-0012), and a named Session with no file is not evidence that the records naming
  it are the Session's own — a fork whose parent Claude Code reaped is, byte for byte, a Session with a
  resumed process's id (C1 names `8976206b…` on 467 records, the live fork its parent on 40, in the
  same shape). The consequence — a Claude Session whose named predecessor is gone reads its own-scope
  facts `unknown` where slice 1 read them whole — is the operator's to rule on (R2).
- **omp (Rule Mo).** The header's `parentSession` names the ancestor; a record whose `(id, parentId,
  timestamp)` the ancestor's files hold is the ancestor's (omp's 8-hex ids alone collide at estate
  scale). A named ancestor that is gone, outside `sessions/` or unreadable leaves the owned facts
  `unknown`.
- Turns of a fork are its own for Claude Code and omp (the ruling); opencode's stay slice 2's count
  over the active conversation (for the operator).

## Amendment 2026-11-06 — one set of timing stats for every Harness

**Status**: Accepted.
**Amends**: decision 3's "model and tool time — … never one derived from timestamps or from another";
slice 2's decision 4 (opencode `assistant time`, `model time` and `turn time` `not recorded`); slice 3's
decision 5 (omp model, assistant and turn time `not recorded`, tool time Σ `wallTimeMs`).
**Evidence**: measurements of 2026-11-05, one per Harness (Claude Code 2.1.312, opencode 1.18.29,
omp 18.16.0), read-only over the operator's estate.

The ban on derived times rested on four reasons. Measured per field, each is a property of a
particular stamp, not of stamps: overlap is a matter of definition (union against sum); a stamp's
scope is now proved per field (omp's `timestamp` + `duration` is one request on a monotonic clock;
Claude Code's `api-request` → last `requestRef` block sums to 99.1–99.7 % of its own
`totalAPIDuration` over 14 Sessions; omp's record-level stamps are write times up to 60 s late and
stay unused); waits inside a turn are separable; and native durations use `Date.now()` too, so a
clock step is a residual of every source.

**T1 — four stats, each wall and busy.** `LedgerFacts` carries `turn_time`, `model_time`,
`tool_time` and `waiting_time`; `assistant_time` is removed. Each is a wall clock — the **union** of
its intervals — and, for model and tool time, a **busy** total — their **sum** — drawn in brackets
only when it differs: `tool time 4m 10s (busy 9m 02s)`. The scope is the Session's tree: its main
file, its subagents and its background jobs, minus a fork's copies (Rules Fk, Mo, Oo). An interval
is read only from a field whose meaning is proved (the evidence's recipes); a value from a native
duration is `Exact`, one from paired stamps `Estimated`, one with an interval lost `Partial`. The
stats are **not a partition** — Claude Code starts a tool while the model still streams — so no
share, percentage or remainder is drawn and none is derived from another.
- **Turn time**: from a **human** prompt accepted to the agent going idle, waits included.
- **Model time**: model requests in flight, request start → stream end.
- **Tool time**: tool execution, start → result; the human-answer tools (AskUserQuestion, opencode's
  `question`, omp's `ask`) are waiting time, and a subagent-running span (Agent, `task`) is out of busy
  because its subagent's own requests and tools are counted.
  A permission wait that falls inside a tool's interval (opencode, omp) is subtracted from it where the
  waiting stat holds the wait's own interval — the tool's figure is then `Estimated` — and stays inside
  it where it does not.
- **Waiting time**: within turns, a human answer awaited — a permission prompt, an ask or question
  tool, plan approval, an MCP elicitation.

**T2 — a tool that only waits for the agent's own background work is no tool time** (omp's `wait`):
the jobs it waits on are counted themselves.

**T3 — a turn has segments.** A wake after idle by the agent's own background result or a peer message
is another segment of the turn it belongs to; the idle gap between segments is never turn time.

**T4 — Claude Code's hook reporter carries the tool's identity and duration.** The event-log v1
record gains three optional fields, add-only (a one-way door, reviewed as one): `tool_use_id`,
`duration_ms` (PostToolUse / PostToolUseFailure, execution only — Claude Code excludes permission and
PreToolUse time) and `agent_id` (a subagent's event). An older record without them stays valid and
reads as before. Claude Code's tool time uses `duration_ms` per tool where the log holds it and the
paired-stamp recipe otherwise; it is `Exact` only when every tool had a hook record.

**Per Harness** (recipes and quality in the evidence):

| | Claude Code | opencode | omp |
|---|---|---|---|
| turn | per turn [start, `turn_duration` stamp], background-span records left out; no record → [start, last record], estimated | user `created` → last assistant `completed`, synthetic, background, compaction and subtask prompts skipped, mid-turn prompts merged | human prompt → last `completedAt`, tool result or `session_exit`; end estimated |
| model | per request [`api-request`, last `requestRef` block], estimated; the checkpoint's `totalAPIDuration` is busy, exact, when it covers the reading | assistant `created` → stream end, estimated | `[timestamp, timestamp + duration]`, exact; an aborted request is lost (partial) |
| tool | hook `duration_ms` (T4), else [tool_use, tool_result] minus PreToolUse hooks, estimated; background [launch, task-notification] | tool part `start` → `end`, exact | `startedAt` → result `message.timestamp` by `toolCallId`; background jobs' `durationMs` |
| waiting | per turn (stamp gap − `durationMs`), exact | `question` parts, exact; permission asked → replied edges of the TUI plugin, estimated | `ask` intervals, exact; permission approvals unread (off by default) |

**Corrected**: Claude Code's turn time no longer sums every `turn_duration`: a record written after
pending background agents finish spans the whole background wait from the first turn's start and
overlaps the per-turn records (27 % of one fixture's sum counted twice).

**Words.** Plain: `turn time`, `model time`, `tool time`, `waiting time`, `busy`. Immersive (operator,
2026-11-06): `in service` (turn), `pondering` (model), `handiwork` (tool), `awaiting` (waiting),
`busy` unchanged.

**Residuals**: a request or tool interrupted before its end record is lost (`Partial`); omp permission
waits stay inside tool time while approvals are off; turns before a Harness version that writes the
needed field (Claude Code `api-request` < 2.1.301, opencode Sessions imported before its 2026-10-19
migration) read their stat `Estimated` by the fallback or `not recorded`; clock steps distort every
`Date.now()` interval, native or derived.

## Addendum 2026-11-08 — Arc 21 slice 1: Claude Code's background-agent aggregate (Rule Tb)

**Status**: Accepted. **Evidence**: the desk captures' D1 (Claude Code 2.1.312) and Arc 20's fixture
C1.

Slice 1 changes one reader rule and nothing else of this ADR: Claude Code's turn time is still a sum
of its own `system/turn_duration` records (`FactSource::TurnRecords`, the same types), but the
aggregate a background agent leaves behind is no longer added to it. **Rule Tb** (derived from D1 and
C1; no tolerance, no gap timeout, no pending-count-only drop, no line numbers): a record whose
`pendingBackgroundAgentCount` is not ≥ 1 that follows a maximal run of records whose count is ≥ 1
is that run's closer. It is the aggregate — left out — when its interval `[stamp − durationMs, stamp]`
contains the interval of every record of the run; an ordinary turn when it begins at or after the
end of every one of them; otherwise, or when a stamp is missing or a copied record's `durationMs` is
missing, it is left out and an otherwise known total reads `Partial`, never a smaller `Exact`. An
own record's absent or refused `durationMs` or pending count is no such case: Rule Op's operand
validation runs first and makes the whole total `Unknown`. D1: 216 210 → 145 659 ms over 16 records;
C1: 7 339 292 → 5 346 455 ms over 59. A Session with no background agent reads exactly as before.
The decision runs at the end of the fold over all records, so chunk, append and rebuild boundaries
cannot change it. An aggregate also covers its closing notification turn's own time, which has no
record of its own; under the sum that time goes with the aggregate, and slice 2's wall recipe
covers it.

**Workflow marker (operator ruling D9).** D1 holds no workflow deferral, so slice 1 does not
classify one. A `turn_duration` record carrying a `pendingWorkflowCount` key with any non-null value
makes the Session's turn time `Partial`, never `Exact`, and nothing is left out on that account.
`Unknown` stays `Unknown`. The behaviour is pinned by constructed records that say they are
constructed; they are not evidence of a workflow's native shape.

**Residuals (named, never claimed ordinary or exact by evidence).** Swarm and detached-tool
deferrals have no known marker and no native sample. Slice 1 cannot tell a Session that holds one
from one that does not, so an `Exact` turn time is not evidence that none is present, and whatever
record such a deferral leaves is summed as Rule Tb finds it. Their native capture on the desk
machine's Claude Code and the classifier's extension from it are a landing gate of slice 2.

## Addendum 2026-11-08 — Arc 21 slice 2: the four stats as built, the recipes, and T4's exact wire

**Status**: Accepted. **Implements** the
amendment of 2026-11-06 without replacing it; **amended to the evidence** by the operator's rulings of
2026-11-08 (A–D). **Evidence**: the desk captures D1–D5 (Claude Code
2.1.312, opencode 1.18.29, omp 18.18.0), committed under `crates/agentlemancer-agents/tests/fixtures/`
(`claude-ledger-d1`, `claude-ledger-d5`, `opencode-d3`, `omp-d4`).

**Types.** `LedgerFacts` carries `turn_time` and `waiting_time` (wall only) and `model_time` and `tool_time`
(wall and busy); each component is a `TimeComponent` — a `Fact<Span>`, its `FactSource` and its reasons
(`missing hook history`, `native interval incomplete`, `ownership unproved`, `permission waits unobserved`,
`advisor interval unavailable`). `assistant_time` and `TurnTime` are removed. Intervals are folded by the pure
algebra of `agentlemancer_core::ledger::timing`: wall = union (touching and overlapping merged), busy = Σ over
distinct execution identities, exact decimals, checked arithmetic; invalid evidence is `malformed record`,
never clamped. Readers hand native evidence; one composition (`compose`) adds the event history and yields
the four stats, on the lane and in doctor alike (ADR-0050's addendum of this date).

**Standing and the quality rule.** Ownership and absence are a *standing* the reader gives a stat's evidence, ranked
above every interval in it: `Unowned` (any ownership miss — Rules Ou, Fk, Mo; the Reason today's owned facts carry)
reads `Unknown` with `ownership unproved` for **all four** stats of a Session, `Unobserved(reason)` reads
`Unknown(reason)`; `compose` never decides ownership and never overrides it (no clipping, hook refinement or coverage
bound reaches a stat with a standing). Below the standings, per component and in this order: invalid evidence is
`malformed record`; lost evidence with **no usable execution** is `Unknown(not recorded)` carrying the lost reasons,
never a `Partial(0)`; lost evidence beside a usable execution, or a *bound* the source declares (omp's unobserved
permission waits, opencode's event-history gaps), is `Partial` (a bound over nothing: `Partial(0)`); an interval
from paired stamps is `Estimated`; otherwise `Exact`, an empty complete set `Exact(0)`.

**Claude Code — Rule Ta replaces Rule Tb and the workflow marker.** Turn starts are human prompts (the
`turns` classifier, or `turnOrigin: human`), other prompt-bearing records (`turnOrigin` other than human,
2.1.312 peer messages carrying `<teammate-message`) as segment starts, and dequeues. An own
`turn_duration` whose implied start (`stamp − durationMs`) lies at or after its own turn's start less
**100 ms** closes that turn (the turn's start is the earlier of the record and the timer, its wait
`gap − durationMs`); one that reaches further back and lands on exactly one earlier turn's start within
100 ms — or, written outside any turn (not directly after its turn's `stop_hook_summary`), on exactly one
turn's start — is a **deferral aggregate**: never added to wall, waiting or busy; landing on none or several
makes turn time partial. **The bound is a measured fact**, not a tolerance on durations: the turn timer's
lead was 1–31 ms across C1, D1 and D5 and every aggregate landed within 2–15 ms of its turn (D5 O10, the
expected-interval table). Pending counts corroborate only. On the fixtures it names exactly D1 l.141,
l.188; C1 l.680, l.2947; D5 W l.78, l.120, S l.91, X l.78, l.107, and the gate sessions' detached
aggregates. Turns that write no record (held by a swarm or a detached call, aborted, interrupted, SDK) end at
their last record, estimated, their waits unknown. Several ordinary records in one turn: the last in file order
decides the end and the lead. Model: `api-request` → last same-`requestRef` block
(fallback before 2.1.301: trigger → last block), estimated; busy is Σ of those intervals (an id once across every
file) **unless** the own last checkpoint covers the **whole tree** — then the checkpoint's `totalAPIDuration`, exact
when nothing is tail, unattributed or unrecorded, and the checkpoint plus the tail requests' intervals, estimated,
when a main request or a subagent request attributed `Tail` follows it. The checkpoint is proved **for time** by
less than for cost (own, a numeric equal `startTime`, the numbers, no straddling message): a model's price is the
cost's business, not the clock's — D1's LOCAL model has none and its busy is the exact 178,445 ms. Coverage is this ADR's own cost-and-tail
attribution, reused whole: a subagent file shares no file order with the main one, so only stamps place a request
(`Covered`, `Tail`, `Unattributed`), a straddling message leaves the checkpoint unproved, and anything unplaced
makes the checkpoint unused (Σ of the intervals, never exact). Tool: `tool_use` → `tool_result`, estimated, for a
**foreground** execution, whose valid matched hook record's `duration_ms` is the execution's busy (exact) and
anchors its wall at its result; exact busy only when every counted execution is such a matched one;
WebFetch/WebSearch are never hook-covered (ADR-0006's addendum of 2026-11-08). A **launch** — `run_in_background`, a
`Command running in background with ID:` result or a `[Still running.` stub — is only a stub: its interval ends at the
`<task-notification>` naming its `tool_use_id` (wall and busy, estimated), a missing notification makes it lost, and
its hook's `duration_ms` (the launch call's own: 3 ms and 10 ms in D1) never refines it. The checkpoint's
`totalToolDuration` stays a checkpoint fact.

**opencode** (amendment B): human starts by native shape (non-synthetic text, a `subtask` part, a `!cmd`
message); `<task` wakes and `/command` continuations are segments; compaction and `noReply` are no turn;
ends are the last `completed` by `parentID`, exact. Descendants by `session.parent_id` only, for timing only: the
family is read inside the root's one bounded `Build` — breadth-first discovery by indexed `parent_id` pages
(`MAX_FAMILY_MEMBERS` 256, a bound ends it `Partial`), each member's message and part pages, all under the root's
one `data_version` proof (a moved version restarts the whole family), the root's ownership proof covering its
children. Model: assistants with a `step-start`, `created` → stream end, estimated. Tool: parts other than `question`
and `task`, both abort shapes end the interval, exact. Waiting: `question` parts (exact) ∪ the TUI plugin's
family edges clipped to their turn (estimated), in delivery order (`order_key` whole — generation, run head, pid
offset, line); complete only when the history begins before the first turn, **no** line of the Session's files was
skipped and no generation is lost (absent between the oldest and the live one, or a file once read now gone) —
otherwise partial (`missing hook history`).

**omp** (amendment C): turn ends at its own activity (`completedAt`, tool results, an exit only with
`pendingToolCalls`); `async-result`/`irc:incoming` after idle start a segment; model = `timestamp +
duration` (exact), a mid-request abort `[timestamp, completedAt]` (estimated), any other missing duration
partial; jobs from their registration (revival included), `durationMs` from `async-result` or the `wait`
result, replacing their stub; `ask` is waiting, `wait` nothing; advisor tools without a start make tool time
partial; fork copies by record `id` in the main, subagent and advisor files. Waiting is always partial:
approvals are recorded nowhere.

**Opencode state (amendment D)** — the TUI plugin's fourth generation `tui-v4` (ADR-0011's generation chain):
a family is idle only when its root has gone idle and no member is busy; a reply to an ask the family no
longer holds writes nothing. No new event kind, payload field or subscription; upgraded in place from v1–v3.

**T4 exact wire (integer form).** Every `duration_ms` token Claude Code 2.1.312 sent — D1's 13 and D5's gate
payloads — is a non-negative JSON integer (D1 O2), so the integer form is chosen. Event-log v1 lines may carry,
after `pid`, `tool_use_id` (a JSON string, whole), `duration_ms` (a JSON integer `0..=2^64−1`) and `agent_id`
(a JSON string); each is omitted when absent and read as absent when `null`. A wrong type, a fraction, an
exponent, a negative or an overflow makes the line malformed (skipped, never guessed); a line without them
reads and writes byte-identically to one written before; older decoders ignore them. The reporter copies them
only from received Claude `PreToolUse`/`PostToolUse`/`PostToolUseFailure` (`duration_ms` from the last two)
and `SubagentStart`/`SubagentStop` (`agent_id`), refuses a payload with a malformed one (nothing appended,
exit 0), and forwards nothing else. Subscriptions and matchers are unchanged.

**Residuals**: clock steps; omp approvals and opencode permission waits inside tool time; a held Claude turn's
end estimated and its waits unknown; without Stop hooks an Esc-stopped detached record reads as its turn's
end; a TUI that never receives a member's idle keeps that family busy until the root is shown again; an opencode
descendant is never separately proved (an imported family that kept `parent_id` rows); a newest event archive deleted
before a cold start is undetectable.

## Amendment 2026-12-06 — omp's model cache: the newest row decides

**Status**: Accepted (the operator's ruling of 2026-12-06).
**Amends**: slice 3's decision 4, "versioned cache rows must agree".
**Evidence**: omp 19's `models.db` (measured on omp 19.1.1's, read-only, and in omp 19.4.7's source,
`catalog/src/model-cache.ts`): `model_cache` is keyed by `(provider_id, materialization_policy)`, the
policy naming the omp build (`app-<version>:builder-…:rules-…`), and keeps up to three builds' rows per
provider. omp reads only its own build's row. On the operator's desk 127 rows for 46 providers gave 75
models more than one window, some `null` in an older build's row, so under "must agree" each of them
read `window unavailable`.

**Decision.** Rows of different omp builds are history, not rival witnesses. The cache's rows for the
provider (its own and the legacy versioned `<provider>:<version>` ones) are read newest first by
`updated_at`; the newest row that lists the model decides its window. A row stamped as new as the
deciding one is no older build: it must agree, else `catalog … gives this model more than one window`.
The deciding row is read as before: an entry that is no positive token count makes the window
unavailable (`could not be parsed`), and no older row stands in for it. Older rows that give the model
another window, or none that can be read, are counted, and `gentle doctor` names the count under the
Session's ledger row (`note: window from the newest model-cache row; N older rows (other omp builds)
give this model another window or none readable`). `I` shows only the window. A cache without
`updated_at` is not omp's shape and reads `could not be parsed`.

**Residual.** Two omp builds alive at once (an old process still open during an upgrade) can leave
the other build's row newest; the window then follows whichever build refreshed last, until the next
refresh. The doctor note shows that older rows differ, never which build is running.
