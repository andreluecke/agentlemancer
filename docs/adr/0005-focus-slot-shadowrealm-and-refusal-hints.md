# ADR-0005: The focus slot, the Shadowrealm, and refusals that teach once

**Status**: Accepted; amended 2026-08-11, 2026-08-15 and 2026-11-15

> 2026-08-09: "focus slot" is now the **Portal** — see CONTEXT.md. This record's body is left as written.

> 2026-08-11: "The orphan" below (`--move-pane-id` within one tab) was measured on wezterm
> `20240203-110809-5046fc22`. On nightly `20260810-043511-e723cf50` that call succeeds and really
> moves the pane — no error, no orphan (`docs/wezterm-notes.md`, field report 2026-08-11). **The decision
> is unchanged**: agentlemancer cannot know which build the mux on the other end of `wezterm cli` is,
> the orphaning builds are still in use, and the failure is a live agent's pane the sidebar can no
> longer see — so `GuardedMove` stays, and the invocation stays unspellable. This record's body is
> left as written.

> 2026-08-15: **"`enter` is Jump and only Jump" is scoped to the sidebar** (`ADR-0016`, Finder
> v2a). In the **Finder**, `enter` is state-dependent: on a Raised row it Jumps and closes; on an
> unraised or buried row it Raises and stays open, repeatable. The scoping is not a softening of
> the rule below — it is the rule's own reason applied honestly. The argument that won here was
> that a gesture meaning "go there" for a living Card and "start it here" for a Dead one is two
> sentences wearing one key. In the sidebar every row *has* a Card, so both readings are available
> and picking between them would be a guess. In the Finder most rows have **no Card at all**: there
> is no pane to go to, no place a Jump could name, and exactly one thing `enter` can honestly mean.
> The two surfaces genuinely differ, and `finder.toml` had already proposed this shape before the
> wave. This record's body is left as written.

> 2026-08-15: **`enter` has a third meaning, and it is still not a guess** (`ADR-0017`, Finder
> v2b). While a Session is **armed** in the Finder, `enter` opens the pane picker; while the picker
> is open, it casts at the highlighted pane. The scoping argument is the same one both notes above
> make: a gesture may mean two things only when the surface cannot tell which is meant, and an
> armed Finder can — the arming *is* the user saying which. Unarmed, the sidebar and Finder rules
> below are untouched. This record's body is left as written.

A second arrival mode — `arrivals.mode = "focus-slot"` — rotates every default arrival through
**one pane the user designated**, sending the pane that was there to the **Shadowrealm**: a tab
agentlemancer maintains for panes that are alive, still working, and out of sight. The action formerly
called Banish is renamed **Slay**, freeing that word for what it now means. `enter` and a left
click become **Jump and only Jump**. And an action refusal explains itself **once per kind** and
thereafter only *shakes* the Card it refused. Decided 2026-08-08.

## Context

Three separate pressures, one design.

**The sidebar could bring you a pane but not make room for it.** Every arrival appended at the
right edge (ADR-0004), so a working session accumulated panes until the tab was unreadable, and
the user's only remedy was to close or rearrange them by hand — the manual `wezterm` work the
prime directive names as where people act on the wrong pane.

**The vocabulary had one word doing two jobs.** ADR-0004 spent "Banish" on `SIGTERM`, which is a
fine flavour word for ending an agent, but the thing this design actually needed a word for was
sending a *living* agent away and keeping it running. Two actions cannot share a name in a project
whose vocabulary tests assert that no action is ever described in another's word.

**Refusals were shouting the same sentence forever.** `plan`'s refusals carry their remedy, which
is right the first time and noise the fiftieth. But suppressing them outright would make a refused
keystroke indistinguishable from a swallowed one, which is No Silent Failures applied to input.

The mechanics were unknown, so they were established before anything was designed:
`crates/agentlemancer-e2e/tests/spike_focus_slot.rs` drove a real private headless `WezTerm` through
five questions and recorded what it actually does. Every mechanical claim below cites it.

## Decisions

### The three sentences, and one gesture each

The map is organised around the user's own model, which goes into CONTEXT.md verbatim:
**"I go to the agent; the agent comes to me; I send the agent somewhere."**

| Sentence | Gesture | Verb |
|---|---|---|
| I go to the agent | `enter`, left click | Jump — **only** Jump |
| The agent comes to me | `backspace`, `c`, right click, ctrl+click | Call if living, Resurrect if Dead, at the *default arrival* |
| I send the agent somewhere | `t`, `w` | The same two verbs, `NewTab` / `NewWindow` — **and the user goes along** |

