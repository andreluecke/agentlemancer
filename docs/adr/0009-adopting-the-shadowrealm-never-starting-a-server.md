# ADR-0009: Adopting the Shadowrealm by its own marker, and never starting a mux server

**Status**: Accepted; amended 2026-08-10

> 2026-12-03: two test files cited below were renamed: `spike_workspace.rs` is now `crates/agentlemancer-e2e/tests/workspace_hiding_mechanics.rs` (the test `spike_ws_q3b` keeps its name) and `spike_portal_mechanics.rs` is now `portal_pane_mechanics.rs`. This record's body is left as written.

Two decisions about agentlemancer's footprint on the user's `WezTerm`, taken together on 2026-08-10
because they are the same question asked twice — *what may agentlemancer take responsibility for, and
what may it bring into existence?*

1. **agentlemancer re-adopts a tab titled `shadowrealm` when it has no remembered Shadowrealm**,
   reversing the "never read the title back to find it" rule recorded on
   `wezterm::SHADOWREALM_TAB_TITLE`.
2. **Every `wezterm cli` invocation agentlemancer issues carries `--no-auto-start`**, so no code path
   can spawn a mux server behind the user's back.

## Context

### The orphaned Shadowrealm

`portal.json`'s `shadowrealm` field is the Shadowrealm's **only** identity. That was a deliberate
choice (ADR-0005, and the guard on `SHADOWREALM_TAB_TITLE`): a tab somebody else happened to title
`shadowrealm` is not agentlemancer's to park panes in, so re-entry always went through the remembered
`TabId` and recreated when it was gone.

The consequence, observed live on 2026-08-10: a cleared or unreadable sidecar **orphans a real
Shadowrealm**. The tab is still on screen, still titled `shadowrealm`, still holding banished
panes — and agentlemancer no longer knows it exists. Every downstream promise switches off silently:
the `shadowrealm` badge disappears from Cards whose panes are demonstrably parked, Rule J stops
refusing Jump into a tab it is still true that the user must not be taken to, and the next Banish
**forks a second Shadowrealm tab** beside the first. Two tabs with the same name, one of them
unreachable, and nothing anywhere said so.

The reasoning that produced the old rule was sound about a *stranger's* tab and never checked
whether the same reasoning applied to agentlemancer's own marker. It does not.

### The mux server agentlemancer started

Also observed live, and worse in kind: `wezterm cli` against a dead socket **auto-spawns
`wezterm-mux-server --daemonize`**. That is `wezterm cli`'s documented default, and agentlemancer had
never opted out of it. The measured cost was a ~4.8 second hang in the poll loop plus a spawn
attempt — but the cost is not the point. agentlemancer is an external observer (ADR-0001) that
"killing affects nothing", and a poll tick that starts a server is a poll tick that changed the
user's machine. The e2e harness has passed `--no-auto-start` since it was written, for exactly
this reason, stated in its own comments; production never did.

## Decision

### 1. The Shadowrealm is adopted from its title, once, when nothing is remembered

When `portal.shadowrealm` is `None`, agentlemancer adopts a tab from **this tick's own observations**
whose `tab_title` reads exactly `SHADOWREALM_TAB_TITLE`, and persists it.

`SHADOWREALM_TAB_TITLE` is **agentlemancer's own marker**, written by agentlemancer, on a tab agentlemancer
created, for a purpose only agentlemancer has. Refusing to recognize it does not protect the user from
a coincidence; it protects nothing, and it costs them a duplicate tab and a silently disabled
refusal. The residual risk — a user who titles a tab `shadowrealm` by hand and is then parked into
— is real, bounded (banish is a pane *move*: nothing is signalled, restarted, or told), and
strictly smaller than the harm of the status quo, which was to fork a second tab and mis-badge
every Card in the first.

