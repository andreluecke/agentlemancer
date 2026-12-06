# ADR-0007: Arrival integrity: spawn receipts, auto-designation, and pane names a human recognizes

**Status**: Accepted

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

> 2026-08-09: "focus slot" is now the **Portal** — see CONTEXT.md. This record's body is left as written.

One come-here press must produce one arrival, and every surface that talks about where it landed
must describe a place the user can find. Four decisions, one wave: agentlemancer **remembers the spawns
it performed** for a bounded window and stops offering to repeat them; a focus-slot arrival that
finds no valid slot **becomes** the slot; `gent doctor` reports the slot it **validated** rather than
the bytes in the sidecar; and every user-facing sentence that names a pane names it the way the
slot picker does. Decided 2026-08-09. The fifth decision of the same investigation — reading a
Session id back out of a process's `argv` — is an amendment to the signal model and lives in
ADR-0002's addendum of the same date.

## Context

One live incident, reconstructed in full in ADR-0002's addendum: a resumed opencode Session emits
no plugin event, so its Card stayed `Dead` with the agent visibly running, and each come-here press
spawned another `opencode --session <id>`. Two live processes, one Session.

The argv channel (ADR-0002) closes the *detection* half: from the first tick after the spawn, the
process table names the Session and the Card is alive. What it does not close is the window
**before** that tick. `core::plan`'s Rule R has carried that window as a written-down, unclosed gap
since wave 17 ("the spawn-to-first-signal window — a gap this rule does not close"), and named the
two candidate closures: an argv-derived link in `reconcile`, or a bounded spawn receipt remembered
by the shell. This ADR takes the second one as well, because they close different halves and only
together do they close the window: detection needs a tick, and a keystroke does not wait for one.

Two smaller findings from the same investigation, both of the same "say what you actually know"
family:

- **`gent doctor` printed `focus slot: pane 29` as if it were a fact**, while the running sidebar
  showed `focus slot gone` for the same sidecar and the same missing pane. `doctor`'s own field
  documentation said it read the file and did not validate it — honest in the code, invisible in
  the report, which is where the user actually looks when they are already confused.
- **Every sentence agentlemancer writes about a pane says `pane 5`.** A pane id is agentlemancer's join key
  and the user's nothing: it changes when `WezTerm` restarts, it appears nowhere in the terminal
  the user is looking at, and the one place agentlemancer already knew better — the slot picker, which
  lists tab, folder, and who lives there — kept that knowledge to itself.

## Decisions

### A spawn receipt: agentlemancer remembers, for 45 seconds, that it started something

`execute` mints a `SpawnReceipt { card, pane, at }` on — and only on — the success path of a
`Command::Spawn` that **resumed** a Session, in the same step that reports the outcome. It travels
back to the shell on `Batch::receipts`, exactly as a focus-slot rotation's `Batch::focus` already
does, and the shell keeps the list in memory for the run.

**One outcome, one receipt, and never inferred.** The receipt is written iff the mux **reported a
pane for the spawn**, in the arm that read that pane id, from that pane id. That is `Ok` — and
also `MuxError::ParkFailedAfterArrival`, which is an error about the *previous occupant*: its
entire meaning is that the newcomer arrived and only the parking half failed, so a process was
started and a receipt is a record of a started process. Withholding one there would re-arm exactly
the press this decision exists to stop, on the arrival that went least smoothly. Everything that
genuinely started nothing — the mux unreachable, the `cwd` gone, a slot unresolved before anything
was attempted — leaves nothing behind, which is what makes an immediate retry of a *failed* spawn
correct. There is no later reconstruction from "we planned a spawn" or "a pane appeared".

**Summon mints none, deliberately.** A fresh Session has no id yet, so there is no Card to hang a
receipt on — and a second Summon is a second Session, which is exactly what Summon promises. The
hazard being closed is *two processes on one Session*, which only a resume can create.

