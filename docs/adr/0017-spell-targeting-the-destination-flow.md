# ADR-0017: Spell-targeting: the destination flow

**Status**: Accepted

The Finder gains a second half. `ctrl-t` **arms** the selected Session; the next pane the user
focuses — or picks, from a mode inside the same overlay — is where it goes. The arrival takes that
pane's own spot and the occupant is **Banished**, gated by **Card-or-costless eligibility**: a pane
may be taken only if what is in it is a bare idle shell, or a tracked **Raised** Session whose Card
is the way back. A living Session's pane **moves** there; a Dead one **Resurrects** there; focus
follows either. And a gone-folder Resurrect is **split-light** — Claude Code adopts the target
pane's folder as its new home, opencode opens read-only and says so.

Decided 2026-08-15. The design of record is the **v2b — spell-targeting, the destination flow**
plan (kept in the maintainers' private process records), user-confirmed in two grilling rounds;
where this record would narrow it, that plan governs. Scope is v2b only: v2c (ghost completion)
is a separate wave, and the **Spells** initiative inherits arming and eligibility from here
verbatim rather than re-deciding them.

## Context

**The Portal answers "where do arrivals land" once, for everything.** `ADR-0005` designated one
pane and rotated every default arrival through it. That is the right shape for a standing
preference and the wrong shape for a sentence a person says once: *put **this** Session **there***.
Under the Portal, a user who wants two Sessions in two particular panes has to re-designate between
them, and each re-designation is a claim about every future arrival as well.

**The user's own frame is the reverse.** Pick the Session, then pick where it opens — which is why
the v2b plan calls this "the reversed Portal" and why the **Spells** initiative, whose
whole content is "apply this to that", was always going to need it. The three sentences
(CONTEXT.md; "I go to the agent; the agent comes to me; I send the agent somewhere") already had a
third; what they did not have was a way to *aim* it at anything but a new tab or a new window.

**The thing that made it dangerous was never the arrival.** It was the displacement. Rotating an
arrival through the Portal banishes whoever was there, and the Portal is a pane the user
deliberately nominated for exactly that. A pane the user merely *pointed at* has no such consent
attached, and Banishing an editor with unsaved work into a workspace `WezTerm` does not draw is a
harm nobody asked for — bounded, recoverable through `gent shadowrealm release`, and still exactly
the class of thing `ADR-0005` refused to let a heuristic cause. So the gate came before the
gesture, and it is the part of this wave that took the arguing.

## Decisions

### Arming is a mode of the Finder, and it never closes it

`ctrl-t` arms the selected Session. **Finder only** — printable keys type into the query, and the
sidebar's own `backspace`/`c`/`t`/`w` are the three sentences and stay untouched. Control-modified
so it cannot collide with typing.

**Arming never closes the Finder**, and that is the use case rather than a courtesy: cast A into
pane 1, then B into pane 2, with no reopen in between. A banner names the armed Session; the Finder
stays fully usable; `ctrl-t` on another row re-arms rather than queueing, because two armed
Sessions and one pointing gesture is a question the user did not ask.

**`esc` is layered** — picker mode → armed → plain Finder → closed, **one layer per press**. A
single `esc` that both closed the picker and disarmed would make the gesture unrepeatable: a user
who opened the picker to read the pane list and then decided to point with the mouse after all
would have lost the arming too. The layering is one pure function (`agentlemancer_ui::escape_layer`)
rather than a condition written out at the key, so a later surface that inherits arming inherits
the layering with it.

### Arming lives on `UiState`, and it is never persisted

`UiState::armed: Option<Armed>`, beside the selection, the shake and the focus report — not inside
`Overlay::Finder`, and not in `state.json`.

**Not in the overlay**, for three reasons in the order they decided it: every Finder keystroke
*rebuilds* that variant, so arming stored there would have to be threaded through a dozen
construction sites and lost the first time one was missed; touch-to-target lands on a **tick**, not
a keystroke, so the shell must be able to read it without being handed the overlay; and Spells
generalizes arming past the Finder.

**Not persisted**, and this is the stronger claim. An armed Session is a gesture half-finished, not
a preference. A sidebar that came back up already pointing a Session at a pane the user closed
three days ago would be remembering an intention that expired. `state.json` is a one-way door and
gains nothing this wave.

Its lifetime is nonetheless exactly the Finder's, and that is made **structural** rather than
remembered: `UiState::open_overlay` clears the arming for any overlay that is not a Finder, and
`close_overlay` clears it outright. There is no site that has to call `disarm` and could forget to.

### Touch-to-target: observed, never captured

The next pane the user focuses becomes the destination — with their own mouse, their own `WezTerm`
keys, whatever they already use. **Nothing is intercepted and no key is grabbed.** The ordinary
poll tick notices, which is the same discipline every other observation in agentlemancer keeps
(`ADR-0001`).

The observation is `wezterm cli list`'s `is_active`, newly read into `PaneObservation` (it was in
the JSON all along and discarded).