**The tiebreak, decided rather than discovered: two tabs both titled `shadowrealm` → adopt the
lowest `TabId`, and never create a third.** `WezTerm` hands out tab ids ascending within a mux, so
the lowest is the **oldest**, which is the one that has been the Shadowrealm longest and therefore
the one most likely to hold the panes already banished. It is also total and permutation-
independent, which is what makes the adopted tab identical no matter what order the pane
observations arrived in. The duplicate is not hidden: while more than one tab carries the title, a
standing degradation names every candidate and which one was adopted, and stands until the world
stops being ambiguous.

**One-outcome invariant, stated because this is impure ordering glue and impure ordering glue is
where this project's last six waves put their worst bugs:** forgetting and adopting are **one
function, one scan of this tick's panes, one decision, at most one write of the sidecar**, called
exactly once per pass. There is no path on which a tick forgets a tab and then adopts one, or
adopts and then re-checks, or writes twice. The function's contract is total: given
`(remembered, panes, panes_reach)` it yields the tab this tick believes in — which may be the
remembered one, an adopted one, or none — and the sidecar is written **iff** that differs from
what was already there.

The existing guards are kept, unchanged in meaning:

- An **unreadable mux writes nothing.** No panes were observed, so neither forgetting nor
  adopting has any evidence behind it (Defense in Depth: a failed reading is not evidence of
  absence).
- A remembered tab that this tick's panes do not show, or that no longer carries the title, is
  still forgotten — and now, in the same pass, may be replaced by an adopted one.
- Adoption takes effect from the **next** tick, because `TickSnapshot::shadowrealm` for *this*
  tick was already built from the pre-pass value. That is exactly the one-tick lag forgetting has
  always carried, self-healing at the same ~1s cadence as every other observation (ADR-0001), and
  it is recorded here rather than left to be discovered.

#### The title is a bridge, not a second permanent identity

A mechanics spike run against a real headless `WezTerm` the same day
(`crates/agentlemancer-e2e/tests/spike_workspace.rs`) established that a `WezTerm` **workspace** is the
better long-term identity for the Shadowrealm: `PaneObservation` already carries a `workspace`
field on every `wezterm cli list`, parking can be done with `move-pane-to-new-tab --new-window
--workspace shadowrealm`, and `rename-workspace` is a guaranteed release hatch. The spike's verdict
is **adopt, pending GUI verification** — three of its questions are about what a person looking at
`WezTerm` sees (is a window in another workspace truly not drawn; what `activate-pane` does across
workspaces; whether any default keybinding reaches one), and a headless harness cannot answer them.

The orchestrator's ruling, recorded here so the sequencing is not rediscovered: **wave 24 ships the
title-based re-adoption and does not migrate.** It fixes a live bug with zero GUI risk today. The
workspace migration is the **accepted successor**, blocked only on the user's own verification of
those three items — at which point the tab title stops being an identity and goes back to being
what it always was, a label for the user's benefit.

Design consequence, taken now so the successor is cheap: **the adoption scan is one function
taking this tick's observations and answering with the tab agentlemancer believes in.** Migrating means
changing what that function looks at (`tab_title` → `workspace`) and nothing else — no call site,
no persistence shape, no downstream rule moves. It is deliberately not inlined into the pass, and
deliberately not spread across the two places that currently ask about the Shadowrealm.

### 2. `--no-auto-start` on every `wezterm cli` invocation, structurally

Not "on `list`", and not "on the ones we remembered": on **every** invocation, enforced by making
an argv that lacks the flag unspellable.

`agentlemancer_system::wezterm` gains one constructor through which every invocation is built — the
subcommand and its arguments go in, `["cli", "--no-auto-start", …]` comes out — and
`WeztermCli::run` accepts only what that constructor produced. Ten argv builders exist today and
more will be written; a rule enforced by review is a rule that survives until the wave nobody
reviews. This is Parse, Don't Validate applied to a command line: the flag is not checked, it is
the only shape that exists.

The prime directive's first clause is the whole justification. An observer that starts a server
because it looked at one has stopped being an observer. And the failure mode it replaces is
honest: against a dead socket, `wezterm cli --no-auto-start` fails fast, which agentlemancer already
knows how to say — `MuxError::CommandFailed`, an unreadable mux, `PortReach::Unreadable`, no Card
declared Dead on the strength of it.