`SPAWN_RECEIPT_VALIDITY_MILLIS = 45_000`, judged rather than tuned, and stated so it can be
falsified: it must exceed a cold `opencode`/`claude` start on a loaded machine (seconds, dominated
by the runtime's own module resolution) plus one poll interval plus one adapter pass, and it must
stay far below the point where a user reasonably concludes the spawn simply failed. Freshness is
Rule F's, unchanged — `is_fresh`, so a skewed clock is a contradiction rather than an eternity.
Receipt expiry restores **exactly** today's behaviour, with no residue.

Two consumers, one rule (`SpawnReceipt::is_fresh`), so they cannot disagree:

- **`reconcile`, Rule D.** A Card with no live-process evidence, every surface readable, **and a
  fresh receipt** is `Unknown` with `StateReason::JustSpawned { millis }` — not `Dead`. This is not
  a guess about the world: agentlemancer performed the spawn and the mux answered with a pane. Rule D's
  precondition is that every surface which *could* have shown liveness was readable, and the
  surface that would show this one is a process table that has not been crossed since. `Unknown` is
  the honest label CONTEXT.md already defines for "liveness itself could not be established"
  (widened 2026-08-07 for exactly this class), and it is strictly weaker than `Dead`, never
  stronger than the evidence. The reach reasons still win when they apply: a degraded surface is
  the more actionable explanation.
- **`core::plan`, Rule R and Rule P.** `PlanFacts` gains `just_spawned: Option<i64>` — the receipt's
  age when one is fresh for *this* `Intent`'s Card, computed by the shell from the same rule. It is
  checked **before** `NotDead` and before `CallPaneNotVerified`, so the better-informed refusal
  wins (the ordering ADR-0006 established for `Detached`), and it answers
  `RefusalReason::JustSpawned`, whose prose says what agentlemancer did, when, and that the next ticks
  will show it.

**Why `plan` reads the receipt directly instead of reading the Card's state.** A keystroke acts on
`self.derived`, which is a tick old; a receipt minted a hundred milliseconds ago is not in it.
Routing the guard through `PlanFacts` — which the shell rebuilds at every single `act`, never
caches — is what makes the *second press* safe rather than the second tick. This is the same
failure wave 18 shipped and had to fix in this exact glue (a cached validated slot), and the answer
is the same one: the value is recomputed at the point of use, and nothing holds it.

**Rejected: confirm-gating the second press instead of refusing it.** The obvious shape — "a pane
was started 4s ago; start another anyway?" — was the brief for this wave and is not what landed.
A second `opencode --session <id>` is not a second Session; it is a second *process on one
Session*, which is precisely the state that broke Card = Session outside agentlemancer's model. A
confirmation offers the user a choice whose "yes" branch is the defect. There is nothing here to
consent to, so the honest answer is a refusal that explains itself — and the user who genuinely
wants another agent in this folder has Summon, one key away, which starts a Session that really is
their own. Recorded as a deviation from the wave's brief rather than quietly narrowed.

**Rejected: persisting receipts.** They would be a third name in the data dir, which is a one-way
door (PRINCIPLES.md "Reversibility"), for a value whose entire lifetime is shorter than the restart
that would need it. Losing the list costs exactly what not having it costs — today's behaviour, for
under a minute. In memory, per run, never written; this is why this ADR adds no file and no schema.

### A focus-slot arrival that finds no valid slot becomes the slot

In `arrivals.mode = "focus-slot"` **only**: when an arrival cannot rotate — nothing designated, the
designation failed its witness, or the slot was disqualified — it appends at the right edge as it
does today, **and the pane it just placed becomes the designated focus slot**, witnessed from a
fresh pane listing and written through the same sidecar path `gent focus` writes. The next arrival
rotates into it. So the second come-here displaces the first into the Shadowrealm instead of
growing the tab, which is the behaviour the mode exists for, from the first arrival rather than
after a manual `gent focus`.

**This narrows ADR-0005's own rejection, and the narrowing is the whole argument.** ADR-0005
rejected a sticky slot — "remembering *the pane arrivals last landed in* … and treating that as the
slot" — on the ground that guessing wrong means *an unrelated pane*, somebody's editor or a `psql`
session, is silently moved to another tab. That reasoning does not reach this case and the
difference is structural, not a matter of degree: the pane designated here is one **agentlemancer itself
just created or moved, this instant, because the user asked for this arrival**. It is never a pane
the user was using for something else, because it did not exist a moment ago (a spawn) or the user
just asked for it to come here (a Call). The pane a later rotation displaces from it is therefore
one of the user's own arrivals, going to the Shadowrealm alive and still working — the design's
ordinary path, not the harm ADR-0005 was protecting against. What stays rejected, verbatim, is
inferring the slot from a pane agentlemancer did not place: no "biggest pane", no "last active", no
sticky memory of where the user happened to be.

**One outcome: designation happens iff the placement succeeded**, recorded on the same `Executed`
this `Command` reports and adopted by the shell in the same step it adopts a rotation's `focus`. An
arrival that failed to place moves nothing.

**Three exclusion layers, reused rather than re-derived.** The picker never offers agentlemancer's own
pane or a pane in the Shadowrealm; `execute::disqualification` refuses a designated slot that is
either of those before the mux is ever called; and auto-designation runs that *same function*
against the pane it is about to designate and declines when it answers `Some`. The function moves
from `run` to `execute` for that reason: two callers, one rule, no second spelling.

**The witness costs one `wezterm cli list`.** A pane agentlemancer created this instant is not in this
tick's pane list, and a designation with no witness is treated downstream as no slot at all
(`FocusSlot::witness`), so auto-designation takes a fresh listing to witness the newcomer — the
same thing `Mux::spawn_into_slot` already does internally for a rotation, made explicit here.
A listing that fails means no auto-designation and a notice saying so: the arrival still landed,
and nothing is designated on evidence that was not obtained.

### `gent doctor` reports the slot it validated, never the bytes in the sidecar

`doctor` runs `validate_slot` against its own tick's pane list — the *same* function the sidebar
runs, not a second implementation — and reports the validated result, the remembered value labelled
as remembered, and, when the two disagree under `arrivals.mode = "focus-slot"`, the same
`focus-slot-gone` notice with the same remedy the sidebar shows. Sharing the function is the point:
a report that words its remedy differently from the screen is a report that has to be reconciled
with the screen by hand, at the exact moment the user has already lost confidence in both.

`doctor` keeps raw pane and tab ids everywhere, and gains nothing from the naming decision below:
it is the surface a reader uses to check ids against `wezterm cli list`, and prose there would cost
the report its one job.

### Every user-facing sentence names a pane the way the picker does

One helper, `agentlemancer_ui::describe_pane`, renders a pane as **"your `<occupant>` pane in
`<folder>` (pane N)"** from the three facts the slot picker already shows — the pane's folder, its
occupant, and its tab — degrading a clause at a time to exactly what was observed, and never past
`pane N`, which is always true. Every prose surface that names a pane the user already has calls
it: the focus-slot designation flash (in-TUI and from `gent focus`), the focus-slot-gone notice, the
rotation's displaced-occupant and park-failure notices, the disqualification notice, Jump's and
Call's success lines.

**A pane agentlemancer created this instant keeps the bare id, deliberately.** There is no observation
of it yet — that is the same fact spawn receipts exist for — and "your zsh pane in ~/git/x" for a
pane whose contents nobody has looked at would be an invention. `started in pane 12` is the true
sentence; the next frame shows the Card.

The occupant is the strongest thing known about the pane, in one fixed order: the tracked Card's
own title, else the Agent Program attributed to the pane's tty, else the kernel's accounting name
for the pane's single process when the tty holds exactly one distinct one (`zsh`), else nothing.
`PaneOccupant` gains that last field, on the same "exactly one, or `None`" discipline the program
field already uses — a tty running a shell *and* something else names neither, because naming one
would be a guess about which the user means.

#### Addendum, wave 21: the footer's remedy-first budget

QA found the cost of the paragraph above at the width people actually run the sidebar at. A pane
description spelled whole is sixty cells of `/private/var/folders/…`, and the footer wraps to
`FOOTER_MAX_LINES` and then truncates — so at 49 cells, and at `MIN_WIDTH`, the words that
survived were the description and the words that were cut were the ones the user needed: a
refusal's remedy (`press b…` instead of `press backspace to resurrect it here instead`) and a
success line's news (`it is now your focus slot`, `still running`). The messages were honest; the
budget was spent on the wrong half.

**Clauses rank, and the budget is spent from the bottom:** (1) what happened or what was refused,
with the Card's own title; (2) the remedy or the news; (3) the pane description. So every footer
message carries **two written forms** — `FooterMessage { full, compact }`, and
`RefusalReason::compact` beside its own `Display` — composed at the same site from the same facts,
and `render::wrap_footer_message` picks the longest that *fits*, measured with the same wrap the
footer draws with. `FOOTER_MAX_LINES` is unchanged.

**The compact form degrades a pane to `bare_pane` — `pane 5` — and never to a shortened path.**
That is consistent with, not a reversal of, the decision above: what this ADR ruled out was a path
*abbreviated* into something that could name the wrong folder. `pane 5` claims less and lies about
nothing; it is the same last resort `describe_pane` already falls back to for a pane nobody has
observed, reached here because there is no room rather than because there is no evidence. A form
that does not fit is still cut with the mark, visibly, exactly as before: this decides which
sentence to show, and never invents a shorter one.

## Consequences

- `ProcessObservation` gains `names_session`, `TickSnapshot` gains `spawns`, `PlanFacts` gains
  `just_spawned`, `StateReason` gains `JustSpawned`, `RefusalReason` gains `JustSpawned`,
  `PaneOccupant` gains `command`, and `AgentProgramAdapter` gains `session_in_argv`. Every
  exhaustive match and every struct literal breaks until it is considered; that breakage is the
  todo list, as designed (ADR-0006's own phrasing).
- `Mux` gains nothing. Auto-designation is a fresh `list_panes` in `execute`, not a fifth method:
  the port already answers this question and a second spelling of it could disagree with the first.
- No new file, no new data-dir name, no schema. Receipts are per-run memory; the focus slot's
  sidecar is the one ADR-0005 already documents as not a one-way door, and auto-designation writes
  the same two fields `gent focus` writes.
- `docs/wezterm.md` gains a caveat the same investigation earned: `background_child_process` gets
  no shell and no `.zshrc`, so a keybinding must spell `gent` (and `wezterm`) as an **absolute path**,
  and the toast stays so a failure is visible rather than silent.
- PRINCIPLES.md's Blast Radius lens is unchanged: nothing here adds a place where agentlemancer writes
  into an Agent Program's domain, and the one new reach into the observed world — reading `argv`
  from a process table agentlemancer already read — is a read.
