# ADR-0008: First start adopts the world: Raise what is alive, Bury the rest, and never auto-Raise a ghost

**Status**: Accepted; amended 2026-08-11

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

On a store that has never recorded a choice, agentlemancer performs **one deterministic classification
of the whole Catalog**: every Session with live-process evidence this tick becomes **Raised**;
every other Session in the Catalog becomes **Buried**. Thereafter nothing changes — Rule T
continues to auto-Raise newly live Sessions, and only the user ever Buries again. Decided
2026-08-10, from the same live run that produced ADR-0002's guard-scope correction. The
user-facing verb for the action is renamed **Track → Raise** in the same change (CONTEXT.md); this
record is about the policy, not the word.

## Context

Until now, first start tracked nothing and waited for evidence to trickle in. Three things were
wrong with that, all observed live on 2026-08-10:

1. **An empty sidebar is not an honest picture of a machine with forty Sessions on it.** The
   Catalog was full; the sidebar said nothing. The user's mental model — "agentlemancer is a lens over
   the Catalog" (CONTEXT.md) — was contradicted on the first screen they ever saw.
2. **What did arrive, arrived arbitrarily.** A Session became Raised the first tick some signal
   happened to reach it, so the sidebar's contents were a record of detection order, not of
   anything about the user's world.
3. **A ghost got a Card and nobody could act on it.** Session `e110002e` — a Claude Code
   background "spare" with no transcript, no Catalog row, no folder, no title, and a process long
   dead — was Raised, rendered under an **empty-string Group header** as `(no title)`, and its
   Resurrect refusal read "its folder  is gone" (an empty path interpolated into a sentence built
   for a real one) with a remedy the user could not follow. With `hints = "once"`, every repeat
   attempt was a silent shake.

The three share a cause: **there was no moment at which agentlemancer decided what it thought about the
world.** Tracking accreted, one signal at a time, and the surfaces downstream had to render
whatever accretion produced.

## Decision

### 1. "First start" is structural: a tracking store that has recorded nothing

First start is **not** a flag, a timestamp, or a file-existence check in the shell. It is a
property of the value `reconcile` is already handed:

> A `TrackingState` in which `tracked`, `buried`, `aliases`, `group_order`, `collapsed`, and
> `card_order` are all empty has never recorded a choice, by anyone, about anything.

`TrackingState::is_untouched()` names it, and it is exhaustive over the type's own fields by
construction, so a field added later cannot silently fall outside the definition.

Chosen over a `TickSnapshot` flag from the shell (Pure Core, Imperative Shell): a boolean the
shell computes is a second opinion that can disagree with the store it claims to describe, and
every past bug in this codebase has lived in exactly that kind of glue. The predicate reads the
only artifact that can answer the question, and reads it where the decision is made.

**Self-terminating, and idempotent until it terminates.** The classification writes into `buried`
(and usually `tracked`, `group_order` and `card_order`), so the very tick that performs it makes
`is_untouched()` false forever after. If the shell's `save` fails, the next tick re-runs the same
deterministic pass over the same world and reaches the same answer — at-least-once by design
(Idempotency & Replay), never a different answer the second time.

**A world with nothing in it is not a first start that has happened.** If the first tick sees an
empty Catalog, nothing is written, `is_untouched()` stays true, and the classification runs on the
first tick that has a world to classify. That is the honest reading of "adopt the world": there
was no world yet.

### 2. The classification runs only on a tick that could actually look

The pass is performed only when this tick's `panes_reach` and `processes_reach` are both `Read`.
Otherwise it is deferred — which costs nothing, because deferring means writing nothing, which
means `is_untouched()` is still true next tick.

This is Defense in Depth applied to a one-shot decision. With an unreadable process table **no**
Session has live-process evidence, so an unguarded pass would Bury the entire Catalog including
the agent visibly on screen, and would then be unrepeatable because it had written. A failed
reading is not evidence of absence, and a one-time classification is the worst possible place to
forget that.

Per-program blindness needs no separate guard: a `ProgramObservation` whose `reach` is not `Read`
lists no Sessions, so its Sessions are not in the Catalog this tick and are not classified. They
are classified by the first pass that can read them, on the same terms.

### 3. Raised is live-process evidence; Buried is everything else in the Catalog

The Raised side reuses Rule T's existing predicate verbatim — the same liveness Rule L already
computes — so there is exactly one definition of "alive" in the system and the onboarding pass
cannot drift from the sidebar's.

The Buried side is every other `CardId` the tick's `SessionListing`s name. Deliberately **the
Catalog only**: a `CardId` known merely because a hook event mentions it, with no Catalog row
behind it, is not a Session anyone can find again in the Finder, so burying it would file
something the user cannot retrieve. Those are the ghosts, and §4 is about them.

**A Session whose liveness is simply unknowable is Buried, and that is not a state claim.** Buried
is a shelf, not a verdict: it says "not in the sidebar", never "Dead". Such a Session is in the
Finder, badged `buried` beside a state that reads **Unknown** — because Unknown is what its
signals support — and one `enter` returns it. This is the one place the classification is
deliberately coarser than the evidence, and it is safe precisely because the action is reversible
and the *state* beside it stays honest (CONTEXT.md "Raised", "Unknown").