## Consequences

- A user who deletes `portal.json`, or whose data dir moves, keeps their Shadowrealm: the next
  tick finds it by its own name and takes it back, badges reappear, and Jump keeps refusing.
- `wezterm` restarts still recreate: after a restart no tab carries the title, so there is nothing
  to adopt and the next Banish creates one — unchanged behaviour, reached by a rule that now also
  covers the case where the tab outlived the sidecar rather than the other way round.
- A tab a user titles `shadowrealm` by hand becomes agentlemancer's Shadowrealm. Documented, visible in
  its own title, and undone by renaming the tab.
- agentlemancer can no longer start a `wezterm-mux-server`, on any path, including ones not yet
  written. A dead socket becomes a fast, honest degradation instead of a ~4.8 s stall plus a
  daemon.
- `MuxError`'s reported argv now includes `--no-auto-start`, which is the truth about what was
  run; the two doctor/error surfaces that quote an argv say so.

## Addendum (2026-08-10): the successor is activated — the Shadowrealm is a **workspace**, and the title goes back to being a label

The bridge above shipped "blocked only on the user's own verification of those three items". The
user ran them the same day, on their own `WezTerm`, and all three answered. They are recorded here
verbatim, because they are the only evidence for this decision that no test in this workspace can
ever produce (`spike_workspace.rs`'s `spike_ws_q3b`: a headless mux has no client, so "what is
drawn" is unobservable here, permanently).

- **(A) A window in another workspace is not drawn.** `wezterm cli spawn --new-window --workspace
  shadowrealm` draws **nothing**: no window appears, the tab bar does not change, focus is not
  stolen. That is spike `Q1a`'s GUI-VERIFICATION ITEM, and it is the whole premise — "alive, still
  working, out of sight" becomes true of the *tab* as well as the pane, which it never was while
  the Shadowrealm sat at the end of the user's tab bar.
- **(B) `activate-pane` on a hidden-workspace pane moves the GUI nowhere.** Spike `Q3a` called this
  "the sharpest risk in the whole idea" and it answered in the direction that keeps the design
  honest rather than the one that would have widened it: there is no path from a keystroke to the
  Shadowrealm. So `RefusalReason::JumpIntoShadowrealm` **remains correct and remains required**.
  Relaxing it — the one thing this verification could have unlocked — would make Jump into a
  banished pane a keystroke that changes the mux and not the screen, which is the exact shape of
  lie the prime directive forbids. The refusal is now load-bearing rather than merely polite.
- **(C) `rename-workspace shadowrealm default` makes the hidden window appear, with focus.** The
  escape hatch works end to end (spike `Q4c`). "A banished pane is never unreachable" is therefore
  something agentlemancer can **guarantee** with a command it ships, not something it documents and
  hopes the user's `wezterm.lua` covers.

**The successor is hereby activated.** What follows is what that changes, and the one thing it
deliberately does not.

### 1. Being in the Shadowrealm is an observation, and nothing is remembered

Every entry of `wezterm cli list --format json` carries a `workspace` string — literally `default`
for a window nobody placed anywhere (spike `Q1b`). `PaneObservation` gains it, parsed at the edge
like every other structural field, and **Rule W reads `workspace == "shadowrealm"`**.

That is the whole of the identity. There is no remembered id, no title to confirm, no adoption
scan, and no sidecar field — which is why this is a smaller design than the bridge and not merely a
different one. The design consequence taken in the bridge ("the adoption scan is one function
taking this tick's observations") paid off exactly as intended: migrating deleted that function
rather than rewriting it.

**The parse is strict**: a listing whose entries carry no `workspace`, or a non-string one, is
`MuxError::Unparseable` for the whole call, exactly as a missing `pane_id` or `tab_id` already is.
The alternative — defaulting the field to `"default"` — would silently un-badge every banished Card
and switch off (B)'s refusal, i.e. fabricate the one fact this feature rests on, which is the
failure `parse_pane_list`'s own docs already refuse for `cwd` and `tty`. The accepted cost, stated
rather than discovered: a `WezTerm` too old to report the field degrades the sidebar loudly (an
unreadable mux, the previous cards kept on screen with a notice, no Card declared Dead on the
strength of it) instead of mis-badging. Verified present on `20240203-110809-5046fc22`.

**The ambiguity the bridge had to manage disappears rather than moving.** Two tabs titled
`shadowrealm` were a genuine contradiction — one of them had to be *the* Shadowrealm and the other
was a fork — which is why the bridge needed a tiebreak and a standing degradation naming every
candidate. A workspace is a many-window label: if two windows carry it, **both are the
Shadowrealm**, the badge is right for panes in either, and (B)'s refusal covers both. Nothing is
ambiguous, so nothing is reported. The only choice left is which window a *new* Banish joins, and
that is tidiness, not truth.

### 2. Banish: one decision, one command, never a third realm

Two parks with no join make two hidden windows — spike `Q4b` proved it, as a hazard rather than a
hypothesis. So the join-or-create discipline the tab-based Shadowrealm already had is kept, with
only its lookup changed, and it is stated here as a **one-outcome invariant** because this is
impure ordering glue and impure ordering glue is where this project's last seven waves put their
worst bugs:

> **One fresh listing, taken inside the call; one total decision function over it; at most one
> `wezterm cli` invocation that moves anything.** The decision is
> `{ AlreadyInTheShadowrealm | Join(WindowId) | Create }`, and there is no path on which a Banish
> creates a window *and* joins one, or lists twice, or decides from a listing the shell took a tick
> ago.

- `Join(window)` → `move-pane-to-new-tab --pane-id N --window-id <window>`, where `window` is the
  **lowest** `WindowId` holding a pane whose workspace is `shadowrealm` and which is not the pane
  being banished (total, permutation-independent, and the oldest — `WezTerm` hands out window ids
  ascending, the same reasoning the bridge's tab tiebreak used).
- `Create` → `move-pane-to-new-tab --pane-id N --new-window --workspace shadowrealm`.
- `AlreadyInTheShadowrealm` → nothing runs at all, and the call succeeds.

`--workspace` requires `--new-window` and cannot be combined with `--window-id` (spike `Q1a`), so
these two shapes are the only two that exist; they are built by two argv builders and the third
spelling is not expressible.

A second consequence worth recording, because it removes a hazard rather than guarding one: a
hidden **window** can hold tabs, so a Banish is a `move-pane-to-new-tab` and no longer a
`split-pane --move-pane-id` against a resident. `GuardedMove`'s orphan hazard
(`spike_portal_mechanics.rs` `Q5b`: `WezTerm` tears a pane out of its tab and *keeps* the failure)
is therefore unreachable on the Banish path — not merely checked. It stays exactly where it is on
the arrival path, which still splits.

### 3. The tab title is a cosmetic courtesy: set, never read

`SHADOWREALM_TAB_TITLE` is still written on every banished tab, and nothing anywhere reads it back.
It is what the user sees **if** they visit — via (C), or their own `SwitchToWorkspace` binding — and
a new tab in the hidden window starts untitled (spike `Q5`), so it is set on both the join and the
create path. Its failure is deliberately ignored: the Banish has already landed by then, and
failing a move that succeeded over a label would be worse than an unlabelled tab.

The wave-24 re-adoption logic retires with it. That is not a reversal of the bridge's reasoning — it
is that reasoning reaching its stated end: "at which point the tab title stops being an identity and
goes back to being what it always was, a label for the user's benefit."

### 4. `gent shadowrealm release`, and the silence it must not repeat

(C) is shipped as a command: `gent shadowrealm release` runs `rename-workspace shadowrealm default`,
merging every hidden window back into view with its panes untouched.

The hazard is `wezterm`'s, and spike `Q4c` pinned it: **renaming a workspace that does not exist is
not refused** — it exits zero and changes nothing. A command that learned "was anything released?"
from that exit code would announce releases that never happened. So, the second one-outcome
invariant of this wave:

> **The release command decides and reports from its own fresh listing, taken *before* the rename,
> and never from the rename's exit code.** No pane in that listing carrying `workspace ==
> "shadowrealm"` → it says nothing was in the Shadowrealm and **does not run the rename at all**.
> One listing, one decision, at most one rename, and the sentence printed is a function of that
> listing.

`gent doctor` gains the same fact from observation on its own tick: how many **panes** are in the
Shadowrealm and how many hidden windows hold them, or that it is empty. Panes rather than Sessions,
deliberately — a banished pane may hold no Session agentlemancer knows about, and reporting a count of
Cards would claim a join this row has not made.

### 5. Migration: the bridge-era tab is **not** adopted, and nothing lies

There is a tab titled `shadowrealm` in the **default** workspace on the user's machine right now,
holding live banished panes — the shape wave 24 shipped. Two options, and the reasons matter more
than the choice:

**Rejected: adopt-and-badge its panes by title, "just this once".** It would keep the badges, and it
would be the second permanent identity the bridge explicitly refused to become — parked-ness would
again be answerable two ways, which is the property that lets two answers disagree. Worse, the badge
it preserves would be *false*: that tab is on screen. Rule W's badge means "your pane is somewhere
you are not being taken", and (B)'s refusal enforces exactly that. A tab in the default workspace is
reachable by a click, so badging it `shadowrealm` and refusing Jump into it would deny the user a
pane they can see. **Never lie about state** decides this on its own; One Source of Truth agrees.

**Chosen: they are ordinary visible panes, and the user re-Banishes what they want out of sight.**
On the first tick after the upgrade the bridge-era tab is just a tab. Its Cards lose the
`shadowrealm` badge, read whatever state their own signals derive, and Jump into them works — all
three of which are *true of the world*. Nothing is killed, moved, signalled, or stranded: every
banished agent is still running, still on screen, in a tab the user can see, still titled
`shadowrealm` so they can find it at a glance. Banishing any of them again moves it into the hidden
window, and the old tab disappears when it empties (spike `Q4a`). `portal.json`'s `shadowrealm`
value is ignored from this build on and never written again — the sidecar is explicitly not a
one-way door (`crate::sidecar`'s module doc), the field is dropped from the DTO, an old file's value
is ignored rather than migrated, and losing it costs exactly what it cost before: nothing that is
not re-observed a tick later.

### 6. The GUI cannot be dragged into the Shadowrealm, and here is why

Spike `Q4a` flagged the mirror-image risk and asked for it to be recorded in whatever ADR adopted
this: `wezterm-gui` refuses to sit on an **empty** workspace and switches to a non-empty one, so
banishing the *last* visible pane could in principle drag the user into the Shadowrealm — the exact
opposite of what a Banish means. One structural fact makes it unreachable: **agentlemancer's own sidebar
pane lives in the default workspace and is never banished**, so the default workspace holds at least
that one pane for as long as agentlemancer is running to banish anything at all. This is a property of
the arrangement, not a check in the code, and it is written down here so a future wave that
considers letting agentlemancer banish its own pane knows what it would be paying for.

### Consequences

- The Shadowrealm is invisible: no tab-bar entry, no window, no stolen focus (A). The user's
  complaint that started this — "out of sight is false of the tab" — is answered.
- Nothing about the Shadowrealm survives a restart, and nothing needs to: it is re-observed every
  tick, and after a `WezTerm` restart there is simply nothing in it.
- Jump into the Shadowrealm stays refused, now for a *verified* reason (B) rather than a design
  preference, and the refusal's remedy — the come-here key — is the only way back in, plus
  `gent shadowrealm release` as the guaranteed hatch (C).
- The un-Banish path is provably unchanged: `split-pane --move-pane-id <banished> --pane-id <a pane
  in the default workspace> --right` brings it back and its workspace reverts, because it is now in
  a window that is (spike `Q2c`). Call, and the Portal rotation's own choreography, needed no
  change at all.
- A user on a `WezTerm` too old to report `workspace` gets a loud degradation instead of a wrong
  badge, and that is the trade this ADR chooses on purpose.
