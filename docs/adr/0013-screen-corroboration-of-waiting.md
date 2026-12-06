# ADR-0013: Screen corroboration of Waiting

**Status**: Accepted; amended 2026-10-12

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

> 2026-12-03: the test file `spike_screen.rs` cited below is now `crates/agentlemancer-e2e/tests/screen_text_recognition.rs`. This record's body is left as written.

> 2026-10-12 (Arc 14): the dialog recognizer below is retired — "is this screen a request?" is now
> the rule engine's verdict, spent by Rule Tl's BLOCKED transform on the same `Unknown` ⇒ `Waiting`
> licence (`ADR-0030`; the addendum at the end, "the matcher became a rule"). This record's body is
> left as written.

A Card that would otherwise read `Unknown` may be corroborated as **Waiting** by *looking at its
pane* — reading the pane's own visible text with one `wezterm cli get-text` and matching the
**measured** Claude Code permission-dialog signature. Screen text is **Corroborating** evidence in
ADR-0006's standing: it may fill a silence and may never contradict a report, its **absence proves
nothing**, and the single transition it is allowed to cause is `Unknown` ⇒ `Waiting`, with the
reason `screen` printed beside the state so a user can check the claim by walking to that pane.
The channel is claude-code only, capped at four panes per tick, and rotates when the cap binds.
Decided 2026-08-11.

## Context

**The deferral this closes.** "screen/pane-title corroboration" has been a named deferral since
wave 6, and `crates/agentlemancer-e2e/tests/spike_screen.rs` (2026-08-09) is why it stayed one. That
spike answered every *mechanical* question — and then recorded the honest reason it could not
ship:

> **Waiting (permission prompt)** — never on screen. Not captured, not implemented.
> **Waiting (questionnaire / `AskUserQuestion`)** — never on screen. Not captured, not implemented.

It went further and pinned that refusal as a test
(`waiting_is_never_claimed_because_no_waiting_screen_was_ever_captured`), with a comment naming the
failure it exists to prevent: *"deleting this test is the tell that someone shipped a
permission-dialog regex nobody ever photographed."* Everything below rests on a capture, because
that test says it has to.

**The capture, 2026-08-11.** A real permission dialog was finally on screen and was photographed
read-only, twice — plain and `--escapes`:

- `docs/captures/2026-08-11-claude-permission-dialog.txt`
- `docs/captures/2026-08-11-claude-permission-dialog-escapes.txt`

Provenance, from the files' own headers: WezTerm `20260810-043511-e723cf50` (nightly), **Claude
Code v2.1.227**, Sonnet 5 / Claude Max, cwd `~/git/agentlemancer`, pane 5 (179x45), workspace
`shadowrealm` — i.e. a Banished Session, still Waiting, which is itself a small vindication of
CONTEXT.md's "a Waiting Session in the Shadowrealm still reads as Waiting".

The dialog, verbatim from the capture:

```
───────────────────────────────────────────────────────────────────────────────────────────
 Bash command

   grep -n -i "powerlevel10k\|p10k\|starship" ~/.zshrc 2>/dev/null; …
   Check zshrc for p10k config and starship availability

 This command requires approval

 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and don’t ask again for: brew list *
   3. No

 Esc to cancel · Tab to amend · ctrl+e to explain
```

Four measured facts about that shape, each of which decides something below:

- **There is no box.** v2.1.x introduces the dialog with a single full-width `U+2500` rule and
  nothing else — so the spike's own recognizer, which gates on an *input box* (a `❯` line with a
  rule directly above **and** below), finds no frame here at all and would answer `None`. The
  2.1.226 chrome it was written against is already gone.
- **`❯` does not discriminate.** The selected option is marked with the same glyph Claude Code
  draws at its input prompt.
- **The dialog is not bottom-anchored.** It sits mid-screen (row 32 of 45), with blank rows below
  it, so position carries no signal.
- **The middle dots in the footer are `U+00B7`**, and the option list's apostrophe is `U+2019` —
  the sort of detail that makes "type the marker from memory" a bug.

**Why this evidence channel is worth having at all.** ADR-0006 gave Claude Code three more hooks
precisely because Waiting was unobservable for two of the three ways it happens — but hooks only
exist for a Session whose user installed the Integration, and only for events fired *after* they
did. A Session started before the install, or by a user who never installed anything, has exactly
one signal family: its own store, which says nothing about permission prompts. Its Card reads
`Unknown` while an agent sits on screen asking a human a question, which is the sidebar's whole
job to notice.