> **The invariant: a pane the user never focused can never be cast at. The only permitted failure
> direction is to under-report.**

**That sentence replaced this wave's first rule, and the correction is the record.** The first rule
was "active now **and** not active at arm time". QA falsified it live: a brand-new pane — spawned
by `split-pane`, which leaves its newcomer active, and never touched by anybody — completed a cast
and **Banished a bystander with zero user gesture**. "Not in the arm snapshot" is not evidence of a
focus; it is evidence of a pane that did not exist. Four conditions replace it, and each closes a
way that first rule could invent a touch:

1. **The tick is quiet.** No pane appeared and none vanished since the last observation. `WezTerm`
   activates a neighbour when a pane closes and leaves a newcomer active when a pane splits, so
   structural churn is indistinguishable from a person's focus. The whole tick is refused rather
   than the class enumerated.
2. **The pane existed when the arming happened.** A pane born since has never been focused *since
   the arming*, whatever its activity flag says.
3. **An observed inactive→active transition**, not a level. A level fires for a pane that was
   simply never in the snapshot, and keeps firing for as long as nothing else moves.
4. **It is a pane agentlemancer is willing to point at**: not its own, not parked in the Shadowrealm.

The first such pane in the mux's own listing order wins — a stated tie-break for a shape one
gesture cannot produce.

**The accepted cost, and it is the price of the invariant**: a genuine focus during a churn tick is
missed, and so is one during the tick the arming happened in. The picker is the remedy, one
keypress away. This rule may fail to see a focus; it may never invent one.

**What `is_active` actually is.** *At most* one pane per tab carries it — **not** "exactly one",
which is what this record claimed until the committed fixture disproved it: that fixture holds a
whole window whose panes are all inactive, which is what an unfocused window looks like. No
`wezterm cli` field names a window's active tab (`ADR-0005`, spike Q3c) and none names the active
window. So a tab switch that changes no pane's activity produces no touch, and neither does raising
a window.

### The picker is a mode, not a stack

`enter` while armed opens pane-picking **inside the Finder overlay**. `Overlay` stays a single
enum. No overlay-stacking machinery is built for one case, and none is built speculatively for
Spells either — a `TargetMode` field on the armed value is what the case actually needs.

While the picker is open the query is **not editable**: `j`/`k` step, `enter` casts, `esc` comes
back, everything else is `Ignored` — exactly the Portal picker's own map. A query field that kept
taking characters while its rows were off screen would be a field editing something nobody can see.
The picker draws the same candidate rows the Portal picker draws, from the same
`UiView::pickable_panes`, so the two surfaces cannot disagree about which panes agentlemancer is willing
to point at.

### Landing takes the spot — one-shot Portal semantics

The mux choreography is **byte-identical to the Portal rotation**: `Mux::spawn_into_portal` /
`move_pane_into_portal`, aimed at the target instead of the designated pane. Fresh listing → the
newcomer splits into the target's own region → witness → the occupant is Banished → the newcomer is
activated. That sequence was measured in `ADR-0005`'s own spike and is not re-derived here; reusing
it is the point.

