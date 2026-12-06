# ADR-0040: Claude Code's own records end a refused Waiting

**Status**: Accepted; amended 2026-11-12
**Date**: 2026-10-20 (bugfix-2)
**Amends**:
- Arc 14's A5 ("`PermissionRequest` stays the Waiting signal. A `✳` title with no hook since ends
  a stale Busy → Idle … Screen rules may raise Waiting"): **hooks raise Waiting (and Rule Tl's
  screen rule lifts an Unknown to it); Claude Code's own transcript and status file together may
  end the one a refusal leaves.**
- ADR-0006's rule *corroboration may support, never contradict*: a third named, gated exception
  beside Rule Tl's two title transforms (ADR-0006's addendum of this date). The rungs are
  unchanged; this is not a standing.
- ADR-0002's known limitation (`docs/adr/0002-hooks-on-disk-state-detection.md:24`, "can miss …
  escape interrupts and permission-approval results. Accepted, mitigated by the corroborating
  signals"): the miss as measured on 2.1.303, and this mitigation (ADR-0002's addendum of this
  date).
- The doc of `ATTENTION_VALIDITY_MILLIS` (`crates/agentlemancer-core/src/reconcile.rs:828-839`) gains a
  sentence naming Rule Tr; its "the absence of a successor is not an answer" (`:837-838`) stays
  true, because Rule Tr concludes from a present record, never from an absence.

**Authority**: the operator's ruling of 2026-10-20 (bugfix-2). The measurements are those below;
their captures are `docs/captures/2026-10-20-claude-2.1.303-*` (slice 5).

Code facts below were read at `888cad2`. No hook, no record format and no one-way door moves.

## Context

A Claude Code permission dialog dismissed with **Esc** leaves the Card Waiting. Measured on
2026-10-20 against Claude Code 2.1.303 in a sandbox with a private home, with a recorder hook on
**all 33 hook events the binary knows**:

- **No hook fires after Esc** — not `Stop`, not `PostToolUseFailure`, not `PermissionDenied` —
  for a Bash dialog (runs 1 and 5), for "No" (run 3), for an `AskUserQuestion` form (run 6) and
  for a plan approval (run 7). Ctrl+C leaves the dialog up (run 4). Claude Code's own hooks
  reference agrees: `Stop` "does not run if the stoppage occurred due to a user interrupt",
  `PostToolUseFailure` does not fire for "a permission denial", and `PermissionDenied` "only fires
  in auto mode". No hook carries a refusal, so no hook design exists — and installing another
  would break this arc's door "No Integration change".
- **Today's reading**: the attention request (`PermissionRequest`, `Notification`,
  `PreToolUse(AskUserQuestion)`, `crates/agentlemancer-core/src/events_fold.rs:1410-1419`) claims
  Waiting for `ATTENTION_VALIDITY_MILLIS`, 30 minutes (`reconcile.rs:828-839`), and then the Card
  reads `Unknown · no signal 30m` (`silence_reason`, `reconcile.rs:2973-3016`) until the next
  prompt. `idle_prompt` never fired in any gap, the longest 443 s.
- **The title cannot tell.** It is `✳ Claude Code` from the moment the dialog is drawn, through
  it and after the refusal — ADR-0030's own boundary
  (`docs/adr/0030-the-rule-engine-as-an-input-channel.md:141-145`). Rule Tl's two transforms are
  bounded to Busy and Unknown (`reconcile.rs:3478-3487`, `:3397-3406`), and the probe plan never
  reads a Waiting Card's screen (`NotProbed::StateIsKnown`, `crates/agentlemancer-core/src/screen.rs:117-123`,
  `:238-248`).
- **Claude Code does record the refusal**, in two places it owns:
  - its **transcript** ends with a `user` record whose content is the single text block
    `[Request interrupted by user for tool use]`, then `system` `turn_duration` (runs 1, 3, 5, 6,
    7, 9);
  - its **status file** `~/.claude/sessions/<pid>.json` goes `waiting` → `idle`, with
    `statusUpdatedAt` 42 ms after the refusal (run 5; runs 6, 7 and 8 also went to `idle`).
- **One of them alone lies.** In run 9 a background subagent's Bash dialog was queued behind the
  main one (`1 of 2`). Esc on the main dialog wrote exactly run 1's transcript ending, while the
  subagent's dialog came on screen (`2 of 2`) and **the status file stayed `waiting`**.
- Both already reach agentlemancer, unused for state: the transcript scan is cached on `(len, mtime)`
  and re-read when the file changes, and yields only `Evidence::Touched`, "never a state"
  (`crates/agentlemancer-core/src/ports.rs:555-558`); `read_status_file` maps everything but `busy` to
  `ActivityHint::Unrecognized` (`crates/agentlemancer-agents/src/claude_code.rs:1920-1928`) and reads
  no `statusUpdatedAt`.

