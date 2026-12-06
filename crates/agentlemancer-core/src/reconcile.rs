//! `reconcile`: the pure fold of one tick — observations plus hook events plus the user's
//! tracking choices into Card states, Crypts, and auto-Raise (`ADR-0003`).
//!
//! This is where the prime directive is enforced: **never lie about state**. Every rule below
//! is written so that the honest answer is the *cheap* one — the code has to work harder to
//! claim `Busy`, `Waiting`, or `Idle` than to say [`CardState::Unknown`].
//!
//! No I/O, no clock, no randomness, no ambient order: the result is a function of the tick's
//! inputs alone, and of each input *set* rather than of the order the shell happened to gather
//! it in.
//!
//! **Rule Ln — Lineage** (`ADR-0012`) is the one rule here that touches no state at all: it reads
//! [`TickSnapshot::lineage`], marks each Card **Superseded** or not, and lists the dead ancestors
//! that fold behind it. It cannot promote, demote, or invent a state, and its exclusions are
//! promises rather than filters — see `card_lineage`.
//!
//! # The five signal families
//!
//! | Family | Type | What it can establish alone |
//! |---|---|---|
//! | Hook events | [`FoldedEvents`] | nothing — a claim, pending freshness and corroboration |
//! | Program signals | [`HarnessObservation::signals`] | nothing — a pid to look up, or a claim |
//! | Process table | [`TickSnapshot::processes`] | that a pid is running, and — from the shell's attribution — which Harness a process *is* |
//! | Panes | [`TickSnapshot::panes`] | that a pane exists, not who is in it |
//! | Repo resolution | [`TickSnapshot::repos`] | which Crypt a folder belongs to |
//!
//! No family is the safety net for a state claim (Defense in Depth): every state but `Dead`
//! needs a claim from one family *and* live-process evidence from another.
//!
//! # Rule L — live-process evidence
//!
//! A Session is alive this tick iff at least one holds:
//!
//! - **L1, named pid.** A [`SessionSignal`] for the Session carries
//!   [`Evidence::Process`] and that exact pid appears in
//!   [`TickSnapshot::processes`]. The strong path: the owning harness itself named the process,
//!   and the OS says it is running *now*.
//!
//!   **A pid with no tty counts here, and only here.** The shell's process table holds every
//!   process on a pane's tty *and* every tty-less process it could attribute to a Harness
//!   (`agentlemancer::gather`), the latter carrying
//!   [`ProcessObservation::tty`](crate::ports::ProcessObservation::tty) `None`. That is what gives
//!   a **detached** Session — a background or scripted agent with no controlling terminal, on
//!   nobody's tty and in nobody's pane — a liveness path at all: its own store names its pid, and
//!   this rule finds it. Every *other* rule joins processes to panes by tty, and an absent tty
//!   matches no pane, so a tty-less process is never a pane's occupant (L2), never a pane
//!   candidate (Rule V's C-tty), and never a Slay target (Rule P). Being alive somewhere is not
//!   being somewhere agentlemancer may aim an action at, and the two answers stay separate.
//! - **L2, occupied pane, by a process that is the Session's own harness.** The Session's
//!   hook-claimed pane (Rule V, C-hook) is present this tick, at least one process sits on that
//!   pane's tty, and **at least one process on that tty is attributed to the Session's
//!   Harness** ([`ProcessObservation::harness`](crate::ports::ProcessObservation::harness)) —
//!   *unless* the newest thing the hooks said about the Session is a fresh `Ended` with nothing
//!   after it. A `SessionEnd` we can read, from this working session, is a positive statement
//!   that the agent left; the pane it left behind is still open and someone else's shell sits in
//!   it, so L2 must not keep the Card alive. L1 is deliberately *not* defeated this way: a pid
//!   the harness named and the OS still runs outranks any event, however recent. The weak path,
//!   and the only one available to a harness whose store names no pid.
//!
//!   **The fd channel's arbitration (ARC 13, F03).** L2 is also defeated, for omp Sessions only,
//!   when a process on the claimed pane's tty carries a pid whose **unique**
//!   [`SignalSource::OmpFd`](crate::ports::SignalSource) owner is a *different* Session: the
//!   open-file channel proves that process belongs to that other Session, so this Session's hook
//!   claim is a stale hint about a process that is no longer its own, and L2 must not keep it
//!   alive through that process. Ambiguous pids (two or more distinct `OmpFd` owners) decide
//!   nothing and contribute no defeat. The proven owner then takes the pane through its own
//!   fd/tty link; this Session, with no other evidence, reads `Dead`.
//!
//!   **The pane's freshest claimant is the pane's truth.** L2's occupancy evidence *lapses* for a
//!   Session when **another** Session's hook fold names the same pane with a **strictly newer**
//!   stamp ([`FoldedSession::last_seen_at`](crate::events_fold::FoldedSession::last_seen_at)) than
//!   this one's own. One pane holds one process family, so two Sessions claiming it cannot both be
//!   the agent running in it, and attribution cannot tell them apart — it names *programs*, never
//!   Sessions (Rule V says the same thing about revalidation). The freshest claim is the only
//!   statement this tick has about which of them the pane is currently about, so the older
//!   claimant's occupancy evidence stops being its own. Without the lapse, a Session that a resume
//!   or a continuation forked away from — same pane, older claim, its last event still inside
//!   [`STATE_SIGNAL_VALIDITY_MILLIS`] — reports `Busy` or `Idle` off its successor's pulse for as
//!   long as the successor lives: the stale twin borrows the heir's process, and the Card says
//!   *working* or *finished* about a Session that ended. That is the immortal-`Idle` lie the
//!   attribution half exists to remove, arriving through the one door attribution leaves open.
//!
//!   **Strictly** newer, and a tie leaves both alive. This is Rule V's stale-link revalidation leg
//!   3 ("freshest wins") applied to L2's occupancy channel, deliberately one notch weaker, because
//!   the two rules answer the two questions this module keeps apart: leg 3 decides whether to *aim*
//!   an action and refuses on a tie (`>=`), where doubt must mint nothing; L2 decides whether we
//!   may believe a Session is *gone*, and equal stamps are no evidence about which claimant left,
//!   so both keep their liveness and each Card's own claims decide its state.
//!
//!   Nothing else about Rule L moves. **L1 is untouched** — a pid the Session's own store named and
//!   the OS still runs outranks every claimant, so a Session whose status file is current survives
//!   the lapse, including a detached one: the tick's process table now carries the tty-less agent
//!   processes too (Rule L1 above, `agentlemancer::gather`), which is what makes that sentence true
//!   rather than merely intended. The
//!   `Ended` defeat is untouched, and so are both attribution waivers below: the lapse is about
//!   *whose* occupancy this is, never about how well the process table could be seen, so it applies
//!   whether attribution held or was waived. It is presence of contrary evidence rather than absence
//!   of evidence, and it comes from the hook channel alone — one we either read or did not.
//!
//!   **Failure direction of the lapse, chosen deliberately.** The lapse can only be wrong about a
//!   Session that is alive *in the pane it claims* while another Session claims that pane more
//!   recently — and one pane, one process family says those two cannot both be the agent in it. The
//!   honest cost is therefore paid by Sessions that are alive *somewhere the claim does not
//!   describe*, in two shapes, both observed on a real machine:
//!
//!   - **A Session whose process is not in the pane it claims.** A hook event's pane id is whatever
//!     `$WEZTERM_PANE` held in the reporting process's environment, and a child inherits it: a
//!     Claude Code Session started *from* another agent's pane — a detached/background run, a
//!     scripted one — reports that pane while running on no tty at all. Such a Session can be the
//!     freshest claimant of a pane it never occupied and evict the pane's real occupant, whose Card
//!     then reads `Dead` with its agent right there on screen. Seen live: five Claude Code Sessions
//!     claiming one pane, of which one was the pane's own process, three had exited, and the
//!     freshest was a detached run with no tty at all.
//!
//!     **Fixed at the source, 2026-08-09, for the shape that can be fixed there** (`agentlemancer`'s
//!     `reporter`, ADR-0002's addendum of that date): the hook now reports a pane **only when the
//!     reporting process has a controlling terminal**, so a detached run's inherited
//!     `$WEZTERM_PANE` never becomes a claim and can no longer outclaim anybody. What that guard
//!     cannot catch is the sub-session below, which inherits its host's terminal along with the
//!     variable — so the lapse still needs the failure direction stated here, for one shape rather
//!     than two.
//!   - **A Session with no process of its own.** A sub-session hosted inside another Session's
//!     process shares that process's pane, its tty, *and* its controlling terminal, and has no
//!     separate pulse anywhere; the only liveness it ever had was its host's, and the lapse takes
//!     it away for as long as it runs. This is the residual the reporter's guard cannot see: from
//!     outside, a sub-session reporting and the pane's own agent reporting are two processes in one
//!     terminal session holding one environment.
//!
//!   Both cost a Card that offers **Resurrect** while its Session lives — the cost Rule D already
//!   names in full: visible, user-initiated, and never a signal delivered to the observed. The lie
//!   the lapse removes is the opposite kind: a Card reporting *working* or *finished* for a Session
//!   that ended, on evidence belonging to its successor, which never expires while the successor
//!   lives and which the user has no way to see through.
//!
//!   The attribution half has two exemptions, and both are honest-degradation ones: bare
//!   occupancy counts, exactly as it did before this rule existed, whenever the absence of an
//!   attributed process is not trustworthy evidence of the agent's absence.
//!
//!   The first is when the attribution evidence for that tty is **structurally unavailable** —
//!   `processes_reach` is [`PortReach::Unreadable`], so this tick's view of that tty may be
//!   missing rows. Absence of an attributed process is only evidence when the process table was
//!   actually readable. (The other shape of unavailability, *no rows at all for that tty*, needs
//!   no exemption: an empty tty is not occupied, so L2 does not hold on that path anyway.)
//!
//!   The second is the **nested-multiplexer carve-out**: even when the process table was fully
//!   read, an occupant attributed to no Harness still waives the attribution test when at
//!   least one process on that tty is a known terminal-session forwarder
//!   ([`ProcessObservation::forwards_sessions`](crate::ports::ProcessObservation::forwards_sessions),
//!   `agentlemancer_system::ps::forwards_sessions` — `tmux`, `screen`, `ssh`/`sshd`, `mosh-client`,
//!   `et`, `zellij`). An agent inside `tmux`/`screen`/`ssh` nested inside a `WezTerm` pane runs on
//!   a *different* pty than the pane's own: the pane's tty holds only the forwarding client, and
//!   the agent this Card is about is never going to show up attributed there, however completely
//!   the process table was read. Without this carve-out the refined L2 would mint a permanent
//!   false `Dead` for every nested session — a regression from the pre-refinement behavior
//!   (`Idle`) that the attribution half was never meant to cause.
//!
//!   **Why the attribution half exists.** opencode's plugin API has no exit event — its
//!   `session.deleted` means deleted-from-storage and `global.disposed` carries no session id —
//!   so quitting an opencode session that leaves its pane open produces no `Ended`, the leftover
//!   shell keeps the tty occupied, and a `session.idle` from minutes ago stays inside
//!   [`STATE_SIGNAL_VALIDITY_MILLIS`]. Before this rule the Card claimed `Idle` forever: an
//!   immortal report of finished work, for a Session with no process at all. Claude Code was
//!   spared only by `SessionEnd` defeating L2.
//!
//!   **Failure direction, chosen deliberately.** The refinement trades a *false alive* for a
//!   *false dead*. A pane occupied only by processes none of which the shell could attribute to
//!   the Session's harness now yields no L2 claim, and — with no L1 pid, a readable store, and
//!   readable ports — Rule D below concludes `Dead`. That verdict is wrong in two shapes, both
//!   bounded on purpose:
//!
//!   - A real agent process was running on that tty in an install layout
//!     `agentlemancer_agents::recognition::recognize_agent_process` has never seen. Bounded
//!     because attribution is a set of *exact component matches* derived from process layouts
//!     observed live on a real machine (`argv[0]`'s or `argv[1]`'s final path component being
//!     the harness's own binary name, an interpreter fronting it, or Claude Code's version-named
//!     binary directory), with the kernel's `ucomm` as a fallback — so `None` for every process
//!     on a tty means every one of those checks was made and none matched, never that nothing
//!     was looked at.
//!   - The agent was running on a *different* pty entirely, behind a nested multiplexer or a
//!     remote connection whose forwarding client is the only thing this tty's process table can
//!     ever show (tmux/screen/ssh nested inside a `WezTerm` pane). This shape is bounded — in
//!     fact eliminated for every forwarder agentlemancer knows about — by the nested-multiplexer
//!     carve-out documented above: `agentlemancer_system::ps::forwards_sessions`'s add-only, exact-name
//!     list waives the attribution test whenever one of those known forwarders occupies the tty,
//!     so only a forwarder outside that list can still produce this false `Dead`.
//!
//!   The cost of being wrong, either way, is a Card that offers **Resurrect**, and Rule D names
//!   that cost exactly: acting on it resumes the Session in a new pane beside a live one. It is
//!   a cheap, visible, user-initiated mistake — the original agent is never signalled or touched
//!   (ADR-0001), and the duplicate is a Card the user can Bury. The correction is **not**
//!   automatic in the way "the next hook event, or the next tick the store names a pid, restores
//!   it" would suggest — both halves of that are false. Hook events are never liveness: Rule L
//!   grants it only through L1's confirmed pid or this rule's own attributed occupancy, so no
//!   event, however fresh, revives a Card Rule D has already called `Dead`. And "the store names
//!   a pid" is L1 by definition, which opencode's adapter can never supply: `observe` reports only
//!   `Evidence::Touched` for its Sessions, never `Evidence::Process`, so its store structurally
//!   never names a pid — not this tick, not any tick. What can actually restore liveness for a
//!   Card `Dead` on this trade is one of two things: an attributed process — this harness's own,
//!   finally recognized — appearing on that tty on some later tick (ordinarily because the user
//!   simply ran the agent again in that pane), or the user issuing Resurrect. Both require the
//!   world or the user to act; for opencode, neither is an automatic hatch reconcile itself opens.
//!   The
//!   lie it removes cannot be corrected by anything: an `Idle` Card for a Session that ended is
//!   a report of finished work that never expires while a shell sits in that pane, and `Idle` is
//!   the state a user reads as "this one is done, look at the others".
//!
//! Neither path can be evaluated when an OS port could not be read: with
//! `TickSnapshot::panes_reach` or `processes_reach` [`PortReach::Unreadable`], the absence of
//! liveness is not evidence of death, so Rule D yields `Unknown` (detection.feature: a failed
//! `wezterm cli list` fabricates no state).
//!
//! The age of the signal that *named* the pid is deliberately not consulted: the pid's liveness
//! comes from this tick's process table, and the file only supplied the number. The residual
//! risk is pid recycling — a months-old status file naming a pid that now belongs to `vim`.
//! Named trade-off (Defense in Depth vs. never lie): a recycled pid can at worst show `Unknown`
//! for a Session that is really `Dead`, because every *state* below needs its own fresh claim
//! on top. It can never fabricate a state that summons a human or tells them work is finished.
//!
//! **L1's second leg — the process's own `argv`** (`ADR-0002`'s 2026-08-09 addendum). A
//! [`ProcessObservation`] in this tick's table whose
//! [`names_session`](crate::ports::ProcessObservation::names_session) is this Card is a confirmed
//! pid link exactly like a signal-named pid, and for a stronger reason: the pid came from the same
//! reading that says the process is running, and the Session came from the kernel's record of how
//! it was invoked. It is **always fresh** — there is no stamp to age, because the process table is
//! this tick's own observation — so it may mint a pane through Rule V's C-tty on its own. It is
//! not defeated by `Ended` and not subject to L2's lapse, for L1's reason verbatim: a process the
//! OS still runs outranks any event. Guards: only a process the shell already attributed to a
//! harness is parsed at all, only that harness's adapter parses it, a `names_session` naming no
//! Card in this tick's candidate set contributes nothing (it never *adds* a candidate), and two
//! processes naming one Session on two ttys mint no pane — the ambiguity rule everywhere else.
//!
//! [`Evidence::Touched`] is never liveness: a transcript's
//! mtime says a file changed, not that a process exists.
//!
//! # Rule F — freshness
//!
//! An observation stamped `at` is fresh at `now` within a window iff
//! `-CLOCK_SKEW_TOLERANCE_MILLIS <= now - at <= window` ([`is_fresh`]). Three consequences,
//! each deliberate:
//!
//! - An **unstamped** signal ([`SessionSignal::observed_at`](crate::ports::SessionSignal::observed_at)
//!   is `None`) is never fresh. No clock is substituted for a missing stamp.
//! - A stamp **in the future** beyond the tolerance is *contradictory*, not fresh — clamping it
//!   to zero age would turn a broken clock into a confident state claim.
//! - Freshness is computed with [`Timestamp::saturating_millis_since`](crate::domain::Timestamp::saturating_millis_since),
//!   because both operands come from other programs' files and plain subtraction can overflow.
//!
//! # Rule S — state
//!
//! Hook transitions and activity hints are *claims*; a claim counts only when it is fresh
//! (Rule F) in its window, and only when the Session is alive (Rule L):
//!
//! | Claim source | `Busy` | `Waiting` | `Idle` | no claim |
//! |---|---|---|---|---|
//! | [`TransitionKind`] | `PromptSubmitted` | `AttentionRequested` | `Finished` | `Started`, `Ended` |
//! | [`ActivityHint`] | `Working` | `NeedsAttention` | `AtPrompt` | `Unrecognized` |
//!
//! `Started` bears no state (liveness at an instant is not "sitting at its prompt") and `Ended`
//! bears none either (`Dead` follows from the absence of liveness, never from an event that may
//! be arbitrarily old). An unrecognized hint bears none — a value we cannot read is not a state.
//!
//! Claims are counted **per source**, never per signal ([`SignalSource`]
//! exists for exactly this): the hook fold is one source, and each `SignalSource` is one source.
//! Two signals from one source are one signal, and a source whose own fresh claims disagree —
//! two fields of one status file, two rows of one table — contributes *nothing*, because a source
//! that says two things says nothing. It does not become a disagreement that drags an
//! independent, unambiguous source down with it.
//!
//! Resolution over the surviving per-source claims, in this order:
//!
//! 1. **An attention claim always vetoes `Busy` and `Idle`** — the cardinal sin is
//!    `Idle`-when-`Waiting`, so a Card with a fresh attention claim never reports finished work.
//!    It becomes `Waiting` when that claim has **independent corroboration**, and `Unknown` when
//!    it does not.
//! 2. Otherwise, all surviving claims agreeing on one state ⇒ that state.
//! 3. Otherwise (`Busy` against `Idle`, or no claim at all) ⇒ `Unknown`. Never a tie-break, never
//!    a default.
//!
//! **Independent corroboration** for `Waiting` means one source, other than the ones claiming
//! attention, that separately places the Session in the world this tick: a fresh hook event, a
//! fresh signal from another source, or the process table — the last counting unless the *only*
//! liveness link is a pid that an attention-claiming source named itself. That exception is the
//! "two fields of one file" case: a status file that claims `NeedsAttention` and supplies its own
//! pid has corroborated nothing about itself, however live that pid is. A hook event's pane id
//! confirmed by the mux and the OS (L2) *is* independent — three parties observed it.
//!
//! Waiting is the state that summons a human, and it is the only state that must pass this test
//! (Defense in Depth): `Busy` and `Idle` already rest on Rule L's process evidence, and being
//! wrong about them costs a glance rather than a missed prompt.
//!
//! A hook transition is additionally dropped when an event of a kind the fold does not know
//! arrived after it ([`FoldedSession::unrecognized_after`](crate::events_fold::FoldedSession::unrecognized_after),
//! ADR-0039): we know the claim may have been superseded and we cannot read by what. A
//! *recognized* event that bears no state — omp's non-`ask` `tool_execution_start`, a
//! `PreToolUse` for another tool — says the agent is alive and where, and never drops a claim.
//! Considered and rejected: keeping `Waiting` sticky through an unreadable successor.
//! It would summon a human on the strength of an event we admit we cannot interpret, which is a
//! guess — and `Unknown` still draws the eye.
//!
//! # Rule Tl — the pane-surface channel (`ADR-0030`)
//!
//! The rule engine ([`crate::rules`]) reads one Card's **own pane surface** — this tick's title
//! for the pane Rule V verified, and, when this tick read it and it is no older than
//! [`SCREEN_VALIDITY_MILLIS`], that pane's own text — and returns at most one pick per Card. That
//! pick acts through exactly three doors, and nothing else:
//!
//! - **WORKING** enters Rule S as an ordinary `Corroborating` claim over `Busy`
//!   (`EvidenceSource::PaneSurface`) — ADR-0006's two rungs and the resolver are unchanged by
//!   this arc, so it decides a state only where nothing was *reported*.
//! - **BLOCKED** re-voices `ADR-0013`'s Rule Sc: `Unknown` ⇒ `Waiting` with
//!   [`StateReason::ScreenCorroborated`], on the same gates that rule had — silence rather than
//!   disagreement, a verified pane, a fresh reading of *that* pane, a matching rule.
//! - **IDLE** is the one power this arc grants a non-hook signal over a *report*, bounded to one
//!   sentence: a `Busy` the hooks **reported**, whose newest event of any kind — selected by
//!   greatest [`crate::events_fold::DeliveryIndex`], aged by its own stamp — is at
//!   least [`TITLE_STALE_BUSY_MILLIS`] old, whose pane was read fresh this tick, whose pick over
//!   title and screen together *and* pick over the title alone are both idle (the screen need not
//!   match an idle rule itself; it must only not outrank the title with another pick), and
//!   whose pane still carries a live Claude process, reads `Idle` with
//!   [`StateReason::TitleEndsStaleBusy`]. A future stamp is never stale. **Never `Done`**: a turn
//!   that ended without ever saying so is the Ctrl+C the operator was standing at (intent A1/A5).
//!
//! **A screen fills silence — it neither outranks a report nor breaks a tie between two**, and a
//! `✳` title ends only the one stale state above. Everything it may not do is structural rather
//! than promised:
//!
//! - **It never contradicts a report.** BLOCKED is only consulted on `Unknown`, and a surviving
//!   `Reported` claim always resolves to a state — `Busy`, `Idle`, `Waiting`, or the
//!   `Unknown`/`AttentionUncorroborated` that is *itself* an unconfirmed attention claim. WORKING
//!   is a corroborating claim, which the resolver already refuses to let contradict a report.
//! - **It never settles a disagreement.** An `Unknown` carrying [`StateReason::SourcesDisagree`]
//!   is declined: two fresh claims of equal standing contradict each other there, and answering
//!   that with a third, weaker source would erase the disagreement from the Card instead of
//!   reporting it.
//! - **Its absence proves nothing.** No rule matched, no pane read, a stale reading: `state` and
//!   `reason` stay exactly as Rule S produced them. herdr's `default_known_agent_idle_fallback` is
//!   refused here (intent A5) — no match is `Unknown`, never `Idle`.
//! - **A title that outlived its program testifies to nothing.** Every door above also requires
//!   Rule P's verdict — a live process of this Card's Harness sitting on that pane — so the `✳`
//!   or spinner title a `claude` left behind on a pane now holding a shell mints neither `Busy`
//!   nor the end of a `Busy` (`ADR-0030`).
//! - **It grants no liveness and mints no pane.** A Card with no verified pane is never asked, and
//!   `Dead` is never reconsidered: a screen is text in a terminal, not evidence that a process
//!   exists.
//! - **A contested pane says nothing about anybody.** Rule V's last word is applied *before* a
//!   surface is ever evaluated, so a pane two Cards both claim contributes no claim and no
//!   transform to either.
//!
//! Only Claude Code is asked (intent A6, [`screen::probed_by_rules`](crate::screen::probed_by_rules)
//! is the same gate on the probe side), the engine's report is a rule index, an outcome and a
//! channel, and nothing the rule engine reads off a pane is ever rendered (`ADR-0013`,
//! `ADR-0026`; the cockpit preview, `ADR-0034`'s one surface, is a read of its own).
//!
//! # Rule Tr — a refusal Claude Code recorded (`ADR-0040`)
//!
//! Hooks raise Waiting (and Rule Tl's BLOCKED transform lifts an `Unknown` to it); no Claude Code
//! hook fires when the operator dismisses a permission dialog. Claude Code's own transcript and
//! status file **together** may end the Waiting such a refusal leaves: a post-resolution transform
//! after Rule Tl and before Rule Dn, it turns a live Claude Code Card whose newest transition is an
//! attention request — read `Waiting` by a hook, or that request's lapsed `Unknown · no signal` —
//! into `Idle` with [`StateReason::RequestRefused`] only when the transcript's refusal ending
//! ([`Evidence::RefusalEndedTurn`]) **and** an `idle` status file ([`Evidence::IdleSince`]) for
//! **every** live process of the Session are stamped strictly after the newest event and fresh.
//! Either alone ends nothing (a queued subagent dialog writes the transcript's ending and keeps
//! its status file `waiting`). A `Waiting · screen`, a Busy, and every other Harness's Card are
//! never touched, and the result is never `Done`. The gates are on `apply_refusals`.
//!
//! # Rule D — `Dead`, and the one case that is not
//!
//! A Session known to this tick (tracked, or listed in a harness's Catalog slice) with no
//! live-process evidence is `Dead` — but only when every surface that could have shown liveness
//! was actually readable. `Unknown` instead whenever one of them was not:
//!
//! - the owning harness's store — [`HarnessReach::Unreadable`],
//!   or no [`HarnessObservation`] for that harness in this snapshot at all (it was never asked);
//! - the mux — `panes_reach` is [`PortReach::Unreadable`], so L2 could not be evaluated;
//! - the process table — `processes_reach` is [`PortReach::Unreadable`], so no pid could be
//!   confirmed.
//!
//! *Absence of evidence is not evidence.* A locked database, a `wezterm cli` that timed out, or a
//! `ps` that could not run must never become a screenful of `Dead` Cards — and `Dead` is the one
//! state that offers Resurrect, so fabricating it invites the user to duplicate a live agent.
//!
//! **And one more `Unknown`, from agentlemancer's own action rather than from a surface** (`ADR-0007`):
//! a Card with a **fresh** [`SpawnReceipt`] in
//! [`TickSnapshot::spawns`] is `Unknown` with
//! [`StateReason::JustSpawned`](crate::domain::StateReason) rather than `Dead`.
//! agentlemancer resumed that Session moments ago and the mux answered with a pane, so the surface that
//! would show liveness is a process table nobody has crossed since — CONTEXT.md's second clause
//! for `Unknown` ("liveness itself could not be established"). It is checked **after** every reach
//! clause above, because a surface that could not be read is the more actionable explanation for
//! the same `Unknown`; it grants no liveness, mints no pane, and can never support a state above
//! `Unknown`; and past
//! [`SPAWN_RECEIPT_VALIDITY_MILLIS`] it is gone, leaving exactly the `Dead` that would have been
//! there without it.
//!
//! [`HarnessObservation::skipped`] does **not** suppress `Dead`: a skipped entry is per-entry,
//! and the entries it covers produced no listing. Only a store-wide `reach` failure blinds us
//! store-wide. That split is exactly the one `core::ports` draws between `skipped` and `reach`.
//!
//! # Rule V — the pane
//!
//! A [`VerifiedPane`] is minted here and nowhere else, carries
//! [`TickSnapshot::tick`], and is only ever built from a [`PaneObservation`] in *this* snapshot.
//! Two candidate ties, both requiring evidence from this tick:
//!
//! - **C-tty.** A pid named for the Session (L1) is observed on tty `t`, and exactly one pane in
//!   this tick has `tty == Some(t)`. Self-corroborating: the Session's own process is there.
//! - **C-hook.** The Session's newest hook event named pane `p`, `p` is present this tick, *and*
//!   that pane's `cwd` equals the same event's `cwd`. The second half is not ceremony: pane ids
//!   restart from zero when `WezTerm` restarts, so a remembered pane id alone can name a
//!   stranger's pane, and acting on the wrong pane is a failure mode the prime directive names.
//!
//!   **The fd channel's arbitration (ARC 13, F03).** For omp Sessions, a C-hook candidate whose
//!   pane's tty carries a pid whose **unique** [`SignalSource::OmpFd`](crate::ports::SignalSource)
//!   owner is a *different* Session is dropped before resolution: the open-file channel proves
//!   that process belongs to that other Session, so the hook claim is a stale hint about a
//!   process that is no longer this Session's. The proven owner then takes the pane through its
//!   own fd/tty link (C-tty via L1). Ambiguous pids (two or more distinct `OmpFd` owners) decide
//!   nothing and contribute no drop.
//!
//! Both agreeing ⇒ that pane. Both disagreeing ⇒ `None`, unless the C-hook one is a dead claim
//! (below). Exactly one ⇒ that pane *only if that candidate's own link is fresh* within
//! [`PANE_LINK_VALIDITY_MILLIS`], or — for a lone C-hook — if this tick revalidates it (below).
//! Neither, or an ambiguous tty shared by two panes ⇒ `None`.
//!
//! **A stale link alone never mints.** Liveness may rest on an old link (Rule L: the pid runs
//! *now*, whoever wrote the file), but an action target may not: a status file from last month
//! naming a pid the OS has since recycled would otherwise hand Jump a stranger's pane, and a
//! long-forgotten hook event would do the same after a `WezTerm` restart. The asymmetry is
//! deliberate — a wrong liveness verdict costs `Unknown` instead of `Dead`, a wrong pane means
//! agentlemancer acts on someone else's terminal (Blast Radius). Two candidates that *agree* mint even
//! when both links are old, because agreement between two independent chains is the corroboration
//! freshness was standing in for.
//!
//! **A dead claim does not vote.** The same sentence, followed to its end: a C-hook claim too
//! stale to mint on its own *and* which this tick's own evidence cannot re-earn (the four legs
//! below) is not a statement about where the Session is — so it may not veto C-tty either. It is
//! dropped, and C-tty is judged exactly as if it stood alone, by its own freshness and nothing
//! else. Live on 2026-08-10: an opencode Session resumed through `--session` (a resume emits no
//! event at all), whose plugin's last event six hours earlier named the pane it was *born* in.
//! That pane was still on screen, still in the same repository, hosting a login shell; the agent
//! itself was in another pane, in the Shadowrealm, named by this tick's own process table. The
//! Card reported no pane at all — no `shadowrealm` badge (Rule W has nothing to badge), and
//! Jump, Call and Slay all refused a Session the user could see was alive, with only
//! `gentle shadowrealm release` left as a way back. A claim that cannot mint cannot un-mint: doubt
//! is what two *live* chains disagreeing buys, and a six-hour-old memory of a pane somebody else
//! now occupies is not one of them.
//!
//! **A birth certificate is not a current address** (`ADR-0011`). The `argv` leg names what a
//! process was *started* as — read out of the kernel's record of an invocation that already
//! happened, and unrewritable for the life of the process. opencode's TUI holds every Session of a
//! window in one process, so a user switching in its picker changes which Session is *shown*
//! without changing a byte of that command line, and the generated TUI plugin says so:
//! `agentlemancer.session.attached`, from inside the pane's own occupant, about the present. So an
//! `argv`-derived C-tty candidate **yields its pane** to another Session's C-hook claim on it —
//! and only to that: a pid a harness's own *store* named is a stamped claim about a Session, whose
//! own freshness already governs it, and it is untouched.
//!
//! The rival must be a claim this tick would act on — fresh, or re-earned by revalidation, and not
//! itself outclaimed — which is "a dead claim does not vote" applied in the rival's direction. The
//! uncomfortable case is deliberate: a switch made *hours* ago, whose claim is stale but which
//! revalidation re-earns, still takes the pane, because an old statement about what is on the
//! screen outranks a statement that was never about the screen at all.
//!
//! Two consequences, both intended. **Liveness does not move**: this takes away a place, never a
//! life. L1 reads the links themselves, so the Session switched away from stays alive on its own
//! process — which is the truth, since its history is still loaded in it and one keystroke away —
//! and, with no state signal of its own, reads `Unknown`. **It has no pane**, so Jump, Call and
//! Slay refuse it, which is right in all three directions: there is nowhere to go, nothing to
//! bring, and the process that would be signalled is the one drawing somebody else's screen.
//! The residual agentlemancer cannot see: it cannot tell "a background tab of this process" from "this
//! Session's process is gone and a same-`argv` process lingers". Both read alive-and-paneless,
//! which is the cautious direction — `Unknown` rather than `Dead`, and no pane rather than a
//! wrong one.
//!
//! **The pane's freshest claimant is the pane's truth**, applied to this rule as it already is to
//! Rule L2 and to revalidation's leg 3: a C-hook candidate whose pane another Session claims
//! *strictly* more recently is not a target. Without it the switch *back* — the picker returning
//! to the Session the pane was launched with — left both Sessions holding one pane, and
//! "one pane, one claimant" below handed it to neither. A tie still mints nothing, there as here.
//!
//! ## Stale-link revalidation — the one way an old C-hook claim is re-earned
//!
//! *The link* alone still never mints; what mints is a stale link **plus this tick's own OS-level
//! corroboration of it** — a second, independent chain standing in for freshness, the same shape
//! as the agreement clause above but not its equal: C-tty's second chain corroborates the
//! *Session* itself (its own confirmed pid, sitting on that tty), where this rule's second chain
//! corroborates only the Session's *harness* being present on the pane's tty — attribution names
//! programs, not Sessions, and nothing in this tick tells the two apart. That gap is exactly what
//! the "Failure direction" section below is about. A C-hook claim older than
//! [`PANE_LINK_VALIDITY_MILLIS`] mints its pane when **all four** of these hold, every one of them
//! a fact of *this* tick:
//!
//! 1. **The pane is here, and the mux was read in full.** The claimed pane is present in this
//!    tick's [`TickSnapshot::panes`] and `panes_reach` is [`PortReach::Read`]. C-hook's own
//!    `cwd` agreement is unchanged and still required on top. The full read is not ceremony:
//!    freshness is what is being substituted for, and a partial pane listing can hide exactly the
//!    contradiction leg 2's own ambiguity check exists to catch — a second pane sharing this
//!    pane's tty that a partial listing simply never showed us.
//! 2. **A process of the Session's own Harness is on that pane's tty, and that tty is
//!    claimed by exactly this one pane.** `processes_reach` is `Read`, that pane's canonical
//!    facts name a tty ambiguous to no other pane this tick — the same `single(matching)` rule
//!    C-tty applies to a pid's tty (this module's headline: "ambiguous tty ⇒ `None`") — and at
//!    least one process on it carries `harness == Some(card.harness)` — the same exact-match
//!    attribution Rule L2 and Rule P read
//!    ([`ProcessObservation::harness`](crate::ports::ProcessObservation::harness)), never a guess.
//! 3. **No fresher claim on that pane.** No *other* Session's hook fold names the same pane with a
//!    stamp at or after this Session's own. Freshest wins — that is the one-pane-one-claimant rule
//!    applied before minting rather than after — and a tie is a doubt, which mints nothing.
//! 4. **Nothing fresh contradicts it.** Revalidation never mints *against* a C-tty candidate: one
//!    that agrees has already minted without needing this rule, and one that disagrees still
//!    refuses whatever its age, so staleness never outranks a live channel. Its second job is the
//!    one "A dead claim does not vote" names — passing these legs is what earns a stale C-hook
//!    claim its *veto*, and failing them is what drops it out of the resolution entirely. On top
//!    of that, the Session's own newest hook event may not be a fresh, unsuperseded `Ended` — Rule
//!    L2's defeat, for the same reason: hooks we can read saying the agent left that pane are a
//!    fresher statement than the claim being revalidated.
//!
//! Any leg failing mints nothing, exactly as before this rule existed: an unreadable process table
//! or mux, a pane with no tty, a tty with nothing attributed to this harness, a rival claim, a
//! contradicting C-tty.
//!
//! **Why it is stricter than Rule L2, deliberately.** L2 waives its attribution test twice — for
//! an unreadable process table, and for the nested-multiplexer forwarder — and revalidation waives
//! neither. The two rules answer different questions. L2 asks "may we believe this Session is
//! gone?", where the honest answer under missing evidence is *no* and the cost of the waiver is a
//! Card that stays alive. Revalidation asks "may we aim Jump or Call at this terminal on a claim
//! that has expired?" (Slay never asks it at all — see "Failure direction" below), where the
//! honest answer under missing evidence is *no target*, and
//! bare occupancy is no answer at all: **a `tmux` client on the tty is not evidence that this
//! Session's agent is there.** The forwarder is precisely the process whose job is to front
//! *something else* — its window may have been switched, its remote session replaced — so waiving
//! attribution here would aim an action at a pane on the strength of "something is running in it",
//! which is what the whole rule exists to refuse. Same for an unreadable process table: an absence
//! we could not see is a reason not to conclude death (L2), never a reason to act.
//!
//! **Failure direction, chosen deliberately.** The wrong outcome Jump or Call can produce on a
//! revalidated pane is landing on a pane where the Session's own agent has been replaced by a
//! *different* Session of the same harness that has never emitted an event — a session started
//! before the Integration was installed, or one whose hook snapshot never reached the event file.
//! Leg 2 sees `opencode` on that tty and cannot tell the two apart, because attribution names
//! programs, not Sessions. This is squarely in scope after a `WezTerm` restart, not a hazard
//! C-hook's `cwd` agreement already catches: pane ids restart from zero, and a same-folder
//! stranger session started after the restart carries the very `cwd` the agreement clause checks,
//! so the restart is one more way to reach this exact replacement rather than a different, solved
//! problem. Two things bound it:
//!
//! - A replacing Session that emits *any* event claims that pane with a newer stamp and wins leg 3
//!   outright, so the mistake requires a replacement that stays silent for as long as it lives.
//! - The mistake is a **mis-targeted focus or pane move**: the user is taken to, or handed, a pane
//!   holding an agent of the right harness in the right folder but the wrong conversation. Both are
//!   visible in the instant they happen and undone by looking away or moving the pane back.
//!
//! Slay is the one action where a mis-target is *not* undoable, and it is where this rule is
//! structurally excluded rather than merely bounded: a pane minted by revalidation carries
//! `PaneProvenance::Revalidated`, and Rule P's own
//! `attributed_process` refuses to mint an `AttributedProcess` — Slay's only remedy-free target —
//! through a pane carrying it. A revalidated pane corroborates a *harness*, never a *Session*, and
//! naming the Session is the one thing Rule P exists to do; Slay on such a Card answers
//! [`RefusalReason::NoAttributableProcess`](crate::plan::RefusalReason::NoAttributableProcess),
//! the same remedy-free refusal an unreadable process table or two ambiguous candidates already
//! give. Jump and Call read only [`Card::pane`](crate::domain::Card::pane) and never the
//! provenance behind it, so they keep working on a revalidated pane unchanged — which is exactly
//! why the two bullets above exist to bound *their* mis-target risk, a cost this rule never asks
//! Slay to pay.
//!
//! The lie it removes runs the other way and cannot be seen at all: a Session that is honestly
//! **Idle** and visibly on screen, whose Card refuses Jump and Call forever because its last event
//! is thirty minutes old. An idle agent emits nothing by definition, and a harness whose store
//! never names a pid (opencode — `Evidence::Touched` only, Rule L2) has no second channel that
//! could ever refresh the link, so the refusal is permanent until the user walks to the pane by
//! hand — which is the one thing agentlemancer exists to spare them. A permanently un-actionable Card
//! that says "alive, right there" is a worse failure than an undoable mis-focus, and unlike the
//! mis-focus it is invisible: the user cannot tell a refusal-because-expired from a
//! refusal-because-gone.
//!
//! **One rule, both programs.** Nothing in the four legs names a Harness: leg 2 compares
//! against the Card's *own* `harness`. A Claude Code Session whose status file went stale — the
//! pid dropped out of the table, or the file stopped being rewritten — is revalidated by exactly
//! the same legs. It composes with C-tty rather than duplicating it: when a stale C-tty candidate
//! agrees with the stale C-hook one, the agreement clause mints first and revalidation is never
//! consulted; when they disagree, the legs decide whether the stale claim is live enough to
//! refuse (leg 4, and "A dead claim does not vote" above); and a lone stale C-tty candidate is
//! **not** revalidated by this rule at all, because its own hazard is pid recycling, which no
//! amount of this tick's tty evidence rules out.
//!
//! **One pane, one claimant.** If two Sessions correlate to the same pane in one tick, *neither*
//! gets it. A pane hosts one agent; two claims on it mean at least one is wrong, and there is no
//! way to tell which — so both Cards report no target rather than one of them being handed a pane
//! that may belong to the other.
//!
//! A `Dead` Card never carries a pane: there is no process there to focus, whatever else is
//! sitting in that pane.
//!
//! # Rule C — Contested
//!
//! A Card is **contested** this tick iff the argv channel places running processes for its one
//! Session in **more than one pane** — two terminals, in two places, each running an invocation
//! of the same Session. [`Card::contested`](crate::domain::Card::contested) carries those panes,
//! sorted; it is empty for every other Card.
//!
//! A **badge, never a state**, beside `detached` and `shadowrealm`: it says how many bodies the
//! Session has, not what any of them is doing. It changes no state, mints no pane, and grants no
//! liveness — Rule L already knew the Session was alive, from these very processes. What it
//! changes is that Jump, Call, and Slay can *say* it
//! ([`RefusalReason::Contested`](crate::plan::RefusalReason::Contested)) instead of answering
//! carries [`TickSnapshot::tick`], and exists for exactly one consumer: Slay's `SIGTERM`. It is
//! the strictest rule in this module, because it is the only one whose mistake cannot be undone
//! by the next tick — a signal delivered to the wrong process has already happened.
//!
//! All six conditions, every one of them from *this* snapshot:
//!
//! 1. The Card has a [`VerifiedPane`] this tick (Rule V, with its
//!    one-pane-one-claimant clause already applied). No pane, no process.
//! 2. That pane's provenance is
//!    `PaneProvenance::Linked`, never
//!    `PaneProvenance::Revalidated`. Revalidation corroborates
//!    the Session's *harness* being on that tty, never the Session itself (Rule V, "Stale-link
//!    revalidation" — the failure direction it names), and Rule P exists to name the Session.
//!    Good enough for Jump and Call, a mis-target that is visible and undoable; not good enough
//!    for a `SIGTERM`, which is not.
//! 3. That pane's canonical facts name a tty.
//! 4. [`TickSnapshot::processes_reach`] is `Read`. A partial view of the process table can hide
//!    a *second* candidate, and condition 5 is precisely a claim about how many there are.
//! 5. **Exactly one** process on that tty carries `harness == Some(card.harness)` — the
//!    attribution `agentlemancer::gather` applied, the same field Rule L2 reads.
//! 6. That process's pid is not 0. `kill(2)` treats pid 0 as "every process in the signalling
//!    process's own process group", not one process — the opposite of Slay's contract — so a
//!    `ProcessObservation` reporting it (never a real pid on a sane OS, but nothing here trusts
//!    that) is excluded before condition 5 even counts candidates, structurally rather than by
//!    hoping the OS shell-out boundary catches it (`agentlemancer_system::ps::terminate_argv` refuses
//!    it too, independently, as defense in depth).
//!
//! Anything else mints nothing: no pane, a revalidated pane, no tty, an unreadable process table,
//! a tty with nothing attributed to this harness, a pid of 0, and — the case this rule exists
//! for — *two or more* candidates. Two agent processes of the same harness on one tty means at
//! least one of them is not the Session this Card is about, and there is nothing in this tick
//! that says which; refusing costs the user a keystroke and a retry, while guessing costs
//! somebody an agent mid-answer (prime directive, Blast Radius).
//!
//! Note what is deliberately *not* consulted: `ProcessObservation::command`, `args`, the pids
//! named in the harness's own status files (L1's links), and the hook fold. A status file naming
//! a pid is exactly the kind of evidence that outlives its process (`core::ports`, [`Pid`]) —
//! good enough to corroborate liveness, nowhere near good enough to aim a signal. Rule P reads
//! only the OS's own view of this tick, joined through the pane the same tick verified.
//!
//! # Rule T — Raise
//!
//! Every Session with live-process evidence is auto-Raised, unless it is buried: buried stays
//! buried until an explicit Raise (CONTEXT.md "Bury") — **when a person buried it**. See "Burial
//! provenance" below for the one burial that yields on its own, and why it is not an exception to
//! that sentence but the thing that makes it true. So is a Session the shell holds a
//! [`SpawnReceipt`] for (`ADR-0007`), fresh or expired — the Card
//! must still be there for Rule D to render its answer on, `Unknown`/`JustSpawned` or plain
//! `Dead`; in production this changes nothing observable, because a receipt exists only for a
//! Card `plan::plan_resurrect` already found Raised. Buried Cards never appear in [`Derived`].
//! `reconcile` never *un*-Raises — that is Bury's alone, with the one exception below for
//! non-Sessions — and never forgets an alias or an order entry for a Card that is merely absent
//! this tick, because absence is routinely a harness we could not read.
//!
//! **A ghost is never auto-Raised** (`ADR-0008`): live-process evidence alone drives the union
//! above, and a `CardId` with no Catalog row behind it — known only because a hook event or a
//! harness's own signal mentions it — earns no evidence from that mention alone. It joins
//! `tracked_after` only when its liveness computed the same way every other candidate's does, and
//! an already-Raised ghost (Raised while it was still alive, in some earlier tick) simply stays,
//! because `reconcile` never un-Raises anything — that is Bury's alone, on the user's own say-so.
//!
//! **An omp hook event alone mints no candidate** (ARC 13, criterion 18): the Integration's
//! events are claims about a pane, not a Catalog listing, so an omp Session becomes a candidate
//! only through its Catalog listing, the user's tracking record, or a spawn receipt — never
//! through the hook fold alone. Claude Code and opencode keep minting candidates from their
//! hook events, exactly as before; the carve-out is omp's alone. A fileless omp Session
//! therefore stays out of `Derived` however loudly its Integration reports it, and Summon's
//! spawn receipt (`ADR-0007`) tracks its pane in the meantime.
//!
//! **A non-Session never has a Card** (issue #1). An id a harness's own store was read and
//! positively classified as *not* a Session ([`HarnessObservation::non_sessions`] — an opencode
//! task-tool subagent run, `ADR-0012`) is removed before any rule runs: out of the hook fold, so
//! its events neither mint a candidate nor outclaim the parent Session whose pane they share
//! (Rule L2's lapse), and out of `tracking` — standing, alias, card order, lineage fold — so a
//! Card Raised for it before this rule existed is forgotten rather than left `Dead` forever. This
//! is the one forgetting `reconcile` does, and it is licensed by a positive claim, never by
//! absence: nothing is forgotten while any observation for that harness is `Unreadable`, and an id
//! another observation lists as a Session stays one. The event files themselves are agentlemancer's own
//! and stay untouched; the claim is re-derived every tick.
//!
//! One repair, the only cross-field contradiction that changes what is *shown*: a `CardId`
//! recorded as both tracked and buried is repaired to buried-only.
//! [`TrackingState::from_parts`](crate::domain::TrackingState::from_parts) deliberately leaves
//! that to be resolved here, against the tick.
//!
//! ## Burial provenance — the one burial that lifts itself (`ADR-0011`)
//!
//! CONTEXT.md says **only the user Buries**, and the first-start pass below is not a user: it is
//! one deterministic classification of a machine agentlemancer had never looked at, which buries every
//! catalogued Session that happened not to be running in that single instant. Treating its output
//! as a decision made the promise false in spirit — a Session it buried which *later* came
//! genuinely alive stayed invisible forever, on the strength of a choice nobody made and with no
//! way for the user to know a choice had been made at all.
//!
//! So [`TrackingState::adopted`](crate::domain::TrackingState::adopted) records **which burials
//! were the pass's own**, always a subset of `buried`, and Rule T auto-Raises one the moment it
//! has live-process evidence — the same evidence, computed the same way, that Raises everything
//! else. A burial *not* in that set is a person's, and nothing here ever lifts it.
//!
//! Two repairs keep the two sets honest, both done against the tick like every other repair here:
//! a Card this rule Raised out of an adoption burial leaves `buried` in the same pass (otherwise
//! it would be Raised and buried at once, and flap for as long as it lived), and provenance for a
//! Card that is no longer buried is dropped, because it describes a burial that no longer exists.
//!
//! **On disk, absent means "the user's own"** — the store's `adopted` key is add-only and
//! optional, and every file written before it existed reads as all-user. That default is the only
//! one that cannot *undo* something a person did: the alternative would auto-Raise Cards a user
//! deliberately buried, silently reversing an explicit action, where this merely leaves the old
//! behaviour in place for old files until the Session is Raised once by hand. A bug that persists
//! is a smaller harm than a choice that is reversed.
//!
//! ## First start adopts the world (`ADR-0008`)
//!
//! When [`TrackingState::is_untouched`](crate::domain::TrackingState::is_untouched) — nothing has
//! ever recorded a choice — **and** `panes_reach` and `processes_reach` are both
//! [`PortReach::Read`], `reconcile` performs one deterministic classification of the whole
//! Catalog, in the same pass Rule T's ordinary union already computed: every Catalog Session
//! (every `CardId` named by a [`SessionListing`] this tick) with
//! live-process evidence is already in `tracked_after` by Rule T's own rule, and every other
//! Catalog Session is written into `buried`. Nothing outside the Catalog is touched — a ghost gets
//! neither, exactly as the ordinary rule above already leaves it.
//!
//! Deferred rather than guessed at when either reach is not `Read`: deferring costs nothing, since
//! writing nothing keeps [`TrackingState::is_untouched`](crate::domain::TrackingState::is_untouched)
//! true for the next tick that can actually look. Self-terminating: the write this pass makes is
//! exactly what makes `is_untouched` false forever after, so it runs at most once in a
//! `TrackingState`'s life.
//!
//! # Rule G — Crypts and Chambers
//!
//! Projects and worktrees are **observed** (`ADR-0031`): the known projects are the Raised Cards'
//! projects, the added ones and every repository the gather observed ([`TickSnapshot::crypts`]);
//! a repository's rows are its listing (fresh or retained) plus the toplevels its Raised Cards
//! and live Sessions resolve to. A Card goes under the worktree its folder's toplevel **equals**,
//! or, when the folder's resolution is not a repository answer, under the listed worktree that is
//! its folder's longest prefix, else into a plain-folder project of its own. A hidden project or
//! glob-hidden row is drawn, marked, only while a living agent occupies it — a Raised Card that is
//! not Dead, or a live Session (Buried included) (V8). Order is a function of observations (R6):
//! nothing reads `group_order`'s or `card_order`'s positions, and both are still appended to and
//! written back exactly as before.
//! Full definition on `place_in_crypts`, this module's own source.
//!
//! **The Crypt's title** (contract ruling, CONTEXT.md "Crypt"): `~` when the folder *is*
//! [`TickSnapshot::home`], `(no folder)` when the folder was never recorded (an empty path — the
//! ghost shape ADR-0008's own incident produced), otherwise the folder's own name. One function,
//! `crypt_title`, so the sidebar and the Finder's scope line cannot spell a Crypt's name two
//! ways; `home` is resolved once by the shell at construction and carried in unchanged, never
//! re-read from the environment per tick (Time and the world outside are data).
//!
//! # Rule Dt — Detached
//!
//! A **badge, never a state**, for a Session alive with no terminal of its own: Rule L granted
//! liveness through **L1 only** (a pid the Session's own harness named), every process confirming
//! one of those pids carries no tty, and Rule V minted no [`VerifiedPane`] for it. Nothing here
//! touches [`CardState`] — a detached Session that is Waiting still reads as Waiting; what changes
//! is which refusal Jump and Call answer with, `RefusalReason::Detached` rather than the "the next
//! tick may verify it" promise a tty-less process can never keep (`ADR-0006`, the `be5f7a9e`
//! defect). Full definition on `is_detached`, this module's own source.
//!
//! # Rule W — the Shadowrealm badge
//!
//! A **badge, never a state**, for whether this Card's own [`VerifiedPane`] sits, in this tick's
//! own observations, in the workspace [`SHADOWREALM_WORKSPACE`] names. Purely an observation and
//! nothing remembered (`ADR-0009`'s 2026-08-10 addendum): a Card with no pane verified this tick,
//! or whose pane's workspace this tick's own observations disagree about, answers `false` rather
//! than a stale claim. Nothing here touches [`CardState`] — a Waiting Session in the Shadowrealm
//! still reads as Waiting. Full definition on `in_shadowrealm`, this module's own source.
//!
//! # Determinism, and what the shell may not vary
//!
//! Every input vector is consumed as a *set*: permuting it, or delivering the same observation
//! twice, cannot change the result. Two observations sharing an identity but disagreeing
//! (one `PaneId`, two `cwd`s; one folder, two roots; one Session, two folders) are
//! *contradictory*, and a contradictory identity supports no claim — which keeps the answer
//! independent of which copy arrived first. Two [`HarnessObservation`]s for one harness are the
//! same rule at store scope: their listings and signals are unioned, and the most cautious
//! `reach` wins, so an `Unreadable` copy blinds that harness's Cards no matter where it sits in
//! the vector.
//!
//! # Shapes that differ from ADR-0003's first design
//!
//! - `TickSnapshot::repos` is `Vec<RepoResolution>`, a core-owned mirror of
//!   `agentlemancer_system::repo_probe::RepoInfo` — the pure core cannot depend on the crate that
//!   shells out to `git`, so the binary maps, exactly as it does for `HookEventV1`. The mirror
//!   also carries the probe's two structural refusals (`FolderGone`, `WorktreeLinkBroken`) as
//!   outcomes, so a deleted worktree is representable rather than indistinguishable from a plain
//!   folder.
//! - `Derived` has no degradation channel. The
//!   shell already holds every `RepoProbeError`, `HarnessReach`, and `skipped` entry and surfaces
//!   them; `reconcile` only makes sure they never become a fabricated state.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::domain::{
    AttributedProcess, Card, CardId, CardLineage, CardState, Cause, Chamber, ChamberId, Contested,
    Crypt, CryptId, CryptKind, CryptKindTag, DegradedSurface, HarnessKind, HiddenCrypt, InertText,
    ListingProvenance, ListingState, Location, PaneId, PaneProvenance, Place, SessionId,
    SessionListing, Standing, StateReason, TickId, Timestamp, TrackingState, TreeKind,
    VerifiedPane, WorktreeBadge, scrub_title_text,
};
use crate::events_fold::{
    DeliveryIndex, FoldedEvents, FoldedSession, HydratedLevel, TransitionKind, TurnEnd,
};
use crate::git_facts::{
    BranchFacts, BranchName, ChamberEntry, ChamberFacts, CryptObservation, GitAnswer, GitFailure,
    Inapplicable, Listing, Oid, Upstream,
};
use crate::lineage::LineageResolution;
use crate::ports::{
    ActivityHint, Evidence, FocusReading, HarnessObservation, HarnessReach, PaneObservation, Pid,
    ProcessObservation, SHADOWREALM_WORKSPACE, SessionSignal, SignalSource, SpawnReceipt, TtyName,
};
use crate::rules::{Channel, PaneSurface, RuleMatch, RuleOutcome, RuleSet};
use crate::screen::{SCREEN_VALIDITY_MILLIS, ScreenObservation};

/// How far a stamp may sit in the *future* and still count as "now", in milliseconds.
///
/// Hook events are stamped by the reporter's clock and `TickSnapshot::now` by agentlemancer's. Both
/// are the same machine, so only sub-second differences are expected; this absorbs coarse timers
/// and small NTP steps. Beyond it, a stamp from the future is treated as what it is — a
/// contradiction — rather than clamped to zero age, which would turn a broken clock into a
/// confident state claim.
pub const CLOCK_SKEW_TOLERANCE_MILLIS: i64 = 2_000;

/// How long a state-bearing signal may support `Busy` or `Idle`, in milliseconds (8 hours).
///
/// Hook transitions are **edges, not heartbeats**: `UserPromptSubmit` fires once and nothing
/// follows until the turn ends, so a genuinely `Busy` agent's newest event is exactly as old as
/// its task. The window is therefore not "was there recent activity" but "do we still trust that
/// we have not missed the next edge" — one working session's worth. Past it, the edge alone no
/// longer supports a state and the Card falls to `Unknown`, which is what keeps a machine that
/// slept overnight from presenting yesterday's edges as today's truth.
pub const STATE_SIGNAL_VALIDITY_MILLIS: i64 = 8 * 60 * 60 * 1_000;

/// How long an attention claim may support `Waiting`, in milliseconds (30 minutes).
///
/// Deliberately shorter than [`STATE_SIGNAL_VALIDITY_MILLIS`] — `Waiting` is the state that
/// summons a human, and it is never derived from a single stale signal (Defense in Depth).
/// `AttentionRequested` is also the one edge whose successor may never arrive: hooks are known to
/// miss permission-approval results (ADR-0002). Thirty minutes covers a coffee break, during
/// which the request really may still be pending, and is short enough that a backfilled event
/// file cannot summon anyone to a prompt from this morning.
///
/// After it, the Card is `Unknown` — never `Idle`. Nothing here may conclude that an attention
/// request was answered; the absence of a successor is not an answer. Rule Tr ([`RefusalReading`],
/// `ADR-0040`) ends such a request only on two **present** records of Claude Code's own — its
/// transcript's refusal ending and an `idle` status file for every live process, both stamped
/// after the newest hook — and so concludes from a record, never from this window's lapse.
pub const ATTENTION_VALIDITY_MILLIS: i64 = 30 * 60 * 1_000;

/// How recent a Session-to-pane link must be to aim an *action* at it, in milliseconds
/// (30 minutes).
///
/// Its own tier, below [`STATE_SIGNAL_VALIDITY_MILLIS`], because it guards something different:
/// not "what is this agent doing" but "which terminal will Jump raise". Both of the facts a link
/// rests on are falsified *silently* — the OS recycles pids, and `WezTerm` restarts hand pane id 3
/// to a stranger — so the link is the one place where an old signal must stop being usable even
/// though it is still perfectly readable (Blast Radius: acting on the wrong pane is a prime
/// directive failure mode).
///
/// Thirty minutes, matching [`ATTENTION_VALIDITY_MILLIS`] in length but not in meaning — the two
/// are separate constants so tightening one never silently moves the other. It is long enough
/// that a Session whose status file was rewritten this working stretch stays Jumpable, and short
/// enough that pid recycling and a mux restart cannot plausibly have happened unnoticed. A Session
/// whose link has gone stale keeps its state and reports no target, which is the honest answer:
/// we still know it is alive, we no longer know where — *unless* this tick re-earns the claim on
/// its own evidence (Rule V's stale-link revalidation), which is how a Session that is idle by
/// definition, and therefore silent by definition, stays actionable past this window.
pub const PANE_LINK_VALIDITY_MILLIS: i64 = 30 * 60 * 1_000;

/// How long a [`SpawnReceipt`] stands in for the signal that has not
/// arrived yet, in milliseconds (45 seconds) — `ADR-0007`.
///
/// Judged rather than tuned, and stated so it can be falsified. It must exceed a cold
/// `opencode`/`claude` start on a loaded machine (seconds, dominated by the runtime's own module
/// resolution) plus one poll interval plus one adapter pass, so that the ordinary case is covered
/// end to end; and it must stay far below the point where a user reasonably concludes the spawn
/// simply failed and wants to try again. Forty-five seconds is the smallest round number that
/// clears the first bound with room, and it is short enough that a genuinely failed spawn is
/// re-armable inside a minute.
///
/// Its own tier, deliberately unrelated to every window above it: those age *other programs'*
/// signals, this one bounds agentlemancer's memory of its own action. Expiry restores exactly the
/// behaviour that existed before receipts, with no residue — a Card that was going to be `Dead`
/// becomes `Dead`, and the second Resurrect is armed again.
pub const SPAWN_RECEIPT_VALIDITY_MILLIS: i64 = 45 * 1_000;

/// How old a Claude Code Card's newest hook event of any kind must be before the pane's own `✳`
/// idle title may end its `Busy` — Rule Tl's IDLE transform (`ADR-0030`, Q5), in milliseconds
/// (30 seconds).
///
/// A **reasoned correction window**, not a measured hook-latency bound: long enough not to race
/// an in-flight `Stop`, short against the 8 h [`STATE_SIGNAL_VALIDITY_MILLIS`] a Ctrl+C'd turn
/// used to read `Busy` for. The newest event is *selected* by greatest `DeliveryIndex` and *aged*
/// by its own stamp alone; a stamp from the future never satisfies it.
pub const TITLE_STALE_BUSY_MILLIS: i64 = 30_000;

/// Whether an observation stamped `at` is fresh at `now` within `window_millis`.
///
/// The single definition of freshness in the core, so no derivation site can invent its own.
/// Total over hostile stamps: the subtraction saturates rather than overflowing, an age beyond
/// the window is stale, and an age more negative than [`CLOCK_SKEW_TOLERANCE_MILLIS`] — a stamp
/// from the future — is *not* fresh, because a clock that is wrong in one direction is not
/// evidence of anything.
///
/// `window_millis` is expected to be non-negative; a negative window simply makes everything
/// stale, which is the honest reading of "no signal is old enough to trust".
#[must_use]
pub const fn is_fresh(now: Timestamp, at: Timestamp, window_millis: i64) -> bool {
    let age = now.saturating_millis_since(at);
    age >= -CLOCK_SKEW_TOLERANCE_MILLIS && age <= window_millis
}

/// What one folder resolved to in git terms — the core's mirror of the probe's answer.
///
/// Mirrors `agentlemancer_system::repo_probe::RepoInfo` and the two structural refusals its error
/// enum draws (`FolderGone`, `WorktreeLinkBroken`), because those are *answers about the folder*
/// that grouping and, later, Resurrect must be able to tell apart from "not a repository".
/// Exhaustive matching is the point: a new outcome must be weighed everywhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoOutcome {
    /// The folder is inside a git working tree.
    Repository {
        /// The **repository's** root — the main working tree, even for a linked worktree.
        /// Absolute and symlink-resolved by the probe, so one repository has one `CryptId`.
        root: PathBuf,
        /// The working tree the folder actually sits in — the **chamber identity**
        /// (`docs/adr/0019-chambers.md`, ruling R7). Equal to `root` for the main working
        /// tree, distinct for a linked worktree. Never persisted, never used for display —
        /// `worktree` carries the name a user recognizes.
        toplevel: PathBuf,
        /// Set iff the folder is a linked worktree: the Card is badged and still filed under
        /// `root`'s Crypt.
        worktree: Option<WorktreeBadge>,
    },
    /// The folder is not inside a working tree. A positive answer, not a degradation: the Crypt
    /// falls back to the folder itself.
    PlainFolder,
    /// The folder no longer exists — a deleted worktree, most often.
    ///
    /// Distinct from [`Self::PlainFolder`] on purpose: no repository root is known, so the Crypt
    /// falls back to the (gone) folder, and Resurrect must find the repository another way at
    /// action time (`PlanFacts::repo_root`). Recording it as "not a repository" would erase the
    /// difference between "never had one" and "we can no longer see it".
    FolderGone,
    /// The folder is a linked worktree whose `.git` pointer no longer resolves — its main
    /// working tree was moved or deleted.
    WorktreeLinkBroken {
        /// The gitdir the worktree's `.git` file still names, so the report can say what broke.
        gitdir: PathBuf,
    },
    /// The probe could not answer: `git` was unavailable, timed out, refused, or replied in a
    /// shape it does not recognize.
    ///
    /// "We could not look" is not "there is no repository" (the same distinction
    /// [`HarnessReach`] draws for a harness's store). Grouping falls
    /// back to the folder, and the shell surfaces the probe's own error.
    Unresolved {
        /// What the probe expected, in prose an agent can act on.
        expected: String,
        /// What it found instead.
        found: String,
    },
}

/// One folder's git resolution, as the shell's probe answered for it this tick.
///
/// The join contract is the probe's: `folder` is echoed **verbatim** and is the key `reconcile`
/// looks up a Card's folder by, while the root inside [`RepoOutcome::Repository`] is git's own
/// canonical spelling and becomes the `CryptId`. Rewriting either side would break the join or
/// split one repository into two Groups.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoResolution {
    /// The folder that was asked about, exactly as it was passed to the probe — the join key.
    pub folder: PathBuf,
    /// What the probe answered for it.
    pub outcome: RepoOutcome,
}

impl RepoResolution {
    /// The `worktree/branch` badge, or `None` when the folder is not a linked worktree.
    ///
    /// `None` for every failure outcome too: a badge asserts "this is a worktree of that
    /// repository", which is exactly the claim a failed probe cannot support.
    #[must_use]
    pub const fn badge(&self) -> Option<&WorktreeBadge> {
        match &self.outcome {
            RepoOutcome::Repository { worktree, .. } => worktree.as_ref(),
            RepoOutcome::PlainFolder
            | RepoOutcome::FolderGone
            | RepoOutcome::WorktreeLinkBroken { .. }
            | RepoOutcome::Unresolved { .. } => None,
        }
    }
}

/// Whether `outcome` answers, definitively, that a folder **exists** — `Some(true)`/`Some(false)`
/// only when this tick's repo resolution actually settled the question, `None` when it did not
/// (`ADR-0022`, D1/D2).
///
/// This is the W1 predicate: a Raised Card's own folder already gets a [`RepoOutcome`] every
/// tick, for Rule G's Crypt grouping, from the very same [`RepoResolution`] list [`reconcile`]
/// is handed — so a caller that wants to know whether a Raised Card's folder is *gone* never
/// needs a second probe. It reuses this tick's own answer verbatim.
///
/// **Tri-state on purpose, not a `bool`.** An earlier draft of this predicate returned `bool` and
/// its own wiring instructions inverted it (`exists: !folder_missing(outcome)`), which turned
/// [`RepoOutcome::Unresolved`] — "the probe could not answer" — into the **positive claim**
/// `exists: true`. That is exactly the lie D2 forbids: "an unprobed folder is not a missing one"
/// cuts both ways, and a probe that could not look is evidence for *neither* answer. The return
/// type now makes that mistake impossible to spell: there is no `bool` for a caller to negate.
///
/// - `Some(true)` — [`RepoOutcome::Repository`], [`RepoOutcome::PlainFolder`], and
///   [`RepoOutcome::WorktreeLinkBroken`] all mean the folder itself was reachable this tick (a
///   broken worktree link means the `.git` **pointer** target is gone, not the folder holding
///   it — the probe read that file, so the folder plainly exists).
/// - `Some(false)` — only [`RepoOutcome::FolderGone`].
/// - `None` — only [`RepoOutcome::Unresolved`]: the probe could not look, so nothing may be
///   claimed either way.
///
/// Callers: [`crate::finder::raised_folder_facts`] is the one caller, and only inserts an entry
/// for a folder when this returns `Some` — see that function's own doc for the composition seam
/// that feeds the Finder's existing `FolderFacts`/`Enrichment` machinery.
///
/// Implemented, not `todo!()` (R6/R9): `crate::finder::raised_folder_facts`
/// is wired into `crates/agentlemancer/src/run.rs`'s real tick loop, which that crate's own
/// pre-existing `#[cfg(test)]` suite (`run::tests::*`) exercises — a stub here would panic that
/// whole suite the moment the wiring reached it.
#[must_use]
pub fn repo_outcome_exists(outcome: &RepoOutcome) -> Option<bool> {
    match outcome {
        RepoOutcome::Repository { .. }
        | RepoOutcome::PlainFolder
        | RepoOutcome::WorktreeLinkBroken { .. } => Some(true),
        RepoOutcome::FolderGone => Some(false),
        RepoOutcome::Unresolved { .. } => None,
    }
}

/// Whether one of the two OS-facing ports could be read at all this tick.
///
/// The counterpart of [`HarnessReach`] for the `Mux` and `ProcessInspector` ports, and for the
/// same reason: an empty `panes` or `processes` vector must be able to mean "the mux reported no
/// panes" *or* "we could not look", and those are different claims (`core::ports` says so at both
/// port traits — a failed inspection "derives `Unknown`, never `Dead`"). Without this field a
/// `wezterm cli` timeout would silently read as "every agent exited".
///
/// Deliberately not per-tty or per-call: the only decision that depends on it is whether the
/// absence of liveness may be believed, and a partially inspected process table cannot support
/// that claim any more than a completely missing one can. `Unreadable` therefore means "this
/// tick's view is incomplete", for any reason and to any extent, and the shell records *why*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortReach {
    /// The port answered. The corresponding vector is a positive claim about the world: an empty
    /// one means there really was nothing there.
    Read,
    /// The port could not be read, wholly or partly — the binary was missing, the call timed out,
    /// one tty's listing failed, the output did not parse. The corresponding vector may be empty
    /// or incomplete, and nothing may be concluded from what is *not* in it.
    Unreadable {
        /// What the shell expected to be able to read, in prose an agent can act on.
        expected: String,
        /// What it found instead — typically the port error's own message.
        found: String,
    },
}

impl PortReach {
    /// Whether this tick's view through the port is complete enough to believe an absence.
    ///
    /// The single place that question is answered, so no derivation site can decide it its own
    /// way (Rule D consults it for both OS ports before ever concluding `Dead`).
    #[must_use]
    pub const fn is_read(&self) -> bool {
        match self {
            Self::Read => true,
            Self::Unreadable { .. } => false,
        }
    }
}

/// The per-tty liveness listing's reach, **keyed by the tty it was asked about** (`D6`).
///
/// One aggregate answer cannot serve Rule D. The per-tty listing runs once per unique tty of
/// every pane the mux reported, and a failure inspecting *one* of them says nothing at all about
/// the others: folding them into a single [`PortReach`] let an unrelated pane's failed `ps` hold
/// a Card out of `Dead` for as long as that pane existed (the arc-6 review's `R55-CORE-001`).
///
/// The failures are what is recorded, because they are the exception and they carry the only
/// prose worth keeping — what each tty failed with, verbatim. A tty this gather asked about and
/// did not record here **answered**. A tty it never asked about is not represented at all, and
/// cannot arise for a Card's own pane: the listing asks about every observed pane's tty, and a
/// Card's verified pane is by construction one of this tick's panes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum TtyProcessReach {
    /// Every tty this gather asked about answered — including the honest vacuous case of a
    /// gather that had no pane to learn a tty from, which says nothing about anything.
    #[default]
    EveryTtyAnswered,
    /// The ttys this gather asked about and could not read, each with what it failed with
    /// verbatim. Never empty: an empty map is [`Self::EveryTtyAnswered`], which is the same fact
    /// said once rather than in two ways.
    SomeTtysUnreadable(BTreeMap<TtyName, String>),
}

impl TtyProcessReach {
    /// The reach for a gather whose per-tty listing failed on exactly `failures`.
    ///
    /// An empty map is [`Self::EveryTtyAnswered`], so the two variants cannot both describe the
    /// same tick.
    #[must_use]
    pub fn from_failures(failures: BTreeMap<TtyName, String>) -> Self {
        if failures.is_empty() {
            Self::EveryTtyAnswered
        } else {
            Self::SomeTtysUnreadable(failures)
        }
    }

    /// Whether the per-tty listing answered for `tty` this gather.
    ///
    /// A failure on some *other* tty is not an answer about this one, and does not appear here.
    #[must_use]
    pub fn answered(&self, tty: &TtyName) -> bool {
        match self {
            Self::EveryTtyAnswered => true,
            Self::SomeTtysUnreadable(failures) => !failures.contains_key(tty),
        }
    }

    /// Whether every tty this gather asked about answered.
    #[must_use]
    pub const fn every_tty_answered(&self) -> bool {
        match self {
            Self::EveryTtyAnswered => true,
            Self::SomeTtysUnreadable(_) => false,
        }
    }

    /// The ttys this gather could not read, in tty order, each with its failure verbatim.
    #[must_use]
    pub fn unreadable(&self) -> Vec<(TtyName, String)> {
        match self {
            Self::EveryTtyAnswered => Vec::new(),
            Self::SomeTtysUnreadable(failures) => failures
                .iter()
                .map(|(tty, found)| (tty.clone(), found.clone()))
                .collect(),
        }
    }
}

/// How a completed agentlemancer action reached a Card's pane (Q7 seq 4) — recorded by the shell for
/// every action that touched a pane, and every click that read a Card's row, so that which of them
/// is *attendance* is decided here, in the core, and pinned by a test, rather than by which
/// actions a shell happened to forward.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Reach {
    /// A completed **Jump**: the operator was taken to the pane. Attendance.
    Jump,
    /// A **read**: the operator clicked one of the Card's rows in agentlemancer (`ADR-0041`).
    /// Attendance — the mailbox's "opened", the one look agentlemancer can witness without a pane.
    Read,
    /// A completed **Call**: the pane was moved to the necromancer. Never attendance.
    Call,
    /// A **Cast** arrival into a Portal or a pointed-at pane. Never attendance.
    PortalArrival,
    /// A **Banish**: the pane was sent to the Shadowrealm. Never attendance.
    Banish,
    /// An arming click: the Card was **Armed**, its pane untouched. Never attendance on its own;
    /// the click that armed it is also a [`Self::Read`].
    Arm,
}

impl Reach {
    /// Whether this completed action is **attendance** — the operator having looked at that Card
    /// — and so may clear a `Done` (Q7 seq 4, `ADR-0029`, `ADR-0041`). A completed **Jump** and a
    /// **read** are: one took the operator to the pane, the other is their click on the Card's
    /// row. A Call moves the pane, a Portal arrival lands an agent in it, a Banish sends it away
    /// and an arming points at its Card, and not one of them says anybody looked.
    ///
    /// Exhaustive, no `_` arm: a new action must decide for itself whether it is a look.
    #[must_use]
    pub const fn is_attendance(self) -> bool {
        match self {
            Self::Jump | Self::Read => true,
            Self::Call | Self::PortalArrival | Self::Banish | Self::Arm => false,
        }
    }
}

/// One completed action and the Card whose pane it reached ([`TickSnapshot::attended`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Reached {
    /// The Card the action reached.
    pub card: CardId,
    /// What the action was; only [`Reach::Jump`] and [`Reach::Read`] are attendance.
    pub by: Reach,
}

/// Everything one tick observed, bundled by the shell.
///
/// Wide by design: the interface complexity of five signal families is concentrated into the one
/// seam a core implementer learns, rather than spread over five parameters that could be crossed.
/// The shell fills it by crossing every port and makes **zero decisions** while doing so.
///
/// Every vector is consumed as a set (see the module documentation): order is irrelevant and
/// duplicates are absorbed, so a shell that gathers in a different order, or delivers the same
/// observation twice, cannot change what the sidebar says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickSnapshot {
    /// This tick's number. Every `VerifiedPane` minted from this snapshot carries it.
    pub tick: TickId,
    /// The wall clock as the shell stamped it when the pass began. All freshness arithmetic uses
    /// this and nothing else — the core never reads a clock.
    pub now: Timestamp,
    /// Every pane the mux reported, one entry per pane.
    pub panes: Vec<PaneObservation>,
    /// Whether the mux could be read at all this tick. `Unreadable` makes an empty or short
    /// `panes` uninformative: no Card may be declared `Dead` on the strength of it.
    pub panes_reach: PortReach,
    /// Every process observed on the ttys that were inspected. Absence of a pid here is what
    /// makes a named pid stop counting as liveness — but only when `processes_reach` says the
    /// view is complete.
    pub processes: Vec<ProcessObservation>,
    /// Whether the process table could be read at all this tick, wholly and for every tty asked
    /// about. `Unreadable` means a missing pid proves nothing.
    pub processes_reach: PortReach,
    /// The per-tty liveness listing's reach, keyed by tty. Kept apart from `processes_reach` so
    /// a reused or failed tty-less discovery attempt cannot make a freshly inspected pane
    /// inherit discovery's cadence — and keyed, so one pane's failed `ps` answers only for that
    /// pane (`R55-CORE-001`).
    pub tty_processes_reach: TtyProcessReach,
    /// Freshness of the tty-less subset of `processes`; reused absence cannot prove death.
    pub ttyless_processes_reach: crate::tick_schedule::SampleReach,
    /// One entry per `HarnessAdapter` the shell asked. A harness *missing* from this vector
    /// was not asked, and its Cards may not be declared `Dead` on the strength of that.
    /// `programs` is the kept field name; the concept is the **Harness** (CONTEXT.md).
    pub programs: Vec<HarnessObservation>,
    /// Git resolutions for the folders this tick cares about, keyed by the verbatim folder. A
    /// folder with no entry simply groups by itself.
    pub repos: Vec<RepoResolution>,
    /// Every spawn agentlemancer itself performed and still remembers — the shell's in-memory receipts
    /// (`ADR-0007`), pruned by the shell as they expire and handed in whole.
    ///
    /// Read by Rule D and nowhere else: a Card with no live-process evidence, every surface
    /// readable, and a **fresh** receipt here is
    /// [`Unknown`](crate::domain::CardState::Unknown) with
    /// [`StateReason::JustSpawned`](crate::domain::StateReason) rather than `Dead`.
    /// It grants no liveness, mints no pane, and supports no state above `Unknown`: a receipt says
    /// agentlemancer started something, which is strictly less than the world saying it is running.
    ///
    /// Consumed as a set like every other vector here: duplicates are absorbed and order is
    /// irrelevant — only the freshest receipt for a Card can change an answer, and every receipt
    /// for the same Card answers the same question.
    pub spawns: Vec<SpawnReceipt>,
    /// The user's home directory, resolved **once** by the shell at construction
    /// (`paths::home().ok()`) and carried in unchanged on every tick — never a per-tick
    /// environment read (Time and the world outside are data). `None` when it could not be
    /// resolved, which simply means no folder is ever read as `~`; nothing is guessed in its
    /// place.
    ///
    /// The only input to `crypt_title`'s `~` case (contract ruling, CONTEXT.md "Crypt").
    pub home: Option<PathBuf>,
    /// Who continues whom, across every harness the shell asked this tick — the shell's own
    /// [`lineage::resolve`](crate::lineage::resolve) over the
    /// [`HarnessObservation::lineage`](crate::ports::HarnessObservation::lineage) facts, handed
    /// in whole (`ADR-0012`).
    ///
    /// Resolved outside `reconcile` for the same reason repos are: it is a fold over one input
    /// family that several rules then read, and computing it twice would let two answers disagree.
    /// `Default` — nothing continues anything — is the honest value for a tick that asked no
    /// harness with a lineage, and it produces exactly today's Cards.
    ///
    /// Read by Rule Ln and nothing else. It grants no liveness, mints no pane, and can never
    /// change a Card's `state`: it decides only which Cards fold behind which, and which wear the
    /// `superseded` badge.
    pub lineage: LineageResolution,
    /// The panes whose **screen text** this tick read, one entry per successful read (`ADR-0013`).
    ///
    /// Read by **Rule Tl** and nothing else, and Rule Tl's whole licence is the three doors its
    /// module doc names: a WORKING pick is one corroborating `Busy` claim, a BLOCKED pick lifts
    /// an eligible `Unknown` to `Waiting`, and an IDLE pick ends exactly one stale reported
    /// `Busy`. A screen grants no liveness, mints no pane, contradicts no report, and its absence
    /// proves nothing at all — a Card with no entry here, or with one that matches nothing, reads
    /// exactly as it would have if this field did not exist.
    ///
    /// **Empty is the ordinary case and costs nothing.** The shell fills it only for panes its own
    /// cost bound selected ([`screen::plan_probes`](crate::screen::plan_probes)), which is why
    /// this is the one snapshot field that cannot be gathered in the same breath as the others:
    /// deciding *which* panes are worth a process spawn needs this tick's derived truth, so the
    /// shell reconciles once without screens, probes, and reconciles again with them (`ADR-0013`
    /// states why that second pure pass is cheaper than the alternative).
    ///
    /// Consumed as a set like every other vector here: order is irrelevant, and two readings of
    /// one pane answer the same question.
    pub screens: Vec<ScreenObservation>,
    /// What `wezterm cli list-clients` said about focus this tick (`ADR-0029`, Q6). Only
    /// [`FocusReading::Known`] is a focus claim. `reconcile` does not read it since `ADR-0041`
    /// (a focused pane no longer clears a `Done`); the shell reads it off the installed snapshot
    /// for the go-to ranking. Never defaulted to "focused".
    pub focus: FocusReading,
    /// Every **completed** agentlemancer action that reached a Card's pane since the last tick, and
    /// every click that read a Card's row, each named by what it was (Q7 seq 4, `ADR-0041`). The
    /// shell records them all as plain fact and decides nothing; Rule Dn counts only a
    /// [`Reach::Jump`] and a [`Reach::Read`] as attendance — a Call, a Portal arrival, a Banish
    /// or an arming moves or points at a pane without the operator having looked at it, so it
    /// clears no Done. Consumed as a set.
    /// [`Reach::is_attendance`] is the one predicate that decides which of them the core counts.
    pub attended: Vec<Reached>,
    /// The process-local **delivery watermark** (Q8 seq 3): each Session's greatest
    /// `DeliveryIndex` at the end of the shell's initial backfill, captured once and fed back
    /// unchanged every tick; never persisted. For a Card with **no** seen mark, a turn-end edge at
    /// or below its watermark reads seen and a later one unseen. `None` (not captured) reads every
    /// unmarked edge seen.
    pub delivery_watermark: Option<BTreeMap<CardId, DeliveryIndex>>,
    /// What the gather observed about each known git project (`ADR-0031`, `ADR-0032`): its
    /// listing, its per-path observations, its base and its branches. Read by Rule G and nothing
    /// else. A repository with no entry here is still a project when a Card or an add names it;
    /// its listing then reads [`ListingState::NotAsked`], never "no worktrees".
    ///
    /// Consumed as a set keyed by root, each listing in canonical order: a duplicate is absorbed,
    /// and two observations of one root that still disagree support no claim (the root stays
    /// known and reads as not observed this tick).
    pub crypts: Vec<CryptObservation>,
    /// The folder presence of every drawn plain-folder row (a folder, `~`), read by the gather
    /// for drawn rows only (`ADR-0031`): what lets
    /// [`crate::plan`] open a new tab at a plain folder. A row missing here reads `NotAsked`.
    pub plain_folders: std::collections::BTreeMap<
        crate::domain::ChamberId,
        crate::git_facts::GitAnswer<crate::git_facts::FolderPresence>,
    >,
}

/// The renderable truth for one tick.
///
/// Rebuilt from scratch every tick — nothing here is remembered, which is why a Card cannot
/// silently keep a state whose evidence has expired.
///
/// Invariants:
/// - `crypts` is in `ADR-0031`'s order: git projects, plain folders, `~`, `(no folder)`, each
///   kind by title case-insensitively, then by path. Nothing reads a persisted position.
/// - Every `Card` appears in exactly one `Crypt` and exactly one of its `Chamber`s, and every
///   `CardId` in a `Crypt` has a `Card`.
/// - `cards` is in render order: Crypt by Crypt, Chamber by Chamber, then by displayed title.
/// - No buried Card appears anywhere.
/// - Every `VerifiedPane` carries `tick` and names a pane present in that tick's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    /// The tick this truth was derived from — the same value every `VerifiedPane` here carries.
    pub tick: TickId,
    /// The projects (Crypts) to render.
    pub crypts: Vec<Crypt>,
    /// Every Card, in render order.
    pub cards: Vec<Card>,
    /// Every persisted hidden project, drawn or not, for the Finder (`ADR-0031`).
    pub hidden_crypts: Vec<HiddenCrypt>,
}

impl Derived {
    /// Each Card's **linked** worktree: the Cards of every drawn Chamber with affirmative evidence
    /// that it is a linked working tree. Never the repository's main checkout, a bare entry, a row
    /// whose listing disputes whether it is bare, or a plain folder: the main checkout is never
    /// offered for removal (`ADR-0031` "What this record does not change"), and unresolved
    /// evidence never becomes eligibility.
    #[must_use]
    pub fn linked_chamber_of(&self) -> BTreeMap<CardId, ChamberId> {
        self.crypts
            .iter()
            .filter(|crypt| matches!(crypt.kind, CryptKind::Repository { .. }))
            .flat_map(|crypt| crypt.chambers.iter())
            .filter(|chamber| !chamber.main && chamber.tree == TreeKind::Working)
            .flat_map(|chamber| {
                chamber
                    .cards
                    .iter()
                    .map(|card| (card.clone(), chamber.id.clone()))
            })
            .collect()
    }
}

/// What one `reconcile` produced: the user's tracking data, whether it moved, and the tick's
/// truth.
///
/// `reconcile` never writes anything; the shell persists `tracking` **iff** `changed`, which is
/// what keeps a steady world from rewriting `state.json` every second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reconciled {
    /// Tracking data after auto-Raise, Crypt and card-order appends, and the first-start
    /// classification (`ADR-0008`). Never loses a user choice: nothing is un-Raised except by
    /// the first-start pass on a store that never recorded one, no alias or order entry is
    /// forgotten for a Card that is merely absent this tick, and a `Standing` per id (M1) means
    /// there is no separate tracked/buried repair step left to describe here — recording one
    /// `Standing` already replaces whatever the id's was.
    pub tracking: TrackingState,
    /// Whether `tracking` differs from the value handed in — the save condition, and nothing
    /// else. Exact, not conservative: an unchanged world reports `false`.
    pub changed: bool,
    /// This tick's renderable truth.
    pub derived: Derived,
    /// What Rule Tr read for every Claude Code Card this tick, and whether it applied
    /// (`ADR-0040`) — the facts `gentle doctor --explain` prints beside the Card. A diagnosis, never
    /// an input: nothing derives a state from it.
    pub refusals: BTreeMap<CardId, RefusalReading>,
    /// Every candidate Session not in this tick's Cards and not observed Dead, in `CardId`
    /// order (`ADR-0043`): the removal's L21 gate reads it, nothing draws it, nothing persists it.
    /// On a healthy tick it holds only the running ones; on a blind tick (the CLI outside
    /// `WezTerm`) every un-Carded candidate Rule D could not call Dead.
    pub uncarded_agents: Vec<crate::domain::UncardedAgent>,
    /// Rule L1's confirmed pids of every candidate Session whose folder this tick is empty or relative, whose
    /// Harness's working folder was measured to be its launch folder
    /// ([`crate::worktree_remove::working_folder_measured`]), and whose linked process this tick's attribution names
    /// as that Harness (`ADR-0043`'s 2026-11-16 amendment). A Session with no such pid has no entry. The removal
    /// reads their working folders at its decision; nothing draws, persists or otherwise reads it.
    pub working_folder_pids: BTreeMap<CardId, Vec<Pid>>,
}

impl Reconciled {
    /// Folds a second reconcile pass, over the same tick, into this one — `crate`'s own
    /// `corroborate_screens` is the only caller, and this is the one place two `Reconciled`
    /// values become one.
    ///
    /// `second`'s `tracking` and `derived` win outright: `second` ran on `self`'s own `tracking`
    /// plus one more field (`ADR-0013`'s screen corroboration), so it is strictly the newer
    /// answer, not an alternative one. `changed` is **or**ed rather than replaced, and that is
    /// the one fact this method exists to hold structurally rather than in a caller's comment:
    /// `reconcile` reaches its tracking fixpoint in one pass (its own property test), so a second
    /// pass over already-fixed-point tracking reports `changed: false` for work the *first* pass
    /// did — taking `second.changed` alone would silently drop a save.
    #[must_use]
    pub fn merge(self, second: Self) -> Self {
        Self {
            tracking: second.tracking,
            changed: self.changed || second.changed,
            derived: second.derived,
            refusals: second.refusals,
            uncarded_agents: second.uncarded_agents,
            working_folder_pids: second.working_folder_pids,
        }
    }
}

// ---- Rule V's supporting index: this tick's panes, contradiction-resolved --------------------

/// A pane's location facts as this tick's canonical, contradiction-free view.
///
/// Built once per tick by [`pane_facts_index`] and looked up by [`PaneId`] everywhere Rule V or
/// Rule L2 needs to know what a pane's `cwd` or `tty` actually was this tick.
#[derive(Debug, PartialEq, Eq)]
struct PaneFacts {
    cwd: Option<PathBuf>,
    tty: Option<TtyName>,
}

/// Collapses this tick's pane observations into one fact set per [`PaneId`].
///
/// `None` for a pane id whose observations disagree on `cwd` or `tty` — the module doc's
/// contradiction rule ("one `PaneId`, two `cwd`s ... is contradictory, and a contradictory
/// identity supports no claim"). Duplicate, agreeing observations of one pane (permutation,
/// re-delivery) collapse to the same single fact set.
fn pane_facts_index(panes: &[PaneObservation]) -> BTreeMap<PaneId, Option<PaneFacts>> {
    let mut result: BTreeMap<PaneId, Option<PaneFacts>> = BTreeMap::new();
    for pane in panes {
        let facts = PaneFacts {
            cwd: pane.cwd.clone(),
            tty: pane.tty.clone(),
        };
        match result.entry(pane.pane) {
            Entry::Vacant(entry) => {
                entry.insert(Some(facts));
            }
            Entry::Occupied(mut entry) => {
                if entry.get().as_ref() != Some(&facts) {
                    entry.insert(None);
                }
            }
        }
    }
    result
}

/// Collapses this tick's repo resolutions into one outcome per folder.
///
/// `None` where two resolutions for the same folder disagree — the same contradiction rule as
/// [`pane_facts_index`], applied to `RepoResolution::folder` instead of `PaneId`.
fn repo_outcome_index(repos: &[RepoResolution]) -> BTreeMap<PathBuf, Option<RepoOutcome>> {
    let mut result: BTreeMap<PathBuf, Option<RepoOutcome>> = BTreeMap::new();
    for resolution in repos {
        match result.entry(resolution.folder.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Some(resolution.outcome.clone()));
            }
            Entry::Occupied(mut entry) => {
                if entry.get().as_ref() != Some(&resolution.outcome) {
                    entry.insert(None);
                }
            }
        }
    }
    result
}

/// The worktree badge a folder's resolution carries (search and display data only, never an
/// identity), or `None` for every outcome that is not a linked worktree and for a folder two
/// resolutions disagreed about.
fn worktree_badge(
    canonical_repos: &BTreeMap<PathBuf, Option<RepoOutcome>>,
    folder: &Path,
) -> Option<WorktreeBadge> {
    match canonical_repos.get(folder).and_then(Option::as_ref) {
        Some(RepoOutcome::Repository { worktree, .. }) => worktree.clone(),
        Some(
            RepoOutcome::PlainFolder
            | RepoOutcome::FolderGone
            | RepoOutcome::WorktreeLinkBroken { .. }
            | RepoOutcome::Unresolved { .. },
        )
        | None => None,
    }
}

/// A Session's folder: the one every listing agrees on, else its hook fold's cwd, else the empty
/// path (`(no folder)`).
fn session_folder(snapshot: &TickSnapshot, events: &FoldedEvents, id: &CardId) -> PathBuf {
    distinct_listing_value(&snapshot.programs, id, |listing| listing.folder.clone())
        .or_else(|| events.session(id).map(|folded| folded.cwd().to_path_buf()))
        .unwrap_or_default()
}

/// The Crypt's display title (contract ruling, CONTEXT.md "Crypt"): `~` for the home directory,
/// `(no folder)` for a Crypt whose defining folder is empty — a Session whose folder was never
/// recorded, ADR-0008's ghost shape — and otherwise the folder's own name, or the whole path when
/// it has none (e.g. `/`). Never an empty string: a header with nothing on it names nothing.
///
/// `home` is [`TickSnapshot::home`], resolved once by the shell and compared verbatim — no
/// normalization here, because the shell already resolved it through the one path the rest of
/// this crate treats as canonical.
/// The Crypt title one folder names.
///
/// **A total function of a path** — the home folder reads `~`, an empty path reads `(no folder)`,
/// and everything else reads its own last component (falling back to the whole path when it has
/// none). Nothing is probed and nothing is remembered, which is exactly why `ADR-0016` could make
/// the Finder's `crypt:` facet **Catalog-wide**: every Session in the Catalog has a folder, so
/// every Session has a Crypt title, whether or not it has a Card.
///
/// `home` is data, like every other fact this crate reads — the shell resolves `$HOME` once and
/// hands it in. `None` means "we could not determine one", and the `~` case simply does not apply.
#[must_use]
pub fn crypt_title(root: &Path, home: Option<&Path>) -> String {
    if root.as_os_str().is_empty() {
        return "(no folder)".to_owned();
    }
    if home == Some(root) {
        return "~".to_owned();
    }
    root.file_name().map_or_else(
        || root.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

// ---- Signals, gathered across every `HarnessObservation` for one Card's harness --------------

/// The one value every `SessionListing` for this Card agrees on, across every
/// `HarnessObservation` for its harness.
///
/// `None` when no listing names this Card, and when two disagree — the module doc's
/// contradiction rule applied to "one Session, two folders" (or two titles): a contradictory
/// identity supports no claim, so this reads as an honest absence rather than a guess between
/// them.
fn distinct_listing_value<T, F>(
    programs: &[HarnessObservation],
    id: &CardId,
    extract: F,
) -> Option<T>
where
    T: PartialEq,
    F: Fn(&SessionListing) -> T,
{
    let mut found: Option<T> = None;
    for obs in programs {
        if obs.harness != id.harness {
            continue;
        }
        for listing in &obs.sessions {
            if listing.id != *id {
                continue;
            }
            let value = extract(listing);
            match &found {
                None => found = Some(value),
                Some(existing) if *existing == value => {}
                Some(_) => return None,
            }
        }
    }
    found
}

/// Where one piece of evidence about a Card came from, for Rule S's independence test.
///
/// Independence is counted over *sources*, not signals (`core::ports` promises exactly this of
/// [`SignalSource`](crate::ports::SignalSource)): reading one file twice is one signal, and the
/// process table is its own party. Ordered so a set of them iterates deterministically; the order
/// means nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EvidenceSource {
    /// The hook fold — one source however many events it absorbed.
    Hooks,
    /// One of the harness's corroborating sources.
    Signal(SignalSource),
    /// This tick's process table: the OS itself, independent of whoever named the pid.
    ProcessTable,
    /// The `WezTerm` pane's own title, read for omp only (ARC 13, ADR-0028). A corroborating
    /// source: it may decide a state when nothing was reported, and may never contradict a
    /// report into [`CardState::Unknown`]. It carries no claim of its own until the Card's
    /// identity is proven by the fd channel (`pane_title_signal`'s doc, Rule S's identity
    /// gate).
    PaneTitle,
    /// This tick's **pane-surface** pick (`ADR-0030`, Rule Tl): what the rule engine read off this
    /// Card's own pane — its title and, when this tick read it, its screen. Corroborating, like
    /// the omp title above, and by the same argument: another program's pixels are not that
    /// program's own statement about a transition. Only ever a `Busy` claim (a WORKING pick);
    /// Rule Tl's IDLE and BLOCKED picks act as post-resolution transforms and never enter here, and
    /// an UNKNOWN pick acts nowhere.
    PaneSurface,
}

/// Where a [`PidLink`] got its pid from: a harness's own claiming signal, or the process's own
/// `argv` (`ADR-0002`'s 2026-08-09 addendum, "a process's own argv is a sixth signal").
///
/// Kept apart from [`SignalSource`] rather than folded into it: `SignalSource` names a claim a
/// harness's store made *about* a pid, while `Argv` names an observation the process table made
/// about *itself*, in the same pass that proved the process runs — it has no `SignalSource` to be,
/// and no staleness `fresh` could ever measure (see [`PidLink::fresh`]'s own doc for why the argv
/// leg sets it unconditionally).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PidLinkOrigin {
    /// A harness's own store named this pid through `source`, and this tick's process table
    /// confirmed it is running.
    Named(SignalSource),
    /// This tick's process table read the pid's own `argv` and recognized this Card's Session in
    /// it — the process names itself; there is nothing else to confirm. For omp this is also
    /// where the per-terminal breadcrumb hint lands (`ProcessObservation::names_session`, Arc 13
    /// ruling Q14): same field, same standing, same open-file override.
    Argv,
}

/// One pid the Card's harness named — or that named itself, through `argv` — that this tick's
/// process table confirms is running, with where that naming came from and whether it is fresh
/// enough to aim an action at.
///
/// Rule L1's evidence and Rule V's C-tty pool in one value: liveness ignores `fresh`, minting does
/// not (see [`PANE_LINK_VALIDITY_MILLIS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PidLink {
    pid: Pid,
    origin: PidLinkOrigin,
    /// Whether the naming signal is fresh enough to mint a pane link from (Rule V).
    ///
    /// An `argv` link is `true` unconditionally: unlike a harness store's stamped claim, it has no
    /// age to be stale — the process table that named it is *this tick's own reading*, taken in
    /// the same pass that proved the process is running right now.
    fresh: bool,
}
/// Builds a map from [`Pid`] to the distinct set of [`SignalSource::OmpFd`] session ids that
/// claim that pid this tick. Used by [`confirmed_pid_links`] and [`contested_panes`] to apply the
/// ownership-override and ambiguity rules, and by `pane_identity` so `gentle raise` and the doctor
/// name a pane by the same rule (Arc 13 QA-OMP-RAISE-FD-IDENTITY).
///
/// The map is empty when no [`SignalSource::OmpFd`] signals exist at all.
pub(crate) fn omp_fd_owners(
    harness: HarnessKind,
    programs: &[HarnessObservation],
) -> BTreeMap<Pid, BTreeSet<SessionId>> {
    let mut owners: BTreeMap<Pid, BTreeSet<SessionId>> = BTreeMap::new();
    for obs in programs {
        if obs.harness != harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.source != SignalSource::OmpFd {
                continue;
            }
            if let Evidence::Process { pid } = &signal.evidence {
                owners
                    .entry(*pid)
                    .or_default()
                    .insert(signal.session.clone());
            }
        }
    }
    owners
}

/// Whether a hook-claimed pane on `tty` should be arbitrated against this Session's
/// [`SignalSource::OmpFd`] ownership: true when at least one process on that tty has a pid
/// whose **unique** `OmpFd` owner is a *different* Session — the fd channel proves that process
/// belongs to that other Session, so the hook claim is a stale argv-level hint, not this
/// Session's own process.
///
/// Ambiguous pids (two or more distinct `OmpFd` owners) decide nothing and contribute `false`.
fn omp_hook_fd_arbitrated(
    tty: &TtyName,
    id: &CardId,
    processes: &[ProcessObservation],
    programs: &[HarnessObservation],
) -> bool {
    if id.harness != HarnessKind::Omp {
        return false;
    }
    let fd_owners = omp_fd_owners(id.harness, programs);
    processes.iter().any(|process| {
        process.tty.as_ref().is_some_and(|t| t == tty)
            && fd_owners
                .get(&process.pid)
                .is_some_and(|owners| owners.len() == 1 && !owners.contains(&id.session))
    })
}

/// Whether `process`'s argv claim on `id` (its `names_session`) is a STALE hint the fd channel
/// has overridden: the pid's [`SignalSource::OmpFd`] owner is unique and is a different Session
/// (ADR-0028's override rule). The one definition both consumers of argv claims use —
/// [`confirmed_pid_links`] (liveness, pane, agent) and [`contested_panes`] (Rule C) — so a
/// stale hint can never be dropped by one and counted by the other (Arc 13
/// QA-OMP-CONTESTED-STALE-ARGV). `fd_owners` is empty for every harness but omp, so for
/// Claude Code and opencode this is always `false`.
fn argv_claim_overridden(
    fd_owners: &BTreeMap<Pid, BTreeSet<SessionId>>,
    process: &ProcessObservation,
    id: &CardId,
) -> bool {
    fd_owners
        .get(&process.pid)
        .is_some_and(|owners| owners.len() == 1 && !owners.contains(&id.session))
}

/// Every confirmed pid link for this Card (Rule L1's two legs): a harness's own claiming signal
/// (first leg), and every process whose `argv` names this Card's Session (second leg, `ADR-0002`'s
/// 2026-08-09 addendum).
///
/// The age of the signal that named the pid does not gate liveness (Rule L): only whether the pid
///
/// `OmpFd` ownership rules (ADR-0028):
/// - **Override**: when a pid has exactly one distinct [`SignalSource::OmpFd`] session, that
///   session is the pid's current owner. Any `names_session` (argv hint) pointing to a
///   *different* session on the same pid is suppressed — the stale argv no longer attributes
///   that pid.
/// - **Ambiguity**: when a pid has two or more distinct [`SignalSource::OmpFd`] sessions, no
///   `OmpFd` claim is made for any session on that pid; the fd channel contributes nothing.
fn confirmed_pid_links(
    now: Timestamp,
    programs: &[HarnessObservation],
    id: &CardId,
    processes: &[ProcessObservation],
) -> BTreeSet<PidLink> {
    let mut confirmed = BTreeSet::new();

    // Build the per-pid OmpFd ownership map so we can apply override/ambiguity rules.
    let fd_owners = omp_fd_owners(id.harness, programs);

    for obs in programs {
        if obs.harness != id.harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.session != id.session {
                continue;
            }
            match signal.evidence {
                Evidence::Process { pid } => {
                    // OmpFd ambiguity: if this pid has two or more distinct OmpFd sessions,
                    // no fd claim is made for any of them.
                    let ambiguous = matches!(signal.source, SignalSource::OmpFd)
                        && fd_owners.get(&pid).is_some_and(|owners| owners.len() > 1);
                    if !ambiguous && processes.iter().any(|process| process.pid == pid) {
                        confirmed.insert(PidLink {
                            pid,
                            origin: PidLinkOrigin::Named(signal.source),
                            fresh: signal
                                .observed_at
                                .is_some_and(|at| is_fresh(now, at, PANE_LINK_VALIDITY_MILLIS)),
                        });
                    }
                }
                Evidence::Activity(_)
                | Evidence::Touched
                | Evidence::RefusalEndedTurn
                | Evidence::IdleSince { .. } => {}
            }
        }
    }

    // Argv leg: a process whose `names_session` matches this Card.
    // OmpFd override: if the process's pid has a unique OmpFd owner that is a *different*
    // session, the stale argv hint is suppressed — the pid belongs to that other session now.
    for process in processes {
        if process.names_session.as_ref() != Some(id) {
            continue;
        }
        if !argv_claim_overridden(&fd_owners, process, id) {
            confirmed.insert(PidLink {
                pid: process.pid,
                origin: PidLinkOrigin::Argv,
                fresh: true,
            });
        }
    }
    confirmed
}

/// Whether any `HarnessObservation` blinds this Card's harness store this tick (Rule D).
fn is_unreadable(reach: &HarnessReach) -> bool {
    match reach {
        HarnessReach::Unreadable { .. } => true,
        HarnessReach::Read | HarnessReach::Absent { .. } => false,
    }
}

/// Whether this Card's missing process was answered by a fresh, applicable process scope.
///
/// Two scopes can show a process, and they run on different clocks: the **per-tty** listing, once
/// per unique tty of every pane the mux reported, on **every** gather (D6), and the **tty-less**
/// listing, on discovery's cadence (D5). Which scope applies is a fact about the Card, not about
/// the tick, so this asks the Card first.
///
/// - A Card with a **verified hook pane whose tty is known** would have its process on *that*
///   tty. That tty's own answer settles it — a failure inspecting some *other* pane's tty says
///   nothing about this Card and must not hold it out of `Dead` (arc-6 review, `R55-CORE-001`),
///   and discovery's cadence does not apply to it at all.
/// - A Card with **no such pane** could have its process in any pane, so it needs the per-tty
///   scope to have looked at panes at all and to have answered for every one of them. A `Fresh`
///   tty-less sample answers it outright, through the whole-table reach, exactly as before this
///   arc. A `Reused` one does not add an answer, and does not take one away: the per-tty scope
///   still freshly excludes every *paned* process this tick, and the only thing left unproven —
///   a **detached** process born inside the reuse window — is precisely the lag D5 declares
///   acceptable ("a detached Session's death or birth is observed when the first gather that
///   sampled it afresh is accepted"). What a reused sample may never do is answer where it is
///   the *only* evidence there is, which is why looking at no tty at all settles nothing.
fn process_absence_is_fresh_for(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> bool {
    if !snapshot.panes_reach.is_read() {
        // The ttys worth inspecting are learned from the panes: without them nothing was
        // inspected, and "nothing was inspected" must never read as "nothing is running".
        // Rule D's own caller already refuses this tick with the mux's name on it, which is the
        // better reason to show; this says the same thing where the question is asked, so the
        // predicate is true of any snapshot rather than only of the one call site's.
        return false;
    }
    if let Some((_, facts)) = hook_pane(snapshot.now, events, canonical_panes, id)
        && let Some(tty) = facts.tty.as_ref()
    {
        return snapshot.tty_processes_reach.answered(tty);
    }
    if snapshot.ttyless_processes_reach == crate::tick_schedule::SampleReach::Fresh {
        return snapshot.processes_reach.is_read();
    }
    snapshot.tty_processes_reach.every_tty_answered()
        && snapshot.panes.iter().any(|pane| pane.tty.is_some())
}

/// Rule D for a Card with no live-process evidence: `Dead` only when every surface that could
/// have shown liveness was readable — the harness's own store, the mux, and the process table.
/// `Unknown` if any of them was not, because absence of evidence is not evidence.
///
/// The [`StateReason`] beside the state names *which* surface blinded us, in the order Rule D
/// consults them (the harness's own store first, since a Card whose harness could not be read has
/// nothing else worth reporting), so `Unknown` here is never mistaken for `Unknown` from a Card
/// that is alive and quiet.
fn state_without_liveness(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> (CardState, StateReason) {
    let mut asked = false;
    let mut unreadable = false;
    for obs in &snapshot.programs {
        if obs.harness == id.harness {
            asked = true;
            unreadable = unreadable || is_unreadable(&obs.reach);
        }
    }
    if !asked {
        // Never asked is not the same claim as could not be read: one is a fact about agentlemancer's
        // own wiring, the other about the user's machine (ADR-0006's follow-up).
        return (CardState::Unknown, StateReason::HarnessNotObserved);
    }
    if unreadable {
        return (
            CardState::Unknown,
            StateReason::ReachDegraded {
                surface: DegradedSurface::HarnessStore,
            },
        );
    }
    if !snapshot.panes_reach.is_read() {
        return (
            CardState::Unknown,
            StateReason::ReachDegraded {
                surface: DegradedSurface::Mux,
            },
        );
    }
    if !process_absence_is_fresh_for(snapshot, events, canonical_panes, id) {
        return (
            CardState::Unknown,
            StateReason::ReachDegraded {
                surface: DegradedSurface::ProcessTable,
            },
        );
    }
    // Rule D's receipt clause (`ADR-0007`): every surface was readable, so a Card with no
    // live-process evidence would ordinarily be `Dead` — unless agentlemancer itself started a pane
    // for this Session moments ago and the process table simply has not been crossed since.
    // Checked last, deliberately: a degraded surface is the more actionable explanation for the
    // same `Unknown` and must win over a receipt whenever both apply.
    if let Some(receipt) = snapshot
        .spawns
        .iter()
        .filter(|receipt| &receipt.card == id && receipt.is_fresh(snapshot.now))
        .max_by_key(|receipt| receipt.at)
    {
        return (
            CardState::Unknown,
            StateReason::JustSpawned {
                millis: receipt.age_millis(snapshot.now),
            },
        );
    }
    (CardState::Dead, StateReason::NoLiveProcess)
}

// ---- Rule V: the pane ---------------------------------------------------------------------

/// A pane one of Rule V's two ties named, and whether the link that named it is fresh enough to
/// act on ([`PANE_LINK_VALIDITY_MILLIS`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PaneCandidate {
    pane: PaneId,
    fresh: bool,
}

/// The Session's hook-claimed pane, verified against Rule V's C-hook: present this tick, with
/// that pane's `cwd` matching the same event's, plus whether that event is recent enough to aim
/// an action at.
///
/// Shared by Rule L2 (liveness through an occupied pane, which ignores `fresh`) and Rule V's
/// C-hook candidate (which does not), because both key on exactly the same fact.
fn hook_pane<'a>(
    now: Timestamp,
    events: &FoldedEvents,
    canonical_panes: &'a BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> Option<(PaneCandidate, &'a PaneFacts)> {
    let folded = events.session(id)?;
    let pane = folded.pane()?;
    let facts = canonical_panes.get(&pane)?.as_ref()?;
    if facts.cwd.as_deref() == Some(folded.cwd()) {
        let fresh = is_fresh(now, folded.last_seen_at(), PANE_LINK_VALIDITY_MILLIS);
        Some((PaneCandidate { pane, fresh }, facts))
    } else {
        None
    }
}

/// Whether the newest thing the hooks said about this Session is an `Ended` we can read, fresh,
/// with nothing at all delivered after it (Rule L2's defeat).
///
/// Anything after it — even a kind the fold could not interpret — leaves the door open that the
/// Session came back, so the defeat does not apply and the Card falls to `Unknown` through the
/// ordinary route rather than being declared dead on a superseded event.
fn ended_and_unsuperseded(now: Timestamp, events: &FoldedEvents, id: &CardId) -> bool {
    let Some(folded) = events.session(id) else {
        return false;
    };
    let Some(transition) = folded.last_transition() else {
        return false;
    };
    matches!(transition.kind, TransitionKind::Ended)
        && folded.last_position() == transition.position
        && is_fresh(now, transition.at, STATE_SIGNAL_VALIDITY_MILLIS)
}

/// The newest stamp any Session *other than this one* puts on `pane` this tick, or `None` when
/// nobody else claims it.
///
/// The one place "who else says this pane is theirs" is answered, read by both rules that care:
/// Rule L2's lapse (liveness through occupancy, which yields to a **strictly** newer claim) and
/// Rule V's stale-link revalidation leg 3 (a target, which yields to a newer claim **or a tie**).
/// The strictness difference is the callers' to state, and each states it; the question itself is
/// one question and has one answer.
///
/// "Claims" means the same thing here as everywhere else in this module: the pane the Session's
/// *newest* event named ([`FoldedSession::pane`](crate::events_fold::FoldedSession::pane)),
/// verbatim, with no older pane fallen back to.
fn newest_rival_claim_on_pane(
    events: &FoldedEvents,
    id: &CardId,
    pane: PaneId,
) -> Option<Timestamp> {
    events
        .sessions()
        .filter(|(other, folded)| *other != id && folded.pane() == Some(pane))
        .map(|(_, folded)| folded.last_seen_at())
        .max()
}

/// Rule L2's lapse: whether another Session claims this Session's C-hook pane *strictly* more
/// recently than this Session does.
///
/// One pane holds one process family, so the attributed process on that tty can be at most one of
/// the two claimants' — and the freshest claim is this tick's only statement about which. A tie is
/// deliberately not a lapse: equal stamps say nothing about which claimant left, and L2's question
/// is whether a Session may be believed *gone*. The module's Rule L2 states the trade and the
/// failure direction in full.
fn outclaimed_on_pane(events: &FoldedEvents, id: &CardId, pane: PaneId) -> bool {
    let Some(own) = events.session(id) else {
        return false;
    };
    newest_rival_claim_on_pane(events, id, pane).is_some_and(|rival| rival > own.last_seen_at())
}

/// Rule L2: whether a process *of this Session's own Harness* sits on the tty of the
/// Session's C-hook pane — liveness for a harness whose store names no pid.
///
/// Three conditions, all from this tick: the pane is the Session's (C-hook), something occupies
/// its tty, and something on that tty is attributed to `id.harness`. The third is waived, and
/// bare occupancy counts as it always did, in two shapes of honest degradation: when
/// `processes_reach` says this tick's view of the process table is incomplete — an absence we
/// could not have seen is not evidence — and when the tty's occupants include a known
/// terminal-session forwarder (`ProcessObservation::forwards_sessions`) even though the process
/// table itself was fully read. The second waiver is the nested-multiplexer carve-out: a `tmux`,
/// `screen`, or `ssh` client sitting on this tty is not evidence the agent is absent, because its
/// entire job is to front a session whose real workload — the agent this Card is about — may live
/// on a pty this pass never inspects at all.
///
/// Defeated first by a fresh, unsuperseded `Ended`: the hooks told us the agent left, so whatever
/// now occupies that pane is not it, and the Card must be free to reach `Dead` (Rule L). Defeated
/// second by a strictly newer claim on the same pane from another Session ([`outclaimed_on_pane`]):
/// a pane holds one process family, so the occupancy this rule reads is the freshest claimant's,
/// and a Session a resume or a continuation forked away from may not keep reporting work off its
/// successor's process.
///
/// The attribution requirement is what stops the leftover-shell lie for a harness that has no
/// exit event to send (opencode), at the documented price of a false `Dead` for an install layout
/// the shell's recognizer has never seen, or for an agent nested behind a nested multiplexer's
/// forwarder — the module's Rule L2 states both trades in full.
fn l2_alive(
    now: Timestamp,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    processes: &[ProcessObservation],
    programs: &[HarnessObservation],
    processes_reach: &PortReach,
    id: &CardId,
) -> bool {
    if ended_and_unsuperseded(now, events, id) {
        return false;
    }
    let Some((candidate, facts)) = hook_pane(now, events, canonical_panes, id) else {
        return false;
    };
    // The lapse, before a single process is looked at: whose pane this is was decided by the hook
    // channel, and a strictly fresher claimant makes whatever occupies the tty somebody else's
    // evidence — however completely, or incompletely, the process table was read.
    if outclaimed_on_pane(events, id, candidate.pane) {
        return false;
    }
    let Some(tty) = &facts.tty else {
        return false;
    };
    // The fd channel's arbitration (F03): when a process on this pane's tty is *provably* owned
    // by a different Session — its pid's unique OmpFd owner is not this Session — the hook claim
    // is a stale hint about a process that is no longer this Session's, and L2 must not keep
    // this Session alive through it.
    if omp_hook_fd_arbitrated(tty, id, processes, programs) {
        return false;
    }
    // `Some(tty) == Some(tty)`: a process with no controlling terminal
    // (`ProcessObservation::tty` = `None`, `agentlemancer::gather`'s tty-less listing) is on no tty,
    // so it occupies no pane and is never counted here. Liveness through a *pane* is about the
    // pane's own processes; a detached agent's liveness is Rule L1's business, by pid.
    let on_tty: Vec<&ProcessObservation> = processes
        .iter()
        .filter(|process| process.tty.as_ref() == Some(tty))
        .collect();
    if on_tty.is_empty() {
        // Nothing is in that pane. The pane outlives the agent; an empty tty is not liveness,
        // and it is not an attribution failure either — there was nothing to attribute.
        return false;
    }
    if on_tty
        .iter()
        .any(|process| process.harness == Some(id.harness))
    {
        return true;
    }
    // Occupied, but by nothing this harness owns. Believe that only when the process table was
    // readable this tick *and* nothing on the tty is a known session forwarder; otherwise the
    // rows that would have named the agent may simply be rows we failed to read, or may be rows
    // the agent's own process never reaches at all (it lives beyond the forwarder), and today's
    // bare-occupancy answer stands either way.
    !processes_reach.is_read() || on_tty.iter().any(|process| process.forwards_sessions)
}

/// The one element of a collection, or `None` when it holds zero or more than one — the shared
/// shape of every ambiguity check in Rule V.
fn single<T>(items: impl IntoIterator<Item = T>) -> Option<T> {
    let mut iter = items.into_iter();
    let first = iter.next()?;
    if iter.next().is_some() {
        None
    } else {
        Some(first)
    }
}

/// The one pane in this tick's own canonical facts whose tty is `tty` — `None` when zero or more
/// than one pane claims it.
///
/// Shared by C-tty (a pid's tty must name exactly one pane) and Rule V's stale-link revalidation
/// (leg 2's own ambiguity guard): a tty two panes share is a doubt neither chain resolves by
/// guessing, so both read the same `single(matching)` rule off the same canonical facts.
fn single_pane_on_tty(
    tty: &TtyName,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
) -> Option<PaneId> {
    let matching: Vec<PaneId> = canonical_panes
        .iter()
        .filter_map(|(pane_id, facts)| match facts {
            Some(facts) if facts.tty.as_ref() == Some(tty) => Some(*pane_id),
            _ => None,
        })
        .collect();
    single(matching)
}

/// The one pane a set of pid links puts the Session on: the single tty its confirmed pids sit on,
/// matched to the single pane carrying that tty. `None` on any ambiguity.
fn pane_of_links(
    links: impl IntoIterator<Item = PidLink>,
    processes: &[ProcessObservation],
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
) -> Option<PaneId> {
    let mut candidate_ttys: BTreeSet<TtyName> = BTreeSet::new();
    for link in links {
        // `filter_map`, so a confirmed pid that belongs to a *tty-less* process contributes no
        // candidate tty at all — it puts the Session on no pane, which is exactly right: a
        // detached agent is somewhere, but nowhere this rule may aim an action at.
        let ttys_for_pid: BTreeSet<TtyName> = processes
            .iter()
            .filter(|process| process.pid == link.pid)
            .filter_map(|process| process.tty.clone())
            .collect();
        if let Some(tty) = single(ttys_for_pid) {
            candidate_ttys.insert(tty);
        }
    }
    let target = single(candidate_ttys)?;
    single_pane_on_tty(&target, canonical_panes)
}

/// Rule V's C-tty: the one pane whose tty matches the one confirmed pid the process table puts it
/// on, and whether a *fresh* naming signal is among the links that put it there.
///
/// `None` on any ambiguity — no confirmed pid, more than one tty among them, or more than one pane
/// sharing that tty. Ambiguity is judged over *every* link, fresh or stale: a stale link pointing
/// somewhere else is still a reason to doubt, and doubt means no target.
fn c_tty(
    links: &BTreeSet<PidLink>,
    processes: &[ProcessObservation],
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
) -> Option<PaneCandidate> {
    let pane = pane_of_links(links.iter().copied(), processes, canonical_panes)?;
    let fresh_links = links.iter().copied().filter(|link| link.fresh);
    let fresh = pane_of_links(fresh_links, processes, canonical_panes) == Some(pane);
    Some(PaneCandidate { pane, fresh })
}

/// Rule V's "a birth certificate is not a current address" (`ADR-0011`): whether another Session
/// holds a claim on `pane` that this tick would *act on*, and which therefore outranks an
/// `argv`-derived candidate on it.
///
/// The `argv` names what a process was **started** as, and nothing more — it is read out of the
/// kernel's record of an invocation that already happened, and it can never be rewritten. An
/// `agentlemancer.session.attached` event is the same process's own statement about which Session it is
/// **showing**, which is a different question with a different answer the moment the user switches
/// in the picker. So the two are not two readings racing on a clock; they are a birth certificate
/// and a current address, and the address wins.
///
/// The rival must be a claim this tick would act on, which is wave 27's doctrine unchanged: fresh,
/// or re-earned by this tick's own evidence (`revalidates_stale_hook`), and not itself outclaimed
/// by a newer claim on the same pane. **A dead claim does not vote**, here as everywhere — a
/// long-expired memory that somebody else was once on this screen does not take the pane away from
/// the process that is running in it.
fn argv_pane_superseded(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    pane: PaneId,
) -> bool {
    events
        .sessions()
        .map(|(other, _)| other)
        .filter(|other| *other != id)
        .any(|other| {
            // The rival's claim goes through C-hook's own gate — pane present, `cwd` agreeing —
            // so nothing supersedes on a claim Rule V would not have minted for the rival either.
            let Some(rival) = c_hook(snapshot.now, events, canonical_panes, other) else {
                return false;
            };
            if rival.pane != pane || outclaimed_on_pane(events, other, pane) {
                return false;
            }
            rival.fresh || revalidates_stale_hook(snapshot, events, canonical_panes, other, pane)
        })
}

/// Whether every link that could put this Card on a pane is an `argv` one — the birth-certificate
/// channel, and the only one [`argv_pane_superseded`] may take a pane away from.
///
/// A pid a *harness's own store* named is a different statement: the harness said "this pid is
/// this Session's", with a stamp, and its own freshness already governs whether it may mint. Only
/// `argv` carries the specific defect that rule is about — an identity fixed at `exec` time that
/// no later truth can update.
fn links_are_argv_only(links: &BTreeSet<PidLink>) -> bool {
    !links.is_empty() && links.iter().all(|link| link.origin == PidLinkOrigin::Argv)
}

/// Rule V's C-hook: the Session's hook-claimed pane, when this tick's own facts corroborate it.
fn c_hook(
    now: Timestamp,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> Option<PaneCandidate> {
    hook_pane(now, events, canonical_panes, id).map(|(candidate, _)| candidate)
}

/// Rule V's stale-link revalidation: whether this tick's own evidence re-earns a C-hook claim too
/// old to act on ([`PANE_LINK_VALIDITY_MILLIS`]).
///
/// The module's Rule V states the four legs and the failure direction they buy; this is them in
/// order, and every one of them is a fact of *this* snapshot. `false` never distinguishes between
/// them, because they all mean the same thing to the only caller there is: nothing here may be
/// aimed at.
///
/// Deliberately stricter than [`l2_alive`], which shares leg 2's attribution test: neither of L2's
/// waivers applies here. An unreadable process table and a nested-multiplexer forwarder are both
/// reasons not to conclude that a Session is *gone*; neither is evidence about *where* it is, and
/// this rule only ever answers the second question.
///
/// Program-agnostic by construction: leg 2 compares against the Card's own `harness`, so Claude
/// Code and opencode Sessions are revalidated by the same code with no arm to keep in step.
fn revalidates_stale_hook(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    pane: PaneId,
) -> bool {
    // Leg 1. C-hook already established that the pane is present this tick with a matching `cwd`;
    // the other half is that the listing it came from was complete — a partial one can hide the
    // second pane on this tty that leg 2's own ambiguity guard below exists to catch.
    if !snapshot.panes_reach.is_read() {
        return false;
    }
    // Leg 2. An absence in a partially read process table is not evidence, so it cannot be the
    // evidence this rule rests on either: no full read, no revalidation.
    if !snapshot.processes_reach.is_read() {
        return false;
    }
    let Some(facts) = canonical_panes.get(&pane).and_then(Option::as_ref) else {
        return false;
    };
    let Some(tty) = &facts.tty else {
        return false;
    };
    // Leg 2's ambiguity guard: this tty must belong to exactly this one pane in this tick's own
    // canonical facts, the same `single(matching)` rule C-tty applies to a pid's tty. A tty two
    // panes share is a doubt, and doubt mints nothing whichever chain is doing the minting (module
    // headline: "ambiguous tty ⇒ `None`").
    if single_pane_on_tty(tty, canonical_panes) != Some(pane) {
        return false;
    }
    let attributed = snapshot.processes.iter().any(|process| {
        // `Some(tty)`, as everywhere a pane is joined to processes: a tty-less process is in no
        // pane and may not revalidate a link to one.
        process.tty.as_ref() == Some(tty) && process.harness == Some(id.harness)
    });
    if !attributed {
        return false;
    }
    // Leg 4's second half. The Session's own hooks, freshly and unsuperseded, saying the agent
    // left is newer than the claim being revalidated; staleness never outranks freshness.
    if ended_and_unsuperseded(snapshot.now, events, id) {
        return false;
    }
    // Leg 3. Freshest claim wins, and a tie is a doubt: any other Session naming this pane at or
    // after our own stamp refuses the revalidation outright. Rule L2's lapse asks the same question
    // of the same helper and settles ties the other way (`>` there, `>=` here) — aiming an action
    // may not proceed on a doubt, where believing a Session gone may not proceed on one either.
    let Some(own) = events.session(id) else {
        return false;
    };
    newest_rival_claim_on_pane(events, id, pane).is_none_or(|rival| rival < own.last_seen_at())
}

/// Rule V's resolution over the two candidates: agreement names a pane whatever the links' age,
/// a lone candidate names one only while its own link is fresh — or, for a lone C-hook, while this
/// tick revalidates it — and disagreement or silence mints nothing.
///
/// `revalidated` is Rule V's stale-link revalidation ([`revalidates_stale_hook`]), and is consulted
/// in two arms, for the same reason in both: it is the one test that says whether a stale C-hook
/// claim is still about the *present*. A lone one mints on it; a *disagreeing* one may only veto
/// C-tty while it passes it (the module doc's "A dead claim does not vote", and the 2026-08-10
/// incident it was written for). A disagreeing C-tty still refuses whatever its age, and an
/// agreeing one has already minted.
fn verified_pane(
    tick: TickId,
    c_tty: Option<PaneCandidate>,
    c_hook: Option<PaneCandidate>,
    revalidated: bool,
) -> Option<VerifiedPane> {
    let pane = match (c_tty, c_hook) {
        // Two independent chains agreeing are the corroboration freshness stands in for — both
        // corroborate the Session itself, so this is Linked.
        (Some(tty), Some(hook)) if tty.pane == hook.pane => {
            Some((tty.pane, PaneProvenance::Linked))
        }
        // A disagreeing C-hook claim too stale to mint, which this tick cannot re-earn either,
        // is not evidence about where the Session is at all — so C-tty is judged exactly as if
        // it stood alone, by its own freshness and nothing else.
        (Some(tty), Some(hook)) if !hook.fresh && !revalidated => {
            tty.fresh.then_some((tty.pane, PaneProvenance::Linked))
        }
        // Two live chains disagreeing: at least one is wrong and nothing says which.
        (Some(_), Some(_)) | (None, None) => None,
        // Alone, a pid link must be fresh: a recycled pid is silent, and no amount of this tick's
        // tty evidence rules that out — which is why revalidation is not offered here. A fresh pid
        // link is Linked: the harness itself named it.
        (Some(candidate), None) => candidate
            .fresh
            .then_some((candidate.pane, PaneProvenance::Linked)),
        // Alone, a hook link must be fresh (Linked — the Session's own newest event), or re-earned
        // by this tick's own evidence (Revalidated — the Session's *harness*, never the Session,
        // corroborating it; see the module doc's "Stale-link revalidation").
        (None, Some(candidate)) => {
            if candidate.fresh {
                Some((candidate.pane, PaneProvenance::Linked))
            } else if revalidated {
                Some((candidate.pane, PaneProvenance::Revalidated))
            } else {
                None
            }
        }
    };
    pane.map(|(pane, provenance)| VerifiedPane {
        pane,
        tick,
        provenance,
    })
}

// ---- Rule P: the agent process ---------------------------------------------------------------

/// Rule P: the one process on this Card's verified pane that is unambiguously its own
/// Harness, or `None` on any doubt whatsoever.
///
/// The six conditions are the module's Rule P, in order; `None` never distinguishes between
/// them, because every one of them means the same thing to the only caller there is: there is
/// nothing here that may be signalled.
fn attributed_process(
    tick: TickId,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    processes: &[ProcessObservation],
    processes_reach: &PortReach,
    id: &CardId,
    pane: Option<&VerifiedPane>,
) -> Option<AttributedProcess> {
    let pane = pane?;
    if matches!(
        pane.provenance,
        PaneProvenance::Revalidated | PaneProvenance::Place
    ) {
        // Condition 2: a revalidated pane corroborates the Session's *harness*, never the
        // Session — the exact distinction Rule P exists to make. Slay answers
        // `RefusalReason::NoAttributableProcess`, the same remedy-free refusal an unreadable
        // process table or two ambiguous candidates already give (Rule V, "Stale-link
        // revalidation" — the failure direction it names).
        return None;
    }
    if !processes_reach.is_read() {
        // An incomplete listing cannot support "exactly one": the row that would have made this
        // ambiguous may simply be a row we failed to read.
        return None;
    }
    let tty = canonical_panes
        .get(&pane.pane())?
        .as_ref()?
        .tty
        .as_ref()?
        .clone();
    // A set, not a list: the same observation delivered twice is one process, exactly as the
    // module's determinism rule promises. Two *different* pids is the ambiguity this refuses on.
    //
    // Pid 0 is excluded structurally, never just skipped by the signalling boundary downstream:
    // `kill(2)` gives pid 0 the special meaning "every process in the caller's own process
    // group", so a `ProcessObservation` claiming it (a malformed report, never a real one on a
    // sane OS) must never become a Slay candidate here — this is the one place that decides
    // what *may* be signalled, and the narrowest possible refusal is to never mint it.
    let candidates: BTreeSet<Pid> = processes
        .iter()
        .filter(|process| {
            // `Some(tty)`: a tty-less process is on no pane, so it is never a Slay candidate.
            // Rule P aims a signal, and a process this tick cannot place in the pane the Card
            // names is exactly what it must never aim at.
            process.tty.as_ref() == Some(&tty)
                && process.harness == Some(id.harness)
                && process.pid.as_u32() != 0
        })
        .map(|process| process.pid)
        .collect();
    let pid = single(candidates)?;
    Some(AttributedProcess {
        pid,
        tick,
        harness: id.harness,
    })
}

// ---- Rule S: state -------------------------------------------------------------------------

/// A fresh, alive-only claim about what the Card is doing — Rule S's raw material, before
/// resolution. Ordered only so a set of claims has a deterministic iteration order; the order
/// carries no domain meaning (mirroring `CardState`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Claim {
    Busy,
    Waiting,
    Idle,
}

impl Claim {
    const fn resolved(self) -> CardState {
        match self {
            Self::Busy => CardState::Busy,
            Self::Waiting => CardState::Waiting,
            Self::Idle => CardState::Idle,
        }
    }
}

/// Where a Rule S claim *stands*, and therefore whether it may contradict another (ADR-0006).
///
/// The hook fold is the Harness **reporting a transition it just made**, through an
/// Integration the user installed for that purpose. Every `SignalSource` activity hint is a field
/// in a file the harness writes for its own purposes, read best-effort, on a schedule agentlemancer
/// does not know (Hyrum's Law) — ADR-0002 already called those "corroboration only", and this is
/// that sentence made structural.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClaimStanding {
    /// The harness's own report of a transition. May decide a state, and may be contradicted only
    /// by another report.
    Reported,
    /// A corroborating reading. May decide a state when nothing was reported, and may **never**
    /// contradict a report into `Unknown`.
    Corroborating,
}

/// Where one evidence source stands. Exhaustive, no `_` arm: a new source must be placed
/// deliberately rather than inheriting whichever answer was written first.
const fn standing_of(source: EvidenceSource) -> ClaimStanding {
    match source {
        EvidenceSource::Hooks => ClaimStanding::Reported,
        // The process table bears no claims at all (it is liveness, not activity), so its
        // standing is never consulted; the omp pane title and the pane-surface pick are both
        // corroborating readings on the same standing as a harness's own corroborating signals
        // (ARC 13, ADR-0002, ADR-0030): either may decide a state when nothing was reported, and
        // neither may contradict a report. Naming all three here keeps the match exhaustive —
        // Arc 14's operator ruling is that the pane-surface channel gains power over a *state*,
        // never a new rung, so WORKING arrives on the rung that already existed.
        EvidenceSource::Signal(_)
        | EvidenceSource::ProcessTable
        | EvidenceSource::PaneTitle
        | EvidenceSource::PaneSurface => ClaimStanding::Corroborating,
    }
}

/// Rule S's resolution over this Card's per-source claims, and the reason that goes with it.
///
/// `attention_corroborated` is the independence test's verdict, computed by the caller: an
/// attention claim always vetoes `Busy` and `Idle` (the cardinal sin), and becomes `Waiting` only
/// when a source other than the ones claiming it independently places the Session in this tick.
/// Without that, the Card is `Unknown` — the honest "something wants you, we cannot corroborate
/// it" rather than a summons on one file's word or, worse, a report of finished work.
///
/// **Standing (ADR-0006)**: an attention claim vetoes from either standing, because the cardinal
/// sin runs the other way and a corroborating source saying "needs a human" must still be able to
/// stop a Card claiming finished work. Otherwise, if anything was *reported* it decides, and
/// corroborating claims that disagree are ignored rather than counted as a disagreement — the
/// `Idle`/`Unknown` flap a stale `"status":"busy"` produced against a fresh `Stop`. Only reports
/// disagreeing with each other, or corroboration disagreeing with corroboration where nothing was
/// reported, is `SourcesDisagree`.
///
/// `None` in `by_source` is a source that contradicted *itself* (two fields of one file); it
/// contributes no claim and is a disagreement of its own when nothing else decides.
fn resolve_claims(
    by_source: &BTreeMap<EvidenceSource, Option<Claim>>,
    attention_corroborated: bool,
) -> (CardState, StateReason) {
    let claims: BTreeSet<Claim> = by_source.values().copied().flatten().collect();

    if claims.contains(&Claim::Waiting) {
        return if attention_corroborated {
            (CardState::Waiting, StateReason::SignalsAgree)
        } else {
            (CardState::Unknown, StateReason::AttentionUncorroborated)
        };
    }

    let reported: BTreeSet<Claim> = by_source
        .iter()
        .filter(|(source, _)| standing_of(**source) == ClaimStanding::Reported)
        .filter_map(|(_, claim)| *claim)
        .collect();
    let deciding = if reported.is_empty() {
        &claims
    } else {
        &reported
    };

    if let Some(claim) = single(deciding.iter().copied()) {
        // What was *overruled* is worth recording even though the state is not changed by it:
        // this is the shape of the incident the standing clause exists for, and a report saying
        // the sources agreed would describe the opposite of what happened.
        let overruled = !reported.is_empty()
            && by_source.iter().any(|(source, other)| {
                standing_of(*source) == ClaimStanding::Corroborating
                    && other.is_some_and(|other| other != claim)
            });
        let reason = if overruled {
            StateReason::ReportOutranksCorroboration
        } else {
            StateReason::SignalsAgree
        };
        return (claim.resolved(), reason);
    }
    if deciding.len() > 1 || by_source.values().any(Option::is_none) {
        return (CardState::Unknown, StateReason::SourcesDisagree);
    }
    // No claim at all: the caller knows why (never heard, heard too long ago, superseded).
    (CardState::Unknown, StateReason::NeverSignalled)
}

/// The claim borne by this Card's newest hook transition: `None` when it has none, when an
/// event of an unrecognized kind arrived after it (superseded), when its kind bears no state
/// (`Started`/`Ended`), or when it has fallen outside its window.
fn hook_claim(now: Timestamp, events: &FoldedEvents, id: &CardId) -> Option<Claim> {
    let folded = events.session(id)?;
    let transition = folded.last_transition()?;
    if folded.unrecognized_after(transition.position) {
        // Something the fold could not read arrived after it; the claim may be superseded.
        return None;
    }
    let (claim, window) = claim_of(transition.kind)?;
    is_fresh(now, transition.at, window).then_some(claim)
}

/// The claim one transition kind bears and the window it bears it in, or `None` for a kind that
/// bears no state at all.
///
/// Split out of [`hook_claim`] so the *reason* machinery can ask "was this transition state-bearing
/// at all?" without re-deciding freshness. Which kinds claim which level is
/// [`TransitionKind::claimed_level`]'s answer alone — the fold's
/// [`FoldedSession::last_claim_bearing`] asks the same function, so the two cannot disagree — and
/// the window follows the level.
const fn claim_of(kind: TransitionKind) -> Option<(Claim, i64)> {
    match kind.claimed_level() {
        None => None,
        // `PromptSubmitted`, `ToolUsed`, `TurnWorking` and a `Busy` level read on attach all say
        // "the agent was working", and all keep the same window — the interval between tool
        // calls is unbounded by design (one `Bash` call can be a thirty-minute build), so a
        // shorter window of the heartbeat's own would expire exactly the most-certainly-working
        // Cards first.
        Some(HydratedLevel::Busy) => Some((Claim::Busy, STATE_SIGNAL_VALIDITY_MILLIS)),
        // A permission request and a `Waiting` level read on attach keep Waiting's own window: an
        // attention claim expires rather than outliving the dialog it was read from.
        Some(HydratedLevel::Waiting) => Some((Claim::Waiting, ATTENTION_VALIDITY_MILLIS)),
        // `Finished`, and an errored or aborted turn or an `Idle` level read on attach, in the
        // same window. Only the first is a turn-end edge, so Rule Dn finds no edge beside the
        // others and neither is ever `Done` (criteria 40 and 41).
        Some(HydratedLevel::Idle) => Some((Claim::Idle, STATE_SIGNAL_VALIDITY_MILLIS)),
    }
}

/// The claim borne by one corroborating signal: `None` unless it carries a recognized, stamped,
/// fresh `ActivityHint`.
fn activity_claim(now: Timestamp, signal: &SessionSignal) -> Option<Claim> {
    let Evidence::Activity(hint) = &signal.evidence else {
        return None;
    };
    let (claim, window) = activity_claim_of(hint)?;
    let at = signal.observed_at?;
    is_fresh(now, at, window).then_some(claim)
}

/// The claim one activity hint bears and the window it bears it in — [`activity_claim`]'s pure
/// half, split out for the same reason [`claim_of`] is: the reason machinery asks "is this hint
/// state-bearing at all?" without re-deciding freshness. Exhaustive, no `_` arm.
const fn activity_claim_of(hint: &ActivityHint) -> Option<(Claim, i64)> {
    match hint {
        ActivityHint::Working => Some((Claim::Busy, STATE_SIGNAL_VALIDITY_MILLIS)),
        ActivityHint::NeedsAttention => Some((Claim::Waiting, ATTENTION_VALIDITY_MILLIS)),
        ActivityHint::AtPrompt => Some((Claim::Idle, STATE_SIGNAL_VALIDITY_MILLIS)),
        ActivityHint::Unrecognized { .. } => None,
    }
}

/// Records one source's claim with the one-source-one-claim discipline Rule S is built on: a
/// source that contradicts *itself* — two fields of one status file, two readings of one pane —
/// contributes nothing at all (`None`) rather than manufacturing a disagreement that would drag an
/// independent, unambiguous source down with it (`core::ports`: two signals from one source are
/// one signal).
fn record_claim(
    by_source: &mut BTreeMap<EvidenceSource, Option<Claim>>,
    source: EvidenceSource,
    claim: Claim,
) {
    match by_source.entry(source) {
        Entry::Vacant(entry) => {
            entry.insert(Some(claim));
        }
        Entry::Occupied(mut entry) => {
            if entry.get() != &Some(claim) {
                entry.insert(None);
            }
        }
    }
}

/// Every fresh claim Rule S allows for this Card, **collapsed per source**: the hook fold's
/// transition, plus one entry per `SignalSource` that produced fresh, recognized hints.
///
/// A source is mapped to `None` when its own fresh claims disagree — two fields of one status
/// file, two rows of one table. That source then contributes nothing at all, rather than
/// manufacturing a disagreement that would drag an independent, unambiguous source down with it
/// (`core::ports`: two signals from one source are one signal).
fn claims_by_source(
    now: Timestamp,
    programs: &[HarnessObservation],
    events: &FoldedEvents,
    id: &CardId,
) -> BTreeMap<EvidenceSource, Option<Claim>> {
    let mut by_source: BTreeMap<EvidenceSource, Option<Claim>> = BTreeMap::new();
    let mut record = |source: EvidenceSource, claim: Claim| match by_source.entry(source) {
        Entry::Vacant(entry) => {
            entry.insert(Some(claim));
        }
        Entry::Occupied(mut entry) => {
            if entry.get() != &Some(claim) {
                entry.insert(None);
            }
        }
    };

    if let Some(claim) = hook_claim(now, events, id) {
        record(EvidenceSource::Hooks, claim);
    }
    for obs in programs {
        if obs.harness != id.harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.session != id.session {
                continue;
            }
            if let Some(claim) = activity_claim(now, signal) {
                record(EvidenceSource::Signal(signal.source), claim);
            }
        }
    }
    by_source
}

/// The omp pane-title channel's claim, or `None` when the title carries no state claim.
///
/// omp-only (ARC 13, intent non-goal 4): for any harness other than [`HarnessKind::Omp`] this
/// is always `None`, because the pane-title channel is not read for Claude Code or opencode.
///
/// **Strict prefix grammar (DR14).** The title claims only when it *begins at its first
/// character* with exactly `π ` (U+03C0 then one ASCII space). No leading bidi override
/// (U+202E), no leading control character, no leading whitespace — the `π` must be the
/// title's first byte-pair. This defeats the U+202E-prefixed `π > …` shape measured
/// live, and keeps the grammar deterministic: a title is either omp's own
/// title or it is not, and only omp's own title speaks.
///
/// The state character is the one immediately after `π `:
///
/// - `>` → [`Claim::Idle`] (the agent sits at its prompt).
/// - `!` → [`Claim::Waiting`] (the agent is blocked on the user — `ask` / approval).
/// - A recognised **spinner frame** → [`Claim::Busy`] (the agent is working). Recognised
///   means one of omp's measured styles:
///   braille cells U+2800–U+28FF (the default `braille` style), the `pulse` style
///   (`○◔◑◕●`), or the `line` style (`-`, `\`, `|`, `/`).
/// - Anything else — `:` (titleState off), `?`, a plain character, the empty tail, or a
///   title that does not begin with `π ` — → `None` (no claim).
///
/// `None` means "no state claim", not "dead": liveness is decided by the process table, never
/// by the title (a pane whose process exited keeps a stale `π >` title, and that must stay
/// `Dead` under Rule D, not resurrect into `Idle`).
#[must_use]
fn pane_title_signal(title: Option<&str>, harness: HarnessKind) -> Option<Claim> {
    if !matches!(harness, HarnessKind::Omp) {
        return None;
    }
    let title = title?;
    let mut chars = title.chars();
    if chars.next() != Some('\u{03c0}') {
        return None;
    }
    if chars.next() != Some(' ') {
        return None;
    }
    let state_char = chars.next()?;
    match state_char {
        '>' => Some(Claim::Idle),
        '!' => Some(Claim::Waiting),
        c if ('\u{2800}'..='\u{28ff}').contains(&c) => Some(Claim::Busy),
        '○' | '◔' | '◑' | '◕' | '●' | '-' | '\\' | '|' | '/' => Some(Claim::Busy),
        _ => None,
    }
}

/// How Rule L established that this Session is alive — which sources the liveness link itself
/// rests on, so Rule S can tell corroboration from an echo.
#[derive(Debug, Default)]
struct Liveness {
    /// Sources whose named pid this tick's process table confirmed (L1's first leg).
    naming_sources: BTreeSet<SignalSource>,
    /// Whether a hook-claimed pane occupied by this harness's own process established liveness
    /// (L2) — or, on a tick whose process table was unreadable, by anything at all.
    occupied_pane: bool,
    /// Whether a process's own `argv` named this Card's Session, this tick (L1's second leg,
    /// `ADR-0002`'s 2026-08-09 addendum). Kept apart from `naming_sources`, which is keyed by
    /// [`SignalSource`] — `argv` is not a harness-store claim and has none.
    argv_named: bool,
    /// Every pid Rule L1 confirmed for this Session this tick, by either leg (`ADR-0043`'s 2026-11-16 amendment):
    /// read only to place a folderless Session by its process's working folder at a removal's decision. Rule L2's
    /// occupied pane adds none.
    pids: BTreeSet<Pid>,
}

impl Liveness {
    /// Whether Rule L found any live-process evidence at all.
    fn alive(&self) -> bool {
        !self.naming_sources.is_empty() || self.occupied_pane || self.argv_named
    }
}

/// Whether the hook fold placed this Session in the world recently enough to count as a source.
///
/// Either stamp will do — the newest event of any kind, or the newest state-bearing transition —
/// because they can differ: a later event with a skewed clock moves `last_seen_at` without
/// touching the transition's own `at`, and a transition we can still read is evidence whatever
/// arrived after it claims about the time.
fn hooks_placed_it(now: Timestamp, events: &FoldedEvents, id: &CardId) -> bool {
    let Some(folded) = events.session(id) else {
        return false;
    };
    is_fresh(now, folded.last_seen_at(), STATE_SIGNAL_VALIDITY_MILLIS)
        || folded
            .last_transition()
            .is_some_and(|transition| is_fresh(now, transition.at, STATE_SIGNAL_VALIDITY_MILLIS))
}

/// Every source that independently places this Session in the world this tick — the pool Rule S's
/// independence test draws from.
///
/// The process table counts unless the only thing tying it to this Session is a pid that `claimed`
/// (an attention-claiming source) named itself: a status file that supplies both its own status
/// and its own pid has corroborated nothing about itself. An occupied hook pane always counts,
/// but not always on the strength of the same number of parties: when the process table was
/// readable and named a process of this harness on that tty, the hook wrote a pane id, the mux
/// confirmed the pane, and the OS confirmed a process of that very harness in it (Rule L2's
/// attribution test) — three parties, none of them the claiming source. When that attribution
/// test was instead *waived* — the process table `Unreadable`, or, since the nested-multiplexer
/// carve-out, occupied only by a known session forwarder — bare occupancy still counts, but the
/// OS never confirmed a process of *this* harness, so it is only the hook and the mux: two
/// parties, not three.
fn corroborating_sources(
    now: Timestamp,
    programs: &[HarnessObservation],
    events: &FoldedEvents,
    id: &CardId,
    liveness: &Liveness,
    claimed: &BTreeSet<EvidenceSource>,
) -> BTreeSet<EvidenceSource> {
    let mut sources = BTreeSet::new();

    if hooks_placed_it(now, events, id) {
        sources.insert(EvidenceSource::Hooks);
    }
    for obs in programs {
        if obs.harness != id.harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.session == id.session
                && signal
                    .observed_at
                    .is_some_and(|at| is_fresh(now, at, STATE_SIGNAL_VALIDITY_MILLIS))
            {
                sources.insert(EvidenceSource::Signal(signal.source));
            }
        }
    }

    let unmediated_pid = liveness.argv_named
        || liveness
            .naming_sources
            .iter()
            .any(|source| !claimed.contains(&EvidenceSource::Signal(*source)));
    if liveness.occupied_pane || unmediated_pid {
        sources.insert(EvidenceSource::ProcessTable);
    }
    sources
}

/// Rule S for a live Card: collapse claims per source, then resolve, requiring independent
/// corroboration before an attention claim may summon a human.
///
/// When the resolution is `Unknown` **because nothing was claimed at all**, the bare
/// [`StateReason::NeverSignalled`] [`resolve_claims`] returns is refined here against the
/// evidence this Card actually has: a transition superseded by an event the fold could not read,
/// a state-bearing signal that has fallen outside its window (with its age, for
/// `Unknown · no signal 13h`), or a genuine silence. Refining it here rather than inside
/// `resolve_claims` keeps that function a pure function of the claims it is handed.
fn state_when_alive(
    now: Timestamp,
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    liveness: &Liveness,
    surface: SurfaceVerdict,
) -> (CardState, StateReason) {
    let mut by_source = claims_by_source(now, &snapshot.programs, events, id);

    // Rule S's pane-title input channel (ARC 13, ADR-0028): the omp pane title is a
    // corroborating source, but it decides a state **only** when this Card's identity is
    // proven by an OmpFd signal this tick AND the title-bearing pane's own pid carries
    // that OmpFd signal — a detached or different pid's fd proof must not authorize an
    // argv-only pane's title.
    //
    // The identity test: (1) `naming_sources` contains [`SignalSource::OmpFd`] (this
    // Card's session has an fd link), and (2) the pane that the fd-proven pid sits on is
    // the pane whose title we read — a pane whose own pid has no fd proof contributes
    // nothing, even if another pid in the Card's link set does.
    //
    // Ambiguity: two or more distinct OmpFd sessions for one pid yield no fd claim for
    // either (enforced in `confirmed_pid_links`), so `naming_sources` will not contain
    // OmpFd for any Card on that pid, and the title decides nothing.
    let identity_proven = liveness.naming_sources.contains(&SignalSource::OmpFd);
    if identity_proven {
        let title = pane_title_for_card_proven(snapshot, canonical_panes, id);
        if let Some(claim) = pane_title_signal(title, id.harness) {
            record_claim(&mut by_source, EvidenceSource::PaneTitle, claim);
        }
    }

    // Rule Tl's WORKING door (`ADR-0030`): the pane-surface pick is one more corroborating source,
    // recorded through the same discipline, so ADR-0006's ladder is the only thing that can keep it
    // from deciding — a surviving report outranks it, and a `Busy` it decides is exactly as
    // ordinary as one a status file hinted at. Nothing about this channel enters the resolver by
    // any other route: its IDLE and BLOCKED outcomes are `apply_pane_surface`'s transforms, applied
    // after this resolution, over the same verdict.
    if let Some(claim) = surface.claim() {
        record_claim(&mut by_source, EvidenceSource::PaneSurface, claim);
    }

    let attention_sources: BTreeSet<EvidenceSource> = by_source
        .iter()
        .filter(|(_, claim)| **claim == Some(Claim::Waiting))
        .map(|(source, _)| *source)
        .collect();
    let corroborated = corroborating_sources(
        now,
        &snapshot.programs,
        events,
        id,
        liveness,
        &attention_sources,
    )
    .iter()
    .any(|source| !attention_sources.contains(source));

    let (state, reason) = resolve_claims(&by_source, corroborated);
    if reason != StateReason::NeverSignalled {
        return (state, reason);
    }
    (state, silence_reason(now, snapshot, events, id))
}

/// The pane title that may testify for this Card, read only from a pane the title can be
/// attributed to.
///
/// A title is the pane's property, written by whichever process drew last, so it testifies for a
/// Card only when the pane is unambiguously that Card's (Arc 13 QA-OMP-TITLE-AMBIGUOUS-PANE):
///
/// 1. the pane's **canonical** tty — this tick's observations of the pane agree (the
///    contradiction-resolved `canonical_panes`); a pane they disagree about testifies for nobody;
/// 2. that tty carries **exactly one** process of this Card's Harness — a second omp on the tty
///    could have drawn the title;
/// 3. that one process is `OmpFd`-proven to be this Card's Session alone (the same per-pid rule
///    `confirmed_pid_links` applies: a pid with two or more proven Sessions proves none).
///
/// `None` otherwise — and when two qualifying panes disagree, or one pane's own observations
/// carry two different titles (a disagreement is not a claim). The Card then reads `Unknown`.
fn pane_title_for_card_proven<'a>(
    snapshot: &'a TickSnapshot,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> Option<&'a str> {
    let fd_owners = omp_fd_owners(id.harness, &snapshot.programs);
    let proven_for_this_card = |process: &ProcessObservation| {
        fd_owners
            .get(&process.pid)
            .is_some_and(|sessions| sessions.len() == 1 && sessions.contains(&id.session))
    };
    let mut titles: BTreeMap<PaneId, Option<&'a str>> = BTreeMap::new();
    for (pane, facts) in canonical_panes {
        // (1) A pane whose observations disagree has no canonical facts and no tty.
        let Some(tty) = facts.as_ref().and_then(|facts| facts.tty.as_ref()) else {
            continue;
        };
        // (2) + (3): exactly one process of this Harness on the tty, proven to be this Card's.
        let mut on_tty = snapshot
            .processes
            .iter()
            .filter(|process| process.tty.as_ref() == Some(tty))
            .filter(|process| process.harness == Some(id.harness));
        let (Some(only), None) = (on_tty.next(), on_tty.next()) else {
            continue;
        };
        if !proven_for_this_card(only) {
            continue;
        }
        // The title of this pane, contradiction-resolved across this tick's observations of it.
        let mut title: Option<&str> = None;
        for observed in snapshot
            .panes
            .iter()
            .filter(|observed| observed.pane == *pane)
        {
            match (title, observed.pane_title.as_deref()) {
                (None, Some(seen)) => title = Some(seen),
                (Some(existing), Some(seen)) if existing != seen => return None,
                _ => {}
            }
        }
        titles.insert(*pane, title);
    }
    // If multiple qualifying panes disagree, no claim.
    let claimed: BTreeSet<Option<&'a str>> = titles.values().copied().collect();
    if claimed.len() != 1 {
        return None;
    }
    claimed.into_iter().next()?
}

/// Why a live Card with no usable claim has none: superseded, expired (with the age), or never
/// heard from at all.
///
/// When the newest transition claims nothing (a start, an end), the newest one that did claim
/// stands in for its age: a Session that signalled before its newest start has been heard from,
/// long ago, and reads [`StateReason::NoSignal`]; only one with no claim-bearing transition at
/// all reads [`StateReason::NeverSignalled`] (G2). Its claim stays dead — this is the words only.
///
/// Asked only when [`resolve_claims`] found nothing to resolve, and answered from the same
/// signals Rule S weighs — so a reason can never name evidence the state was not derived from.
fn silence_reason(
    now: Timestamp,
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    id: &CardId,
) -> StateReason {
    let folded = events.session(id);
    let transition = folded.and_then(FoldedSession::last_transition);
    if let (Some(folded), Some(transition)) = (folded, transition)
        && folded.unrecognized_after(transition.position)
        && claim_of(transition.kind).is_some()
    {
        return StateReason::SupersededByUnreadableEvent;
    }

    let mut newest: Option<Timestamp> = None;
    let mut consider = |at: Timestamp| {
        newest = Some(newest.map_or(at, |known: Timestamp| known.max(at)));
    };
    if let Some(transition) = transition
        && claim_of(transition.kind).is_some()
    {
        consider(transition.at);
    } else if let Some(older) = folded.and_then(FoldedSession::last_claim_bearing) {
        consider(older.at);
    }
    for obs in &snapshot.programs {
        if obs.harness != id.harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.session != id.session {
                continue;
            }
            if let (Evidence::Activity(hint), Some(at)) = (&signal.evidence, signal.observed_at)
                && activity_claim_of(hint).is_some()
            {
                consider(at);
            }
        }
    }

    newest.map_or(StateReason::NeverSignalled, |at| StateReason::NoSignal {
        millis: now.saturating_millis_since(at),
    })
}

// ---- Assembly: candidates, liveness, one Card's facts, and Rule G's placement ----------------

/// Rule T's non-Sessions: every id a harness's own store positively classified as **not** a
/// Session ([`HarnessObservation::non_sessions`]), qualified into a `CardId`.
///
/// Three refusals, each in the direction of keeping a Card rather than losing one:
/// - only an observation whose `reach` is `Read` speaks — a claim about a store's rows needs the
///   rows to have been read;
/// - an `Unreadable` observation for the same harness blinds the whole harness, the module doc's
///   "the most cautious `reach` wins" applied to this claim too;
/// - an id some observation also *lists* as a Session is contradictory, and a contradiction
///   supports no claim — it stays a Session.
fn classified_non_sessions(programs: &[HarnessObservation]) -> BTreeSet<CardId> {
    let blinded: BTreeSet<HarnessKind> = programs
        .iter()
        .filter(|obs| is_unreadable(&obs.reach))
        .map(|obs| obs.harness)
        .collect();
    let listed: BTreeSet<&CardId> = programs
        .iter()
        .flat_map(|obs| obs.sessions.iter().map(|listing| &listing.id))
        .collect();
    programs
        .iter()
        .filter(|obs| match obs.reach {
            HarnessReach::Read => !blinded.contains(&obs.harness),
            HarnessReach::Absent { .. } | HarnessReach::Unreadable { .. } => false,
        })
        .flat_map(|obs| obs.non_sessions.iter().map(|session| obs.card_id(session)))
        .filter(|id| !listed.contains(id))
        .collect()
}

/// Every `CardId` this tick might say something about: named by a listing, a signal, a hook
/// event, or the user's own tracking record — minus the ids a harness's store positively says are
/// not Sessions ([`classified_non_sessions`]).
fn candidate_ids(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    tracking: &TrackingState,
    non_sessions: &BTreeSet<CardId>,
) -> BTreeSet<CardId> {
    let mut candidates = BTreeSet::new();
    for obs in &snapshot.programs {
        for listing in &obs.sessions {
            candidates.insert(listing.id.clone());
        }
        for signal in &obs.signals {
            // OmpFd (ARC 13, ADR-0028) names the pid's *current* owner from an open session
            // file; it is a liveness link, not a Catalog entry. Its session may be absent from
            // this tick's Catalog (an in-process switch target), and minting a Card from it
            // would create a Card the user never asked for. Every other source (StatusFile,
            // Transcript, SessionStore) is a claim the harness's own store made about a session
            // it persists, and those do mint candidates.
            if signal.source == SignalSource::OmpFd {
                continue;
            }
            candidates.insert(obs.card_id(&signal.session));
        }
    }
    for (card, _folded) in events.sessions() {
        // An omp hook event alone mints no candidate (F04, ARC 13, criterion 18): the
        // Integration's events are claims about a pane, not a Catalog listing, so an omp
        // Session becomes a candidate only through its Catalog listing, the user's tracking
        // record, or a spawn receipt. Claude Code and opencode keep minting candidates from
        // their hook events, exactly as before.
        if card.harness != HarnessKind::Omp {
            candidates.insert(card.clone());
        }
    }
    for card in tracking.tracked() {
        candidates.insert(card.clone());
    }
    candidates.retain(|id| !non_sessions.contains(id));
    candidates
}

/// Rule L for one candidate: which sources named a pid the process table confirms (L1), and
/// whether a hook-claimed pane occupied by this harness's own process stands in for one (L2).
fn liveness_of(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> Liveness {
    let links = confirmed_pid_links(snapshot.now, &snapshot.programs, id, &snapshot.processes);
    Liveness {
        pids: links.iter().map(|link| link.pid).collect(),
        naming_sources: links
            .iter()
            .filter_map(|link| match link.origin {
                PidLinkOrigin::Named(source) => Some(source),
                PidLinkOrigin::Argv => None,
            })
            .collect(),
        argv_named: links
            .iter()
            .any(|link| matches!(link.origin, PidLinkOrigin::Argv)),
        occupied_pane: l2_alive(
            snapshot.now,
            events,
            canonical_panes,
            &snapshot.processes,
            &snapshot.programs,
            &snapshot.processes_reach,
            id,
        ),
    }
}

/// One rendered Card's derived facts, before Rule G places it in a Crypt.
struct CardFacts {
    state: CardState,
    reason: StateReason,
    pane: Option<VerifiedPane>,
    agent: Option<AttributedProcess>,
    title: String,
    folder: PathBuf,
    worktree: Option<WorktreeBadge>,
    shadowrealm: bool,
    detached: bool,
    contested: Option<Contested>,
    /// Rule Tl's verdict for this Card — the engine's pick over its own pane surface, computed
    /// once and carried so the two post-resolution transforms act on the very reading Rule S saw.
    surface: SurfaceVerdict,
    /// What raised a Waiting [`Self::state`] ([`attach_causes`]); `None` until then.
    cause: Option<Cause>,
}

/// Rule Tl's one verdict per Card (`ADR-0030`): the engine's pick, and the three facts that bound
/// what that pick may do. `Default` is the verdict of a Card the channel never spoke to — no
/// rule, no claim, no transform — which is what a refused manifest, an opencode Card and a Card
/// with no pane all have in common.
///
/// Held on the Card's facts rather than recomputed by the transforms, so what a title did inside
/// Rule S's resolution and what it does afterwards are the same evaluation of the same bytes by
/// construction, not two evaluations that happen to agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct SurfaceVerdict {
    /// The pick over this tick's title and, when this tick read one fresh, this pane's own screen.
    pick: Option<RuleMatch>,
    /// The pick over the **title alone** — IDLE's second witness: a `✳` title ends a stale Busy
    /// only when the title itself says idle, and not merely because the engine's screen pick
    /// happened to land on `Idle` under a title that says nothing (`ADR-0030`, criterion 6).
    title_only: Option<RuleMatch>,
    /// Whether a fresh reading of *this* pane stood in `pick`. This is the whole difference
    /// between the tick's first pass, which may corroborate WORKING and nothing else, and its
    /// second, which may also end a stale `Busy` (`Q17 seq 3`).
    fresh_screen: bool,
    /// Rule P's verdict: a live process of this Card's own Harness sits on this Card's verified
    /// pane. Without it the pane's title is a painting of a room nobody is in — the `✳` or
    /// spinner a `claude` left behind when its process exited testifies to **nothing** (criterion
    /// 10), and neither WORKING nor IDLE may act.
    live_agent: bool,
}

impl SurfaceVerdict {
    /// The pick that may act at all: `None` when nothing matched, and for a matched
    /// `skip_state_update` rule, which by herdr's own contract changes nothing. Refusing both here
    /// — once, for all three doors — is what keeps "no match is `Unknown`, never `Idle`" (intent
    /// A5) true by construction rather than three times over.
    fn acting(&self) -> Option<RuleMatch> {
        self.pick.filter(|pick| !pick.skip_state_update)
    }

    /// The claim WORKING brings to Rule S's resolution, if any.
    ///
    /// Gated on Rule P's verdict as well as the pick: a spinner title on a pane whose foreground is
    /// now a shell is a painting, not evidence that this agent is working (criterion 10). The
    /// Card's liveness is Rule L's question, answered elsewhere and untouched by this.
    fn claim(&self) -> Option<Claim> {
        if !self.live_agent {
            return None;
        }
        self.acting()
            .is_some_and(|pick| pick.outcome == RuleOutcome::Working)
            .then_some(Claim::Busy)
    }
}

/// Asks the engine about one Card's own pane surface — the only call site, and the only place
/// `ADR-0030`'s channel enters this tick.
///
/// Contributes the all-absent verdict unless both hold:
///
/// 1. the Harness is one the rule engine has files for. The gate is
///    [`probed_by_rules`](crate::screen::probed_by_rules), the very same one the probe plan
///    applies, so a Card is never asked about a screen nothing would read — and never about another
///    Harness's rules (intent A6: a rule file for opencode or omp is escalation material, not a
///    TODO);
/// 2. Rule V verified a pane for it this tick **and that pane is this Card's alone** — Rule V's
///    last word was applied by the caller, before this was ever asked, so a pane two Cards both
///    claim reaches here as `None` and one dialog can never speak for two Cards.
///
/// The title is read from that pane and no other: a title is the pane's property, written by
/// whichever process drew last, so reading a *rival's* title would be reading a stranger's
/// statement about somebody else's Session.
fn pane_surface_verdict(
    snapshot: &TickSnapshot,
    rules: &RuleSet,
    panes: &PaneIndexes<'_>,
    id: &CardId,
    pane: Option<&VerifiedPane>,
    live_agent: bool,
) -> SurfaceVerdict {
    if crate::screen::probed_by_rules(id.harness) == crate::screen::ReadByRules::No {
        return SurfaceVerdict::default();
    }
    let Some(pane) = pane else {
        return SurfaceVerdict::default();
    };
    let title = panes.titles.get(&pane.pane()).and_then(Option::as_deref);
    let screen = fresh_screen_of(snapshot, pane.pane());
    SurfaceVerdict {
        pick: rules.evaluate(&PaneSurface { title, screen }),
        title_only: rules.evaluate(&PaneSurface {
            title,
            screen: None,
        }),
        fresh_screen: screen.is_some(),
        live_agent,
    }
}

/// The one text this tick read off this pane, or `None`.
///
/// Three absences, all read the same way: nothing read, a reading older than
/// [`SCREEN_VALIDITY_MILLIS`] — a screen is *what is visible now* and nothing else, and the
/// exclusion happens **before** evaluation, so a dismissed dialog can never be matched at all —
/// and two fresh readings of one pane that disagree, which is the same defect a contradictory
/// `cwd` is and answered the same way: this channel says nothing, because a disagreement is not a
/// claim. Consumed as a set, so the order the shell handed the readings in is invisible.
fn fresh_screen_of<'a>(snapshot: &'a TickSnapshot, pane: PaneId) -> Option<&'a str> {
    let mut seen: Option<&'a str> = None;
    for observed in &snapshot.screens {
        if observed.pane != pane || !is_fresh(snapshot.now, observed.at, SCREEN_VALIDITY_MILLIS) {
            continue;
        }
        match seen {
            None => seen = Some(&observed.text),
            Some(existing) if existing == observed.text => {}
            Some(_) => return None,
        }
    }
    seen
}

/// The title per pane as this tick observed it, `None` where its own observations disagree — the
/// same contradiction discipline [`pane_workspace_index`] applies to a workspace, and for the same
/// reason: this is a badge-shaped fact about a pane, not an action target, so a disagreement
/// silences the fact rather than disqualifying the pane.
fn pane_title_index(panes: &[PaneObservation]) -> BTreeMap<PaneId, Option<String>> {
    let mut index: BTreeMap<PaneId, Option<String>> = BTreeMap::new();
    for observed in panes {
        index
            .entry(observed.pane)
            .and_modify(|known| {
                if known.as_deref() != observed.pane_title.as_deref() {
                    *known = None;
                }
            })
            .or_insert_with(|| observed.pane_title.clone());
    }
    index
}

/// Rule Tl's two **post-resolution** transforms, applied to every Card in the tick, and the only
/// place a pane's surface may still change a state: the IDLE transform on a stale reported
/// `Busy`, the BLOCKED one on an eligible `Unknown` (`ADR-0030`).
///
/// Both read the verdict Rule S itself saw, and both run **after Rule V's last word dropped a
/// pane two Cards both claim** — that ordering is the rule's own safety property, the one
/// `ADR-0013` established for the retired matcher: run before it, one dialog drawn in a contested
/// pane would summon a human twice on the strength of one question asked once, and one `✳` on
/// such a pane would end the `Busy` of two Cards at once. Neither transform has a special case
/// for it, because a contested Card's `pane` is already `None` where they both look.
fn apply_pane_surface(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    facts: &mut BTreeMap<CardId, CardFacts>,
) {
    for (id, fact) in facts.iter_mut() {
        let (state, reason) = title_ends_stale_busy(
            snapshot.now,
            events,
            id,
            fact.state,
            fact.reason,
            fact.surface,
        );
        fact.state = state;
        fact.reason = reason;
        let (state, reason) =
            screen_corroborated(fact.pane.as_ref(), fact.state, fact.reason, fact.surface);
        fact.state = state;
        fact.reason = reason;
    }
}

/// The **cause** of each Waiting Card (`ADR-0035`, Q1 (a)), once its state is final: the hook
/// transition's own cause when the Card is Waiting by that hook's fresh attention claim, the
/// picked screen rule's `word` when it is Waiting by Rule Tl's BLOCKED transform, and nothing
/// otherwise — a Waiting raised by another source, or by an event that names no cause, reads the
/// plain state word rather than a guessed one. Every other state carries none.
fn attach_causes(now: Timestamp, events: &FoldedEvents, facts: &mut BTreeMap<CardId, CardFacts>) {
    for (id, fact) in facts.iter_mut() {
        fact.cause = match fact.state {
            CardState::Waiting => match fact.reason {
                StateReason::ScreenCorroborated => fact.surface.acting().and_then(|pick| pick.word),
                StateReason::SignalsAgree
                | StateReason::ReportOutranksCorroboration
                | StateReason::NoLiveProcess
                | StateReason::JustSpawned { .. }
                | StateReason::NeverSignalled
                | StateReason::NoSignal { .. }
                | StateReason::SupersededByUnreadableEvent
                | StateReason::SourcesDisagree
                | StateReason::AttentionUncorroborated
                | StateReason::ReachDegraded { .. }
                | StateReason::HarnessNotObserved
                | StateReason::TitleEndsStaleBusy
                | StateReason::RequestRefused => {
                    if matches!(hook_claim(now, events, id), Some(Claim::Waiting)) {
                        events
                            .session(id)
                            .and_then(|folded| folded.last_transition())
                            .and_then(|transition| transition.cause)
                    } else {
                        None
                    }
                }
            },
            CardState::Dead
            | CardState::Busy
            | CardState::Idle
            | CardState::Unknown
            | CardState::Done => None,
        };
    }
}

/// Rule Tl's **BLOCKED** transform — the screen channel corroboring a silence (`ADR-0013`,
/// re-voiced as one of Rule Tl's two transforms by `ADR-0030`): `Unknown` ⇒ `Waiting` when the
/// engine picked BLOCKED over this Card's own pane surface, and **nothing else, ever**.
///
/// Five gates, in this order:
///
/// 1. the state Rule S produced is [`CardState::Unknown`] — matched exhaustively, so a new state
///    must decide for itself whether a screen may move it, and today the answer for every other
///    state is no;
/// 2. that `Unknown` is a **silence** rather than a live disagreement: a screen fills silence, it
///    neither outranks a report nor breaks a tie between two, so
///    [`StateReason::SourcesDisagree`] is declined (see below) while every other cause of
///    `Unknown` is corroborable;
/// 3. Rule V verified a pane for it this tick, and that pane is its alone (a screen belongs to a
///    pane, and a pane agentlemancer cannot place belongs to nobody);
/// 4. the verdict rests on a **fresh** reading of *that* pane — the first, screenless pass may
///    corroborate a WORKING pick and nothing else (`Q17 seq 3`);
/// 5. the engine's acting pick is `RuleOutcome::Blocked` **on the screen channel**: a permission
///    dialog drawn in the pane, not a title that merely mentions one. `PermissionRequest` stays
///    the Waiting authority (intent A5), so the screen channel may lift a silence into Waiting and
///    may never outrank or replace a report.
///
/// Any gate failing returns `(state, reason)` **untouched**. That is the whole of "absence proves
/// nothing": there is no arm here that produces a state, a reason, or a downgrade from *not*
/// matching.
///
/// # Why [`StateReason::SourcesDisagree`] is declined
///
/// That reason is not "nothing was heard"; it is *two fresh claims of equal standing contradicting
/// each other*, which Rule S refuses to tie-break (prime directive: never a default). Promoting it
/// to `Waiting · screen` would answer the tie with a third, weaker source and erase the
/// disagreement from the only surface a user can see it on — the Card would read as settled when
/// the whole point is that it is not. So the disagreement survives the screen, exactly as it
/// survives everything else.
fn screen_corroborated(
    pane: Option<&VerifiedPane>,
    state: CardState,
    reason: StateReason,
    verdict: SurfaceVerdict,
) -> (CardState, StateReason) {
    match state {
        CardState::Unknown => {}
        CardState::Dead
        | CardState::Busy
        | CardState::Waiting
        | CardState::Idle
        | CardState::Done => {
            return (state, reason);
        }
    }
    // Exhaustive, no `_` arm: a new reason for `Unknown` must decide for itself whether it is a
    // silence a screen may fill or a statement a screen may not answer.
    match reason {
        // Two declines, for two reasons. `SourcesDisagree` is not "nothing was heard" but two fresh
        // claims of equal standing contradicting each other, and a screen must not answer that tie.
        // Rule Tl's IDLE transform mints `TitleEndsStaleBusy` beside `Idle` alone, so an `Unknown`
        // carrying it is not a state this build produces — and if one ever did, a screen would be
        // answering a decision already taken, not filling a silence.
        // Rule Tr's `RequestRefused` likewise stands beside `Idle` alone, and runs after this.
        StateReason::SourcesDisagree
        | StateReason::TitleEndsStaleBusy
        | StateReason::RequestRefused => return (state, reason),
        StateReason::SignalsAgree
        | StateReason::ReportOutranksCorroboration
        | StateReason::NoLiveProcess
        | StateReason::JustSpawned { .. }
        | StateReason::NeverSignalled
        | StateReason::NoSignal { .. }
        | StateReason::SupersededByUnreadableEvent
        | StateReason::AttentionUncorroborated
        | StateReason::ReachDegraded { .. }
        | StateReason::HarnessNotObserved
        | StateReason::ScreenCorroborated => {}
    }
    if blocked_on_own_screen(pane, verdict) {
        (CardState::Waiting, StateReason::ScreenCorroborated)
    } else {
        (state, reason)
    }
}

/// Whether a Card's own verified pane shows a dialog: Rule V verified the pane, a fresh reading of
/// it stands in the verdict, and the engine's acting pick is `Blocked` on the screen channel —
/// Rule Tl's BLOCKED surface. The one definition both readers use: Rule Tl's BLOCKED transform
/// lifts an `Unknown` on it, and Rule Tr declines on it whatever raised the Waiting (review F-1).
fn blocked_on_own_screen(pane: Option<&VerifiedPane>, verdict: SurfaceVerdict) -> bool {
    // A screen belongs to a pane, and the verdict was only ever computed for one.
    pane.is_some()
        && verdict.fresh_screen
        && verdict.acting().is_some_and(|pick| {
            pick.outcome == RuleOutcome::Blocked && pick.channel == Channel::Screen
        })
}

/// Rule Tl's **IDLE** transform (`ADR-0030`) — the one thing a non-hook signal may do to a
/// report, bounded to one sentence: a `Busy` the hooks *reported*, whose Session's newest event
/// of any kind is at least [`TITLE_STALE_BUSY_MILLIS`] old, whose title says idle and whose fresh
/// screen does not outrank it with another pick, with a live Claude process still on it, reads
/// `Idle` with [`StateReason::TitleEndsStaleBusy`]. Never `Done` — that is Rule Dn's question about
/// the operator, and a turn that ended silently is the interrupt the operator was standing at.
///
/// Every gate exists because the alternative was a lie the old code told:
///
/// - the reported-`Busy` gate is what keeps this a *correction* and not a second opinion: a
///   `Busy` this build only corroborated, or a `Waiting`/`Idle`/`Unknown`, is left exactly as it
///   was (a live `PermissionRequest` outranks a prompt box on screen, whatever the title says);
/// - the window is measured from the newest event of **any kind**, selected by greatest
///   [`crate::events_fold::DeliveryIndex`] and aged by its own stamp alone — a
///   future stamp is never stale, and an unrecognized event that arrived afterwards is exactly
///   the silence this window asks about;
/// - the pick over title and screen together and the pick over the title alone must both be
///   idle, so a screen showing a live turn outranks a `✳` title that Claude Code repaints within a
///   few hundred ms of the interrupt anyway, and a screen's idle prompt box alone, under a title
///   that says nothing, ends nothing;
/// - a live process must sit on the pane: a title that outlived the program which set it
///   testifies to nothing (criterion 10);
/// - a fresh screen must have been read: the screenless first pass may end no state whatever the
///   title says.
///
/// A genuinely new `Finished` arriving afterwards raises `Done` like any other (`Q5 seq 2`) —
/// this transform withdraws nothing, and marks nothing seen.
fn title_ends_stale_busy(
    now: Timestamp,
    events: &FoldedEvents,
    id: &CardId,
    state: CardState,
    reason: StateReason,
    verdict: SurfaceVerdict,
) -> (CardState, StateReason) {
    match state {
        CardState::Busy => {}
        CardState::Dead
        | CardState::Waiting
        | CardState::Unknown
        | CardState::Idle
        | CardState::Done => {
            return (state, reason);
        }
    }
    // Only a `Busy` a hook actually reported. `hook_claim` is the same read Rule S resolved with,
    // so a Busy that survived on corroboration alone — including this channel's own WORKING claim
    // — is not a report this transform may end.
    if hook_claim(now, events, id) != Some(Claim::Busy) {
        return (state, reason);
    }
    if !verdict.live_agent || !verdict.fresh_screen {
        return (state, reason);
    }
    let idle = |pick: Option<RuleMatch>| {
        pick.is_some_and(|pick| !pick.skip_state_update && pick.outcome == RuleOutcome::Idle)
    };
    if !idle(verdict.pick) || !idle(verdict.title_only) {
        return (state, reason);
    }
    // The window, from the newest event of any kind — selected by delivery position, aged by its
    // own stamp. Saturating, so a stamp from the future yields a negative age and is never stale.
    let Some(folded) = events.session(id) else {
        return (state, reason);
    };
    if now.saturating_millis_since(folded.last_seen_at()) < TITLE_STALE_BUSY_MILLIS {
        return (state, reason);
    }
    (CardState::Idle, StateReason::TitleEndsStaleBusy)
}

/// What Rule Tr (`apply_refusals`) read for one Claude Code Card this tick, and what it did —
/// kept beside the Card so `gentle doctor --explain` can print both facts and the gate that declined
/// without a second evaluation (`ADR-0040`). Facts only: stamps and pids, never a transcript's or
/// a status file's text (`ADR-0026`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusalReading {
    /// The stamp of the transcript's refusal ending ([`Evidence::RefusalEndedTurn`]), when the
    /// Session's transcript ends with one.
    pub refused_at: Option<Timestamp>,
    /// Every status file of the Session that says `idle` ([`Evidence::IdleSince`]): its pid and
    /// its `statusUpdatedAt`, in pid order.
    pub idle_since: Vec<(Pid, Timestamp)>,
    /// Whether Rule Tr applied, or the first of its gates that declined.
    pub verdict: RuleTrVerdict,
}

/// Rule Tr's answer for one Card: applied, or the first gate that declined (`ADR-0040`). A
/// declining gate left the Card's `(state, reason)` exactly as Rule S and Rule Tl produced it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleTrVerdict {
    /// Every gate held: the Card reads `Idle` with [`StateReason::RequestRefused`].
    Applied,
    /// G1: Rule L found no live process for the Session.
    NotAlive,
    /// G2: the Session's newest transition is not an attention request with nothing unreadable
    /// after it, or the Card does not read that request's hook `Waiting` or its lapsed
    /// `Unknown · no signal` (a `Waiting · screen` is never ended).
    NoUnansweredRequest,
    /// G2: the Card's own verified pane has a fresh screen whose acting pick is a dialog (Rule
    /// Tl's BLOCKED surface) — positive evidence the request is still on screen, whatever raised
    /// the Waiting (review F-1).
    DialogOnScreen,
    /// G3: the transcript's refusal ending is absent, not strictly later than the Session's
    /// newest event, or not fresh (Rule F: a future stamp fails too).
    NoRefusalAfterNewestEvent,
    /// G4: some live process of the Session has no status file saying `idle` after the newest
    /// event — a status file still `waiting`, unreadable, or missing — or no live pid is known.
    NotEveryLiveProcessIdle,
    /// G4: a pid Rule L counts for the Session is, in this tick's process table, not positively
    /// Claude Code's — held by another Harness's process, by an unattributed helper, or by no
    /// process at all — so a status file retained past its own process proves nothing about the
    /// Session (review F-2; Rule L's liveness is unchanged).
    ProcessNotClaudeCode,
}

/// Rule Tr — **a refusal Claude Code recorded** (`ADR-0040`): the one way a Waiting no hook
/// ended may end. Hooks raise Waiting (and Rule Tl's BLOCKED transform lifts an `Unknown` to it);
/// Claude Code's own transcript and status file **together** may end the one a refusal leaves,
/// because no Claude Code hook fires when the operator dismisses a permission dialog.
///
/// Runs after Rule Tl's two transforms and before Rule Dn and `attach_causes`. Four gates, in
/// this order, each declining with `(state, reason)` untouched:
///
/// 1. **G1** — the Card is Claude Code's and Rule L found it alive;
/// 2. **G2** — its newest transition is `AttentionRequested` with no unrecognized event after it,
///    and the Card reads `Waiting` by a hook (not [`StateReason::ScreenCorroborated`]) or
///    `Unknown` · [`StateReason::NoSignal`], the same request after its
///    [`ATTENTION_VALIDITY_MILLIS`] lapsed; and its own verified pane's fresh screen does **not**
///    show a dialog ([`blocked_on_own_screen`], Rule Tl's BLOCKED surface) — a dialog drawn on
///    the pane keeps the Waiting whether a hook or the screen raised it;
/// 3. **G3** — the transcript's [`Evidence::RefusalEndedTurn`] is stamped strictly later than
///    the Session's newest event of any kind and is fresh in [`STATE_SIGNAL_VALIDITY_MILLIS`];
/// 4. **G4** — **every** pid Rule L counts for the Session ([`rule_tr_live_pids`]) is positively
///    a Claude Code process in this tick's process table (every row with that pid attributed to
///    Claude Code — never another Harness, an unattributed helper or no row), and has an
///    [`Evidence::IdleSince`] stamped strictly later than that event and fresh; at least one such
///    pid is known, and no status file this tick could not read names a pid the process table
///    shows. A status file still saying `waiting` (a queued subagent dialog, run 9), an unreadable
///    one, none at all, or one whose pid now belongs to something else keeps the Waiting.
///
/// The stamps are compared only to **refuse**; no event is reordered. The result is `Idle`, never
/// `Done` (Rule Dn declines [`StateReason::RequestRefused`]), and it lasts while both stamps stay
/// fresh — the window a `Stop` gets — because G2 accepts the lapsed `Unknown`.
fn apply_refusals(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    liveness: &BTreeMap<CardId, Liveness>,
    facts: &mut BTreeMap<CardId, CardFacts>,
) -> BTreeMap<CardId, RefusalReading> {
    let mut readings = BTreeMap::new();
    for (id, fact) in facts.iter_mut() {
        if id.harness != HarnessKind::ClaudeCode {
            continue;
        }
        let (refused_at, idle_since) = refusal_facts(snapshot, id);
        let verdict = rule_tr_verdict(
            snapshot,
            events,
            canonical_panes,
            id,
            fact,
            liveness.get(id),
            (refused_at, &idle_since),
        );
        if verdict == RuleTrVerdict::Applied {
            fact.state = CardState::Idle;
            fact.reason = StateReason::RequestRefused;
        }
        readings.insert(
            id.clone(),
            RefusalReading {
                refused_at,
                idle_since,
                verdict,
            },
        );
    }
    readings
}

/// The two literal readings Rule Tr weighs for one Session: the newest refusal-ending stamp, and
/// every `idle` status file's pid and stamp (sorted, deduplicated).
fn refusal_facts(
    snapshot: &TickSnapshot,
    id: &CardId,
) -> (Option<Timestamp>, Vec<(Pid, Timestamp)>) {
    let mut refused_at: Option<Timestamp> = None;
    let mut idle_since = Vec::new();
    for obs in &snapshot.programs {
        if obs.harness != id.harness {
            continue;
        }
        for signal in &obs.signals {
            if signal.session != id.session {
                continue;
            }
            let Some(at) = signal.observed_at else {
                continue;
            };
            match signal.evidence {
                Evidence::RefusalEndedTurn => refused_at = refused_at.max(Some(at)),
                Evidence::IdleSince { pid } => idle_since.push((pid, at)),
                Evidence::Process { .. } | Evidence::Activity(_) | Evidence::Touched => {}
            }
        }
    }
    idle_since.sort();
    idle_since.dedup();
    (refused_at, idle_since)
}

/// Rule Tr's four gates for one Card, in order ([`apply_refusals`]). The live pids are asked for
/// only once G3 held, so a Card nothing was refused on costs no process-table walk.
fn rule_tr_verdict(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    fact: &CardFacts,
    liveness: Option<&Liveness>,
    (refused_at, idle_since): (Option<Timestamp>, &[(Pid, Timestamp)]),
) -> RuleTrVerdict {
    // G1.
    let Some(liveness) = liveness.filter(|live| live.alive()) else {
        return RuleTrVerdict::NotAlive;
    };
    // G2.
    let Some(folded) = events.session(id) else {
        return RuleTrVerdict::NoUnansweredRequest;
    };
    let request_is_newest = folded.last_transition().is_some_and(|transition| {
        transition.kind == TransitionKind::AttentionRequested
            && !folded.unrecognized_after(transition.position)
    });
    let pending = match fact.state {
        CardState::Waiting => fact.reason != StateReason::ScreenCorroborated,
        CardState::Unknown => matches!(fact.reason, StateReason::NoSignal { .. }),
        CardState::Dead | CardState::Busy | CardState::Idle | CardState::Done => false,
    };
    if !request_is_newest || !pending {
        return RuleTrVerdict::NoUnansweredRequest;
    }
    // A dialog drawn on the Card's own pane is positive evidence the request still stands — it
    // keeps a hook's Waiting exactly as it keeps a screen's (review F-1).
    if blocked_on_own_screen(fact.pane.as_ref(), fact.surface) {
        return RuleTrVerdict::DialogOnScreen;
    }
    // G3. Strictly later than the newest event of any kind, and fresh under Rule F.
    let newest = folded.last_seen_at();
    let recorded_after =
        |at: Timestamp| at > newest && is_fresh(snapshot.now, at, STATE_SIGNAL_VALIDITY_MILLIS);
    if !refused_at.is_some_and(recorded_after) {
        return RuleTrVerdict::NoRefusalAfterNewestEvent;
    }
    // G4. Per live pid, so a live process whose status file is missing or unreadable — which
    // yields no `IdleSince` at all — fails the gate rather than going unnoticed.
    let live_pids = rule_tr_live_pids(snapshot, events, canonical_panes, id, liveness);
    // Every supporting pid must be positively this Harness's process this tick: Rule L counts a
    // status file's pid wherever the process table shows that pid, which keeps a Card alive
    // conservatively but proves nothing about Idle when the pid now belongs to another Harness or
    // an unattributed helper (review F-2). None is filtered away — one such pid declines.
    let positively_ours = |pid: &Pid| {
        let mut rows = snapshot
            .processes
            .iter()
            .filter(|process| process.pid == *pid)
            .peekable();
        rows.peek().is_some() && rows.all(|process| process.harness == Some(id.harness))
    };
    if !live_pids.iter().all(positively_ours) {
        return RuleTrVerdict::ProcessNotClaudeCode;
    }
    let every_live_pid_idle = !live_pids.is_empty()
        && live_pids.iter().all(|pid| {
            idle_since
                .iter()
                .any(|(idle_pid, at)| idle_pid == pid && recorded_after(*at))
        });
    if !every_live_pid_idle || unreadable_status_file_names_a_live_pid(snapshot, id.harness) {
        return RuleTrVerdict::NotEveryLiveProcessIdle;
    }
    RuleTrVerdict::Applied
}

/// Every pid Rule L counts for the Card: each pid an L1 link names (a status file's own pid, or a
/// process whose `argv` names the Session) and, when L2's occupied pane kept it alive, each
/// process of this Harness on that pane's tty. A live process whose status file could not be read
/// names no L1 link, but still sits on its pane.
fn rule_tr_live_pids(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    liveness: &Liveness,
) -> BTreeSet<Pid> {
    let mut pids: BTreeSet<Pid> =
        confirmed_pid_links(snapshot.now, &snapshot.programs, id, &snapshot.processes)
            .iter()
            .map(|link| link.pid)
            .collect();
    if liveness.occupied_pane
        && let Some((_, facts)) = hook_pane(snapshot.now, events, canonical_panes, id)
        && let Some(tty) = facts.tty.as_ref()
    {
        pids.extend(
            snapshot
                .processes
                .iter()
                .filter(|process| {
                    process.tty.as_ref() == Some(tty) && process.harness == Some(id.harness)
                })
                .map(|process| process.pid),
        );
    }
    pids
}

/// Whether a status file (`<pid>.json`) this Harness's observation could not read names a pid
/// this tick's process table shows. Such a file carries no Session, so it cannot be ruled out as
/// one of this Card's live processes — and Rule Tr refuses rather than guess it is someone else's.
fn unreadable_status_file_names_a_live_pid(snapshot: &TickSnapshot, harness: HarnessKind) -> bool {
    snapshot
        .programs
        .iter()
        .filter(|obs| obs.harness == harness)
        .flat_map(|obs| &obs.skipped)
        .filter(|skip| skip.path.extension().and_then(std::ffi::OsStr::to_str) == Some("json"))
        .filter_map(|skip| skip.path.file_stem()?.to_str()?.parse::<u32>().ok())
        .any(|pid| {
            snapshot
                .processes
                .iter()
                .any(|process| process.pid == Pid::new(pid))
        })
}

/// Rule Dn — **Done**: an `Idle` Card whose turn-end edge nobody has looked at since reads `Done`,
/// and a `Done` the operator looks at clears to `Idle` and is marked seen (`ADR-0029`).
///
/// Runs **last**, after every rule that can produce an `Idle` (Rule S, Rule Tl's IDLE transform,
/// Rule Tr) and after Rule Tl, and that ordering is the rule itself: `Done` is not a competing
/// claim about the agent, it is a statement about the *operator's attention* layered onto the
/// state the state rules settled. Three gates, each of which declines with nothing written:
///
/// 1. the state is `Idle` — and not the `Idle` Rule Tl's IDLE transform or Rule Tr produced: a turn
///    ended by a title, or refused by the operator, is not a turn that ended, so
///    [`StateReason::TitleEndsStaleBusy`] and [`StateReason::RequestRefused`] decline;
/// 2. the Session's fold carries a **turn-end edge** ([`FoldedSession::turn_end`] — the first
///    `Finished` of its trailing run, which is what makes Claude's 60-second `idle_prompt` nag and
///    opencode's doubled idle one edge, stamped by the real turn's end). An aborted or errored turn
///    folds as [`TransitionKind::TurnErrored`] rather than `Finished` and so has no edge at all
///    (criterion 41);
/// 3. that edge is **unseen** — [`edge_is_unseen`].
///
/// A `Done` is cleared only by **attendance** this tick — a completed Jump or a read
/// ([`Reach::is_attendance`], `ADR-0041`). The focused pane no longer clears it: `list-clients`
/// keeps naming a pane after the window loses OS focus (`ADR-0029`, A-Q21), so a focus clear read
/// "looked at" from a window nobody was looking at. A clear writes the seen mark **forward** —
/// the maximum of the existing mark, this tick's `now`, and the cleared edge's own stamp, so an edge
/// a reporter stamped ahead of the clock stays cleared by a later look (Q7 seq 3) — and it is the
/// only write this function, or `reconcile`, ever makes to that map. Nothing here removes, regresses
/// or prunes a mark, not even for a Card absent this tick, so the shell's two-pass tick cannot undo a
/// clear and a cleared edge stays cleared.
///
/// The [`StateReason`] beside a `Done` is the one the `Idle` resolution produced: `Done` adds a fact
/// about attention, not a new derivation, and `ADR-0029` mints no new reason for it.
fn derive_done(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    tracking: &mut TrackingState,
    facts: &mut BTreeMap<CardId, CardFacts>,
) {
    let attended: BTreeSet<&CardId> = snapshot
        .attended
        .iter()
        .filter(|reached| reached.by.is_attendance())
        .map(|reached| &reached.card)
        .collect();
    for (id, fact) in facts.iter_mut() {
        if fact.state != CardState::Idle
            || matches!(
                fact.reason,
                StateReason::TitleEndsStaleBusy | StateReason::RequestRefused
            )
        {
            continue;
        }
        let Some(edge) = events.session(id).and_then(FoldedSession::turn_end) else {
            continue;
        };
        if !edge_is_unseen(snapshot, tracking, id, edge) {
            continue;
        }
        if attended.contains(&id) {
            // Only ever ahead of what was there: the unseen test above is what makes this maximum a
            // strict move, so a clear is the one thing here that can flip `changed`.
            let cleared = tracking
                .seen(id)
                .unwrap_or(snapshot.now)
                .max(snapshot.now)
                .max(edge.at);
            tracking.seen.insert(id.clone(), cleared);
        } else {
            fact.state = CardState::Done;
        }
    }
}

/// Whether one turn-end edge is **unseen** (`ADR-0029`, Q8/Q9 seq 3). The seen test has two arms
/// rather than one comparison because the quantities they compare are not comparable:
///
/// - **a Card with a seen mark** — the stamp test. Unseen exactly when the mark predates the edge's
///   own `at`. A mark is a wall-clock instant and a delivery position is not, so one is never weighed
///   against the other and a watermark this process captured never overrides a mark.
/// - **a Card with no mark** — the restart arm. `Some(map)` says the shell captured its delivery
///   positions after the initial backfill, so an edge at or below this Session's own entry is one
///   this process delivered before agentlemancer could look: *seen*. A later one — or a Session the map
///   does not mention, whose first delivery is therefore since — is *unseen*. Positions are
///   per-Session counters, so an entry is read for its own Card and never compared across Sessions.
///   `None` means no watermark was captured and nothing can be told delivered from new: the honest
///   answer is *seen*, the reading an absent mark already has (A4), so a first tick shows no flood.
///   The accepted limit is that a never-cleared Session's pending `Done` reads seen across a restart
///   — it under-shows, and never fabricates.
fn edge_is_unseen(
    snapshot: &TickSnapshot,
    tracking: &TrackingState,
    id: &CardId,
    edge: TurnEnd,
) -> bool {
    if let Some(mark) = tracking.seen(id) {
        return mark < edge.at;
    }
    snapshot
        .delivery_watermark
        .as_ref()
        .is_some_and(|watermark| {
            watermark
                .get(id)
                .is_none_or(|delivered| edge.position > *delivered)
        })
}

/// Rule Dt — **Detached**: whether this Session is alive with no terminal of its own (ADR-0006).
///
/// All three from *this* snapshot:
///
/// 1. Rule L granted liveness through **L1 only** — a pid the Session's own harness named and the
///    OS confirms. A Session alive through L2's occupied pane is by definition in a pane.
/// 2. **Every** process confirming one of those pids carries
///    [`ProcessObservation::tty`](crate::ports::ProcessObservation::tty) `None`. One pid with a
///    tty means the Session is somewhere, and the badge would be a lie about the other half.
/// 3. Rule V minted no [`VerifiedPane`]. With a pane there is nothing to refuse and nothing to
///    explain — Jump simply works.
///
/// A **badge, never a state**: nothing here touches [`CardState`]. What it changes is which
/// refusal Jump and Call answer with — [`RefusalReason::Detached`](crate::plan::RefusalReason)
/// rather than the "the next tick may verify it" refusal, which is a promise no tick can keep for
/// a process that has no controlling terminal (the `be5f7a9e` defect, ADR-0006).
fn is_detached(
    links: &BTreeSet<PidLink>,
    processes: &[ProcessObservation],
    liveness: &Liveness,
    pane: Option<&VerifiedPane>,
) -> bool {
    if liveness.occupied_pane || links.is_empty() || pane.is_some() {
        return false;
    }
    // Every *confirming* observation, not merely one of them: a pid the process table reports
    // twice (two rows, one with a tty) is not detached.
    processes
        .iter()
        .filter(|process| links.iter().any(|link| link.pid == process.pid))
        .all(|process| process.tty.is_none())
}

/// Rule C — **Contested**: the panes this tick found more than one running process for this one
/// Session in (CONTEXT.md "Contested").
///
/// Card = Session is 1:1 *inside* agentlemancer. The world can disagree, and on 2026-08-09 it did: two
/// `opencode --session <id>` processes, one Session, panes 8 and 9. Every rule above answers that
/// world honestly and none of them *says* it — Rule V mints no pane (two candidate ttys, and
/// `single(...)` refuses), so Jump answered "the next tick may verify one", a promise no tick can
/// keep while both run, and Slay answered "this tick cannot identify exactly one process", which
/// is true and reads like a transient failure. The fact reconcile holds precisely — *there are
/// two of them, here and here* — reached no surface at all.
///
/// The condition, from this snapshot alone:
///
/// 1. Take every process whose
///    [`names_session`](crate::ports::ProcessObservation::names_session) is this Card — the argv
///    channel (`ADR-0002`'s 2026-08-09 addendum), which is the only signal family that ties a
///    *process* to a *Session* rather than to a harness.
/// 2. Place each one: its tty, through the same [`single_pane_on_tty`] every other rule uses.
/// 3. **More than one distinct pane** is the answer; anything less is empty.
///
/// **Why panes and not processes.** A runtime that forks — a supervisor and its worker sharing one
/// command line inside one pane — is two rows in `ps` and one agent on screen, and calling that
/// contested would be a fabrication. Two *panes* cannot be that: they are two terminals, in two
/// places, each running an invocation of this Session. The narrowing is deliberate and it costs a
/// named case: two bodies neither of which this tick could place (an unreadable pane list, or a
/// tty two panes share) are not badged, and read exactly as they did before this rule existed.
///
/// **Observation, not guess.** Nothing here infers, weighs, or resolves: the process table said
/// how each process was invoked and the mux said where each tty is. It is also purely additive —
/// no state, no pane, no liveness is changed by it (a contested Session is alive, which Rule L
/// already knew from the same processes).
fn contested_panes(
    processes: &[ProcessObservation],
    programs: &[HarnessObservation],
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
) -> Option<Contested> {
    // Only the argv claims the fd channel has not overridden: a process whose file proves it
    // now holds another Session is not one of this Session's bodies.
    let fd_owners = omp_fd_owners(id.harness, programs);
    let placed: BTreeSet<PaneId> = processes
        .iter()
        .filter(|process| process.names_session.as_ref() == Some(id))
        .filter(|process| !argv_claim_overridden(&fd_owners, process, id))
        // `Some(tty)`, as in every pane-to-process join: a process on no tty is in no pane, and
        // being alive somewhere is not being somewhere the user can be sent.
        .filter_map(|process| process.tty.as_ref())
        .filter_map(|tty| single_pane_on_tty(tty, canonical_panes))
        .collect();
    // `placed` is a `BTreeSet`, so this is already Rule C's own ascending order — `Contested`'s
    // `first`/`second`/`rest` split makes the "more than one" this rule exists to state
    // unrepresentable any other way (M11).
    let mut placed = placed.into_iter();
    let first = placed.next()?;
    let second = placed.next()?;
    Some(Contested {
        first,
        second,
        rest: placed.collect(),
    })
}

/// Rule W — the **Shadowrealm badge**: whether this Card's own verified pane sits, *in this
/// tick's snapshot*, in the workspace [`SHADOWREALM_WORKSPACE`] names.
///
/// An observation, and nothing remembered (`ADR-0009`'s 2026-08-10 addendum): there is no
/// shell-remembered tab to compare against any more, no adoption, and no title read back. Two
/// ways to answer `false`, both honest absences rather than claims: the Card has no pane verified
/// this tick, or the tick's own observations disagree about which workspace that pane's window is
/// in ([`pane_workspace_index`] answers `None` there, exactly as [`pane_facts_index`] does for a
/// contradictory `cwd`).
///
/// A badge, never a state: nothing here touches [`CardState`], and a Card in the Shadowrealm
/// keeps whatever state its own signals derived (CONTEXT.md "Shadowrealm").
fn in_shadowrealm(
    workspaces: &BTreeMap<PaneId, Option<String>>,
    pane: Option<&VerifiedPane>,
) -> bool {
    let Some(pane) = pane else {
        return false;
    };
    workspaces.get(&pane.pane()).and_then(Option::as_deref) == Some(SHADOWREALM_WORKSPACE)
}

/// Which workspace each pane's window was observed in this tick, `None` where this tick's own
/// observations of one pane disagree.
///
/// Kept apart from [`pane_facts_index`] deliberately: that index's `None` *drops the pane as an
/// action target*, and a disagreement about a pane's workspace is not a reason to refuse to Jump
/// to it — it is only a reason not to badge it. Same contradiction discipline, narrower
/// consequence.
fn pane_workspace_index(panes: &[PaneObservation]) -> BTreeMap<PaneId, Option<String>> {
    let mut index: BTreeMap<PaneId, Option<String>> = BTreeMap::new();
    for observed in panes {
        index
            .entry(observed.pane)
            .and_modify(|known| {
                if known.as_deref() != Some(observed.workspace.as_str()) {
                    *known = None;
                }
            })
            .or_insert_with(|| Some(observed.workspace.clone()));
    }
    index
}

/// This tick's panes, indexed the ways `build_card_facts` needs them.
///
/// One value rather than several parameters because they are views of one thing — the tick's own
/// pane observations, contradiction-resolved — and because they are only ever built and passed
/// together (`reconcile` builds all three from `snapshot.panes` in the same breath).
struct PaneIndexes<'a> {
    /// `cwd` and `tty` per pane, `None` where this tick's observations of one pane disagree.
    facts: &'a BTreeMap<PaneId, Option<PaneFacts>>,
    /// The workspace per pane, `None` on the same kind of disagreement — Rule W's only input.
    workspaces: &'a BTreeMap<PaneId, Option<String>>,
    /// The title per pane, `None` on the same kind of disagreement — Rule Tl's only input.
    titles: &'a BTreeMap<PaneId, Option<String>>,
}

/// Rule V's answer for one Card: the pane it is in, the pid links that answer was built from, and
/// Rule V's last word on that pane.
///
/// Carried as one value because `reconcile` now computes Rule V for **every** tracked Card in one
/// pass before any Card's facts are built — "does this pane belong to this Card alone?" is a
/// question about two Cards at once, and Rule Tl must be able to ask it before it reads a title
/// or a screen, not after. `links` rides along because both halves are derived from it and
/// computing them twice for a Card would be pure waste.
///
/// The last word is a flag beside the pane rather than an erasure of it, because it takes away a
/// *target* and nothing else: [`RuleV::target`] is what Rule P, Rule Tl and the Card's own pane
/// read, while Rule W's Shadowrealm badge and Rule Dt's detachment keep reading the pane Rule V
/// placed the Card in — exactly as they did when the drop ran after the Card's facts were built.
#[derive(Debug, Clone, Default)]
struct RuleV {
    pane: Option<VerifiedPane>,
    links: BTreeSet<PidLink>,
    /// Another tracked Card's Rule V answer names the same pane ([`drop_contested_panes`]).
    contested: bool,
}

impl RuleV {
    /// The pane this Card alone holds — `None` when Rule V placed it nowhere, or in a pane another
    /// Card claims too. The only pane anything may be aimed at, read, or attributed through.
    fn target(&self) -> Option<&VerifiedPane> {
        self.pane.as_ref().filter(|_| !self.contested)
    }
}

/// Rule V: where this Session is, as this tick's own evidence says.
fn rule_v(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    id: &CardId,
    liveness: &Liveness,
) -> RuleV {
    let links = confirmed_pid_links(snapshot.now, &snapshot.programs, id, &snapshot.processes);
    if !liveness.alive() {
        return RuleV {
            pane: None,
            links,
            contested: false,
        };
    }
    // Rule V's "a birth certificate is not a current address" (`ADR-0011`): an `argv`-derived
    // candidate yields the pane to another Session's own current statement about it. The Card
    // keeps every link it has — this takes away a *place*, never a life (Rule L1 reads `links`
    // and is untouched).
    let tty_candidate = c_tty(&links, &snapshot.processes, canonical_panes).filter(|candidate| {
        !links_are_argv_only(&links)
            || !argv_pane_superseded(snapshot, events, canonical_panes, id, candidate.pane)
    });
    // The pane's freshest claimant is the pane's truth, applied to Rule V as it already is to
    // Rule L2 and to revalidation's leg 3: a claim another Session has spoken over is not a
    // target. Without it the switch *back* left both Sessions contesting one pane, and
    // one-pane-one-claimant handed it to neither.
    let hook_candidate = c_hook(snapshot.now, events, canonical_panes, id)
        .filter(|candidate| !outclaimed_on_pane(events, id, candidate.pane))
        // The fd channel's arbitration (F03): a C-hook claim whose pane's tty carries a pid
        // provably owned by a different Session is not this Session's pane.
        .filter(|candidate| {
            canonical_panes
                .get(&candidate.pane)
                .and_then(|facts| facts.as_ref().and_then(|f| f.tty.clone()))
                .is_none_or(|tty| {
                    !omp_hook_fd_arbitrated(&tty, id, &snapshot.processes, &snapshot.programs)
                })
        });
    // Rule V's stale-link revalidation, asked only when there is a stale hook claim to re-earn:
    // a fresh one needs nothing, and no claim leaves nothing to revalidate.
    let revalidated = match hook_candidate {
        Some(candidate) if !candidate.fresh => {
            revalidates_stale_hook(snapshot, events, canonical_panes, id, candidate.pane)
        }
        Some(_) | None => false,
    };
    RuleV {
        pane: verified_pane(snapshot.tick, tty_candidate, hook_candidate, revalidated),
        links,
        contested: false,
    }
}

/// Builds one Card's facts: Rule S's state (or Rule D's fallback), the title and folder the
/// Card's own doc comment describes, the Crypt Rule G places it in, and Rule W's Shadowrealm
/// badge. Rule V's answer arrives from the caller with its last word already said.
///
/// Rule V's target and Rule P's process are read **before** Rule S resolves, because Rule Tl's
/// verdict — the pane-surface pick Rule S weighs as one claim and the two transforms afterwards
/// act on — is derived from exactly those two facts, and must be one verdict rather than two
/// evaluations that could disagree. Rule W and Rule Dt read the pane Rule V placed the Card in,
/// contested or not ([`RuleV`]).
#[expect(
    clippy::too_many_arguments,
    reason = "One per input of the tick, each with its own rule and ADR."
)]
fn build_card_facts(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    tracking: &TrackingState,
    panes: &PaneIndexes<'_>,
    canonical_repos: &BTreeMap<PathBuf, Option<RepoOutcome>>,
    id: &CardId,
    liveness: &Liveness,
    verified: &RuleV,
    rules: &RuleSet,
) -> CardFacts {
    let canonical_panes = panes.facts;
    let pane = verified.target().cloned();

    // Rule P, computed from Rule V's answer: no pane, no process to attribute.
    let agent = attributed_process(
        snapshot.tick,
        canonical_panes,
        &snapshot.processes,
        &snapshot.processes_reach,
        id,
        pane.as_ref(),
    );

    // Rule Tl's verdict, computed once from those two answers and carried on the facts.
    let surface = pane_surface_verdict(snapshot, rules, panes, id, pane.as_ref(), agent.is_some());

    let (state, reason) = if liveness.alive() {
        state_when_alive(
            snapshot.now,
            snapshot,
            events,
            canonical_panes,
            id,
            liveness,
            surface,
        )
    } else {
        state_without_liveness(snapshot, events, canonical_panes, id)
    };

    let native_title =
        distinct_listing_value(&snapshot.programs, id, |listing| listing.title.clone())
            .unwrap_or_default();
    let title = tracking
        .aliases()
        .get(id)
        .and_then(|raw| scrub_title_text(raw))
        .unwrap_or(native_title);

    let folder = session_folder(snapshot, events, id);

    let worktree = worktree_badge(canonical_repos, &folder);

    // Rule W, computed from Rule V's answer: no pane, nowhere for the badge to be observed. A
    // contested pane is still somewhere — the last word takes a target, not an observation.
    let shadowrealm = in_shadowrealm(panes.workspaces, verified.pane.as_ref());

    // Rule Dt, computed from Rule L's and Rule V's answers: alive by pid alone, on no tty, in no
    // pane — and a contested pane is still a pane.
    let detached = is_detached(
        &verified.links,
        &snapshot.processes,
        liveness,
        verified.pane.as_ref(),
    );

    // Rule C, computed from this tick's own processes and panes and nothing else — it consults
    // neither the state nor Rule V's answer, because "there are two of them" is true whatever
    // either of those concluded.
    let contested = contested_panes(&snapshot.processes, &snapshot.programs, canonical_panes, id);

    CardFacts {
        state,
        reason,
        pane,
        agent,
        title,
        folder,
        worktree,
        shadowrealm,
        detached,
        contested,
        surface,
        cause: None,
    }
}

/// Rule V's last word: a pane two Cards both correlated to belongs to neither of them.
///
/// A pane hosts one agent, so two claims on it mean at least one Card is wrong and nothing in this
/// tick says which. Handing the pane to either would be a coin toss with a user's keystrokes as
/// the stake (Blast Radius), so both Cards report no target and keep every other fact they have —
/// Rule W's Shadowrealm badge and Rule Dt's detachment among them, which is why this marks the
/// claim [`RuleV::contested`] rather than erasing the pane Rule V placed the Card in.
///
/// The Card's Rule P process goes with the pane, and must: it was attributed *through* that pane's
/// tty, so a contested pane is an equally contested process — and that one would be signalled, not
/// merely focused. It goes before Rule Tl is ever asked, too: one dialog drawn in a contested pane
/// must summon a human on neither Card, and one `✳` on it must end neither Card's `Busy`
/// (`ADR-0013`'s ordering, kept exactly as `ADR-0030` re-voiced the rule).
fn drop_contested_panes(verified: &mut BTreeMap<CardId, RuleV>) {
    let mut claimants: BTreeMap<PaneId, usize> = BTreeMap::new();
    for fact in verified.values() {
        if let Some(pane) = &fact.pane {
            *claimants.entry(pane.pane()).or_default() += 1;
        }
    }
    for fact in verified.values_mut() {
        let contested = fact
            .pane
            .as_ref()
            .is_some_and(|pane| claimants.get(&pane.pane()).is_some_and(|count| *count > 1));
        fact.contested = contested;
    }
}

/// The outcome of Rule G: rendered Crypts and Cards, the hidden projects for the Finder, and the
/// append-only Crypt/card order to write back into `tracking`.
struct GroupPlacement {
    crypts: Vec<Crypt>,
    cards: Vec<Card>,
    hidden_crypts: Vec<HiddenCrypt>,
    group_order: Vec<CryptId>,
    card_order: BTreeMap<CryptId, Vec<CardId>>,
}

/// Where one folder sits: its project and its worktree row (`ADR-0031` "Where an agent's row
/// goes").
#[derive(Debug, Clone, PartialEq, Eq)]
struct FolderPlace {
    crypt: CryptId,
    chamber: ChamberId,
    /// The place is inside a git repository (an exact resolution, or a listed worktree's
    /// prefix), not a plain folder.
    repository: bool,
}

/// Places one folder: the worktree whose path **equals** its resolved toplevel; when the
/// resolution is not a repository answer, the **listed** worktree whose path is its longest
/// prefix; otherwise a plain-folder project of its own.
fn place_folder(
    canonical_repos: &BTreeMap<PathBuf, Option<RepoOutcome>>,
    listed: &[(ChamberId, CryptId)],
    folder: &Path,
) -> FolderPlace {
    let plain = || FolderPlace {
        crypt: CryptId::new(folder.to_path_buf()),
        chamber: ChamberId::new(folder.to_path_buf()),
        repository: false,
    };
    match canonical_repos.get(folder).and_then(Option::as_ref) {
        Some(RepoOutcome::Repository { root, toplevel, .. }) => FolderPlace {
            crypt: CryptId::new(root.clone()),
            chamber: ChamberId::new(toplevel.clone()),
            repository: true,
        },
        Some(RepoOutcome::PlainFolder) => plain(),
        Some(
            RepoOutcome::FolderGone
            | RepoOutcome::WorktreeLinkBroken { .. }
            | RepoOutcome::Unresolved { .. },
        )
        | None => {
            longest_prefix(listed, folder).map_or_else(plain, |(chamber, crypt)| FolderPlace {
                crypt: crypt.clone(),
                chamber: chamber.clone(),
                repository: true,
            })
        }
    }
}

/// The entry of `paths` whose path is the longest prefix of `folder` (component-wise), if any.
/// The empty path is nobody's prefix: `(no folder)` owns nothing.
fn longest_prefix<'a, T>(paths: &'a [(ChamberId, T)], folder: &Path) -> Option<&'a (ChamberId, T)> {
    paths
        .iter()
        .filter(|(chamber, _)| {
            !chamber.as_path().as_os_str().is_empty() && folder.starts_with(chamber.as_path())
        })
        .max_by_key(|(chamber, _)| chamber.as_path().components().count())
}

/// The inputs Rule G reads, named so they cannot be crossed.
struct RuleGInput<'a> {
    tracking: &'a TrackingState,
    facts: &'a BTreeMap<CardId, CardFacts>,
    snapshot: &'a TickSnapshot,
    canonical_repos: &'a BTreeMap<PathBuf, Option<RepoOutcome>>,
    /// The folder of every **live** candidate Session, Buried included (Rule L's liveness,
    /// computed before the tracking filter): what keeps a hidden row drawn without a Card (V8).
    live_folders: &'a [PathBuf],
}

/// Rule G — **Crypts and Chambers** (`ADR-0031`): which projects and worktrees are drawn, in
/// which order, with which Cards and places, and the append-only orders written back.
///
/// 1. Every Raised Card and every live candidate Session is placed by its folder
///    ([`place_folder`]).
/// 2. The known projects are the Raised Cards' projects, the added ones, and every observed
///    repository (the gather observes `group_order`'s repository members, Q1(b)). A hidden
///    project is drawn only while a living agent occupies it — a Raised Card that is not Dead, or
///    a live Session (V8) — and V8 comes before eligibility: such a project is drawn even when
///    nothing else makes it known.
/// 3. A repository's rows are the union of its listing (fresh or retained), the toplevels its
///    Raised Cards resolved to, and the toplevels its live Sessions resolved to. A plain folder,
///    `~` and `(no folder)` have one row, their own folder. A row hidden by a glob, or every row
///    of a hidden project, is drawn only while a living agent occupies it.
/// 4. Ownership is decided over the **complete** row set before visibility: a pane belongs to
///    the row whose path is its cwd's longest prefix, hidden rows included, and is that row's
///    place only when the row is drawn.
/// 5. Order is a function of observations (R6): projects by kind, then title, then path; rows
///    main checkout first, then newest creation time first, then by path; Cards by displayed
///    title case-insensitively, then by `CardId`. `group_order` and `card_order` are appended to
///    exactly as before, and their positions are never read.
#[expect(clippy::too_many_lines, reason = "One rule in ADR-0031's own steps.")]
fn place_in_crypts(input: &RuleGInput<'_>, lineage: &LineageResolution) -> GroupPlacement {
    let RuleGInput {
        tracking,
        facts,
        snapshot,
        canonical_repos,
        live_folders,
    } = *input;
    let home = snapshot.home.as_deref();
    // One observation per root, each listing in one canonical order. Two that still disagree
    // support no claim (the module's contradiction rule): the root stays known, and reads as not
    // observed this tick.
    let mut by_root: BTreeMap<CryptId, Option<CryptObservation>> = BTreeMap::new();
    for observation in &snapshot.crypts {
        let observation = canonical_observation(observation);
        match by_root.entry(observation.root.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(Some(observation));
            }
            Entry::Occupied(mut entry) => {
                if entry
                    .get()
                    .as_ref()
                    .is_some_and(|seen| *seen != observation)
                {
                    entry.insert(None);
                }
            }
        }
    }
    let observed_roots: Vec<CryptId> = by_root.keys().cloned().collect();
    let owned: BTreeMap<CryptId, CryptObservation> = by_root
        .into_iter()
        .filter_map(|(root, observation)| Some((root, observation?)))
        .collect();
    let observations: BTreeMap<CryptId, &CryptObservation> = owned
        .iter()
        .map(|(root, observation)| (root.clone(), observation))
        .collect();
    let listed: Vec<(ChamberId, CryptId)> = observations
        .values()
        .flat_map(|observation| {
            observation
                .listing
                .entries()
                .iter()
                .map(|entry| (ChamberId::new(entry.path.clone()), observation.root.clone()))
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let card_places: BTreeMap<CardId, FolderPlace> = facts
        .iter()
        .map(|(id, fact)| {
            (
                id.clone(),
                place_folder(canonical_repos, &listed, &fact.folder),
            )
        })
        .collect();
    let live_places: Vec<FolderPlace> = live_folders
        .iter()
        .map(|folder| place_folder(canonical_repos, &listed, folder))
        .collect();
    // V8's occupants: every living agent — a Raised Card that is not Dead, and every live
    // candidate Session, Buried included. A Dead Card holds no hidden row (ADR-0031, amended
    // 2026-10-21); it is drawn only where something else draws its row.
    let living_card_places = || {
        card_places
            .iter()
            .filter(|(id, _)| {
                facts
                    .get(*id)
                    .is_some_and(|fact| fact.state != CardState::Dead)
            })
            .map(|(_, place)| place)
    };
    let occupied_crypts: BTreeSet<&CryptId> = living_card_places()
        .chain(&live_places)
        .map(|place| &place.crypt)
        .collect();
    let occupied_chambers: BTreeSet<&ChamberId> = living_card_places()
        .chain(&live_places)
        .map(|place| &place.chamber)
        .collect();

    let hidden = tracking.crypts_hidden();
    let mut candidates: BTreeSet<CryptId> = card_places
        .values()
        .map(|place| place.crypt.clone())
        .collect();
    candidates.extend(tracking.crypts_added().iter().cloned());
    candidates.extend(observed_roots.iter().cloned());
    candidates.extend(
        hidden
            .iter()
            .filter(|crypt| occupied_crypts.contains(crypt))
            .cloned(),
    );

    // Every row of every candidate project, hidden ones included: the complete set ownership
    // is decided over.
    let mut rows: BTreeMap<CryptId, BTreeSet<ChamberId>> = BTreeMap::new();
    for (chamber, crypt) in &listed {
        rows.entry(crypt.clone())
            .or_default()
            .insert(chamber.clone());
    }
    for place in card_places.values().chain(&live_places) {
        if candidates.contains(&place.crypt) {
            rows.entry(place.crypt.clone())
                .or_default()
                .insert(place.chamber.clone());
        }
    }
    let kinds: BTreeMap<CryptId, CryptKind> = candidates
        .iter()
        .map(|crypt| {
            let repository_place = observed_roots.contains(crypt)
                || card_places
                    .values()
                    .chain(&live_places)
                    .any(|place| place.crypt == *crypt && place.repository);
            (
                crypt.clone(),
                crypt_kind(
                    crypt,
                    observations.get(crypt).copied(),
                    repository_place,
                    canonical_repos,
                    home,
                ),
            )
        })
        .collect();
    for (crypt, kind) in &kinds {
        if !matches!(kind, CryptKind::Repository { .. }) {
            rows.entry(crypt.clone())
                .or_default()
                .insert(ChamberId::new(crypt.as_path().to_path_buf()));
        }
    }
    let complete: Vec<(ChamberId, CryptId)> = rows
        .iter()
        .flat_map(|(crypt, chambers)| {
            chambers
                .iter()
                .map(|chamber| (chamber.clone(), crypt.clone()))
        })
        .collect();

    let mut crypts: Vec<Crypt> = Vec::new();
    for (crypt, kind) in kinds {
        let crypt_hidden = hidden.contains(&crypt);
        if crypt_hidden && !occupied_crypts.contains(&crypt) {
            continue;
        }
        let observation = observations.get(&crypt).copied();
        let prefix = worktree_prefix(&crypt, observation, home);
        let mut chambers: Vec<Chamber> = rows
            .get(&crypt)
            .into_iter()
            .flatten()
            .filter_map(|path| {
                let glob_hidden = observation
                    .and_then(|observation| observation.chambers.get(path))
                    .is_some_and(|chamber| chamber.hidden_by_glob);
                let row_hidden = crypt_hidden || glob_hidden;
                if row_hidden && !occupied_chambers.contains(path) {
                    return None;
                }
                let mut cards: Vec<CardId> = card_places
                    .iter()
                    .filter(|(_, place)| place.crypt == crypt && place.chamber == *path)
                    .map(|(id, _)| id.clone())
                    .collect();
                cards.sort_by_cached_key(|id| {
                    (
                        facts
                            .get(id)
                            .map(|fact| fact.title.to_lowercase())
                            .unwrap_or_default(),
                        id.clone(),
                    )
                });
                Some(chamber_row(&ChamberRowInput {
                    crypt: &crypt,
                    path,
                    kind: &kind,
                    observation,
                    plain_folder: snapshot.plain_folders.get(path),
                    hidden: row_hidden,
                    cards,
                    home,
                    prefix: &prefix,
                }))
            })
            .collect();
        chambers.sort_by(chamber_order);
        crypts.push(Crypt {
            title: crypt_title(crypt.as_path(), home),
            cards: chambers
                .iter()
                .flat_map(|chamber| chamber.cards.iter().cloned())
                .collect(),
            id: crypt,
            kind,
            hidden: crypt_hidden,
            chambers,
        });
    }
    crypts.sort_by_cached_key(|crypt| {
        (
            crypt.kind.tag(),
            crypt.title.to_lowercase(),
            crypt.id.clone(),
        )
    });

    attach_places(snapshot, &complete, facts, &mut crypts);

    let chamber_of: BTreeMap<&CardId, &ChamberId> = card_places
        .iter()
        .map(|(id, place)| (id, &place.chamber))
        .collect();
    let cards: Vec<Card> = crypts
        .iter()
        .flat_map(|crypt| crypt.cards.iter())
        .filter_map(|id| {
            let fact = facts.get(id)?;
            Some(Card {
                id: id.clone(),
                state: fact.state,
                reason: fact.reason,
                cause: fact.cause,
                pane: fact.pane.clone(),
                agent: fact.agent.clone(),
                title: fact.title.clone(),
                folder: fact.folder.clone(),
                worktree: fact.worktree.clone(),
                shadowrealm: fact.shadowrealm,
                detached: fact.detached,
                contested: fact.contested.clone(),
                lineage: card_lineage(id, facts, &chamber_of, lineage),
            })
        })
        .collect();

    let hidden_crypts = hidden
        .iter()
        .map(|crypt| HiddenCrypt {
            id: crypt.clone(),
            title: crypt_title(crypt.as_path(), home),
            // Only affirmative evidence: an observation, a repository a Session's folder resolved
            // into, or this tick's resolution of the path itself. A drawn project's fallback kind
            // (an unresolved folder drawn as a plain folder) is not evidence.
            kind: if observed_roots.contains(crypt)
                || card_places
                    .values()
                    .chain(&live_places)
                    .any(|place| place.crypt == *crypt && place.repository)
            {
                Some(CryptKindTag::Repository)
            } else {
                resolved_kind(crypt, canonical_repos, home)
            },
        })
        .collect();

    // The append-only orders: kept and saved exactly as before; nothing reads their positions.
    let mut cards_by_crypt: BTreeMap<CryptId, BTreeSet<CardId>> = BTreeMap::new();
    for (id, place) in &card_places {
        cards_by_crypt
            .entry(place.crypt.clone())
            .or_default()
            .insert(id.clone());
    }
    let mut group_order = tracking.group_order().to_vec();
    let existing_crypts: BTreeSet<CryptId> = group_order.iter().cloned().collect();
    group_order.extend(
        cards_by_crypt
            .keys()
            .filter(|crypt| !existing_crypts.contains(*crypt))
            .cloned(),
    );
    let mut card_order: BTreeMap<CryptId, Vec<CardId>> = tracking.card_order().clone();
    for (crypt, member_ids) in &cards_by_crypt {
        let entry = card_order.entry(crypt.clone()).or_default();
        let existing: BTreeSet<CardId> = entry.iter().cloned().collect();
        entry.extend(
            member_ids
                .iter()
                .filter(|id| !existing.contains(*id))
                .cloned(),
        );
    }

    GroupPlacement {
        crypts,
        cards,
        hidden_crypts,
        group_order,
        card_order,
    }
}

/// `observation` with its listing in one canonical order (by path, identical duplicates
/// collapsed), so a permutation of the same topology is the same observation.
fn canonical_observation(observation: &CryptObservation) -> CryptObservation {
    let canonical = |entries: &[ChamberEntry]| -> Vec<ChamberEntry> {
        entries
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let listing = match &observation.listing {
        Listing::Fresh { entries, sampled } => Listing::Fresh {
            entries: canonical(entries),
            sampled: *sampled,
        },
        Listing::Stale {
            last,
            last_sampled,
            failed,
        } => Listing::Stale {
            last: canonical(last),
            last_sampled: *last_sampled,
            failed: failed.clone(),
        },
        Listing::Never { failed } => Listing::Never {
            failed: failed.clone(),
        },
    };
    CryptObservation {
        listing,
        ..observation.clone()
    }
}

/// What kind of project `crypt` is: an observed repository, a repository a Session's folder or
/// this tick's resolution proved, `(no folder)`, `~`, or a plain folder.
fn crypt_kind(
    crypt: &CryptId,
    observation: Option<&CryptObservation>,
    repository_place: bool,
    canonical_repos: &BTreeMap<PathBuf, Option<RepoOutcome>>,
    home: Option<&Path>,
) -> CryptKind {
    if let Some(observation) = observation {
        return CryptKind::Repository {
            base: observation.base.clone(),
            listing: match &observation.listing {
                Listing::Fresh { sampled, .. } => ListingState::Fresh { sampled: *sampled },
                Listing::Stale {
                    last_sampled,
                    failed,
                    ..
                } => ListingState::Stale {
                    last_sampled: *last_sampled,
                    failed: failed.clone(),
                },
                Listing::Never { failed } => ListingState::Never {
                    failed: failed.clone(),
                },
            },
        };
    }
    if repository_place
        || resolved_kind(crypt, canonical_repos, home) == Some(CryptKindTag::Repository)
    {
        return CryptKind::Repository {
            base: GitAnswer::NotAsked,
            listing: ListingState::NotAsked,
        };
    }
    let path = crypt.as_path();
    if path.as_os_str().is_empty() {
        CryptKind::NoFolder
    } else if home == Some(path) {
        CryptKind::Home
    } else {
        CryptKind::Folder
    }
}

/// The kind this tick's resolution of `crypt`'s own path names, when it names one.
fn resolved_kind(
    crypt: &CryptId,
    canonical_repos: &BTreeMap<PathBuf, Option<RepoOutcome>>,
    home: Option<&Path>,
) -> Option<CryptKindTag> {
    let path = crypt.as_path();
    match canonical_repos.get(path).and_then(Option::as_ref) {
        Some(RepoOutcome::Repository { root, .. }) if root == path => {
            Some(CryptKindTag::Repository)
        }
        Some(RepoOutcome::PlainFolder) if home == Some(path) => Some(CryptKindTag::Home),
        Some(RepoOutcome::PlainFolder) => Some(CryptKindTag::Folder),
        Some(
            RepoOutcome::Repository { .. }
            | RepoOutcome::FolderGone
            | RepoOutcome::WorktreeLinkBroken { .. }
            | RepoOutcome::Unresolved { .. },
        )
        | None => None,
    }
}

/// The inputs of one worktree row.
struct ChamberRowInput<'a> {
    crypt: &'a CryptId,
    path: &'a ChamberId,
    kind: &'a CryptKind,
    observation: Option<&'a CryptObservation>,
    /// The gather's folder-presence reading for a plain-folder row (`TickSnapshot::plain_folders`).
    plain_folder: Option<&'a GitAnswer<crate::git_facts::FolderPresence>>,
    hidden: bool,
    cards: Vec<CardId>,
    home: Option<&'a Path>,
    /// The project's shared worktree prefix ([`worktree_prefix`]).
    prefix: &'a str,
}

/// A row's listing provenance, and what its listing facts read when no entry gives them: the
/// listing's failure, "not in this listing", "not in the last successful listing", or not asked.
fn listing_of(
    observation: Option<&CryptObservation>,
    listed: bool,
) -> (ListingProvenance, Option<GitAnswer<()>>) {
    let unlisted = |found: &str, at| {
        (
            ListingProvenance::Resolved,
            Some(GitAnswer::Unknown(GitFailure {
                expected: "a listing entry".to_owned(),
                found: found.to_owned(),
                at,
            })),
        )
    };
    match observation.map(|observation| &observation.listing) {
        None => (ListingProvenance::Resolved, Some(GitAnswer::NotAsked)),
        Some(Listing::Fresh { sampled, .. }) if listed => {
            (ListingProvenance::Fresh { sampled: *sampled }, None)
        }
        Some(Listing::Fresh { sampled, .. }) => unlisted("not in this listing", *sampled),
        Some(Listing::Stale {
            last_sampled,
            failed,
            ..
        }) if listed => (
            ListingProvenance::Stale {
                last_sampled: *last_sampled,
                failed: failed.clone(),
            },
            None,
        ),
        Some(Listing::Stale { last_sampled, .. }) => {
            unlisted("not in the last successful listing", *last_sampled)
        }
        Some(Listing::Never { failed }) => (
            ListingProvenance::Resolved,
            Some(GitAnswer::Unknown(failed.clone())),
        ),
    }
}

/// The prefix a project's worktree folders share ([`crate::short_name::worktree_prefix`]) over
/// every listed worktree folder that no `[worktrees] hide` glob matches — occupied or not — and
/// the main checkout.
///
/// Read from the listing and the globs alone, before visibility: neither an agent arriving in a
/// hidden worktree nor a project collapsing changes it. A bare hub's own entry has no working
/// folder and is not counted; a bare hub's root is no main checkout.
fn worktree_prefix(
    crypt: &CryptId,
    observation: Option<&CryptObservation>,
    home: Option<&Path>,
) -> String {
    let entries = observation.map_or(&[][..], |observation| observation.listing.entries());
    let root_is_bare = entries
        .iter()
        .any(|entry| entry.path == crypt.as_path() && entry.bare);
    let worktrees = entries
        .iter()
        .filter(|entry| !entry.bare && entry.path != crypt.as_path())
        .filter(|entry| {
            !observation
                .and_then(|observation| {
                    observation
                        .chambers
                        .get(&ChamberId::new(entry.path.clone()))
                })
                .is_some_and(|chamber| chamber.hidden_by_glob)
        })
        .map(|entry| entry.path.as_path());
    crate::short_name::worktree_prefix((!root_is_bare).then(|| crypt.as_path()), worktrees, home)
}

/// A plain folder's, `~`'s or `(no folder)`'s one row: no git facts at all (V2).
fn plain_chamber_row(
    path: &ChamberId,
    title: String,
    folder: Option<&GitAnswer<crate::git_facts::FolderPresence>>,
    hidden: bool,
    cards: &[CardId],
) -> Chamber {
    let plain = Inapplicable::PlainFolder;
    Chamber {
        id: path.clone(),
        short: title.clone(),
        title,
        branch: None,
        main: false,
        tree: TreeKind::Working,
        folder: folder.cloned().unwrap_or(GitAnswer::NotAsked),
        hidden,
        created: GitAnswer::NotApplicable(plain),
        head: GitAnswer::NotApplicable(plain),
        locked: GitAnswer::NotApplicable(plain),
        prunable: GitAnswer::NotApplicable(plain),
        listing: ListingProvenance::PlainFolder,
        location: GitAnswer::NotApplicable(plain),
        upstream: GitAnswer::NotApplicable(plain),
        facts: ChamberFacts::inapplicable(plain),
        cards: cards.to_vec(),
        places: Vec::new(),
    }
}

/// The instant a project's listing speaks for: its sample, its last sample, or its failure.
fn listing_instant(observation: Option<&CryptObservation>) -> crate::tick_schedule::ElapsedMillis {
    match observation.map(|observation| &observation.listing) {
        Some(Listing::Fresh { sampled, .. }) => *sampled,
        Some(Listing::Stale { last_sampled, .. }) => *last_sampled,
        Some(Listing::Never { failed }) => failed.at,
        // Unreachable for a disputed row: only a listing can name a path twice.
        None => crate::tick_schedule::ElapsedMillis::new(0),
    }
}

/// Why a row's listing facts are disputed: its listing names it twice, differently.
fn disputed_listing(observation: Option<&CryptObservation>) -> GitFailure {
    GitFailure {
        expected: "one listing entry for this path".to_owned(),
        found: "the listing names it twice, differently".to_owned(),
        at: listing_instant(observation),
    }
}

/// Whether a row has a working tree, from every listing entry naming it: bare only when they all
/// say so, disputed — never read as either — when they disagree. A row no entry names is a
/// toplevel a folder resolved to: a working tree.
fn tree_kind(named: &[&ChamberEntry], observation: Option<&CryptObservation>) -> TreeKind {
    if named.iter().all(|entry| !entry.bare) {
        TreeKind::Working
    } else if named.iter().all(|entry| entry.bare) {
        TreeKind::Bare
    } else {
        TreeKind::Disputed(disputed_listing(observation))
    }
}

/// One worktree row: its listing facts from its entry (Unknown with the listing's reason when
/// it has none), and its folder, creation time and facts from its own per-path observation.
fn chamber_row(input: &ChamberRowInput<'_>) -> Chamber {
    let ChamberRowInput {
        crypt,
        path,
        kind,
        observation,
        hidden,
        ref cards,
        home,
        ..
    } = *input;
    let title = crypt_title(path.as_path(), home);
    if !matches!(kind, CryptKind::Repository { .. }) {
        return plain_chamber_row(path, title, input.plain_folder, hidden, cards);
    }
    let per_path = observation.and_then(|observation| observation.chambers.get(path));
    let named: Vec<&ChamberEntry> = observation
        .map(|observation| {
            observation
                .listing
                .entries()
                .iter()
                .filter(|entry| entry.path == path.as_path())
                .collect()
        })
        .unwrap_or_default();
    // A listing that names one path twice, differently, disputes its own facts about it: the row
    // stands (both entries prove it), and its listing facts are not taken from either.
    let disputed = named.len() > 1;
    let entry = if disputed {
        None
    } else {
        named.first().copied()
    };
    let tree = tree_kind(&named, observation);
    let bare = tree == TreeKind::Bare;
    let main = !bare && path.as_path() == crypt.as_path();
    // A listing fact: a row no listing names has no branch fact, never one read back from a
    // display badge.
    let branch = entry.and_then(|entry| entry.branch.clone());
    let (listing, absent) = if disputed {
        (
            listing_of(observation, true).0,
            Some(GitAnswer::Unknown(disputed_listing(observation))),
        )
    } else {
        listing_of(observation, entry.is_some())
    };
    let sampled = match &listing {
        ListingProvenance::Fresh { sampled } => Some(*sampled),
        ListingProvenance::Stale { last_sampled, .. } => Some(*last_sampled),
        ListingProvenance::Resolved | ListingProvenance::PlainFolder => None,
    };
    let listed = |value: &dyn Fn(&ChamberEntry) -> bool| -> GitAnswer<bool> {
        match (entry, sampled, &absent) {
            (Some(entry), Some(sampled), _) => GitAnswer::known(value(entry), sampled),
            (_, _, Some(absent)) => retype(absent),
            (Some(_) | None, _, None) => GitAnswer::NotAsked,
        }
    };
    let head = match (entry, sampled, &absent) {
        (Some(entry), Some(sampled), _) => GitAnswer::known(entry.head.clone(), sampled),
        (_, _, Some(absent)) => retype(absent),
        (Some(_) | None, _, None) => GitAnswer::NotAsked,
    };
    let (location, upstream) = if bare {
        (
            GitAnswer::NotApplicable(Inapplicable::BareRepository),
            GitAnswer::NotApplicable(Inapplicable::BareRepository),
        )
    } else {
        branch_answers(observation, branch.as_ref(), entry.is_some() && !disputed)
    };
    let created = if main || bare {
        GitAnswer::NotApplicable(Inapplicable::MainCheckout)
    } else {
        per_path.map_or(GitAnswer::NotAsked, |observed| observed.created.clone())
    };
    // A bare entry has no working tree: no status, no lines, no merge state, whatever the gather
    // did or did not ask (`ADR-0031`).
    let facts = if bare {
        ChamberFacts::inapplicable(Inapplicable::BareRepository)
    } else {
        per_path.map_or_else(ChamberFacts::not_asked, |observed| {
            bound_to_head(observed.facts.clone(), &head)
        })
    };
    Chamber {
        id: path.clone(),
        short: crate::short_name::short_name(&title, main, input.prefix),
        title,
        branch,
        main,
        tree,
        folder: per_path.map_or(GitAnswer::NotAsked, |observed| observed.folder.clone()),
        hidden,
        created,
        head,
        locked: listed(&|entry| entry.locked),
        prunable: listed(&|entry| entry.prunable),
        listing,
        location,
        upstream,
        facts,
        cards: cards.clone(),
        places: Vec::new(),
    }
}

/// An answer that holds no value, re-typed (`Unknown`, `NotAsked` and `NotApplicable` carry no
/// `T`).
fn retype<T>(answer: &GitAnswer<()>) -> GitAnswer<T> {
    match answer {
        GitAnswer::Unknown(failure) => GitAnswer::Unknown(failure.clone()),
        GitAnswer::NotApplicable(reason) => GitAnswer::NotApplicable(*reason),
        GitAnswer::Known { .. } | GitAnswer::NotAsked => GitAnswer::NotAsked,
    }
}

/// The fact lane's answers with the last commit kept only while it was read for the row's listed
/// `HEAD` (`ADR-0035`): a summary of another commit is not this row's, so it reads not asked.
fn bound_to_head(mut facts: ChamberFacts, head: &GitAnswer<Option<Oid>>) -> ChamberFacts {
    if let GitAnswer::Known { value: summary, .. } = &facts.last_commit {
        let listed = match head {
            GitAnswer::Known {
                value: Some(head), ..
            } => Some(head),
            GitAnswer::Known { value: None, .. }
            | GitAnswer::Unknown(_)
            | GitAnswer::NotAsked
            | GitAnswer::NotApplicable(_) => None,
        };
        if listed != Some(&summary.oid) {
            facts.last_commit = GitAnswer::NotAsked;
        }
    }
    facts
}

/// A working-tree row's location (local-only, pushed or detached) and, independently of it, its
/// configured upstream with whether git reports it gone (`ADR-0035`).
fn branch_answers(
    observation: Option<&CryptObservation>,
    branch: Option<&BranchName>,
    listed: bool,
) -> (GitAnswer<Location>, GitAnswer<Option<Upstream>>) {
    let location = branch_fact(observation, branch, listed, Location::Detached, |facts| {
        if facts.pushed.is_empty() {
            Location::LocalOnly {
                tracks: facts.upstream.clone(),
            }
        } else {
            Location::Pushed(facts.pushed.clone())
        }
    });
    let upstream = branch_fact(observation, branch, listed, None, |facts| {
        facts.upstream.clone().map(|name| Upstream {
            name,
            gone: facts.upstream_gone,
        })
    });
    (location, upstream)
}

/// One fact of the row's branch from the project's sampled branches: `detached` for a listed
/// row without a branch, `of` the branch's sampled facts otherwise, and Unknown when the refs
/// did not sample it (`location` and `upstream` are both read this way, independently).
fn branch_fact<T>(
    observation: Option<&CryptObservation>,
    branch: Option<&BranchName>,
    listed: bool,
    detached: T,
    of: impl FnOnce(&BranchFacts) -> T,
) -> GitAnswer<T> {
    let Some(observation) = observation else {
        return GitAnswer::NotAsked;
    };
    match &observation.branches {
        GitAnswer::Known { value, learned } => match branch {
            None if listed => GitAnswer::known(detached, *learned),
            None => GitAnswer::Unknown(GitFailure {
                expected: "a branch or a listed HEAD".to_owned(),
                found: "neither: the row is not in the listing".to_owned(),
                at: *learned,
            }),
            Some(name) => match value.get(name) {
                Some(facts) => GitAnswer::known(of(facts), *learned),
                None => GitAnswer::Unknown(GitFailure {
                    expected: format!("branch {} in the sampled refs", name.as_str()),
                    found: "not sampled".to_owned(),
                    at: *learned,
                }),
            },
        },
        GitAnswer::Unknown(failure) => GitAnswer::Unknown(failure.clone()),
        GitAnswer::NotAsked => GitAnswer::NotAsked,
        GitAnswer::NotApplicable(reason) => GitAnswer::NotApplicable(*reason),
    }
}

/// `ADR-0031`'s row order: the main checkout (or a bare hub's own entry) first, then newest
/// creation time first, then rows with no creation time, by path.
fn chamber_order(left: &Chamber, right: &Chamber) -> std::cmp::Ordering {
    let rank = |chamber: &Chamber| u8::from(!(chamber.main || chamber.tree == TreeKind::Bare));
    let born = |chamber: &Chamber| match &chamber.created {
        GitAnswer::Known { value, .. } => Some(*value),
        GitAnswer::Unknown(_) | GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => None,
    };
    rank(left)
        .cmp(&rank(right))
        .then_with(|| match (born(left), born(right)) {
            (Some(left), Some(right)) => right.cmp(&left),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        })
        .then_with(|| left.id.cmp(&right.id))
}

/// Gives every drawn row its places: each pane with a cwd belongs to the row of the complete set
/// whose path is that cwd's longest prefix, and is a place only when that row is drawn.
fn attach_places(
    snapshot: &TickSnapshot,
    complete: &[(ChamberId, CryptId)],
    facts: &BTreeMap<CardId, CardFacts>,
    crypts: &mut [Crypt],
) {
    let mut panes: BTreeMap<PaneId, Option<&PaneObservation>> = BTreeMap::new();
    for pane in &snapshot.panes {
        match panes.entry(pane.pane) {
            Entry::Vacant(entry) => {
                entry.insert(Some(pane));
            }
            Entry::Occupied(mut entry) => {
                if entry.get().is_some_and(|seen| seen != pane) {
                    entry.insert(None); // two observations of one pane disagree: no place
                }
            }
        }
    }
    let mut places: BTreeMap<(CryptId, ChamberId), Vec<Place>> = BTreeMap::new();
    for pane in panes.values().copied().flatten() {
        let Some(cwd) = pane.cwd.as_ref() else {
            continue;
        };
        let Some((chamber, crypt)) = longest_prefix(complete, cwd) else {
            continue;
        };
        let card = facts
            .iter()
            .find(|(_, fact)| fact.pane.as_ref().is_some_and(|own| own.pane == pane.pane))
            .map(|(id, _)| id.clone());
        places
            .entry((crypt.clone(), chamber.clone()))
            .or_default()
            .push(Place {
                pane: VerifiedPane {
                    pane: pane.pane,
                    tick: snapshot.tick,
                    provenance: PaneProvenance::Place,
                },
                window: pane.window,
                tab: pane.tab,
                parked: pane.workspace == SHADOWREALM_WORKSPACE,
                tab_title: pane.tab_title.as_deref().map(InertText::from_untrusted),
                cwd: cwd.clone(),
                card,
            });
    }
    for crypt in crypts {
        for chamber in &mut crypt.chambers {
            if let Some(mut found) = places.remove(&(crypt.id.clone(), chamber.id.clone())) {
                found.sort_by_key(|place| (place.window, place.tab, place.pane.pane));
                chamber.places = found;
            }
        }
    }
}

/// Rule Ln — **Lineage**: which ancestors fold behind this Card, and whether it is
/// **Superseded** (`ADR-0012`, CONTEXT.md "Lineage").
///
/// Reads [`TickSnapshot::lineage`] and this tick's own facts and placement, and nothing else. It
/// cannot change a state, mint a pane, or grant liveness — a fold is a rearrangement of rows the
/// tick already derived.
///
/// An ancestor folds only when **all four** hold, and each exclusion is a promise
/// ([`CardLineage::folded`]):
///
/// 1. It has a Card this tick. A **buried** Session has none, so Bury outranks folding for free:
///    what the user put out of sight is neither shown in the fold nor counted by the badge.
/// 2. It is [`CardState::Dead`]. A **living** Superseded ancestor keeps its own full Card — hiding
///    a Session that is running would be lying about state (prime directive), and it costs the user
///    nothing to wait: it folds in on the tick after it dies.
/// 3. It is in the **same worktree** as this Card (`ADR-0031`). A Dead ancestor in another
///    worktree of the same project keeps its own row under its own worktree.
/// 4. It is not this Card. [`crate::lineage`] already refuses self-links; this is the belt to that
///    braces, because a Card folded behind itself would vanish.
fn card_lineage(
    id: &CardId,
    facts: &BTreeMap<CardId, CardFacts>,
    chamber_of: &BTreeMap<&CardId, &ChamberId>,
    lineage: &LineageResolution,
) -> CardLineage {
    let own = chamber_of.get(id);
    let folded = lineage
        .ancestors(id)
        .iter()
        .filter(|ancestor| *ancestor != id)
        .filter(|ancestor| {
            facts
                .get(*ancestor)
                .is_some_and(|ancestor_fact| ancestor_fact.state == CardState::Dead)
                && own.is_some()
                && chamber_of.get(*ancestor) == own
        })
        .cloned()
        .collect();
    CardLineage {
        superseded: lineage.is_superseded(id),
        folded,
    }
}

/// Rule V over every tracked Card of this tick, with the contested-Pane drop already applied.
///
/// One pass, before any Card's facts, because that drop is a fact about *two* Cards at once: every
/// later reader of "this Card's target" — Rule P's process, Rule Tl's surface (`ADR-0030`), the
/// Card's own pane — must see one answer rather than whichever answer its own pass happened to
/// compute. Rule W and Rule Dt read the pane underneath that answer, as they always have.
fn rule_v_of_tracked_cards(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    canonical_panes: &BTreeMap<PaneId, Option<PaneFacts>>,
    tracked: &BTreeSet<CardId>,
    liveness: &BTreeMap<CardId, Liveness>,
) -> BTreeMap<CardId, RuleV> {
    let mut verified: BTreeMap<CardId, RuleV> = tracked
        .iter()
        .map(|id| {
            (
                id.clone(),
                rule_v(
                    snapshot,
                    events,
                    canonical_panes,
                    id,
                    liveness.get(id).unwrap_or(&Liveness::default()),
                ),
            )
        })
        .collect();
    drop_contested_panes(&mut verified);
    verified
}

/// Folds one tick into Card states, Crypts, and tracking updates.
///
/// Pure and total: no I/O, no clock, no randomness, and no input — including garbage, replays,
/// contradictions, and hostile timestamps — produces a panic or an impossible state. The rules it
/// applies are Rules L, F, S, Sc, D, V, C, P, Dt, W, T, and G in the module documentation, plus
/// Rule Ln (Lineage), applied earlier and named in the module doc's own opening; that text is the
/// contract, not a summary of it.
///
/// Determinism is part of the signature's promise: the same inputs always produce the same
/// `Reconciled`, and each input vector is read as a set, so permutation and duplicate delivery
/// are invisible.
///
/// `tracking` is taken by value and handed back in `Reconciled`, so the caller cannot keep a
/// stale copy alongside the updated one.
#[expect(
    clippy::too_many_lines,
    reason = "One composition in the laws' own order (ADR-0009)."
)]
#[must_use]
pub fn reconcile(
    snapshot: &TickSnapshot,
    events: &FoldedEvents,
    mut tracking: TrackingState,
    rules: &RuleSet,
) -> Reconciled {
    let original = tracking.clone();

    // Rule T's non-Sessions (issue #1): what a harness's own store positively says is not a
    // Session — an opencode task-tool subagent run — is removed before any rule sees it. Out of
    // the fold, so its hook events can neither mint a candidate nor outclaim the parent Session
    // whose pane they share; and out of `tracking`, so a Card Raised for it before this rule
    // existed is forgotten rather than left Dead forever. Owned event files are not touched.
    let non_sessions = classified_non_sessions(&snapshot.programs);
    let events = events.without(&non_sessions);
    tracking.forget(&non_sessions);

    let canonical_panes = pane_facts_index(&snapshot.panes);
    let pane_workspaces = pane_workspace_index(&snapshot.panes);
    let pane_titles = pane_title_index(&snapshot.panes);
    let canonical_repos = repo_outcome_index(&snapshot.repos);

    let candidates = candidate_ids(snapshot, &events, &tracking, &non_sessions);
    let liveness: BTreeMap<CardId, Liveness> = candidates
        .iter()
        .map(|id| {
            (
                id.clone(),
                liveness_of(snapshot, &events, &canonical_panes, id),
            )
        })
        .collect();

    let tracked_after: BTreeSet<CardId> = tracking
        .tracked()
        .iter()
        .cloned()
        .chain(
            liveness
                .iter()
                .filter(|(_, live)| live.alive())
                .map(|(id, _)| id.clone()),
        )
        // Rule D's receipt clause (`ADR-0007`): a Card the shell holds a receipt for must be
        // rendered so it can carry Rule D's answer — `Unknown`/`JustSpawned` while the receipt is
        // fresh, or plain `Dead` once it has expired, exactly as an untracked Dead Card would
        // read if this chain had never run. Freshness is Rule D's question, not tracking's: it is
        // not filtered here, so an expired receipt changes nothing about the Card it names.
        .chain(
            snapshot
                .spawns
                .iter()
                .map(|receipt| receipt.card.clone())
                .filter(|card| !non_sessions.contains(card)),
        )
        // Buried stays buried — *when a person buried it*. A burial the first-start adoption pass
        // made is a snapshot classification nobody chose (`ADR-0008`, `ADR-0011`), and CONTEXT.md's
        // "only the user Buries" is only true if such a burial yields the moment the Session it
        // buried turns out to be alive after all. Live evidence is the whole test, and it is the
        // same evidence Rule T's ordinary union above already computed — never a receipt, which
        // says a spawn was attempted rather than that anything is running.
        .filter(|id| {
            !tracking.is_buried(id)
                || (tracking.is_adopted(id) && liveness.get(id).is_some_and(Liveness::alive))
        })
        .collect();

    // `ADR-0043`: every candidate with no Card this tick that Rule D could not call Dead — a
    // Session the user Buried while it still runs, or one this tick is blind to. Exposed from
    // Rule L's all-candidate liveness, never recomputed; the removal's L21 gate refuses on it.
    let uncarded_agents: Vec<crate::domain::UncardedAgent> = liveness
        .iter()
        .filter(|(id, _)| !tracked_after.contains(*id))
        .filter_map(|(id, live)| {
            let reading = if live.alive() {
                crate::domain::UncardedReading::Alive
            } else {
                match state_without_liveness(snapshot, &events, &canonical_panes, id) {
                    (CardState::Dead, _) => return None,
                    (
                        CardState::Busy
                        | CardState::Waiting
                        | CardState::Idle
                        | CardState::Unknown
                        | CardState::Done,
                        reason,
                    ) => crate::domain::UncardedReading::Undecided(reason),
                }
            };
            Some(crate::domain::UncardedAgent {
                id: id.clone(),
                folder: session_folder(snapshot, &events, id),
                title: distinct_listing_value(&snapshot.programs, id, |listing| {
                    listing.title.clone()
                })
                .unwrap_or_default(),
                standing: tracking.standing(id),
                reading,
            })
        })
        .collect();

    // Rule V, one pass over every tracked Card, before any Card's facts: its last word ("a pane two
    // Cards both claim belongs to neither") is a fact about two Cards at once, and Rule Tl must not
    // read a title or a screen that belongs to nobody (`ADR-0030`).
    let verified = rule_v_of_tracked_cards(
        snapshot,
        &events,
        &canonical_panes,
        &tracked_after,
        &liveness,
    );
    let no_pane = RuleV::default();

    // ADR-0008: first start adopts the world. One deterministic classification of the whole
    // Catalog, computed here and written below alongside Rule T's ordinary answer — never a
    // second `reconcile` call, never a shell pre-pass. The Raised half needs no extra code:
    // every Catalog Session with live-process evidence is already in `tracked_after` by Rule
    // T's own union above. Only the Buried half is this pass's own write: every other Catalog
    // Session — a `CardId` a `SessionListing` actually names this tick — is buried, and nothing
    // outside the Catalog is touched, so a ghost (no Catalog row) gets neither.
    //
    // Deferred, not guessed at, when either reach is not `Read`: deferring costs nothing, since
    // writing nothing leaves `TrackingState::is_untouched` true for the next tick that can
    // actually look. Self-terminating: this write is exactly what makes `is_untouched` false
    // forever after, so it can run at most once in a `TrackingState`'s life.
    let onboarded_buried = (tracking.is_untouched()
        && snapshot.panes_reach.is_read()
        && snapshot.processes_reach.is_read())
    .then(|| {
        let catalog: BTreeSet<CardId> = snapshot
            .programs
            .iter()
            .flat_map(|obs| obs.sessions.iter().map(|listing| listing.id.clone()))
            .collect();
        catalog
            .difference(&tracked_after)
            .cloned()
            .collect::<BTreeSet<CardId>>()
    });

    let mut facts: BTreeMap<CardId, CardFacts> = tracked_after
        .iter()
        .map(|id| {
            let fact = build_card_facts(
                snapshot,
                &events,
                &tracking,
                &PaneIndexes {
                    facts: &canonical_panes,
                    workspaces: &pane_workspaces,
                    titles: &pane_titles,
                },
                &canonical_repos,
                id,
                liveness.get(id).unwrap_or(&Liveness::default()),
                verified.get(id).unwrap_or(&no_pane),
                rules,
            );
            (id.clone(), fact)
        })
        .collect();

    // Rule Tl's two transforms, deliberately downstream of Rule V's last word (`ADR-0030`, whose
    // BLOCKED transform keeps `ADR-0013`'s ordering); Rule Tr on the state they leave
    // (`ADR-0040`); Rule Dn last of all, because it is no claim about the agent but a question
    // about the operator (`ADR-0029`).
    apply_pane_surface(snapshot, &events, &mut facts);
    let refusals = apply_refusals(snapshot, &events, &canonical_panes, &liveness, &mut facts);
    derive_done(snapshot, &events, &mut tracking, &mut facts);
    attach_causes(snapshot.now, &events, &mut facts);

    // Rule G's V8 input: the folder of every live candidate Session, Buried included, computed
    // from Rule L's all-candidate liveness before the tracking filter (`ADR-0031`).
    let live_folders: Vec<PathBuf> = liveness
        .iter()
        .filter(|(_, live)| live.alive())
        .map(|(id, _)| session_folder(snapshot, &events, id))
        .collect();
    let placement = place_in_crypts(
        &RuleGInput {
            tracking: &tracking,
            facts: &facts,
            snapshot,
            canonical_repos: &canonical_repos,
            live_folders: &live_folders,
        },
        &snapshot.lineage,
    );

    // Rule T/G's writes: the auto-Raised set, the two append-only orders, and — on a store that
    // has never recorded a choice — the first-start classification's `buried` set (ADR-0008).
    // Everything else on `tracking` (aliases, collapsed) is untouched by `reconcile`, save what
    // `forget` above dropped for non-Sessions.
    //
    // One `Standing` per id (M1) closes what used
    // to be two hand-written repairs run every tick: a Card the union just Raised out of an
    // adoption burial no longer needs `adopted` swept for it, and a Card no longer buried no
    // longer needs its burial provenance dropped separately — inserting `Standing::Raised`
    // *replaces* whatever `Standing::Buried`/`Standing::AdoptedBurial` was there, structurally,
    // rather than leaving two sets to reconcile against each other. The two writes below can never
    // fight over the same id either: `onboarded_buried` is already `catalog.difference(&tracked_after)`
    // (see above), so an id in one is never in the other.
    if let Some(buried) = onboarded_buried {
        // Provenance, written in the same breath as the burial it describes: everything this pass
        // buries is `Standing::AdoptedBurial`, so all of it is auto-Raisable later, and none of it
        // is a person's decision (`ADR-0011`). The pass runs at most once in a `TrackingState`'s
        // life (`is_untouched`'s own guard), so this never overwrites a user's own
        // `Standing::Buried` with an adoption record.
        tracking
            .standing
            .extend(buried.into_iter().map(|id| (id, Standing::AdoptedBurial)));
    }
    for id in tracked_after {
        tracking.standing.insert(id, Standing::Raised);
    }
    tracking.group_order = placement.group_order;
    tracking.card_order = placement.card_order;

    let changed = tracking != original;

    // `ADR-0043`'s 2026-11-16 amendment: the removal's gates 6 and 6b read a living Session's process's working folder
    // when the Session's own folder is empty or relative. Only the pids Rule L1 confirmed this tick, only where the
    // process table attributes the pid to the Session's own Harness (a reused pid is not its process), only for a
    // Harness whose working folder was measured to be its launch folder. Nothing here draws or stores a folder.
    let working_folder_pids: BTreeMap<CardId, Vec<Pid>> = liveness
        .iter()
        .filter(|(id, _)| crate::worktree_remove::working_folder_measured(id.harness))
        .filter_map(|(id, live)| {
            if live.pids.is_empty() {
                return None;
            }
            let pids: Vec<Pid> =
                live.pids
                    .iter()
                    .copied()
                    .filter(|pid| {
                        snapshot.processes.iter().any(|process| {
                            process.pid == *pid && process.harness == Some(id.harness)
                        })
                    })
                    .collect();
            if pids.is_empty() {
                return None;
            }
            let folder = session_folder(snapshot, &events, id);
            if !folder.as_os_str().is_empty() && folder.is_absolute() {
                return None;
            }
            Some((id.clone(), pids))
        })
        .collect();
    Reconciled {
        tracking,
        changed,
        derived: Derived {
            tick: snapshot.tick,
            crypts: placement.crypts,
            cards: placement.cards,
            hidden_crypts: placement.hidden_crypts,
        },
        refusals,
        uncarded_agents,
        working_folder_pids,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ATTENTION_VALIDITY_MILLIS, CLOCK_SKEW_TOLERANCE_MILLIS, Claim, Derived,
        PANE_LINK_VALIDITY_MILLIS, PortReach, Reconciled, RepoOutcome, RepoResolution,
        SPAWN_RECEIPT_VALIDITY_MILLIS, STATE_SIGNAL_VALIDITY_MILLIS, TickSnapshot, TtyProcessReach,
        is_fresh, pane_facts_index, pane_title_signal, reconcile,
    };
    use crate::domain::{
        AttributedProcess, Card, CardId, CardState, Contested, Crypt, CryptId, DegradedSurface,
        HarnessKind, PaneId, SessionId, SessionListing, Standing, StateReason, TickId, Timestamp,
        TrackingState, TrackingStateParts, VerifiedPane, WorktreeBadge,
    };
    use crate::events_fold::{
        DeliveryIndex, FoldedEvents, HookEvent, HookEventKind, HookHarness, TransitionKind,
    };
    use crate::ports::{
        ActivityHint, DEFAULT_WORKSPACE, Evidence, HarnessObservation, HarnessReach,
        PaneObservation, Pid, ProcessObservation, SHADOWREALM_WORKSPACE, SessionSignal,
        SignalSource, SpawnReceipt, TtyName,
    };
    use crate::screen::{SCREEN_VALIDITY_MILLIS, ScreenObservation};
    use proptest::prelude::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    /// The tick every test derives from; `VerifiedPane`s must carry exactly this.
    const TICK: u64 = 7;
    /// The shell's stamp for the pass. Absolute, so a test can place a signal before or after it.
    const NOW: i64 = 1_700_000_000_000;
    const PROJ: &str = "/w/proj";
    const WORKTREE: &str = "/w/proj-fix";
    const SCRATCH: &str = "/w/scratch";
    const TTY: &str = "ttys004";
    const OTHER_TTY: &str = "ttys005";
    /// The pid the live scaffold's status file names and the process table confirms.
    const LIVE_PID: u32 = 4_321;
    /// The pane the live scaffold's Session sits in.
    const LIVE_PANE: u64 = 1;

    fn now() -> Timestamp {
        Timestamp::new(NOW)
    }

    /// A stamp `millis` in the past — how every test says "fresh" or "stale" out loud.
    fn ago(millis: i64) -> Timestamp {
        Timestamp::new(NOW - millis)
    }

    fn claude(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new(session.to_owned()),
        }
    }

    fn opencode(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::Opencode,
            session: SessionId::new(session.to_owned()),
        }
    }

    fn listing(id: CardId, title: &str, folder: &str) -> SessionListing {
        SessionListing {
            id,
            title: title.to_owned(),
            title_is_derived: false,
            folder: PathBuf::from(folder),
            last_active: Some(ago(1_000)),
        }
    }

    /// A status file naming the Session's process — the L1 liveness path.
    fn pid_signal(session: &str, pid: u32, observed_at: Option<Timestamp>) -> SessionSignal {
        SessionSignal {
            session: SessionId::new(session.to_owned()),
            source: SignalSource::StatusFile,
            observed_at,
            evidence: Evidence::Process { pid: Pid::new(pid) },
        }
    }

    /// The harness's own view of what a Session is doing — a claim, corroboration only.
    fn hint_signal(
        session: &str,
        hint: ActivityHint,
        observed_at: Option<Timestamp>,
    ) -> SessionSignal {
        sourced_hint(SignalSource::SessionStore, session, hint, observed_at)
    }

    /// The same claim, attributed to a named source — what the independence rule turns on.
    fn sourced_hint(
        source: SignalSource,
        session: &str,
        hint: ActivityHint,
        observed_at: Option<Timestamp>,
    ) -> SessionSignal {
        SessionSignal {
            session: SessionId::new(session.to_owned()),
            source,
            observed_at,
            evidence: Evidence::Activity(hint),
        }
    }

    /// A pid named by a specific source, so a test can put the naming and the claiming in one
    /// file or in two.
    fn sourced_pid(
        source: SignalSource,
        session: &str,
        pid: u32,
        observed_at: Option<Timestamp>,
    ) -> SessionSignal {
        SessionSignal {
            source,
            ..pid_signal(session, pid, observed_at)
        }
    }

    fn program_observation(
        harness: HarnessKind,
        reach: HarnessReach,
        sessions: Vec<SessionListing>,
        signals: Vec<SessionSignal>,
    ) -> HarnessObservation {
        HarnessObservation {
            harness,
            at: now(),
            reach,
            sessions,
            signals,
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }
    }

    fn pane_observation(id: u64, tty: Option<&str>, cwd: Option<&str>) -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(id),
            tab: crate::domain::TabId::new(1),
            window: crate::domain::WindowId::new(1),
            workspace: crate::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: cwd.map(PathBuf::from),
            tty: tty.map(|name| TtyName::new(name.to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    /// A Claude Code process, attributed as one by the shell — what `ps` plus
    /// `recognize_agent_process` produce for a bare `claude` invocation.
    fn process(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(TtyName::new(tty.to_owned())),
            command: "claude".to_owned(),
            args: "claude".to_owned(),
            harness: Some(HarnessKind::ClaudeCode),
            forwards_sessions: false,
            names_session: None,
        }
    }

    /// A process the shell attributed to `harness` — the L2 attribution test's positive case.
    fn agent_process(pid: u32, tty: &str, harness: HarnessKind) -> ProcessObservation {
        let name = match harness {
            HarnessKind::ClaudeCode => "claude",
            HarnessKind::Opencode => "opencode",
            HarnessKind::Omp => "omp",
        };
        ProcessObservation {
            command: name.to_owned(),
            args: name.to_owned(),
            harness: Some(harness),
            ..process(pid, tty)
        }
    }

    /// The leftover login shell in a pane whose agent has quit: occupying the tty, attributed to
    /// no Harness and forwarding no session. The user-observed bug's whole cast.
    fn shell_process(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            command: "zsh".to_owned(),
            args: "-zsh".to_owned(),
            harness: None,
            ..process(pid, tty)
        }
    }

    /// A terminal-session forwarder occupying the tty — `tmux attach`, an inbound `ssh`, and the
    /// like — attributed to no Harness, but carrying the one fact that waives Rule L2's
    /// attribution test: the pane's real workload may legitimately live on a pty this pass never
    /// inspects.
    fn forwarder_process(pid: u32, tty: &str) -> ProcessObservation {
        ProcessObservation {
            command: "tmux".to_owned(),
            args: "tmux attach".to_owned(),
            harness: None,
            forwards_sessions: true,
            names_session: None,
            ..process(pid, tty)
        }
    }

    fn repo(folder: &str, outcome: RepoOutcome) -> RepoResolution {
        RepoResolution {
            folder: PathBuf::from(folder),
            outcome,
        }
    }

    fn in_repository(folder: &str, root: &str, worktree: Option<WorktreeBadge>) -> RepoResolution {
        // A worktree's own toplevel is `folder` itself in every pre-existing fixture (none of
        // them probe a subdirectory of a worktree); the main working tree's toplevel is `root`.
        // Compiler-forced by `RepoOutcome::Repository` gaining `toplevel` (R-tests Form 1) —
        // computed here so no caller of this fixture needed touching.
        let toplevel = if worktree.is_some() {
            PathBuf::from(folder)
        } else {
            PathBuf::from(root)
        };
        repo(
            folder,
            RepoOutcome::Repository {
                root: PathBuf::from(root),
                toplevel,
                worktree,
            },
        )
    }

    fn hook(session: &str, kind: &str, at: Timestamp, position: u64) -> HookEvent {
        hook_of(HarnessKind::ClaudeCode, session, kind, at, position)
    }

    /// The same event from a named Harness's Integration — opencode's plugin writes these
    /// too, and its Cards are the ones with no pid anywhere.
    fn hook_of(
        harness: HarnessKind,
        session: &str,
        kind: &str,
        at: Timestamp,
        position: u64,
    ) -> HookEvent {
        HookEvent {
            // No note and no tool: what every event file written before those fields existed
            // looks like, and what keeps a `Notification` here meaning exactly what it meant
            // then.
            note: None,
            tool: None,
            harness: HookHarness::Known(harness),
            session: SessionId::new(session.to_owned()),
            kind: HookEventKind::from_wire(kind),
            cwd: PathBuf::from(PROJ),
            pane: Some(PaneId::new(LIVE_PANE)),
            at,
            position: DeliveryIndex::new(position),
            aborted: false,
            level: None,
        }
    }

    fn tracking_of(tracked: &[CardId], buried: &[CardId]) -> TrackingState {
        TrackingState::from_parts(TrackingStateParts {
            tracked: tracked.iter().cloned().collect(),
            buried: buried.iter().cloned().collect(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    /// A port that answered — every test starts from a tick where looking worked, and the ones
    /// about degradation say otherwise out loud.
    fn readable() -> PortReach {
        PortReach::Read
    }

    /// A port that could not be read: the shape of a `wezterm cli` timeout or a `ps` that would
    /// not run.
    fn unreadable(expected: &str, found: &str) -> PortReach {
        PortReach::Unreadable {
            expected: expected.to_owned(),
            found: found.to_owned(),
        }
    }

    /// One tick under construction: a test states only what it is about.
    #[derive(Debug)]
    struct World {
        panes: Vec<PaneObservation>,
        panes_reach: PortReach,
        processes: Vec<ProcessObservation>,
        processes_reach: PortReach,
        programs: Vec<HarnessObservation>,
        repos: Vec<RepoResolution>,
        /// The shell's spawn receipts (`ADR-0007`) — empty in every test that is not about them.
        spawns: Vec<SpawnReceipt>,
        /// `TickSnapshot::home` — `None` in every test that is not about the `~` Crypt title.
        home: Option<PathBuf>,
        /// `TickSnapshot::lineage` — the empty resolution in every test that is not about Rule Ln.
        lineage: crate::lineage::LineageResolution,
        /// `TickSnapshot::screens` — empty in every test that is not about Rule Sc, which is what
        /// makes "a tick that read no screen answers exactly as it always did" the default rather
        /// than a claim.
        screens: Vec<ScreenObservation>,
        events: FoldedEvents,
        tracking: TrackingState,
        /// The borrowed rule-set `reconcile` takes — the zero-rule set in every test that is not
        /// about Rule Tl, which is the contribution a refused manifest makes: nothing.
        rules: crate::rules::RuleSet,
    }

    impl Default for World {
        fn default() -> Self {
            Self {
                panes: Vec::new(),
                panes_reach: readable(),
                processes: Vec::new(),
                processes_reach: readable(),
                programs: Vec::new(),
                repos: Vec::new(),
                spawns: Vec::new(),
                home: None,
                lineage: crate::lineage::LineageResolution::default(),
                screens: Vec::new(),
                events: FoldedEvents::new(),
                tracking: TrackingState::default(),
                rules: crate::rules::RuleSet::new(Vec::new()),
            }
        }
    }

    /// The per-tty record a whole-table `PortReach` used to stand for: `Read` means every tty
    /// answered, and `Unreadable` means none of this world's ttys did. Fixtures that predate the
    /// keyed reach say one thing about the whole listing, and this is that thing, per tty.
    fn folded_tty_reach(reach: &PortReach, panes: &[PaneObservation]) -> TtyProcessReach {
        match reach {
            PortReach::Read => TtyProcessReach::EveryTtyAnswered,
            PortReach::Unreadable { found, .. } => TtyProcessReach::from_failures(
                panes
                    .iter()
                    .filter_map(|pane| pane.tty.clone())
                    .map(|tty| (tty, found.clone()))
                    .collect(),
            ),
        }
    }

    impl World {
        fn absorb(&mut self, event: HookEvent) -> &mut Self {
            self.events.absorb(event);
            self
        }

        fn snapshot(&self) -> TickSnapshot {
            TickSnapshot {
                tick: TickId::new(TICK),
                now: now(),
                panes: self.panes.clone(),
                panes_reach: self.panes_reach.clone(),
                processes: self.processes.clone(),
                processes_reach: self.processes_reach.clone(),
                tty_processes_reach: folded_tty_reach(&self.processes_reach, &self.panes),
                ttyless_processes_reach: crate::tick_schedule::SampleReach::Fresh,
                programs: self.programs.clone(),
                repos: self.repos.clone(),
                spawns: self.spawns.clone(),
                home: self.home.clone(),
                lineage: self.lineage.clone(),
                screens: self.screens.clone(),
                attended: Vec::new(),
                delivery_watermark: None,
                focus: crate::ports::FocusReading::NoClients,
                plain_folders: std::collections::BTreeMap::new(),
                crypts: Vec::new(),
            }
        }

        fn run(&self) -> Reconciled {
            reconcile(
                &self.snapshot(),
                &self.events,
                self.tracking.clone(),
                &self.rules,
            )
        }
    }

    /// One live Claude Code Session `s1` in `PROJ`, and nothing said about what it is doing:
    /// catalogued, its pid named by a fresh status file and confirmed running on the tty of
    /// pane 1, whose cwd matches. Tests about a *state* add exactly one claim to this.
    fn live_session() -> World {
        World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![process(LIVE_PID, TTY)],
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![listing(claude("s1"), "fix the parser", PROJ)],
                vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        }
    }

    /// Rule Dn's gate 1 declines Rule Tr's Idle on its own (`ADR-0040`): even beside an unseen
    /// turn-end edge — which Rule Tr's G2 never lets coexist with it today — a refused turn is
    /// never Done. Pins the decline so it cannot silently rest on G2 alone.
    #[test]
    fn derive_done_declines_a_refused_idle_even_beside_an_unseen_turn_end() {
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));
        let mut snapshot = world.snapshot();
        snapshot.delivery_watermark = Some(BTreeMap::new());
        let fact = |reason| super::CardFacts {
            state: CardState::Idle,
            reason,
            pane: None,
            agent: None,
            title: String::new(),
            folder: PathBuf::from(PROJ),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            surface: super::SurfaceVerdict::default(),
            cause: None,
        };
        for (reason, expected) in [
            (StateReason::SignalsAgree, CardState::Done),
            (StateReason::RequestRefused, CardState::Idle),
        ] {
            let mut facts = BTreeMap::from([(claude("s1"), fact(reason))]);
            let mut tracking = TrackingState::default();
            super::derive_done(&snapshot, &world.events, &mut tracking, &mut facts);
            assert_eq!(facts[&claude("s1")].state, expected, "{reason:?}");
        }
    }

    /// The same Session, catalogued but with nothing running and no pane — the Dead scaffold.
    fn dead_session() -> World {
        World {
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![listing(claude("s1"), "fix the parser", PROJ)],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        }
    }

    /// [`dead_session`] with the Card already tracked, so it is *rendered*: `reconcile`
    /// auto-Raises live Sessions only, and a reason is only observable on a Card that exists.
    fn tracked_dead_session() -> World {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world
    }

    // ---- The argv channel and the spawn receipt (`ADR-0002`'s 2026-08-09 addendum, `ADR-0007`) --

    /// An opencode process whose command line names its Session — the whole evidence base of the
    /// argv channel, as `agentlemancer::gather` hands it over.
    fn argv_named_process(pid: u32, tty: Option<&str>, id: &CardId) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: tty.map(|name| TtyName::new(name.to_owned())),
            command: "opencode".to_owned(),
            args: format!("opencode --session {}", id.session.as_str()),
            harness: Some(HarnessKind::Opencode),
            forwards_sessions: false,
            names_session: Some(id.clone()),
        }
    }

    #[test]
    fn a_process_whose_argv_names_a_session_keeps_that_card_alive() {
        // The incident verbatim: a resumed opencode Session with no hook pane (a WezTerm restart
        // took it), no pid in its own store, and a live process the process table can name.
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some("/w/proj"))],
            processes: vec![argv_named_process(555, Some("ttys009"), &id)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            ..World::default()
        };

        let derived = world.run().derived;

        assert_ne!(
            state_of(&derived, &id),
            Some(CardState::Dead),
            "the OS says a process invoked for this Session is running right now"
        );
    }

    #[test]
    fn an_argv_named_process_puts_its_session_in_the_one_pane_on_its_tty() {
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some("/w/proj"))],
            processes: vec![argv_named_process(555, Some("ttys009"), &id)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            ..World::default()
        };

        let derived = world.run().derived;

        assert_eq!(
            card_of(&derived, &id).and_then(|card| card.pane.as_ref().map(VerifiedPane::pane)),
            Some(PaneId::new(9)),
            "an observation of how the process was invoked may mint a link a stale claim may not"
        );
    }

    #[test]
    fn two_processes_naming_one_session_on_two_ttys_mint_no_pane_at_all() {
        // The double-spawn itself. Ambiguity mints nothing — and the Card is still alive, which
        // is what stops a third press.
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![
                pane_observation(8, Some("ttys008"), Some("/w/proj")),
                pane_observation(9, Some("ttys009"), Some("/w/proj")),
            ],
            processes: vec![
                argv_named_process(555, Some("ttys008"), &id),
                argv_named_process(556, Some("ttys009"), &id),
            ],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            ..World::default()
        };

        let derived = world.run().derived;

        assert!(
            card_of(&derived, &id).is_some_and(|card| card.pane.is_none()),
            "two panes claiming one Session is a doubt, and doubt mints nothing"
        );
        assert_ne!(state_of(&derived, &id), Some(CardState::Dead));
    }

    #[test]
    fn an_argv_session_id_no_program_holds_mints_no_card_of_its_own() {
        // Guard 2 of the addendum: this channel may only ever speak about Sessions another family
        // already knows. A stranger's command line is invisible.
        let stranger = opencode("ses_not_in_any_catalog");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some("/w/proj"))],
            processes: vec![argv_named_process(555, Some("ttys009"), &stranger)],
            ..World::default()
        };

        let derived = world.run().derived;

        assert!(
            card_of(&derived, &stranger).is_none(),
            "argv never adds a candidate Card and never auto-Raises: {:?}",
            derived.cards
        );
    }

    #[test]
    fn an_argv_named_process_with_no_tty_is_detached_rather_than_placed() {
        let id = opencode("ses_01dc78c5");
        let world = World {
            processes: vec![argv_named_process(555, None, &id)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "scripted", "/w/proj")],
                Vec::new(),
            )],
            ..World::default()
        };

        let derived = world.run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert!(card.pane.is_none(), "no tty is no pane, as everywhere else");
                assert!(
                    card.detached,
                    "alive with no terminal is a fact Jump and Call must refuse honestly"
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    // ---- Rule C — Contested (the wave-19 review's finding 2, and the user's own machine) -----

    /// The world on 2026-08-09: one opencode Session, two resumed processes, panes 8 and 9.
    fn two_bodies(id: &CardId) -> World {
        World {
            panes: vec![
                pane_observation(8, Some("ttys008"), Some("/w/proj")),
                pane_observation(9, Some("ttys009"), Some("/w/proj")),
            ],
            processes: vec![
                argv_named_process(555, Some("ttys008"), id),
                argv_named_process(556, Some("ttys009"), id),
            ],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed twice", "/w/proj")],
                Vec::new(),
            )],
            ..World::default()
        }
    }

    #[test]
    fn two_processes_running_one_session_in_two_panes_badge_the_card_contested() {
        let id = opencode("ses_01dc78c5");

        let derived = two_bodies(&id).run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert_eq!(
                    card.contested,
                    Some(Contested {
                        first: PaneId::new(8),
                        second: PaneId::new(9),
                        rest: Vec::new(),
                    }),
                    "the fact reconcile holds precisely, finally on a surface: there are two of \
                     them, here and here"
                );
                assert!(
                    card.pane.is_none(),
                    "and still no pane an action may target"
                );
                assert!(
                    !card.detached,
                    "two terminals is the opposite of no terminal"
                );
                assert_ne!(card.state, CardState::Dead);
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    #[test]
    fn one_process_in_one_pane_is_never_contested() {
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some("/w/proj"))],
            processes: vec![argv_named_process(555, Some("ttys009"), &id)],
            ..two_bodies(&id)
        };

        let derived = world.run().derived;

        assert_eq!(
            card_of(&derived, &id).map(|card| card.contested.clone()),
            Some(None),
            "the ordinary case is `None`, and `None` means exactly not contested"
        );
    }

    #[test]
    fn two_processes_sharing_one_pane_are_one_body_not_two() {
        // A runtime that forks — a supervisor and its worker on one tty — is two rows in `ps` and
        // one agent on screen. Rule C is narrowed to *panes* precisely so that is not a claim.
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some("/w/proj"))],
            processes: vec![
                argv_named_process(555, Some("ttys009"), &id),
                argv_named_process(556, Some("ttys009"), &id),
            ],
            ..two_bodies(&id)
        };

        let derived = world.run().derived;

        assert_eq!(
            card_of(&derived, &id).map(|card| card.contested.clone()),
            Some(None)
        );
    }

    #[test]
    fn a_contested_card_keeps_whatever_state_its_own_signals_derived() {
        // A badge, never a state (CONTEXT.md "Contested"), pinned the same way the Shadowrealm's
        // and Detached's are: a contested Session that is Waiting still reads as Waiting.
        let id = opencode("ses_01dc78c5");
        let mut world = two_bodies(&id);
        world.programs = vec![program_observation(
            HarnessKind::Opencode,
            HarnessReach::Read,
            vec![listing(id.clone(), "resumed twice", "/w/proj")],
            vec![
                hint_signal(
                    "ses_01dc78c5",
                    ActivityHint::NeedsAttention,
                    Some(ago(1_000)),
                ),
                sourced_hint(
                    SignalSource::StatusFile,
                    "ses_01dc78c5",
                    ActivityHint::NeedsAttention,
                    Some(ago(1_000)),
                ),
            ],
        )];

        let derived = world.run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert_eq!(card.state, CardState::Waiting);
                assert_eq!(
                    card.contested,
                    Some(Contested {
                        first: PaneId::new(8),
                        second: PaneId::new(9),
                        rest: Vec::new(),
                    })
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    /// A receipt for `id`, stamped `millis` ago.
    fn receipt(id: &CardId, millis: i64) -> SpawnReceipt {
        SpawnReceipt {
            card: id.clone(),
            pane: PaneId::new(12),
            at: ago(millis),
        }
    }

    #[test]
    fn a_card_agentlemancer_just_resumed_reads_unknown_starting_rather_than_dead() {
        let id = opencode("ses_01dc78c5");
        let world = World {
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            spawns: vec![receipt(&id, 3_000)],
            ..World::default()
        };

        let derived = world.run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert_eq!(
                    card.state,
                    CardState::Unknown,
                    "the spawn happened; claiming Dead would invite a second one"
                );
                assert!(
                    matches!(card.reason, StateReason::JustSpawned { millis } if millis == 3_000),
                    "the reason carries the receipt's own age: {:?}",
                    card.reason
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    #[test]
    fn an_expired_receipt_restores_exactly_the_behaviour_that_existed_without_receipts() {
        let id = opencode("ses_01dc78c5");
        let world = World {
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            spawns: vec![receipt(&id, SPAWN_RECEIPT_VALIDITY_MILLIS + 1)],
            ..World::default()
        };

        let derived = world.run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert_eq!(card.state, CardState::Dead);
                assert_eq!(
                    card.reason,
                    StateReason::NoLiveProcess,
                    "no residue: an expired receipt leaves nothing behind"
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    #[test]
    fn a_receipt_never_makes_a_card_claim_more_than_unknown() {
        // A receipt says agentlemancer started something. It is not liveness, it is not a pane, and it
        // can never support Busy, Waiting, or Idle however loudly the hooks claim one.
        let id = opencode("ses_01dc78c5");
        let world = World {
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                vec![hint_signal(
                    "ses_01dc78c5",
                    ActivityHint::AtPrompt,
                    Some(ago(1_000)),
                )],
            )],
            spawns: vec![receipt(&id, 1_000)],
            ..World::default()
        };

        let derived = world.run().derived;

        match card_of(&derived, &id) {
            Some(card) => {
                assert_eq!(
                    card.state,
                    CardState::Unknown,
                    "no live-process evidence means no state above Unknown, receipt or not"
                );
                assert!(card.pane.is_none(), "a receipt mints no pane");
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    #[test]
    fn a_spawn_whose_process_died_instantly_reads_starting_and_then_honestly_dead() {
        // The 2026-08-10 incident, as the Card sees it (`ADR-0010`): the pane opened, the harness
        // could not be resolved, and the process was gone before any signal existed. No new
        // surface answers this — the two the receipt already has do, in order, and this pins that
        // they still do: `Unknown · starting` while the receipt stands, then plain `Dead` with
        // `NoLiveProcess` once it lapses. Never Idle, never a receipt that outlives its window.
        let id = opencode("ses_0150f8a11");
        let world = |receipt_age| World {
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", "/w/proj")],
                Vec::new(),
            )],
            // No pane, no process, no signal: exactly what a spawn that died on exec leaves.
            spawns: vec![receipt(&id, receipt_age)],
            ..World::default()
        };

        let starting = world(1_000).run().derived;
        match card_of(&starting, &id) {
            Some(card) => {
                assert_eq!(card.state, CardState::Unknown);
                assert!(
                    matches!(card.reason, StateReason::JustSpawned { .. }),
                    "while the receipt stands the honest answer is `starting`: {:?}",
                    card.reason
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }

        let lapsed = world(SPAWN_RECEIPT_VALIDITY_MILLIS + 1).run().derived;
        match card_of(&lapsed, &id) {
            Some(card) => {
                assert_eq!(
                    card.state,
                    CardState::Dead,
                    "nothing ever reported, so the Card must say so rather than keep waiting"
                );
                assert_eq!(
                    card.reason,
                    StateReason::NoLiveProcess,
                    "the reason is the diagnosis: no process was ever seen for this Session"
                );
            }
            None => panic!("the Session is listed, so it has a Card"),
        }
    }

    fn card_of<'d>(derived: &'d Derived, id: &CardId) -> Option<&'d Card> {
        derived.cards.iter().find(|card| &card.id == id)
    }

    fn state_of(derived: &Derived, id: &CardId) -> Option<CardState> {
        card_of(derived, id).map(|card| card.state)
    }

    /// The rule that produced a Card's state (ADR-0006). Asserted beside `state_of` wherever the
    /// *reason* is the thing under test, so a Card can never quietly derive the right state from
    /// the wrong rule.
    fn reason_of(derived: &Derived, id: &CardId) -> Option<StateReason> {
        card_of(derived, id).map(|card| card.reason)
    }

    /// Whether a Card carries the `detached` badge (Rule Dt).
    fn detached_of(derived: &Derived, id: &CardId) -> Option<bool> {
        card_of(derived, id).map(|card| card.detached)
    }

    fn group_of<'d>(derived: &'d Derived, id: &CardId) -> Option<&'d Crypt> {
        derived.crypts.iter().find(|crypt| crypt.cards.contains(id))
    }

    // ---- Rule Ln: Lineage (`ADR-0012`) ------------------------------------------------------

    /// A confirmed continuation, as `agentlemancer_core::lineage` would resolve it from real files.
    fn continues(successor: &CardId, predecessor: &CardId) -> crate::lineage::LineageFacts {
        crate::lineage::LineageFacts {
            id: successor.clone(),
            candidates: vec![crate::lineage::LineageCandidate {
                predecessor: predecessor.clone(),
                first_uuid: crate::lineage::Presence::Present,
                last_uuid: crate::lineage::Presence::Absent,
            }],
            rooted_here: false,
        }
    }

    fn no_lineage(id: &CardId) -> crate::lineage::LineageFacts {
        crate::lineage::LineageFacts {
            id: id.clone(),
            candidates: Vec::new(),
            rooted_here: false,
        }
    }

    /// Two Sessions in one folder, both tracked and both catalogued, with the given states'
    /// evidence supplied by the caller. `head` continues `ancestor`.
    fn lineage_world(ancestor_alive: bool) -> World {
        let head = claude("head");
        let ancestor = claude("ancestor");
        let mut signals = Vec::new();
        let mut processes = Vec::new();
        let mut panes = Vec::new();
        if ancestor_alive {
            signals.push(pid_signal("ancestor", LIVE_PID, Some(ago(1_000))));
            processes.push(process(LIVE_PID, TTY));
            panes.push(pane_observation(LIVE_PANE, Some(TTY), Some(PROJ)));
        }
        World {
            panes,
            processes,
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![
                    listing(head.clone(), "the live line", PROJ),
                    listing(ancestor.clone(), "the old line", PROJ),
                ],
                signals,
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            lineage: crate::lineage::resolve(&[no_lineage(&ancestor), continues(&head, &ancestor)]),
            tracking: tracking_of(&[head, ancestor], &[]),
            ..World::default()
        }
    }

    #[test]
    fn a_dead_ancestor_folds_behind_its_head_and_the_head_is_not_superseded() {
        let derived = lineage_world(false).run().derived;

        let head = card_of(&derived, &claude("head")).cloned();
        let Some(head) = head else {
            panic!("the head must have a Card")
        };
        assert_eq!(head.lineage.folded, vec![claude("ancestor")]);
        assert!(!head.lineage.superseded);

        let Some(ancestor) = card_of(&derived, &claude("ancestor")) else {
            panic!("the ancestor still has a Card — folding is a rearrangement, not a removal")
        };
        assert!(ancestor.lineage.superseded);
        assert!(
            ancestor.lineage.folded.is_empty(),
            "expected `ancestor.lineage.folded` to be empty, got {:?}",
            ancestor.lineage.folded
        );
    }

    #[test]
    fn a_living_ancestor_is_never_folded_because_hiding_it_would_lie_about_state() {
        // The honesty exception (prime directive). It keeps its own full Card and wears the
        // badge; it folds in on a later tick, once it is dead and hiding it costs nothing.
        let derived = lineage_world(true).run().derived;

        let Some(head) = card_of(&derived, &claude("head")) else {
            panic!("the head must have a Card")
        };
        assert!(
            head.lineage.folded.is_empty(),
            "nothing folds while the ancestor is alive"
        );

        let Some(ancestor) = card_of(&derived, &claude("ancestor")) else {
            panic!("a living ancestor keeps its own Card")
        };
        assert_ne!(ancestor.state, CardState::Dead);
        assert!(
            ancestor.lineage.superseded,
            "Superseded is a relation, never a state — a live Superseded Session reads live"
        );
    }

    #[test]
    fn a_buried_ancestor_is_neither_folded_nor_counted_because_bury_outranks_folding() {
        // Bury is the user's own choice and it is what makes the exclusion free: a buried
        // Session has no Card at all, so there is nothing for the fold to hold or to count.
        let mut world = lineage_world(false);
        world.tracking = tracking_of(&[claude("head")], &[claude("ancestor")]);

        let derived = world.run().derived;

        let Some(head) = card_of(&derived, &claude("head")) else {
            panic!("the head must have a Card")
        };
        assert!(
            head.lineage.folded.is_empty(),
            "expected `head.lineage.folded` to be empty, got {:?}",
            head.lineage.folded
        );
        assert_eq!(card_of(&derived, &claude("ancestor")), None);
    }

    #[test]
    fn an_ancestor_in_another_group_keeps_its_own_row_rather_than_leaving_its_group() {
        let head = claude("head");
        let ancestor = claude("ancestor");
        let elsewhere = "/w/other";
        let world = World {
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![
                    listing(head.clone(), "the live line", PROJ),
                    listing(ancestor.clone(), "the old line", elsewhere),
                ],
                Vec::new(),
            )],
            repos: vec![
                in_repository(PROJ, PROJ, None),
                in_repository(elsewhere, elsewhere, None),
            ],
            lineage: crate::lineage::resolve(&[no_lineage(&ancestor), continues(&head, &ancestor)]),
            tracking: tracking_of(&[head.clone(), ancestor.clone()], &[]),
            ..World::default()
        };

        let derived = world.run().derived;

        let Some(head_card) = card_of(&derived, &head) else {
            panic!("the head must have a Card")
        };
        assert!(
            head_card.lineage.folded.is_empty(),
            "expected `head_card.lineage.folded` to be empty, got {:?}",
            head_card.lineage.folded
        );
        assert!(group_of(&derived, &ancestor).is_some());
    }

    #[test]
    fn folding_never_moves_a_card_out_of_its_group_or_changes_a_state() {
        // Rule Ln is a rearrangement of rows: every folded ancestor is still a Card, still in its
        // Crypt, and still says exactly what the state rules said about it.
        let derived = lineage_world(false).run().derived;

        let Some(crypt) = group_of(&derived, &claude("head")) else {
            panic!("the head is in a Group")
        };
        assert!(
            crypt.cards.contains(&claude("ancestor")),
            "the fold is the renderer's business; reconcile keeps the Card where it belongs"
        );
        assert_eq!(
            state_of(&derived, &claude("ancestor")),
            Some(CardState::Dead)
        );
    }

    #[test]
    fn a_tick_with_no_lineage_at_all_produces_exactly_the_cards_it_always_did() {
        let derived = live_session().run().derived;

        for card in &derived.cards {
            assert_eq!(card.lineage, crate::domain::CardLineage::default());
        }
    }

    // ---- Rule W: the Shadowrealm badge ------------------------------------------------------

    /// [`live_session`], with its pane's window in `workspace` — an observation, and nothing
    /// remembered (`ADR-0009`'s 2026-08-10 addendum).
    fn session_in_workspace(workspace: &str) -> World {
        World {
            panes: vec![PaneObservation {
                is_active: false,
                workspace: workspace.to_owned(),
                ..pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))
            }],
            ..live_session()
        }
    }

    /// The live incident of 2026-08-10: an opencode Session resurrected through `--session`, whose
    /// *only* evidence is the argv channel (resume emits no hook event at all), banished into the
    /// Shadowrealm workspace. Every ingredient is the machine's own report: pane 23 on
    /// `/dev/ttys018` in workspace `shadowrealm`, and one `opencode --session …` process on that
    /// same tty.
    fn banished_argv_only_session() -> (CardId, World) {
        let id = opencode("ses_0150f8a11");
        let world = World {
            panes: vec![PaneObservation {
                is_active: false,
                workspace: SHADOWREALM_WORKSPACE.to_owned(),
                ..pane_observation(23, Some("/dev/ttys018"), Some(PROJ))
            }],
            processes: vec![argv_named_process(57_063, Some("/dev/ttys018"), &id)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", PROJ)],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        (id, world)
    }

    /// The incident in full, every value read off the machine it happened on: the Session was
    /// created six and a half hours earlier in **pane 1**, and its plugin's two events (the only
    /// ones it ever wrote — a resume emits none) still name that pane. Pane 1 is still there, and
    /// still in the same repository, so C-hook still recognises it; the agent itself has long
    /// since moved to pane 23, where the process table sees it *this tick*.
    fn the_banished_session_with_a_forgotten_hook_claim() -> (CardId, World) {
        let (id, mut world) = banished_argv_only_session();
        let six_hours = 6 * 60 * 60 * 1_000;
        world.panes.push(pane_observation(
            LIVE_PANE,
            Some("/dev/ttys001"),
            Some(PROJ),
        ));
        world.absorb(hook_of(
            HarnessKind::Opencode,
            id.session.as_str(),
            "session.created",
            ago(six_hours),
            1,
        ));
        world.absorb(hook_of(
            HarnessKind::Opencode,
            id.session.as_str(),
            "session.idle",
            ago(six_hours),
            2,
        ));
        (id, world)
    }

    #[test]
    fn a_forgotten_hook_claim_does_not_veto_this_ticks_own_sighting_of_the_agent() {
        // The bug, verbatim: `pane=none (no pane verified this tick)` for a Session the process
        // table places in pane 23 right now, because a hook event six hours old still named
        // pane 1 and the two disagreed. A claim too stale to mint on its own, and which this
        // tick cannot re-earn, is not evidence about where the Session is — so it may not
        // outvote the tick's own reading either.
        let (id, world) = the_banished_session_with_a_forgotten_hook_claim();

        match card_of(&world.run().derived, &id) {
            Some(card) => {
                assert_eq!(
                    card.pane.as_ref().map(VerifiedPane::pane),
                    Some(PaneId::new(23)),
                    "the process running this Session is on pane 23's tty, this tick"
                );
                assert!(
                    card.shadowrealm,
                    "and Rule W badges it, which is what tells the user where it went"
                );
            }
            None => panic!("the listed Session must have a Card"),
        }
    }

    #[test]
    fn a_forgotten_hook_claim_still_refuses_when_nothing_this_tick_places_the_agent() {
        // The other half of the same rule, and the reason it is safe: dropping a dead claim
        // never *mints* one. With the agent's own process gone from pane 23's tty, the stale
        // C-hook claim on pane 1 is all that is left, and it mints nothing — exactly as before.
        let (id, mut world) = the_banished_session_with_a_forgotten_hook_claim();
        world.processes.clear();

        assert_eq!(
            card_of(&world.run().derived, &id).and_then(|card| card.pane.clone()),
            None,
            "a stale claim that cannot be re-earned is not a target, then or now"
        );
    }

    #[test]
    fn a_banished_pane_minted_by_argv_alone_is_still_verified_and_badged() {
        // The user-observed bug: the Card read `Idle`, with no pane and therefore no badge, so
        // neither Jump nor the come-here gesture had anything to aim at and only
        // `gentle shadowrealm release` could bring the agent back. A banished pane is a first-class
        // verified pane — that is the whole design: Rule W badges it, and Call returns it.
        let (id, world) = banished_argv_only_session();

        match card_of(&world.run().derived, &id) {
            Some(card) => {
                assert_eq!(
                    card.pane.as_ref().map(VerifiedPane::pane),
                    Some(PaneId::new(23)),
                    "the Shadowrealm is where a pane *is*, never a reason to stop seeing it"
                );
                assert!(
                    card.shadowrealm,
                    "and Rule W badges the pane it can see, whatever minted it"
                );
                assert_ne!(
                    card.state,
                    CardState::Dead,
                    "the OS says this Session's process is running right now"
                );
            }
            None => panic!("the listed Session must have a Card"),
        }
    }

    #[test]
    fn a_banished_card_keeps_the_state_its_own_signals_derived_beside_the_badge() {
        // A badge, never a state, and never *instead* of one: the first Banish must not change
        // what the Card says it is doing (CONTEXT.md "Shadowrealm").
        let (id, banished) = the_banished_session_with_a_forgotten_hook_claim();
        let mut visible = the_banished_session_with_a_forgotten_hook_claim().1;
        for pane in &mut visible.panes {
            if pane.pane == PaneId::new(23) {
                pane.workspace = DEFAULT_WORKSPACE.to_owned();
            }
        }

        let (before, after) = (visible.run().derived, banished.run().derived);

        assert_eq!(
            card_of(&before, &id).map(|card| (card.state, card.reason)),
            card_of(&after, &id).map(|card| (card.state, card.reason)),
            "a Banish moves a pane; it says nothing about what the agent is doing"
        );
        assert_eq!(
            card_of(&before, &id).map(|card| card.shadowrealm),
            Some(false),
            "and only the banished one carries the badge"
        );
    }

    #[test]
    fn a_card_whose_pane_sits_in_the_shadowrealm_workspace_is_badged() {
        let derived = session_in_workspace(SHADOWREALM_WORKSPACE).run().derived;

        match card_of(&derived, &claude("s1")) {
            Some(card) => {
                assert!(
                    card.shadowrealm,
                    "its pane's window is in the Shadowrealm workspace"
                );
                assert_eq!(
                    card.state,
                    CardState::Unknown,
                    "a badge is never a state: the Session's own signals still decide that"
                );
                assert!(
                    card.pane.is_some(),
                    "and it is still a Jump target as far as Rule V is concerned"
                );
            }
            None => panic!("the live Session must have a Card"),
        }
    }

    #[test]
    fn a_card_in_the_default_workspace_is_not_badged() {
        assert_eq!(
            card_of(
                &session_in_workspace(DEFAULT_WORKSPACE).run().derived,
                &claude("s1")
            )
            .map(|card| card.shadowrealm),
            Some(false),
            "a pane in the default workspace is not in the Shadowrealm"
        );
    }

    #[test]
    fn a_dead_card_is_never_badged_because_it_has_no_pane_to_be_anywhere() {
        let world = World {
            tracking: tracking_of(&[claude("s1")], &[]),
            ..dead_session()
        };

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).map(|card| card.shadowrealm),
            Some(false)
        );
    }

    #[test]
    fn contradictory_observations_of_one_panes_workspace_badge_nothing() {
        // The same contradiction discipline `pane_facts_index` applies to `cwd`, with a narrower
        // consequence: a pane whose workspace this tick disagrees about is not badged, but it is
        // still a perfectly good Jump target.
        let world = World {
            panes: vec![
                PaneObservation {
                    is_active: false,
                    workspace: SHADOWREALM_WORKSPACE.to_owned(),
                    ..pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))
                },
                PaneObservation {
                    is_active: false,
                    workspace: DEFAULT_WORKSPACE.to_owned(),
                    ..pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))
                },
            ],
            ..live_session()
        };

        match card_of(&world.run().derived, &claude("s1")) {
            Some(card) => {
                assert!(!card.shadowrealm, "a contradiction supports no claim");
                assert!(card.pane.is_some(), "but the pane itself is uncontradicted");
            }
            None => panic!("the live Session must have a Card"),
        }
    }

    /// Two catalogued Sessions of `harness`, each alive through its own status file's pid (42 and
    /// 43), both processes on the one tty of one pane — and that pane's window in the Shadowrealm
    /// workspace. No hook event and no rule: Rule V alone puts both Cards in that pane.
    fn two_sessions_contesting_one_banished_pane(harness: HarnessKind) -> (CardId, CardId, World) {
        let (one, two) = (
            CardId {
                harness,
                session: SessionId::new("one".to_owned()),
            },
            CardId {
                harness,
                session: SessionId::new("two".to_owned()),
            },
        );
        let world = World {
            panes: vec![PaneObservation {
                is_active: false,
                workspace: SHADOWREALM_WORKSPACE.to_owned(),
                ..pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))
            }],
            processes: vec![
                agent_process(42, TTY, harness),
                agent_process(43, TTY, harness),
            ],
            programs: vec![program_observation(
                harness,
                HarnessReach::Read,
                vec![
                    listing(one.clone(), "one", PROJ),
                    listing(two.clone(), "two", PROJ),
                ],
                vec![
                    pid_signal("one", 42, Some(ago(1_000))),
                    pid_signal("two", 43, Some(ago(1_000))),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        (one, two, world)
    }

    #[test]
    fn a_contested_pane_in_the_shadowrealm_still_badges_both_claimants() {
        // Rule W reads Rule V's own answer, not its last word: the contested drop takes away a
        // *target* (Blast Radius), never the observation that the pane both Cards are in sits in
        // the Shadowrealm. Pinned for every harness as it read before Arc 14 (intent non-goals 3
        // and 6): pane and agent gone, badge kept, not detached.
        for harness in [
            HarnessKind::ClaudeCode,
            HarnessKind::Opencode,
            HarnessKind::Omp,
        ] {
            let (one, two, world) = two_sessions_contesting_one_banished_pane(harness);
            let derived = world.run().derived;
            for id in [&one, &two] {
                match card_of(&derived, id) {
                    Some(card) => {
                        assert_eq!(card.pane, None, "{id:?}: a contested pane is no target");
                        assert_eq!(card.agent, None, "{id:?}: nor is its process");
                        assert!(card.shadowrealm, "{id:?}: but the pane is still banished");
                        assert!(!card.detached, "{id:?}: and it is still in a pane");
                    }
                    None => panic!("{id:?}: the live Session must have a Card"),
                }
            }
        }
    }

    // ---- Rule F: freshness ------------------------------------------------------------------

    #[test]
    fn freshness_spans_the_window_and_stops_at_its_edge() {
        let window = 10_000;

        assert!(is_fresh(now(), now(), window), "a stamp of now is fresh");
        assert!(
            is_fresh(now(), ago(window), window),
            "the edge is inclusive"
        );
        assert!(
            !is_fresh(now(), ago(window + 1), window),
            "one millisecond past the window is stale, with no grace"
        );
    }

    #[test]
    fn a_stamp_from_the_future_is_tolerated_only_within_the_skew_allowance() {
        let window = 10_000;
        let just_ahead = Timestamp::new(NOW + CLOCK_SKEW_TOLERANCE_MILLIS);
        let far_ahead = Timestamp::new(NOW + CLOCK_SKEW_TOLERANCE_MILLIS + 1);

        assert!(
            is_fresh(now(), just_ahead, window),
            "two clocks, one machine"
        );
        assert!(
            !is_fresh(now(), far_ahead, window),
            "a stamp from the future is a contradiction, never clamped to zero age"
        );
    }

    #[test]
    fn freshness_survives_stamps_that_would_overflow_a_subtraction() {
        // Both operands come out of other programs' files; neither is validated anywhere.
        assert!(!is_fresh(
            Timestamp::new(i64::MAX),
            Timestamp::new(i64::MIN),
            STATE_SIGNAL_VALIDITY_MILLIS
        ));
        assert!(!is_fresh(
            Timestamp::new(i64::MIN),
            Timestamp::new(i64::MAX),
            STATE_SIGNAL_VALIDITY_MILLIS
        ));
    }

    #[test]
    fn the_state_that_summons_a_human_decays_first() {
        // A relation between constants, so it holds at compile time or not at all: tightening
        // one of the windows past the other must fail the build, not a test run.
        const {
            assert!(
                ATTENTION_VALIDITY_MILLIS < STATE_SIGNAL_VALIDITY_MILLIS,
                "Waiting summons a human, so its window is the tighter one"
            );
            assert!(CLOCK_SKEW_TOLERANCE_MILLIS > 0);
            assert!(CLOCK_SKEW_TOLERANCE_MILLIS < ATTENTION_VALIDITY_MILLIS);
        }
    }

    // ---- Rule G's input: the repo resolution mirror ------------------------------------------

    #[test]
    fn a_worktree_resolution_keeps_its_badge() {
        let badge = WorktreeBadge::from_untrusted("proj-fix", "fix");
        let resolution = in_repository(WORKTREE, PROJ, Some(badge.clone()));

        assert_eq!(resolution.badge(), Some(&badge));
    }

    #[test]
    fn every_outcome_that_is_not_a_repository_bears_no_badge() {
        // Exhaustive by construction: a new outcome must be added here to be covered.
        let outcomes = [
            RepoOutcome::PlainFolder,
            RepoOutcome::FolderGone,
            RepoOutcome::WorktreeLinkBroken {
                gitdir: PathBuf::from("/w/proj/.git/worktrees/proj-fix"),
            },
            RepoOutcome::Unresolved {
                expected: "a runnable git binary".to_owned(),
                found: "no such file or directory".to_owned(),
            },
        ];

        for outcome in outcomes {
            let resolution = repo(WORKTREE, outcome);

            assert_eq!(resolution.badge(), None);
        }
    }

    // ---- Rule D: Dead --------------------------------------------------------------------

    #[test]
    fn a_catalogued_session_with_no_live_process_evidence_is_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead)
        );
    }

    #[test]
    fn a_named_pid_that_is_not_in_the_process_table_is_not_liveness() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs = vec![program_observation(
            HarnessKind::ClaudeCode,
            HarnessReach::Read,
            vec![listing(claude("s1"), "fix the parser", PROJ)],
            vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
        )];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "these files outlive their processes: the pid must be running *now*"
        );
    }

    #[test]
    fn a_fresh_transition_without_live_process_evidence_is_still_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.absorb(hook("s1", "UserPromptSubmit", ago(1_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "a hook event is a claim about the past; only a process makes it about now"
        );
    }

    #[test]
    fn an_unreadable_program_store_never_declares_its_cards_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs = vec![program_observation(
            HarnessKind::ClaudeCode,
            HarnessReach::Unreadable {
                path: PathBuf::from("/home/u/.claude"),
                expected: "a readable session directory".to_owned(),
                found: "permission denied".to_owned(),
            },
            Vec::new(),
            Vec::new(),
        )];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "absence of evidence is not evidence: a locked store is not a screen of Dead cards"
        );
    }

    #[test]
    fn a_program_that_was_not_asked_never_declares_its_cards_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[opencode("o1")], &[]);

        assert_eq!(
            state_of(&world.run().derived, &opencode("o1")),
            Some(CardState::Unknown),
            "no ProgramObservation for opencode means we did not look, not that it is empty"
        );
    }

    #[test]
    fn an_absent_program_store_may_still_conclude_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs = vec![program_observation(
            HarnessKind::ClaudeCode,
            HarnessReach::Absent {
                path: PathBuf::from("/home/u/.claude"),
            },
            Vec::new(),
            Vec::new(),
        )];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "\"the program has never run\" is a positive answer, unlike \"could not open\""
        );
    }

    #[test]
    fn a_skipped_entry_does_not_blind_the_whole_store() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].skipped = vec![crate::domain::SkippedSession {
            harness: HarnessKind::ClaudeCode,
            path: PathBuf::from("/home/u/.claude/sessions/9.json"),
            expected: "a JSON object with a session id".to_owned(),
            found: "\u{0}\u{0}\u{0}".to_owned(),
        }];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "a per-entry failure covers entries that produced no listing, not the store"
        );
    }

    // ---- Rule S: Busy, Waiting, Idle, Unknown ------------------------------------------------

    #[test]
    fn a_fresh_prompt_submit_with_a_live_process_is_busy() {
        let mut world = live_session();
        world.absorb(hook("s1", "UserPromptSubmit", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy)
        );
    }

    #[test]
    fn a_fresh_stop_with_a_live_process_is_idle() {
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle)
        );
    }

    #[test]
    fn a_fresh_attention_request_with_a_live_process_is_waiting() {
        let mut world = live_session();
        world.absorb(hook("s1", "Notification", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Waiting)
        );
    }

    #[test]
    fn a_stale_attention_request_is_never_waiting_and_never_idle() {
        let mut world = live_session();
        world.absorb(hook(
            "s1",
            "Notification",
            ago(ATTENTION_VALIDITY_MILLIS + 1),
            1,
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "an unanswered request is not an answered one: the absence of a successor says nothing"
        );
    }

    #[test]
    fn a_state_signal_past_its_window_is_unknown_rather_than_yesterdays_truth() {
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(STATE_SIGNAL_VALIDITY_MILLIS + 1), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );
    }

    #[test]
    fn an_attention_claim_outranks_a_contradicting_busy_claim() {
        // The cardinal sin is Idle-when-Waiting; among fresh claims we resolve toward the human.
        let mut world = live_session();
        world.absorb(hook("s1", "Notification", ago(5_000), 1));
        world.programs[0]
            .signals
            .push(hint_signal("s1", ActivityHint::Working, Some(ago(1_000))));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Waiting)
        );
    }

    // ---- ADR-0006: the heartbeat, Rule Dt, and the reason on every state ---------------------

    #[test]
    fn a_tool_call_heartbeat_is_busy_in_the_same_window_the_prompt_edge_uses() {
        // `PostToolUse` is the only repeating signal in the set, and it claims exactly what
        // `UserPromptSubmit` claims: the agent was working. Its window is deliberately the same
        // one — the interval between tool calls is unbounded by design.
        let mut world = live_session();
        world.absorb(hook("s1", "PostToolUse", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy)
        );

        let mut old = live_session();
        old.absorb(hook(
            "s1",
            "PostToolUse",
            ago(STATE_SIGNAL_VALIDITY_MILLIS + 1_000),
            1,
        ));
        assert_eq!(
            state_of(&old.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "and it expires like every other edge rather than propping a Card up forever"
        );
    }

    #[test]
    fn a_questionnaire_is_waiting_and_the_tool_call_that_answers_it_is_busy_again() {
        // The defect ADR-0006 closes: `AskUserQuestion` fires no `Notification`, so a Session
        // showing a questionnaire read `Busy` off the prompt edge that started the turn.
        let mut waiting = live_session();
        waiting.absorb(hook("s1", "UserPromptSubmit", ago(60_000), 1));
        waiting.events.absorb(HookEvent {
            tool: Some("AskUserQuestion".to_owned()),
            ..hook("s1", "PreToolUse", ago(5_000), 2)
        });

        assert_eq!(
            state_of(&waiting.run().derived, &claude("s1")),
            Some(CardState::Waiting),
            "the questionnaire is on screen and the agent needs a human"
        );

        waiting.events.absorb(HookEvent {
            tool: Some("AskUserQuestion".to_owned()),
            ..hook("s1", "PostToolUse", ago(1_000), 3)
        });
        assert_eq!(
            state_of(&waiting.run().derived, &claude("s1")),
            Some(CardState::Busy),
            "and the matching PostToolUse returns it to working, with no new rule needed"
        );
    }

    #[test]
    fn a_session_alive_on_no_tty_and_in_no_pane_is_badged_detached() {
        // Rule Dt, from the investigation's own shape: session be5f7a9e was alive via its
        // status file's pid, running as `bg-pty-host` with tty `??`, and every event it wrote
        // carried `"pane":null`.
        let mut world = live_session();
        world.processes = vec![ProcessObservation {
            tty: None,
            ..process(LIVE_PID, TTY)
        }];
        world.panes = Vec::new();

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Unknown),
            "a badge, never a state: it is alive and nothing said what it is doing"
        );
        assert_eq!(detached_of(&derived, &claude("s1")), Some(true));
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "and there is no pane, which is the whole of what the badge explains"
        );
    }

    #[test]
    fn a_session_whose_process_has_a_tty_is_never_badged_detached() {
        // The badge asserts "in no terminal". One pid with a tty makes that false, whether or
        // not this tick could turn it into a pane.
        let mut world = live_session();
        world.panes = Vec::new();

        let derived = world.run().derived;

        assert_eq!(
            detached_of(&derived, &claude("s1")),
            Some(false),
            "no pane this tick is not the same claim as no terminal at all"
        );
    }

    #[test]
    fn a_detached_session_that_gains_a_pane_stops_being_badged() {
        // Observed, not remembered: the ordinary live Session has a tty *and* a verified pane.
        assert_eq!(
            detached_of(&live_session().run().derived, &claude("s1")),
            Some(false)
        );
    }

    #[test]
    fn an_unknown_card_says_which_kind_of_unknown_it_is() {
        // The legibility half of ADR-0006: six things read `Unknown`, and a user who cannot
        // tell them apart learns to distrust the whole sidebar.
        let mut never = live_session();
        never.programs[0].signals = vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))];
        assert_eq!(
            reason_of(&never.run().derived, &claude("s1")),
            Some(StateReason::NeverSignalled),
            "hooks have said nothing about it and no hint was recognized"
        );

        let mut expired = live_session();
        let age = STATE_SIGNAL_VALIDITY_MILLIS + 60_000;
        expired.absorb(hook("s1", "Stop", ago(age), 1));
        assert_eq!(
            reason_of(&expired.run().derived, &claude("s1")),
            Some(StateReason::NoSignal { millis: age }),
            "with the age, which is what the Card renders as `no signal 8h`"
        );

        let mut superseded = live_session();
        superseded.absorb(hook("s1", "Stop", ago(5_000), 1));
        superseded.absorb(hook("s1", "PreCompact", ago(4_000), 2));
        assert_eq!(
            reason_of(&superseded.run().derived, &claude("s1")),
            Some(StateReason::SupersededByUnreadableEvent),
        );
    }

    // ---- bugfix-2 (G2): the words after a start ----------------------------------------------
    //
    // A start bears no claim and no claim survives it, so the state stays Unknown; but a Session
    // that signalled before its newest start has been heard from, and its reason says how long
    // ago rather than `no signal ever`.

    /// How long before the tick the older state-bearing signal was written in each resume below.
    const BEFORE_THE_START_MILLIS: i64 = 29_000;

    /// A live opencode Session `s1` on the live pane, its process on that pane's tty, with nothing
    /// said about what it is doing — opencode's store names no pid.
    fn live_opencode_session() -> World {
        World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![agent_process(LIVE_PID, TTY, HarnessKind::Opencode)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("s1"), "wire the adapter", PROJ)],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[opencode("s1")], &[]),
            ..World::default()
        }
    }

    /// The Card's `(state, reason)` after `world`'s tick.
    fn state_and_reason(world: &World, id: &CardId) -> (Option<CardState>, Option<StateReason>) {
        let derived = world.run().derived;
        (state_of(&derived, id), reason_of(&derived, id))
    }

    /// The resume measured live (bugfix-2): the file holds `session.idle` 29 s before a
    /// fresh TUI's level-less `agentlemancer.session.attached`.
    #[test]
    fn an_opencode_idle_resume_reads_no_signal_with_the_idles_age() {
        let mut world = live_opencode_session();
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s1",
            "session.idle",
            ago(BEFORE_THE_START_MILLIS),
            1,
        ));
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s1",
            "agentlemancer.session.attached",
            ago(1_000),
            2,
        ));

        assert_eq!(
            state_and_reason(&world, &opencode("s1")),
            (
                Some(CardState::Unknown),
                Some(StateReason::NoSignal {
                    millis: BEFORE_THE_START_MILLIS
                })
            ),
            "the idle does not survive the attach, but the Session was heard from 29 s ago"
        );
    }

    #[test]
    fn a_claude_session_start_after_stop_reads_no_signal_with_the_stops_age() {
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(BEFORE_THE_START_MILLIS), 1));
        world.absorb(hook("s1", "SessionStart", ago(1_000), 2));

        assert_eq!(
            state_and_reason(&world, &claude("s1")),
            (
                Some(CardState::Unknown),
                Some(StateReason::NoSignal {
                    millis: BEFORE_THE_START_MILLIS
                })
            ),
        );
    }

    #[test]
    fn an_omp_session_start_after_agent_end_reads_no_signal_with_its_age() {
        let (mut world, a) = omp_events_world(None);
        world.absorb(hook_of(
            HarnessKind::Omp,
            "a-session",
            "agent_end",
            ago(BEFORE_THE_START_MILLIS),
            1,
        ));
        world.absorb(hook_of(
            HarnessKind::Omp,
            "a-session",
            "session_start",
            ago(1_000),
            2,
        ));

        assert_eq!(
            state_and_reason(&world, &a),
            (
                Some(CardState::Unknown),
                Some(StateReason::NoSignal {
                    millis: BEFORE_THE_START_MILLIS
                })
            ),
        );
    }

    #[test]
    fn a_lone_start_reads_no_signal_ever() {
        let mut world = live_session();
        world.absorb(hook("s1", "SessionStart", ago(1_000), 1));

        assert_eq!(
            state_and_reason(&world, &claude("s1")),
            (Some(CardState::Unknown), Some(StateReason::NeverSignalled)),
            "a start is liveness, never a signal: this Session has said nothing yet"
        );
    }

    #[test]
    fn an_older_claim_then_a_newer_claim_bearing_transition_reads_as_before() {
        // The newest transition claims, so it alone gives the age, exactly as before G2; the
        // older claim behind it is not consulted.
        let age = STATE_SIGNAL_VALIDITY_MILLIS + 60_000;
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(age + 60_000), 1));
        world.absorb(hook("s1", "UserPromptSubmit", ago(age), 2));

        assert_eq!(
            state_and_reason(&world, &claude("s1")),
            (
                Some(CardState::Unknown),
                Some(StateReason::NoSignal { millis: age })
            ),
        );
    }

    #[test]
    fn a_degraded_reach_names_the_surface_that_could_not_be_read() {
        for (world, surface) in [
            (
                {
                    let mut world = tracked_dead_session();
                    world.programs[0].reach = HarnessReach::Unreadable {
                        path: PathBuf::from("/home/u/.claude/projects"),
                        expected: "a listable directory".to_owned(),
                        found: "permission denied".to_owned(),
                    };
                    world
                },
                DegradedSurface::HarnessStore,
            ),
            (
                {
                    let mut world = tracked_dead_session();
                    world.panes_reach = PortReach::Unreadable {
                        expected: "a pane list".to_owned(),
                        found: "wezterm timed out".to_owned(),
                    };
                    world
                },
                DegradedSurface::Mux,
            ),
            (
                {
                    let mut world = tracked_dead_session();
                    world.processes_reach = PortReach::Unreadable {
                        expected: "a process table".to_owned(),
                        found: "ps failed".to_owned(),
                    };
                    world
                },
                DegradedSurface::ProcessTable,
            ),
        ] {
            let derived = world.run().derived;

            assert_eq!(
                state_of(&derived, &claude("s1")),
                Some(CardState::Unknown),
                "{surface:?}: absence of evidence is not evidence"
            );
            assert_eq!(
                reason_of(&derived, &claude("s1")),
                Some(StateReason::ReachDegraded { surface }),
            );
        }
    }

    #[test]
    fn a_dead_card_says_it_is_dead_because_nothing_is_running() {
        let derived = tracked_dead_session().run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Dead));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::NoLiveProcess),
            "the one reason `Dead` ever has, and never one of the degraded ones"
        );
    }

    #[test]
    fn an_uncorroborated_attention_claim_says_so_rather_than_summoning_anyone() {
        let mut world = live_session();
        // The "two fields of one file" shape: the status file supplies both the pid that is the
        // only liveness link and the attention claim it would corroborate.
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            sourced_hint(
                SignalSource::StatusFile,
                "s1",
                ActivityHint::NeedsAttention,
                Some(ago(1_000)),
            ),
        ];
        world.panes = Vec::new();

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Unknown));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::AttentionUncorroborated),
        );
    }

    #[test]
    fn fresh_claims_that_disagree_without_attention_are_unknown() {
        // Two *corroborating* sources, nothing reported: still no tie-break, exactly as before
        // ADR-0006. This is the half of the old single test that survives standing — see
        // `a_stale_status_file_can_no_longer_contradict_the_hook_report` for the half that was
        // deliberately replaced, and why.
        let mut world = live_session();
        world.programs[0].signals.push(sourced_hint(
            SignalSource::SessionStore,
            "s1",
            ActivityHint::Working,
            Some(ago(1_000)),
        ));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::Transcript,
            "s1",
            ActivityHint::AtPrompt,
            Some(ago(1_000)),
        ));

        let derived = world.run().derived;
        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Unknown),
            "no tie-break: two sources of equal standing that disagree are insufficient signals"
        );
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::SourcesDisagree),
            "and the Card says which kind of Unknown this is"
        );
    }

    #[test]
    fn a_stale_status_file_can_no_longer_contradict_the_hook_report() {
        // The live-run defect ADR-0006's standing clause exists for, in its own numbers: the
        // hooks reported `Stop` at 09:40:37Z while `sessions/<pid>.json` still said
        // `"status":"busy"`, stamped 09:38:08Z — inside its window, so a live claim. Rule S saw
        // two sources disagree and answered `Unknown`, and the Card flapped Idle/Unknown with
        // the tick.
        //
        // **Replaces** the disagreement half of the old
        // `fresh_claims_that_disagree_without_attention_are_unknown`, which asserted `Unknown`
        // for exactly this shape (Replace, don't layer — the replacement is named here).
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::StatusFile,
            "s1",
            ActivityHint::Working,
            Some(ago(1_000)),
        ));

        let derived = world.run().derived;
        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Idle),
            "the program's own report of the transition it just made decides; a periodically \
             rewritten cache of a field it does not clear may corroborate, never contradict"
        );
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::ReportOutranksCorroboration),
            "and the report says so: `SignalsAgree` here would describe the opposite of what \
             happened, in exactly the incident this clause was written to diagnose"
        );
    }

    #[test]
    fn corroboration_that_agrees_with_the_report_is_not_reported_as_overruled() {
        // The variant is about a claim that was *overruled*, not about standing existing. Two
        // sources saying the same thing is the ordinary agreement it has always been.
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::StatusFile,
            "s1",
            ActivityHint::AtPrompt,
            Some(ago(1_000)),
        ));

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Idle));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::SignalsAgree),
        );
    }

    #[test]
    fn a_program_that_was_never_asked_is_not_reported_as_an_unreadable_store() {
        // Two different `Unknown`s that must not share a sentence: "the store could not be read"
        // is a fact about the user's machine and clears itself; "no adapter for this harness was
        // registered" is a fact about agentlemancer's own wiring and never will. Unreachable while
        // both adapters are wired, which is why it is a variant rather than a comment — a report
        // that is wrong on exactly the day it matters is worth one enum arm.
        let mut world = tracked_dead_session();
        world.programs = Vec::new();

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Unknown),
            "never `Dead`: nothing looked, so nothing may be concluded"
        );
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::HarnessNotObserved),
        );
    }

    #[test]
    fn a_corroborating_hint_still_decides_when_nothing_was_reported() {
        // The other direction of the same clause: demotion is about *contradiction*, not about
        // silencing corroboration. A Session that started before the Integration was installed
        // has no hook report at all, and its status file is the only thing that knows anything.
        let mut world = live_session();
        world.programs[0].signals.push(sourced_hint(
            SignalSource::StatusFile,
            "s1",
            ActivityHint::Working,
            Some(ago(1_000)),
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy)
        );
    }

    #[test]
    fn fresh_claims_that_agree_are_that_state() {
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));
        world.programs[0]
            .signals
            .push(hint_signal("s1", ActivityHint::AtPrompt, Some(ago(1_000))));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle)
        );
    }

    #[test]
    fn a_corroborating_hint_carries_a_session_that_never_had_the_integration() {
        // states.feature: without hooks, a *fresh* corroborating signal is what stands between
        // a running agent and Unknown.
        let mut world = live_session();
        world.programs[0]
            .signals
            .push(hint_signal("s1", ActivityHint::AtPrompt, Some(ago(1_000))));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle)
        );
    }

    #[test]
    fn a_live_session_with_no_fresh_signal_at_all_is_unknown() {
        assert_eq!(
            state_of(&live_session().run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "alive and unreadable is Unknown — never guessed into Idle"
        );
    }

    #[test]
    fn an_unstamped_signal_is_never_fresh_enough_for_a_state() {
        let mut world = live_session();
        world.programs[0]
            .signals
            .push(hint_signal("s1", ActivityHint::Working, None));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "no clock is substituted for a stamp the source does not expose"
        );
    }

    #[test]
    fn an_unrecognized_activity_value_never_becomes_a_state() {
        let mut world = live_session();
        world.programs[0].signals.push(hint_signal(
            "s1",
            ActivityHint::Unrecognized {
                found: "compacting".to_owned(),
            },
            Some(ago(1_000)),
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );
    }

    #[test]
    fn a_transcript_touch_is_not_a_state_and_not_liveness() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].signals.push(SessionSignal {
            session: SessionId::new("s1".to_owned()),
            source: SignalSource::Transcript,
            observed_at: Some(ago(1_000)),
            evidence: Evidence::Touched,
        });

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "an mtime says a file changed, not that a process exists"
        );
    }

    #[test]
    fn session_start_and_session_end_bear_no_state_of_their_own() {
        for kind in ["SessionStart", "SessionEnd"] {
            let mut world = live_session();
            world.absorb(hook("s1", kind, ago(1_000), 1));

            assert_eq!(
                state_of(&world.run().derived, &claude("s1")),
                Some(CardState::Unknown),
                "{kind} says the Session started or ended, not what it is doing now"
            );
        }
    }

    #[test]
    fn a_transition_superseded_by_an_unreadable_event_supports_nothing() {
        let mut world = live_session();
        world.absorb(hook("s1", "Notification", ago(5_000), 1));
        world.absorb(hook("s1", "PreCompact", ago(4_000), 2));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "something we cannot read happened after the request; we do not know if it stands"
        );
    }

    #[test]
    fn a_hook_stamp_from_the_future_supports_no_state() {
        let mut world = live_session();
        world.absorb(hook(
            "s1",
            "Stop",
            Timestamp::new(NOW + CLOCK_SKEW_TOLERANCE_MILLIS + 60_000),
            1,
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );
    }

    // ---- Rule L2: the pane-occupancy liveness path -------------------------------------------

    #[test]
    fn a_program_that_names_no_pid_is_alive_through_its_occupied_pane() {
        // A store with no pid to name: the Integration's `$WEZTERM_PANE`, plus a process on that
        // pane's tty that the shell attributed to this Session's own harness, is the only honest
        // liveness left.
        let mut world = live_session();
        world.programs[0].signals.clear();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle)
        );
    }

    #[test]
    fn an_empty_pane_is_not_liveness() {
        let mut world = live_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].signals.clear();
        world.processes.clear();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "the pane outlives the agent; nothing is running there"
        );
    }

    #[test]
    fn a_hook_pane_whose_cwd_disagrees_is_not_the_sessions_pane() {
        // WezTerm restarted and pane 1 now belongs to a stranger. The mux's own cwd is the
        // independent fact that keeps agentlemancer off it.
        let mut world = live_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].signals.clear();
        world.panes = vec![pane_observation(LIVE_PANE, Some(TTY), Some(SCRATCH))];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead)
        );
    }

    // ---- Rule L1: a detached agent's pid, and the tty joins that must not see it -------------

    /// A Claude Code process with **no controlling terminal** — a detached or background run, as
    /// `agentlemancer::gather`'s tty-less listing delivers it: attributed to its harness, and on no
    /// tty at all.
    fn detached_process(pid: u32) -> ProcessObservation {
        ProcessObservation {
            tty: None,
            ..process(pid, TTY)
        }
    }

    #[test]
    fn a_detached_agents_named_pid_is_liveness_even_though_it_sits_in_no_pane() {
        // FIX B, the whole point. A Session running with no controlling terminal is on nobody's
        // tty, so every pane-shaped rule is blind to it; its own store names its pid, and Rule L1
        // is the one rule that asks the process table a question a pane is not part of.
        let mut world = live_session();
        world.processes = vec![detached_process(LIVE_PID)];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle),
            "the store named this pid and the OS still runs it — that is liveness"
        );
    }

    #[test]
    fn the_same_session_is_dead_when_that_pid_is_in_no_listing_at_all() {
        // The control for the test above: nothing changes about the Session's own claims, only
        // whether the process table could show the pid. This is exactly what a detached Session
        // looked like before the tty-less listing existed — alive, and reported `Dead`.
        let mut world = live_session();
        // Raised explicitly: auto-Raise gives a Card to a *live* Session, and this test is
        // about what the Card of a Session already tracked says once nothing confirms it.
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.processes.clear();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead)
        );
    }

    #[test]
    fn a_detached_process_never_occupies_the_pane_a_session_claims() {
        // The per-tty scoping, from Rule L2's side: the tty-less process is attributed to this
        // very harness and its pid is *not* named by the store, so occupancy is the only path it
        // could take — and it must not take it. A process on no tty is in no pane.
        let mut world = live_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].signals.clear();
        world.processes = vec![detached_process(LIVE_PID)];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "bare occupancy needs an occupant, and nothing occupies that tty"
        );
    }

    #[test]
    fn a_detached_process_is_never_a_slay_target_however_alive_it_proves_the_card() {
        // The per-tty scoping, from Rule P's side. The Card is alive through L1 and has a pane
        // verified through its own hook claim — everything Rule P needs except a process this
        // tick can place *in that pane*. Slay aims a signal, and a process with no tty is not
        // something this tick can place anywhere.
        let mut world = live_session();
        world.processes = vec![detached_process(LIVE_PID)];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Idle),
            "alive, on the strength of the named pid"
        );
        assert!(
            card_of(&derived, &claude("s1")).is_some_and(|card| card.pane.is_some()),
            "and its hook-claimed pane is verified, so nothing but the tty join is in the way"
        );
        assert_eq!(
            agent_of(&derived, &claude("s1")),
            None,
            "no `AttributedProcess` is minted for a process that is in no pane"
        );
    }

    // ---- Rule L2: occupancy only counts when the occupant is this harness --------------------

    /// The user's bug, as a scaffold: an opencode Session — a harness whose store names no pid
    /// and whose plugin API has no exit event — that was quit in a pane the user left open. Its
    /// `session.idle` is minutes old and squarely inside its window, the store lists it, and
    /// every port answered. The only variable is what sits on that pane's tty.
    fn quit_opencode_session() -> World {
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![shell_process(LIVE_PID, TTY)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("s1"), "wire the adapter", PROJ)],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[opencode("s1")], &[]),
            ..World::default()
        };
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s1",
            "session.idle",
            ago(5 * 60 * 1_000),
            1,
        ));
        world
    }

    #[test]
    fn a_quit_opencode_session_whose_pane_holds_only_a_shell_stops_claiming_idle() {
        // The user's report, twice over: quit opencode, leave the pane open, and the Card sat at
        // Idle forever — a report of finished work for a Session with no process at all. There
        // is no `Ended` to defeat L2 (opencode's plugin API has no exit event), so the only
        // thing that can end the lie is asking *whose* process occupies that tty.
        let world = quit_opencode_session();

        let state = state_of(&world.run().derived, &opencode("s1"));

        assert_ne!(
            state,
            Some(CardState::Idle),
            "a leftover login shell is not the agent; Idle here is the immortal lie"
        );
        assert_eq!(
            state,
            Some(CardState::Dead),
            "every reachable channel was read and every one of them said no process: Rule D"
        );
    }

    #[test]
    fn a_dead_quit_opencode_card_offers_no_pane_to_act_on() {
        let world = quit_opencode_session();

        assert_eq!(
            card_of(&world.run().derived, &opencode("s1")).and_then(|card| card.pane.clone()),
            None,
            "whatever is sitting in that pane, it is not this Session"
        );
    }

    #[test]
    fn a_pane_holding_both_a_shell_and_this_programs_process_is_still_liveness() {
        // The ordinary case the refinement must not break: an agent running under a shell.
        let mut world = quit_opencode_session();
        world
            .processes
            .push(agent_process(LIVE_PID + 1, TTY, HarnessKind::Opencode));

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Idle),
            "the program's own process is there; the fresh idle edge stands"
        );
    }

    #[test]
    fn another_programs_process_on_the_pane_is_not_this_sessions_liveness() {
        // A pane the user reused for a different agent. Occupied, attributed — and attributed to
        // somebody else, which says nothing about this Session.
        let mut world = quit_opencode_session();
        world.processes = vec![agent_process(LIVE_PID, TTY, HarnessKind::ClaudeCode)];

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Dead)
        );
    }

    // ---- Rule T: a non-Session never has a Card (issue #1) -----------------------------------

    /// An opencode root Session `root`, alive in pane 1 and Idle, whose task tool ran two subagents.
    /// The plugin forwards each subagent's own `session.created`/`session.idle` from the parent's
    /// process, so every event names pane 1 and `PROJ` — and the subagents' events are *newer* than
    /// the parent's own. The store lists `root` and positively classifies both subagents.
    fn opencode_parent_with_subagents() -> World {
        let mut observation = program_observation(
            HarnessKind::Opencode,
            HarnessReach::Read,
            vec![listing(opencode("root"), "plan the release", PROJ)],
            Vec::new(),
        );
        observation.non_sessions = vec![
            SessionId::new("sub-1".to_owned()),
            SessionId::new("sub-2".to_owned()),
        ];
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![agent_process(LIVE_PID, TTY, HarnessKind::Opencode)],
            programs: vec![observation],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[opencode("root")], &[]),
            ..World::default()
        };
        for (session, kind, at, position) in [
            ("root", "session.created", ago(60_000), 1),
            ("root", "session.idle", ago(50_000), 2),
            ("sub-1", "session.created", ago(40_000), 1),
            ("sub-1", "session.idle", ago(20_000), 2),
            ("sub-2", "session.created", ago(30_000), 1),
            ("sub-2", "session.idle", ago(10_000), 2),
        ] {
            world.absorb(hook_of(HarnessKind::Opencode, session, kind, at, position));
        }
        world
    }

    #[test]
    fn subagents_reporting_from_their_parents_live_pane_never_get_cards() {
        let world = opencode_parent_with_subagents();

        let outcome = world.run();

        let ids: Vec<&CardId> = outcome.derived.cards.iter().map(|card| &card.id).collect();
        assert_eq!(ids, [&opencode("root")], "only the root Session has a Card");
        assert_eq!(
            outcome.tracking.tracked(),
            BTreeSet::from([opencode("root")]),
            "and nothing else is auto-Raised into `state.json`"
        );
    }

    #[test]
    fn a_subagents_newer_events_do_not_take_its_parents_pane() {
        // The subagents' `session.idle`s are newer than the parent's on the same pane. Were they
        // still in the fold, Rule L2's lapse would hand the pane to them and leave the parent Dead
        // with nothing to Jump to.
        let world = opencode_parent_with_subagents();

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &opencode("root")), Some(CardState::Idle));
        assert_eq!(
            card_of(&derived, &opencode("root"))
                .and_then(|card| card.pane.as_ref().map(VerifiedPane::pane)),
            Some(PaneId::new(LIVE_PANE)),
        );
    }

    #[test]
    fn a_subagent_card_raised_before_the_rule_is_forgotten_whole() {
        let crypt = CryptId::new(PathBuf::from(PROJ));
        let mut world = opencode_parent_with_subagents();
        world.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([opencode("root"), opencode("sub-1")]),
            buried: BTreeSet::from([opencode("sub-2")]),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::from([
                (opencode("root"), "release".to_owned()),
                (opencode("sub-1"), "explore".to_owned()),
            ]),
            group_order: vec![crypt.clone()],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::from([(
                crypt.clone(),
                vec![opencode("sub-1"), opencode("root"), opencode("sub-2")],
            )]),
            lineage_expanded: BTreeSet::from([opencode("sub-1")]),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        let outcome = world.run();

        assert!(
            outcome.changed,
            "forgetting is a change the shell must persist"
        );
        let tracking = &outcome.tracking;
        for sub in [opencode("sub-1"), opencode("sub-2")] {
            assert_eq!(tracking.standing(&sub), None, "{sub:?} keeps no standing");
            assert!(
                !tracking.aliases().contains_key(&sub),
                "{sub:?} keeps no alias"
            );
            assert!(
                !tracking.lineage_expanded().contains(&sub),
                "{sub:?} keeps no open fold"
            );
        }
        assert_eq!(
            tracking.card_order().get(&crypt),
            Some(&vec![opencode("root")]),
            "the root Session keeps its place; only the subagents leave the order"
        );
        assert_eq!(
            tracking
                .aliases()
                .get(&opencode("root"))
                .map(String::as_str),
            Some("release")
        );
        assert_eq!(tracking.standing(&opencode("root")), Some(Standing::Raised));
    }

    #[test]
    fn a_blinded_or_contradicted_classification_forgets_nothing() {
        // A classification is a claim about rows that were read. An unreadable copy of the same
        // store blinds it (the most cautious reach wins), an observation that is not `Read` cannot
        // make it, and an id another observation *lists* is a contradiction — which supports no
        // claim, so it stays a Session.
        let blinded = {
            let mut world = opencode_parent_with_subagents();
            world.programs.push(program_observation(
                HarnessKind::Opencode,
                HarnessReach::Unreadable {
                    path: PathBuf::from("/data/opencode.db"),
                    expected: "a database".to_owned(),
                    found: "locked".to_owned(),
                },
                Vec::new(),
                Vec::new(),
            ));
            world
        };
        let unread = {
            let mut world = opencode_parent_with_subagents();
            world.programs[0].reach = HarnessReach::Absent {
                path: PathBuf::from("/data/opencode.db"),
            };
            world
        };
        let contradicted = {
            let mut world = opencode_parent_with_subagents();
            world.programs.push(program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("sub-1"), "a subagent run", PROJ)],
                Vec::new(),
            ));
            world.programs[0].non_sessions = vec![SessionId::new("sub-1".to_owned())];
            world
        };

        for (case, mut world) in [
            ("blinded", blinded),
            ("unread", unread),
            ("contradicted", contradicted),
        ] {
            world.tracking = tracking_of(&[opencode("root"), opencode("sub-1")], &[]);

            let outcome = world.run();

            assert_eq!(
                outcome.tracking.standing(&opencode("sub-1")),
                Some(Standing::Raised),
                "{case}: an unproven classification forgets nothing"
            );
            assert!(
                card_of(&outcome.derived, &opencode("sub-1")).is_some(),
                "{case}: and the Card is still rendered"
            );
        }
    }

    #[test]
    fn an_event_only_session_the_store_has_not_written_yet_still_gets_its_card() {
        // A freshly created root Session is in no row yet: absence from the Catalog is not a
        // classification, and its `session.created` must still Raise it (issue #1: never conflate
        // a subagent with a row that is merely missing).
        let mut world = opencode_parent_with_subagents();
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "fresh",
            "session.created",
            ago(1_000),
            1,
        ));

        let outcome = world.run();

        assert!(
            outcome.tracking.tracked().contains(&opencode("fresh")),
            "the unwritten root Session is auto-Raised exactly as before"
        );
        assert!(!outcome.tracking.tracked().contains(&opencode("sub-1")));
    }

    #[test]
    fn an_unreadable_process_table_keeps_bare_occupancy_as_liveness() {
        // Honest degradation, and the exact behavior that shipped before attribution existed:
        // the rows that would have named the agent may be the very ones we failed to read, so
        // the absence of an attributed process is not evidence and occupancy still counts.
        let mut world = quit_opencode_session();
        world.processes_reach = unreadable("the processes on ttys004", "ps: illegal option");

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Idle),
            "we could not look properly; nothing here may be concluded from what we did not see"
        );
    }

    #[test]
    fn a_pane_with_no_processes_at_all_is_dead_rather_than_unattributed() {
        // The other shape of "no attribution evidence for this tty" — no rows. It needs no
        // exemption: an empty tty is not occupied, so L2 never held on that path anyway.
        let mut world = quit_opencode_session();
        world.processes.clear();

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Dead)
        );
    }

    #[test]
    fn an_unreadable_store_still_outranks_the_attribution_lapse() {
        // Rule D is untouched by this refinement: L2 simply stops holding, and every existing
        // reason to say `Unknown` instead of `Dead` still applies first.
        let mut world = quit_opencode_session();
        world.programs[0].reach = HarnessReach::Unreadable {
            path: PathBuf::from("/home/u/.local/share/opencode/opencode.db"),
            expected: "a session table".to_owned(),
            found: "database is locked".to_owned(),
        };

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Unknown),
            "a locked store is never evidence of death, whoever occupies the pane"
        );
    }

    // ---- Rule L2: the nested-multiplexer carve-out ------------------------------------------

    #[test]
    fn a_tmux_client_only_tty_is_idle_not_dead() {
        // The regression this carve-out exists to prevent: an agent inside `tmux` nested inside
        // the WezTerm pane runs on a *different* pty than the pane's own tty holds only the
        // `tmux` client — full attribution was never going to find the agent there, however
        // completely the process table was read. Pre-refinement behavior (Idle) must survive.
        let mut world = quit_opencode_session();
        world.processes = vec![forwarder_process(LIVE_PID, TTY)];

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Idle),
            "a known session forwarder waives the attribution test; the fresh idle edge stands"
        );
    }

    #[test]
    fn a_shell_only_tty_is_still_dead_despite_the_forwarder_carve_out() {
        // The carve-out must not swallow the original bug fix: a bare login shell is not a
        // forwarder, so it earns no waiver and the tty still yields Dead.
        let world = quit_opencode_session();

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Dead),
            "shell_process does not forward sessions; the attribution test still applies"
        );
    }

    #[test]
    fn a_forwarder_alongside_the_attributed_agent_is_alive_via_attribution_directly() {
        // The ordinary nested case: tmux's own client process sits on the tty right next to the
        // agent's own attributed process (running inside tmux's *pane*, on the tty tmux itself
        // manages — modeled here as sharing WezTerm's tty for simplicity). Direct attribution
        // already covers it; the carve-out is not even needed for this shape to count as alive.
        let mut world = quit_opencode_session();
        world.processes = vec![
            forwarder_process(LIVE_PID, TTY),
            agent_process(LIVE_PID + 1, TTY, HarnessKind::Opencode),
        ];

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Idle),
            "the program's own process is there; attribution succeeds directly"
        );
    }

    #[test]
    fn a_forwarder_waives_the_test_even_when_another_programs_process_is_also_on_the_tty() {
        // The carve-out's condition is "nothing on this tty is attributed to *this* Session's
        // harness", not "nothing on this tty is attributed at all": a forwarder next to a
        // different harness's process still waives the test for this Session, exactly as it
        // would if that other process were not there.
        let mut world = quit_opencode_session();
        world.processes = vec![
            forwarder_process(LIVE_PID, TTY),
            agent_process(LIVE_PID + 1, TTY, HarnessKind::ClaudeCode),
        ];

        assert_eq!(
            state_of(&world.run().derived, &opencode("s1")),
            Some(CardState::Idle),
            "a forwarder is present, so bare occupancy is waived into liveness regardless"
        );
    }

    // ---- Rule L2: the pane's freshest claimant ------------------------------------------------

    /// The forked-in-place report, as a scaffold: one pane, two Sessions of one harness. A resume
    /// or a continuation minted `s2` where `s1` had been living; `s1`'s newest event is a
    /// `UserPromptSubmit` — a `Busy` claim — still well inside its window, neither Session's store
    /// names a pid, and the single claude process on that tty is the heir's.
    ///
    /// `stale_by` shifts both claims into the past together, so the same world exercises the fresh
    /// and the expired-link halves of Rule V without changing who claimed what, or in what order.
    fn forked_in_place(stale_by: i64) -> World {
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![agent_process(LIVE_PID, TTY, HarnessKind::ClaudeCode)],
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![
                    listing(claude("s1"), "the predecessor", PROJ),
                    listing(claude("s2"), "the heir", PROJ),
                ],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[claude("s1"), claude("s2")], &[]),
            ..World::default()
        };
        world.absorb(hook("s1", "UserPromptSubmit", ago(stale_by + 300_000), 1));
        world.absorb(hook("s2", "SessionStart", ago(stale_by + 240_000), 2));
        world.absorb(hook("s2", "Stop", ago(stale_by + 60_000), 3));
        world
    }

    #[test]
    fn a_session_forked_away_from_stops_borrowing_its_heirs_pulse() {
        // The lie: `s1` ended when the fork happened, but its last event still claims work in
        // progress and the heir's process keeps the Card alive to report it. Nothing about `s1`
        // says it is gone — the only thing that does is that somebody else spoke about that pane
        // later.
        let derived = forked_in_place(0).run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Dead),
            "the predecessor's own process is gone: with the borrowed pulse withdrawn, Rule D"
        );
        assert_eq!(
            state_of(&derived, &claude("s2")),
            Some(CardState::Idle),
            "the heir keeps its own true state — the lapse is about the loser, not the winner"
        );
    }

    #[test]
    fn the_heir_keeps_the_pane_the_predecessor_used_to_contest() {
        // A second, quieter thing the lapse repairs: while both Cards were alive they both minted
        // the same pane, and one-pane-one-claimant then took the target away from *both*. The
        // Session actually sitting in that pane could not be Jumped to.
        let derived = forked_in_place(0).run().derived;

        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "a Dead Card never carries a pane"
        );
        assert!(
            card_of(&derived, &claude("s2")).is_some_and(|card| card.pane.is_some()),
            "with the contest gone, the heir is a Jump target again"
        );
    }

    #[test]
    fn between_two_expired_claims_on_one_pane_the_fresher_one_is_the_live_one() {
        // Both links are far past `PANE_LINK_VALIDITY_MILLIS` and both are inside
        // `STATE_SIGNAL_VALIDITY_MILLIS`, so freshness cannot separate them and only the ordering
        // between them can. Asserted in both directions, by swapping which Session spoke last:
        // the rule is "the newer claim", never "the second one absorbed" or "s2".
        let derived = forked_in_place(2 * 60 * 60 * 1_000).run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Dead));
        assert_eq!(state_of(&derived, &claude("s2")), Some(CardState::Idle));

        let mut swapped = forked_in_place(2 * 60 * 60 * 1_000);
        swapped.events = FoldedEvents::new();
        swapped.absorb(hook("s2", "Stop", ago(2 * 60 * 60 * 1_000 + 300_000), 3));
        swapped.absorb(hook(
            "s1",
            "UserPromptSubmit",
            ago(2 * 60 * 60 * 1_000 + 60_000),
            1,
        ));
        let derived = swapped.run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Busy),
            "now the predecessor is the fresher claimant, and the process on that tty is its own"
        );
        assert_eq!(
            state_of(&derived, &claude("s2")),
            Some(CardState::Dead),
            "and the older claim is the one that lapses"
        );
    }

    #[test]
    fn a_lone_claimant_keeps_its_occupied_pane_however_old_its_claim() {
        // The rule takes nothing away from a Session nobody contests: there is no fresher claim,
        // so there is nothing to yield to, at any age.
        let mut world = forked_in_place(2 * 60 * 60 * 1_000);
        world.events = FoldedEvents::new();
        world.absorb(hook(
            "s1",
            "UserPromptSubmit",
            ago(2 * 60 * 60 * 1_000 + 300_000),
            1,
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy)
        );
    }

    // ---- Rule V: a birth certificate is not a current address (ADR-0011) ----------------------

    /// The QA repro, verbatim: a pane launched as `opencode --session A`, whose user then
    /// switched to `B` in the in-TUI picker, so the TUI plugin reported `B` attached to that same
    /// pane. One process, one pane, two Sessions — and the process's `argv` says `A` forever,
    /// because that is what it was *started* as.
    ///
    /// `switched_back_at` adds the second half of the flow: the user switching back to `A` in the
    /// picker, which fires `attached(A)` on the same pane, strictly newer than `B`'s.
    fn resumed_then_switched(switched_back_at: Option<i64>) -> World {
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![argv_named_process(LIVE_PID, Some(TTY), &opencode("A"))],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![
                    listing(opencode("A"), "the resumed one", PROJ),
                    listing(opencode("B"), "the one on screen", PROJ),
                ],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[opencode("A"), opencode("B")], &[]),
            ..World::default()
        };
        // The picker switch to B: the TUI plugin's own current statement about this pane.
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "B",
            "agentlemancer.session.attached",
            ago(30_000),
            1,
        ));
        if let Some(at) = switched_back_at {
            world.absorb(hook_of(
                HarnessKind::Opencode,
                "A",
                "agentlemancer.session.attached",
                ago(at),
                1,
            ));
        }
        world
    }

    #[test]
    fn a_picker_switch_hands_the_pane_to_the_session_now_on_screen() {
        // The defect this repairs: `A`'s argv-derived C-tty candidate and `B`'s attached-event
        // C-hook candidate both named this pane, one-pane-one-claimant took it from *both*, and
        // nothing could ever change that — an argv is a birth certificate and can never be
        // rewritten. So the Session the user was looking at could not be Jumped to, and
        // `PaneNotVerified`'s "the next tick may verify it" was false forever.
        let derived = resumed_then_switched(None).run().derived;

        assert!(
            card_of(&derived, &opencode("B")).is_some_and(|card| card.pane.is_some()),
            "the Session the pane is showing is the Session the pane belongs to"
        );
        assert_eq!(
            card_of(&derived, &opencode("A")).and_then(|card| card.pane.clone()),
            None,
            "the process was *started* as A and is *showing* B: A is somewhere, but it is not \
             on screen, and a Card that is not on screen has no pane"
        );
    }

    #[test]
    fn the_session_switched_away_from_stays_alive_and_becomes_paneless() {
        // The half that must NOT change: opencode holds every session of a TUI in one process,
        // so switching to B did not end A — its history is still loaded and one keystroke away.
        // The argv keeps A alive exactly as Rule L1 says it does; what it stops doing is naming
        // a *place*.
        let derived = resumed_then_switched(None).run().derived;

        assert_eq!(
            state_of(&derived, &opencode("A")),
            Some(CardState::Unknown),
            "alive — L1 is untouched — and with no state signal of its own, honestly Unknown; \
             never Dead, which would be a lie about a session one keystroke away"
        );
    }

    #[test]
    fn switching_back_re_verifies_the_pane_for_the_session_returned_to() {
        // The promise `PaneNotVerified`'s prose makes, now true: the next tick *can* verify it,
        // because the picker's own next switch is a newer statement about this pane.
        let derived = resumed_then_switched(Some(5_000)).run().derived;

        assert!(
            card_of(&derived, &opencode("A")).is_some_and(|card| card.pane.is_some()),
            "A is on screen again, and its own newest statement about this pane says so"
        );
        assert_eq!(
            card_of(&derived, &opencode("B")).and_then(|card| card.pane.clone()),
            None,
            "and B, whose claim is now the older one, yields it back rather than contesting it \
             into nobody's hands"
        );
    }

    #[test]
    fn an_attached_event_for_the_session_the_argv_names_corroborates_it() {
        // The ordinary Resurrect, and the case that must keep working exactly as it did: the
        // plugin reports the same Session the command line named. Two chains agreeing is
        // corroboration, not contradiction — there is no rival, so nothing is superseded.
        let mut world = resumed_then_switched(None);
        world.events = FoldedEvents::new();
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "A",
            "agentlemancer.session.attached",
            ago(30_000),
            1,
        ));

        let derived = world.run().derived;

        assert!(
            card_of(&derived, &opencode("A")).is_some_and(|card| card.pane.is_some()),
            "argv and the plugin naming one Session in one pane is the strongest evidence this \
             module ever gets"
        );
    }

    /// The stale half, and the uncomfortable answer this rule commits to on purpose.
    ///
    /// The user switched to `B` six hours ago and has not touched the picker since — so `B`'s
    /// attached event is long past [`PANE_LINK_VALIDITY_MILLIS`], and `B` is nevertheless exactly
    /// what is on that screen. Revalidation re-earns the claim from this tick's own evidence, and
    /// the pane is `B`'s.
    ///
    /// The argv does not rescue `A` here, and must not: **it is not a statement about the screen
    /// at all**. An old statement about what is displayed still outranks a statement about
    /// something else entirely, however fresh that other thing is. The residual is revalidation's
    /// own documented failure direction (a same-harness stranger replacing the claimant), which
    /// this rule neither widens nor narrows — the pane is minted `Revalidated`, so Rule P refuses
    /// to Slay it.
    #[test]
    fn a_switch_the_user_made_hours_ago_still_owns_the_screen_it_reported() {
        let mut world = resumed_then_switched(None);
        world.events = FoldedEvents::new();
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "B",
            "agentlemancer.session.attached",
            ago(6 * 60 * 60 * 1_000),
            1,
        ));

        let derived = world.run().derived;

        assert!(
            card_of(&derived, &opencode("B")).is_some_and(|card| card.pane.is_some()),
            "the only statement anything has ever made about what this screen shows is B's, and \
             age does not turn it into a statement about A"
        );
        assert_eq!(
            card_of(&derived, &opencode("A")).and_then(|card| card.pane.clone()),
            None,
            "and A, which was only ever *started* here, does not contest it into nobody's hands"
        );
    }

    #[test]
    fn an_argv_pane_survives_a_rival_claim_this_tick_cannot_re_earn() {
        // Wave 27's doctrine, which this rule extends rather than contradicts: a dead claim does
        // not vote. With the process table unreadable, revalidation's leg 2 cannot re-earn B's
        // expired claim from anything in *this* tick — so it is not a statement about where B is,
        // and it may not take the pane from the process the argv puts there.
        let mut world = resumed_then_switched(None);
        world.events = FoldedEvents::new();
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "B",
            "agentlemancer.session.attached",
            ago(6 * 60 * 60 * 1_000),
            1,
        ));
        world.processes_reach = PortReach::Unreadable {
            expected: "a readable process table".to_owned(),
            found: "ps failed this tick".to_owned(),
        };

        let derived = world.run().derived;

        assert!(
            card_of(&derived, &opencode("A")).is_some_and(|card| card.pane.is_some()),
            "an expired claim nothing in this tick corroborates is a memory, not an address"
        );
    }

    #[test]
    fn two_claims_of_the_same_age_on_one_pane_still_mint_nothing() {
        // A tie is a doubt, and doubt mints nothing — one-pane-one-claimant keeps the last word
        // for everything the supersession cannot order.
        let mut world = resumed_then_switched(None);
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "A",
            "agentlemancer.session.attached",
            ago(30_000),
            1,
        ));

        let derived = world.run().derived;

        for session in ["A", "B"] {
            assert_eq!(
                card_of(&derived, &opencode(session)).and_then(|card| card.pane.clone()),
                None,
                "equal stamps say nothing about which of them the pane is currently about"
            );
        }
    }

    #[test]
    fn a_fresher_claim_on_a_different_pane_takes_nothing_away() {
        // The lapse is keyed on the pane, not on the harness or the folder: a busier neighbour in
        // the pane next door says nothing about who is in this one.
        let mut world = forked_in_place(0);
        world
            .panes
            .push(pane_observation(LIVE_PANE + 1, Some(OTHER_TTY), Some(PROJ)));
        world.events = FoldedEvents::new();
        world.absorb(hook("s1", "UserPromptSubmit", ago(300_000), 1));
        world.absorb(HookEvent {
            pane: Some(PaneId::new(LIVE_PANE + 1)),
            ..hook("s2", "Stop", ago(60_000), 3)
        });

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy),
            "s2 claims another pane entirely; s1's own pane is uncontested"
        );
    }

    #[test]
    fn two_claims_on_one_pane_stamped_alike_leave_both_alive() {
        // The deliberate half-step away from Rule V's leg 3, which refuses to *aim* on a tie. Here
        // the question is whether a Session may be believed gone, and equal stamps say nothing
        // about which of the two left — so neither is declared dead on the strength of the other.
        let mut world = forked_in_place(0);
        world.events = FoldedEvents::new();
        world.absorb(hook("s1", "UserPromptSubmit", ago(60_000), 1));
        world.absorb(hook("s2", "Stop", ago(60_000), 3));
        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Busy));
        assert_eq!(state_of(&derived, &claude("s2")), Some(CardState::Idle));
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "both alive and both claiming one pane is exactly what one-pane-one-claimant is for"
        );
        assert_eq!(
            card_of(&derived, &claude("s2")).and_then(|card| card.pane.clone()),
            None
        );
    }

    #[test]
    fn a_pid_the_os_still_runs_outranks_every_claimant() {
        // Rule L1 is untouched by the lapse: the predecessor's own store named a process and the
        // OS says it is running, which is evidence about *this* Session rather than about who was
        // heard from last.
        let mut world = forked_in_place(0);
        world.processes.push(process(LIVE_PID + 1, OTHER_TTY));
        world.programs[0].signals = vec![pid_signal("s1", LIVE_PID + 1, Some(ago(1_000)))];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Busy),
            "a confirmed pid is liveness whoever else claims the pane it used to sit in"
        );
    }

    #[test]
    fn the_lapse_applies_even_when_the_process_table_could_not_be_read() {
        // The waivers below the lapse are about how well we could *see* the tty; the lapse is
        // about whose tty it is, and that answer came from the hook channel, which we read in
        // full. Rule D then has the last word and refuses `Dead` on an unreadable port — the
        // honest outcome is `Unknown`, not a Card still reporting work in progress.
        let mut world = forked_in_place(0);
        world.processes_reach = unreadable("the processes on ttys004", "ps: illegal option");

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "no borrowed pulse, and no port that could have proved death either"
        );
    }

    // ---- Rule V: minting a pane ---------------------------------------------------------------

    #[test]
    fn a_minted_pane_names_this_ticks_pane_and_this_ticks_tick() {
        let world = live_session();
        let derived = world.run().derived;
        let pane = card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone());

        assert_eq!(
            pane.as_ref().map(crate::domain::VerifiedPane::pane),
            Some(PaneId::new(LIVE_PANE))
        );
        assert_eq!(
            pane.map(|pane| pane.tick()),
            Some(TickId::new(TICK)),
            "acting on it is only safe while the tick is current"
        );
    }

    #[test]
    fn a_pane_absent_from_this_tick_is_never_minted() {
        let mut world = live_session();
        world.panes.clear();

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "the Session is still alive; there is simply nothing to focus"
        );
    }

    #[test]
    fn a_dead_card_never_carries_a_pane() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.panes = vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Dead));
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "whatever is sitting in that pane, it is not this Session"
        );
    }

    #[test]
    fn two_panes_sharing_a_tty_identify_neither() {
        let mut world = live_session();
        world.panes.push(pane_observation(2, Some(TTY), Some(PROJ)));

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "an ambiguous correlation is no correlation"
        );
    }

    #[test]
    fn pane_claims_that_disagree_mint_nothing() {
        // The status file's process sits on one pane's tty; the hook named a different pane.
        let mut world = live_session();
        world.panes = vec![
            pane_observation(LIVE_PANE, Some(OTHER_TTY), Some(PROJ)),
            pane_observation(2, Some(TTY), Some(PROJ)),
        ];
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "two claims, two panes: acting on either would be a coin toss"
        );
    }

    // ---- Rule V: a link must be fresh to be acted on ------------------------------------------

    #[test]
    fn a_stale_pid_link_alone_never_mints_a_pane() {
        // The pid the file names is running — but the file is from another era, and the OS
        // recycles pids. Liveness survives; a Jump target does not.
        let mut world = live_session();
        world.programs[0].signals = vec![pid_signal(
            "s1",
            LIVE_PID,
            Some(ago(PANE_LINK_VALIDITY_MILLIS + 1)),
        )];

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Unknown));
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None,
            "a stale link is enough to believe it is alive, never enough to act"
        );
    }

    #[test]
    fn a_stale_hook_pane_with_only_a_forwarder_never_mints_a_pane() {
        // Same hazard from the other side: pane ids restart when WezTerm does. The forwarder is
        // the load-bearing word — the only thing on that pane's tty is a nested multiplexer's client,
        // which is not evidence that this Session's own agent is in there, so Rule V's stale-link
        // revalidation refuses it (leg 2) even though Rule L2 waives the very same test and keeps
        // the Card alive. Stricter on purpose: L2 answers "may we call it gone", this answers
        // "may we aim a keystroke at that terminal".
        let mut world = live_session();
        world.programs[0].signals.clear();
        world.processes = vec![forwarder_process(LIVE_PID, TTY)];
        world.absorb(hook("s1", "Stop", ago(PANE_LINK_VALIDITY_MILLIS + 1), 1));

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &claude("s1")),
            Some(CardState::Idle),
            "the forwarder carve-out keeps liveness exactly where it was"
        );
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.pane.clone()),
            None
        );
    }

    #[test]
    fn two_stale_links_that_agree_still_mint() {
        // Agreement between two independent chains is the corroboration freshness stands in for.
        let stale = ago(PANE_LINK_VALIDITY_MILLIS + 1);
        let mut world = live_session();
        world.programs[0].signals = vec![pid_signal("s1", LIVE_PID, Some(stale))];
        world.absorb(hook("s1", "Stop", stale, 1));

        assert_eq!(
            card_of(&world.run().derived, &claude("s1"))
                .and_then(|card| card.pane.clone())
                .map(|pane| pane.pane()),
            Some(PaneId::new(LIVE_PANE))
        );
    }

    #[test]
    fn a_pane_two_sessions_correlate_to_belongs_to_neither() {
        let mut world = live_session();
        world.processes = vec![process(LIVE_PID, TTY), process(LIVE_PID + 1, TTY)];
        world.programs[0].sessions = vec![
            listing(claude("s1"), "one", PROJ),
            listing(claude("s2"), "two", PROJ),
        ];
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            pid_signal("s2", LIVE_PID + 1, Some(ago(1_000))),
        ];

        let derived = world.run().derived;

        for session in ["s1", "s2"] {
            assert_eq!(
                card_of(&derived, &claude(session)).and_then(|card| card.pane.clone()),
                None,
                "a pane hosts one agent; two claimants means nothing says which"
            );
            assert!(state_of(&derived, &claude(session)).is_some_and(CardState::is_alive));
        }
    }

    // ---- Rule V: stale-link revalidation -----------------------------------------------------

    /// Two hours: past [`PANE_LINK_VALIDITY_MILLIS`] (the claim has expired) and well inside
    /// [`STATE_SIGNAL_VALIDITY_MILLIS`] (the Card is honestly, visibly `Idle`). The exact gap the
    /// user's bug lives in.
    const STALE_CLAIM_MILLIS: i64 = 2 * 60 * 60 * 1_000;

    /// The Card's pane target this tick, if Rule V minted one.
    fn pane_of(derived: &Derived, id: &CardId) -> Option<PaneId> {
        card_of(derived, id)
            .and_then(|card| card.pane.as_ref().map(crate::domain::VerifiedPane::pane))
    }

    /// The user's live bug, as a scaffold: an idle opencode Session sitting in another tab. Its
    /// plugin's newest event is two hours old — an idle agent emits nothing by definition — and
    /// opencode's store never names a pid, so no naming signal can ever refresh the link. The pane
    /// is still open, still in the same folder, and opencode's own process still sits on its tty.
    fn idle_opencode_with_a_stale_pane_claim() -> World {
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![agent_process(LIVE_PID, TTY, HarnessKind::Opencode)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(opencode("s1"), "wire the adapter", PROJ)],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[opencode("s1")], &[]),
            ..World::default()
        };
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s1",
            "session.idle",
            ago(STALE_CLAIM_MILLIS),
            1,
        ));
        world
    }

    #[test]
    fn an_idle_sessions_expired_pane_claim_is_re_earned_by_this_ticks_own_process() {
        // The reported bug: after thirty minutes the Card kept saying Idle — truthfully — and
        // refused every action, permanently, because the only channel that could refresh its pane
        // claim was a hook an idle agent never fires. All four legs hold, so the claim is re-earned
        // from this tick's evidence rather than from the link's age.
        let derived = idle_opencode_with_a_stale_pane_claim().run().derived;

        assert_eq!(
            state_of(&derived, &opencode("s1")),
            Some(CardState::Idle),
            "the state was never in doubt; only the target was"
        );
        assert_eq!(
            pane_of(&derived, &opencode("s1")),
            Some(PaneId::new(LIVE_PANE))
        );
        assert_eq!(
            card_of(&derived, &opencode("s1"))
                .and_then(|card| card.pane.as_ref().map(crate::domain::VerifiedPane::tick)),
            Some(TickId::new(TICK)),
            "re-earned or not, a target is only ever this tick's"
        );
    }

    #[test]
    fn a_re_earned_pane_is_a_jump_and_a_call_target_again() {
        // The whole point of the rule, stated where the user meets it: `plan` stops refusing with
        // `PaneNotVerified`. Nothing in `plan` changed — it simply has a pane to work with.
        use crate::domain::Placement;
        use crate::plan::{Command, Intent, PlanFacts, Planned, RepoRoot, plan};

        let outcome = idle_opencode_with_a_stale_pane_claim().run();
        let facts = PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            folder: PathBuf::new(),
            folder_exists: true,
            repo_root: RepoRoot::NotARepository,
            just_spawned: None,
            own_pane: crate::plan::OwnPaneFact::NotInWezterm,
        };

        assert_eq!(
            plan(
                Intent::Jump {
                    card: opencode("s1")
                },
                &outcome.derived,
                &outcome.tracking,
                &facts,
            ),
            Planned::Do(
                Command::Activate(crate::domain::VerifiedPane::for_test(
                    PaneId::new(LIVE_PANE),
                    TickId::new(TICK),
                )),
                Vec::new()
            ),
            "I go to the agent"
        );
        assert_eq!(
            plan(
                Intent::Call {
                    card: opencode("s1"),
                    placement: Placement::SplitRight,
                },
                &outcome.derived,
                &outcome.tracking,
                &facts,
            ),
            Planned::Do(
                Command::MovePane {
                    pane: crate::domain::VerifiedPane::for_test(
                        PaneId::new(LIVE_PANE),
                        TickId::new(TICK)
                    ),
                    placement: Placement::SplitRight,
                },
                Vec::new()
            ),
            "the agent comes to me"
        );
    }

    #[test]
    fn a_revalidated_pane_lets_jump_and_call_through_but_slay_refuses_no_attributable_process() {
        // states.feature: "A re-earned pane lets the user Jump and Call, but never Slay". The
        // real-reconcile shape a WezTerm restart plus a same-folder stranger Session can
        // produce: revalidation mints a pane on evidence that names this Session's *harness*,
        // never the Session itself — the same weaker join Rule P's own doc already refuses for
        // signalling. Jump and Call still work (a mis-focus there is visible and undoable); Rule
        // P must refuse to mint an `AttributedProcess` through it, so Slay answers
        // `NoAttributableProcess` — the same remedy-free refusal an unreadable process table or
        // two ambiguous candidates already give — and never even reaches a confirmation.
        use crate::domain::Placement;
        use crate::plan::{
            Command, Intent, PlanFacts, Planned, Refusal, RefusalReason, RepoRoot, plan,
        };

        let outcome = idle_opencode_with_a_stale_pane_claim().run();
        let facts = PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            folder: PathBuf::new(),
            folder_exists: true,
            repo_root: RepoRoot::NotARepository,
            just_spawned: None,
            own_pane: crate::plan::OwnPaneFact::NotInWezterm,
        };
        let card = opencode("s1");

        assert_eq!(
            agent_of(&outcome.derived, &card),
            None,
            "a revalidated pane must never feed Rule P an attributed process"
        );

        assert_eq!(
            plan(
                Intent::Slay {
                    card: card.clone(),
                    confirmed: true,
                },
                &outcome.derived,
                &outcome.tracking,
                &facts,
            ),
            Planned::Refuse(Refusal {
                refused: Intent::Slay {
                    card: card.clone(),
                    confirmed: true,
                },
                reason: RefusalReason::NoAttributableProcess {
                    card: card.clone(),
                    state: CardState::Idle,
                    title: "wire the adapter".to_owned(),
                },
            }),
            "Slay must never inherit a revalidated pane's target, confirmed or not"
        );

        assert_eq!(
            plan(
                Intent::Jump { card: card.clone() },
                &outcome.derived,
                &outcome.tracking,
                &facts,
            ),
            Planned::Do(
                Command::Activate(crate::domain::VerifiedPane::for_test(
                    PaneId::new(LIVE_PANE),
                    TickId::new(TICK)
                )),
                Vec::new()
            ),
            "Jump is unaffected: it reads only the pane, never the provenance behind it"
        );
        assert_eq!(
            plan(
                Intent::Call {
                    card: card.clone(),
                    placement: Placement::SplitRight,
                },
                &outcome.derived,
                &outcome.tracking,
                &facts,
            ),
            Planned::Do(
                Command::MovePane {
                    pane: crate::domain::VerifiedPane::for_test(
                        PaneId::new(LIVE_PANE),
                        TickId::new(TICK)
                    ),
                    placement: Placement::SplitRight,
                },
                Vec::new()
            ),
            "Call is unaffected too"
        );
    }

    #[test]
    fn a_tty_with_no_process_of_this_program_re_earns_nothing() {
        // Leg 2, the ordinary failure: the agent really did quit and a login shell is all that is
        // left. There is nothing to Jump to, and an expired claim does not conjure one.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.processes = vec![shell_process(LIVE_PID, TTY)];

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &opencode("s1")),
            Some(CardState::Dead),
            "Rule L2 is unchanged: an unattributed occupant is not this Session"
        );
        assert_eq!(pane_of(&derived, &opencode("s1")), None);
    }

    #[test]
    fn two_panes_sharing_the_claimed_panes_tty_re_earn_nothing() {
        // Leg 2's own ambiguity guard: the module headline claims "ambiguous tty ⇒ `None`" for
        // Rule V as a whole, and revalidation is not exempt from it. A second pane sharing the
        // claimed pane's tty is exactly the doubt C-tty already refuses on; revalidation must
        // refuse on it too, whatever else lines up.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world
            .panes
            .push(pane_observation(LIVE_PANE + 1, Some(TTY), Some(SCRATCH)));

        let derived = world.run().derived;

        assert!(
            state_of(&derived, &opencode("s1")).is_some_and(CardState::is_alive),
            "liveness is unaffected: L2 does not share this ambiguity guard"
        );
        assert_eq!(
            pane_of(&derived, &opencode("s1")),
            None,
            "a tty two panes claim names neither, even for a re-earned claim"
        );
    }

    #[test]
    fn a_forwarder_only_tty_re_earns_nothing_though_liveness_still_accepts_it() {
        // The deliberate asymmetry with Rule L2, in one tick: `tmux` on the tty waives L2's
        // attribution test (the agent may live on a pty we never inspect, so we may not call it
        // dead) and does *not* waive revalidation's (which is exactly why we may not aim at it —
        // the forwarder's job is to front something else, and its window may have been switched).
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.processes = vec![forwarder_process(LIVE_PID, TTY)];

        let derived = world.run().derived;

        assert_eq!(
            state_of(&derived, &opencode("s1")),
            Some(CardState::Idle),
            "still alive, and still honest about it"
        );
        assert_eq!(
            pane_of(&derived, &opencode("s1")),
            None,
            "occupancy is not location: nothing here says this Session's agent is in that pane"
        );
    }

    #[test]
    fn a_process_table_that_was_not_read_in_full_re_earns_nothing() {
        // Leg 2's other half. An absence we could not see is a reason not to conclude death
        // (Rule L2 keeps the Card alive on bare occupancy); it is never evidence to act on.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.processes_reach = unreadable("the processes on ttys004", "ps: illegal option");

        let derived = world.run().derived;

        assert!(
            state_of(&derived, &opencode("s1")).is_some_and(CardState::is_alive),
            "the attributed process is still there; only our confidence in the listing is gone"
        );
        assert_eq!(pane_of(&derived, &opencode("s1")), None);
    }

    #[test]
    fn a_mux_that_was_not_read_in_full_re_earns_nothing() {
        // Leg 1's other half: a partial pane listing can hide the second pane on that tty, or the
        // rival claimant, that legs 3 and 4 exist to notice — and freshness is exactly what this
        // rule is substituting for.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.panes_reach = unreadable("a listing of every pane", "timed out after 2000ms");

        let derived = world.run().derived;

        assert!(state_of(&derived, &opencode("s1")).is_some_and(CardState::is_alive));
        assert_eq!(pane_of(&derived, &opencode("s1")), None);
    }

    #[test]
    fn a_pane_gone_from_this_tick_re_earns_nothing() {
        // Leg 1's first half. WezTerm restarted, or the user closed the pane: with no observation
        // of it there is no C-hook candidate at all, and no state either.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.panes.clear();

        let derived = world.run().derived;

        assert_eq!(pane_of(&derived, &opencode("s1")), None);
        assert_ne!(
            state_of(&derived, &opencode("s1")),
            Some(CardState::Idle),
            "nothing corroborates the pane, so nothing corroborates the idle claim either"
        );
    }

    #[test]
    fn the_freshest_claim_on_a_pane_wins_and_the_older_one_gets_no_target() {
        // Leg 3, and the bound on this rule's failure direction: a Session that replaced ours in
        // that pane and emits *any* event claims it with a newer stamp. It takes the pane; the
        // older claim is refused rather than both being dropped as contested, because there is no
        // ambiguity left to refuse — one of these two claims is strictly newer than the other.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.programs[0].sessions.push(listing(
            opencode("s2"),
            "the session that took the pane",
            PROJ,
        ));
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s2",
            "session.idle",
            ago(STALE_CLAIM_MILLIS / 2),
            2,
        ));

        let derived = world.run().derived;

        assert_eq!(
            pane_of(&derived, &opencode("s2")),
            Some(PaneId::new(LIVE_PANE)),
            "the newer claim is the one this tick's process most plausibly belongs to"
        );
        assert_eq!(
            pane_of(&derived, &opencode("s1")),
            None,
            "and the Session whose claim it superseded is left with no target, honestly"
        );
    }

    #[test]
    fn two_equally_old_claims_on_one_pane_re_earn_nothing_for_either() {
        // A tie is a doubt: neither claim is the newest, and nothing else in this tick tells the
        // two apart. Both Cards keep their state and report no target.
        let mut world = idle_opencode_with_a_stale_pane_claim();
        world.programs[0].sessions.push(listing(
            opencode("s2"),
            "the session that took the pane",
            PROJ,
        ));
        world.absorb(hook_of(
            HarnessKind::Opencode,
            "s2",
            "session.idle",
            ago(STALE_CLAIM_MILLIS),
            2,
        ));

        let derived = world.run().derived;

        for session in ["s1", "s2"] {
            assert_eq!(pane_of(&derived, &opencode(session)), None);
            assert!(state_of(&derived, &opencode(session)).is_some_and(CardState::is_alive));
        }
    }

    #[test]
    fn a_fresh_pid_link_pointing_elsewhere_defeats_an_expired_hook_claim() {
        // Leg 4: revalidation lives only in the lone-C-hook branch, so a live channel that
        // disagrees still mints nothing — staleness never outranks freshness. Pane 1's tty even
        // holds an attributed process of this harness; the fresh status file says the Session is
        // on pane 2, and two chains that disagree name no pane at all.
        let mut world = live_session();
        world.panes = vec![
            pane_observation(LIVE_PANE, Some(TTY), Some(PROJ)),
            pane_observation(2, Some(OTHER_TTY), Some(PROJ)),
        ];
        world.processes = vec![process(LIVE_PID, OTHER_TTY), process(LIVE_PID + 1, TTY)];
        world.absorb(hook("s1", "Stop", ago(STALE_CLAIM_MILLIS), 1));

        assert_eq!(
            pane_of(&world.run().derived, &claude("s1")),
            None,
            "two claims, two panes: acting on either would be a coin toss, expired or not"
        );
    }

    #[test]
    fn a_readable_end_event_defeats_revalidation_of_its_own_claim() {
        // Leg 4's second half, the same defeat Rule L2 applies: hooks we can read saying the agent
        // left that pane are a newer statement than the claim being re-earned. The Card is alive
        // here only through its confirmed pid, whose tty belongs to no pane — so C-hook is alone,
        // and the `SessionEnd` is the only thing standing between it and a target.
        let ended = |kind: &str| {
            let mut world = live_session();
            world.processes = vec![process(LIVE_PID, OTHER_TTY), process(LIVE_PID + 1, TTY)];
            world.absorb(hook("s1", kind, ago(STALE_CLAIM_MILLIS), 1));
            world
        };

        assert_eq!(
            pane_of(&ended("SessionEnd").run().derived, &claude("s1")),
            None,
            "the agent said it left that pane; whatever is in there now is not it"
        );
        assert_eq!(
            pane_of(&ended("Stop").run().derived, &claude("s1")),
            Some(PaneId::new(LIVE_PANE)),
            "and with the same tick minus the exit event, the claim is re-earned"
        );
    }

    #[test]
    fn a_claude_session_whose_status_file_went_stale_is_re_earned_by_the_same_legs() {
        // One rule, both programs: nothing in the four legs names a Harness, so a Claude
        // Code Session whose pid stopped being named — the store went quiet, the file was not
        // rewritten — is re-earned by exactly the evidence opencode's is. Its own process on its
        // own pane's tty is the corroboration.
        let mut world = live_session();
        world.programs[0].signals.clear();
        world.absorb(hook("s1", "Stop", ago(STALE_CLAIM_MILLIS), 1));

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Idle));
        assert_eq!(
            pane_of(&derived, &claude("s1")),
            Some(PaneId::new(LIVE_PANE))
        );
    }

    #[test]
    fn an_expired_claim_that_the_other_chain_already_corroborates_is_minted_once_not_twice() {
        // Composition, stated out loud: when a stale C-tty agrees with a stale C-hook the
        // agreement clause mints first and revalidation is never consulted, so the two paths
        // cannot disagree about the same pane. (`two_stale_links_that_agree_still_mint` pins the
        // agreement itself; this pins that adding the OS evidence changes nothing about it.)
        let stale = ago(STALE_CLAIM_MILLIS);
        let mut world = live_session();
        world.programs[0].signals = vec![pid_signal("s1", LIVE_PID, Some(stale))];
        world.absorb(hook("s1", "Stop", stale, 1));

        let derived = world.run().derived;

        assert_eq!(
            pane_of(&derived, &claude("s1")),
            Some(PaneId::new(LIVE_PANE))
        );
        assert_eq!(
            derived
                .cards
                .iter()
                .filter(|card| card.pane.is_some())
                .count(),
            1,
            "one pane, one claimant, whichever path named it"
        );
    }

    // ---- Rule P: the agent process ------------------------------------------------------------

    /// The `AttributedProcess` on the Card for `id`, if this tick minted one.
    fn agent_of<'d>(derived: &'d Derived, id: &CardId) -> Option<&'d AttributedProcess> {
        card_of(derived, id).and_then(|card| card.agent.as_ref())
    }

    #[test]
    fn one_agent_process_on_the_verified_panes_tty_is_attributed_to_the_card() {
        // arrivals.feature: "Slay needs an unambiguously attributed process". All four
        // conditions hold: a verified pane, a tty, a readable process table, and exactly one
        // process on that tty attributed to this Card's own harness.
        let derived = live_session().run().derived;

        let attributed = agent_of(&derived, &claude("s1"));
        assert_eq!(
            attributed.map(AttributedProcess::pid),
            Some(Pid::new(LIVE_PID))
        );
        assert_eq!(
            attributed.map(AttributedProcess::tick),
            Some(TickId::new(TICK)),
            "the attribution is stamped with this tick — a pid kept across ticks may name \
             somebody else's program by then"
        );
        assert_eq!(
            attributed.map(AttributedProcess::harness),
            Some(HarnessKind::ClaudeCode),
        );
    }

    #[test]
    fn a_process_reporting_pid_zero_is_never_attributed() {
        // FIX3, Rule P condition 5: kill(2) treats pid 0 as "every process in the signalling
        // process's own process group", not one process. A `ProcessObservation` claiming it
        // (never a real pid on a sane OS, but nothing here trusts that) must be excluded before
        // Rule P even counts candidates — never minted, not signalled and then refused later.
        let mut world = live_session();
        world.processes = vec![process(0, TTY)];
        world.programs[0].signals = vec![pid_signal("s1", 0, Some(ago(1_000)))];

        let derived = world.run().derived;

        assert!(
            state_of(&derived, &claude("s1")).is_some_and(CardState::is_alive),
            "liveness itself does not depend on Rule P's stricter exclusion"
        );
        assert_eq!(
            agent_of(&derived, &claude("s1")),
            None,
            "pid 0 must never become a Slay target, ambiguous or not"
        );
    }

    #[test]
    fn two_processes_of_the_same_program_on_one_tty_attribute_neither() {
        // The case Rule P exists for. Two `claude` processes on the pane's tty: at least one of
        // them is not this Session, nothing in this tick says which, and a wrong SIGTERM cannot
        // be undone — so no process is named at all.
        let mut world = live_session();
        world.processes.push(process(LIVE_PID + 1, TTY));

        let derived = world.run().derived;

        assert!(
            state_of(&derived, &claude("s1")).is_some_and(CardState::is_alive),
            "liveness is unaffected: the Session is plainly running"
        );
        assert_eq!(
            agent_of(&derived, &claude("s1")),
            None,
            "ambiguity is refused, not resolved by picking one"
        );
    }

    #[test]
    fn the_same_process_observed_twice_is_still_one_process() {
        // The determinism rule applied to Rule P: a duplicated observation is a re-delivery, not
        // a second process, and must not turn a clear attribution into a refusal.
        let mut world = live_session();
        world.processes.push(process(LIVE_PID, TTY));

        let derived = world.run().derived;

        assert_eq!(
            agent_of(&derived, &claude("s1")).map(AttributedProcess::pid),
            Some(Pid::new(LIVE_PID))
        );
    }

    #[test]
    fn a_process_of_another_program_on_the_tty_is_never_this_cards_agent() {
        // The pane holds an opencode process and a login shell; the Card is Claude Code's. No
        // process on that tty is this Card's harness, so nothing is attributed — the shell is
        // not "close enough", and neither is another agent.
        let mut world = live_session();
        world.processes = vec![
            agent_process(LIVE_PID, TTY, HarnessKind::Opencode),
            shell_process(LIVE_PID + 5, TTY),
        ];
        world.programs = vec![program_observation(
            HarnessKind::ClaudeCode,
            HarnessReach::Read,
            vec![listing(claude("s1"), "fix the parser", PROJ)],
            vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
        )];

        let derived = world.run().derived;

        assert_eq!(agent_of(&derived, &claude("s1")), None);
    }

    #[test]
    fn an_unreadable_process_table_attributes_nothing_even_when_one_row_matched() {
        // "Exactly one" is a claim about how many there are, and a partial listing cannot
        // support it: the row that would have made this ambiguous may simply be one we failed to
        // read. The Card keeps its pane and its state; only the signal target is withheld.
        let mut world = live_session();
        world.processes_reach = unreadable("a process listing", "ps: permission denied");

        let derived = world.run().derived;

        assert!(state_of(&derived, &claude("s1")).is_some_and(CardState::is_alive));
        assert_eq!(agent_of(&derived, &claude("s1")), None);
    }

    #[test]
    fn a_card_with_no_verified_pane_has_no_agent_process() {
        // Rule P condition 1. The pid is confirmed running, so the Card is alive — but the pane
        // that would tie *that* process to *this* Session was never minted, and Rule P will not
        // reach around Rule V.
        let mut world = live_session();
        world.panes = vec![pane_observation(LIVE_PANE, Some(TTY), Some("/w/elsewhere"))];
        world.processes = vec![process(LIVE_PID, OTHER_TTY)];

        let derived = world.run().derived;

        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|c| c.pane.clone()),
            None
        );
        assert_eq!(agent_of(&derived, &claude("s1")), None);
    }

    #[test]
    fn a_dead_card_never_carries_an_agent_process() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);

        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Dead));
        assert_eq!(agent_of(&derived, &claude("s1")), None);
    }

    #[test]
    fn a_contested_pane_costs_both_cards_their_agent_process_as_well_as_their_pane() {
        // A pane two Cards both correlate to belongs to neither — and neither does the process
        // that was attributed *through* that pane's tty. That one would be signalled, not merely
        // focused, so it must go with the pane.
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![process(LIVE_PID, TTY)],
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![
                    listing(claude("s1"), "one", PROJ),
                    listing(claude("s2"), "two", PROJ),
                ],
                vec![
                    pid_signal("s1", LIVE_PID, Some(ago(1_000))),
                    pid_signal("s2", LIVE_PID, Some(ago(1_000))),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };

        let derived = world.run().derived;

        for session in ["s1", "s2"] {
            assert_eq!(
                card_of(&derived, &claude(session)).and_then(|c| c.pane.clone()),
                None
            );
            assert_eq!(agent_of(&derived, &claude(session)), None);
        }
    }

    // ---- Rule L2: an Ended we can read lets a still-open pane go Dead -------------------------

    #[test]
    fn a_fresh_session_end_lets_a_still_open_pane_reach_dead() {
        // Claude Code's path, unchanged by the attribution rule: the tty here still carries a
        // process the shell attributed to Claude Code, so L2's occupancy test would pass — and
        // `SessionEnd` defeats it before that test is ever reached.
        let mut world = live_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].signals.clear();
        world.absorb(hook("s1", "SessionEnd", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Dead),
            "the agent said it left; the shell now sitting in its pane is not it"
        );
    }

    #[test]
    fn an_unreadable_event_after_a_session_end_leaves_the_door_open() {
        let mut world = live_session();
        world.programs[0].signals.clear();
        world.absorb(hook("s1", "SessionEnd", ago(5_000), 1));
        world.absorb(hook("s1", "PreCompact", ago(4_000), 2));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "something happened after the end and we cannot read it — Dead would be a guess"
        );
    }

    #[test]
    fn a_confirmed_pid_outranks_a_session_end() {
        let mut world = live_session();
        world.absorb(hook("s1", "SessionEnd", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "the OS still runs the pid the program named: an event cannot argue with that"
        );
    }

    // ---- Rule D: an unreadable OS port is never evidence of death -----------------------------

    #[test]
    fn a_mux_that_could_not_be_listed_never_declares_a_card_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.panes_reach = unreadable("a listing of every pane", "timed out after 2000ms");

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "detection.feature: a failed `wezterm cli list` fabricates no state"
        );
    }

    #[test]
    fn a_process_table_that_could_not_be_read_never_declares_a_card_dead() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.processes_reach = unreadable("the processes on ttys004", "ps: no such tty");

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "a pid we could not look for is not a pid that is gone"
        );
    }

    // ---- Rule S: independence, counted per source ---------------------------------------------

    #[test]
    fn one_file_claiming_attention_and_supplying_its_own_pid_is_not_waiting() {
        // The status file says "needs a human" and names the pid that proves it is alive. The OS
        // confirms that pid — but every link in the chain came from one file.
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].signals = vec![
            sourced_pid(SignalSource::StatusFile, "s1", LIVE_PID, Some(ago(1_000))),
            sourced_hint(
                SignalSource::StatusFile,
                "s1",
                ActivityHint::NeedsAttention,
                Some(ago(1_000)),
            ),
        ];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown),
            "a source cannot corroborate itself; Unknown, and never Idle"
        );
    }

    #[test]
    fn an_attention_claim_whose_liveness_came_from_another_source_is_waiting() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].signals = vec![
            sourced_pid(SignalSource::SessionStore, "s1", LIVE_PID, Some(ago(1_000))),
            sourced_hint(
                SignalSource::StatusFile,
                "s1",
                ActivityHint::NeedsAttention,
                Some(ago(1_000)),
            ),
        ];

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Waiting),
            "two sources, two chains: that is the corroboration Waiting owes"
        );
    }

    #[test]
    fn an_occupied_hook_pane_corroborates_a_hooked_attention_request() {
        // opencode's plugin: no pid anywhere. The hook wrote a pane id, the mux confirmed the
        // pane, the OS confirmed a process in it — three parties, so Waiting stands.
        let mut world = live_session();
        world.programs[0].signals.clear();
        world.absorb(hook("s1", "permission.asked", ago(5_000), 1));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Waiting)
        );
    }

    #[test]
    fn two_disagreeing_claims_from_one_source_are_one_degraded_signal() {
        // A status file that says both things says nothing — and must not drag the independent
        // hook claim into a disagreement.
        let mut world = live_session();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::StatusFile,
            "s1",
            ActivityHint::Working,
            Some(ago(1_000)),
        ));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::StatusFile,
            "s1",
            ActivityHint::AtPrompt,
            Some(ago(1_000)),
        ));

        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle)
        );
    }

    #[test]
    fn an_uncorroborated_attention_claim_still_vetoes_idle() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].signals = vec![
            sourced_pid(SignalSource::StatusFile, "s1", LIVE_PID, Some(ago(1_000))),
            sourced_hint(
                SignalSource::StatusFile,
                "s1",
                ActivityHint::NeedsAttention,
                Some(ago(1_000)),
            ),
            sourced_hint(
                SignalSource::StatusFile,
                "s1",
                ActivityHint::AtPrompt,
                Some(ago(1_000)),
            ),
        ];

        assert_ne!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Idle),
            "the cardinal sin stays impossible even when corroboration is missing"
        );
    }

    // ---- Rule T: tracking ---------------------------------------------------------------------

    #[test]
    fn a_detected_running_session_is_tracked_automatically() {
        let outcome = live_session().run();

        assert!(outcome.tracking.tracked().contains(&claude("s1")));
        assert!(outcome.changed, "the shell must persist the new Card");
        assert!(card_of(&outcome.derived, &claude("s1")).is_some());
    }

    #[test]
    fn a_buried_session_is_never_auto_tracked_and_never_rendered() {
        let mut world = live_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);

        let outcome = world.run();

        assert!(!outcome.tracking.tracked().contains(&claude("s1")));
        assert!(outcome.tracking.buried().contains(&claude("s1")));
        assert_eq!(
            card_of(&outcome.derived, &claude("s1")),
            None,
            "buried stays buried until an explicit Raise"
        );
    }

    #[test]
    fn a_card_recorded_as_both_tracked_and_buried_resolves_to_buried_at_load() {
        // Before M1, `tracked` and `buried` were
        // two separate `BTreeSet`s and a raw `state.json` recording an id in both was a
        // representable, silently-held contradiction that `reconcile` repaired by hand on the
        // very first tick — a repair visible as `changed == true`, because the record itself
        // still needed rewriting after `TrackingState::from_parts` accepted the raw bytes as-is.
        // One `Standing` per id makes the contradiction unrepresentable *at construction*
        // (`TrackingState::from_parts`, buried-wins — the same precedence Rule T already gave
        // such an id every tick: "buried stays buried, when a person buried it"), so there is
        // nothing left for this tick's `reconcile` to fix — `changed` is honestly `false`.
        let tracking = tracking_of(&[claude("s1")], &[claude("s1")]);
        assert!(
            !tracking.tracked().contains(&claude("s1")),
            "already resolved before reconcile ever runs"
        );
        assert!(tracking.buried().contains(&claude("s1")));

        let mut world = live_session();
        world.tracking = tracking;

        let outcome = world.run();

        assert!(!outcome.tracking.tracked().contains(&claude("s1")));
        assert!(outcome.tracking.buried().contains(&claude("s1")));
        assert!(
            !outcome.changed,
            "nothing about this tick's own rules touched the record — the resolution already \
             happened at load, not here"
        );
        assert_eq!(card_of(&outcome.derived, &claude("s1")), None);
    }

    // ---- Rule T: burial provenance (ADR-0011) -------------------------------------------------

    /// `tracking_of` with the burials marked as the first-start adoption pass's own, rather than
    /// as a person's — the state ADR-0008's pass leaves behind on a machine agentlemancer had never
    /// looked at before.
    fn adopted_burial(tracked: &[CardId], buried: &[CardId]) -> TrackingState {
        TrackingState::from_parts(TrackingStateParts {
            tracked: tracked.iter().cloned().collect(),
            buried: buried.iter().cloned().collect(),
            adopted: buried.iter().cloned().collect(),
            aliases: BTreeMap::new(),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    #[test]
    fn a_session_the_first_start_pass_buried_comes_back_when_it_comes_alive() {
        // The promise CONTEXT.md makes — "only the user Buries" — was broken in spirit by
        // ADR-0008's own pass: it buries every catalogued Session that happened not to be running
        // in the one instant agentlemancer first looked, and Rule T then excluded it *unconditionally*.
        // A Session buried by that snapshot which later genuinely runs was invisible forever, on
        // the strength of a choice nobody made.
        let mut world = live_session();
        world.tracking = adopted_burial(&[], &[claude("s1")]);

        let outcome = world.run();

        assert!(
            outcome.tracking.tracked().contains(&claude("s1")),
            "nobody buried this: the snapshot did, and the snapshot has been overtaken"
        );
        assert!(
            !outcome.tracking.buried().contains(&claude("s1")),
            "and it is not left Raised-and-buried at once, which would flap every tick"
        );
        assert!(
            !outcome.tracking.adopted().contains(&claude("s1")),
            "provenance describes a burial; there is no burial left to describe"
        );
        assert!(card_of(&outcome.derived, &claude("s1")).is_some());
    }

    #[test]
    fn a_session_the_user_buried_stays_buried_however_alive_it_gets() {
        // The other half, and the one that matters more: a person's decision is not a snapshot,
        // and nothing about the world overturns it. Same world, same liveness — only the
        // provenance differs.
        let mut world = live_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);

        let outcome = world.run();

        assert!(
            outcome.tracking.buried().contains(&claude("s1")),
            "buried stays buried until an explicit Raise (CONTEXT.md \"Bury\")"
        );
        assert!(!outcome.tracking.tracked().contains(&claude("s1")));
        assert_eq!(card_of(&outcome.derived, &claude("s1")), None);
    }

    #[test]
    fn an_adoption_burial_that_is_not_alive_stays_buried_and_keeps_its_provenance() {
        // Auto-Raise is keyed on live evidence, exactly as Rule T's ordinary union is. A
        // catalogued Session that is still not running is still, correctly, out of sight — and
        // it keeps its adoption record, so the *next* tick that finds it alive can lift it.
        let mut world = dead_session();
        world.tracking = adopted_burial(&[], &[claude("s1")]);

        let outcome = world.run();

        assert!(outcome.tracking.buried().contains(&claude("s1")));
        assert!(
            outcome.tracking.adopted().contains(&claude("s1")),
            "the record has to survive the ticks in between, or the promise expires unused"
        );
        assert_eq!(card_of(&outcome.derived, &claude("s1")), None);
    }

    #[test]
    fn the_first_start_pass_records_its_own_burials_as_its_own() {
        // Provenance is written in the same breath as the burial it describes, or the very first
        // thing agentlemancer ever does becomes a set of burials indistinguishable from a user's.
        let mut world = live_session();
        world.programs = vec![program_observation(
            HarnessKind::ClaudeCode,
            HarnessReach::Read,
            vec![
                listing(claude("s1"), "the running one", PROJ),
                listing(claude("s2"), "the quiet one", PROJ),
            ],
            vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
        )];

        let outcome = world.run();

        assert!(
            outcome.tracking.buried().contains(&claude("s2")),
            "ADR-0008's classification is unchanged: not running, not Raised"
        );
        assert_eq!(
            outcome.tracking.adopted(),
            outcome.tracking.buried(),
            "and every one of them is the pass's own, because a first start has no user choices \
             in it yet by definition"
        );
    }

    #[test]
    fn burying_a_card_by_hand_makes_the_burial_the_users_own() {
        // The provenance a Bury must carry, asserted where Bury lives rather than assumed: a
        // Card the first-start pass buried, then Raised, then buried by the user, must not be
        // auto-Raised the next time it draws breath.
        let mut world = live_session();
        world.tracking = adopted_burial(&[], &[claude("s1")]);
        let raised = world.run().tracking;
        world.tracking = raised;

        // The user buries it, through the same path `plan` takes: one `Standing::Buried` insert
        // replaces whatever it was (M1) — there is no separate `adopted` entry left to remove.
        let mut buried = world.tracking.clone();
        buried.standing.insert(claude("s1"), Standing::Buried);
        world.tracking = buried;

        let outcome = world.run();

        assert!(
            outcome.tracking.buried().contains(&claude("s1")),
            "the Session is as alive as it ever was; what changed is that a person decided"
        );
    }

    #[test]
    fn a_dead_tracked_card_stays_tracked_and_stays_visible() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);

        let outcome = world.run();

        assert_eq!(
            state_of(&outcome.derived, &claude("s1")),
            Some(CardState::Dead)
        );
        assert!(
            outcome.tracking.tracked().contains(&claude("s1")),
            "reconcile never un-tracks: that is Bury's alone"
        );
    }

    #[test]
    fn a_catalogued_session_nobody_tracks_gets_no_card() {
        // Deliberately narrowed by ADR-0008: `dead_session()`'s tracking is untouched, which is
        // exactly first start's trigger, so this Session — Catalogued, no live-process evidence
        // — is classified Buried in this same pass rather than staying merely absent from every
        // record. The rendering claim survives unchanged: the sidebar shows Raised Sessions, and
        // a Buried one is not one of them.
        let outcome = dead_session().run();

        assert_eq!(
            card_of(&outcome.derived, &claude("s1")),
            None,
            "the sidebar shows Raised Sessions; the Catalog is browsed, not rendered"
        );
        assert!(
            outcome.tracking.buried().contains(&claude("s1")),
            "first start classifies the whole Catalog once: no live evidence means Buried"
        );
        assert!(
            outcome.changed,
            "the first-start classification is itself a write"
        );
    }

    // ---- Rule T: first start, and ghosts (ADR-0008) --------------------------------------------

    #[test]
    fn first_start_classifies_a_mixed_world_in_one_pass() {
        // The ADR's own mixed-world pin, on a store that has never recorded a choice: a live
        // claude Session confirmed by a named pid (L1), a live opencode Session confirmed only
        // by its hook-claimed pane and the process occupying that pane's tty (L2 — the "payload
        // pane claim" a harness with no pid to name is left with), a dead catalogued Session
        // with no live-process evidence at all, and a background ghost — a live process this
        // tick knows about only because a signal names its pid, with no `SessionListing` behind
        // it at all.
        const OPENCODE_PANE: u64 = 2;
        const GHOST_PID: u32 = LIVE_PID + 99;
        let dead = claude("s-dead");
        let live_claude = claude("s-claude");
        let live_opencode = opencode("s-opencode");
        let ghost = claude("s-ghost");

        let mut world = World {
            panes: vec![
                pane_observation(LIVE_PANE, Some(TTY), Some(PROJ)),
                pane_observation(OPENCODE_PANE, Some(OTHER_TTY), Some(SCRATCH)),
            ],
            processes: vec![
                process(LIVE_PID, TTY),
                agent_process(LIVE_PID + 1, OTHER_TTY, HarnessKind::Opencode),
                detached_process(GHOST_PID),
            ],
            programs: vec![
                program_observation(
                    HarnessKind::ClaudeCode,
                    HarnessReach::Read,
                    vec![
                        listing(dead.clone(), "nothing running", PROJ),
                        listing(live_claude.clone(), "fix the parser", PROJ),
                    ],
                    vec![
                        pid_signal("s-claude", LIVE_PID, Some(ago(1_000))),
                        // No `SessionListing` names "s-ghost" anywhere — this is what makes it a
                        // ghost — but this signal is exactly how its `CardId` becomes a candidate
                        // at all, and exactly how the process table confirms it (L1).
                        pid_signal("s-ghost", GHOST_PID, Some(ago(1_000))),
                    ],
                ),
                program_observation(
                    HarnessKind::Opencode,
                    HarnessReach::Read,
                    vec![listing(live_opencode.clone(), "review the diff", SCRATCH)],
                    Vec::new(),
                ),
            ],
            repos: vec![
                in_repository(PROJ, PROJ, None),
                in_repository(SCRATCH, SCRATCH, None),
            ],
            ..World::default()
        };
        world.events.absorb(HookEvent {
            note: None,
            tool: None,
            harness: HookHarness::Known(HarnessKind::Opencode),
            session: SessionId::new("s-opencode".to_owned()),
            kind: HookEventKind::from_wire("Stop"),
            cwd: PathBuf::from(SCRATCH),
            pane: Some(PaneId::new(OPENCODE_PANE)),
            at: ago(5_000),
            position: DeliveryIndex::new(1),
            aborted: false,
            level: None,
        });

        let outcome = world.run();

        assert!(
            outcome.tracking.tracked().contains(&live_claude),
            "L1: a named, confirmed pid is live-process evidence"
        );
        assert!(
            outcome.tracking.tracked().contains(&live_opencode),
            "L2: a hook-claimed pane occupied by this program's own process is live-process \
             evidence too, with no pid named anywhere"
        );
        assert!(
            outcome.tracking.buried().contains(&dead),
            "a Catalog Session with no live-process evidence is Buried, not left untouched"
        );
        assert!(
            outcome.tracking.tracked().contains(&ghost),
            "live-process evidence Raises a Session whether or not it has a Catalog row"
        );
        assert!(
            !outcome.tracking.buried().contains(&ghost),
            "the Buried half of first start is the Catalog only; a ghost is never in it"
        );
        for card in [&dead, &live_claude, &live_opencode, &ghost] {
            assert!(
                !(outcome.tracking.tracked().contains(card)
                    && outcome.tracking.buried().contains(card)),
                "{card:?}: Raised and Buried at once is the one contradiction reconcile repairs"
            );
        }
    }

    #[test]
    fn a_ghost_with_no_catalog_row_and_no_live_evidence_is_never_auto_raised() {
        // ADR-0008 §4's explicit, tested clause on Rule T: a `CardId` known only because a hook
        // event mentions it — no `SessionListing`, no signal, no process anywhere confirming it
        // — earns no Card from that mention alone.
        let ghost = claude("s-ghost");
        let mut world = World::default();
        world.absorb(hook("s-ghost", "session.idle", ago(5_000), 1));

        let outcome = world.run();

        assert!(!outcome.tracking.tracked().contains(&ghost));
        assert!(
            !outcome.tracking.buried().contains(&ghost),
            "not in the Catalog, so first start's Buried half does not touch it either"
        );
        assert_eq!(card_of(&outcome.derived, &ghost), None);
    }

    #[test]
    fn an_already_raised_ghost_stays_until_the_user_buries_it() {
        // The other half of ADR-0008 §4: a ghost that was Raised long ago, while it was still
        // alive, is not silently un-Raised once its evidence disappears — `reconcile` never
        // un-Raises anything; that is Bury's alone, on the user's own say-so, in the Finder.
        let ghost = claude("s-ghost");
        let mut world = World {
            tracking: tracking_of(std::slice::from_ref(&ghost), &[]),
            ..World::default()
        };
        world.absorb(hook("s-ghost", "session.idle", ago(5_000), 1));

        let outcome = world.run();

        assert!(
            outcome.tracking.tracked().contains(&ghost),
            "reconcile never un-Raises; only Bury does"
        );
        assert!(
            card_of(&outcome.derived, &ghost).is_some(),
            "a Raised ghost still renders, honestly, on whatever its own signals support"
        );
    }

    #[test]
    fn first_start_defers_when_a_reach_is_not_read() {
        // Deferring is free: writing nothing keeps `is_untouched` true for the next tick that
        // can actually look, rather than Burying the whole Catalog on the strength of a process
        // table (or mux) this tick could not read (Defense in Depth).
        for (panes_reach, processes_reach) in [
            (
                unreadable("a listing of every pane", "timed out after 2000ms"),
                readable(),
            ),
            (
                readable(),
                unreadable("the processes on ttys004", "ps: illegal option"),
            ),
        ] {
            let mut world = dead_session();
            world.panes_reach = panes_reach;
            world.processes_reach = processes_reach;

            let outcome = world.run();

            assert!(
                !outcome.changed,
                "an unreadable surface must defer the classification entirely, writing nothing"
            );
            assert!(outcome.tracking.is_untouched());
        }
    }

    #[test]
    fn a_steady_world_reports_no_change_so_nothing_is_rewritten() {
        let world = live_session();
        let first = world.run();
        let second = reconcile(
            &world.snapshot(),
            &world.events,
            first.tracking.clone(),
            &crate::rules::RuleSet::new(Vec::new()),
        );

        assert!(
            !second.changed,
            "the save-on-changed loop must not write once per second"
        );
        assert_eq!(second.tracking, first.tracking);
    }

    // ---- Rule G: Groups -----------------------------------------------------------------------

    #[test]
    fn cards_group_by_repository_root() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].sessions = vec![
            listing(claude("s1"), "src", "/w/proj/src"),
            listing(claude("s2"), "docs", "/w/proj/docs"),
        ];
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            pid_signal("s2", LIVE_PID, Some(ago(1_000))),
        ];
        world.repos = vec![
            in_repository("/w/proj/src", PROJ, None),
            in_repository("/w/proj/docs", PROJ, None),
        ];

        let derived = world.run().derived;

        assert_eq!(derived.crypts.len(), 1);
        assert_eq!(derived.crypts[0].id, CryptId::new(PathBuf::from(PROJ)));
        assert_eq!(derived.crypts[0].title, "proj", "the name, not the path");
    }

    #[test]
    fn the_home_folder_groups_under_a_tilde() {
        // Contract ruling on `crypt_title` (CONTEXT.md "Crypt"): the home directory reads as
        // `~`, never its own bare name — and `home` only ever comes from `TickSnapshot::home`,
        // resolved once by the shell, never guessed at here.
        let mut world = live_session();
        world.home = Some(PathBuf::from(PROJ));

        let derived = world.run().derived;

        assert_eq!(derived.crypts.len(), 1);
        assert_eq!(derived.crypts[0].title, "~");
    }

    #[test]
    fn a_session_whose_folder_was_never_recorded_groups_under_no_folder() {
        // ADR-0008's own ghost shape: no listing and no event names a folder, so
        // `build_card_facts` falls back to an empty `PathBuf` — and a Crypt header with nothing
        // on it names nothing (CONTEXT.md "Crypt"), so it must never render as the empty string
        // the live incident actually produced.
        let mut world = live_session();
        world.programs[0].sessions[0].folder = PathBuf::new();
        world.repos.clear();

        let derived = world.run().derived;

        assert_eq!(derived.crypts.len(), 1);
        assert_eq!(derived.crypts[0].title, "(no folder)");
        assert_eq!(derived.crypts[0].id, CryptId::new(PathBuf::new()));
    }

    #[test]
    fn a_worktree_card_folds_into_its_repository_group_and_is_badged() {
        let badge = WorktreeBadge::from_untrusted("proj-fix", "fix");
        let mut world = live_session();
        world.programs[0].sessions = vec![listing(claude("s1"), "fix", WORKTREE)];
        world.repos = vec![in_repository(WORKTREE, PROJ, Some(badge.clone()))];

        let derived = world.run().derived;

        assert_eq!(
            group_of(&derived, &claude("s1")).map(|crypt| crypt.id.clone()),
            Some(CryptId::new(PathBuf::from(PROJ)))
        );
        assert_eq!(
            card_of(&derived, &claude("s1")).and_then(|card| card.worktree.clone()),
            Some(badge)
        );
    }

    #[test]
    fn a_non_repository_folder_is_its_own_group() {
        let mut world = live_session();
        world.programs[0].sessions = vec![listing(claude("s1"), "scratch", SCRATCH)];
        world.repos = vec![repo(SCRATCH, RepoOutcome::PlainFolder)];

        let derived = world.run().derived;

        assert_eq!(
            group_of(&derived, &claude("s1")).map(|crypt| crypt.id.clone()),
            Some(CryptId::new(PathBuf::from(SCRATCH)))
        );
    }

    #[test]
    fn a_folder_with_no_resolution_at_all_still_gets_a_group() {
        let mut world = live_session();
        world.repos.clear();

        assert!(
            group_of(&world.run().derived, &claude("s1")).is_some(),
            "an unasked folder groups by itself; it never falls out of the sidebar"
        );
    }

    #[test]
    fn projects_render_by_kind_and_title_while_group_order_only_appends() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].sessions = vec![
            listing(claude("s1"), "one", PROJ),
            listing(claude("s2"), "two", SCRATCH),
        ];
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            pid_signal("s2", LIVE_PID, Some(ago(1_000))),
        ];
        world.repos = vec![
            in_repository(PROJ, PROJ, None),
            repo(SCRATCH, RepoOutcome::PlainFolder),
        ];
        world.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::new(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            // Scratch was seen first; that position decides nothing any more (ADR-0031, R6).
            group_order: vec![CryptId::new(PathBuf::from(SCRATCH))],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        let outcome = world.run();
        let order: Vec<CryptId> = outcome
            .derived
            .crypts
            .iter()
            .map(|crypt| crypt.id.clone())
            .collect();

        assert_eq!(
            order,
            vec![
                CryptId::new(PathBuf::from(PROJ)),
                CryptId::new(PathBuf::from(SCRATCH)),
            ],
            "the git project renders before the plain folder, whatever group_order says"
        );
        assert_eq!(
            outcome.tracking.group_order(),
            &[
                CryptId::new(PathBuf::from(SCRATCH)),
                CryptId::new(PathBuf::from(PROJ)),
            ],
            "group_order is only appended to: never fabricated, never erased, never reordered"
        );
    }

    #[test]
    fn cards_render_by_title_while_card_order_only_appends() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].sessions = vec![
            listing(claude("s1"), "one", PROJ),
            listing(claude("s2"), "two", PROJ),
        ];
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            pid_signal("s2", LIVE_PID, Some(ago(1_000))),
        ];
        let group = CryptId::new(PathBuf::from(PROJ));
        world.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([claude("s2")]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: vec![group.clone()],
            collapsed: BTreeSet::new(),
            // An old file's manual permutation put s2 first; it decides nothing any more.
            card_order: BTreeMap::from([(group.clone(), vec![claude("s2")])]),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        let outcome = world.run();

        assert_eq!(
            outcome.derived.crypts[0].cards,
            vec![claude("s1"), claude("s2")],
            "\"one\" before \"two\": displayed title order, whatever card_order says"
        );
        assert_eq!(
            outcome.tracking.card_order().get(&group),
            Some(&vec![claude("s2"), claude("s1")]),
            "card_order is only appended to: the new Card lands after the recorded one"
        );
    }

    #[test]
    fn the_flat_card_list_is_in_render_order() {
        let mut world = live_session();
        world.panes.clear();
        world.programs[0].sessions = vec![
            listing(claude("s1"), "one", SCRATCH),
            listing(claude("s2"), "two", PROJ),
        ];
        world.programs[0].signals = vec![
            pid_signal("s1", LIVE_PID, Some(ago(1_000))),
            pid_signal("s2", LIVE_PID, Some(ago(1_000))),
        ];
        world.repos = vec![
            repo(SCRATCH, RepoOutcome::PlainFolder),
            in_repository(PROJ, PROJ, None),
        ];

        let derived = world.run().derived;
        let flat: Vec<CardId> = derived.cards.iter().map(|card| card.id.clone()).collect();
        let by_crypt: Vec<CardId> = derived
            .crypts
            .iter()
            .flat_map(|crypt| crypt.cards.clone())
            .collect();

        assert_eq!(flat, by_crypt);
    }

    // ---- Rule Sc: screen corroboration of Waiting (ADR-0013) ---------------------------------

    /// The captured dialog, compiled straight out of the capture file — the same bytes
    /// `crate::screen`'s own tests use, so a rule test and a recognizer test can never be arguing
    /// about two different screens.
    const DIALOG: &str =
        include_str!("../../../docs/captures/2026-08-11-claude-permission-dialog.txt");

    /// The one BLOCKED Claude rule the Rule Sc cluster pins the transform's gate with (Q19 seq 4):
    /// a single case-insensitive `contains` of a phrase present in [`DIALOG`] and absent from the
    /// cluster's shell text. The shipped manifest's recognition of the capture is criterion 13's.
    fn dialog_rules() -> crate::rules::RuleSet {
        crate::rules::RuleSet::new(vec![crate::rules::Rule {
            id: "test_dialog".to_owned(),
            outcome: crate::rules::RuleOutcome::Blocked,
            priority: 0,
            region: crate::rules::Region::WholeRecent,
            gate: crate::rules::Gate {
                matchers: vec![crate::rules::Matcher::Contains(
                    "do you want to proceed?".to_owned(),
                )],
                ..crate::rules::Gate::default()
            },
            visible: crate::rules::Visibility {
                idle: false,
                blocker: true,
                working: false,
            },
            skip_state_update: false,
            word: Some(crate::domain::Cause::Permission),
        }])
    }

    /// A reading of `pane`, stamped now.
    fn screen(pane: u64, text: &str) -> ScreenObservation {
        ScreenObservation {
            pane: PaneId::new(pane),
            at: now(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn an_unknown_card_whose_pane_shows_a_permission_dialog_reads_waiting() {
        // `live_session` is exactly the shape this channel exists for: alive, in a pane, with no
        // Integration and nothing said about what it is doing.
        let mut world = live_session();
        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );

        world.rules = dialog_rules();

        world.screens = vec![screen(LIVE_PANE, DIALOG)];
        let derived = world.run().derived;

        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Waiting));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::ScreenCorroborated)
        );
    }

    #[test]
    fn a_screen_that_matches_nothing_leaves_the_card_exactly_as_it_was() {
        // Absence proves nothing: this is the assertion that the channel can only ever *add*.
        let mut world = live_session();
        let before = world.run().derived;
        world.rules = dialog_rules();
        world.screens = vec![screen(LIVE_PANE, "example-user@host ~ % ls\nCargo.toml\n")];
        let after = world.run().derived;

        assert_eq!(
            state_of(&after, &claude("s1")),
            state_of(&before, &claude("s1"))
        );
        assert_eq!(
            reason_of(&after, &claude("s1")),
            reason_of(&before, &claude("s1"))
        );
    }

    #[test]
    fn a_dialog_on_another_pane_says_nothing_about_this_card() {
        let mut world = live_session();
        world.rules = dialog_rules();
        world.screens = vec![screen(LIVE_PANE + 99, DIALOG)];
        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );
    }

    #[test]
    fn a_stale_reading_is_not_a_dialog_that_is_on_screen_now() {
        let mut world = live_session();
        world.rules = dialog_rules();
        world.screens = vec![ScreenObservation {
            at: ago(SCREEN_VALIDITY_MILLIS + 1),
            ..screen(LIVE_PANE, DIALOG)
        }];
        assert_eq!(
            state_of(&world.run().derived, &claude("s1")),
            Some(CardState::Unknown)
        );
    }

    #[test]
    fn a_screen_never_contradicts_what_the_hooks_reported() {
        // The standing clause made unreachable rather than merely obeyed (ADR-0006, ADR-0013):
        // every state but `Unknown` is left alone, whatever is drawn in the pane.
        for (kind, expected) in [
            ("UserPromptSubmit", CardState::Busy),
            ("Stop", CardState::Idle),
        ] {
            let mut world = live_session();
            world.absorb(hook("s1", kind, ago(1_000), 1));
            world.rules = dialog_rules();
            world.screens = vec![screen(LIVE_PANE, DIALOG)];
            let derived = world.run().derived;
            assert_eq!(state_of(&derived, &claude("s1")), Some(expected), "{kind}");
            assert_eq!(
                reason_of(&derived, &claude("s1")),
                Some(StateReason::SignalsAgree),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_screen_never_settles_a_disagreement_between_two_sources() {
        // A screen fills silence; it neither outranks a report nor breaks a tie between two. This
        // `Unknown` is not "nothing was heard" — it is two fresh claims of equal standing
        // contradicting each other, which Rule S refuses to tie-break — and answering it with a
        // third, weaker source would erase the disagreement from the only surface a user sees it
        // on.
        let mut world = live_session();
        world.programs[0].signals.push(sourced_hint(
            SignalSource::SessionStore,
            "s1",
            ActivityHint::Working,
            Some(ago(1_000)),
        ));
        world.programs[0].signals.push(sourced_hint(
            SignalSource::Transcript,
            "s1",
            ActivityHint::AtPrompt,
            Some(ago(1_000)),
        ));
        world.rules = dialog_rules();
        world.screens = vec![screen(LIVE_PANE, DIALOG)];

        let derived = world.run().derived;
        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Unknown));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::SourcesDisagree),
            "the disagreement survives the screen, exactly as it survives everything else"
        );
    }

    #[test]
    fn one_dialog_in_a_contested_pane_corroborates_neither_claimant() {
        // A pane two Cards both correlate to belongs to neither of them (Rule V's last word), so
        // the one question asked once in it must summon a human on neither Card. Structural, not
        // lucky: Rule Sc runs *after* the contested drop, so both Cards' panes are already `None`
        // by the time a screen is looked for.
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![process(LIVE_PID, TTY)],
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                vec![
                    listing(claude("s1"), "one", PROJ),
                    listing(claude("s2"), "two", PROJ),
                ],
                vec![
                    pid_signal("s1", LIVE_PID, Some(ago(1_000))),
                    pid_signal("s2", LIVE_PID, Some(ago(1_000))),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            rules: dialog_rules(),
            screens: vec![screen(LIVE_PANE, DIALOG)],
            ..World::default()
        };

        let derived = world.run().derived;

        for session in ["s1", "s2"] {
            assert_eq!(
                state_of(&derived, &claude(session)),
                Some(CardState::Unknown),
                "{session}"
            );
            assert_ne!(
                reason_of(&derived, &claude(session)),
                Some(StateReason::ScreenCorroborated),
                "{session}"
            );
        }
    }

    #[test]
    fn a_screen_never_revives_a_dead_card() {
        // No liveness, so no pane, so nothing to read — and a dialog frozen on a pane whose agent
        // has exited must never be read as an agent asking for something.
        let mut world = tracked_dead_session();
        world.rules = dialog_rules();
        world.screens = vec![screen(LIVE_PANE, DIALOG)];
        let derived = world.run().derived;
        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Dead));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::NoLiveProcess)
        );
    }

    #[test]
    fn an_opencode_pane_showing_a_claude_dialog_corroborates_nothing() {
        // No opencode waiting screen has ever been photographed, and one harness's chrome is not
        // evidence about another's (ADR-0013's open captures).
        let id = opencode("ses_01dc78c5");
        let world = World {
            panes: vec![pane_observation(9, Some("ttys009"), Some(PROJ))],
            processes: vec![argv_named_process(555, Some("ttys009"), &id)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                vec![listing(id.clone(), "resumed", PROJ)],
                Vec::new(),
            )],
            rules: dialog_rules(),
            screens: vec![screen(9, DIALOG)],
            ..World::default()
        };

        assert_ne!(
            state_of(&world.run().derived, &id),
            Some(CardState::Waiting)
        );
    }

    // ---- The Card's own fields ----------------------------------------------------------------

    #[test]
    fn an_alias_is_shown_in_place_of_the_native_title() {
        let mut world = live_session();
        world.tracking = TrackingState::from_parts(TrackingStateParts {
            tracked: BTreeSet::from([claude("s1")]),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::from([(claude("s1"), "the parser one".to_owned())]),
            group_order: Vec::new(),
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        });

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).map(|card| card.title.clone()),
            Some("the parser one".to_owned())
        );
    }

    #[test]
    fn a_program_with_no_title_leaves_the_card_title_empty_rather_than_inventing_one() {
        let mut world = live_session();
        world.programs[0].sessions = vec![listing(claude("s1"), "", PROJ)];

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).map(|card| card.title.clone()),
            Some(String::new()),
            "what to render for an empty title is the UI's business, not the core's"
        );
    }

    #[test]
    fn the_folder_falls_back_to_the_newest_hook_event_when_the_catalog_is_silent() {
        let mut world = live_session();
        world.tracking = tracking_of(&[claude("s1")], &[]);
        world.programs[0].sessions.clear();
        world.absorb(hook("s1", "Stop", ago(5_000), 1));

        assert_eq!(
            card_of(&world.run().derived, &claude("s1")).map(|card| card.folder.clone()),
            Some(PathBuf::from(PROJ))
        );
    }

    #[test]
    fn a_card_nothing_this_tick_can_place_keeps_an_empty_folder_rather_than_vanishing() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[claude("gone")], &[]);

        let derived = world.run().derived;

        assert_eq!(
            card_of(&derived, &claude("gone")).map(|card| card.folder.clone()),
            Some(PathBuf::new()),
            "an honest empty is better than an invented path — and better than a lost Card"
        );
        assert!(group_of(&derived, &claude("gone")).is_some());
    }

    #[test]
    fn two_resolutions_that_disagree_about_one_folder_resolve_to_neither() {
        let mut world = live_session();
        world.repos = vec![
            in_repository(PROJ, PROJ, None),
            in_repository(PROJ, "/w/elsewhere", None),
        ];

        assert_eq!(
            group_of(&world.run().derived, &claude("s1")).map(|crypt| crypt.id.clone()),
            Some(CryptId::new(PathBuf::from(PROJ))),
            "a contradictory identity supports no claim, so the folder groups by itself"
        );
    }

    // ---- Properties: no input may produce an impossible state --------------------------------
    //
    // The generated universe is small and collision-heavy on purpose — two programs, two
    // session ids that collide across them, three folders, four pane ids, four pids, two ttys —
    // so that ambiguity, contradiction, and duplication are the common case rather than a rare
    // draw. Timestamps include the future, both window edges, and `any::<i64>()`.

    /// One whole call's worth of input, so a property can permute or replay it as a unit.
    #[derive(Debug, Clone)]
    struct Input {
        snapshot: TickSnapshot,
        events: FoldedEvents,
        tracking: TrackingState,
    }

    impl Input {
        fn run(&self) -> Reconciled {
            reconcile(
                &self.snapshot,
                &self.events,
                self.tracking.clone(),
                &crate::rules::RuleSet::new(Vec::new()),
            )
        }
    }

    fn any_program() -> impl Strategy<Value = HarnessKind> {
        // Reads `HarnessKind::ALL` rather than a hand-written `prop_oneof!` over two literal
        // variants (H2): a third harness is exercised by every property below the moment it is
        // appended to `ALL`, with no second edit here.
        proptest::sample::select(&HarnessKind::ALL[..])
    }

    fn any_session() -> impl Strategy<Value = &'static str> {
        prop_oneof![Just("s1"), Just("s2")]
    }

    fn any_folder() -> impl Strategy<Value = &'static str> {
        prop_oneof![Just(PROJ), Just(WORKTREE), Just(SCRATCH)]
    }

    fn any_card_id() -> impl Strategy<Value = CardId> {
        (any_program(), any_session()).prop_map(|(harness, session)| CardId {
            harness,
            session: SessionId::new(session.to_owned()),
        })
    }

    fn any_crypt_id() -> impl Strategy<Value = CryptId> {
        any_folder().prop_map(|folder| CryptId::new(PathBuf::from(folder)))
    }

    /// Stamps that land on every side of every window, plus outright hostile ones.
    fn any_stamp() -> impl Strategy<Value = Option<Timestamp>> {
        prop_oneof![
            Just(None),
            Just(Some(now())),
            Just(Some(ago(5_000))),
            Just(Some(ago(ATTENTION_VALIDITY_MILLIS + 1))),
            Just(Some(ago(STATE_SIGNAL_VALIDITY_MILLIS + 1))),
            Just(Some(Timestamp::new(NOW + 3_600_000))),
            any::<i64>().prop_map(|at| Some(Timestamp::new(at))),
        ]
    }

    fn any_evidence() -> impl Strategy<Value = Evidence> {
        prop_oneof![
            (1_u32..4).prop_map(|pid| Evidence::Process { pid: Pid::new(pid) }),
            Just(Evidence::Activity(ActivityHint::Working)),
            Just(Evidence::Activity(ActivityHint::NeedsAttention)),
            Just(Evidence::Activity(ActivityHint::AtPrompt)),
            Just(Evidence::Activity(ActivityHint::Unrecognized {
                found: "compacting".to_owned()
            })),
            Just(Evidence::Touched),
            Just(Evidence::RefusalEndedTurn),
            (1_u32..4).prop_map(|pid| Evidence::IdleSince { pid: Pid::new(pid) }),
        ]
    }

    fn any_signal() -> impl Strategy<Value = SessionSignal> {
        (
            any_session(),
            prop_oneof![
                Just(SignalSource::StatusFile),
                Just(SignalSource::Transcript),
                Just(SignalSource::SessionStore),
            ],
            any_stamp(),
            any_evidence(),
        )
            .prop_map(|(session, source, observed_at, evidence)| SessionSignal {
                session: SessionId::new(session.to_owned()),
                source,
                observed_at,
                evidence,
            })
    }

    fn any_reach() -> impl Strategy<Value = HarnessReach> {
        prop_oneof![
            Just(HarnessReach::Read),
            Just(HarnessReach::Absent {
                path: PathBuf::from("/home/u/.claude")
            }),
            Just(HarnessReach::Unreadable {
                path: PathBuf::from("/home/u/.claude"),
                expected: "a readable session directory".to_owned(),
                found: "permission denied".to_owned(),
            }),
        ]
    }

    fn any_program_observation() -> impl Strategy<Value = HarnessObservation> {
        (
            any_program(),
            any_reach(),
            proptest::collection::vec((any_session(), any_folder()), 0..3),
            proptest::collection::vec(any_signal(), 0..4),
        )
            .prop_map(|(harness, reach, sessions, signals)| HarnessObservation {
                harness,
                at: now(),
                reach,
                sessions: sessions
                    .into_iter()
                    .map(|(session, folder)| SessionListing {
                        id: CardId {
                            harness,
                            session: SessionId::new(session.to_owned()),
                        },
                        title: String::new(),
                        title_is_derived: false,
                        folder: PathBuf::from(folder),
                        last_active: None,
                    })
                    .collect(),
                signals,
                skipped: Vec::new(),
                lineage: Vec::new(),
                non_sessions: Vec::new(),
            })
    }

    fn any_pane_observation() -> impl Strategy<Value = PaneObservation> {
        (
            1_u64..4,
            prop_oneof![Just(Some(TTY)), Just(Some(OTHER_TTY)), Just(None)],
            prop_oneof![any_folder().prop_map(Some), Just(None)],
        )
            .prop_map(|(pane, tty, cwd)| pane_observation(pane, tty, cwd))
    }

    /// What one generated process on a tty *is*, for [`any_process_observation`]: an attributed
    /// agent, an ordinary shell attributed to nothing, or a known session forwarder attributed to
    /// nothing but flagged `forwards_sessions` — Rule L2's other carve-out.
    #[derive(Debug, Clone, Copy)]
    enum Occupant {
        Agent(HarnessKind),
        Shell,
        Forwarder,
    }

    /// A process on one of the two ttys: an agent attributed to either harness, a leftover shell
    /// attributed to neither, or a known session forwarder — the arms that make both of Rule L2's
    /// carve-outs (unreadable attribution, and now the nested-multiplexer forwarder waiver)
    /// reachable by the properties rather than only by the unit tests.
    fn any_process_observation() -> impl Strategy<Value = ProcessObservation> {
        (
            1_u32..4,
            prop_oneof![Just(TTY), Just(OTHER_TTY)],
            prop_oneof![
                Just(Occupant::Agent(HarnessKind::ClaudeCode)),
                Just(Occupant::Agent(HarnessKind::Opencode)),
                Just(Occupant::Shell),
                Just(Occupant::Forwarder),
            ],
        )
            .prop_map(|(pid, tty, occupant)| match occupant {
                Occupant::Agent(harness) => agent_process(pid, tty, harness),
                Occupant::Shell => shell_process(pid, tty),
                Occupant::Forwarder => forwarder_process(pid, tty),
            })
    }

    fn any_outcome() -> impl Strategy<Value = RepoOutcome> {
        prop_oneof![
            Just(RepoOutcome::PlainFolder),
            Just(RepoOutcome::FolderGone),
            Just(RepoOutcome::WorktreeLinkBroken {
                gitdir: PathBuf::from("/w/proj/.git/worktrees/proj-fix")
            }),
            Just(RepoOutcome::Unresolved {
                expected: "a runnable git binary".to_owned(),
                found: "no such file or directory".to_owned(),
            }),
            (
                any_folder(),
                prop_oneof![
                    Just(None),
                    Just(Some(WorktreeBadge::from_untrusted("proj-fix", "fix"))),
                ],
            )
                .prop_map(|(root, worktree)| {
                    // Compiler-forced by `toplevel` (R-tests Form 1): the main working tree's
                    // toplevel is its own root; a generated worktree's toplevel is a distinct
                    // synthetic path, so the two are never accidentally equal here either.
                    let toplevel = worktree.is_some().then(|| PathBuf::from("/w/proj-fix"));
                    RepoOutcome::Repository {
                        toplevel: toplevel.unwrap_or_else(|| PathBuf::from(&root)),
                        root: PathBuf::from(root),
                        worktree,
                    }
                }),
        ]
    }

    /// At most one resolution per folder — the shell probes a folder once. Contradictory
    /// duplicates are specified by their own unit test, not generated here.
    fn any_repos() -> impl Strategy<Value = Vec<RepoResolution>> {
        proptest::collection::btree_map(any_folder(), any_outcome(), 0..4).prop_map(|by_folder| {
            by_folder
                .into_iter()
                .map(|(folder, outcome)| RepoResolution {
                    folder: PathBuf::from(folder),
                    outcome,
                })
                .collect()
        })
    }

    fn any_hook_event() -> impl Strategy<Value = HookEvent> {
        (
            prop_oneof![
                any_program().prop_map(HookHarness::Known),
                Just(HookHarness::Unrecognized {
                    raw: "claude-next".to_owned()
                }),
            ],
            any_session(),
            prop_oneof![
                Just("SessionStart"),
                Just("UserPromptSubmit"),
                Just("Notification"),
                Just("Stop"),
                Just("SessionEnd"),
                Just("permission.asked"),
                Just("session.idle"),
                Just("PostToolUse"),
                Just("PermissionRequest"),
                Just("PreCompact"),
            ],
            any_folder(),
            prop_oneof![Just(None), (1_u64..4).prop_map(Some)],
            (any_stamp(), 0_u64..4),
        )
            .prop_map(
                |(harness, session, kind, cwd, pane, (at, position))| HookEvent {
                    note: None,
                    tool: None,
                    harness,
                    session: SessionId::new(session.to_owned()),
                    kind: HookEventKind::from_wire(kind),
                    cwd: PathBuf::from(cwd),
                    pane: pane.map(PaneId::new),
                    at: at.unwrap_or_else(|| ago(1_000)),
                    position: DeliveryIndex::new(position),
                    aborted: false,
                    level: None,
                },
            )
    }

    fn any_events() -> impl Strategy<Value = FoldedEvents> {
        proptest::collection::vec(any_hook_event(), 0..6).prop_map(|events| {
            let mut folded = FoldedEvents::new();
            folded.absorb_all(events);
            folded
        })
    }

    fn any_tracking() -> impl Strategy<Value = TrackingState> {
        (
            proptest::collection::btree_set(any_card_id(), 0..3),
            proptest::collection::btree_set(any_card_id(), 0..2),
            proptest::collection::btree_map(any_card_id(), Just("alias".to_owned()), 0..2),
            proptest::collection::vec(any_crypt_id(), 0..3),
            proptest::collection::btree_set(any_crypt_id(), 0..2),
            proptest::collection::btree_map(
                any_crypt_id(),
                proptest::collection::vec(any_card_id(), 0..3),
                0..2,
            ),
        )
            .prop_map(
                |(tracked, buried, aliases, group_order, collapsed, card_order)| {
                    TrackingState::from_parts(TrackingStateParts {
                        // A genuine mix of the two burial provenances, and a real subset of
                        // `buried`: intersecting two independently generated Card sets leaves
                        // some burials marked as the first-start pass's and some as the user's,
                        // which is what makes the properties below distinguish them.
                        adopted: buried.intersection(&tracked).cloned().collect(),
                        tracked,
                        buried,
                        aliases,
                        group_order,
                        collapsed,
                        card_order,
                        lineage_expanded: std::collections::BTreeSet::new(),
                        seen: std::collections::BTreeMap::new(),
                        crypts_added: std::collections::BTreeSet::new(),
                        crypts_hidden: std::collections::BTreeSet::new(),
                        folded_chambers: std::collections::BTreeSet::new(),
                    })
                },
            )
    }

    /// A port that answered, or one that could not be read — both are ordinary ticks.
    fn any_port_reach() -> impl Strategy<Value = PortReach> {
        prop_oneof![
            3 => Just(PortReach::Read),
            1 => Just(unreadable("a listing of every pane", "timed out after 2000ms")),
        ]
    }

    fn any_input() -> impl Strategy<Value = Input> {
        (
            proptest::collection::vec(any_pane_observation(), 0..4),
            proptest::collection::vec(any_process_observation(), 0..4),
            proptest::collection::vec(any_program_observation(), 0..3),
            any_repos(),
            any_events(),
            any_tracking(),
            (any_port_reach(), any_port_reach()),
        )
            .prop_map(
                |(panes, processes, programs, repos, events, tracking, reaches)| Input {
                    snapshot: TickSnapshot {
                        tick: TickId::new(TICK),
                        now: now(),
                        tty_processes_reach: folded_tty_reach(&reaches.1, &panes),
                        panes,
                        panes_reach: reaches.0,
                        processes,
                        processes_reach: reaches.1,
                        ttyless_processes_reach: crate::tick_schedule::SampleReach::Fresh,
                        programs,
                        repos,
                        // Shell state, exercised by its own focused tests rather than by the
                        // property run: a receipt can only ever soften a `Dead` into `Unknown`,
                        // which is inside every invariant this run pins rather than a new one.
                        spawns: Vec::new(),
                        // The `~` Crypt title is exercised by its own focused test; no property
                        // run needs `home` to vary.
                        home: None,
                        lineage: crate::lineage::LineageResolution::default(),
                        // Rule Sc is exercised by its own focused tests. A screen can only ever
                        // turn an `Unknown` into `Waiting`, which every invariant this run pins is
                        // already indifferent to; varying it here would only re-run the same
                        // property against a rarer input.
                        screens: Vec::new(),
                        attended: Vec::new(),
                        delivery_watermark: None,
                        focus: crate::ports::FocusReading::NoClients,
                        plain_folders: std::collections::BTreeMap::new(),
                        crypts: Vec::new(),
                    },
                    events,
                    tracking,
                },
            )
    }

    /// The same items with some of them delivered twice — what at-least-once gathering and a
    /// re-read cursor actually produce.
    fn duplicated<T: Clone + std::fmt::Debug>(
        items: &[T],
        picks: &[proptest::sample::Index],
    ) -> Vec<T> {
        let mut variant = items.to_vec();
        for pick in picks {
            if !items.is_empty() {
                variant.push(pick.get(items).clone());
            }
        }
        variant
    }

    /// One input and a variant of it: every observation vector shuffled, some entries repeated.
    /// The events are not permuted here — `FoldedEvents` already owns that property.
    fn input_and_a_permuted_duplicated_variant() -> impl Strategy<Value = (Input, TickSnapshot)> {
        (
            any_input(),
            proptest::collection::vec(any::<proptest::sample::Index>(), 0..4),
        )
            .prop_flat_map(|(input, picks)| {
                let snapshot = input.snapshot.clone();
                (
                    Just(input),
                    Just(duplicated(&snapshot.panes, &picks)).prop_shuffle(),
                    Just(duplicated(&snapshot.processes, &picks)).prop_shuffle(),
                    Just(duplicated(&snapshot.programs, &picks)).prop_shuffle(),
                    Just(duplicated(&snapshot.repos, &picks)).prop_shuffle(),
                )
                    .prop_map(|(input, panes, processes, programs, repos)| {
                        let variant = TickSnapshot {
                            panes,
                            processes,
                            programs,
                            repos,
                            ..input.snapshot.clone()
                        };
                        (input, variant)
                    })
            })
    }

    /// Tracking data may only move in the directions `reconcile` is allowed to move it.
    fn check_tracking(input: &Input, outcome: &Reconciled) -> Result<(), TestCaseError> {
        let (before, after) = (&input.tracking, &outcome.tracking);

        prop_assert_eq!(
            outcome.changed,
            before != after,
            "`changed` is exactly \"the user's data moved\" — the whole save condition"
        );
        // ADR-0008, deliberately narrowing this pin: on a store that has never recorded a
        // choice (`before.is_untouched()`, which also means `before.buried()` is empty) and a
        // tick that could actually see both panes and processes, first start may write the
        // whole Catalog's non-live half into `buried` in one pass. Every other tick — including
        // every subsequent one, once that pass has run — still only ever grows `buried` through
        // Bury (or an explicit Raise clearing a membership, which never touches `buried` for
        // anyone else).
        if before.is_untouched()
            && input.snapshot.panes_reach.is_read()
            && input.snapshot.processes_reach.is_read()
        {
            for card in before.buried() {
                prop_assert!(after.buried().contains(&card));
            }
        } else {
            // Only Bury buries — `reconcile` never adds one outside the first-start pass above.
            for card in after.buried() {
                prop_assert!(
                    before.buried().contains(&card),
                    "reconcile invented a burial nobody asked for"
                );
            }
            // And only Raise *un*buries, with one exception this wave adds and bounds
            // (`ADR-0011`): a burial the first-start adoption pass made, for a Session this tick
            // found alive, is lifted — because nobody chose it. A burial the **user** made is
            // never lifted by anything here, whatever the world does.
            for card in before.buried() {
                if before.adopted().contains(&card) {
                    prop_assert!(
                        after.buried().contains(&card) || after.tracked().contains(&card),
                        "an adoption burial is either kept or Raised, never merely dropped"
                    );
                } else {
                    prop_assert!(
                        after.buried().contains(&card),
                        "a Session the user buried stays buried: only an explicit Raise lifts it"
                    );
                }
            }
        }
        // Provenance describes a burial, so it can never outlive one.
        for card in after.adopted() {
            prop_assert!(
                after.buried().contains(&card),
                "`adopted` is a subset of `buried`, in every tick and every world — structurally \
                 now (M1): `Standing::AdoptedBurial` only exists as the value a `buried()`-worthy \
                 entry can hold, never a phantom third set"
            );
        }
        prop_assert_eq!(
            before.aliases(),
            after.aliases(),
            "an alias is never forgotten"
        );
        prop_assert_eq!(before.collapsed(), after.collapsed());
        for card in before.tracked() {
            prop_assert!(
                after.tracked().contains(&card) || after.buried().contains(&card),
                "reconcile never un-tracks, except to resolve a Card recorded as both"
            );
        }
        for card in after.tracked() {
            prop_assert!(
                !after.buried().contains(&card),
                "tracked and buried at once used to be the one contradiction reconcile repaired \
                 by hand every tick; with one `Standing` per id (M1) it is now a fact this \
                 assertion can never see fail, kept exactly as it stood rather than weakened"
            );
        }
        prop_assert!(
            after.group_order().starts_with(before.group_order()),
            "Group order is append-only: a remembered position is never re-shuffled"
        );
        for (group, order) in before.card_order() {
            let after_order = after.card_order().get(group);
            prop_assert!(
                after_order.is_some_and(|cards| cards.starts_with(order)),
                "a Group's card order is append-only too"
            );
        }
        Ok(())
    }

    /// What is rendered, and that every part of it refers to the same tick's reality.
    fn check_membership(outcome: &Reconciled) -> Result<(), TestCaseError> {
        let derived = &outcome.derived;
        let mut seen = BTreeSet::new();
        for card in &derived.cards {
            prop_assert!(seen.insert(card.id.clone()), "Cards are 1:1 with Sessions");
            prop_assert!(
                !outcome.tracking.buried().contains(&card.id),
                "a buried Card is never rendered"
            );
            prop_assert!(
                outcome.tracking.tracked().contains(&card.id),
                "everything rendered is tracked"
            );
            let homes = derived
                .crypts
                .iter()
                .filter(|crypt| crypt.cards.contains(&card.id))
                .count();
            prop_assert_eq!(homes, 1, "every Card is in exactly one Group");
        }

        let mut group_ids = BTreeSet::new();
        for crypt in &derived.crypts {
            prop_assert!(group_ids.insert(crypt.id.clone()), "one section per folder");
            prop_assert!(!crypt.cards.is_empty(), "an empty Group is not rendered");
            for id in &crypt.cards {
                prop_assert!(derived.cards.iter().any(|card| &card.id == id));
            }
        }

        let flat: Vec<&CardId> = derived.cards.iter().map(|card| &card.id).collect();
        let by_crypt: Vec<&CardId> = derived
            .crypts
            .iter()
            .flat_map(|crypt| crypt.cards.iter())
            .collect();
        prop_assert_eq!(flat, by_crypt, "the flat list is the render order");
        Ok(())
    }

    /// No state and no action target may exceed its evidence.
    /// Every pid this tick's process table confirms for *this* Session, with the source that
    /// named it and whether that naming was fresh enough to act on.
    ///
    /// Written from the contract rather than borrowed from the implementation, which is the point:
    /// the property fails if the two ever drift apart.
    fn own_pid_links(snapshot: &TickSnapshot, id: &CardId) -> Vec<(SignalSource, TtyName, bool)> {
        let mut links = Vec::new();
        for obs in &snapshot.programs {
            if obs.harness != id.harness {
                continue;
            }
            for signal in &obs.signals {
                let Evidence::Process { pid } = signal.evidence else {
                    continue;
                };
                if signal.session != id.session {
                    continue;
                }
                let fresh = signal
                    .observed_at
                    .is_some_and(|at| is_fresh(snapshot.now, at, PANE_LINK_VALIDITY_MILLIS));
                for process in &snapshot.processes {
                    if process.pid == pid
                        && let Some(tty) = process.tty.clone()
                    {
                        links.push((signal.source, tty, fresh));
                    }
                }
            }
        }
        links
    }

    /// This Session's own hook-claimed pane: named by its newest event, present this tick, with a
    /// matching `cwd` — plus whether that event is fresh enough to act on.
    fn own_hook_pane(
        snapshot: &TickSnapshot,
        events: &FoldedEvents,
        id: &CardId,
    ) -> Option<(PaneId, bool)> {
        let folded = events.session(id)?;
        let pane = folded.pane()?;
        let observed = snapshot
            .panes
            .iter()
            .find(|observation| observation.pane == pane)?;
        (observed.cwd.as_deref() == Some(folded.cwd())).then(|| {
            (
                pane,
                is_fresh(
                    snapshot.now,
                    folded.last_seen_at(),
                    PANE_LINK_VALIDITY_MILLIS,
                ),
            )
        })
    }

    /// Rule V's stale-link revalidation, re-derived from the contract: whether this tick's own
    /// evidence re-earns an expired C-hook claim on `pane` for this Session.
    ///
    /// Legs 1, 2, 3 and the `Ended` half of leg 4, each read straight off the module text. Leg 4's
    /// other half — a C-tty candidate that disagrees still mints nothing — is deliberately *not*
    /// mirrored here: re-deriving C-tty's ambiguity rules would make this oracle a transcription of
    /// the implementation rather than a reading of the contract, and it would turn every world
    /// where C-tty is ambiguous into a false alarm. That half is pinned by
    /// `a_fresh_pid_link_pointing_elsewhere_defeats_an_expired_hook_claim`.
    ///
    /// Liveness is untouched by all of this ([`has_own_liveness`] is unchanged): re-earning a
    /// *target* is not evidence that a Session is alive, and Rule L never asked about freshness.
    fn own_hook_pane_is_revalidated(
        snapshot: &TickSnapshot,
        events: &FoldedEvents,
        id: &CardId,
        pane: PaneId,
    ) -> bool {
        // Leg 1: the pane is here, and the mux answered in full.
        if !snapshot.panes_reach.is_read()
            || !snapshot
                .panes
                .iter()
                .any(|observation| observation.pane == pane)
        {
            return false;
        }
        // Leg 2: a process of this Session's own harness on that pane's tty, in a table that was
        // read in full. No forwarder waiver, no unreadable waiver — both of Rule L2's carve-outs
        // are absent here on purpose.
        if !snapshot.processes_reach.is_read() {
            return false;
        }
        // The pane's tty, read from the same contradiction-resolved canonical facts the
        // implementation reads (`pane_facts_index`, and the module's Determinism section: "a
        // contradictory identity supports no claim") — not raw `snapshot.panes`, whose two
        // observations of one pane may simply disagree and name no tty at all. Folded in with it,
        // leg 2's own ambiguity guard: that tty must belong to exactly this one pane this tick,
        // the same `single(matching)` rule C-tty applies to a pid's tty (module headline:
        // "ambiguous tty ⇒ `None`") — a second pane sharing it is a doubt, and doubt re-earns
        // nothing.
        let canonical_panes = pane_facts_index(&snapshot.panes);
        let Some(tty) = canonical_panes
            .get(&pane)
            .and_then(Option::as_ref)
            .and_then(|facts| facts.tty.as_ref())
        else {
            return false;
        };
        let sole_claimant = canonical_panes
            .iter()
            .filter(|(_, facts)| facts.as_ref().and_then(|f| f.tty.as_ref()) == Some(tty))
            .count()
            == 1;
        if !sole_claimant {
            return false;
        }
        let attributed = snapshot.processes.iter().any(|process| {
            process.tty.as_ref() == Some(tty) && process.harness == Some(id.harness)
        });
        if !attributed {
            return false;
        }
        let Some(own) = events.session(id) else {
            return false;
        };
        // Leg 4, the `Ended` half, transcribed from the implementation (`ended_and_unsuperseded`):
        // the module text says "hooks we can read saying the agent left that pane are a fresher
        // statement than the claim being revalidated" (Rule V, "Stale-link revalidation", leg 4).
        let ended = own.last_transition().is_some_and(|transition| {
            matches!(transition.kind, TransitionKind::Ended)
                && own.last_position() == transition.position
                && is_fresh(snapshot.now, transition.at, STATE_SIGNAL_VALIDITY_MILLIS)
        });
        if ended {
            return false;
        }
        // Leg 3, transcribed from the implementation: the module text says "Freshest wins ... and
        // a tie is a doubt, which mints nothing" (Rule V, "Stale-link revalidation", leg 3) — hence
        // `>=`, not `>`.
        !events.sessions().any(|(other, folded)| {
            other != id
                && folded.pane() == Some(pane)
                && folded.last_seen_at() >= own.last_seen_at()
        })
    }

    /// Whether liveness evidence exists that names *this* Session — Rule L, re-derived from the
    /// contract. A global "some process exists somewhere" would let a Card borrow another's, and
    /// a process on the pane's tty that belongs to nobody this Session's harness owns is not this
    /// Session's either (Rule L2's attribution test) — unless the process table was unreadable, or
    /// a known session forwarder sits on that tty (the nested-multiplexer carve-out), in which
    /// case bare occupancy still counts. And whoever the occupant is, it is not this Session's when
    /// another Session claims that pane later than this one does (Rule L2's lapse).
    fn has_own_liveness(snapshot: &TickSnapshot, events: &FoldedEvents, id: &CardId) -> bool {
        if !own_pid_links(snapshot, id).is_empty() {
            return true;
        }
        own_hook_pane(snapshot, events, id).is_some_and(|(pane, _)| {
            // Rule L2's lapse, transcribed from the module text: occupancy evidence lapses when
            // "another Session's hook fold names the same pane with a strictly newer stamp" —
            // hence `>`, not the `>=` its stricter sibling in leg 3 uses.
            let outclaimed = events.session(id).is_some_and(|own| {
                events.sessions().any(|(other, folded)| {
                    other != id
                        && folded.pane() == Some(pane)
                        && folded.last_seen_at() > own.last_seen_at()
                })
            });
            if outclaimed {
                return false;
            }
            snapshot
                .panes
                .iter()
                .filter(|observation| observation.pane == pane)
                .any(|observation| {
                    observation.tty.as_ref().is_some_and(|tty| {
                        let on_tty: Vec<&ProcessObservation> = snapshot
                            .processes
                            .iter()
                            .filter(|process| process.tty.as_ref() == Some(tty))
                            .collect();
                        !on_tty.is_empty()
                            && (on_tty
                                .iter()
                                .any(|process| process.harness == Some(id.harness))
                                || !snapshot.processes_reach.is_read()
                                || on_tty.iter().any(|process| process.forwards_sessions))
                    })
                })
        })
    }

    /// How many distinct sources placed this Session in the world this tick, counting the hook
    /// fold, each `SignalSource` with a fresh stamp, and the process table when liveness holds.
    fn distinct_evidence_sources(
        snapshot: &TickSnapshot,
        events: &FoldedEvents,
        id: &CardId,
    ) -> usize {
        let mut sources: BTreeSet<Option<SignalSource>> = BTreeSet::new();
        // The hook fold counts on either stamp: a later event with a skewed clock moves
        // `last_seen_at` without making the transition we can still read any less real.
        if events.session(id).is_some_and(|folded| {
            is_fresh(
                snapshot.now,
                folded.last_seen_at(),
                STATE_SIGNAL_VALIDITY_MILLIS,
            ) || folded.last_transition().is_some_and(|transition| {
                is_fresh(snapshot.now, transition.at, STATE_SIGNAL_VALIDITY_MILLIS)
            })
        }) {
            sources.insert(None);
        }
        for obs in &snapshot.programs {
            if obs.harness != id.harness {
                continue;
            }
            for signal in &obs.signals {
                if signal.session == id.session
                    && signal
                        .observed_at
                        .is_some_and(|at| is_fresh(snapshot.now, at, STATE_SIGNAL_VALIDITY_MILLIS))
                {
                    sources.insert(Some(signal.source));
                }
            }
        }
        sources.len() + usize::from(has_own_liveness(snapshot, events, id))
    }

    /// No state and no action target may exceed the evidence that names **this** Session.
    fn check_evidence(
        snapshot: &TickSnapshot,
        events: &FoldedEvents,
        derived: &Derived,
    ) -> Result<(), TestCaseError> {
        prop_assert_eq!(derived.tick, snapshot.tick);
        let mut claimed_panes: BTreeSet<PaneId> = BTreeSet::new();
        for card in &derived.cards {
            if let Some(pane) = &card.pane {
                prop_assert_eq!(
                    pane.tick(),
                    snapshot.tick,
                    "a target is this tick's or none"
                );
                prop_assert!(
                    snapshot
                        .panes
                        .iter()
                        .any(|observed| observed.pane == pane.pane()),
                    "minted from this snapshot's panes and from nothing else"
                );
                prop_assert_ne!(
                    card.state,
                    CardState::Dead,
                    "there is nothing to focus on a Dead Card"
                );
                prop_assert!(
                    claimed_panes.insert(pane.pane()),
                    "one pane, one claimant: two Cards may never hold the same target"
                );

                // Rule V: the pane traces to a link naming this Session, and that link is either
                // fresh or agreed on by the other tie.
                let hook = own_hook_pane(snapshot, events, &card.id);
                let tty_of = |pane_id: PaneId| {
                    snapshot
                        .panes
                        .iter()
                        .find(|observation| observation.pane == pane_id)
                        .and_then(|observation| observation.tty.clone())
                };
                let links = own_pid_links(snapshot, &card.id);
                let by_tty = |fresh_only: bool| {
                    links.iter().any(|(_, tty, fresh)| {
                        (*fresh || !fresh_only) && Some(tty.clone()) == tty_of(pane.pane())
                    })
                };
                let hook_names_it = hook.is_some_and(|(named, _)| named == pane.pane());
                let hook_fresh = hook.is_some_and(|(named, fresh)| named == pane.pane() && fresh);
                // Rule V's stale-link revalidation is the fourth and last way a target may exist:
                // an expired hook claim that this tick's own mux and process table re-earned.
                let hook_revalidated = hook_names_it
                    && own_hook_pane_is_revalidated(snapshot, events, &card.id, pane.pane());
                prop_assert!(
                    by_tty(true)
                        || hook_fresh
                        || (by_tty(false) && hook_names_it)
                        || hook_revalidated,
                    "a stale link alone must never mint a target"
                );
            }

            // Exhaustive, no `_` arm: a new state must decide what evidence it owes.
            match card.state {
                CardState::Busy | CardState::Waiting | CardState::Idle | CardState::Done => {
                    prop_assert!(
                        has_own_liveness(snapshot, events, &card.id),
                        "a state needs live-process evidence that names this Session"
                    );
                    if card.state == CardState::Waiting {
                        prop_assert!(
                            distinct_evidence_sources(snapshot, events, &card.id) >= 2,
                            "Waiting summons a human: one source may never do it alone"
                        );
                    }
                }
                CardState::Dead | CardState::Unknown => {}
            }
            // Rule Tr mints `RequestRefused` beside `Idle` alone — never Waiting, Busy or Done —
            // and only for a Claude Code Card (`ADR-0040`).
            if card.reason == StateReason::RequestRefused {
                prop_assert_eq!(
                    card.state,
                    CardState::Idle,
                    "a refusal reads Idle, never Done"
                );
                prop_assert_eq!(card.id.harness, HarnessKind::ClaudeCode);
            }
        }
        Ok(())
    }

    /// A Card sits under the Crypt its own folder resolves to, and wears exactly the badge the
    /// probe reported for that folder — never a badge without the matching Crypt.
    fn check_crypts(snapshot: &TickSnapshot, derived: &Derived) -> Result<(), TestCaseError> {
        for card in &derived.cards {
            let Some(crypt) = derived
                .crypts
                .iter()
                .find(|crypt| crypt.cards.contains(&card.id))
            else {
                return Err(TestCaseError::fail("every Card is in a Group"));
            };
            let resolution = snapshot
                .repos
                .iter()
                .find(|resolution| resolution.folder == card.folder);
            // A repository files the Card under its root; every other outcome under the folder
            // itself, because no root is invented for a folder git could not place.
            let root = match resolution.map(|resolution| &resolution.outcome) {
                Some(RepoOutcome::Repository { root, .. }) => root.as_path(),
                Some(
                    RepoOutcome::PlainFolder
                    | RepoOutcome::FolderGone
                    | RepoOutcome::WorktreeLinkBroken { .. }
                    | RepoOutcome::Unresolved { .. },
                )
                | None => card.folder.as_path(),
            };

            prop_assert_eq!(
                crypt.id.as_path(),
                root,
                "filed under its repository root, or under its own folder"
            );
            prop_assert_eq!(
                card.worktree.as_ref(),
                resolution.and_then(RepoResolution::badge),
                "the badge is the probe's answer, never an inference"
            );
        }
        Ok(())
    }

    // ---- Properties: Rule V's stale-link revalidation, leg by leg ----------------------------
    //
    // The universe above is deliberately collision-heavy but *broad*, and it reaches a re-earned
    // pane claim about once in a thousand cases — too rarely to be the only guard on a rule about
    // where a keystroke lands. This second, narrow universe is the user's own scenario with each
    // leg varied independently, and it asserts the rule in both directions: minted exactly when
    // every leg holds, and no pane at all otherwise.

    /// What sits on the claimed pane's tty, stated *relative to the Card's own harness* — which is
    /// the only thing leg 2 asks about, and what keeps the interesting arms (this harness's agent,
    /// and a bare forwarder) dense enough in the generated universe to be worth generating.
    #[derive(Debug, Clone, Copy)]
    enum TtyOccupant {
        OwnAgent,
        OtherAgent,
        Shell,
        Forwarder,
    }

    /// A "different harness" for this one — the test helper's answer to "which other harness".
    /// Exhaustive so a fourth harness forces a decision here; for three harnesses the answer
    /// is fixed: an arbitrary pick the two-harness shape of the existing tests assumes.
    const fn other_program(harness: HarnessKind) -> HarnessKind {
        match harness {
            HarnessKind::ClaudeCode | HarnessKind::Omp => HarnessKind::Opencode,
            HarnessKind::Opencode => HarnessKind::ClaudeCode,
        }
    }

    /// What this tick's mux says about the pane the expired claim names.
    #[derive(Debug, Clone, Copy)]
    enum ClaimedPane {
        /// Not in this tick's observations at all — closed, or a `WezTerm` that restarted.
        Gone,
        /// Present, but no longer in the folder the claim named: C-hook's own corroboration, which
        /// this rule leaves exactly as strict as it was.
        Moved,
        /// Present, in the folder the claim named.
        Held,
    }

    /// Whether each port answered in full this tick — legs 1 and 2 both gate on it, so it is one
    /// fact of the scenario rather than two independent ones.
    #[derive(Debug, Clone, Copy)]
    struct PortsRead {
        panes: bool,
        processes: bool,
    }

    /// One variation of the user's scenario: an expired hook claim on a pane, plus every fact the
    /// four legs read — what this tick's mux says about that pane, what occupies its tty, whether
    /// each port answered in full, whether another Session claims the same pane and how recently,
    /// whether a second pane shares the claimed pane's tty, and whether this Session's own hooks
    /// said it ended.
    #[derive(Debug, Clone)]
    struct StaleClaim {
        harness: HarnessKind,
        pane: ClaimedPane,
        occupant: Option<TtyOccupant>,
        ports_read: PortsRead,
        /// Another Session's claim on the same pane: its harness, and how long ago it was stamped.
        rival: Option<(HarnessKind, i64)>,
        /// A second pane observed on the claimed pane's own tty — leg 2's ambiguity guard.
        shared_tty: bool,
        ended: bool,
    }

    impl StaleClaim {
        fn card(&self) -> CardId {
            CardId {
                harness: self.harness,
                session: SessionId::new("s1".to_owned()),
            }
        }

        fn world(&self) -> World {
            let mut world = World {
                panes: match self.pane {
                    ClaimedPane::Gone => Vec::new(),
                    ClaimedPane::Moved => {
                        vec![pane_observation(LIVE_PANE, Some(TTY), Some(SCRATCH))]
                    }
                    ClaimedPane::Held => {
                        let mut panes = vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))];
                        if self.shared_tty {
                            // A second pane on the same tty — leg 2's ambiguity guard should
                            // refuse whatever else lines up, exactly as C-tty already does.
                            panes.push(pane_observation(LIVE_PANE + 1, Some(TTY), Some(SCRATCH)));
                        }
                        panes
                    }
                },
                panes_reach: if self.ports_read.panes {
                    readable()
                } else {
                    unreadable("a listing of every pane", "timed out after 2000ms")
                },
                processes: match self.occupant {
                    None => Vec::new(),
                    Some(TtyOccupant::OwnAgent) => {
                        vec![agent_process(LIVE_PID, TTY, self.harness)]
                    }
                    Some(TtyOccupant::OtherAgent) => {
                        vec![agent_process(LIVE_PID, TTY, other_program(self.harness))]
                    }
                    Some(TtyOccupant::Shell) => vec![shell_process(LIVE_PID, TTY)],
                    Some(TtyOccupant::Forwarder) => vec![forwarder_process(LIVE_PID, TTY)],
                },
                processes_reach: if self.ports_read.processes {
                    readable()
                } else {
                    unreadable("the processes on ttys004", "ps: illegal option")
                },
                // No signals at all: the shape of a store that never names a pid, which is what
                // leaves the hook claim as the only channel there is.
                programs: vec![program_observation(
                    self.harness,
                    HarnessReach::Read,
                    vec![listing(self.card(), "wire the adapter", PROJ)],
                    Vec::new(),
                )],
                repos: vec![in_repository(PROJ, PROJ, None)],
                tracking: tracking_of(&[self.card()], &[]),
                ..World::default()
            };
            let kind = if self.ended {
                "SessionEnd"
            } else {
                "session.idle"
            };
            world.absorb(hook_of(
                self.harness,
                "s1",
                kind,
                ago(STALE_CLAIM_MILLIS),
                1,
            ));
            if let Some((harness, age)) = self.rival {
                world.absorb(hook_of(harness, "s2", "session.idle", ago(age), 2));
            }
            world
        }

        /// The four legs, read off the module text rather than off the implementation.
        fn expected_pane(&self) -> Option<PaneId> {
            // C-hook itself, unchanged: the pane is here and still in the claimed folder.
            let claimed = matches!(self.pane, ClaimedPane::Held);
            // Leg 2: a process of *this* Session's own harness on that tty, and that tty claimed
            // by exactly this one pane. No waiver for a forwarder, none for a table we could not
            // read in full, none for a tty a second pane also claims.
            let attributed = matches!(self.occupant, Some(TtyOccupant::OwnAgent));
            // Leg 3: any other claim on that pane stamped at or after ours refuses this one.
            let outclaimed = self.rival.is_some_and(|(_, age)| age <= STALE_CLAIM_MILLIS);
            let legs = claimed
                && self.ports_read.panes
                && self.ports_read.processes
                && attributed
                && !self.shared_tty
                && !self.ended
                && !outclaimed;
            legs.then(|| PaneId::new(LIVE_PANE))
        }

        /// Rule L2 over the same universe, read off the module text: this scenario's store names
        /// no pid, so occupancy is the Card's *only* liveness and the lapse decides it outright.
        ///
        /// A separate reading from [`Self::expected_pane`] on purpose — the two rules share their
        /// inputs and differ in almost every answer (L2's two waivers, its indifference to a tty a
        /// second pane shares, and its strictly-newer tie-break), so folding them into one
        /// expression would hide exactly the differences this universe exists to pin.
        fn expected_state(&self) -> CardState {
            // L2's attribution half, with both waivers: a table we could not read in full makes
            // any occupant count, and a known forwarder does the same however completely we read.
            let attributed = match self.occupant {
                None => false,
                Some(TtyOccupant::OwnAgent | TtyOccupant::Forwarder) => true,
                Some(TtyOccupant::OtherAgent | TtyOccupant::Shell) => !self.ports_read.processes,
            };
            // L2's lapse: *strictly* newer, so a rival stamped exactly with ours leaves both
            // alive — the half-step away from leg 3's `>=` above.
            let outclaimed = self.rival.is_some_and(|(_, age)| age < STALE_CLAIM_MILLIS);
            let alive =
                matches!(self.pane, ClaimedPane::Held) && attributed && !self.ended && !outclaimed;
            if alive {
                // The one claim in this world: `session.idle` inside its window. `ended` worlds
                // never reach here, and `SessionEnd` would bear no state anyway.
                CardState::Idle
            } else if self.ports_read.panes && self.ports_read.processes {
                CardState::Dead
            } else {
                // Rule D's last word: an absence we could not see is not evidence of death.
                CardState::Unknown
            }
        }
    }

    /// A fact that has to be *true* for anything to be re-earned, weighted so that the mint and
    /// each single-leg refusal are both common draws rather than a lottery — with only the
    /// occupant varying, an unweighted world spends most of its cases failing three legs at once
    /// and pins nothing in particular.
    fn usually_true() -> impl Strategy<Value = bool> {
        prop_oneof![3 => Just(true), 1 => Just(false)]
    }

    fn any_stale_claim() -> impl Strategy<Value = StaleClaim> {
        (
            any_program(),
            prop_oneof![
                1 => Just(ClaimedPane::Gone),
                1 => Just(ClaimedPane::Moved),
                3 => Just(ClaimedPane::Held),
            ],
            prop_oneof![
                Just(None),
                Just(Some(TtyOccupant::OwnAgent)),
                Just(Some(TtyOccupant::OtherAgent)),
                Just(Some(TtyOccupant::Shell)),
                Just(Some(TtyOccupant::Forwarder)),
            ],
            (usually_true(), usually_true())
                .prop_map(|(panes, processes)| PortsRead { panes, processes }),
            prop_oneof![
                3 => Just(None),
                1 => (
                    any_program(),
                    prop_oneof![
                        Just(STALE_CLAIM_MILLIS * 2),
                        Just(STALE_CLAIM_MILLIS),
                        Just(STALE_CLAIM_MILLIS / 2),
                    ],
                )
                    .prop_map(Some),
            ],
            prop_oneof![3 => Just(false), 1 => Just(true)],
            // Rare on purpose: the interesting arm is the ambiguity itself, and a world that
            // spends most of its draws on an unrelated leg failure pins nothing about this one.
            prop_oneof![4 => Just(false), 1 => Just(true)],
        )
            .prop_map(
                |(harness, pane, occupant, ports_read, rival, ended, shared_tty)| StaleClaim {
                    harness,
                    pane,
                    occupant,
                    ports_read,
                    rival,
                    shared_tty,
                    ended,
                },
            )
    }

    proptest! {
        /// An expired hook claim mints a target exactly when this tick's own evidence re-earns it
        /// — never on the claim's own word, and never on bare occupancy.
        #[test]
        fn an_expired_claim_is_re_earned_exactly_when_every_leg_holds(claim in any_stale_claim()) {
            let derived = claim.world().run().derived;

            prop_assert_eq!(
                pane_of(&derived, &claim.card()),
                claim.expected_pane(),
                "{:?}",
                claim
            );

            let mut claimed: BTreeSet<PaneId> = BTreeSet::new();
            for card in &derived.cards {
                if let Some(pane) = &card.pane {
                    prop_assert!(
                        claimed.insert(pane.pane()),
                        "one pane, one claimant, however the claim was earned"
                    );
                    prop_assert_ne!(card.state, CardState::Dead);
                }
            }
        }

        /// Rule L2 in the same universe, where occupancy is the only liveness there is: the Card
        /// is alive exactly while the pane it claims is here, held by something that counts, not
        /// contradicted by its own `Ended` — and not claimed by somebody who spoke later.
        #[test]
        fn occupancy_is_liveness_exactly_until_a_fresher_claimant_takes_the_pane(
            claim in any_stale_claim(),
        ) {
            let derived = claim.world().run().derived;

            prop_assert_eq!(
                state_of(&derived, &claim.card()),
                Some(claim.expected_state()),
                "{:?}",
                claim
            );
        }
    }

    proptest! {
        /// The headline property (prime directive): whatever the world throws at it — hostile
        /// stamps, contradictory signals, unreadable stores, duplicate ids — the output is a
        /// world that could exist.
        #[test]
        fn no_input_ever_produces_an_impossible_state(input in any_input()) {
            let outcome = input.run();

            check_tracking(&input, &outcome)?;
            check_membership(&outcome)?;
            check_evidence(&input.snapshot, &input.events, &outcome.derived)?;
            check_crypts(&input.snapshot, &outcome.derived)?;
        }

        /// Same inputs, same sidebar. There is no clock, no map iteration order, and no
        /// randomness left to leak in.
        #[test]
        fn reconcile_is_deterministic(input in any_input()) {
            prop_assert_eq!(input.run(), input.run());
        }

        /// The save-on-changed loop must settle: feeding reconcile its own tracking output
        /// changes nothing and reports no change, so a steady world never writes twice.
        #[test]
        fn tracking_reaches_a_fixpoint_in_one_pass(input in any_input()) {
            let first = input.run();
            let second = reconcile(&input.snapshot, &input.events, first.tracking.clone(), &crate::rules::RuleSet::new(Vec::new()));

            prop_assert_eq!(&second.tracking, &first.tracking, "a second pass adds nothing");
            prop_assert!(!second.changed, "and therefore asks for no write");
            prop_assert_eq!(&second.derived, &first.derived);
        }

        /// Each observation vector is a *set*: the shell may gather in any order and deliver
        /// the same observation twice without changing a single Card.
        #[test]
        fn permuting_and_duplicating_the_observations_changes_nothing(
            (input, variant) in input_and_a_permuted_duplicated_variant(),
        ) {
            let reference = input.run();
            let replayed = reconcile(&variant, &input.events, input.tracking.clone(), &crate::rules::RuleSet::new(Vec::new()));

            prop_assert_eq!(&replayed, &reference);
        }
    }

    // ---- pane_title_signal (ARC 13, criterion 6) -------------------------------------------

    /// A pane title of `π >` (omp idle) claims `Idle` for an omp Card.
    #[test]
    fn pane_title_idle() {
        let claim = pane_title_signal(Some("π >"), HarnessKind::Omp);
        assert!(matches!(claim, Some(Claim::Idle)));
    }

    /// A pane title of `π !` (omp waiting) claims `Waiting` for an omp Card.
    #[test]
    fn pane_title_waiting() {
        let claim = pane_title_signal(Some("π !"), HarnessKind::Omp);
        assert!(matches!(claim, Some(Claim::Waiting)));
    }

    /// A pane title with a spinner after `π` (omp busy) claims `Busy` for an omp Card.
    #[test]
    fn pane_title_busy_spinner() {
        let claim = pane_title_signal(Some("π ⠏ running"), HarnessKind::Omp);
        assert!(matches!(claim, Some(Claim::Busy)));
    }

    /// A `π:` title (omp's no-state mode) carries no claim.
    #[test]
    fn pane_title_no_state() {
        let claim = pane_title_signal(Some("π: something"), HarnessKind::Omp);
        assert!(claim.is_none());
    }

    /// A title without `π` carries no claim.
    #[test]
    fn pane_title_no_pi() {
        let claim = pane_title_signal(Some("omp session"), HarnessKind::Omp);
        assert!(claim.is_none());
    }

    /// An absent title carries no claim.
    #[test]
    fn pane_title_absent() {
        let claim = pane_title_signal(None, HarnessKind::Omp);
        assert!(claim.is_none());
    }

    /// A non-omp harness's pane title carries no claim, whatever it says.
    #[test]
    fn pane_title_non_omp_harness() {
        assert!(pane_title_signal(Some("π >"), HarnessKind::ClaudeCode).is_none());
        assert!(pane_title_signal(Some("π !"), HarnessKind::Opencode).is_none());
    }

    // ---- stale-argv corroboration (ARC 13, criterion 5) -----------------------------------

    fn omp(pid: u32, tty: &str, names: Option<&CardId>) -> ProcessObservation {
        ProcessObservation {
            pid: Pid::new(pid),
            tty: Some(TtyName::new(tty.to_owned())),
            command: "omp".to_owned(),
            args: "omp".to_owned(),
            harness: Some(HarnessKind::Omp),
            forwards_sessions: false,
            names_session: names.cloned(),
        }
    }

    fn omp_fd_signal(session: &str, pid: u32) -> SessionSignal {
        SessionSignal {
            session: SessionId::new(session.to_owned()),
            source: SignalSource::OmpFd,
            observed_at: Some(now()),
            evidence: Evidence::Process { pid: Pid::new(pid) },
        }
    }

    fn omp_listing(id: CardId) -> SessionListing {
        listing(id, "omp session", PROJ)
    }

    /// An omp process whose argv names Session A but whose fd signal names Session B resolves
    /// to B: the fd overrides the stale hint.
    #[test]
    fn stale_argv_fd_override_resolves_to_fd() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let b = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("b-session".to_owned()),
        };
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone()), omp_listing(b.clone())],
                vec![omp_fd_signal("b-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        // B should be alive (the fd names it); A should not be kept alive by the stale argv.
        let b_state = state_of(&derived, &b);
        assert!(
            b_state.is_some_and(|s| s != CardState::Dead),
            "the fd signal keeps B alive, got {b_state:?}"
        );
    }

    /// An omp process whose argv names Session A with no fd evidence resolves to A (hint only).
    #[test]
    fn argv_only_hint_keeps_session_alive() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "the argv hint keeps the Card alive, no fd needed"
        );
    }

    /// Arc 13 QA-OMP-CONTESTED-STALE-ARGV: Rule C counts only the argv claims the fd channel has
    /// not overridden. Two panes whose omps both still say `--resume A`, while their files prove
    /// they hold B and A, are NOT A contested across two panes — A is in pane 8 alone, and
    /// Jump/Call/Slay on A must target it rather than refuse.
    #[test]
    fn two_stale_resume_hints_with_distinct_proven_owners_are_not_contested() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let b = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("b-session".to_owned()),
        };
        let world = World {
            panes: vec![
                pane_observation(7, Some("ttys007"), Some(PROJ)),
                pane_observation(8, Some("ttys008"), Some(PROJ)),
            ],
            processes: vec![omp(123, "ttys007", Some(&a)), omp(124, "ttys008", Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone()), omp_listing(b.clone())],
                vec![
                    omp_fd_signal("b-session", 123),
                    omp_fd_signal("a-session", 124),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        let Some(card) = card_of(&derived, &a) else {
            panic!("A is listed, so it has a Card");
        };
        assert_eq!(card.contested, None, "one proven owner of A, so no contest");
        assert_eq!(
            card.pane.as_ref().map(VerifiedPane::pane),
            Some(PaneId::new(8)),
            "A is the session pid 124 proves"
        );
    }

    /// An omp process whose argv names A and whose fd names A resolves to A (corroborated).
    #[test]
    fn corroborated_argv_and_fd_resolve_to_same_session() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![omp_fd_signal("a-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "corroborated evidence keeps the Card alive"
        );
    }

    /// c5: two or more distinct depth-2 Session fds for the same pid is ambiguous — no
    /// fd claim, the argv hint stands alone.
    #[test]
    fn two_distinct_fd_signals_are_ambiguous_and_yield_no_fd_claim() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![
                    omp_fd_signal("a-session", LIVE_PID),
                    omp_fd_signal("b-session", LIVE_PID),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        // A is kept alive by the argv hint; B has no listing so no Card is minted.
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "the argv hint keeps A alive even when the fd signal is ambiguous"
        );
        // B must not be Dead either (it has no Card at all, so state_of returns None).
        let b = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("b-session".to_owned()),
        };
        assert!(
            state_of(&derived, &b).is_none(),
            "B is not in the Catalog; the ambiguous fd must not mint it"
        );
    }

    /// c5: an fd signal naming a session that is not in the Catalog (uncatalogued switch
    /// target) does not mint a Card; the stale argv hint for A is dropped because the fd
    /// names a different id.
    #[test]
    fn fd_naming_uncatalogued_session_does_not_mint_a_card() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![omp_fd_signal("uncatalogued-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        let derived = world.run().derived;
        // The uncatalogued session must not have a Card.
        let uncatalogued = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("uncatalogued-session".to_owned()),
        };
        assert!(
            state_of(&derived, &uncatalogued).is_none(),
            "an fd naming a session absent from the Catalog must not mint a Card"
        );
    }

    /// c6 gate: on a hint-only pane (identity not proven by fd), the pane title yields
    /// no claim — the Card stays Unknown, never Idle/Busy/Waiting.
    ///
    /// This test is RED until the build half wires `pane_title_signal` into
    /// `claims_by_source` with the identity gate. It pins the gate's contract.
    #[test]
    fn pane_title_on_hint_only_pane_yields_no_claim() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                Vec::new(), // no fd signal — hint only
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        // Set the pane title to "π > idle".
        world.panes[0].pane_title = Some("π > idle".to_owned());
        let derived = world.run().derived;
        // The Card must not be Idle (the title is not consulted on a hint-only pane).
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Idle),
            "a hint-only pane must not let the title decide Idle"
        );
        // And it must not be Dead (the process is alive).
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "a live process keeps the Card out of Dead"
        );
    }

    /// c6 gate: on an identity-proven pane (fd corroborates), the pane title decides.
    ///
    /// This test is RED until the build half wires `pane_title_signal` into
    /// `claims_by_source` with the identity gate.
    #[test]
    fn pane_title_on_identity_proven_pane_decides_state() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![omp_fd_signal("a-session", LIVE_PID)], // identity proven
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        world.panes[0].pane_title = Some("π > idle".to_owned());
        let derived = world.run().derived;
        // On an identity-proven pane, "π >" should decide Idle.
        assert_eq!(
            state_of(&derived, &a),
            Some(CardState::Idle),
            "an identity-proven pane with title 'π >' should be Idle"
        );
    }

    /// Arc 13 QA-OMP-TITLE-AMBIGUOUS-PANE, case 1: one pane, one tty, two omp processes whose
    /// files prove two different Sessions. The title belongs to whichever drew last; it cannot
    /// testify for either, so both stay alive and `Unknown`.
    #[test]
    fn a_title_on_a_tty_two_proven_sessions_share_testifies_for_neither() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let b = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("b-session".to_owned()),
        };
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, None), omp(LIVE_PID + 1, TTY, None)],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone()), omp_listing(b.clone())],
                vec![
                    omp_fd_signal("a-session", LIVE_PID),
                    omp_fd_signal("b-session", LIVE_PID + 1),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        world.panes[0].pane_title = Some("π > foreground B".to_owned());
        let derived = world.run().derived;
        for id in [&a, &b] {
            assert_eq!(
                state_of(&derived, id),
                Some(CardState::Unknown),
                "{id:?}: a shared pane's title is nobody's testimony"
            );
        }
    }

    /// Case 2: this tick's observations of the title-bearing pane disagree about its tty, so the
    /// pane has no canonical facts; its title testifies for nobody, even a proven Session.
    #[test]
    fn a_title_on_a_pane_with_contradictory_observations_testifies_for_nobody() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let mut world = World {
            panes: vec![
                pane_observation(LIVE_PANE, Some(TTY), Some(PROJ)),
                pane_observation(LIVE_PANE, Some("ttys999"), Some(PROJ)),
            ],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![omp_fd_signal("a-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        for observed in &mut world.panes {
            observed.pane_title = Some("π > idle".to_owned());
        }
        let derived = world.run().derived;
        assert_eq!(state_of(&derived, &a), Some(CardState::Unknown));
    }

    /// c7g: a resumed-but-idle Session whose file ends in `session_exit` is not Dead
    /// while its process lives. The `session_shutdown` (Ended) event does not kill a
    /// Card whose process table still shows a live process.
    #[test]
    fn session_shutdown_event_does_not_kill_a_live_process() {
        let a = CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new("a-session".to_owned()),
        };
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                Vec::new(),
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        // Absorb a `session_shutdown` (Ended) event for this session.
        let event = HookEvent {
            harness: HookHarness::Known(HarnessKind::Omp),
            session: a.session.clone(),
            kind: HookEventKind::OmpSessionShutdown,
            cwd: PathBuf::from(PROJ),
            pane: Some(PaneId::new(LIVE_PANE)),
            at: now(),
            position: DeliveryIndex::new(0),
            note: None,
            tool: None,
            aborted: false,
            level: None,
        };
        world.events.absorb(event);
        let derived = world.run().derived;
        // The live process keeps the Card out of Dead even after session_shutdown.
        assert_ne!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "a session_shutdown event must not kill a Card whose process is still alive"
        );
    }

    // ---- bugfix-1 slice 1 (ADR-0039 decision 1): only an unrecognized kind supersedes a
    // ---- claim. The bug's repros, each
    // ---- step's state and reason asserted through `reconcile`.

    /// One fd-proven omp on the live pane's tty, catalogued, its pane titled `title`: with no
    /// title, or a title omp's own grammar says carries no state, its events are the only
    /// state signal (ADR-0028's events-only fallback).
    fn omp_events_world(title: Option<&str>) -> (World, CardId) {
        let a = omp_id("a-session");
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone())],
                vec![omp_fd_signal("a-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        world.panes[0].pane_title = title.map(str::to_owned);
        (world, a)
    }

    /// The `step`th omp event of a run: one line per step, a second apart, the newest a second
    /// ago, so every one is fresh.
    fn omp_step(kind: &str, tool: Option<&str>, step: u64, of: u64) -> HookEvent {
        let mut event = hook_of(
            HarnessKind::Omp,
            "a-session",
            kind,
            ago(i64::try_from(of - step).unwrap_or(0) * 1_000 + 1_000),
            step,
        );
        event.tool = tool.map(str::to_owned);
        event
    }

    /// Absorbs `steps` one at a time and records the Card's `(state, reason)` after each.
    fn omp_trace(
        world: &mut World,
        id: &CardId,
        steps: &[(&str, Option<&str>)],
    ) -> Vec<(Option<CardState>, Option<StateReason>)> {
        let of = u64::try_from(steps.len()).unwrap_or(0);
        let mut trace = Vec::new();
        for (step, (kind, tool)) in (1..).zip(steps) {
            world.events.absorb(omp_step(kind, *tool, step, of));
            let derived = world.run().derived;
            trace.push((state_of(&derived, id), reason_of(&derived, id)));
        }
        trace
    }

    const BUSY: (Option<CardState>, Option<StateReason>) =
        (Some(CardState::Busy), Some(StateReason::SignalsAgree));
    const WAITING: (Option<CardState>, Option<StateReason>) =
        (Some(CardState::Waiting), Some(StateReason::SignalsAgree));

    /// Repros A and B: a `bash` tool's whole run read `Unknown · event unreadable`, with no
    /// title and with omp's titles turned off.
    #[test]
    fn an_omp_agent_reads_busy_through_a_tool_on_its_events_alone() {
        for title in [None, Some("π: label")] {
            let (mut world, a) = omp_events_world(title);
            let trace = omp_trace(
                &mut world,
                &a,
                &[
                    ("agent_start", None),
                    ("tool_execution_start", Some("bash")),
                    ("tool_execution_end", None),
                    ("agent_end", None),
                ],
            );
            assert_eq!(trace, vec![BUSY, BUSY, BUSY, AFTER_TURN], "title {title:?}");
        }
    }

    /// A finished turn in this world: Idle, as the bug's recorded trace read through `reconcile`
    /// before the fix (repro A's last step). The world captures no delivery watermark, so no
    /// edge counts as unseen and nothing reads Done (`edge_is_unseen`, ADR-0029 A4).
    const AFTER_TURN: (Option<CardState>, Option<StateReason>) =
        (Some(CardState::Idle), Some(StateReason::SignalsAgree));

    /// After a finished turn, a recognized stateless event — a tool start the next turn's first
    /// line raced ahead of — leaves the finished state, its reason and its turn-end edge as
    /// they were.
    #[test]
    fn a_tool_start_after_a_finished_omp_turn_leaves_it_finished() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None),
                ("agent_end", None),
                ("tool_execution_start", Some("bash")),
            ],
        );
        assert_eq!(trace, vec![BUSY, AFTER_TURN, AFTER_TURN]);
        let edge = world
            .events
            .session(&a)
            .and_then(crate::events_fold::FoldedSession::turn_end)
            .map(|edge| edge.position);
        assert_eq!(
            edge,
            Some(DeliveryIndex::new(2)),
            "the edge is the agent_end's"
        );

        // With a watermark captured before the turn, the same finish is one nobody has looked
        // at, and it stays Done through the stateless line after it.
        let mut snapshot = world.snapshot();
        snapshot.delivery_watermark = Some(BTreeMap::new());
        let derived = reconcile(
            &snapshot,
            &world.events,
            world.tracking.clone(),
            &world.rules,
        )
        .derived;
        assert_eq!(state_of(&derived, &a), Some(CardState::Done));
    }

    /// A claim that has expired stays expired through a fresh recognized stateless event: the
    /// event refreshes liveness, never the claim, and is no evidence of anything unreadable.
    #[test]
    fn a_fresh_tool_start_after_an_expired_omp_claim_reads_no_signal() {
        let (mut world, a) = omp_events_world(None);
        let age = STATE_SIGNAL_VALIDITY_MILLIS + 1;
        world.events.absorb(hook_of(
            HarnessKind::Omp,
            "a-session",
            "agent_start",
            ago(age),
            1,
        ));
        let mut start = hook_of(
            HarnessKind::Omp,
            "a-session",
            "tool_execution_start",
            ago(1_000),
            2,
        );
        start.tool = Some("bash".to_owned());
        world.events.absorb(start);
        let derived = world.run().derived;
        assert_eq!(state_of(&derived, &a), Some(CardState::Unknown));
        assert_eq!(
            reason_of(&derived, &a),
            Some(StateReason::NoSignal { millis: age })
        );
    }

    /// The newest unrecognized event decides, not the first: an unreadable line before a fresh
    /// claim does not supersede it, and one after it does.
    #[test]
    fn only_an_unrecognized_kind_after_the_claim_supersedes_it() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_trace(
            &mut world,
            &a,
            &[
                ("pre_compaction", None),
                ("agent_start", None),
                ("pre_compaction", None),
            ],
        );
        assert_eq!(
            trace[1..],
            [
                BUSY,
                (
                    Some(CardState::Unknown),
                    Some(StateReason::SupersededByUnreadableEvent)
                )
            ]
        );
    }

    /// Repro G: the start of a tool that then asks for approval reads Busy, the approval
    /// Waiting, and the tool's end Busy again.
    #[test]
    fn an_omp_approval_after_a_tool_start_reads_waiting() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None),
                ("tool_execution_start", Some("bash")),
                ("tool_approval_requested", None),
                ("tool_execution_end", None),
            ],
        );
        assert_eq!(trace, vec![BUSY, BUSY, WAITING, BUSY]);
    }

    /// Repro H: a tool start appended after the approval it belongs to keeps the Waiting —
    /// a recognized stateless event neither sets a state nor removes one.
    #[test]
    fn a_tool_start_appended_after_an_omp_approval_keeps_it_waiting() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None),
                ("tool_approval_requested", None),
                ("tool_execution_start", Some("bash")),
            ],
        );
        assert_eq!(trace, vec![BUSY, WAITING, WAITING]);
    }

    /// Repro I: Claude Code's `PreToolUse` for another tool than `AskUserQuestion` (written
    /// only by a hand-widened matcher) is liveness only, as `ASK_USER_QUESTION_TOOL`'s doc says.
    #[test]
    fn a_claude_pre_tool_use_for_another_tool_leaves_the_prompt_busy() {
        let mut world = live_session();
        let read = |world: &World| {
            let derived = world.run().derived;
            (
                state_of(&derived, &claude("s1")),
                reason_of(&derived, &claude("s1")),
            )
        };
        world.absorb(hook("s1", "UserPromptSubmit", ago(4_000), 1));
        assert_eq!(read(&world), BUSY);
        let mut pre_tool = hook("s1", "PreToolUse", ago(3_000), 2);
        pre_tool.tool = Some("Bash".to_owned());
        world.absorb(pre_tool);
        assert_eq!(read(&world), BUSY);
        let mut post_tool = hook("s1", "PostToolUse", ago(2_000), 3);
        post_tool.tool = Some("Bash".to_owned());
        world.absorb(post_tool);
        assert_eq!(read(&world), BUSY);
    }

    /// Repro J: a kind this build does not know, after a claim, still supersedes it.
    #[test]
    fn an_unrecognized_kind_after_a_prompt_still_supersedes_it() {
        let mut world = live_session();
        world.absorb(hook("s1", "UserPromptSubmit", ago(3_000), 1));
        world.absorb(hook("s1", "PreCompact", ago(2_000), 2));
        let derived = world.run().derived;
        assert_eq!(state_of(&derived, &claude("s1")), Some(CardState::Unknown));
        assert_eq!(
            reason_of(&derived, &claude("s1")),
            Some(StateReason::SupersededByUnreadableEvent)
        );
    }

    /// Repros C, D and E, which fix C must leave exactly as they were recorded before it: a
    /// live spinner title covers a `bash`
    /// turn, and the report still decides its end; an `ask` on events alone reads Waiting while
    /// it runs; a proven `π !` title holds Waiting through every line of the turn.
    #[test]
    fn the_dossiers_spinner_ask_and_attention_title_traces_hold() {
        let steps_with = |tool: &'static str| {
            [
                ("agent_start", None),
                ("tool_execution_start", Some(tool)),
                ("tool_execution_end", None),
                ("agent_end", None),
            ]
        };
        let idle_reported = (
            Some(CardState::Idle),
            Some(StateReason::ReportOutranksCorroboration),
        );

        let (mut spinner, a) = omp_events_world(Some("π ⠋ label"));
        assert_eq!(
            omp_trace(&mut spinner, &a, &steps_with("bash")),
            vec![BUSY, BUSY, BUSY, idle_reported],
            "C: a live spinner title"
        );

        let (mut ask, a) = omp_events_world(None);
        assert_eq!(
            omp_trace(&mut ask, &a, &steps_with("ask")),
            vec![BUSY, WAITING, BUSY, AFTER_TURN],
            "D: an ask on events alone"
        );

        let (mut attention, a) = omp_events_world(Some("π ! label"));
        assert_eq!(
            omp_trace(&mut attention, &a, &steps_with("ask")),
            vec![WAITING, WAITING, WAITING, WAITING],
            "E: a proven attention title"
        );
    }

    // ---- bugfix-1 slice 2 (ADR-0039 decisions 3–4): the order of an omp spawn run, through
    // ---- `reconcile` on events alone. A line's position is the order key the event log
    // ---- computes from its reporter's pid (`agentlemancer_event_log::SpawnRunPlace`): its run's
    // ---- head line and its pid minus the head's; a line in no run is its own head.

    /// One omp line: its kind, its tool, and its run place `(head line, pid offset)` — `None`
    /// for a line in no run (no `pid`, as every line before ADR-0039).
    type RunLine<'a> = (&'a str, Option<&'a str>, Option<(u64, i64)>);

    /// Absorbs `lines` one at a time, line `n` at physical line `n`, and records the Card's
    /// `(state, reason)` after each.
    fn omp_run_trace(
        world: &mut World,
        id: &CardId,
        lines: &[RunLine<'_>],
    ) -> Vec<(Option<CardState>, Option<StateReason>)> {
        let of = u64::try_from(lines.len()).unwrap_or(0);
        let mut trace = Vec::new();
        for (line, (kind, tool, run)) in (1..).zip(lines) {
            let mut event = omp_step(kind, *tool, line, of);
            if let Some((head_line, offset)) = run {
                event.position = DeliveryIndex::in_spawn_run(0, *head_line, *offset, line);
            }
            world.events.absorb(event);
            let derived = world.run().derived;
            trace.push((state_of(&derived, id), reason_of(&derived, id)));
        }
        trace
    }

    /// The live line order measured on omp: omp ran
    /// `todo start, todo end, todo start, todo end, wait start` and the file holds `end, start
    /// wait, start todo, end, start todo`. With the pids in omp's order (p+1, p+4, p+2, p+3,
    /// p+0) the fold reads omp's order: the newest event is the `wait` start, the newest
    /// state-bearing one the second end.
    #[test]
    fn the_dossiers_live_line_order_folds_to_omps_order_by_pid() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_run_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None, None),
                ("tool_execution_end", None, Some((2, 0))),
                ("tool_execution_start", Some("wait"), Some((2, 3))),
                ("tool_execution_start", Some("todo"), Some((2, 1))),
                ("tool_execution_end", None, Some((2, 2))),
                ("tool_execution_start", Some("todo"), Some((2, -1))),
            ],
        );
        assert_eq!(trace.last(), Some(&BUSY));
        let session = world.events.session(&a);
        assert_eq!(
            session.map(crate::events_fold::FoldedSession::last_position),
            Some(DeliveryIndex::in_spawn_run(0, 2, 3, 3)),
            "the wait start, spawned last, is the newest event — not line 6's todo start"
        );
        assert_eq!(
            session
                .and_then(crate::events_fold::FoldedSession::last_transition)
                .map(|transition| transition.position),
            Some(DeliveryIndex::in_spawn_run(0, 2, 2, 5)),
            "the second todo end is the newest state-bearing event"
        );
    }

    /// Repro F with pids: an `ask` start, then a sibling tool's end appended after it whose
    /// reporter was forked first — the end sorts before the `ask`, which keeps Waiting.
    #[test]
    fn a_siblings_end_appended_after_an_omp_ask_with_a_lower_pid_keeps_it_waiting() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_run_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None, None),
                ("tool_execution_start", Some("ask"), Some((2, 0))),
                ("tool_execution_end", None, Some((2, -1))),
            ],
        );
        assert_eq!(trace, vec![BUSY, WAITING, WAITING]);
    }

    /// Repro F without pids — an older reporter, another OS, a slow start: line order, as
    /// before, which reads the end as work resumed. The honest fallback, never an invented
    /// order.
    #[test]
    fn without_pids_repro_f_reads_line_order_as_before() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_run_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None, None),
                ("tool_execution_start", Some("ask"), None),
                ("tool_execution_end", None, None),
            ],
        );
        assert_eq!(trace, vec![BUSY, WAITING, BUSY]);
    }

    /// Repro H with pids: the tool start appended after its approval was forked before it, so
    /// it sorts before the approval and the Waiting stands.
    #[test]
    fn a_tool_start_forked_before_its_omp_approval_keeps_it_waiting() {
        let (mut world, a) = omp_events_world(None);
        let trace = omp_run_trace(
            &mut world,
            &a,
            &[
                ("agent_start", None, None),
                ("tool_approval_requested", None, Some((2, 0))),
                ("tool_execution_start", Some("bash"), Some((2, -1))),
            ],
        );
        assert_eq!(trace, vec![BUSY, WAITING, WAITING]);
    }

    // ---- Arc 13 rework (sabotage S05/S17, S19, S22): what the fd and title channels must
    // ---- NOT prove. Each Card is tracked so a lost liveness is observable as Dead.

    fn omp_id(session: &str) -> CardId {
        CardId {
            harness: HarnessKind::Omp,
            session: SessionId::new(session.to_owned()),
        }
    }

    /// c5: the pid's argv names A but its one fd owner is B (both catalogued, both tracked).
    /// The fd overrides the stale hint, so the pid is B's: B stays alive and A — whose only
    /// evidence was that stale hint — is Dead, never kept alive beside B.
    #[test]
    fn a_stale_argv_hint_overridden_by_the_fd_leaves_the_old_session_dead() {
        let a = omp_id("a-session");
        let b = omp_id("b-session");
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, Some(&a))],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone()), omp_listing(b.clone())],
                vec![omp_fd_signal("b-session", LIVE_PID)],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[a.clone(), b.clone()], &[]),
            ..World::default()
        };
        let derived = world.run().derived;
        assert_eq!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "the fd moved the pid to B; A's stale argv hint must not keep A alive"
        );
        let b_state = state_of(&derived, &b);
        assert!(
            b_state.is_some_and(|state| state != CardState::Dead),
            "the fd keeps B alive, got {b_state:?}"
        );
    }

    /// c5: one pid holding two distinct Session files is ambiguous — no fd claim for either.
    /// With no argv hint and no title, neither tracked Session has a living process: both Dead.
    #[test]
    fn two_fd_owners_on_one_pid_keep_neither_session_alive() {
        let a = omp_id("a-session");
        let b = omp_id("b-session");
        let world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![omp(LIVE_PID, TTY, None)],
            programs: vec![program_observation(
                HarnessKind::Omp,
                HarnessReach::Read,
                vec![omp_listing(a.clone()), omp_listing(b.clone())],
                vec![
                    omp_fd_signal("a-session", LIVE_PID),
                    omp_fd_signal("b-session", LIVE_PID),
                ],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            tracking: tracking_of(&[a.clone(), b.clone()], &[]),
            ..World::default()
        };
        let derived = world.run().derived;
        assert_eq!(
            state_of(&derived, &a),
            Some(CardState::Dead),
            "an ambiguous fd table must not make A alive"
        );
        assert_eq!(
            state_of(&derived, &b),
            Some(CardState::Dead),
            "an ambiguous fd table must not make B alive"
        );
    }

    /// c6/c7: a pane title is never liveness. A tracked, catalogued omp Session with no
    /// process at all stays Dead under a pane whose stale title still reads `π >` / `π ⠏`.
    #[test]
    fn a_pane_title_without_a_live_omp_process_is_not_liveness() {
        let a = omp_id("a-session");
        for title in ["π > idle", "π ⠏ running", "π ! asking"] {
            let mut world = World {
                panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
                programs: vec![program_observation(
                    HarnessKind::Omp,
                    HarnessReach::Read,
                    vec![omp_listing(a.clone())],
                    Vec::new(),
                )],
                repos: vec![in_repository(PROJ, PROJ, None)],
                tracking: tracking_of(std::slice::from_ref(&a), &[]),
                ..World::default()
            };
            world.panes[0].pane_title = Some(title.to_owned());
            let derived = world.run().derived;
            assert_eq!(
                state_of(&derived, &a),
                Some(CardState::Dead),
                "title {title:?} on a pane with no omp process must leave the Card Dead"
            );
        }
    }

    // ---- `ADR-0043`: Sessions with no Card that are not observed Dead -------------------------

    #[test]
    fn a_buried_live_session_has_no_card_and_is_listed_alive() {
        let mut world = live_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);
        let reconciled = world.run();
        assert_eq!(state_of(&reconciled.derived, &claude("s1")), None);
        assert_eq!(
            reconciled.uncarded_agents,
            vec![crate::domain::UncardedAgent {
                id: claude("s1"),
                folder: PathBuf::from(PROJ),
                title: "fix the parser".to_owned(),
                standing: Some(Standing::Buried),
                reading: crate::domain::UncardedReading::Alive,
            }]
        );
    }

    #[test]
    fn a_buried_session_on_a_tick_with_an_unreadable_mux_is_listed_undecided() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);
        world.panes_reach = unreadable("panes", "wezterm not found");
        let reconciled = world.run();
        assert_eq!(reconciled.uncarded_agents.len(), 1, "{reconciled:?}");
        assert_eq!(
            reconciled.uncarded_agents[0].reading,
            crate::domain::UncardedReading::Undecided(StateReason::ReachDegraded {
                surface: DegradedSurface::Mux,
            })
        );
    }

    #[test]
    fn a_never_raised_session_on_a_blind_tick_is_listed_with_no_standing_and_undecided() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[], &[]);
        world.panes_reach = unreadable("panes", "wezterm not found");
        let reconciled = world.run();
        assert_eq!(state_of(&reconciled.derived, &claude("s1")), None);
        assert_eq!(
            reconciled.uncarded_agents,
            vec![crate::domain::UncardedAgent {
                id: claude("s1"),
                folder: PathBuf::from(PROJ),
                title: "fix the parser".to_owned(),
                standing: None,
                reading: crate::domain::UncardedReading::Undecided(StateReason::ReachDegraded {
                    surface: DegradedSurface::Mux,
                }),
            }]
        );
    }

    #[test]
    fn a_buried_dead_session_on_a_healthy_tick_is_not_listed() {
        let mut world = dead_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);
        assert_eq!(world.run().uncarded_agents, Vec::new());
    }

    #[test]
    fn a_raised_session_is_a_card_and_never_listed_whatever_its_liveness() {
        for mut world in [live_session(), tracked_dead_session()] {
            world.tracking = tracking_of(&[claude("s1")], &[]);
            let reconciled = world.run();
            assert!(state_of(&reconciled.derived, &claude("s1")).is_some());
            assert_eq!(reconciled.uncarded_agents, Vec::new());
        }
    }

    // ---- `ADR-0043`'s 2026-11-16 amendment: Rule L1's pids for a folderless Session ----------

    /// A Claude Code Session `s1` known only by its status record — no listing, no hook, so no folder — whose pid is
    /// confirmed running on pane 1's tty.
    fn status_only_session() -> World {
        World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![process(LIVE_PID, TTY)],
            programs: vec![program_observation(
                HarnessKind::ClaudeCode,
                HarnessReach::Read,
                Vec::new(),
                vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        }
    }

    #[test]
    fn working_folder_pids_name_the_confirmed_pid_of_a_folderless_claude_session() {
        for tracking in [
            tracking_of(&[], &[claude("s1")]),
            tracking_of(&[claude("s1")], &[]),
        ] {
            let mut world = status_only_session();
            world.tracking = tracking;
            let reconciled = world.run();
            assert_eq!(
                reconciled.working_folder_pids,
                BTreeMap::from([(claude("s1"), vec![Pid::new(LIVE_PID)])]),
                "{reconciled:?}"
            );
        }
    }

    #[test]
    fn working_folder_pids_count_the_argv_leg_too() {
        let mut world = status_only_session();
        world.programs[0].signals.clear();
        world.processes[0].names_session = Some(claude("s1"));
        world.tracking = tracking_of(&[claude("s1")], &[]);
        assert_eq!(
            world.run().working_folder_pids,
            BTreeMap::from([(claude("s1"), vec![Pid::new(LIVE_PID)])])
        );
    }

    #[test]
    fn working_folder_pids_leave_out_an_unattributed_or_other_harness_pid() {
        for harness in [None, Some(HarnessKind::Opencode), Some(HarnessKind::Omp)] {
            let mut world = status_only_session();
            world.processes[0].harness = harness;
            world.tracking = tracking_of(&[], &[claude("s1")]);
            assert_eq!(
                world.run().working_folder_pids,
                BTreeMap::new(),
                "a reused pid the table attributes to {harness:?} is not this Session's process"
            );
        }
    }

    #[test]
    fn working_folder_pids_leave_out_a_session_with_a_recorded_absolute_folder() {
        let mut world = live_session();
        world.tracking = tracking_of(&[], &[claude("s1")]);
        assert_eq!(world.run().working_folder_pids, BTreeMap::new());
    }

    #[test]
    fn working_folder_pids_leave_out_a_harness_whose_working_folder_was_not_measured() {
        let mut world = World {
            panes: vec![pane_observation(LIVE_PANE, Some(TTY), Some(PROJ))],
            processes: vec![agent_process(LIVE_PID, TTY, HarnessKind::Opencode)],
            programs: vec![program_observation(
                HarnessKind::Opencode,
                HarnessReach::Read,
                Vec::new(),
                vec![pid_signal("s1", LIVE_PID, Some(ago(1_000)))],
            )],
            repos: vec![in_repository(PROJ, PROJ, None)],
            ..World::default()
        };
        world.tracking = tracking_of(&[], &[opencode("s1")]);
        assert_eq!(world.run().working_folder_pids, BTreeMap::new());
    }

    #[test]
    fn working_folder_pids_are_empty_for_a_session_with_no_confirmed_pid() {
        let mut world = status_only_session();
        world.processes.clear();
        world.tracking = tracking_of(&[], &[claude("s1")]);
        assert_eq!(world.run().working_folder_pids, BTreeMap::new());
    }

    /// The issue's world (`#12 b`): one Buried and one never-Raised Claude Code process outside the Catalog, whose
    /// status records' folders lie outside the target. The removal's scope is cleared by the processes' working
    /// folders — never by the status records' `cwd`, which nothing reads — and refused as unresolved without them.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one world, each gate's reading in turn"
    )]
    fn s2_a2_the_issues_world_asks_for_the_removal() {
        use crate::ports::HarnessReach;
        use crate::worktree_remove::{PhysicalFolder, ProcessFolder, RemovalFacts, scope_refusal};
        const TARGET: &str = "/w/proj-feat";
        const ELSEWHERE: &str = "/w/scratch";
        let mut world = status_only_session();
        world
            .panes
            .push(pane_observation(2, Some("ttys005"), Some(PROJ)));
        world.processes.push(process(LIVE_PID + 1, "ttys005"));
        world.programs[0]
            .signals
            .push(pid_signal("s2", LIVE_PID + 1, Some(ago(1_000))));
        world.tracking = tracking_of(&[], &[claude("s1")]);
        let reconciled = world.run();
        assert_eq!(reconciled.working_folder_pids.len(), 2, "{reconciled:?}");

        let facts_of = |folders: BTreeMap<CardId, Vec<ProcessFolder>>| {
            let mut facts = RemovalFacts::unobserved();
            facts.listed = Ok(vec![PathBuf::from(PROJ), PathBuf::from(TARGET)]);
            facts.folder = crate::git_facts::GitAnswer::known(
                crate::git_facts::FolderPresence::Present,
                crate::tick_schedule::ElapsedMillis::new(0),
            );
            facts.repo = crate::worktree_remove::RepoReading::Repository {
                root: PathBuf::from(PROJ),
                toplevel: PathBuf::from(TARGET),
            };
            facts.detached_head = Some(crate::domain::DetachedHeadFacts {
                unreferenced_commits: 0,
            });
            facts
                .uncarded_agents
                .clone_from(&reconciled.uncarded_agents);
            facts.catalogs = HarnessKind::ALL
                .map(|harness| (harness, HarnessReach::Read))
                .to_vec();
            facts.working_folders = folders;
            facts.physical = [PROJ, TARGET, ELSEWHERE]
                .map(|path| {
                    (
                        PathBuf::from(path),
                        PhysicalFolder::Resolved(PathBuf::from(path)),
                    )
                })
                .into_iter()
                .collect();
            facts
        };
        let outside: BTreeMap<CardId, Vec<ProcessFolder>> = reconciled
            .working_folder_pids
            .iter()
            .map(|(id, pids)| {
                let folders = pids
                    .iter()
                    .map(|pid| ProcessFolder {
                        pid: *pid,
                        folder: Some(PathBuf::from(ELSEWHERE)),
                    })
                    .collect();
                (id.clone(), folders)
            })
            .collect();
        let cards = &reconciled.derived.cards;
        assert_eq!(
            scope_refusal(
                std::path::Path::new(TARGET),
                &facts_of(outside.clone()),
                cards
            ),
            None,
            "working outside the target: asked, not refused"
        );
        let ask = |folders: BTreeMap<CardId, Vec<ProcessFolder>>| {
            crate::plan::plan_removal_row(
                std::path::Path::new(TARGET),
                &facts_of(folders),
                &crate::worktree_remove::RemoveAnswer::Ask,
                &reconciled.derived,
                &world.tracking,
            )
        };
        assert!(
            matches!(ask(outside.clone()), crate::plan::Planned::NeedsConfirm(_)),
            "working outside the target: the removal is asked for"
        );
        assert!(
            matches!(
                ask(BTreeMap::new()),
                crate::plan::Planned::Refuse(crate::plan::Refusal {
                    reason: crate::plan::RefusalReason::RemovalRefused(
                        crate::worktree_remove::RemovalRefusal::OccupancyUnresolved { .. }
                    ),
                    ..
                })
            ),
            "with no working folder read the removal is refused as unresolved"
        );
        assert!(
            matches!(
                scope_refusal(
                    std::path::Path::new(TARGET),
                    &facts_of(BTreeMap::new()),
                    cards
                ),
                Some(crate::worktree_remove::RemovalRefusal::OccupancyUnresolved { .. })
            ),
            "with no working folder read the old refusal stands"
        );
    }

    /// `ADR-0043`'s amendment: *every* confirmed pid of a Session is weighed, never the first alone.
    /// One Session with two live processes, the first working outside the target and the second inside it, is
    /// refused as living in it — the reconcile's pid list reaches `scope_refusal` whole.
    #[test]
    fn every_linked_pid_of_a_session_reaches_the_removal_scope() {
        use crate::ports::HarnessReach;
        use crate::worktree_remove::{PhysicalFolder, ProcessFolder, RemovalFacts, scope_refusal};
        const TARGET: &str = "/w/proj-feat";
        let mut world = status_only_session();
        world
            .panes
            .push(pane_observation(2, Some("ttys005"), Some(PROJ)));
        world.processes.push(process(LIVE_PID + 1, "ttys005"));
        world.programs[0]
            .signals
            .push(pid_signal("s1", LIVE_PID + 1, Some(ago(1_000))));
        world.tracking = tracking_of(&[claude("s1")], &[]);
        let reconciled = world.run();
        let pids = reconciled
            .working_folder_pids
            .get(&claude("s1"))
            .cloned()
            .unwrap_or_default();
        assert_eq!(
            pids,
            vec![Pid::new(LIVE_PID), Pid::new(LIVE_PID + 1)],
            "{reconciled:?}"
        );

        let mut facts = RemovalFacts::unobserved();
        facts.listed = Ok(vec![PathBuf::from(PROJ), PathBuf::from(TARGET)]);
        facts.folder = crate::git_facts::GitAnswer::known(
            crate::git_facts::FolderPresence::Present,
            crate::tick_schedule::ElapsedMillis::new(0),
        );
        facts.repo = crate::worktree_remove::RepoReading::Repository {
            root: PathBuf::from(PROJ),
            toplevel: PathBuf::from(TARGET),
        };
        facts.detached_head = Some(crate::domain::DetachedHeadFacts {
            unreferenced_commits: 0,
        });
        facts
            .uncarded_agents
            .clone_from(&reconciled.uncarded_agents);
        facts.catalogs = HarnessKind::ALL
            .map(|harness| (harness, HarnessReach::Read))
            .to_vec();
        facts.physical = [PROJ, TARGET, "/w/scratch"]
            .map(|path| {
                (
                    PathBuf::from(path),
                    PhysicalFolder::Resolved(PathBuf::from(path)),
                )
            })
            .into_iter()
            .collect();
        let working = |first: &str, second: &str| {
            BTreeMap::from([(
                claude("s1"),
                pids.iter()
                    .zip([first, second])
                    .map(|(pid, folder)| ProcessFolder {
                        pid: *pid,
                        folder: Some(PathBuf::from(folder)),
                    })
                    .collect::<Vec<_>>(),
            )])
        };
        let target = std::path::Path::new(TARGET);
        facts.working_folders = working("/w/scratch", "/w/scratch");
        assert_eq!(
            scope_refusal(target, &facts, &reconciled.derived.cards),
            None,
            "both outside: no refusal on their account"
        );
        facts.working_folders = working("/w/scratch", "/w/proj-feat/src");
        assert!(
            matches!(
                scope_refusal(target, &facts, &reconciled.derived.cards),
                Some(crate::worktree_remove::RemovalRefusal::LivingAgent { .. })
            ),
            "the second pid working inside the target refuses it"
        );
    }
}
