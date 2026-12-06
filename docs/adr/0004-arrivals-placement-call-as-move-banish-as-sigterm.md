# ADR-0004: Arrivals: placement, Call as a pane move, Banish as SIGTERM only

**Status**: Accepted; amended 2026-08-08

> 2026-08-12: "Agent Program"/"program" is now the **Harness**, and "Group" is now the **Crypt** (`ADR-0014`, CONTEXT.md). This record's body is left as written.

Every action that brings a pane to the user — Call, Resurrect, Summon — carries a
`Placement` chosen by the key the user pressed, and `SplitRight` (a full-height pane appended
at the right edge of the necromancer's own window) is the default for all three. **Call**
moves a *living* Session's existing pane, one pty, keeping its process and its scrollback;
it never spawns, copies, or restarts anything. **Banish** ends a living Session's agent by
sending `SIGTERM` to a single, unambiguously attributed pid — once, never `SIGKILL`, never a
process group, never by closing the pane — and it is confirm-gated every time. Decided
2026-08-08.

> **Amended 2026-08-08 — the action recorded below as "Banish" is now called Slay.**
> The word *Banish* was needed for something else: sending a living Session's pane to the
> **Shadowrealm**, alive and still working, which `ADR-0005` introduces. The action this ADR
> decided — one `SIGTERM` to one attributed pid, confirmed every time — is unchanged in every
> respect; only its name is. `Intent::Banish` is `Intent::Slay`, `ConfirmationReason::BanishLive`
> is `SlayLive`, `RefusalReason::NothingToBanish` is `NothingToSlay`, and every rendered string
> follows. **This document is left in its original wording on purpose** (Working Practices:
> record decisions, do not rewrite their history) — read "Banish" below as "Slay", and read
> CONTEXT.md for what Banish means now. The `ProcessInspector::terminate` carve-out below is
> unaffected: it names the OS mechanism, which did not change either.
>
> **Amended 2026-08-08 — `enter`/left-click no longer Resurrects a Dead Card.**
> The "Keys" section below says `enter`/left-click is "live → Jump, dead → Resurrect". That is
> retired: `enter` and a left click are **Jump and only Jump**, whatever the Card's state, and a
> Dead Card answers with `RefusalReason::CardIsDead`, whose remedy names Resurrect. This is a
> user-reversed decision, recorded here rather than discovered: one gesture is one sentence
> ("I go to the agent"), and the come-here gesture — `backspace`/`c`/right-click/ctrl+click —
> already covers "bring it back here", for a Dead Card as much as a living one. `ADR-0005` has
> the full ruling and the rest of the key map.

## Context

The read-only skeleton could show you a Session and take you to it (Jump), or start one
(Summon, Resurrect). It could not bring one to you, and it could not end one. Both gaps
turn into manual `wezterm` and `kill` invocations by hand, which is exactly where a user
acts on the wrong pane or the wrong pid — the failure the prime directive names.

Placement was the smaller half of the same question. Resurrect and Summon previously left
placement to the mux's own default (`wezterm cli spawn` with no target flag = a new tab in
the window of `$WEZTERM_PANE`), which meant a resurrection appeared behind whatever tab the
user was on. With Call arriving and needing a destination anyway, "where does a pane land"
became one decision to make once rather than three defaults to keep in sync.

## Decisions

### Placement is a closed core enum, chosen by the key, never by `plan`

`Placement { SplitRight, NewTab, NewWindow }` lives in `core::domain` and travels on
`Intent::Call`, `Intent::Resurrect`, and `Intent::Summon` into `Command::MovePane` and
`SpawnRequest`. `plan` copies it and never reads it: **the state decides the action, the key
decides where it lands**. That split keeps the arrival policy in one sentence and keeps
`plan`'s rules about *whether* an action may happen uncontaminated by *where* it goes.

`SplitRight` is the default because a sidebar's whole job is to put things beside you, and
because it is the one placement that never hides: a new tab is invisible until you switch to
it. It is spelled `wezterm cli split-pane --top-level --right`; `--top-level` is
load-bearing — without it the mux splits the *pane* named by `$WEZTERM_PANE`, which is
agentlemancer's own sidebar, cut in half.