Two things differ after it, and they are why `Arrival::Cast` is a variant beside `Arrival::Rotate`
rather than a flag:

- **A cast writes no sidecar.** `Executed::portal` stays `None`. Pointing at a pane once is not
  designating it; a user who cast a Session at their editor's neighbour must not find every later
  arrival landing there too.
- **A cast reads no `[arrivals] mode`.** `arrival_of` answers `AtPane` before consulting the
  config at all. Reading the mode would make a cast do two different things on two machines for a
  reason the user never expressed.
- **A cast speaks its own words at the one refusal the caller cannot reword.** The choreography is
  shared and stays shared; the *sentence* cannot be. `PortalArrival` carries an `ArrivalGesture`,
  and the orphan guard's remedy is written whole per gesture — because a user who never designated
  a Portal being told their pane is "already in the Portal's own tab" is being answered about a
  mechanism they did not use.

**The destination travels as a `Placement`.** `Placement::AtPane(PaneId)` — so a cast needs no new
`Intent` at all: it is `Intent::Call` or `Intent::Resurrect`, chosen by the Card's state through
the very function the sidebar's come-here gesture uses, carrying a placement `plan` passes through
unexamined. That is `ADR-0004`'s own division of labour ("the key contributes only a `Placement`")
applied without amendment, and it is why the blast radius of this wave inside `plan` is two
cross-checks and one extra rung in a fallback chain.

### The one-outcome invariant

> **Exactly one of: the cast completed at the target, or nothing moved and a refusal was drawn.**

No **silent** partial state is reachable: no occupant banished with the arrival failed, no arrival
landed somewhere the user did not point at, and no process started without a receipt to prove it.

The stronger sentence this record first carried — "no partial state is reachable" — was false, and
mechanism 2 is why. `BanishFailedAfterArrival` **is** a partial state: the arrival landed and the
occupant did not move. It is a *named, reported, un-retryable* one, which is a different and
weaker claim than the one the heading makes, and the honest version is the one above.

Three mechanisms hold it, and none of them is care:

1. **Eligibility is decided before an `Intent` exists.** A refused target produces no `Command`, so
   there is nothing to half-do.
2. **The post-arrival failures are structural** (`ADR-0007`, FIX 1). The rotation cannot report
   "nothing was attempted" once the newcomer has landed, so a failure after step 1 is reported as
   the *arrival that succeeded plus the step that did not*, never retried and never spawned twice.
   There are two of them, and the second was added by review: `BanishFailedAfterArrival` for the
   parking half, and `ArrivedButNotActivated` for the focus-follow. Both **mint the
   `SpawnReceipt`** a started process has earned — mapping either to a bare failure left
   `PlanFacts::just_spawned` unarmed and the very next keystroke free to resume the same Session a
   second time, which is the Contested shape the receipt exists to prevent. The banish failure
   outranks the activation failure when both happen, because an unbanished pane is a live agent the
   sidebar can no longer place while an unactivated arrival is only a user still looking at the
   sidebar.
3. **A cast has no fallback arm.** The Portal falls back to appending at the right edge when its
   pane is gone; a cast does not, and that asymmetry is deliberate — a Portal is a standing
   preference, a cast is *a destination the user pointed at*, and landing somewhere else would be
   agentlemancer choosing a place nobody asked for. `plan` refuses it by name
   (`RefusalReason::TargetUnobserved`) before the mux is reached, and `Mux::spawn_into_portal`
   raises `MoveTargetUnresolved` before anything is attempted if the pane goes in between.

### Card-or-costless eligibility

A pane may be taken only when one of two things is true:

- **A tracked, Raised Session lives there.** Its Card *is* the way back: the moment its pane is
  Banished the Card wears the `shadowrealm` badge, and the come-here gesture brings it out.
- **It is a bare idle shell.** There is nothing in it to lose.

Everything else is **refused, naming the program**: an editor, a shell with something running in
it, an agent whose Session was never Raised or that the user Buried. Taking any of them would hide
something the user has no handle on.

