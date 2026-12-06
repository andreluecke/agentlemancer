# ADR-0006: Heartbeat hooks, event-file rotation, and claim standing

**Status**: Accepted; amended 2026-10-12, 2026-10-20 and 2026-11-08

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

> 2026-08-09: "focus slot" is now the **Portal** — see CONTEXT.md. This record's body is left as written.

Claude Code's Integration gains three hooks — **PostToolUse** (a Busy *heartbeat*), **PreToolUse
matched on `AskUserQuestion`** (the questionnaire is a Waiting state), and **PermissionRequest**
(plan approval and permission prompts are a Waiting state) — because the five hooks installed
since ADR-0002 are all *edges* and two of the three ways a Claude Code Session waits for a human
fire no `Notification` at all. The volume that buys costs the event log its unbounded growth, so
**event-file rotation graduates from a named deferral into a decided policy**: the reporter never
rotates and never throttles, the sidebar renames an oversized file to a generation-numbered
archive, and the delivery order the fold depends on becomes `(generation, line)`. And the
undocumented `sessions/<pid>.json` `status` field, which ADR-0002 already demoted once to
"corroboration", is demoted *structurally*: a corroborating claim may support a state but may
never contradict the program's own hook report. Decided 2026-08-09.

## Context

Three findings from the 2026-08-09 live-run investigation, one design.

**Waiting was unobservable for two of the three ways it happens.** Verified against
code.claude.com/docs on 2026-08-09 and recorded here as a dated documented assumption (Working
Practices — other programs' internals are re-verified, not remembered):

- the `Notification` hook fires only for `notification_type` ∈ {`permission_prompt`,
  `idle_prompt`, `auth_success`, `elicitation_dialog`, `elicitation_complete`,
  `elicitation_response`, `agent_needs_input`, `agent_completed`};
- **`AskUserQuestion` fires no `Notification`.** A Session showing the user a questionnaire is
  mid-turn, its newest hook event is a `UserPromptSubmit` from before the turn began, and its Card
  therefore reads `Busy` — the agent is on screen waiting for a human and the sidebar says it is
  working. That is not the cardinal sin (`Idle` where the agent is `Waiting`) but it is the same
  failure wearing a different label: the sidebar's whole job is "does this need me?".
- **plan approval fires no `Notification` either**; it fires `PermissionRequest`.
- `PreToolUse`/`PostToolUse` fire on **every** tool call, support tool-name matchers, and are not
  gated by permission prompts.

**Busy and Idle rested on edges hours old.** `UserPromptSubmit` fires once and nothing follows
until `Stop`, so `STATE_SIGNAL_VALIDITY_MILLIS` had to be eight hours (its own doc comment says
why). An eight-hour window is a promise that no edge was missed for a working day, and a Card that
falls out of it says `Unknown` with nothing on screen explaining which of the six reasons for
`Unknown` this one is.

**The status file lies about `busy` after a turn ends, and the flap was visible.** Investigation
record: at 09:40:37Z the hooks said `Stop` (Finished); the `sessions/<pid>.json` for the same
Session said `"status":"busy"`, stamped 09:38:08Z — inside its freshness window, and therefore a
live claim. Rule S saw two independent sources disagreeing (`Busy` against `Idle`) and resolved to
`Unknown`, which is honest per the rule as written and wrong about the world: one of the two
sources is the program *reporting a transition it just made*, and the other is a periodically
rewritten cache of a field that is not cleared when the turn ends. The Card flapped between `Idle`
and `Unknown` with the tick.

Two further findings from the same investigation are decided here because they are the same
"say what you actually know" problem:

- **Session `be5f7a9e` was alive with no terminal at all** (`bg-pty-host`, `tty ??`, every event
  `"pane":null`). Its Card was live, had no verified pane, and answered Jump with
  `RefusalReason::PaneNotVerified`, whose remedy is *"the next tick may verify it"* — a promise
  no tick can keep for a process that has no controlling terminal. Worse, that refusal kind's
  hint budget had already been spent on an ordinary not-verified-this-tick Card, so the Session
  shook and said nothing, forever.
- **`focus-slot.json` named pane 29, which was gone, while `arrivals.mode` was `focus-slot`.**
  ADR-0005 decided that a slot pane that is gone falls back to appending at the right edge "with a
  visible notice naming both remedies" — but that notice is raised *at the arrival*, so a user with
  no arrivals in flight had a focus-slot mode with no working slot and nothing on screen said so.

## Decisions

### The hook set gains three events, and one of them carries a matcher

`agentlemancer_agents::claude_code::HOOK_EVENTS` grows from five to eight. ONE-WAY DOOR by consequence
(ADR-0002): these names are written into users' `settings.json` and keep firing forever, so the
list is **add-only** — the five already in the field are untouched.

| Event | Matcher | What it means | Transition |
|---|---|---|---|
| `PostToolUse` | none | the agent completed a tool call | `ToolUsed` → `Busy` |
| `PreToolUse` | `AskUserQuestion` | a questionnaire is on screen | `AttentionRequested` → `Waiting` |
| `PermissionRequest` | none | a permission or plan-approval decision is pending | `AttentionRequested` → `Waiting` |

`PreToolUse` is installed **with** `"matcher": "AskUserQuestion"` rather than unmatched-and-filtered
in the fold, because an unmatched `PreToolUse` doubles the reporter's invocation rate inside the
user's own agent session for no signal agentlemancer would use (prime directive: do no harm to the
observed — the cheapest hook is the one that never runs). The matcher is a *narrowing*, so the fold
must still be right when it is absent: classification is **positive-recognition-only on the tool
name**, and a `PreToolUse` naming any other tool, or naming none, bears **no** transition at all
(liveness only). A hand-edited config that drops the matcher therefore degrades to noise, never to
a fabricated `Waiting`.