> **Corrected 2026-08-08** (live-run defect, reproduced deterministically in
> `agentlemancer-e2e/tests/investigate_overlay.rs`): `--top-level` corrupts pane geometry once
> three or more top-level panes exist — overlapping regions, independent of which anchor is
> named — so the spelling above is retired. `SplitRight` now resolves the rightmost
> non-zoomed pane of agentlemancer's own *tab* from a fresh pane list at call time and splits it
> with a plain `--pane-id <anchor> --right`; on the first arrival this is numerically
> identical to the old spelling, and the sidebar is never re-shrunk by later arrivals. If
> the anchor cannot be resolved, the arrival fails honestly rather than falling back to the
> overlapping form.

Changing Resurrect's and Summon's effective default from "new tab" to "appended right" is a
visible behaviour change, recorded here rather than discovered: `t` still gets the old
behaviour, deliberately.

### Call moves the pane; it does not copy, respawn, or duplicate

`wezterm cli split-pane --move-pane-id <pane>` (and `move-pane-to-new-tab` for the other two
placements) relocates the existing pane. One pty, one running agent, the scrollback intact,
and — decisively — **nothing is signalled and nothing is restarted**, so an agent mid-answer
is undisturbed by the pane changing where it hangs. A "Call" implemented as "resume the
Session over here" would have been a second live process for one Session, which the
Card-is-a-Session 1:1 rule forbids outright.

Call therefore refuses a Dead Card (`NothingToCall`, remedy: Resurrect, which starts it
here) and a living Card with no this-tick-verified pane (`CallPaneNotVerified`) — the same
two shapes Jump refuses, for the same reason: the only pane an action may target is a
`VerifiedPane` minted from this tick's snapshot.

### Banish is one SIGTERM to one attributed pid, and nothing else

The design constraint is blunt: **a signal delivered to the wrong process has already
happened**. There is no next tick that undoes it, no honest `Unknown` to degrade to. So the
rule is made structural rather than careful:

- `reconcile` gains **Rule P**, which mints an `AttributedProcess` — a typestate with
  crate-private fields, exactly like `VerifiedPane`, so nothing outside `agentlemancer-core` can
  construct one. It mints only when all four hold in *this* snapshot: the Card has a verified
  pane, that pane has a tty, the process table was read completely, and **exactly one**
  process on that tty is attributed to the Card's own Agent Program. Zero candidates, two
  candidates, a partial listing, a contested pane: all mint nothing.
- `Command::SignalAgent` carries an `AttributedProcess`, not a `Pid`. "Signal this pid" is
  not a command that can be written down.
- `plan`'s Rule X refuses with `NoAttributableProcess` whenever there is none, and that
  refusal carries no workaround, deliberately. The user is told the process cannot be
  identified and that agentlemancer will not guess.