`enter` used to Resurrect a Dead Card. **That is reversed here, at the user's explicit direction,
and it is recorded as a reversal rather than presented as always having been the plan** (ADR-0004
carries a dated amendment saying so). The argument that won: a gesture that means "go there" for a
living Card and "start it here" for a Dead one is two sentences wearing one key, and the come-here
gesture already says the second one — for a Dead Card exactly as for a living one. `enter` on a
Dead Card is now `RefusalReason::CardIsDead`, whose remedy names Resurrect; on a Card in the
Shadowrealm it is `RefusalReason::JumpIntoShadowrealm`, whose remedy names the come-here key. Both
refusals *teach*, once (below).

The rest of the map moves with it: `r` is **rename** (it was `R`), `R` is bound to nothing, and the
old `r` — an explicit Resurrect — is deleted as redundant with come-here. `x` Slay, `b` Bury, `s`
Summon, `f` search, `!` notices, `?` help, `space` collapse are unchanged. `p` opens the focus-slot
pane picker.

### `t` and `w` follow the pane to its destination

A send that leaves the user staring at the tab the pane just left is a send they then have to go
looking for. So `Placement::NewTab` ends with `activate-tab` on the destination tab, and
`NewWindow` with `activate-pane` (raising another OS window is best-effort — wezterm#3542, the
same limitation Jump already carries).

This is the **only** place agentlemancer calls `activate-tab`, and the distinction is exact rather than
stylistic: `activate-tab` is the one subcommand `wezterm cli` documents as changing which tab is
drawn (spike Q3c), so it belongs to *explicit user-facing navigation* and nowhere near the
background parking half of a rotation. The rule "never activate a tab" was never really about tabs
— it was about not moving the user somewhere they did not ask to go.

### The focus slot is designated explicitly, never inferred

`arrivals.mode = "focus-slot"` (the second variant of the existing closed enum; `append-right`
stays the default) rotates the default arrival through one pane. That pane is named by the user,
two ways:

- **`gent slot [<pane-id>]`.** With no argument it reads `$WEZTERM_PANE` — run it in the pane you
  want. With an argument the argument wins, which is what makes a `WezTerm` **keybinding** possible
  at all: a Lua callback runs *outside any pane*, so `$WEZTERM_PANE` is either unset there or, worse,
  inherited from whatever launched `WezTerm`; the snippet passes `pane:pane_id()` outright.
- **`p` in the sidebar**, an overlay listing this tick's panes with their folder and tty.

**Rejected: a sticky-slot heuristic** — remembering "the pane arrivals last landed in", or "the
biggest pane in agentlemancer's tab", and treating that as the slot. It reads well in a demo and is
exactly the class of inference this project refuses everywhere else. The slot is where a *displaced
agent's pane gets taken away from*; guessing it wrong means an unrelated pane — somebody's editor,
a `psql` session — is silently moved to another tab. That is bounded harm, unlike keystroke
injection (ADR-0004), but it is harm nobody asked for and there is no observation that establishes
the right answer. An explicit designation costs one command, once.

The slot lives in a **sidecar** (`focus-slot.json` in the data dir), alongside the Shadowrealm's
tab id. Both are `WezTerm` ids, which die with the mux, so the file is ephemeral by nature: every
read is validated against a live pane list before it is acted on, a remembered Shadowrealm tab that
this tick's panes do not show is forgotten (and recreated on the next banish), and losing the file
costs one `gent slot`. **It is deliberately not part of the `state.json` one-way door** — see
`crate::sidecar`'s own documentation, which is where that non-door status is written down.

### The rotation: split first, park second

The choreography is the spike's central finding, not a plausible-looking sequence:

1. The incoming pane **splits into the slot pane's own region** —
   `split-pane [--move-pane-id X] --pane-id <slot> --right`. Spawned for Resurrect and Summon,
   moved for Call.
2. The **previous occupant is banished**: moved to the Shadowrealm tab, which is created on first
   use (`move-pane-to-new-tab` + `set-tab-title shadowrealm`) and joined thereafter
   (`split-pane --move-pane-id <pane> --pane-id <a current resident>`).
3. The newcomer is activated.

Entered in that order the newcomer inherits the departing pane's **whole frame** — same `left_col`,
same width — with nothing stored and nothing reproduced (spike Q1a, Q1c). The reverse order does
not: the sidebar absorbs the tab and reproducing the layout needs a remembered `--cells` value,
which is a geometry agentlemancer would be *claiming* rather than observing (Q1d). Layout elsewhere is
untouched, and un-parking is the identical operation with the roles swapped (Q5c), so bringing a
Session back out of the Shadowrealm needs no special case at all.

Two hazards are made **structural** rather than careful:

- **The orphan.** `split-pane --move-pane-id <p>` where `<p>` is already in the destination's tab
  does not merely fail — `wezterm` tears the pane out of its tab as a side effect of the failed
  attempt (Q5b). The pane keeps running and stays addressable by id, but it vanishes from
  `wezterm cli list`: a live agent the sidebar can no longer see, and therefore can no longer tell
  the truth about. So `agentlemancer_system::wezterm` cannot *spell* an unguarded invocation:
  `move_pane_split_right_argv` takes a `GuardedMove`, whose only constructor checks both endpoints
  against a freshly-taken pane list and answers `MuxError::MoveWithinOneTab` when they share a tab.
  This also closed a latent bug in the ADR-0004 `SplitRight` Call path, which had no such check.
- **The blind spot.** No `wezterm cli` field names a window's active tab (Q3c), so "the user was
  not moved" cannot be asserted through a headless harness — a permanent, stated testing gap. The
  design's answer is to make it unnecessary: the parking half uses only subcommands `wezterm cli`
  does not document as tab-activating, and a test asserts that the parking argv never contains
  `activate-tab`.

**A slot pane that is gone falls back to appending at the right edge, for that arrival, with a
visible notice naming both remedies.** Never another pane, and never a refusal to arrive: the user
asked for the Session, and where it lands is the smaller half of that. The remembered slot is *not*
cleared — the pane may be gone because `WezTerm` restarted, and quietly emptying the sidecar would
hide that a slot was ever designated.

### The Shadowrealm badge is a badge, never a state

A Card whose pane sits in the remembered Shadowrealm tab this tick is badged `shadowrealm`,
rendered beside the worktree badge. `reconcile` gains Rule W, which reads the badge from this
tick's pane/tab observations and the tab id the shell hands in on `TickSnapshot::shadowrealm`.
`None` badges nothing; a pane whose tab this tick's observations disagree about badges nothing.

**A Waiting Session in the Shadowrealm is still Waiting.** The state answers "does this need me?",
which is the sidebar's whole job and is not changed by where the pane hangs. Encoding "parked" as a
sixth `CardState` was considered and rejected on exactly that ground: it would have made the
cardinal sin (Idle where the agent is Waiting) expressible in a new way.

The badge is ordered *before* the worktree badge, because badges give way from the last one
backwards as the pane narrows, and of the two this is the one worth the last cells: it is a fact
about right now, and it is the reason `enter` refuses on that Card.

### Refusals teach once, then shake

`hints = "once" | "always" | "never"` (default `once`), the same closed-enum,
refuse-on-an-unrecognized-value discipline as `arrivals.mode`.

- **The effect is unconditional.** Every action refusal shakes the Card it named, in every mode. A
  refused keystroke that produced nothing at all would be indistinguishable from a swallowed one.
- **The words are the tutorial.** In `once`, each *kind* of refusal (`RefusalReason`'s variant, not
  the rendered sentence) shows its full remedy-bearing flash the first time and nothing afterwards.
  `always` is the behaviour before this change; `never` is the effect alone.
- **State-degradation notices are untouched and stay verbose forever.** A degraded reading is not
  something a user learns once and then stops needing to be told about — it is a fact about right
  now, and it disappears on its own when its cause does.

**Rejected: verbose always**, i.e. leaving refusals as they were. It is the honest default and it
was the shipped one, but a remedy the user has read fifty times stops being read at all, and a
message that is not read is not honesty — it is furniture in front of the messages that are new.
The compromise that made this decidable is that nothing is ever *hidden*: the shake is always
there, and `always` restores the old behaviour in one line of config.

The seen-set is a sidecar (`hints.json`), and `gent hints reset` deletes it. That subcommand removes
a file, which is otherwise not something agentlemancer does — the carve-out is narrow and named: this is
agentlemancer's own tutorial bookkeeping, not the user's data, and losing it re-shows a hint and nothing
more.

**The effect itself**: the refused Card's two content lines re-render offset one column, alternating,
over four frames about 50 ms apart, and then it is over. The shell owns the timing — a one-shot
thread posting four bounded wakes, no loop, no timer to cancel, nothing to leak — and `draw` takes
the frame index as data, so it stays a pure function of its inputs. Beats that piled up while the
loop was busy advance that many frames, so a slow tick ends the shake *early*; a missed beat simply
ends it. The "left" half of the alternation is clamped at the pane's own left edge, because there
is no column to the left of column zero: the honest rendering of a nudge in a terminal that starts
at `x = 0` is right-and-back.

## Consequences

- `Mux` gains two methods (`spawn_into_slot`, `move_pane_into_slot`) rather than a fourth
  `Placement`: the rotation needs state the pure core deliberately does not hold, and a `Placement`
  variant that `plan` may not read and `Mux::spawn` could not serve would be a lie in the type.
- `MuxError` gains `MoveWithinOneTab`, terminal, whose message says *nothing was attempted* —
  because for this one hazard "we tried and it failed" would be false.