The rule is `agentlemancer_core::target::eligibility` — pure, total, and decided in this order, where
the order *is* the rule:

1. a Raised Card owns this pane ⇒ **eligible** (checked first, because a Raised agent's pane also
   holds a recognized Harness and would otherwise fall to 2, which is the exact case this design
   exists to permit);
2. a Harness was attributed ⇒ refused as an unraised Session, with the one-keystroke remedy named;
3. exactly one command, and it is a shell ⇒ **costless**;
4. exactly one command, not a shell ⇒ refused, naming it;
5. two or more commands ⇒ refused, naming all of them;
6. no commands at all ⇒ refused.

**Costless is "no job", never "one shell"** — measured, 2026-08-15, and the measurement is the
decision. The rule shipped as *exactly one command, and it is a shell*. On the author's own machine
that predicate **never fires**: every `WezTerm` tty carries four `zsh` processes plus
`gitstatusd-darwi` (powerlevel10k's git daemon, under the kernel's own truncated accounting name),
so every idle shell pane on that machine was refused as `Busy`, naming a daemon the user never
started. A gate whose granting half cannot fire is not a strict gate, it is a broken one.

So: **any number of shells** is a shell pane, and what makes it costless is the absence of a *job*.
`PROMPT_HELPERS` is a small, prefix-matched, hand-written list of the programs a prompt puts on a
tty and keeps there. It **never grants on its own** — a pane holding nothing but a helper is
refused like any other program — it only stops one from counting as a job on a pane that already
has a shell. That narrowness is the whole safety argument, and the failure direction is unchanged:
a helper this list does not name is refused **by name**, which is honest, teaches, and costs one
keystroke. Growing the list is a measurement; each entry records how it earned its place, including
the one (`starship`) that is reasoned rather than measured and says so.

**`Busy` names the jobs, not the tty.** The first draft named everything, on the honest ground that
agentlemancer reads a process set and never a foreground process group. Still true — but a shell is
never what a Banish would hide, and neither is the prompt's own daemon, so listing them spent the
refusal's words on the two things the user does not need to hear. With no shell on the tty the
distinction does not arise and every command is named.

**Attribution already knows every pane's processes, so the rule costs nothing new** — but it needed
one more fact than `PaneOccupant` carried. `PaneOccupant::command` collapses "more than one
distinct command on the tty" to `None`, which is the right answer to *what is this pane, in one
word* and exactly the wrong answer to *what would taking this pane hide*. `PaneOccupant::commands`
is the full distinct list beside it, and the two are documented as answering different questions.

**Which process is in the foreground is not known and is not guessed.** agentlemancer reads the set of
processes sharing a tty, never the tty's foreground process group. So the "shell with a live
foreground job" case refuses honestly as *these are running here* and names all of them.

**Every absence refuses.** An unreadable process table, a pane nothing was attributed to, a shell
not on the list — all refused. The cost of a wrong refusal is the user picking another pane; the
cost of a wrong grant is somebody's work parked in a workspace they did not know exists.

**A refused target stays armed.** The user missed; their intent did not change. The refusal is
reported in words and the armed Session's row **shakes** — the words teach and the shake is
unconditional, exactly as `ADR-0005` rules for every other refusal.

**The refusal is `ActionOutcome::Unavailable`, not `Refused`**, and the distinction is the one that
type already draws: **nothing ran**. No `Command` was built, no port was touched, and `core::plan`
was never asked — because the question is about a *pane*, and `plan` decides about *Cards*. That is
`ADR-0005`'s own boundary, the one that made `KeyOutcome::DesignatePortal` not an `Intent`, applied
unchanged.

### Living and dead both cast; focus follows

A living Session's pane **moves** to the target (Call-to-target); a Dead one **Resurrects** there.
The verb is chosen by the Card's state through `arrival_intent_for`, the same function `c`/`t`/`w`
use, matched exhaustively on `CardState` so a new state cannot fall through into the wrong verb.

