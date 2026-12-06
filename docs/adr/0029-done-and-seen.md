# ADR-0029: Done, and the attention that clears it

**Status**: Accepted; attendance amended by [ADR-0041](0041-unread-and-the-shimmer.md) (2026-10-21): a focused pane no longer
clears a Done — a completed Jump or a read (a click on one of the Card's rows, `enter`) does, and
the zoom clause and "a turn that ends while its own pane is focused never shows `Done`" are
withdrawn
**Date**: 2026-10-12 (Arc 14)

## Context

Every state agentlemancer had ever drawn was a claim about the *agent*: alive or not, working or
waiting, asked for or not. `Idle` therefore carried two facts the operator cannot distinguish from
the sidebar — a turn that ended forty seconds ago and wants to be read, and a turn that ended
three days ago and was read at the time. The only way to tell them apart was to walk to the pane,
which is precisely the walking this tool exists to remove.

`Done` is the third of the intent's three sentences: a **finished turn nobody has looked at**. It is
not a claim about the agent — the agent is `Idle` and stays `Idle` — it is a claim about the
**operator's attention**, and attention is not something any harness reports. It has to come from
two inputs agentlemancer never had:

- **focus**, which WezTerm knows and agentlemancer did not ask about (ADR-0025's bridge reports a
  *transition* the user performed while armed; nothing reported the *level* — which pane is focused
  right now), and
- **attendance**, which is a fact about agentlemancer's own actions.

Both are observation, and both can be absent or stale, which is why this record is mostly about
what may *not* be concluded. Everything here is bounded by the same two refusals the intent names:
**never fabricate a finished turn** (an interrupted turn, a restart, or Claude's 60-second
`idle_prompt` nag must not raise `Done`), and **never lie about having been looked at**.

## Decision

### The state, and the rule that owns it

`CardState::Done` is a sixth variant, plain-labelled, themed, and drawn as `✓` (`+` under the ascii
tier, the Font Awesome `fa-check` cell under the nerdfont tier — ADR-0014's tiers) with the word
`Done`, its own `state.done` colour, and the list header's `◆n ✓m` count (Q10). It is never rendered
from anything read off a pane (ADR-0013, ADR-0026).

**Rule Dn** derives it, and its position is the rule: it runs *last*, after every rule that can
produce an `Idle` (Rule S, Rule Tl's IDLE transform), because `Done` is not a competing claim about
the agent but a fact layered onto the state the state rules settled. Three gates, each of which
declines with nothing written (`reconcile::derive_done`, the only writer):

1. the state is `Idle`, and **not** the `Idle` Rule Tl's IDLE transform produced — a turn ended by a
   `✳` title is not a turn that ended, so `StateReason::TitleEndsStaleBusy` declines (ADR-0030);
2. the Session's fold carries a **turn-end edge** (`FoldedSession::turn_end`);
3. that edge is **unseen**.

The `StateReason` beside a `Done` is the one the `Idle` resolution produced: `Done` adds a fact
about attention, not a new derivation, so this record mints no new reason. `Done` is never a
stand-in for `Unknown` or for `Idle`, and no engine outcome creates it.

### The edge: one turn end, however often it is reported

`TurnWorking`/`Finished`/`TurnErrored` (`agentlemancer-core::events_fold`) are the meanings; the edge is
the **first `Finished` of the maximal run of `Finished` that ends the fold**, with no other
transition after it, stamped by that first `Finished`. This is Idempotency & Replay applied to a
state: Claude Code re-reports its `idle_prompt` notification every ~60 s and opencode spells some
finishes twice, and each repetition lands on the same run with the same stamp, so a long-pending
turn cannot re-raise a `Done` that was already cleared and cannot age. A **later non-`Finished`
transition raises the run's boundary and prunes its members**, which is why a turn that resumed and
ended again is a fresh edge.

An **interrupted or errored turn is `TurnErrored`, not `Finished`, and so has no edge at all** — the
Ctrl+C the operator was standing at is never celebrated as finished. The two producers of that
spelling are opencode's `session.error` (with `aborted` as event detail for
`MessageAbortedError`) and an omp `agent_end` that carries `"aborted":true` (ADR-0028's addendum);
omp reports an interrupted turn as an ordinary `agent_end`, so without that stamp A1's all-three-
harness `Done` would lie about the one case an operator interrupted on purpose.

### Focus is a port method, and reads a level

`Mux::focus` (`agentlemancer-core/src/ports.rs`) asks `wezterm cli list-clients --format json` **once per
tick, in `gather`, and by nothing else**, and folds the whole listing into one value
(`crates/agentlemancer-system/tests/wezterm_focus.rs` pins the parsing):

```rust
pub enum FocusReading {
    Known(PaneId),   // every client that names a focused pane names this one
    NoClients,       // the mux listed none — a headless mux (`[]`, measured)
    NoFocusField,    // clients, none with a non-null focused_pane_id
    Ambiguous,       // several distinct focused panes; none is picked
    Unreachable,     // the shell's mapping of a MuxError
}
```

Only `Known` is a focus claim; **every other reading clears nothing**, so an absence can never read
as *looked at*, and the field is never defaulted to "focused". `Mux::focus` returns the reading
rather than failing the tick: a focus error is not a reason to lose the sidebar. `gent doctor`'s
`== Focus (list-clients) ==` section prints which of the five this tick got, and for `Unreachable`
the `MuxError`'s own words (minted inert, `ADR-0026`) beside it and in its Notices — the failure is
recorded as well as mapped. The tick trace names the call too (`list_clients_ms`, `list_clients`).

`list-clients` names a pane and nothing else (measured: tab and window come from
`cli list`, not this listing), so the **tab and the zoom are joined in core from this tick's own
`PaneObservation`** rather than invented as fields: everything in the focused pane's tab is on
screen, except that a **zoomed tab shows only its zoomed pane**. A `Known` pane the tick never
observed is not a look either — its tab and zoom could only be guessed at. `idle_time` is never
read.

### Attendance is exactly two signals

A `Done` is cleared by the operator looking, and the intent names exactly two ways that happens:
the **focused pane** as above, and a **completed agentlemancer Jump**. `TickSnapshot::attended` carries
every completed action and its `Reach`, and `Reach::is_attendance()` is the one predicate that
decides. A **Call, a Portal arrival, a Banish and an arming click are not attendance**: they move a
pane or point at one without the operator having read it (in a GUI they move WezTerm's focus, which
`list-clients` then reports on its own — the gesture is not credited, the focus is). Headless, where
no level exists, only Jump clears. The clear is consulted in the same breath as the state is
written, which is what makes "a turn that ends while its own pane is focused never shows `Done`"
true rather than a flicker: the tick that would have raised it is the tick looking at it.

### The seen mark is a one-way door

`TrackingState` gains `seen: BTreeMap<CardId, Timestamp>` — for each Card, the latest instant the
operator looked. Persisted in `state.json` as the add-only `seen` array
(`{program, session, at}`, `agentlemancer-store`; `SCHEMA_VERSION` stays 1), following `lineage_expanded`
(ADR-0012)'s precedent: absent key and empty array are one reading, and that reading is *seen* for
every Card.

The contract, stated exactly because it is a door:

- **Absent means seen.** A Card with no mark is not pending. This is the only default that cannot
  summon a human with history agentlemancer never witnessed — a first tick after install or upgrade
  shows no flood of `✓`.
- **Written only on a clear**, by `derive_done`, and nowhere else. A clear writes the maximum of the
  existing mark, this tick's `now`, and the **cleared edge's own stamp** — an edge a reporter
  stamped ahead of the clock (measured: 500 ms ahead, inside the shipped freshness tolerance) stays
  cleared by a later look instead of reappearing. The maximum is the never-lie direction: the
  smaller mark is the one that re-shows a `Done` somebody already looked at, and its cost —
  under-showing under a regressing clock — is accepted knowingly.
- **Add-only, never pruned, never regressed** — not even for a Card absent this tick, and not by the
  shell's second pass, so a cleared edge stays cleared and pass order is a non-question.

### The known limit: a restart shows one `Done` too few

The rule above has a consequence the operator ruled on rather than a fix (park f25, `O-Q8Q9-RESTART`):
with marks written *only* on a clear, an uncleared `Done` of a Card with no mark and a pre-Arc-14
event have the **identical persisted shape**, so "a `Done` survives a restart" cannot be true for
unmarked Cards. It was **withdrawn**, not half-kept, and the gap is closed as far as it can be
without a new door value:

After the shell's initial event-log backfill it captures a **process-local delivery watermark**
(`TickSnapshot::delivery_watermark`, the `DeliveryIndex` the fold recorded when it consumed the log,
stamped by whoever folded — `gent doctor` stamps its own). It is never persisted and never changes
`is_untouched`. For a Card with **no** mark, a turn-end edge at or below its watermark reads seen
and a later one unseen; `None` reads every unmarked edge seen, the reading an absent mark already
has. Positions, not stamps, are compared, because line order is the fold's authoritative order.

**The accepted limit**: after an agentlemancer restart, a Session whose pending `Done` was never cleared
reads *seen* and so does not show again. The failure therefore runs in one direction only —
**under-shows a `Done`, never re-shows one the operator has looked at** — and the second is the
annoying one (a `✓` that returns after every restart is a mark of disrespect for the operator's own
looking), so the first was chosen deliberately.

### The known limit: focus survives the window losing OS focus

Measured on the operator's desk, 2026-10-11 (A-Q21): Linux, niri (Wayland), GUI WezTerm
`20260917-114457-b09b56c2`, one client, `niri msg --json focused-window` sampled beside
`wezterm cli list-clients --format json`. With the WezTerm window losing OS focus to another
application, `focused_pane_id` **did not change** — window 17 → pane 8 at `idle_time` 30, then Brave
focused → still pane 8 at 31, then +5 s → still 8 at 36; focusing a different WezTerm window moved
it (window 14 → pane 5). Nothing in `list-clients` marks the loss.

So a pane keeps reading as attended after the operator has tabbed away to another application, and
a `Done` landing there is cleared by a look that happened at a different window. **No idle-duration
heuristic is substituted**: nothing about such a threshold is measured here, and a wrong one
silently clears a Card nobody looked at — the exact failure this record exists to prevent, and
Defense in Depth says the silent direction is the one not to guess at. macOS is **unmeasured**; the
same code path is trusted to behave the same way and is recorded as unmeasured, not as measured.

### The residual: two instances

Two agentlemancer instances share `state.json`, whose reload is whole-value replacement — **last write
wins, no lock** (unchanged from every other field on that door, and outside this arc's envelope). A
reload of an older file can re-show one `Done` that the next look re-clears. Left unfixed on
purpose: a `seen`-specific reload merge would be a second convention on the same door for a
self-healing defect (Hyrum's Law says that convention becomes the contract).

## Consequences

- Every exhaustive match on `CardState` moved: the finder's `st:` facet, the render tier, the
  header count, Doctor, the e2e fixture helpers. `Done` is in the vocabulary of
  `CONTEXT.md` and `README.md`.
- The sidebar's information architecture changed once, deliberately: `◆n ✓m` counts what the
  viewport may not show. Priority sorting stays Arc 15.
- `agentlemancer-e2e/tests/done_seen_journey.rs` (J22) drives the whole thing in a real headless
  WezTerm, including a second instance reloading the mark; `focus_clears_done`, `done_seen` and the
  `state_file` round trip pin the arithmetic hermetically.
- What is *not* decided here: which Card is most worth attention (Arc 15), and any `Done` for a
  harness whose turn end is not reported at all. Absence reads `Idle`, never a plausible `Done`.