- Designating a slot is `KeyOutcome::DesignateSlot`, not an `Intent`. It names a pane that usually
  has no Session, and it writes a shell-owned sidecar rather than the core-owned `TrackingState`;
  routing it through `plan` would teach the pure core a value it never decides anything with. (This
  is not the removed `KeyOutcome::Persist`, which asked the shell to write core-owned data behind
  `plan`'s back.)
- `UiView` gains `panes`: the picker lists panes, and panes are the one thing on screen that
  `Derived` cannot supply, because most of them belong to no Card.
- CONTEXT.md's Jump Avoid list bans "focus"; the compound noun **focus slot** is exempt, narrowly
  and explicitly, in the same shape as ADR-0004's `terminate` carve-out. It names a place, not this
  action, and the bare word is still banned.
- Two more sidecars live in the data dir, whose *layout* is a one-way door — so their names are
  add-only like everything else there, while their contents deliberately are not.

## Amendment 2026-11-15 — bugfix-3 slice 1 (#12 a, ruling H2): a refusal that moves nothing always says why

**Status**: Accepted.

"Refusals teach once, then shake" rested on "the effect is unconditional": every refusal shakes the Card it named. About
twenty refusals name no Card and are not a refused `h` on a header — a worktree removal (`d`, the offer's Yes), `u` with
nothing to undo, `z` outside WezTerm, a Crypt fold already in the state asked, a place gone since the choice, … — so they
moved nothing, and once their kind was in `hints.json` they said nothing either: exactly the keystroke this record calls
"indistinguishable from a swallowed one" (issue #12). The decision:

- **The hint gates the words only of a refusal whose shake is acknowledged.** A shake is **acknowledged** exactly when a
  frame is **painted** — the layout the draw returned after it succeeded, never a plan laid out before it — in which its
  target is drawn **displaced** (`shake_offset != 0`) on a surface that draws shakes;
  surviving shake *state* is not acknowledgement (operator ruling OP-1). A refusal whose shake is acknowledged shows its
  words as `hints` says, unchanged. A refusal whose effect started none, or whose shake is not acknowledged, shows its
  words **every time, in every `hints` mode** — `once`, `always` and `never`: for it the words are the effect. That includes
  a Card or header refusal whose shake could not start because the surface is closed (animation off, the pane unfocused, an
  overlay other than the Finder over the list — Rule C, ADR-0054); a shake that **starts and is discarded before its first
  paint** (Rule C's surface cancellation, a target the frame does not place — an armed Session the selection has left, a
  scrolled-off Card or header —, the beats running out, a newer shake replacing it); a shake whose first painted frame is an
  **undisplaced** one (coalesced beats landing on `shake_offset == 0`); and a shake on a surface that draws none — the
  full-screen Finder's table (80 columns and up) draws no shake of a result row, and no Finder draws a header's. The narrow
  Finder draws a listed Session's row and, in both widths, the armed Session's banner: there the hint gates the words as
  before. The words withheld by a hint are shown in every mode: before the next paint when the shake is gone by then, and in
  the redraw straight after the first painted frame when the shake survives but that frame does not displace its target.
  A paint that fails decides nothing and the words stay owed.
- **What is on screen is decided in one place per half, after the paint.** The UI's `start_shake`, `start_header_shake` and
  `settle_cast` answer whether a shake *started*; a started shake whose kind is not due carries the refusal's words
  (`hold_words`). `settle_frame` — the last call before the paint and the one place Rule C clears what the frame does not
  show — decides nothing about words; a shake it ends hands its words to the shell (`take_unpainted_words`). The decision
  is `UiState::acknowledge_painted`, called by `draw_then_reconcile` with the layout the successful draw returned: by one
  function (`render::shake_displaced`, reading the placements the drawing itself reads) the **first painted frame** drops
  the words when it displaces the target and otherwise owes them, and the shell reports them and draws once more in the
  same wake. A plan laid out at one size and drawn at another, or a paint that errored, can therefore never swallow a
  refusal (bugfix-3 slice 1, rework round 1). The rule for starts lives in one place in the shell, `report_refusal`. Any later
  case of this class is decided by the same criterion, never by a new mechanism.
- **A worktree-removal refusal is also kept in Notices** (`RemovalRefused`, `ArchiveRefused`; `d`, the offer's Yes and the
  typed confirmation alike), with its compact and full sentences and the deduplication and lifetime ADR-0055 gave the
  typed confirmation's refusals: the flash is one line and the next outcome replaces it, the notice keeps the reason.
- **`hints.json` keeps its meaning**: a kind is recorded when its words were shown under `once` for the first time, exactly
  as before; no key, value, spelling or file changes, and `gent hints reset` is unchanged.
- No refusal sentence or `HintKind` is reworded: every one of them was already shown alone (its first sight), never beside
  a shake.

The sweep's per-row refusals were always shown and are unchanged. Degradation notices are untouched.