**Focus follows the cast.** The rotation path activates the newcomer as its own step 3; the plain
path's `follow` activates for `AtPane` as it does for `NewWindow`. A cast is a destination the user
pointed at, so leaving them looking at the sidebar afterwards would be answering a gesture with
half an answer.

**The arming clears on the outcome, never on the keypress**, and that is a correction the review
and QA made together. Eligibility is only the *first* of three places a cast can be refused: `plan`
answers `TargetUnobserved` and the mux answers its own orphan guard, both after the `Intent` has
left. A cast that disarmed as it emitted left those two refusals landing on a plain, unarmed Finder
with the user's intent already thrown away — QA reproduced exactly that. So "a refused target stays
armed" holds at **all three** defence lines, and `UiState::settle_cast` is the one seam that knows
which it was: it clears the arming on a landed cast and keeps it, shaking, on anything else. The
Finder stays open across the whole round trip.

Existing confirmations interpose where they always do: Resurrecting a **Superseded** Session still
asks about forking a new line first (`ADR-0012`).

**The confirmation path is the one scoped exception to "a refused target stays armed", and it is
deliberate.** Opening the dialog drops the arming, because a `Confirmation` *carries the whole
`Intent`* — target and all — and from that moment the dialog is the record of intent. So a mux
refusal after a confirmed re-submission does **not** re-arm: the user has already answered a
question about this exact cast, and putting a second record of one intention back on screen would
ask them to hold it twice. Named rather than repaired.

