# The session ledger

The ledger is what a Session has done and cost: its turns, tool calls, tokens (input, output, cache
read, cache write, reasoning), context left, cost, model and timing. It is read from the Harness's own
files for Claude Code, opencode and omp. It is a lens only: it never changes a state, a Done or whether
a Card is unread.

Decisions: [ADR-0049](adr/0049-session-ledger.md) (what is read and how each fact is qualified),
[ADR-0050](adr/0050-ledger-io-model.md) (how it is read),
[ADR-0053](adr/0053-sheet-polish-reads-under-overlays-honest-gauge.md) and
[ADR-0054](adr/0054-motion-title-footer-mascot-reading-progress.md) (reading progress).

## Where you see it

- The selected Waiting, Done or Busy row's second line carries the vitals: `Lv` (turns), `HP`
  (context left) and the cost in the immersive presentation; `turns`, `context left` and `cost` in
  plain. A piece is shown whole or not at all, and `… I` says one was left out.
- `I` on an agent, or `ctrl+o` on a Finder row (Buried and Catalog-only Sessions included), shows every
  fact with its **quality**: `exact`, `estimated`, `assumed`, `partial`, `unknown · <reason>`,
  `pending` or `stale <age>`. Each fact also shows its source, its coverage (bytes, lines and files
  read) and the raw digits of every amount.
- `gentle doctor` prints one compact row per Session with a Card under `== Ledger ==`.

In the vitals an unknown value reads `?`, an estimate `~`, and a context window Claude Code does not
record (see below) `*`.

## How it is read

Nothing is written anywhere: nothing is persisted, nothing is written to a Harness's data, no command
is run and no network is used. The ledger is read in the background, never on the cycle that observes
panes and states, so a slow read never delays the list.

- Transcripts are opened read-only and only appended bytes are read. Before bytes already read are
  reused, they are proved unchanged: for Claude Code and omp, whose transcripts only ever grow, by
  comparing the last 4 KiB read (at most 4 KiB per source). A rewrite of already-read bytes outside
  that tail is not noticed; this is an accepted limit.
- A very large transcript is read in chunks, so keys stay responsive while it is read.
- While a Session's *first* read is under way, its row says so where the vitals would be: `reading
  38%` (bytes read of the file's size), or `reading` with no number when there is no byte total (opencode)
  or the total changes during the read. Once the read completes the vitals replace it; a failed read
  shows `?`.
- Opening `I`, the Finder or any other overlay does not stop reads already started for the list.

**Forks.** A fork never adds its ancestor's work. A Claude Code or omp Session that copies another's
records reads only its own; when that cannot be told from the ancestry (a predecessor that is gone or
unreadable), the facts it would own read `unknown` and say why. A fork's `cost-state` is shown as an
*inherited checkpoint*, never as the Session's own spend.

## Timing

Four timing stats are read the same way for all three Harnesses: turn time, model time, tool time and
waiting time (`in service`, `pondering`, `handiwork` and `awaiting` in the immersive words). Each is a
wall-clock time, the union of its intervals, so an idle gap is never bridged. Model and tool time also
have a busy sum, shown in brackets when it differs. Each stat has its own quality, source and reasons;
`? (missing hook history)` means opencode's event history cannot account for every request.

For a Claude Code tool event, the hook reporter records `tool_use_id`, `duration_ms` and `agent_id`, so a
tool's own duration can refine its timestamps.

## Claude Code

- Its turns are its accepted human prompts.
- Its cost is Claude Code's own checkpoint, written when it exits, plus an estimate from agentlemancer's
  bundled, dated price table for what came after the checkpoint. While a Session runs, the whole cost
  is that estimate.
- **The context window is assumed to be 1,000,000 tokens for every model**, because Claude Code does not
  record it. So `context left` is marked `*` and can be wrong; Claude Code itself is the ground truth.
- A model without a reviewed price (`claude-opus-5-5`, `claude-sonnet-5-5`, any other) reads `unknown ·
  price unavailable`, never `$0.00`.
- A subagent request that the checkpoint cannot be proved to cover reads `unknown` rather than risk
  counting it twice.

## omp

- Its cost is the native `usage.cost.total` of each request, in exact digits; a recorded zero stays `0`.
- Its context window is the `contextWindow` of your custom `models.yml`, else its `models.db` model cache,
  looked up by the full provider/model, else `window unavailable`.
- Its subagents' spend counts towards the Session; their turns do not.

## opencode

- Its totals are the Session row's own cumulative cost and tokens, never summed with the copies in its
  `message` or `step-finish` records.
- They are read from opencode's SQLite database through short read-only snapshots. The database, its
  WAL and its config are never written, checkpointed, indexed or copied. (SQLite itself may create or
  update the `-shm` coordination file that a read-only open of a WAL database needs.)
- Its **context window** comes from `limit.context` in its config layers (read with opencode's own JSONC
  dialect, in the precedence opencode applies), otherwise from its models.dev catalog cache, by the full
  provider/model. When neither names the model it is `window unavailable`, never another model's window.
  The layers an outside observer cannot see (remote `.well-known` and account configs, macOS managed
  preferences) are not read, and opencode's own environment (`OPENCODE_CONFIG*`) is assumed to be the
  same as agentlemancer's.
- A **child session's** work is not added to its parent's, so a parent's totals read `partial` while a
  child exists.
- Ownership is proved only by opencode's own event history. A **fork's** cost, tokens, tool calls and
  times read `unknown`, as does any Session older than that history, or with an assistant message not
  yet updated (at the start of each request): never a number the Session may not own.
- A large Session is read in bounded steps. If the database changes while its rows are being read, the
  read starts over; if it changes after the rows were read (while the context window is being looked up),
  that answer is discarded and read again.

## Platforms

The ledger is tested on Linux. **macOS is unverified**: the macOS code paths are unchanged, but not
tested on a real Mac.