**The matcher makes install's recognition matcher-aware, and drift is refused rather than
migrated.** An agentlemancer entry found under `PreToolUse` in a matcher group whose `matcher` is
absent or different is `IntegrationError::ConfigUnexpected`, naming the event, the matcher found,
and the remedy (`uninstall`, then install). Moving it would be a multi-step edit of a file another
program owns, decided from a shape agentlemancer did not write — exactly the class of choreography this
project refuses (Fail at Install Time; validate first, abort untouched).

**Migration is the existing one**: the merge is add-or-replace per event, so a user re-running
`gent integration install claude` keeps their five entries in place (recognized across binary
paths and agentlemancer versions by `hook::is_agentlemancer_command`) and gains three. Nothing is written
until every write in the plan is classified clean.

### `PostToolUse` is a heartbeat, and it keeps the eight-hour window

`TransitionKind::ToolUsed` claims `Busy` within `STATE_SIGNAL_VALIDITY_MILLIS` — the *same* window
`PromptSubmitted` uses, deliberately, not a shorter one of its own.

**Rejected: a short heartbeat window** (e.g. "no tool call for 10 minutes ⇒ `Unknown`"). It reads
like tighter honesty and is the opposite: the interval between tool calls is *unbounded by
design* — one `Bash` call can be a full test suite or a thirty-minute build — and those are
precisely the stretches where `Busy` is most certainly true and the heartbeat least frequent. A
short window would flip the most-certainly-working Cards to `Unknown` first. What the heartbeat
actually buys is not a shorter window but a *younger newest edge*: a working Session's freshest
signal stops being "when the turn started" and becomes "the last tool call", so the eight-hour
window is now reached only by Sessions that genuinely went quiet, and `StateReason` (below) says
so with the age.

### The reporter neither rotates nor throttles

**No throttling of consecutive `PostToolUse` stamps.** Throttling means remembering what was
written last, which means a read-modify-write on the hot path — inside the user's agent session,
in a process that must do exactly one `O_APPEND` write and exit 0 fast (ADR-0002, the reporter's
own module contract). A stat, a lock, or a read of the tail is a new way for a hook to be slow or
to block, and the failure it would prevent is disk usage. **Blast Radius**: the reporter's blast
radius is a live agent session, and nothing that only saves bytes may be allowed to grow it. The
volume it declines to reduce is small and measured rather than assumed: one line is ~150 bytes,
so a heavy hour of ~2 000 tool calls is ~300 KB for that Session.

**No rotation in the reporter either**, for the same reason and one more: rotation is a decision
about a *directory*, and the reporter is the one component that must never need to look at one.

### Rotation: rename to a generation-numbered archive, and order by `(generation, line)`

The sidebar (`agentlemancer run`) rotates. Policy, in full:

- A live event file over `EVENT_FILE_MAX_BYTES` (1 MiB) is **renamed** to
  `<stem>.jsonl.<n>`, where `n` is one greater than the highest archive index present, or `0`.