### 4. A ghost is never auto-Raised, and never silently un-Raised

**Rule T gains an explicit, tested clause rather than a new mechanism**: a Session with no Catalog
row in any readable program observation and no live-process evidence this tick is never
auto-Raised. That is already true of Rule T's implementation — Rule T raises on liveness alone —
and it is pinned by test so that a later change cannot regress it without a red build.

For a ghost that is **already** Raised (which is how `e110002e` got on screen — Raised long ago
when it was alive, and `reconcile` never un-Raises), the answer is: **it stays, and the surfaces
tell the truth about it.** Three consequences, each pinned:

- Its Group renders as `(no folder)`, never an empty string. One decision, in
  `reconcile::group_title`, so the sidebar, the Finder's scope line, and the Group's neon tag
  cannot spell it three ways.
- Its Resurrect refusal gets an **unknown-folder arm**: when the folder is empty, the sentence is
  not "its folder  is gone" but a statement of what is actually the matter and a remedy the user
  can perform — "this Session's folder was never recorded, so there is nowhere to resurrect it;
  Bury it if you no longer want it in the list" (both `Form`s; `RefusalReason` prose contract,
  ADR-0007).
- Nothing else. No auto-Bury, no per-ghost notice.

**Why not auto-Bury it** (the alternative this ADR rejects): Bury is the user's action and its
whole contract is reversibility on the user's own terms (CONTEXT.md "Bury"); a Card that removed
itself from the sidebar would be agentlemancer deciding something on the user's behalf and then having
no way to say so. **Why not a notice**: the refusal already delivers the remedy at exactly the
moment the user asks for something impossible, which is where a remedy belongs (Errors Are
Written for Agents); a standing notice would be a second mechanism for the same sentence, fired
when nobody asked (YAGNI, With a Seam Test).

The tension with §1 is deliberate and worth naming: the onboarding pass **does** Bury such a
Session, and afterwards nothing does. Those are different acts. Onboarding is one deliberate
classification of a world on which nobody has ever expressed a preference; after it, a preference
exists, and overriding a preference is the user's alone.

## Consequences

- The first screen a new user sees is their machine, not an empty list. The Catalog stops being a
  thing you have to know to go looking for.
- Everything not on that first screen is exactly one `enter` from returning, in the Finder, where
  it is badged `buried` and reads its honest state.
- `state.json` grows a `buried` entry for most of the Catalog on first start. That is data the
  user's own machine already implies, it is what makes the sidebar stable across restarts, and it
  is what stops Rule T from re-Raising a Session the user has since chosen to leave down.
- The failure direction is chosen: over-Burying (recoverable in one keystroke, from a place built
  for it) rather than over-Raising (a sidebar the user must clear card by card, which is the
  gesture that costs a confirmation each time for a live Card).
- One-outcome invariant, stated for the implementer because six waves' worth of this project's
  worst bugs have lived in impure ordering glue: **the classification is one pass, inside
  `reconcile`, on the same `TrackingState` value Rule T then extends, producing one `Reconciled`.**
  It is not a pre-pass in the shell, not a second `reconcile` call, and not a mutation of
  `TrackingState` anywhere between load and `reconcile`.

## Addendum (2026-08-11): the burials this pass makes are recorded as its own, and expire on contact with reality

The tension named above — "the onboarding pass **does** Bury such a Session, and afterwards
nothing does. Those are different acts." — was true as an argument and false as an
implementation. Nothing in `state.json` recorded *which* act a burial came from, so Rule T could
not tell them apart and excluded every buried Card unconditionally. The consequence, found by a
live QA run: **a Session this pass buried, which later becomes genuinely live, stays invisible
forever.** It is not merely "one keystroke from returning" — the user has no reason to suspect
there is anything to return, because they never buried it.

That is CONTEXT.md's "only the user Buries" broken in spirit by this ADR's own pass, and the
repair is to make the two acts different in the *data* as well as in the prose (ADR-0011):

- `state.json` gains **`adopted`**, an add-only, optional array holding the subset of `buried`
  this pass produced. `reconcile` writes it in the same breath as the burial it describes.
- **Rule T auto-Raises an adoption burial the moment it has live-process evidence** — the same
  evidence, computed the same way, that Raises every other Session — and lifts it out of `buried`
  in that pass, so it is never Raised-and-buried at once. A burial that is **not** in `adopted` is
  a person's, and nothing but an explicit Raise ever lifts it.
- **Absent means "the user's own."** Every `state.json` written before this field existed reads as
  all-user, which is the only default that cannot *undo* something a person did. The cost is
  named: on those files this ADR's original defect persists until such a Session is Raised once by
  hand. A bug that persists is a smaller harm than a choice that is reversed, and reading old
  burials as adoptions would have silently reversed real ones.

What does **not** change: the classification itself (same rule, same one pass, same
one-outcome invariant), the failure direction (over-Burying, not over-Raising), or the argument in
"Why not auto-Bury it" — a Card still never removes itself from the sidebar. This addendum is
about the opposite direction, which that section never covered: a Card agentlemancer removed on its own
initiative putting itself *back* when the world says it should.