## Decision

1. **Rule Tr: a refusal Claude Code recorded.** A post-resolution transform, after Rule Tl's
   (`apply_pane_surface`) and before `attach_causes` and Rule Dn. It turns a Card into **`Idle`**
   with a new `StateReason::RequestRefused` only when every gate holds, in this order; a failed
   gate leaves `(state, reason)` untouched:
   1. **G1** — the Card is Claude Code's, and Rule L found it alive.
   2. **G2** — the Session's newest transition is `AttentionRequested`, with no unrecognized event
      after it, and the Card reads `Waiting` with a hook reason (not `ScreenCorroborated`) or
      `Unknown · NoSignal` (the same request after its 30 minutes lapsed); and the Card's own
      verified pane has no fresh, acting blocked screen verdict (Rule Tl's BLOCKED surface): a
      dialog drawn on the pane keeps the Waiting whatever raised it (s3-s5 review F-1).
   3. **G3** — a `RefusalEndedTurn` signal for the Session is stamped **strictly later** than the
      newest event of any kind (`last_seen_at()`, Rule Tl's own window input), and is fresh under
      Rule F (a future stamp beyond the clock-skew tolerance fails).
   4. **G4** — **every** live Claude Code process of the Session that this tick's process table
      shows (the pids Rule L counts for the Card: each L1 link's pid and, when L2's occupied pane
      keeps it alive, each Claude Code process on that pane's tty) has a readable status file
      carrying an `IdleSince` stamped strictly later than `last_seen_at()` and fresh under Rule F;
      at least one such pid is known; and no status file this tick could not read names a live
      pid. One live process still saying `waiting` keeps the Waiting (run 9), and so does a live
      pid whose status file is unreadable, malformed, `sessionId`-less or missing (review C1).
      Every such pid must also be **positively Claude Code's** in this tick's process table: a
      status-file pid now held by another Harness's process, by an unattributed helper, or by no
      process fails the gate, though Rule L still counts it for liveness (s3-s5 review F-2).
2. **The two signals are literal readings**, documented on `Evidence` and read by Rule Tr alone;
   neither is a claim in Rule S:
   - `Evidence::RefusalEndedTurn`, stamped with the marker record's own timestamp: walking the
     transcript's existing tail window backwards (the head text for a file of at most 64 KiB, which
     has no tail), skipping every record whose `type` is not `user`, `assistant` or `system` and
     every sidechain record, the first conversational record is `system` `turn_duration` and the
     next is `user` with exactly the one marker text block. Any other shape — a cut window, a newer
     prompt, a normal `stop_hook_summary` end, the API-error end — yields nothing. The
     `toolDenialKind` record is not required (run 1 had a 103 KB attachment between it and the
     marker).
   - `Evidence::IdleSince { pid }`, stamped with `statusUpdatedAt` (integer milliseconds), when the
     status file says `idle` and the stamp parses; `pid` is the file stem. The existing
     `Activity(Unrecognized{"idle"})` signal is unchanged, and **`idle` is not mapped to
     `AtPrompt`**: that would hand every Claude Card a corroborating Idle from this file alone.
3. **Idle, never Done.** The turn was interrupted: Rule Dn's gate 1 declines `RequestRefused`
   beside `TitleEndsStaleBusy`; gate 2 finds no `Finished` edge anyway, since the newest
   transition is the request. `attach_causes` gives the Idle no cause.
4. **The window.** Because G2 accepts the lapsed Unknown, the Idle does not flip to Unknown at
   30 minutes; it lasts while the refusal stamp is fresh in `STATE_SIGNAL_VALIDITY_MILLIS` (8 h),
   the window a `Stop` gets. The next `UserPromptSubmit` fails G2 and G3; a new request fails G3.
5. **Stamps only refuse.** No hook event is reordered and no event's place changes, so the event
   format's ordering door (`crates/agentlemancer-event-log/src/lib.rs:138-145`, "`at` … only to
   *refuse*") stays true as written.
6. **The word is `refused`** (G6): what the operator did, checkable from memory. A quiet
   Idle row draws no reason; the facts overlay and doctor show it, as they show `title`.
   `gent doctor --explain` prints each fact as a fixed label with its time ("transcript: the turn
   ended with the user's refusal at …", "status file <pid>: idle since …") and whether Rule Tr
   applied or which gate declined — never transcript or status text (ADR-0026).

Rule Tr adds no file read and no subprocess: the transcript tail is already re-read when it
changes, the status file is already read every tick; the cost is one bounded backward walk and one
integer field.

## Consequences and limits

- The Card of a refused dialog reads `Idle · refused` within a tick of Claude Code writing both
  records, instead of Waiting for 30 minutes and then Unknown.
- Hooks raise Waiting, and Rule Tl's BLOCKED transform lifts an Unknown to `Waiting · screen`
  (ADR-0030). This adds one named, gated way to **end** a Waiting, on positive proof; it adds no
  rung and no standing.
- Not a hook, not a reinstall: the installed hook events, the event format, `state.json` and the
  unpersisted `StateReason` are unchanged.
- Not a screen power: Rule Tl, the probe plan and `claude.toml` are untouched.
- Not a general status-file mapping: `idle` and `waiting` stay unrecognized as corroboration.
- Not for opencode or omp, and it does not end a reported Busy: a Ctrl+C'd turn stays with
  Rule Tl's 30 s (a later change, measured first).
- It does not touch a long-running *approved* tool, which reads Waiting until `PostToolUse`
  arrives [INFERENCE from the code; not measured].
- **Residuals, accepted:**
  1. Esc landing within milliseconds after the 6 s `permission_prompt` timer fires: that
     Notification's `at` may be later than the refusal, G3 declines, and the Card stays Waiting
     until the next event.
  2. A wall-clock step backwards between a refusal and a new request could pass G3 and G4 and read
     a false Idle, but only while the reads of both files are also stale; the next read of either
     declines.
  3. Both records are Claude Code internals (Hyrum's Law). If either changes shape, Rule Tr stops
     applying — today's Waiting — and doctor names the failed gate.
  4. Dialog kinds not measured — MCP elicitation, teammate or worker permission prompts,
     `agent_needs_input`, auto mode's escalations — keep today's behaviour unless both records
     appear.

  Residuals 1, 3 and 4 leave today's Waiting in place; only 2 can read a wrong state, transiently.
- The captures (the 2.1.303 dialog, the screen after a refusal, run 9's queued screen, a refusal's
  transcript tail, the three status-file states) land with slice 5 under
  `docs/captures/2026-10-20-claude-2.1.303-*`; today's only pinned dialog is 2.1.227's
  (`docs/captures/2026-08-11-claude-permission-dialog.txt`). Claude Code is re-measured when the
  harness moves.

## Rejected alternatives

- **The status file alone** (`idle` stamped after the newest hook): the same answer in every
  measured run, but one record overwritten in place would carry the whole claim, guarded only by
  its own stamp — and that file has lied before (a stale `busy` after a `Stop`,
  `docs/adr/0006-heartbeat-hooks-event-file-rotation-and-claim-standing.md:45-49`).
- **The transcript alone** (its refusal ending stamped after the newest hook): **refuted by run 9**
  — it reads Idle while a subagent's dialog is on screen.
- **The screen** (the engine's idle pick over a fresh screen, a live process, a verified pane and
  no hook for 30 s): pixels. A dialog the manifest misses that leaves `❯` drawn reads a false
  Idle, inverting ADR-0030's "the worst answer the channel can give is the one it gave before it
  existed" (`docs/adr/0030-the-rule-engine-as-an-input-channel.md:80-84`); it makes Waiting
  probe-eligible, and does nothing for an unverified pane.
- **Age it sooner** (a Claude-only attention window, no value measured): never Idle, so a refusal
  ends at Unknown rather than the Idle that can be proved; a dialog on an unverified pane loses
  its Waiting, and every long-standing dialog's reason turns into `screen`.
- **Keep it and document it**: true about the request and false about the present. It
  over-states attention — the safe direction (ADR-0013) — but the defect remains.
- **A hook**: none of Claude Code's 33 carries a refusal, and a new one breaks "No Integration
  change".

## As built (bugfix-2 slice 5)

- **Adapter** (`crates/agentlemancer-agents/src/claude_code.rs`): `refusal_ending` walks the
  transcript scan's existing tail window (the head text for a file of at most
  `TRANSCRIPT_SCAN_LIMIT_BYTES`) backwards; a line that does not parse ends the walk with nothing,
  so a record cut mid-write never yields a signal. The stamp is the marker record's own
  `timestamp`, parsed by `Timestamp::parse_utc` (`crates/agentlemancer-core/src/domain.rs`).
  `read_status_file` adds `Evidence::IdleSince { pid }` for `idle` with an integer
  `statusUpdatedAt`, beside the unchanged `Activity(Unrecognized{"idle"})`.
- **Rule Tr** (`crates/agentlemancer-core/src/reconcile.rs`, `apply_refusals`): runs after
  `apply_pane_surface`, before `derive_done` and `attach_causes`. G4 is evaluated **per live pid**
  rather than per status file present, so an unreadable or missing status file of a live process
  — which produces no `IdleSince` at all, and an unreadable one not even a `Process` link — is
  seen as an absence: its process is still counted through L2's pane, and an unreadable
  `<pid>.json` whose pid the process table shows declines on its own
  (`unreadable_status_file_names_a_live_pid`). Both G3's and G4's stamps must be fresh in
  `STATE_SIGNAL_VALIDITY_MILLIS` (review C2). G2 also declines on `blocked_on_own_screen` — the
  same predicate Rule Tl's BLOCKED transform lifts an `Unknown` on — so a hook's fresh Waiting
  beside a dialog on its own fresh screen stays Waiting (`RuleTrVerdict::DialogOnScreen`, s3-s5
  review F-1). G4 first requires every pid `rule_tr_live_pids` returns to have at least one row
  in the process table and every row attributed to Claude Code; one that is not declines
  (`RuleTrVerdict::ProcessNotClaudeCode`) rather than being filtered away, and Rule L is
  unchanged (s3-s5 review F-2).
- **Doctor**: `Reconciled::refusals` carries a `RefusalReading` (the refusal stamp, each `idle`
  pid and stamp, the `RuleTrVerdict`) for every Claude Code Card, so `gent doctor` prints under the
  Card's `== Derived ==` line `transcript: the turn ended with the user's refusal at …`,
  `status file <pid>: idle since …` and `rule Tr: applied: …` or `rule Tr: not applied (G<n>): …`
  — stamps, pids and fixed words only. A Card neither record speaks of prints no Rule Tr row.
- **Captures**: `docs/captures/2026-10-20-claude-2.1.303-*` — the dialog, the screen after a
  refusal, run 9's queued dialog, the question form and the plan approval (verbatim), run 1's
  refusal transcript tail (the `prompt_snapshot` attachment's `systemPrompt` and `tools`
  replaced by filler of the same byte length, so the tail still exceeds one scan window), and
  run 5's three status-file states (only the sampled keys were recorded).
- **Tests**: `crates/agentlemancer-core/tests/transcript_ends_refused_wait.rs`,
  `crates/agentlemancer-agents/tests/claude_code.rs`, `crates/agentlemancer/src/rules.rs`'
  `claude_2_1_303_screen_tests`, `crates/agentlemancer/src/doctor.rs`, `crates/agentlemancer-ui/src/theme.rs`,
  the reconcile property test, and J20's `j20_a_refused_dialog_reads_idle_refused_and_a_queued_one_stays_waiting`.

## Addendum (2026-11-12, Arc 22 slice 2): the bare interrupt ending — C7's F-C, ADR-0057's amendment

**Measured** (C7 case cc2F6, Claude Code 2.1.312, the operator's desk): Escape on a permission dialog, with the assistant
message carrying a trailing text block, wrote the rejected `tool_result` (`toolDenialKind: user-rejected`), then the `user` text
block `[Request interrupted by user]` — **without** ` for tool use` — then `system` `turn_duration`, and no `Stop` hook. The
Card stayed `Waiting · approval` until the process ended (`rule Tr: not applied (G3): no fresh refusal ending…`); every other
denial in the matrix wrote `… for tool use` and read `Idle · refused` within ≈1 s.

**Ruling** (OP-8, 2026-11-12, a state-rule change authorized for Arc 22 slice 2): the transcript's refusal ending accepts the
user record whose single text block is **exactly** `[Request interrupted by user]` as a second refusal text, in the same shape
(that record, then `system` `turn_duration`, sidechain records skipped, its own `timestamp` the stamp). Decision 1's gates G1–G4,
the freshness bounds, the stamps, the live pid and its `idle` status file, the queued-dialog and on-screen-dialog declines, the
reading `Idle` with `StateReason::RequestRefused` (`refused`, in both presentations; never Done) and the doctor's rows are
unchanged. The agents crate's `REFUSAL_MARKER` becomes the two-entry `REFUSAL_MARKERS`; core never reads the text and is not
touched. Decision 2(a) stands — the content must *be* a marker; a prompt quoting either, a prefix, a suffix or a trailing full
stop is no marker. The bare text is also what Claude Code writes when Escape interrupts a turn with no dialog [unmeasured
here]; Rule Tr cannot apply there because G2 requires an unanswered attention request as the Session's newest transition.
An unseen third interrupt wording reads Waiting until measured and added.

**Tests**: `crates/agentlemancer-agents/tests/claude_code.rs` (the committed sanitized cc2F6 tail,
`fixtures/claude-2.1.312-interrupt/`, and the bare marker's controls), `crates/agentlemancer-core/tests/transcript_ends_refused_wait.rs`
(unchanged: the gates), and J20's third test.