**Why it is dangerous, in one sentence.** Screen scraping is reading another program's chrome,
undocumented and version-fragile (Hyrum's Law), *and* it costs a process spawn per pane per tick —
so it must be able to rot into silence rather than into a wrong state, and it must not be allowed
to stretch a tick.

## Decisions

### The signature, and the match rule

Three anchors, each quoted byte-for-byte from the capture into `agentlemancer_core::screen::DialogAnchor`:

| Anchor | Line |
|---|---|
| `Question` | `Do you want to proceed?` |
| `RequiresApproval` | `This command requires approval` |
| `KeyHints` | `Esc to cancel · Tab to amend · ctrl+e to explain` |

**The rule: `Question`, plus at least one of the other two, each matching a whole line** of the
plain `get-text` output, compared after trimming that line's own leading and trailing whitespace.

- **Whole-line, not substring.** Prose *about* a permission prompt — a transcript, a diff, a design
  document — mentions these sentences inline, and the spike proved that hazard is not hypothetical
  (`prose_that_quotes_a_marker_is_not_a_marker`). The trim is not decoration either: `get-text`
  right-pads every row to the pane's width and the dialog indents its own lines by one space, so
  without it an exact comparison could never match anything.
- **The question is required** because it is the sentence that makes the screen a *request*. The
  other two are optional because one of them is worded for a single tool family ("This **command**
  requires approval") and a permission prompt for some other tool plausibly carries a different
  reason line under the same question and the same footer.
- **`❯` is not an anchor** (it is the input prompt's own glyph), and **the `U+2500` rule is not an
  anchor** — it is chrome, it is the first thing a release restyles, and the spike measured exactly
  what happens to a recognizer that leans on chrome.

**A changed wording simply stops corroborating.** If a future Claude Code rewrites all three lines,
the recognizer answers `Nothing`, Rule Sc does not fire, and the Card reads `Unknown` again — the
same state it read before this wave existed. That is the only failure direction this channel is
permitted to have, and it is the reason the rule is positive-recognition-only with no negative
arm anywhere in it.

**The residual, stated rather than papered over.** A screen that *literally displays these lines
as lines* — a transcript in which the agent quotes its own dialog, or this very ADR open in a pane
— can corroborate `Waiting` for a Card that is merely `Unknown`. Nothing in plain text distinguishes
a dialog from a faithful quotation of one; the `--escapes` capture does (the dialog's accent
`38:2::177:185:249`), and reading the styled form was considered and rejected: colour is the most
volatile thing on the screen, and a recognizer keyed to a theme would rot on a user's own config.
The likeliest instance by far is **developing agentlemancer itself**: `cat`-ing the capture file, or
this record, inside a Claude Code Session that agentlemancer is probing puts all three anchors on screen
as whole lines and reads that Card `Waiting · screen`.
The cost of the residual is bounded by everything else in this record — it can only affect a Card
with no other signal, it can only over-state attention (never the cardinal sin of `Idle`-when-
`Waiting`), and it clears itself the moment the text leaves the screen.

### Rank: Corroborating, and the one transition

`reconcile` gains **Rule Sc**, applied after Rule S and Rule V and nothing else:

> A Card that Rule S left `Unknown`, whose pane Rule V verified **this tick**, and whose pane's
> own text this tick read as a permission dialog, becomes `Waiting` with
> `StateReason::ScreenCorroborated`.

**A screen fills silence — it neither outranks a report nor breaks a tie between two.** What it
cannot do is structural, not promised:

- **It never contradicts a report.** It is only consulted on `Unknown` — and a surviving `Reported`
  claim always resolves Rule S to a state (`Busy`, `Idle`, `Waiting`, or the
  `Unknown`/`AttentionUncorroborated` that *is itself* an unconfirmed attention claim). So there is
  no reachable tick on which a screen overrides what the hooks said. The rule's placement is the
  proof; there is no precedence table to get wrong.
- **It never settles a disagreement.** An `Unknown` carrying `StateReason::SourcesDisagree` is
  declined outright. That reason is not "nothing was heard" — it is two fresh claims of equal
  standing contradicting each other, which Rule S refuses to tie-break (never a default) — and
  answering it with a third, weaker source would erase the disagreement from the one surface a
  user can see it on. The Card would read settled when the whole point is that it is not. So the
  gate is *silence*, not merely `Unknown`: the reason is matched exhaustively, and a new cause of
  `Unknown` has to decide for itself which of the two it is.
- **A contested pane corroborates nobody.** Rule Sc runs **after** Rule V's last word drops a pane
  that two Cards both correlate to, so both claimants' panes are already `None` when a screen is
  looked for. One question, asked once, in a pane whose owner is genuinely unknown, can therefore
  never summon a human on two Cards at once — and it is the *sequencing* that guarantees it, not a
  test.
- **Its absence proves nothing.** A pane not read, unreadable, or read and unmatched leaves state
  and reason exactly as Rule S produced them. There is no arm in the rule that produces anything
  from *not* matching: it can never downgrade, withdraw, or assert not-Waiting.
- **It grants no liveness and mints no pane.** A `Dead` Card is never even asked. Text in a
  terminal is not evidence that a process exists — a dialog frozen on the screen of a pane whose
  agent has exited is exactly the thing this refuses to read.
- **Nothing is remembered.** Screens live in the tick's own `TickSnapshot::screens` and nowhere
  else, so the `Waiting` disappears with the dialog rather than sticking.

A reading older than `SCREEN_VALIDITY_MILLIS` (5 s) is ignored. In production the shell reads a
screen inside the pass whose `now` stamps it, so every honest reading is milliseconds old; the
window is defense in depth, and it is short because a screen *is* "what is visible now" — the spike
established there is no scrollback behind an alternate screen to widen it with.

**Rendered `Waiting · screen`.** The reason is not decoration: `Waiting` on a hook report and
`Waiting` on a dialog read off the screen are the same summons resting on very different evidence,
and only one of them can be verified by looking. It is the only reason a *known* state carries.

### The cost bound: measure the gate before the spawn

One `get-text` is one process spawn — 8-13 ms, against 7 ms for the `wezterm cli list` every tick
already runs (spike Q3, measured twice). So a pane is read only when all three hold, and **all
three are evaluated before any process exists**:

1. the Card's Agent Program has a photographed signature (claude-code; opencode has none);
2. Rule V verified a pane for it **this tick**;
3. it reads `Unknown` — the only state Rule Sc may move.

`SCREEN_PROBES_PER_TICK = 4`: about 40 ms of a one-second tick, and a machine with more than four
such Cards at once is exactly the machine whose tick must not be stretched by a diagnostic channel.
When the cap binds, `screen::plan_probes` **rotates** — the next tick starts after the last Card
probed and wraps — so no Card is starved while another is read every second. A cursor naming a Card
that is no longer eligible restarts at the top: a bounded unfairness, arising only because the
eligible set itself changed, and preferable to remembering an index into a list that is rebuilt
every tick.

**And the honest worst case, which 40 ms is not.** Those numbers are a quiet machine's. Every
`wezterm cli` call in this codebase runs under `CALL_TIMEOUT_MILLIS` (2 s), so a tick that already
spent up to 2 s on its `list` could in principle spend four more `get-text` calls of up to 2 s
each — a bound of seconds, not milliseconds, on a mux that has stopped answering. The count alone
cannot fix that, because the count bounds *how many* processes, not *how long they take*. So the
shell adds the other half: `gather::SCREEN_BUDGET_MILLIS = 200`, an elapsed wall-time budget
measured **in the shell** (the core never reads a clock) around its own reads and checked *between*
them. A probe whose turn comes after the budget is spent is declined `NotProbed::BudgetSpent`,
carrying the milliseconds actually spent, and the rotation cursor advances past the last pane
*actually asked about* — so the budget is a deferral like the cap and never a starvation. What this
bounds honestly is the probing **tail**: a single call already in flight remains the call timeout's
business, and one such call is the irreducible cost of asking anything at all.

**Who pays it, stated as a population rather than as rarity.** A user with no Integration installed
has claude-code Cards that read `Unknown` *permanently* — that is the exact population this channel
exists for — so for them a probing tick is the **steady state**, not an exception. "The ordinary
tick spends nothing" is true only of a user whose Cards all carry hook reports, and they are not
who this wave is for. The cost story is therefore the cap, the budget and the rotation: at most
four `get-text` spawns a second, bounded in wall time, shared fairly.

The plan is **total**: every Card in the tick is either probed or declined with a reason
(`StateIsKnown`, `PaneNotVerified`, `NoSignature`, `CapReached`), which is what makes `gent doctor`
able to answer "why was this pane not read?" without a debugger. `NotProbed` carries one more
variant the *plan* never produces — `BudgetSpent`, above — because the budget is wall time and the
core does not read a clock; the shell reports it in the plan's own vocabulary so the report stays
total across both halves. The same shell-side guard declines a plan entry whose `VerifiedPane`
carries any tick but the one being probed, as `PaneNotVerified`, which is exactly what it is:
unreachable through `plan_probes`, and defense in depth against reading a stranger's terminal after
a mux restart.

### The tick crosses the mux twice, on purpose

Deciding *which* panes are worth a spawn needs this tick's **derived** truth, which does not exist
until `reconcile` has run. So a probing tick is: `gather` → `reconcile` → `plan_probes` → read →
`reconcile` again over the same snapshot plus one field.

**Rejected: carry the screens into the next tick** (probe after reconcile, weigh next time). It
costs a full second of latency on the one state whose entire job is to summon a human, and it
weighs a screen read against tick *N*'s panes using tick *N+1*'s facts.

**Why a second pure pass is cheap enough.** `reconcile` is a pure fold over vectors with no I/O; a
second pass costs microseconds against the ~10 ms the probe itself costs. It runs **only** when a
probe actually returned a screen — the ordinary tick, with nothing to corroborate, does not plan,
does not spawn, and does not re-reconcile. And it cannot oscillate: the rule is monotone
(`Unknown` ⇒ `Waiting` only), so the second pass can never change which panes the first would have
chosen.

The second pass is handed the first pass's tracking and the two `changed` flags are **or**ed —
`reconcile` reaches its tracking fixpoint in one pass (its own property test), so the second
reports `false` for work the first one did, and dropping that would drop a `state.json` save.

### Architecture: text enters as data, classification is pure

- **Port.** `Mux::read_screen(&VerifiedPane) -> Result<String, MuxError>`. It takes a
  `VerifiedPane` for the same reason `activate` does: the compiler rules out reading a *remembered*
  pane id, which after a WezTerm restart would be reading a stranger's terminal (Blast Radius).
  Production runs `wezterm cli get-text --pane-id N` — **no `--escapes`** (styling is what rots
  first) and **no `--start-line`** (it cannot reach behind an alternate screen, so asking would
  spend the same process while implying agentlemancer can see a dialog that was dismissed).
- **Failure is absence, never a dead tick.** Every `MuxError` here means the channel said nothing,
  which is what an unrecognized screen means too. The pane that closed between Rule V's
  verification and the read is the ordinary residual of polling.
- **Classification is pure core** (`agentlemancer_core::screen`), a function from text to a verdict,
  tested against the capture's own bytes via `include_str!` — the capture *is* the test input, so
  the empirical basis cannot drift from the rule it justifies.
- **Nothing read is ever rendered.** The text is matched and dropped; the only strings this module
  hands back are its own `&'static str` anchors. This is wave 30's lesson in its sharper form —
  that wave's escape sequence came out of another program's *file*, and this is a live terminal's
  cell contents, which can hold anything at all. `gent doctor` prints anchors, never bytes off a pane.

### `gent doctor` gains `== Screen ==`

Per probed pane: what was read and what matched, **in the corroborator's own words** (the anchor
literals). Per declined Card: the reason, in the plan's own vocabulary. It is also the **only**
place a probe *failure* is shown, spelled with its consequence attached ("nothing was concluded
from it"). The sidebar deliberately raises no notice for one: an optional corroborating channel
falling silent is not a degradation a user can act on, and a per-tick notice for a pane that closed
would be noise about a non-event. This section exists because this is the one evidence channel that
*costs* something, and a cost the user pays is a cost the report must be able to justify
(Observability Before Optimization).

### The prime directive is untouched

`read_screen` is a **read**: it asks the mux what its own terminal model already holds and touches
neither the pane nor the process in it. Nothing is written, signalled, or activated, and the
observed program cannot tell it happened. PRINCIPLES.md's enumeration of the places agentlemancer
*reaches into* others' panes (the fourth being wave 20's portal animation, which writes to a tty
device) is therefore not extended by this wave — this is an observation, in the same family as
`wezterm cli list`, and it is listed here so a later reader does not have to re-derive that.

## Open captures

Two states that were wanted and are still not implemented, recorded exactly as `spike_screen.rs`
recorded them — **as absences, not as regexes waiting to be written**:

- **`AskUserQuestion` (the questionnaire).** ADR-0006 named it as one of the three ways a Claude
  Code Session waits for a human, and it has *never been photographed*. No anchor for it is
  invented here. Its hook (`PreToolUse` matched on `AskUserQuestion`) covers it for users who
  installed the Integration, which is precisely the population screen corroboration is not for.
- **opencode, every waiting state.** No opencode dialog has ever been captured in any form, so
  `has_signature(Opencode)` is `false` and `corroborate` answers `Nothing` for it unconditionally,
  whatever is on the screen — including a pane that happens to be displaying Claude Code's dialog.

Both are cheap to add the day someone photographs one: an anchor, a capture in `docs/captures/`,
and a test that feeds the bytes. Neither may be added before that.

## Consequences

- `StateReason` gains `ScreenCorroborated`, and every exhaustive match on it breaks until it is
  considered. That breakage is the todo list, as designed.
- `TickSnapshot` gains `screens` — the one field `gather` cannot fill, since its input is derived
  truth. Empty is the ordinary value and produces exactly today's Cards, so every existing test and
  fixture reads unchanged.
- `Mux` gains `read_screen`; both implementations and the fake gain it too. `FakeMux` gains
  `set_screen`/`fail_next_read_screen`, and a `Mux` impl for `Arc<FakeMux>` so a test can hand a
  fake to a shell and keep a handle on it.
- The e2e stub gains two commands whose whole effect is what a `get-text` would see —
  `screen <path>` (draw a file, emit **no event at all**) and `wipe` — and journey **J9** drives
  the wave end to end: dialog on screen ⇒ `Waiting · screen`; dialog wiped ⇒ `Unknown` again.
- Nothing about this channel is configurable. There is no switch to turn it off, because there is
  nothing to turn off on a tick with no `Unknown` claude-code Card in a pane, and a user who has
  one is a user the sidebar is currently failing.

## Addendum (2026-10-12, Arc 14): the matcher became a rule

Everything above this line is the 2026-08-11 record, unamended. What moved is **who decides that a
screen is asking for a human**; what did not move is everything this record was actually about — the
**authority** of a screen reading, and the one failure direction it is allowed to have.

1. **The recognizer is retired; the licence is re-voiced.** `screen::DialogAnchor`, its three
   anchors, `has_signature` and `corroborate` no longer exist. `agentlemancer-core/src/screen.rs` keeps
   the two facts that belong to its cost decision — which Cards are worth a `wezterm cli get-text`
   (`plan_probes`, `SCREEN_PROBES_PER_TICK`, rotation) and how long a reading may be believed
   (`SCREEN_VALIDITY_MILLIS`) — and nothing else. "Is this screen a request?" is now the rule
   engine's verdict: `RuleSet::evaluate` picks a `Blocked` outcome, and **Rule Tl's BLOCKED
   transform** spends it on exactly the transition this record licensed, `Unknown` ⇒ `Waiting`, on
   the same gates (a silence rather than `SourcesDisagree`, a verified pane that is the Card's own,
   a fresh reading of *that* pane this tick, a `Blocked` pick on the screen channel, a contested
   pane saying nothing about anybody) and with the same reason, `StateReason::ScreenCorroborated`,
   which still renders `screen` so an operator can walk to the pane and check (`ADR-0030`).
   Corroborating standing,
   absence-proves-nothing, positive recognition only, Claude Code only, no configuration: unchanged.
   **No third `ClaimStanding` was created for the engine** — the operator ruled that down; a screen
   has the same rank it has had since this record, and a title picked by the same engine has one
   bounded licence of its own, named in `ADR-0030` rather than generalized.
2. **The signature changed shape, and that is a real change in the net, not a rename.** The 2026-08-11
   capture is kept byte-for-byte in `docs/captures/` and still feeds the tests and journeys, but the
   manifest does not restate the three whole-line anchors: `This command requires approval` names no
   rule at all, and the blocked rules that do recognize the capture match case-insensitive phrases
   (`do you want to proceed?`, `esc to cancel`, `tab to amend`, `ctrl+e to explain`) across a region
   instead of comparing whole lines. The net is therefore **wider in one direction and narrower in
   another**, and both are on the record: more Claude-era dialogs and questionnaires are recognized
   than the three anchors ever covered, and the whole-line discipline that kept prose *about* a
   dialog from reading as one is weaker than it was. The residual this record stated is correspondingly
   wider — a transcript that quotes a prompt can now be matched by any blocked rule, not only by an
   exact line — and it is bounded exactly as before: a Card with no other signal, over-stating
   attention only, cleared the moment the text leaves the screen.
3. **The two open captures stay open, re-spelled.** The gate is no longer "does this harness have a
   signature" but `screen::probed_by_rules`: a Harness with no rule file is `NotProbed::NoSignature`
   and never costs a spawn. Claude Code is the only harness with a file, so opencode and omp are
   still never asked of their screens — and they now report their waiting states through their own
   channels instead (`ADR-0011`'s addendum, `ADR-0028`), which is where those absences went. An
   unphotographed screen is still not a rule; the rule file is a reviewed artifact, and a new harness
   means a capture first.