**Casting a Session at the pane it is already in** is refused first, in its own words — before
eligibility, which would grant it (that pane is Card-or-costless by construction, being its own
Card's) and before the mux, whose orphan guard is written for the **Portal** and names it. QA saw
"already in the Portal's own tab" in a playground with no Portal designated at all.

### Gone-folder Resurrect is split-light

Probed empirically 2026-08-15, both harnesses. One rule: **Resurrect always opens what can open.**

The fallback chain gains a third rung, and only for a cast: the Session's own folder, then the
repository root, then **the target pane's own working directory**. The cast rung is *last* because
it is the one the user did not name — pointing at a pane says where the Session should *appear*,
and only where nothing else can answer does it also say where it should *live*. No-root-and-no-
target is still a refusal: agentlemancer never silently picks a home.

What differs between the harnesses is **what is said**, not which folder is chosen, and one field
carries it (`SpawnRequest::gone_folder`: the Session's own folder, when it is gone and this spawn
is opening somewhere else):

- **Claude Code** resumes into its launch cwd (machine-wide id lookup since 2.1.223), so the folder
  this spawn opened in becomes the Session's **new home** — native, free, and a change to the
  user's own data made because they pointed at a pane. The notice names the adopted folder. Resume
  forks a new Session id, and lineage folds only if uuid-overlap proves it (`ADR-0012`, unchanged).
- **opencode**'s stored `directory` governs absolutely — the probe had the agent itself run `pwd`
  from a different launch directory and it printed the stored one — so the launch cwd is irrelevant
  and a gone-folder Session **always opens, read-only**: the TUI shows history and every prompt
  fails at `SystemPrompt.environment`. The notice says so and names opencode's own remedies,
  `/move` (same project only) and `export`/`import` (cross-project), **dated and versioned**: PR
  #41190 ("tolerate missing directories") may make these Sessions fully work, and this sentence
  must be re-verified rather than inherited when it does.

**At Resurrect — every Resurrect, not only a cast.** The clause is appended at one site wrapped
around every arrival arm at once. It lived inside the cast's own arm first, which made it true of
this record's sentence and false of the v2b plan's: an ordinary come-here on a Session whose
worktree had been deleted opened silently in the repository root and said nothing about it. The
v2b plan governs.

**Delivered as a footer clause at Resurrect, never a popup.** A confirmation dialog is for a
decision; this is news about something that has already happened correctly. That is a standing user
ruling ("No popups for warnings. That is a sin.") and it is why the clause is tiered
(`ADR-0007`'s remedy-first budget) rather than given a dialog it does not need. The Finder's `no
crypt` marker (`ADR-0016`) is the advance warning.

### The hazard that turned out to be moot, verified

The v2b plan flagged one for the wave: `opencode run -s` crossing into a second instance
finishes its loop but never exits (probed). **Verified moot, 2026-08-15**: agentlemancer's spawn paths
run the interactive TUI only — `opencode --session <id>`, composed by
`agentlemancer_system::login_shell` (`ADR-0010`) — and nothing anywhere in the workspace spawns
`opencode run`. Recorded here rather than dropped, because "we checked" and "we assumed" look
identical six months later.

## Lenses (`docs/PRINCIPLES.md`)

- **Prime directive — do no harm to the observed.** Card-or-costless is the whole of this wave's
  answer to it. Banishing is harmless exactly when there is a way back, and the rule refuses
  wherever it cannot establish one — including where it simply could not see.
- **Blast Radius.** A cast adds **no** new place agentlemancer reaches into a Harness's files or
  processes: it is a pane move and a spawn, both of which agentlemancer already performs, and Banish
  "signals nothing, restarts nothing, and never tells the agent" (`PRINCIPLES.md`'s own words).
  The count of four stands.
- **Pure Core, Imperative Shell.** Eligibility, the `esc` layering, the touch rule and the
  target-facts cross-check are total functions of data. The mux calls are the shell's, and they are
  the ones `ADR-0005` already wrote.
- **Parse, Don't Validate.** `Placement::AtPane` makes "an arrival with a destination" a shape the
  type system holds, rather than a placement plus a side-channel pane id two call sites could pair
  wrongly. `Eligibility` is the same move on the answer: a refusal carries what the refusal must
  name, so no caller re-derives prose from a `bool`.
- **Defense in Depth.** `plan`'s `TargetUnobserved` cross-check is the second line behind
  eligibility's first, and the mux's own `MoveTargetUnresolved` is the third. Each answers a
  different instant.
- **Module Boundaries Are Task Boundaries.** "Change what may be taken" is one file
  (`agentlemancer_core::target`), and Spells changes nothing to inherit it.
- **YAGNI, With a Seam Test.** No overlay-stacking machinery, no second `Intent`, no arming
  persistence, and no generalized "target" abstraction ahead of the second caller.

## Honest negatives

- **No opencode re-homing.** Making a gone-folder opencode Session writable again by running
  `export`+`import` at the target's cwd would be the **first-ever write to opencode's session
  state**, on ground upstream may shift. It carries the full Fail-at-Cast-Time ethic and is a named
  **Spells** item, not a deferral discovered here.
- **Arming is Finder-only.** There is no `ctrl-t` in the sidebar. It would be a fourth sentence
  competing with the three, and the Finder is where a user is already choosing a Session. Spells is
  where a second arming surface belongs, if one is ever wanted.
- **The picker is not a stack, and `Overlay` is not becoming one.** Recorded so a later wave
  weighing a third nested surface starts from a decision rather than an absence.
- **Touch-to-target cannot see a tab switch.** Stated in full above. The picker is the remedy and
  the rule under-reports rather than guesses.
- **The costless shell list is a list.** `agentlemancer_core::target::SHELLS` is closed and hand-written.
  A shell not on it is refused **by name**, which the user can read and act on in one keystroke.
  The only failure direction it has is refusal.
- **A cast that needs a confirmation loses the open Finder.** `arm_confirmation` replaces the
  overlay, as it has since the confirmation modal existed, and nothing restores the Finder
  afterwards. Pre-existing overlay behaviour, not introduced here, and named so it is not mistaken
  for part of "the Finder stays open".
- **`Placement::AtPane` in the plain `Mux::spawn`/`move_pane` is the geometry alone** — the split
  into that pane's region, with nobody banished. `execute` never routes a cast there (`AtPane`
  always goes through the rotation, which is where the one-outcome invariant lives), so the arm
  exists for totality. Stated rather than left for a reader to find and mistake for a second
  implementation of casting.
- **A cast at a `Summon` is unreachable but not refused.** The Summon overlay offers no target, so
  no surface can produce `Intent::Summon` with `AtPane`. `plan_summon` therefore does not
  cross-check the target, and a caller that built one by hand would get an honest mux failure
  rather than a refusal. Named rather than given a guard nothing can reach.
- **The armed banner costs the Finder one row.** It takes the body's *last* row, above the key
  line, so row 0 stays the query line and every existing offset keeps meaning what it meant — but
  one fewer Session is on screen while armed. Hit-testing shares the same layout function
  (`finder_banner_row`), so a click can never select a card the screen drew elsewhere.
- **`mutates_finder_query` still answers `true` for a printable key while the picker is open**,
  where that key is `Ignored`. Enrichment therefore publishes on a keystroke that changed nothing.
  Harmless — the picker draws no rows to reorder — and named rather than papered over.
- **Eligibility is asked in the UI crate, not in `plan`.** That is the boundary `ADR-0005` drew for
  the Portal and it is argued from, not around: an `Intent` is a decision about a Card, and this is
  a fact about a pane. The rule itself is nonetheless in the **pure core**, so "the UI decides" is
  false in the way that would matter — the UI *asks*.

- **A cast's banish notice is overwritten by the next keystroke's footer message**, and no
  mechanism is added for it. The footer is last-writer-wins everywhere by design, and the durable
  record already exists at the two places it matters: a displaced **Raised** Session wears the
  `shadowrealm` badge on its own Card, and a displaced costless shell has `gent doctor`'s `realm:`
  census — *costless* means precisely that nothing irreplaceable was hidden. Stated here so it is a
  decision rather than an oversight (QA, Q4).
- **`KEY_HELP` gained `ctrl+t`, and `ADR-0016`'s note about `ctrl-s` is corrected rather than
  followed.** That note priced `ctrl-s`'s exclusion on a 54-row readability pin. The number was
  never a budget — it was one test's "given enough height" input — and it is now derived from
  `KEY_HELP` itself, so the pin tests the readability claim rather than the list's length. The
  argument that keeps `ctrl-s` out stands on its own (it is discoverable from the title row's own
  indicator); `ctrl-t` has no such indicator, which is why it is listed.
- **The Finder key line dropped `type to filter` to make room for `ctrl-t cast`.** Typing is the
  one thing a text field with a caret in it already announces; arming is not.
- **A `Failed` outcome's port message can still truncate away its reason**, and that is *not* fixed
  here. `MuxError`'s `Display` leads with the whole invocation — for a spawn, the entire
  login-shell command line (`ADR-0010`) — so a three-line footer at `MIN_WIDTH` shows a command
  line and cuts the clause the user can act on. Measured while investigating I1: the sandbox's real
  failure was `No space for split!`, sixty cells past where the footer stops. The fix is a compact
  tier on `MuxError` and a `compact` field on `ActionOutcome::Failed` — a shared outcome type, every
  construction site, and every pin that reads one. It applies to **every** port failure rather than
  anything this wave introduced, so it is named for its own change rather than smuggled into a fix
  round.

## Known gaps

- **No `gent cast` command.** Casting is a gesture with two halves and the second half is pointing;
  there is nothing for a one-shot CLI to be the second half of. If a keybinding ever wants one, it
  wants Spells.
- **`gent doctor` gains no cast census.** There is nothing to print: arming is ephemeral, nothing is
  persisted, and `doctor` runs with no Finder open. A later wave that persists anything about
  targeting brings a census with it — the same ruling `ADR-0016` made for the Finder.
- **A cast at a pane in the mover's own tab is refused by the orphan guard**, with the guard's own
  wording ("it is already in that pane's own tab; Jump to it instead") — the cast's own sentence
  since B4, never the Portal's. The one case a *friendlier* sentence was wanted for — casting a
  Session at the pane it is already in — no longer reaches the guard at all: `cast_at` answers it
  first, in its own words, and keeps the arming. What is left here is the genuine sibling case (a
  different pane in the same tab), where the guard's own wording is the right one.
- **The Shadowrealm is not offered as a destination and not refused by name.** A parked pane is
  excluded from the picker and from touch by `pickable_panes`, so a user can neither point at one
  nor be told why. Consistent with the Portal picker, and worth a sentence if anyone asks.
- **Two panes gaining activity between two ticks** resolves to the first in the mux's listing
  order. A person cannot produce that with one gesture; the tie-break is stated rather than left
  unstated.
- **The sandbox cannot always complete a cast, and it is not agentlemancer's fault.** `wezterm cli
  split-pane` answers `CommandFailed("No space for split!")` once the anchor pane is too narrow to
  halve — measured 2026-08-15 in a private headless mux: an 80-column window runs out at the third
  split, leaving panes 1–4 columns wide. A QA playground accumulates panes in one window, so a cast
  late in a session can fail for room rather than for anything about the cast. The same probe
  confirmed the two things it might otherwise have been mistaken for: a **gone `--cwd` does not
  fail** (WezTerm falls back silently), and the login-shell wrapper spawns cleanly. Recorded in
  `docs/QA.md` as a driver limit.
- **Touch-to-target cannot be driven end to end in the e2e harness, and J11 uses the picker
  instead.** A private headless mux gives every pane its own tab, so every pane reads
  `is_active: true` permanently and there is no inactive→active transition for the rule to see.
  That is this ADR's own honest negative — a single-pane tab switch produces no touch — arriving
  as a testing consequence, and it took J11 down on every serialized run before the instrument was
  changed.

  A genuine transition needs a two-pane tab, which the harness *can* build with a raw
  `wezterm cli split-pane`. It is deliberately not built, and the reason is a rule rather than a
  preference: a touch's baseline is seeded from the **last tick's** pane observation, and **nothing
  a journey can read says that agentlemancer has observed a pane activation** — no Card, no badge, no
  line of the sidebar changes. A split-based leg could only wait on a clock, and
  `docs/PRINCIPLES.md` is explicit that tests wait on state and never on time. A flaky touch leg is
  worth less than none; under-report is the rule's own permitted direction. The picker is J11's
  honest instrument, and it gives the picker the end-to-end coverage it otherwise lacked.

  Its mirror image is left unasserted for the same reason: **focus-follow is vacuous in this
  topology**, because a pane alone in its tab reads active whatever agentlemancer did. An assertion that
  cannot fail reads like coverage; the unit suite pins the `follow` call instead.
- **`gent-qa` still cannot write a hostile native title, close one bystander pane, or give a probe a
  second playground folder.** Named as driver gaps rather than built: none of them was needed to
  settle I1, and a fix round is the wrong place to grow an instrument. They join the standing
  `gent-qa` gap list.

## Consequences

- `agentlemancer_core::target` is a new module: `TargetFacts`, `Eligibility`, `Ineligible`, `SHELLS`,
  `is_shell`, `eligibility`.
- `Placement` gains `AtPane(PaneId)`; every exhaustive match on it must answer for a cast, which is
  the mechanism working.
- `PlanFacts` gains `target`, `SpawnRequest` gains `gone_folder`, `RefusalReason` gains
  `TargetUnobserved` (and `HintKind` its key). `plan_resurrect` gains one rung and one cross-check;
  `plan_call` gains the cross-check.
- `PaneObservation` gains `is_active`, read from a field `wezterm cli list` was already reporting.
- `PaneOccupant` gains `commands`.
- `UiState` gains `armed`/`arm`/`disarm`/`set_target_mode`; `Armed`, `TargetMode` and `EscapeLayer`
  are new; `escape_layer`, `touched_pane` and `cast_at` are the crate's new public functions.
- `Phrase` gains four variants, and every exhaustive match on it breaks until they are answered.
- `Shell` gains `follow_a_touch` (one call at the end of `pass`) and `cast_target_facts`. Nothing
  new is persisted; nothing new is written to disk.
- Nothing about this wave is configurable. There is no switch for casting, because a tick with
  nothing armed spends nothing at all, and no switch for eligibility, because a rule a user can
  turn off is a rule that has to be right anyway.