- **Rename, never copy-and-truncate.** A rename is atomic and preserves the inode, so a hook
  appending at that instant writes into exactly one of the two files and *no line is ever lost* —
  which a read-tail-then-write-new scheme cannot promise, and "newest events must never be lost"
  is the requirement this policy exists to satisfy.
- The archive name's extension is `<n>`, **not** `jsonl`, so it is invisible to the extension rule
  every agentlemancer ever shipped already applies (`EVENT_FILE_EXTENSION`). A downgraded agentlemancer
  therefore reads only the live file: it loses history and degrades to `Unknown`, and it can never
  mis-order an archived line against a live one. Generation-aware readers list the archives
  explicitly.
- **At most `MAX_ARCHIVED_GENERATIONS` (2) archives per Session survive**; beyond that the
  *oldest* are removed. Bounded growth is ~3 MiB per Session. This is the one place agentlemancer
  deletes a file that is not a sidecar, and the carve-out is narrow and named: agentlemancer's own
  append-only log, oldest-first, never the live file, never another program's data — the same
  shape as `gent hints reset`'s carve-out (ADR-0005). Removing the highest-indexed archive is
  forbidden, because that index is what keeps generations monotonic.
- **`DeliveryIndex` becomes `(generation, line)`**, ordered generation-first. The live file's
  generation is `highest archive index + 1` (or `0`); an archive's is its own index. Because
  rotation only ever *adds* a higher index and deletion only ever removes lower ones, an event's
  `(generation, line)` is **identical before and after** the rotation that archived it — which is
  what keeps the fold's duplicate absorption exact across a rotation, and what keeps a fresh
  line 1 in the new live file outranking line 7 000 in the archive.

This is a **data-dir layout change**, therefore a one-way door (Reversibility): the archive naming
scheme is add-only from here, and the extension-based invisibility is the compatibility promise.

**Named residual, not defended against**: if the event root is emptied under a *running* agentlemancer,
generations restart at `0` while the in-memory fold holds higher ones, and the fold ignores the new
events until the next run's backfill. This hazard is not new — a truncated file re-read from the
start already re-mints lower line numbers today — and closing it would mean the fold holding file
identities, which is state the pure core deliberately does not have.

### Rule S gains *standing*: corroboration may support, never contradict

`reconcile`'s Rule S already counts claims per source. It now also asks where a source *stands*:

- **`ClaimStanding::Reported`** — the hook fold. The Agent Program reporting a transition it just
  made, through an Integration the user installed for that purpose.
- **`ClaimStanding::Corroborating`** — every `SignalSource` activity hint. A field in a file the
  program writes for its own purposes, read best-effort, on a schedule agentlemancer does not know
  (Hyrum's Law: these are other programs' internals).

Resolution changes in exactly one clause:

1. An attention claim still vetoes `Busy` and `Idle` **from either standing**, and still becomes
   `Waiting` only with independent corroboration. Unchanged, because the cardinal sin runs the
   other way and a corroborating source that says "needs a human" must still be able to stop a
   Card from claiming finished work.
2. **If any `Reported` claim survives, it decides.** Corroborating claims that disagree with it are
   *ignored*, not counted as a disagreement. Only two `Reported` sources disagreeing with each
   other yields `Unknown` — and there is one hook fold, so today that is unreachable, which is the
   honest shape: the contradiction that produced the flap cannot arise.
3. With no `Reported` claim, corroborating claims resolve exactly as before: all agreeing ⇒ that
   state, disagreeing ⇒ `Unknown`.

The status file's `busy` therefore still *derives* `Busy` for a Session started before the
Integration was installed (clause 3), and can no longer flap a hook-reporting Session between
`Idle` and `Unknown` (clause 2). ADR-0002 wrote "demoted to corroboration"; this is that sentence
made structural instead of aspirational.

**Rejected: a much shorter validity window for the status field.** The investigation's own numbers
rule it out — the stale `busy` was stamped 09:38:08Z and read at 09:40:37Z, two and a half minutes
old. Any window short enough to exclude it is short enough to exclude the field's honest uses, and
the number would be a guess about another program's rewrite schedule.