The signal itself is `/bin/kill -TERM <pid>`: an absolute path (a `kill` planted on `PATH`
must never receive a pid agentlemancer has decided is safe to signal), one positive pid (never
`-<pid>`, POSIX's whole-process-group form), and no escalation — an agent that ignores
`SIGTERM` keeps running, and the next tick says so. Ending the pane instead
(`wezterm cli kill-pane`) was never on the table: that takes the agent's terminal away
mid-write rather than letting it flush its own transcript, which is harm to the observed.

Confirmation is unconditional, not keyed on state the way Bury's is. Bury asks because a
Card vanishing is a surprise; Banish asks because work in flight is about to be lost, and
that is true of every living state including `Unknown`.

`ProcessInspector` gains `terminate` rather than a fourth port being introduced. The port is
defined by what varies — the OS process table — and signalling a process varies with exactly
that, needs the same test double (no test may ever signal a real process), and would
otherwise split one OS-process seam in two for one method. The trait's read-only contract is
amended honestly in its own documentation: `processes_on_tty` is the only method the poll
loop calls, so nothing on the tick path can signal anything.

### Naming: `terminate` names the mechanism, not the action

CONTEXT.md's Banish Avoid list bans `kill`, `terminate`, and `stop` — but `ProcessInspector::terminate`, `TerminateError`, and `agentlemancer_system::ps::terminate_argv` use exactly the banned word, and that is deliberate, not an oversight the Avoid list should have caught.

The Avoid lists bind two things: what the user reads, and identifiers that name the *action* — the thing CONTEXT.md defines and the thing `plan`, the UI, and every rendered string must call Banish and nothing else. `terminate` at the `ProcessInspector` seam names something else: the OS mechanism, `SIGTERM` delivered via `kill(2)`, which is what varies behind that port and has its own vocabulary (`man 2 kill`, `man 1 kill`) independent of what agentlemancer calls the user-facing action built on top of it. Renaming the port method to `banish` would misname the port itself — `ProcessInspector` would then own both a read (`processes_on_tty`) and a domain action that is not about inspecting processes at all — and would still need a `TerminateError` underneath it to describe what `kill(2)` actually did, so the banned word would simply move down one layer instead of disappearing.

The carve-out is therefore explicit and narrow: identifiers naming the OS mechanism at a port's shell-out boundary (`terminate`, `TerminateError`, `terminate_argv`, and their doc comments when describing what `kill(2)` does) are exempt from the Banish Avoid list. Every identifier and every string above that boundary — `Intent::Banish`, `Command::SignalAgent`, `ConfirmationReason::BanishLive`, the `x` key's help text, every user-visible rendering — is bound by it without exception, exactly as `core::plan`'s and `agentlemancer-ui`'s own vocabulary tests (`every_rendering_uses_the_vocabulary_and_none_of_the_words_context_avoids`, `the_key_map_uses_the_vocabulary_and_none_of_the_words_context_avoids`) already check.

### Keys: the state decides the action, the key decides where it lands

`enter`/left-click unchanged (live → Jump, dead → Resurrect). `c`/`t`/`w` arrive at
`SplitRight`/`NewTab`/`NewWindow` — Call for a living Card, Resurrect for a Dead one. `x` is
Banish with `confirmed: false`, always. `?` opens a help overlay rendered from
`agentlemancer_ui::KEY_HELP`, the single constant the module's own doc table is written from.

Right-click **and** ctrl+left-click both do what `c` does. Binding both is deliberate: macOS
frequently synthesises ctrl+left into a right click before any program sees it, and just as
frequently does not, depending on terminal and settings. Binding one of them would make Call
work on some machines and silently do nothing on others.

## Rejected: resurrect into an existing idle pane by injecting keystrokes

The tempting shortcut for "bring this Session here" is to find a pane the user already has
open at a shell prompt and `wezterm cli send-text` the resume command line into it. It needs
no new pane, no placement decision, and reads beautifully in a demo.

**Rejected permanently, and recorded here so it is not re-proposed.** agentlemancer does not own
that pane and cannot know what is in it. Detecting "a shell sitting at a prompt" is exactly
the kind of inference this project refuses everywhere else: `ps` output is truncated,
unattributable, and a tick stale by the time the text is sent (`agentlemancer_system::ps`
documents the live case where a running agent's accounting name was a version string, not a
program name). The moment that detection is wrong — a shell that is actually running
`vim`, a `psql` session, a program waiting on a y/n prompt, a pane that changed in the
second between the tick and the keystroke — agentlemancer has typed an arbitrary command line
into a running program on the user's behalf, and pressed return.

That is a violation of both halves of the prime directive at once: harm to the observed
(the injected text is executed by whatever is really there) and an unbounded blast radius
(the text is a shell command line; there is no upper limit on what it can do). No amount of
detection quality fixes it, because the failure is not "our detector is not good enough
yet" — it is that a wrong answer is unrecoverable and the correct answer cannot be
established from a polled, external observation. Moving a pane we can name, or spawning a
new one, is bounded harm; typing into somebody else's program is not (Blast Radius).

`send-text` is therefore not used anywhere in agentlemancer, for any purpose.

## Consequences

- Three arrivals share one placement vocabulary; adding a fourth placement breaks
  compilation at every mux invocation, every key binding, and every outcome phrasing.
- Banish is refusable in more situations than a naive implementation would be — a nested
  `tmux`, an install layout the recognizer has never seen, or two agents of one program on
  one tty all yield "cannot identify the process". That is the intended trade: a refusal
  costs a keystroke, a wrong signal costs somebody's work.
- `PRINCIPLES.md`'s Blast Radius lens is amended: agentlemancer now writes into an Agent
  Program's domain in three places, not two.
- `Pid::as_u32`'s documented promise ("never for signalling") and
  `ProcessInspector`'s ("read-only by contract") are both amended in place rather than left
  as comfortable falsehoods.