**Rejected: newest claim wins.** It is the obvious tie-break and it is forbidden here: the two
stamps come from different clocks and different writers, and the event format pins that `at` is
informational and may never resort anything (ADR-0002's ordering clause). Standing is a fact about
*what kind of thing said it*, which is stable and does not depend on a clock.

### Every derived state carries a structural reason

`Card` gains `reason: StateReason` — a closed enum, matched exhaustively, produced by the same
rules that produce the state:

`SignalsAgree`, `ReportOutranksCorroboration`, `NoLiveProcess`, `NeverSignalled`,
`NoSignal { millis }`, `SupersededByUnreadableEvent`, `SourcesDisagree`,
`AttentionUncorroborated`, `ReachDegraded { surface }` (`ProgramStore` / `Mux` /
`ProcessTable`), `ProgramNotObserved`.

Two of those record a distinction the *state* does not carry, and are kept for the report rather
than for the Card:

- **`ReportOutranksCorroboration`** is the standing clause firing: the hook report decided and a
  disagreeing corroborating claim was ignored. The Card renders nothing for it — the state is
  exactly as certain as `SignalsAgree`'s and there is nothing for the user to do — but `gent doctor`
  printing `SignalsAgree` for the stale-`busy`-against-fresh-`Stop` incident above would say the
  two sources agreed when the entire point is that they did not.
- **`ProgramNotObserved`** is "the shell registered no adapter for this program", split off from
  `ReachDegraded { ProgramStore }`, which means "the store could not be read". Both yield
  `Unknown`; only one is a fact about the user's machine that clears itself. It is unreachable
  while both adapters are wired, and it is a variant rather than a comment because the alternative
  is a report that is wrong on exactly the day it matters.

The UI renders it compactly beside the state (`Unknown · no signal 13h`), and `gent doctor` prints
it whole. **Observability Before Optimization**: the states were already derived from data kept
losslessly; what was missing was the derivation *saying which rule fired*, which is the difference
between a user distrusting the sidebar and a user knowing the mux timed out. It is a rendering of
a decision already made, so it can never itself become a state claim — `state` and `reason` are
produced together, in one function, from one match.

### Detached: alive with no terminal is a fact, not a pane that has not shown up yet

`reconcile` gains **Rule Dt**. A Card is `detached` this tick iff all three hold in *this*
snapshot: Rule L granted liveness through **L1 only**, every process confirming one of its L1 pids
carries `tty: None`, and Rule V minted no `VerifiedPane`. Rendered as the badge `detached`, beside
`shadowrealm` — a badge about *where the process is not*, never a state, so a detached Session that
is Waiting still reads as Waiting.

Jump and Call refuse it with a new `RefusalReason::Detached`, checked **before**
`PaneNotVerified`/`CallPaneNotVerified` so the better-informed refusal wins. Its own variant means
its own hint-budget key, so the lesson is taught once on its own budget rather than arriving
already spent (ADR-0005's seen-set is keyed by variant name).

**The prose carries no remedy, and that is a decision, not an omission.** The obvious sentence —
"Resurrect a copy here instead" — names an action `plan` itself refuses: Resurrect requires `Dead`
(`RefusalReason::NotDead`), and the come-here gesture on a living Card is Call, which this very
refusal already declined. Printing it would send the user into a second refusal. The refusal
therefore says what is true — it runs with no terminal, there is no pane to go to, and no later
tick changes that — and stops, exactly as `NoAttributableProcess` does (ADR-0004: "carries no
workaround, deliberately").

### A focus slot that fails its witness says so, every tick, until it is fixed

When `arrivals.mode` is `focus-slot` and the sidecar names a slot that fails validation against
this tick's panes (gone, or a tty that no longer matches), the shell raises a `Notices` item in a
new `NoticeScope::FocusSlot`: *"focus slot gone — run `gent focus` from the pane you want"*.

It is a **notice, not a hint**: ADR-0005 already drew that line — refusals teach once, while
"state-degradation notices are untouched and stay verbose forever ... a fact about right now, and
it disappears on its own when its cause does". A mode configured against a slot that does not
exist is exactly such a fact. Notices are rebuilt every tick from the tick's own observations, so
persistence and self-clearing both come for free and no new lifetime rule is introduced. The
remembered slot is **not** cleared (ADR-0005: quietly emptying the sidecar would hide that a slot
was ever designated).

## Consequences

- `HookEventV1` gains `tool` — the tool name only, from `tool_name`/`toolName`, for `PreToolUse`
  and `PostToolUse` only, capped at `MAX_TOOL_CHARS`. Never `tool_input`, never `tool_response`:
  the reporter's rule that a forever-file gets identity and classification but no content is
  unchanged. Add-only at `v = 1`, exactly like `note` — the key is simply absent on every line
  written before it existed.
- `TransitionKind` gains `ToolUsed`, and every weighing site breaks until it is considered. That
  breakage is the todo list, as designed.
- `DeliveryIndex` is no longer a bare position. `DeliveryIndex::new(line)` keeps meaning
  generation `0`, so every existing fixture and test reads unchanged; only the binary's mapping
  from `DeliveredEvent` learns the generation.
- The event log's failure model is unchanged: rotation is an ordinary I/O operation whose failure
  is a retriable typed error, and a rotation that does not happen costs disk, never correctness.
- `PRINCIPLES.md`'s Blast Radius lens is **not** amended: none of this adds a place where agentlemancer
  writes into an Agent Program's domain. Three hooks are added to a file install already
  rewrites, by the same validated, shown-verbatim, abort-untouched path.

## Addendum (2026-10-12, Arc 14): the door gained spellings and two detail keys — and no rung

Everything above this line is the 2026-08-10 record, unamended, and this addendum amends none of it.

**The two rungs stand.** Arc 14 put a third `ClaimStanding` — "Corrective", a standing whose whole
job would have been to let a non-hook signal *end* a state a hook reported — in front of the
operator, and the operator refused it. `Reported` and `Corroborating` and this record's three
resolution clauses are therefore **unchanged**, and are recorded as unchanged precisely because an
earlier design had asked for them to move: a standing is a *general* power handed to a resolver, and
this arc grants only named, bounded ones. The pane-surface channel entered as an ordinary
`Corroborating` claim, and the two things a title may still do after resolution are transforms with
their gates written out one by one, not a rung — `ADR-0030` is that record. The rule this record
established, *corroboration may support, never contradict*, is exactly as true as it was: a screen
fills silence, and the one stale `Busy` a title may end is the exception the operator wrote down by
hand, with its window, its process test and its own `StateReason`.

What did move is the **wire door**, and only additively, as ADR-0002 requires of it:

1. **Two event-detail keys**, both optional, both read `None` when absent exactly like `note` and
   `tool`, and both ignored by any older reader because unknown keys are ignored:
   - `aborted` (boolean) — a **proved** abort and nothing more: opencode's `MessageAbortedError`, or
     an omp `agent_end` whose last assistant message carries omp's own `stopReason === "aborted"`
     (`ADR-0028`'s addendum). A field that is absent is not a field that is false. It is an event
     *detail*, not a second event kind and not a transition payload: `session.error` and a stamped
     `agent_end` both fold to the unit `TurnErrored`, which is what lets `Done` refuse an interrupted
     turn instead of celebrating it (`ADR-0029`).
   - `level` (string, capped at `MAX_LEVEL_CHARS`, truncated on append like every capped field) — the
     opencode TUI plugin's **attach-time reading** of the Session it just attached to. Exactly
     `busy`/`waiting`/`idle` hydrate that Session into that state; an absent level (every line written
     before the key existed) and any other value claim only what attach has always claimed,
     `Started` — never a guessed state.
2. **Six `kind` spellings the fold now recognizes**, every one of them reported by the opencode TUI
   plugin (`ADR-0011`'s addendum), because that plugin is the only observer that can see an
   opencode turn at all: `session.status` (busy or retry — work in flight, `TurnWorking`),
   `permission.replied`, `question.replied`, `question.rejected` (each written only once the family's
   pending asks reached zero — work resumed, `TurnWorking`), `question.asked` (an attention claim,
   the same meaning Claude's `AskUserQuestion` carries), and `session.error` (`TurnErrored`; the
   abort is its `aborted` detail). Each lands on an existing `TransitionKind` meaning rather than
   minting a new one for each harness, which is what keeps `reconcile` out of the business of who
   spelled what.
3. **A spelling a reader does not know is still a valid event** — liveness-only, never a skipped
   line. That half of the door is what makes (2) safe to add at all, and it is unchanged.

Rotation, throttling, the fire-and-forget exit-0 contract of every installed hook, `DeliveryIndex`'s
`(generation, line)`, and `at`-is-never-ordering-input are all unchanged by this arc. The cost of
(2) is where this record always said it would be: `HookEventKind` and `EventDetail` gained
exhaustively-matched variants and fields, and every weighing site had to consider them — that
breakage is still the todo list, as designed.

## Addendum (2026-10-20, bugfix-1): only an unrecognized kind supersedes a claim — ADR-0039

`SupersededByUnreadableEvent` and Rule S always meant an event the fold could not interpret. The
code dropped a claim on *any* later event, and once Arc 13's omp extension wrote a recognized,
stateless `tool_execution_start` for every non-`ask` tool, every omp tool run read `Unknown · event
unreadable` whenever the pane title did not cover it. ADR-0039 decision 1 makes the code say what
this record meant: the fold keeps the newest position of an `Unrecognized` kind
(`FoldedSession::unrecognized_after`), and only such an event drops the claim before it. A
recognized liveness-only event still moves the location facts and never sets a state; the
Ended-is-newest checks keep comparing against any later event, as before.

## Addendum (2026-10-20, bugfix-1): a position is `(generation, head line, pid offset, line)` — ADR-0039

`DeliveryIndex` gains an omp spawn run's two components between the generation and the line, so
its derived order is `(generation, head_line, offset, line)`. A line in no run is its own head
with offset 0, which is what `DeliveryIndex::at` and `new` still build. Rotation's guarantee
holds unchanged: every component is computed from a line and the lines before it in its own file,
and a run never spans two generations (the cursor's run tail is per file), so a line's position
is identical before and after the rotation that archives it. (bugfix-2: opencode records too,
ADR-0039's addendum.)

## Addendum (2026-10-20, bugfix-2, Accepted): a third named exception — ADR-0040

Accepted with ADR-0040. Esc on a Claude Code permission dialog fires no hook
(measured on 2.1.303), so the Waiting the request raised stands for its
30 minutes and then reads Unknown. ADR-0040's **Rule Tr** is a third named, gated exception to
*corroboration may support, never contradict*, beside Rule Tl's two title transforms: a
post-resolution transform that ends that Waiting as **Idle** (never Done) only when Claude Code's
own transcript ends with the refusal and the turn's end **and** every live Claude Code process of
the Session has a status file saying `idle` (an unreadable or missing one declines), each stamped
strictly after the newest hook event and fresh. Its gates are written out one by one in ADR-0040,
with its own `StateReason` (`RequestRefused`). The two rungs and this record's three resolution
clauses are unchanged; it is not a standing, and the two signals are never a claim in Rule S.
Hooks raise Waiting (and Rule Tl's BLOCKED transform lifts an Unknown to `Waiting · screen`);
Claude Code's own transcript and status file together may end the one a refusal leaves.

## Addendum (2026-11-08, hotfix, Accepted): `PostToolUse` is narrowed to every tool but `WebFetch` and `WebSearch`

**Status**: Accepted.

**What was found.** Arc 21's desk capture D5 (Claude Code 2.1.312, O11/O12) showed that a `PostToolUse` hook
that matches a tool keeps Claude Code from moving that tool's running call to the background. Only
`WebFetch` and `WebSearch` can detach. With the unmatched entry this ADR installed, a user's "send
now" on a loading `WebFetch` cancels the fetch and aborts the turn; with no `PostToolUse` hook, or one
matched to another tool, the call detaches. The observer was changing what it observes — against the
prime directive.

**Decision.** The table above changes in one cell: `PostToolUse` is installed with
`"matcher": "^(?!WebFetch$|WebSearch$).*"` (`claude_code::POST_TOOL_USE_MATCHER`), a regular expression
over the tool name, verified live on 2.1.312 to let `WebFetch` detach while the hook still fires for
other tools. The heartbeat keeps every tool but those two; their calls are still bracketed by
`UserPromptSubmit`/`Stop` and read from the transcript.

**Migration.** Re-running `gent integration install claude` narrows the old shape in place: a
`PostToolUse` group with no matcher key whose only entry is agentlemancer's — the group every earlier
install wrote — gets the matcher set where it stands. A group that also holds a user's entry, or an
entry under any other matcher, is refused with the existing remedy (uninstall, then install),
byte-for-byte untouched: narrowing it would narrow the user's hook. `gent doctor`'s
`== Integration (claude) ==` block names an install whose `PostToolUse` is off its matcher, with the
remedy. The event set itself is unchanged (still eight; the door is the matcher cell, not a name).
