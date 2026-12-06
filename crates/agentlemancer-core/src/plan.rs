//! `plan`: the pure action policy — one [`Intent`] plus this tick's truth becomes
//! [`Planned::Do`], [`Planned::NeedsConfirm`], or [`Planned::Refuse`]
//! (`ADR-0003`).
//!
//! `plan` **decides, never acts**. It performs no I/O, reads no clock, mutates nothing — not
//! even the [`TrackingState`] it is handed, which it takes by reference and returns an edited
//! *copy* of inside a [`Command::SaveTracking`] — and it is **infallible**: there is no
//! `Result` here, because a refusal and a confirmation prompt are ordinary outcomes a UI
//! renders, not errors (`ADR-0003`). The shell's `execute` interprets the `Command`s and
//! reports exactly one outcome per `Command`.
//!
//! # Rule A — act only on this tick's truth
//!
//! Every `Intent` that names a Card, **except [`Intent::Raise`]**, is planned against the
//! [`Card`] of that id in [`Derived`], and refused with
//! [`RefusalReason::UnknownCard`] when there is none. The user acts on what the sidebar
//! shows; a Card absent from this tick is either buried, not Raised, or gone, and none of
//! those is something to act on blindly (Blast Radius).
//!
//! `Raise` is the deliberate exception: its whole purpose is bringing a Session in from the
//! **Catalog**, which is by definition not in `Derived`. The Catalog is not among `plan`'s
//! inputs, so `Raise` takes the id on the UI's word; raising an id no harness holds is
//! self-correcting — the next `reconcile` renders it honestly rather than inventing anything.
//!
//! The one Intent that only edits the user's own record of their choices —
//! [`Intent::SetFold`] — is still refused rather than guessed at when the row it names is not
//! drawn in this tick's `Derived`: an id that is not is a stale frame, and acting on it would
//! change something the user is not looking at (Blast Radius). Drawn projects need no Card
//! history (`ADR-0031`), so `TrackingState::group_order` is not consulted.
//!
//! Action *targets* are stronger still: the only pane a [`Command::Activate`] can carry is a
//! [`VerifiedPane`] that `reconcile` minted from this tick's
//! snapshot and hung on the Card. The typestate makes a cached pane id unspellable here, and
//! `plan` never reaches for a pane from any Card other than the one the `Intent` names.
//!
//! # Placement — where an arrival lands
//!
//! Three Intents bring a pane to the user: [`Intent::Call`] moves a living one,
//! [`Intent::Resurrect`] and [`Intent::Summon`] spawn a new one. All three carry a
//! [`Placement`], and `plan` **never reads it** — it copies it into the `Command` and nothing
//! else. The key the user pressed decides where; `plan` decides only whether (ADR-0004).
//!
//! [`Placement::SplitRight`] is the default every un-modified key uses, and it means the
//! window's right edge, full height — not a split of whatever pane happens to be focused. That
//! is a change of behaviour recorded rather than slipped in: Resurrect and Summon used to take
//! the mux's own default of a new tab.
//!
//! # Rule S — Summon
//!
//! A fresh Session in a chosen folder with a chosen Harness: one
//! [`Command::Spawn`] with [`SpawnKind::Fresh`], and nothing else. No tracking is written —
//! the Session does not exist yet and its id is the harness's to mint; the Card appears when
//! a later tick observes it and `reconcile` auto-Raises it.
//!
//! Refused with [`RefusalReason::FolderUnavailable`] when [`PlanFacts::folder_exists`] is
//! `false`: spawning into a folder we could not confirm would hand the mux a `cwd` it will
//! refuse anyway, with a worse error and no remedy.
//!
//! # Rule R — Resurrect
//!
//! Requires [`CardState::Dead`]. Any other state — including
//! [`Unknown`](CardState::Unknown) — is refused with [`RefusalReason::NotDead`], which
//! **carries the state that was found** so the refusal explains itself. `Unknown` is refused
//! deliberately: it means the Session could not be ruled out as alive, and resurrecting a live
//! agent duplicates it (prime directive — do no harm to the observed). The remedy is the next
//! tick, or Bury.
//!
//! Where the resumed pane starts, decided here and purely (CONTEXT.md "Resurrect"):
//!
//! | `PlanFacts` | Spawn `cwd` |
//! |---|---|
//! | `folder_exists: true` | the Card's own folder |
//! | `folder_exists: false`, `repo_root: RepoRoot::Root(root)` | `root` — the repository root |
//! | `folder_exists: false`, `repo_root: RepoRoot::NotARepository \| RepoRoot::Unknown` | refused, [`RefusalReason::ResurrectionFolderGone`] |
//!
//! The fallback is why [`RepoOutcome::FolderGone`](crate::reconcile::RepoOutcome::FolderGone)
//! exists as its own outcome: a deleted worktree must be distinguishable from a folder that
//! never had a repository. `plan` does not consult that outcome itself — grouping is derived a
//! tick earlier and may be stale by now, so the shell re-asks at action time and hands the
//! answer in as [`PlanFacts`].
//!
//! Resurrect writes no tracking: the Card is already tracked (Rule A put it in `Derived`), and
//! resuming a Session keeps its id, so the existing Card re-animates rather than a second one
//! appearing.
//!
//! **A Superseded Card asks first** ([`ConfirmationReason::ResurrectSuperseded`], `ADR-0012`):
//! another Session was proven to continue it, so resuming it forks a new line instead of
//! rejoining the one the user is probably after. Checked last, after every hard refusal above —
//! the folder fallback included — so the question is asked only when the action would otherwise
//! run.
//!
//! ## The spawn-to-first-signal window — a gap this rule does not close
//!
//! Resurrect is the one Intent that *creates* a live process, and nothing guarantees that any
//! later tick observes it. Between the spawn and the resumed Session's first observable signal the
//! Card is honestly `Dead`, so a second press plans a second [`Command::Spawn`] and the world ends
//! up with two live processes for one Session: Card = Session holds in agentlemancer's model and breaks
//! outside it.
//!
//! Reconstructed from a live incident — two come-here presses on one opencode Card, two new panes,
//! both running `opencode --session <the same id>`:
//!
//! 1. **The Card was honestly `Dead` before the first press.** The Session's only hook event named
//!    a pane from before a `WezTerm` restart, so `reconcile`'s C-hook found no pane in that tick,
//!    Rule L2 had no tty to read, and opencode's store never names a pid
//!    ([`Evidence::Touched`](crate::ports::Evidence::Touched) only, so no L1). Every reachable
//!    surface said "no process": Rule D, exactly as written.
//! 2. **The spawn linked nothing.** A pane becomes a Session's only through a hook event carrying
//!    that Session's id (C-hook) or a pid the harness's own store named (C-tty). The resumed
//!    Session had produced neither, and the new pane was claimed by nobody.
//! 3. **It never produced one.** opencode's plugin API has no start event — the Integration
//!    reports `session.idle` and its siblings — so a Session that resumes and waits at its prompt
//!    emits nothing at all. The Card stayed `Dead` indefinitely, and the second press was exactly
//!    as available as the first.
//!
//! Two things follow, and neither is a clause this rule can grow:
//!
//! - **There is no honest signal here to refuse on.** A guard of the shape "refuse while a live
//!   process of this harness occupies a pane the Session claims" cannot fire in this incident: a
//!   `Dead` Card claims no pane (Rule V never mints one for it — that is *why* it is `Dead`), and
//!   the new pane is claimed by nobody. Widening it to "any pane running this harness" would refuse
//!   Resurrect for every opencode Card whenever any opencode runs anywhere — a liveness claim about
//!   this Session assembled out of evidence about another one, which is the lie the prime directive
//!   forbids and the same borrowed-pulse mistake `reconcile`'s Rule L2 lapse exists to remove.
//! - **The signal that would work is not in this tick's evidence.** The resumed process's own
//!   command line names the Session verbatim (`opencode --session <id>`, `claude --resume <id>`)
//!   and [`ProcessObservation::args`](crate::ports::ProcessObservation::args) already carries it —
//!   but nothing reads `args` today (`reconcile`'s Rule P says so out loud), and turning a command
//!   line into a Session-to-pane link is a new evidence channel with its own hazards: a process
//!   that merely mentions the id, agentlemancer's own spawn wrapper, and `ps` argv quoting. That is an
//!   ADR-sized decision about a new signal family, not a condition in Rule R.
//!
//! ### Closed for re-spawn arming, 2026-08-09; still open for detection
//!
//! Both candidate closures the paragraph above named were taken, and they close different halves
//! (`ADR-0007`, and `ADR-0002`'s addendum of the same date). The honest state of the gap now:
//!
//! - **Re-arming is closed.** [`PlanFacts::just_spawned`] carries the age of a fresh
//!   [`SpawnReceipt`](crate::ports::SpawnReceipt) for the Card this `Intent` names — agentlemancer's own
//!   bounded memory of a resume it performed — and this rule checks it **before** the state,
//!   answering [`RefusalReason::JustSpawned`]. A second press inside the receipt's window can no
//!   longer plan a second [`Command::Spawn`]. It is read from `PlanFacts` rather than from the
//!   Card's state on purpose: a keystroke is planned against a `Derived` up to one tick old, and
//!   the press this rule has to stop arrives *before* that tick.
//! - **Detection is still incomplete, and the shape of what is left is different.** From the first
//!   tick after the spawn, an `opencode --session <id>` process names its own Session in `argv`
//!   ([`ProcessObservation::names_session`](crate::ports::ProcessObservation::names_session)), so
//!   `reconcile` grants liveness and — where the tty is unambiguous — a pane. What is *not* closed:
//!   a harness whose resume invocation carries no session id has no such channel, and Claude Code
//!   deliberately declines to use the one it appears to have (a resumed Claude Code Session forks
//!   a new id, so the id on the command line names the predecessor). For those, the window is
//!   still real between the spawn and the harness's own first signal — only no longer *arming*,
//!   which was the half that cost two live processes.
//!
//! **Rejected: confirm-gating the second press rather than refusing it.** A second resume of one
//! Session is not a second Session; it is a second process on one Session, which is the state that
//! broke Card = Session in the incident above. A confirmation offers a choice whose "yes" branch
//! is the defect, so there is nothing here to consent to. The refusal names the two honest ways
//! forward — wait, or Summon a Session that really is new.
//!
//! # Rule J — Jump
//!
//! Jump needs a pane, not a state. The rule, per state, exhaustively:
//!
//! | State | `pane` | Outcome |
//! |---|---|---|
//! | `Dead` | always `None` (`reconcile` Rule V) | [`RefusalReason::CardIsDead`] — remedy: the come-here gesture (`backspace`/`c`) Resurrects it |
//! | `Busy` / `Waiting` / `Idle` / `Unknown` | `Some(pane)` | [`Command::Activate`] |
//! | `Busy` / `Waiting` / `Idle` / `Unknown` | `None` | [`RefusalReason::PaneNotVerified`], carrying the state |
//!
//! **`Unknown` with a pane is Jumped, not refused, and that is the honest reading**: `Unknown`
//! says the signals cannot tell what the agent is *doing*; it says nothing about *where* it is.
//! The pane came from `reconcile`'s Rule V, which mints a target only from this tick's own
//! evidence, and focusing a pane touches no observed process. Refusing here would strand the
//! user in the exact case where they most want to look at the terminal themselves.
//!
//! The pane may still vanish between this tick and the mux call — the residual TOCTOU window
//! inherent to polling (ADR-0001). That is not `plan`'s to pre-empt: it emits the target it
//! verified, and the shell surfaces the resulting `MuxError` as this action's outcome. What
//! `plan` guarantees is that it never substitutes another Card's pane.
//!
//! # Rule P — Call
//!
//! Call moves a *living* Session's pane to the necromancer. It needs the same thing Jump needs
//! — a pane verified this tick — and refuses on exactly the same two shapes, with its own words
//! and its own remedies (the letter is `P`, for placement; `C` was already Rule C's):
//!
//! | State | `pane` | Outcome |
//! |---|---|---|
//! | `Dead` | always `None` (`reconcile` Rule V) | [`RefusalReason::NothingToCall`] — remedy: Resurrect, which starts it *here* |
//! | `Busy` / `Waiting` / `Idle` / `Unknown` | `Some(pane)` | [`Command::MovePane`] |
//! | `Busy` / `Waiting` / `Idle` / `Unknown` | `None` | [`RefusalReason::CallPaneNotVerified`], carrying the state |
//!
//! `Unknown` with a pane is Called, for Rule J's reason verbatim: `Unknown` says the signals
//! cannot tell what the agent is *doing*, not where it is — and moving a pane touches no
//! observed process at all. Nothing is spawned, nothing is signalled, and no tracking is
//! written: Call changes where a pane hangs and nothing else.
//!
//! # Rule X — Slay
//!
//! Slay asks a living Session's agent to end: one [`Command::SignalAgent`], carrying the
//! [`AttributedProcess`] `reconcile`'s Rule P hung on the Card. It is the only Intent that
//! reaches into the observed world's processes at all, so it is gated three times over.
//!
//! **First: the Card must not be Dead.** [`RefusalReason::NothingToSlay`] — there is no
//! process to ask, and the honest remedy is "nothing to do; it is already Dead".
//!
//! **Second: there must be a process to name.** Slay never signals a pid it assembled; it can
//! only forward the one `reconcile` minted, and `reconcile` mints one only when this tick proves
//! exactly one process of the Card's own harness sits on the Card's own verified pane (Rule P).
//! `agent: None` is [`RefusalReason::NoAttributableProcess`], carrying the state, and its remedy
//! is deliberately *not* a workaround: there is none. The user is told the process cannot be
//! identified, and that agentlemancer will not guess — because the guess that would be wrong is a
//! `SIGTERM` into somebody else's harness.
//!
//! This is the rule the type system enforces rather than the code: [`Command::SignalAgent`]
//! carries an `AttributedProcess`, which cannot be constructed outside `agentlemancer-core`, so there
//! is no expressible `plan` that signals anything else. The tests assert the refusal in every
//! ambiguous shape; the compiler asserts that no fourth shape exists.
//!
//! **Third: a live Card is confirmed**, keyed on [`CardState::is_alive`] exactly as Rule B is —
//! so `Unknown`, a Session we could not rule out as live, is asked about rather than assumed
//! anything.
//!
//! | State | `agent` | `confirmed: false` | `confirmed: true` |
//! |---|---|---|---|
//! | `Dead` | always `None` | `NothingToSlay` | `NothingToSlay` |
//! | alive | `None` | `NoAttributableProcess` | `NoAttributableProcess` |
//! | alive | `Some` | [`Planned::NeedsConfirm`] | `Do` |
//!
//! The refusals are checked **before** the question, the same ordering Rule B uses: nobody is
//! asked to confirm an action that was never going to happen.
//!
//! What Slay is not: it does not close the pane, does not untrack the Card (that is Bury), and
//! never escalates to `SIGKILL` — the port's contract forbids a second signal, so an agent that
//! declines to exit simply keeps running and the next tick says so (ADR-0004).
//!
//! # Rule B — Bury
//!
//! Bury untracks a Card and touches the Session in no way whatsoever: the only `Command` it
//! ever emits is a [`Command::SaveTracking`] whose sole change is moving the `CardId` from
//! `tracked` into `buried`. Aliases, Crypt order, and card order are left standing, so
//! tracking the Session again restores exactly what the user had, and the Session itself stays
//! in the **Catalog** — Bury is reversible by construction (CONTEXT.md "Bury").
//!
//! Confirmation keys on [`CardState::is_alive`], which already rules that `Unknown` counts as
//! alive: a Session we could not rule out as live is asked about, never assumed dead.
//!
//! | State | `confirmed: false` | `confirmed: true` |
//! |---|---|---|
//! | `Dead` | `Do` | `Do` |
//! | `Busy` / `Waiting` / `Idle` / `Unknown` | [`Planned::NeedsConfirm`] | `Do` |
//!
//! The [`Confirmation`] carries the exact `Intent` to hand back — the same Bury with
//! `confirmed: true` — so the confirm path cannot drift from the refused one.
//!
//! A Card the record does not hold as tracked — most often one already buried — is
//! [`RefusalReason::NotRaised`], checked *before* any question is asked so the user is never
//! asked something whose answer changes nothing. Same ruling as Rules K and C: a `SaveTracking`
//! that rewrites the record byte-for-byte would be announced as an action that did something.
//!
//! # Rule K — Raise
//!
//! Gives a Session a Card: one [`Command::SaveTracking`] that inserts the id into `tracked`
//! and removes it from `buried`, so raising a buried Session un-buries it and its Card
//! reappears. Nothing else is touched, and an alias set before burial survives.
//!
//! A Session that is already Raised and not buried is
//! [`RefusalReason::AlreadyRaised`], not an empty `Do`. An empty `Do` would be reported as a
//! successful action that changed nothing — a silent no-op dressed as success (No Silent
//! Failures). The refusal makes it visible and says why.
//!
//! # Rule N — Rename
//!
//! Two `Command`s, always both, always in this order:
//!
//! 1. [`Command::SaveTracking`] recording the alias — **verbatim**, no trimming, no
//!    normalization: what the user typed is what the Card shows.
//! 2. [`Command::RenameNative`] asking the owning harness to follow.
//!
//! The order is contract, not incident: the local alias must be durable before agentlemancer writes
//! into another harness's store, so a failed write-through can never cost the user the rename
//! they asked for (CONTEXT.md "Rename"; Blast Radius).
//!
//! `plan` emits `RenameNative` for **every** harness and never predicts which ones support it:
//! capability lives behind the `HarnessAdapter` seam, and a guess here would either skip a
//! write-through that would have worked or claim one that never happened. `RenameError::Unsupported`
//! and `RenameError::NotYetImplemented` are ordinary outcomes the shell reports.
//!
//! The one alias `plan` refuses is a blank one ([`RefusalReason::BlankAlias`], whitespace
//! included): it would hide the Session's native title behind nothing *and* write an empty
//! title into the harness's own store. Refusing is the only decision here that inspects the
//! alias at all — a non-blank alias is never edited.
//!
//! # Rule F — `SetFold`
//!
//! One **Fold** (`ADR-0037`, CONTEXT.md): a project, a worktree or a Lineage head opened or
//! closed. A fold is a persisted user choice, not view state (`UiState` holds
//! the ephemeral things, `TrackingState` the chosen ones), so the UI cannot write it and `plan`
//! must: one [`Command::SaveTracking`] whose only change is the fold's own entry — a Crypt in
//! `collapsed` (folded = present), a Chamber in `folded_chambers` (folded = present), a head Card
//! in `lineage_expanded` (folded = **absent**). [`TrackingState::is_folded`] reads the three
//! polarities; this rule writes them.
//!
//! - A fold whose row this tick does not draw is refused: [`RefusalReason::UnknownCrypt`],
//!   [`RefusalReason::UnknownChamber`] or [`RefusalReason::UnknownCard`] — the honest answer for
//!   an id that came from a stale frame. Drawn projects need no Card history (`ADR-0031`: an
//!   added or sticky project may never have held a Card), so `group_order` is not consulted.
//! - A Lineage head with nothing folded behind it is [`RefusalReason::NothingFolded`]. There is
//!   no arrow on screen to have invited the keystroke, and a fold entry for a Card with no fold
//!   would outlive the reason it was made. `plan` never asks *why* something is folded;
//!   `reconcile` Rule Ln already decided that.
//! - A fold already in the requested state is [`RefusalReason::FoldUnchanged`], **not** an
//!   empty `Do` — the same never-a-silent-no-op ruling as Rule K's `AlreadyRaised`, and for the
//!   same reason: a `SaveTracking` that rewrites the file byte-for-byte would be reported as an
//!   action that did something. A request computed from the current state (a key) never
//!   reaches this branch; one retained from an earlier drawn frame (a second click queued
//!   against the same frame) does, and learns the state already holds.
//! - Folding a Chamber whose path is not UTF-8 is [`RefusalReason::FoldUnsavable`] (R8):
//!   `state.json` spells a path as a string, so recording it would fail every later save. The
//!   store is never asked.
//!
//! # Rule Z — Zoom
//!
//! `z` zooms agentlemancer's **own** pane to its whole tab, or back (`ADR-0033`). [`Intent::Zoom`]
//! carries nothing; the whole input is [`PlanFacts::own_pane`], the shell's fresh reading of
//! `$WEZTERM_PANE` in the latest accepted tick:
//!
//! | [`OwnPaneFact`] | Outcome |
//! |---|---|
//! | `Observed { zoomed: false }` | [`Command::SetZoom`] with [`Zoom::In`](crate::ports::Zoom::In) |
//! | `Observed { zoomed: true }` | [`Command::SetZoom`] with [`Zoom::Out`](crate::ports::Zoom::Out) |
//! | `Stale { age }` (accepted [`FRESH_TICK_MILLIS`] or more ago) | [`RefusalReason::OwnPaneStale`] |
//! | `Unobserved { pane }` | [`RefusalReason::OwnPaneUnobserved`] |
//! | `NotInWezterm` | [`RefusalReason::NotInsideWezterm`] |
//!
//! Absolute, never a toggle (R1): a direction read one tick late asks for the state the
//! pane is already in, which is a no-op rather than an inversion. The target is an
//! [`OwnPane`](crate::ports::OwnPane), minted here and nowhere else (R2). Zoom is
//! observed every tick and never remembered: nothing is written.
//!
//! # What `plan` never does
//!
//! - Never emits a `Command` naming a pane that is not on the Card the `Intent` named, in this
//!   tick's `Derived` (type-enforced by `VerifiedPane`, asserted in tests as discipline).
//! - Never emits a `Command::SignalAgent` naming a process that is not on the Card the `Intent`
//!   named, in this tick's `Derived` — and cannot emit one naming a pid nobody attributed at
//!   all, because `AttributedProcess` has no public constructor (Rule X).
//! - Never substitutes a [`Placement`]: the one the `Intent` carried is the one the `Command`
//!   gets, unexamined.
//! - Never mutates its inputs; the `TrackingState` it was handed is unchanged on return.
//! - Never performs I/O, reads a clock, or consults anything but its four arguments.
//! - Never returns an error, and never refuses with prose alone: every [`RefusalReason`] and
//!   [`ConfirmationReason`] carries the facts it rests on as data, so the UI renders them and an
//!   agent reading a report can act on them (Errors Are Written for Agents).
//!
//! # Shapes that differ from ADR-0003's first design
//!
//! - `Command::Spawn` carries a core-owned [`SpawnRequest`] (harness + `cwd` + [`SpawnKind`])
//!   rather than `ports::SpawnSpec`. `SpawnSpec` holds an [`Argv`](crate::ports::Argv), and only
//!   an `HarnessAdapter` can build one (`resume_argv` / `summon_argv`) — the pure core must
//!   never learn a harness's command lines. The shell maps `SpawnRequest` to `SpawnSpec` by
//!   asking the named harness's adapter, which is the same "core decides, shell renders the
//!   mechanism" split `RenameNative` already uses.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::domain::{
    AttributedProcess, Card, CardId, CardState, ChamberId, CryptId, DetachedHeadFacts, Fold,
    HarnessKind, PaneId, Placement, SessionId, Standing, TrackingState, VerifiedPane,
    WorktreeTarget, session_reference,
};
use crate::lexicon::Words;
use crate::reconcile::Derived;

/// The user's actions, in CONTEXT.md's vocabulary verbatim.
///
/// Produced by the UI from a keystroke, consumed by [`plan`], and echoed back inside a
/// [`Refusal`] or [`Confirmation`] so an outcome is self-describing. Owned data throughout:
/// an `Intent` outlives the frame that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Start a brand-new Session in `folder` with `harness`.
    Summon {
        /// Which Harness to start.
        harness: HarnessKind,
        /// The folder to start it in, exactly as the user chose it — `plan` never rewrites it.
        folder: PathBuf,
        /// Where the new pane lands. Passed through untouched.
        placement: Placement,
    },
    /// Bring a `Dead` Card back to life by resuming its Session in a new pane.
    Resurrect {
        /// The Card to resurrect. Must be in this tick's [`Derived`] and `Dead`.
        card: CardId,
        /// Where the resumed pane lands. Passed through untouched.
        placement: Placement,
        /// Whether the user has already answered a [`Confirmation`] for this exact action.
        /// `false` from a keystroke; the UI re-submits [`Confirmation::on_confirm`] verbatim.
        /// Only ever consulted for a [`CardLineage::superseded`](crate::domain::CardLineage::superseded)
        /// Card — an ordinary Resurrect never asks (Rule R, `ADR-0012`).
        confirmed: bool,
    },
    /// Focus a live Card's pane.
    Jump {
        /// The Card whose pane to focus. Must be in this tick's [`Derived`].
        card: CardId,
    },
    /// Move a living Card's pane to the necromancer — one pty, moved, never copied.
    Call {
        /// The Card whose pane to move. Must be in this tick's [`Derived`], and alive.
        card: CardId,
        /// Where the moved pane lands. Passed through untouched.
        placement: Placement,
    },
    /// Ask a living Card's agent process to end, gracefully.
    Slay {
        /// The Card whose agent to ask. Must be in this tick's [`Derived`], alive, and carrying
        /// an [`AttributedProcess`] — `reconcile` Rule P.
        card: CardId,
        /// Whether the user has already answered a [`Confirmation`] for this exact action.
        /// `false` from a keystroke; the UI re-submits [`Confirmation::on_confirm`] verbatim.
        confirmed: bool,
    },
    /// Untrack a Card, hiding it from the sidebar without touching the Session.
    ///
    /// Asks nothing (`ADR-0020`, D1): Bury was always reversible — a buried Session stays in
    /// the Catalog and a Finder `enter` Raises it again — so a confirmation only ever bought
    /// *surprise*, and the footer's undo offer (`Intent::Undo`) buys that better.
    Bury {
        /// The Card to bury. Must be in this tick's [`Derived`].
        card: CardId,
    },
    /// Restore the Card the previous successful Bury untracked — one step, in memory
    /// (`ADR-0020`, D3). Refused when there is nothing to restore: no Bury this process has
    /// seen, a slot already spent by an earlier `Undo`, or a standing that moved on since (the
    /// Card was Raised from the Finder, or the tracking store changed underneath).
    ///
    /// **`candidate` travels on the `Intent` itself, not on [`PlanFacts`].** The shell's own
    /// one-step undo memory (`Shell::undo`, an `UndoCandidate`, in `agentlemancer`) is private,
    /// per-process state that only the shell holds — unlike every other fact `PlanFacts` carries,
    /// which describes something the *tick itself* observed. A keystroke in `agentlemancer-ui`
    /// cannot know this value, so it is always constructed with `candidate: None`; `Shell::act`
    /// rebuilds the `Intent` with its own `self.undo`'s current value immediately before calling
    /// `plan` — the same "re-derive fresh, never trust what the caller already assembled"
    /// discipline D6 uses for `Intent::ArchiveWorktree`, applied here to keep this one Intent's
    /// own payload as the single source of truth `plan_undo` reads, rather than growing
    /// `PlanFacts` with a field only this one Intent variant is ever allowed to touch.
    Undo {
        /// The shell's current undo slot, translated to what `plan_undo` needs to check it
        /// against — `None` when there is nothing to restore, or when the UI constructed this
        /// `Intent` and has not yet been enriched by the shell.
        candidate: Option<UndoCandidate>,
    },
    /// Remove the linked-worktree chamber a Bury just emptied (`ADR-0020`, D4-D11) — one of
    /// agentlemancer's four git writes (`ADR-0020`, `ADR-0042`, `ADR-0043`, `ADR-0056`). Submitted only by the
    /// shell's own footer offer, never typed by a user: `d` and `gentle worktree remove` are
    /// [`Self::RemoveWorktree`] (`ADR-0043`), and every field here is re-derived and re-probed
    /// fresh before anything runs (D6).
    ArchiveWorktree {
        /// The chamber's own folder, as it stood when the offer was raised. Identity, not
        /// trust: `plan` re-derives the chamber from this tick's own facts before minting a
        /// [`crate::domain::WorktreeTarget`], and refuses rather than acting on a stale one.
        folder: PathBuf,
        /// D10's gate, freshly probed — **not** carried on [`PlanFacts`], for the same reason
        /// [`Self::Undo`]'s `candidate` is not: `Shell::act` always overwrites this field with a
        /// brand-new probe immediately before calling `plan`, both when the offer is first
        /// raised and again at the confirmed seam (D10's "the gate runs again" requirement) —
        /// carrying it on the `Intent` itself makes "which probe answered this decision"
        /// unambiguous in a way a shared, all-Intents struct field could not.
        detached_head: Option<DetachedHeadFacts>,
        /// D6's own minting witness, freshly observed — the exact same "never trust the offer,
        /// re-derive fresh" discipline as `detached_head` above, closing a gap found live on
        /// this tree in 2026-08 (`F14-I2`): [`PlanFacts::repo_root`] alone
        /// names *a* repository root reachable by walking up from any directory inside it, which
        /// is true of an ordinary subdirectory of the main checkout just as much as of a linked
        /// worktree's own toplevel — it cannot, by itself, prove `folder` **is** a worktree's
        /// toplevel rather than merely *inside* one. `Shell::enrich` attaches this tick's own
        /// `git rev-parse --show-toplevel` answer for `folder` (`None` when the probe could not
        /// answer at all); `plan_archive_worktree` refuses `ArchiveRefusal::NoLongerLinkedWorktree`
        /// unless this equals `folder` exactly, and only then attempts
        /// `crate::domain::WorktreeTarget::mint` — which still separately refuses the main
        /// checkout (`root == toplevel`, D11) even when this check passes.
        toplevel: Option<PathBuf>,
    },
    /// Remove a linked worktree on request — `d` or `gentle worktree remove` (`ADR-0043`). Every fact
    /// is observed fresh before `plan` runs (`facts`, attached by the shell at the key and again
    /// at the dialog's Yes, or by the CLI); `plan` refuses on `None`.
    RemoveWorktree {
        /// The worktree's own folder.
        folder: PathBuf,
        /// The fresh facts the removal is decided from.
        facts: Option<Box<crate::worktree_remove::RemovalFacts>>,
        /// The key, the dialog's Yes, or the CLI.
        answer: crate::worktree_remove::RemoveAnswer,
    },
    /// `d`'s forced deletion of a worktree git refused (`ADR-0055`): the typed confirmation
    /// submitted over the memory-only offer. Every fresh fact is attached by the shell from the
    /// offer's own minted target at submission (`facts`, `loss`, `locked`); `plan` refuses on a
    /// missing one.
    ForceRemoveWorktree {
        /// The offer a completed refusal armed.
        offer: Box<crate::worktree_remove::ForceOffer>,
        /// What the operator typed, compared byte for byte with the offer's basename.
        typed: String,
        /// The fresh facts the removal is decided from again.
        facts: Option<Box<crate::worktree_remove::RemovalFacts>>,
        /// What the worktree holds now.
        loss: Option<Box<crate::worktree_remove::LossReading>>,
        /// The lock the fresh listing shows.
        locked: Option<crate::worktree_remove::LockReading>,
    },
    /// Give a Session a Card — the explicit half of Raise, chosen from the **Catalog**.
    ///
    /// The field is named for what it identifies: a Session, harness-qualified. It is a
    /// `CardId` because that is the only way to name a Session unambiguously, not because a
    /// Card exists yet.
    Raise {
        /// The Session to raise. Need not be in this tick's [`Derived`] — that is the point.
        session: CardId,
    },
    /// Give a Card a local alias, shown in place of the Session's native title.
    Rename {
        /// The Card to rename. Must be in this tick's [`Derived`].
        card: CardId,
        /// The alias, recorded verbatim. Refused only when blank.
        alias: String,
    },
    /// Open or close one **Fold** (`ADR-0037`): a project, a worktree, or a head Card's
    /// **Lineage** (CONTEXT.md). A persisted user choice, so only `plan` may write it (Rule F).
    ///
    /// Absolute, not a toggle: the UI states the fold it wants, so re-sending after a reload
    /// cannot flip it the wrong way. Asking for the state a fold is already in is refused rather
    /// than silently written.
    SetFold {
        /// The fold. Its row must be drawn in this tick's [`Derived`].
        fold: Fold,
        /// `true` to fold it (collapse the project, fold the worktree, hide the Lineage's
        /// ancestors), `false` to open it.
        folded: bool,
    },
    /// Add a project (`gentle project add`, `ADR-0031`): it is known whether or not a Card is in it.
    /// The shell resolves the path to its project first; `plan` records exactly that identity.
    AddCrypt {
        /// The project's identity (a repository root, a bare hub's path, or a folder).
        crypt: CryptId,
    },
    /// Hide a project (`gentle project hide`, the header key): drawn only while a living agent is in
    /// it (V8). `(no folder)` cannot be hidden ([`RefusalReason::CannotHideNoFolder`]).
    HideCrypt {
        /// The project's identity.
        crypt: CryptId,
    },
    /// Unhide a project (`gentle project unhide`, the Finder).
    UnhideCrypt {
        /// The project's identity.
        crypt: CryptId,
    },
    /// Go to a worktree (`ADR-0031`): to one of its places, or a new shell at its
    /// folder. The UI decides 0/1/≥2 places from the `Derived` on screen and always sends an
    /// explicit choice (F-14); `plan` revalidates it against this tick.
    GoToChamber {
        /// The worktree row.
        chamber: ChamberId,
        /// Where to go.
        choice: GoChoice,
    },
    /// Zoom agentlemancer's own pane to its whole tab, or back (`z`, `ADR-0033`, Rule Z). No payload:
    /// the direction is this tick's, read from [`PlanFacts::own_pane`], never the keystroke's —
    /// so the key cannot carry a stale one (R1).
    Zoom,
    /// Summon a fresh Session landing with a worktree (L7, `ADR-0044`, Rule Sl): a new tab at its
    /// folder, or a split beside one of its places. Never a cast, never the Portal.
    SummonWithChamber {
        /// Which Harness to start.
        harness: HarnessKind,
        /// The worktree; its folder is the Session's cwd.
        chamber: ChamberId,
        /// The new tab's title, when it lands in one.
        title: Option<crate::domain::InertText>,
        /// Where it lands.
        landing: LandingChoice,
    },
    /// Sweep a project's worktrees (`R`, `ADR-0045`, Rule Sw): `Ask` raises the one question over
    /// the checked rows, `Yes` starts the run. No gate runs here: every row is decided by Rule Rw
    /// at its own turn, on facts read then.
    Sweep {
        /// The project the rows belong to.
        crypt: CryptId,
        /// The checked rows, in the project's row order.
        picks: Vec<SweepPick>,
        /// The question or its answer.
        answer: SweepAnswer,
    },
}

/// One checked row of a sweep, as its Yes carries it (`ADR-0045`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SweepPick {
    /// The worktree.
    pub folder: PathBuf,
    /// Its branch choice from the survey (`Checked` only when proven, L8).
    pub choice: crate::worktree_remove::BranchChoice,
    /// The survey's open panes, for the question.
    pub open_panes: (usize, Vec<String>),
    /// The survey's Bury count, for the question.
    pub buried: usize,
}

/// The sweep's question or its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SweepAnswer {
    /// Raise the question.
    Ask,
    /// Run the sweep.
    Yes,
}

/// Where [`Intent::GoToChamber`] goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoChoice {
    /// One of the worktree's places: activated, or Called when it is parked.
    Place(PaneId),
    /// A new tab running the terminal's default program at the worktree's folder.
    NewTab,
    /// The same, into the Portal.
    InPortal,
}

/// Where [`Intent::SummonWithChamber`] lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LandingChoice {
    /// A new tab at the worktree's folder (no place).
    NewTab,
    /// A split beside this place, in its tab.
    Beside(PaneId),
}

/// The root of the repository a folder belongs to — the Resurrect fallback target for a folder
/// that is gone (CONTEXT.md "Resurrect"), and [`PlanFacts::repo_root`]'s own type.
///
/// Three states rather than `Option<PathBuf>` (M6):
/// the old `None` flattened "not a repository", "the repository root is gone too", and "the probe
/// errored" into one shape, so [`RefusalReason::ResurrectionFolderGone`] stated a fact — the
/// folder is simply outside any repository — the shell had never actually established when the
/// true story was a `git` probe failing partway up the ancestor walk. `plan` still treats
/// [`Self::NotARepository`] and [`Self::Unknown`] identically (both refuse the same way, with the
/// same words — nothing rendered changes), but the two are no longer the same *fact*.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepoRoot {
    /// The folder itself, or a surviving ancestor, is a git repository at this root.
    Root(PathBuf),
    /// Every ancestor the shell could examine definitively answered "not a repository here".
    NotARepository,
    /// At least one ancestor's probe could not answer at all, and no ancestor answered `Root`
    /// first — distinct from [`Self::NotARepository`], which is a claim actually earned.
    Unknown,
}

/// The filesystem facts `plan` needs but must not go and get — planning stays pure, so the
/// shell stats and hands the answers in (`ADR-0003`).
///
/// **`folder`, `folder_exists` and `repo_root` describe the folder the `Intent` concerns**, and
/// nothing else: the chosen folder for [`Intent::Summon`], the Card's own folder for
/// [`Intent::Resurrect`]. `plan` cannot go and stat the *right* one itself — planning stays pure
/// — but with `folder` carried alongside the answers it no longer has to trust that the shell
/// examined it: `plan_summon` and `plan_resurrect` both compare `folder` against the
/// `Intent`'s own folder before reading `folder_exists`/`repo_root` at all, and a mismatch is
/// treated exactly like `folder_exists: false` — refused, never silently paired with facts about
/// a different folder (M6). The failure direction this closes is a *future* one: a refactor that
/// hoists the shell's stat out of the per-keystroke path — the obvious optimisation, since it
/// touches the filesystem on every action — and ends up racing two Cards' facts together would
/// have compiled and passed every test that predates this field.
///
/// Ignored entirely by [`Intent::Jump`], [`Intent::Call`], [`Intent::Slay`],
/// [`Intent::Bury`], [`Intent::Undo`], [`Intent::Raise`], [`Intent::Rename`], and
/// [`Intent::SetFold`], which concern no folder; any value may be passed for them.
///
/// The folder facts are of the moment they were taken and may be false by the time the mux acts —
/// that race is inherent (ADR-0001) and is surfaced as the action's outcome, never pre-empted.
///
/// **[`Intent::ArchiveWorktree`] alone reads [`Self::repo_root`] under a stricter promise**
/// (`ADR-0020`, D6): the shell populates [`RepoRoot::Root`] here only once it has *just*
/// reconfirmed `folder` is still a linked worktree's own toplevel — never merely "some
/// directory inside a repository", which is all this field means for every other `Intent`.
/// `NotARepository`/`Unknown` both refuse alike there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanFacts {
    /// The folder `folder_exists` and `repo_root` are about — `plan`'s own cross-check target,
    /// compared against the `Intent`'s folder before either is trusted (M6). `PathBuf::new()` for
    /// an `Intent` these facts are irrelevant to; never compared for those.
    pub folder: PathBuf,
    /// `true` **iff the shell positively confirmed** the folder exists.
    ///
    /// `false` therefore means "not confirmed": gone, or impossible to examine. The refusals
    /// built from it say exactly that rather than claiming deletion, because a failed stat is
    /// not a deletion (No Silent Failures).
    pub folder_exists: bool,
    /// The root of the repository that folder belongs to, when the shell could determine one —
    /// see [`RepoRoot`].
    pub repo_root: RepoRoot,
    /// How long ago agentlemancer itself started a pane for **this `Intent`'s Card** — the age of a
    /// *fresh* [`SpawnReceipt`](crate::ports::SpawnReceipt), in milliseconds — or `None` when
    /// there is no such receipt (`ADR-0007`).
    ///
    /// The shell computes it with [`SpawnReceipt::is_fresh`](crate::ports::SpawnReceipt::is_fresh)
    /// against its own clock, so this field and `reconcile`'s
    /// [`StateReason::JustSpawned`](crate::domain::StateReason::JustSpawned) can never disagree
    /// about whether the same receipt is live.
    ///
    /// **Read directly here rather than inferred from the Card's state, and that is the point.**
    /// A keystroke is planned against a `Derived` that is up to one tick old, so a receipt minted
    /// a hundred milliseconds ago cannot be in it. This field is what makes the *second press*
    /// safe rather than the second tick — which is why the shell must rebuild `PlanFacts` at every
    /// single action and may never cache it.
    ///
    /// Concerns [`Intent::Resurrect`] and [`Intent::Call`] — the two halves of the come-here
    /// gesture — and is ignored by every other `Intent`, for which any value may be passed.
    pub just_spawned: Option<i64>,
    /// The pane a **cast** is aimed at, as this tick observed it — `None` for every `Intent`
    /// whose placement is not [`Placement::AtPane`] (`ADR-0017`).
    ///
    /// Two facts, and only two, because a placement can carry neither:
    ///
    /// 1. **That the pane was observed at all.** `None` beside an `AtPane` placement, or a
    ///    a [`crate::target::TargetFacts`] naming a different pane, is
    ///    [`RefusalReason::TargetUnobserved`] — the same M6 cross-check `folder` performs, for
    ///    the same reason: a caller who assembled the two separately could aim one keystroke's
    ///    Card at another keystroke's pane.
    /// 2. **The pane's own `cwd`**, which is where a gone-folder Claude Code Session opens when
    ///    it is cast (`ADR-0017`, "Gone-folder Resurrect is split-light").
    ///
    /// **Whether the pane may be *taken* is not decided here.** That is
    /// [`crate::target::eligibility`], answered before the `Intent` exists, because it is a fact
    /// about a pane and every `Intent` is a decision about a Card — the boundary `ADR-0005` drew
    /// for the Portal. `plan` reading it would put the same rule in two places.
    pub target: Option<crate::target::TargetFacts>,
    /// Every Raised Card's **linked** worktree this tick, keyed by [`CardId`]: Rule G's own
    /// ownership restricted to linked worktrees
    /// ([`crate::reconcile::Derived::linked_chamber_of`]), so the main checkout — a row of its
    /// own since `ADR-0031` — is never in it and never offered for removal.
    ///
    /// The one channel [`Intent::ArchiveWorktree`]'s repopulation check (`ADR-0020`, D5) has to
    /// the worktree's true identity: `WorktreeBadge` stays display and search data only. Empty
    /// for every `Intent` but [`Intent::ArchiveWorktree`], which is the only one that reads it.
    pub chamber_of: std::collections::BTreeMap<CardId, ChamberId>,
    /// agentlemancer's own pane as the latest accepted tick saw it, and how old that tick is — the
    /// whole of [`Intent::Zoom`]'s input (Rule Z). Built by the shell at every action with
    /// [`OwnPaneFact::observe`]; ignored by every other `Intent`, for which any value may be
    /// passed ([`OwnPaneFact::NotInWezterm`] by convention).
    pub own_pane: OwnPaneFact,
}

/// How old a tick may be, in milliseconds since the shell accepted it, before a direction read
/// from it is no longer acted on — R30's freshness bound, shared by zoom and the cockpit
/// preview. A tick accepted this long ago or longer is stale.
pub const FRESH_TICK_MILLIS: u64 = 2_500;

/// What the shell knows of agentlemancer's **own** pane at the moment of an action, for
/// [`Intent::Zoom`] (Rule Z).
///
/// Four answers, because `plan` must act only on a fresh observation of exactly that pane: an
/// absent `$WEZTERM_PANE`, a list that lacks the pane, and a list too old to trust are three
/// different refusals, each carried as data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnPaneFact {
    /// The latest accepted tick lists the pane, and was accepted less than
    /// [`FRESH_TICK_MILLIS`] ago.
    Observed {
        /// The pane `$WEZTERM_PANE` names.
        pane: PaneId,
        /// That tick's `is_zoomed` for it.
        zoomed: bool,
    },
    /// The latest accepted tick lists the pane, but was accepted [`FRESH_TICK_MILLIS`] or more
    /// ago: its `is_zoomed` is not acted on.
    Stale {
        /// The pane `$WEZTERM_PANE` names.
        pane: PaneId,
        /// Milliseconds since that tick was accepted.
        age: u64,
    },
    /// `$WEZTERM_PANE` names a pane the latest accepted tick does not list — or no tick the
    /// shell can date has been accepted yet.
    Unobserved {
        /// The pane `$WEZTERM_PANE` names.
        pane: PaneId,
    },
    /// No `$WEZTERM_PANE`: agentlemancer is not running inside `WezTerm`, and has no pane to zoom.
    NotInWezterm,
}

impl OwnPaneFact {
    /// The fact, from the shell's own record: `own` is `$WEZTERM_PANE`, `panes` the latest
    /// accepted tick's list, and `age` the milliseconds since that tick was accepted (`None` when
    /// no accepted tick can be dated — an observation of unknown age is not one to act on, so it
    /// reads as [`Self::Unobserved`]).
    ///
    /// Pure, so the bound is decided in one place and the shell only reads its clock.
    #[must_use]
    pub fn observe(
        own: Option<PaneId>,
        panes: &[crate::ports::PaneObservation],
        age: Option<u64>,
    ) -> Self {
        let Some(pane) = own else {
            return Self::NotInWezterm;
        };
        let listed = panes.iter().find(|observed| observed.pane == pane);
        match (listed, age) {
            (Some(observed), Some(age)) if age < FRESH_TICK_MILLIS => Self::Observed {
                pane,
                zoomed: observed.is_zoomed,
            },
            (Some(_), Some(age)) => Self::Stale { pane, age },
            (Some(_), None) | (None, _) => Self::Unobserved { pane },
        }
    }
}

/// The shell's record of the latest successfully persisted Bury or header-key project hide, for
/// [`Intent::Undo`] (`ADR-0020`, D3; `ADR-0031`, R3).
///
/// Lives only in the shell's own memory — never in `state.json` (each replaces one entry;
/// undoing it just replaces that entry back, so nothing new needs to survive a restart) — and is
/// handed to `plan` as one more tick fact, never derived here: whether the write *completed* is a
/// fact about what actually got written, which only the shell's own execution seam can know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoCandidate {
    /// The latest successful Bury.
    Bury {
        /// The Card the latest successful Bury untracked.
        card: CardId,
        /// Its `Standing` immediately before that Bury — what `u` restores.
        previous: Standing,
        /// The `Standing` that Bury actually wrote. `plan_undo` refuses, rather than overwriting a
        /// newer choice, when `tracking`'s current standing for `card` no longer equals this —
        /// the Card was Raised again from the Finder, or the store changed underneath (D3).
        set_to: Standing,
    },
    /// The latest successful project hide from the header key (`ADR-0031`, R3). `gentle project
    /// hide` never fills the slot: it runs in another process, and `unhide` reverses it.
    HideCrypt {
        /// The project that was hidden. `plan_undo` refuses when it is no longer hidden.
        crypt: CryptId,
    },
}

/// What [`plan`] decided: act, ask, or explain — a total classification, and never an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Planned {
    /// Do these `Command`s, in this order — `first`, then `rest`. Never empty: an action that
    /// would change nothing is a [`Planned::Refuse`], so the shell never reports success for a
    /// no-op. The split is the type saying that (L3), in place of a `Vec<Command>` a caller
    /// could always hand an empty one — `execute_all`'s honest answer to that shape used to be a
    /// silent no-op, a failure direction this variant now rules out at the call site rather than
    /// documenting.
    Do(Command, Vec<Command>),
    /// The action needs an answer first — burying a Card that is not `Dead` (Rule B), or
    /// Slaying one at all (Rule X). The UI asks, and on agreement re-submits
    /// [`Confirmation::on_confirm`] to `plan`.
    NeedsConfirm(Confirmation),
    /// The action cannot be taken, with the reason as data for honest display.
    Refuse(Refusal),
}

/// A side effect as data; the shell's `execute` interprets it and reports exactly one outcome.
///
/// Closed enum, matched exhaustively at the seam: a new kind of effect must be weighed
/// everywhere it could occur.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Start a new pane (Summon, or Resurrect's resume) as described.
    Spawn(SpawnRequest),
    /// Focus a pane verified in this tick — the only pane an action may target.
    Activate(VerifiedPane),
    /// Move a pane verified in this tick to a placement (Call). The pane keeps its process and
    /// its scrollback: this is a move, not a re-spawn.
    MovePane {
        /// The pane to move — verified in this tick, like every action target.
        pane: VerifiedPane,
        /// Where it goes.
        placement: Placement,
    },
    /// Ask one attributed agent process to end (Slay): `SIGTERM`, once, to exactly this pid.
    ///
    /// The payload is an [`AttributedProcess`] rather than a `Pid` on purpose, and it is the
    /// whole safety argument: no code outside `agentlemancer-core` can build one, and inside it only
    /// `reconcile`'s Rule P does — so "signal an arbitrary pid" is not a `Command` that can be
    /// written down.
    SignalAgent {
        /// The process this tick proved is the named Card's own Harness.
        process: AttributedProcess,
    },
    /// Persist the user's tracking choices as `plan` edited them. The whole value, not a
    /// delta: the store's write is atomic and last-write-wins, so a partial update has no
    /// meaning.
    SaveTracking(TrackingState),
    /// Ask the owning Harness to follow a rename in its own store. Best-effort and
    /// user-triggered; the local alias is already saved by the `SaveTracking` that precedes it.
    RenameNative {
        /// The Card whose Session is being renamed — harness-qualified, so the shell asks the
        /// right adapter.
        card: CardId,
        /// The title to write through, identical to the alias just recorded.
        title: String,
    },
    /// Delete a linked git worktree, plainly: `git worktree remove <path>`, never `-f`
    /// (`ADR-0020`, D9) — `ADR-0020`'s offer after a Bury. One of agentlemancer's four git writes:
    /// the others are `WorktreeCreator::create` (`ADR-0042`), `BranchDeleter::delete`
    /// (`ADR-0043`) and `WorktreePruner::prune` (`ADR-0056`).
    ///
    /// The payload is a [`crate::domain::WorktreeTarget`] rather than a `PathBuf`, and that is
    /// the whole safety argument, exactly as [`Self::SignalAgent`]'s doc states for its own
    /// payload: no code outside `agentlemancer-core` can build one, and inside it only
    /// `plan_archive_worktree` does, from a chamber this tick's own facts just re-derived —
    /// so "delete a repository" is not a sentence this `Command` can write down (D6). Never the
    /// branch, never the main checkout (D11).
    RemoveWorktree {
        /// The worktree this tick proved is still a linked worktree, still empty of Raised
        /// Cards, and still safe to remove.
        target: WorktreeTarget,
    },
    /// The removal the operator asked for — `d`'s Yes or `gentle worktree remove` (`ADR-0043`) —
    /// with its branch step and its Bury, carried out in order by the binary's
    /// `removal::carry_out`: one command, because the later steps run only when the world shows
    /// the worktree gone, and a batch runs every command even after a failure.
    ///
    /// The payload is minted only by Rule Rw, from facts observed fresh, so neither "delete a
    /// repository" nor "delete an unproven branch" is a sentence this `Command` can write down.
    RemoveRequestedWorktree {
        /// The removal.
        removal: Box<crate::worktree_remove::WorktreeRemoval>,
    },
    /// The forced deletion the operator typed the name for (`ADR-0055`): the same steps as
    /// [`Self::RemoveRequestedWorktree`] with the one `--force`, carried out by the binary's
    /// `removal::carry_out_forced`. The payload is the capability: minted only by `plan`'s
    /// `Intent::ForceRemoveWorktree` arm, after the exact name and every fresh gate.
    ForceRemoveWorktree {
        /// The capability.
        force: Box<crate::worktree_remove::ConfirmedForce>,
    },
    /// Open a new pane running the terminal's default program at a worktree's folder
    /// ([`Intent::GoToChamber`], r2 F-8). No Harness, no Session and no spawn receipt.
    SpawnShell(ShellSpawnRequest),
    /// Zoom agentlemancer's own pane to its whole tab, or back ([`Intent::Zoom`], Rule Z). The pane
    /// is an [`OwnPane`](crate::ports::OwnPane), which only `plan` mints, from a fresh
    /// observation of `$WEZTERM_PANE` — never another pane.
    SetZoom {
        /// agentlemancer's own pane, observed this tick.
        pane: crate::ports::OwnPane,
        /// The absolute direction, the opposite of what that tick observed.
        zoom: crate::ports::Zoom,
    },
    /// A fresh Session landing with its worktree ([`Intent::SummonWithChamber`], Rule Sl): never
    /// a cast, never the Portal.
    SpawnLanding(LandingSpawn),
    /// Start a sweep (Rule Sw's Yes): taken by `Shell::act` before `execute`, which runs one row
    /// at a time off the UI thread (`ADR-0045`).
    StartSweep {
        /// The project.
        crypt: CryptId,
        /// The project's title, for the words.
        project: String,
        /// The checked rows, in run order.
        picks: Vec<SweepPick>,
    },
}

/// A shell opened at a folder ([`Command::SpawnShell`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSpawnRequest {
    /// The folder.
    pub cwd: PathBuf,
    /// Where the new pane goes.
    pub placement: ShellPlacement,
}

/// A fresh Session landing with its worktree ([`Command::SpawnLanding`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LandingSpawn {
    /// The Harness whose adapter builds the command line.
    pub harness: HarnessKind,
    /// The worktree's folder.
    pub cwd: PathBuf,
    /// Where the pane goes.
    pub at: LandingAt,
}

/// Where [`Command::SpawnLanding`]'s pane goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LandingAt {
    /// A new tab in agentlemancer's window, titled when `title` is `Some`.
    NewTab {
        /// The tab's title.
        title: Option<crate::domain::InertText>,
    },
    /// A split beside this place, verified this tick.
    Beside(VerifiedPane),
}

/// Where [`Command::SpawnShell`]'s pane goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellPlacement {
    /// A new tab in the necromancer's window.
    NewTab,
    /// Into the designated Portal, banishing its occupant.
    Portal,
}

/// Everything the shell needs to start a pane, in terms the pure core can hold.
///
/// Deliberately *not* `ports::SpawnSpec`: that type carries an `Argv`, which only an
/// `HarnessAdapter` can build. The core decides **which harness, where, and whether this
/// is a fresh Session or a resume**; the shell asks that harness's adapter for the command line
/// and assembles the `SpawnSpec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnRequest {
    /// The Harness to run — whose adapter the shell asks for the command line.
    pub harness: HarnessKind,
    /// The folder the pane starts in. For Resurrect this is already the fallback-resolved
    /// folder: the Session's own, or the repository root when that folder is gone.
    pub cwd: PathBuf,
    /// Whether this starts a fresh Session or resumes an existing one.
    pub kind: SpawnKind,
    /// Where the new pane lands, exactly as the `Intent` carried it — `plan` never substitutes
    /// a placement of its own.
    pub placement: Placement,
    /// The Session's **own** folder, when it is gone and this spawn is therefore opening
    /// somewhere else — `None` whenever [`Self::cwd`] *is* the folder the Session was started in,
    /// and always `None` for a fresh Session, which has no folder of its own yet (`ADR-0017`).
    ///
    /// Carried so the shell can say what happened without re-deriving it, and the two harnesses
    /// need different sentences for the same fact: for **Claude Code** the resume adopts its
    /// launch cwd, so [`Self::cwd`] becomes the Session's new home and the notice names it; for
    /// **opencode** the stored `directory` governs absolutely, so the Session opens **read-only**
    /// wherever it is launched and the notice says *that* instead. One field, because it is one
    /// fact — "the folder this Session remembers is not there" — and the difference is entirely
    /// in what is said about it.
    pub gone_folder: Option<PathBuf>,
}

impl SpawnRequest {
    /// The Card this request resumes, or `None` for a fresh Session whose id does not exist
    /// yet.
    ///
    /// The single place the harness and the Session are paired back into a `CardId`, so a
    /// reporting path cannot attribute a spawn to another harness's Card — the same reason
    /// `HarnessObservation::card_id` exists.
    #[must_use]
    pub fn resumed_card(&self) -> Option<CardId> {
        match &self.kind {
            SpawnKind::Fresh => None,
            SpawnKind::Resume { session } => Some(CardId {
                harness: self.harness,
                session: session.clone(),
            }),
        }
    }
}

/// Which of a Harness's two start mechanisms a [`SpawnRequest`] asks for.
///
/// "Resume" is the harness's own word for the machinery; "Resurrect" is the user's word for the
/// action that runs it (CONTEXT.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnKind {
    /// A brand-new Session (Summon). Its id is minted by the harness and learned from a later
    /// observation pass — agentlemancer never invents one.
    Fresh,
    /// The harness's own resume mechanism for an existing Session (Resurrect).
    Resume {
        /// The Session to resume, as its harness minted it.
        session: SessionId,
    },
}

/// A question the user must answer before the action is planned as `Do`.
///
/// Carries the exact `Intent` to re-submit rather than a description of it, so the confirmed
/// path cannot drift from the path that asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    /// The `Intent` to hand back to [`plan`] if the user agrees — the same action with
    /// `confirmed: true`. Re-submitting this value verbatim *is* the protocol.
    pub on_confirm: Intent,
    /// Why the answer is needed, as data.
    pub reason: ConfirmationReason,
    /// Which answer `enter` gives (`ADR-0020`, D8).
    ///
    /// A typed two-variant enum, never a bare `bool`: measured on the baseline, `enter`
    /// answered "confirm" unconditionally, which made "defaults to No" false the moment this
    /// arc needed a dialog that must not act by accident. [`ConfirmationReason::SlayLive`] and
    /// [`ConfirmationReason::ResurrectSuperseded`] both carry [`ConfirmationDefault::Yes`] —
    /// unchanged behaviour, byte-identical rendering and key handling — and the archive
    /// dialog alone carries [`ConfirmationDefault::No`].
    pub default: ConfirmationDefault,
}

/// Which answer a [`Confirmation`]'s `enter` gives (`ADR-0020`, D8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfirmationDefault {
    /// `enter` confirms, exactly as every confirmation behaved before this arc.
    Yes,
    /// `enter` closes the dialog without acting — the one place this program is about to
    /// destroy a directory, so an unthinking `enter` must not be a "yes".
    No,
}

/// Why an action needs confirmation, with the facts that make it need one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmationReason {
    /// Deleting the linked-worktree chamber a Bury just emptied (`ADR-0020`, D4-D11) — one of
    /// agentlemancer's four git writes (`ADR-0020`, `ADR-0042`, `ADR-0043`, `ADR-0056`), offered
    /// once, automatically, after the Bury of a Dead Card that emptied it (never asked
    /// pre-emptively, D13; `d`'s own dialog is [`Self::RemoveWorktree`]).
    ///
    /// **Byte-identical in both vocabularies, deliberately** (D7): the sentence names a
    /// filesystem fact — the worktree about to be destroyed — and that fact has no
    /// necromancer/plain pair of its own to translate through.
    ArchiveWorktree {
        /// The worktree's own basename, exactly as the chamber header draws it — never the
        /// full path, never the branch (D7's ruling: the dialog is minimal).
        worktree: String,
    },
    /// Removing a linked worktree the operator asked to remove — `d` (`ADR-0043`, L19, L22):
    /// the question, the branch line, the panes that stay and the Dead Cards Buried with it, one
    /// line each. Asked with [`ConfirmationDefault::No`].
    RemoveWorktree {
        /// The worktree's basename, as `ADR-0020` D7's dialog names it.
        worktree: String,
        /// The branch line; `None` for a detached `HEAD`.
        branch: Option<crate::worktree_remove::BranchLine>,
        /// How many panes are open in it, and their tabs' labels.
        open_panes: (usize, Vec<String>),
        /// How many Cards the removal Buries.
        buried: usize,
    },
    /// Slaying a Card — always, whatever its state, as long as there is a process to ask.
    ///
    /// Unlike [`Self::ArchiveWorktree`], this is not a question about surprise: ending somebody's
    /// running agent is irreversible in the way that matters (the work in flight is gone), so it
    /// is asked every single time (ADR-0004).
    SlayLive {
        /// The Card in question.
        card: CardId,
        /// The state it was found in, so the question says what is about to be interrupted.
        state: CardState,
        /// The process that will actually be signalled if the user confirms — carried for
        /// re-planning, not shown in the question's own text.
        ///
        /// **Deliberately absent from `Display`.** This is the pid *this tick's* Rule P attributed;
        /// the action re-plans fresh from the tick current when the user answers, which may mint a
        /// different pid (the agent restarted, or the observation simply changed). Printing this
        /// one would let the text the user consented to go stale between the question and the
        /// answer, and a pid is not something a user can meaningfully verify against their own
        /// process list anyway — the Card and Session names are. See
        /// `the_slay_confirmation_never_shows_a_pid_the_user_cannot_re_verify` for the case this
        /// documents.
        process: AttributedProcess,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Resurrecting a **Superseded** Card (CONTEXT.md "Superseded", `ADR-0012`) — another Session
    /// was proven to continue it, so resuming it does not rejoin the line the user is probably
    /// looking for. It **forks a new line** instead, and the surface says so before it does it,
    /// rather than after (prime directive — never lie about state by omission).
    ///
    /// Asked only for Superseded Cards: an ordinary Resurrect is Rule R's original single
    /// question ("is it Dead?") and stays a direct action.
    ResurrectSuperseded {
        /// The Card in question.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Sweeping a project's worktrees (`R`, `ADR-0045`): the count, the branches that go and are
    /// kept, the panes that stay and the Dead Cards Buried, one line each. Asked with
    /// [`ConfirmationDefault::No`].
    Sweep {
        /// The project's title.
        project: String,
        /// The checked rows.
        picks: Vec<SweepPick>,
    },
}

impl Confirmation {
    /// What a Yes emits. For `d`'s dialog (`on_confirm` is `Intent::RemoveWorktree { answer:
    /// Dialog(choice) }` and `reason` is [`ConfirmationReason::RemoveWorktree`]) the same intent
    /// with `answer: Confirmed { choice, shown }`, `shown` built from `reason` as it is at this
    /// moment — so a `space` toggle, which rewrites `on_confirm` and `reason` together, is
    /// carried: choice and line agree (`ADR-0055`). Every other confirmation: a clone of
    /// `on_confirm`.
    #[must_use]
    pub fn confirmed(&self) -> Intent {
        use crate::worktree_remove::{RemoveAnswer, ShownDialog};
        match (&self.on_confirm, &self.reason) {
            (
                Intent::RemoveWorktree {
                    folder,
                    facts,
                    answer: RemoveAnswer::Dialog(choice),
                },
                ConfirmationReason::RemoveWorktree {
                    branch,
                    open_panes,
                    buried,
                    ..
                },
            ) => Intent::RemoveWorktree {
                folder: folder.clone(),
                facts: facts.clone(),
                answer: RemoveAnswer::Confirmed {
                    choice: choice.clone(),
                    shown: Box::new(ShownDialog {
                        branch: branch.clone(),
                        open_panes: open_panes.clone(),
                        buried: *buried,
                    }),
                },
            },
            _ => self.on_confirm.clone(),
        }
    }

    /// `space` in `d`'s dialog (`ADR-0043`, L19): `Some` only for a
    /// [`ConfirmationReason::RemoveWorktree`] whose branch line is proven — the box flips and
    /// the answer to re-submit flips with it, so the box drawn and the answer sent never
    /// disagree. `None` for every other confirmation.
    #[must_use]
    pub fn toggle_branch(&self) -> Option<Self> {
        use crate::worktree_remove::{BranchChoice, BranchLine, RemoveAnswer};
        let ConfirmationReason::RemoveWorktree {
            worktree,
            branch:
                Some(BranchLine::Proven {
                    branch,
                    evidence,
                    checked,
                }),
            open_panes,
            buried,
        } = &self.reason
        else {
            return None;
        };
        let Intent::RemoveWorktree {
            folder,
            facts,
            answer: RemoveAnswer::Dialog(choice),
        } = &self.on_confirm
        else {
            return None;
        };
        let flipped = match choice {
            BranchChoice::Checked { branch, tip } => BranchChoice::Unchecked {
                branch: branch.clone(),
                tip: tip.clone(),
            },
            BranchChoice::Unchecked { branch, tip } => BranchChoice::Checked {
                branch: branch.clone(),
                tip: tip.clone(),
            },
            BranchChoice::NoBranch | BranchChoice::NotProven { .. } => return None,
        };
        Some(Self {
            on_confirm: Intent::RemoveWorktree {
                folder: folder.clone(),
                facts: facts.clone(),
                answer: RemoveAnswer::Dialog(flipped),
            },
            reason: ConfirmationReason::RemoveWorktree {
                worktree: worktree.clone(),
                branch: Some(BranchLine::Proven {
                    branch: branch.clone(),
                    evidence: evidence.clone(),
                    checked: !checked,
                }),
                open_panes: open_panes.clone(),
                buried: *buried,
            },
            default: self.default,
        })
    }
}

impl ConfirmationReason {
    /// The confirmation question, in `words`.
    ///
    /// A *user-facing* site must call this rather than `ConfirmationReason::to_string`
    /// (`Display`), which stays fixed on the necromancer column so every existing test, ADR
    /// quotation, and `Debug`-adjacent path keeps reading the canonical wording (`ADR-0015`).
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        ConfirmationIn(self, words).to_string()
    }

    /// The one rendering both `Display` and [`Self::full_in`] go through — dispatch only, one
    /// exhaustive `match` on `(self, words)` per variant, written whole per vocabulary
    /// (`ADR-0015`'s grammar rule: never a `Term` spliced into this sentence).
    #[expect(
        clippy::match_same_arms,
        reason = "each vocabulary's sentence is its own arm, even where the two read the same"
    )]
    fn render(&self, f: &mut fmt::Formatter<'_>, words: Words) -> fmt::Result {
        match (self, words) {
            // Both vocabularies render the same sentence, deliberately (D7) — this names a
            // filesystem fact, and that fact has no necromancer/plain pair of its own to
            // translate through. Two arms nonetheless, written out whole, never combined with a
            // `|` across `Words`.
            (Self::ArchiveWorktree { worktree }, Words::Necromancer) => {
                write!(f, "Delete the worktree \"{worktree}\"? Yes / No")
            }
            (Self::ArchiveWorktree { worktree }, Words::Plain) => {
                write!(f, "Delete the worktree \"{worktree}\"? Yes / No")
            }
            (
                Self::RemoveWorktree {
                    worktree,
                    branch,
                    open_panes,
                    buried,
                },
                Words::Necromancer | Words::Plain,
            ) => f.write_str(&crate::worktree_remove::dialog_text(
                worktree,
                branch.as_ref(),
                open_panes,
                *buried,
                words,
            )),
            (
                Self::SlayLive {
                    card,
                    state,
                    process: _,
                    title,
                },
                Words::Necromancer,
            ) => write!(
                f,
                "Slay {} ({})? it is {} — the agent will be asked to end (SIGTERM, \
                 once, never SIGKILL). Its Card stays; whatever the agent has not finished is \
                 lost",
                session_reference(title, &card.session),
                card.harness.wire_name(),
                state_label(*state),
            ),
            (
                Self::SlayLive {
                    card,
                    state,
                    process: _,
                    title,
                },
                Words::Plain,
            ) => write!(
                f,
                "Quit {} ({})? it is {} — the agent will be asked to end (SIGTERM, \
                 once, never SIGKILL). Its row stays; whatever the agent has not finished is \
                 lost",
                session_reference(title, &card.session),
                card.harness.wire_name(),
                state_label(*state),
            ),
            (Self::ResurrectSuperseded { card, title }, Words::Necromancer) => write!(
                f,
                "Resurrect {} ({})? another Session already continues it — resurrecting it \
                 forks a new line rather than rejoining that one",
                session_reference(title, &card.session),
                card.harness.wire_name(),
            ),
            (Self::ResurrectSuperseded { card, title }, Words::Plain) => write!(
                f,
                "Resume {} ({})? another session already continues it — resuming it \
                 forks a new line rather than rejoining that one",
                session_reference(title, &card.session),
                card.harness.wire_name(),
            ),
            (Self::Sweep { project, picks }, Words::Necromancer | Words::Plain) => {
                f.write_str(&crate::sweep::question(project, picks, words, true))
            }
        }
    }
}

/// [`ConfirmationReason::full_in`]'s `Display` shim, so a chosen vocabulary is written straight
/// into a formatter instead of through a second, `String`-building spelling of the same `match`.
struct ConfirmationIn<'a>(&'a ConfirmationReason, Words);

impl fmt::Display for ConfirmationIn<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.render(f, self.1)
    }
}

impl fmt::Display for ConfirmationReason {
    /// The full form, in the canonical necromancer vocabulary — see [`ConfirmationReason::full_in`]
    /// for the vocabulary-taking rendering a user-facing site should call instead.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.render(f, Words::Necromancer)
    }
}

/// An action that will not be taken, and why.
///
/// A normal outcome, not an error: the UI renders it and the world is unchanged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// The `Intent` that was refused, echoed verbatim so a report needs no ambient context.
    pub refused: Intent,
    /// The reason, as data.
    pub reason: RefusalReason,
}

/// Why an action was refused — every variant carrying the facts it rests on.
///
/// Never a bare message: a UI can render these, a test can assert on them, and an agent
/// reading a report can act on them (Errors Are Written for Agents). The `Display`
/// implementation adds the remedy where one exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefusalReason {
    /// The `Intent` named a Card that is not in this tick's [`Derived`] (Rule A). It may be
    /// buried, untracked, or newly gone; `plan` cannot tell which and does not guess.
    UnknownCard {
        /// The Card that was named.
        card: CardId,
    },
    /// Resurrect requires `Dead`. Carries the state that was actually found, including
    /// `Unknown` — which is refused because it means the Session could not be ruled out as
    /// alive, and resurrecting a live agent duplicates it.
    NotDead {
        /// The Card that was to be resurrected.
        card: CardId,
        /// The state it was found in this tick.
        state: CardState,
        /// The Card's own title this tick (`Card::title` verbatim — empty means none), so the
        /// rendering can prefer it over the raw session id
        /// ([`domain::session_reference`](crate::domain::session_reference)'s rule, applied
        /// throughout this enum's `Display`).
        title: String,
    },
    /// Jump on a `Dead` Card: nothing is running to focus. Remedy: the come-here gesture
    /// (`backspace`/`c`) Resurrects it — `enter` is Jump and only Jump (`ADR-0005`).
    CardIsDead {
        /// The Card that was to be jumped to.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Jump on a live Card whose pane was not verified this tick, so there is no target. The
    /// Session is alive; only its location is unknown. Remedy: the next tick may verify it.
    PaneNotVerified {
        /// The Card that was to be jumped to.
        card: CardId,
        /// The state it was found in — alive, by construction of this variant.
        state: CardState,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Jump to a Card whose pane is currently in the **Shadowrealm** — banished, alive, and
    /// deliberately out of sight (CONTEXT.md "Shadowrealm").
    ///
    /// Jumping would drag the user into the hidden workspace, which is the one place the design
    /// promises they will never be taken. Remedy: bring it back instead — the come-here gesture
    /// brings it into the Portal, which is the same rotation in reverse.
    ///
    /// Checked before the state, so it is the answer whatever the banished agent is doing: a
    /// Waiting Session in the Shadowrealm is still Waiting, and this refusal says where it is,
    /// not what it is.
    JumpIntoShadowrealm {
        /// The Card that was to be jumped to.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Jump or Call on a Card whose Session is alive **with no terminal of its own** —
    /// `reconcile`'s Rule Dt: a background, scripted, or headless run, found by the pid its own
    /// harness named, on no tty and therefore in no pane (ADR-0006).
    ///
    /// One variant for both actions, like [`Self::NoAttributableProcess`] for Slay, because the
    /// fact is one fact: there is nowhere to go and nothing to move.
    ///
    /// **It carries no remedy, deliberately.** The obvious sentence — "Resurrect a copy here" —
    /// names an action `plan` itself refuses ([`Self::NotDead`] requires `Dead`), and the
    /// come-here gesture on a living Card is Call, which is this same refusal again; printing
    /// either would walk the user into a second refusal. So it says what is true and stops. It is
    /// *not* [`Self::PaneNotVerified`], whose remedy is "the next tick may verify it" — a promise
    /// no tick can keep for a process with no controlling terminal, and the defect this variant
    /// exists to close.
    Detached {
        /// The Card that was to be jumped to or Called.
        card: CardId,
        /// The state it was found in — alive, by construction of this variant.
        state: CardState,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// The come-here gesture on a Card **agentlemancer itself started a pane for moments ago**, whose
    /// Session has not yet shown up in any signal — a fresh
    /// [`SpawnReceipt`](crate::ports::SpawnReceipt), reaching `plan` as
    /// [`PlanFacts::just_spawned`] (`ADR-0007`).
    ///
    /// One variant for both Resurrect and Call, like [`Self::Detached`], because the fact is one
    /// fact: a pane for this Session is already on its way. Checked **before** [`Self::NotDead`]
    /// and [`Self::CallPaneNotVerified`], so the better-informed refusal wins.
    ///
    /// **The remedy is to wait, and there is deliberately no confirmation behind it.** A second
    /// resume of the same Session is not a second Session — it is a second *process on one
    /// Session*, the exact state that broke Card = Session in the incident `ADR-0007` was written
    /// for. There is nothing here to consent to, so the prose names the two honest ways forward:
    /// the next ticks will show it, and Summon starts a Session that really is a new one.
    ///
    /// Self-clearing: past
    /// [`SPAWN_RECEIPT_VALIDITY_MILLIS`](crate::reconcile::SPAWN_RECEIPT_VALIDITY_MILLIS) the
    /// receipt expires and the Card is armed again, exactly as it was before receipts existed.
    JustSpawned {
        /// The Card whose Session was just resumed.
        card: CardId,
        /// How long ago the spawn succeeded, in milliseconds — carried as read.
        millis: i64,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// The come-here gesture on a Card whose pane agentlemancer started moments ago and which has
    /// **no verified pane yet** — Rule P's half of [`Self::JustSpawned`] (`ADR-0007`).
    ///
    /// Its own variant, and not the Resurrect sentence, because a Call is a *pane move*: it can
    /// never start a process, so "this would start a second process on one Session" would be
    /// false, and "press s to Summon" would answer a question the user did not ask. What is
    /// actually true here is smaller and more useful — the pane is on its way and there is
    /// nothing to move until it arrives.
    ///
    /// Not raised at all when the Card *does* have a verified pane: a Session whose pane the
    /// argv channel linked one tick after the spawn is Called like any other, receipt or no
    /// receipt (the wave-19 review's own repro).
    ///
    /// Its own hint budget too (ADR-0005 keys the seen-set by variant): "wait, the pane is
    /// coming" and "no, agentlemancer already resumed this one" are two lessons, and one of them
    /// arriving already spent is the defect [`Self::Detached`] exists to remember.
    CallJustSpawned {
        /// The Card that was to be Called.
        card: CardId,
        /// How long ago the spawn succeeded, in milliseconds — carried as read.
        millis: i64,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Jump, Call, or Slay on a **contested** Card: this tick observed more than one running
    /// process for this one Session, in more than one pane (`reconcile`'s Rule C, CONTEXT.md
    /// "Contested").
    ///
    /// One variant for all three actions, like [`Self::Detached`] for two, because the fact is
    /// one fact and the remedy is one remedy. Checked **first** in each of them, ahead of the
    /// state, the pane, and the Shadowrealm: which of two bodies the user meant is not a question
    /// any of those can answer, and acting on either would be a coin toss with somebody's work in
    /// flight as the stake (Blast Radius).
    ///
    /// **The remedy is the user's own hand, and that is the decision.** agentlemancer will not pick a
    /// body to end — the wrong `SIGTERM` cannot be undone and nothing in this tick says which one
    /// is the one they want. So the prose names the panes and says what to do there, which is the
    /// only instruction that is both true and safe. It self-clears: one process left is one Card
    /// with one pane again.
    Contested {
        /// The Card whose Session is being run twice.
        card: CardId,
        /// The panes this tick found those processes in, ascending — at least two, by
        /// construction of [`Card::contested`](crate::domain::Card::contested). Named in the
        /// prose so the user can walk to them; never an action target.
        panes: Vec<PaneId>,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Call on a `Dead` Card: there is no living pane to move. Remedy: Resurrect it, which
    /// starts it where the user asked in the first place.
    NothingToCall {
        /// The Card that was to be Called.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Call on a live Card whose pane was not verified this tick, so there is nothing to move.
    /// The Session is alive; only its location is unknown. Remedy: the next tick may verify it.
    CallPaneNotVerified {
        /// The Card that was to be Called.
        card: CardId,
        /// The state it was found in — alive, by construction of this variant.
        state: CardState,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Slay on a `Dead` Card: there is no process to ask. Not a malfunction — the outcome the
    /// user wanted has already happened.
    NothingToSlay {
        /// The Card that was to be Slain.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Slay on a live Card whose agent process this tick could not identify **unambiguously**
    /// (`reconcile` Rule P: no verified pane, no tty, an unreadable process table, nothing of
    /// this harness on the tty, or more than one candidate).
    ///
    /// The refusal carries no remedy beyond retrying, and that is the point: agentlemancer will not
    /// narrow the field by guessing, because the wrong guess is a `SIGTERM` delivered to a
    /// process nobody asked about (prime directive).
    NoAttributableProcess {
        /// The Card that was to be Slain.
        card: CardId,
        /// The state it was found in — alive, by construction of this variant.
        state: CardState,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Summon into a folder the shell did not confirm exists ([`PlanFacts::folder_exists`]).
    /// Says "not confirmed", never "deleted": a failed stat is not a deletion.
    FolderUnavailable {
        /// The folder that could not be confirmed, exactly as the user chose it.
        folder: PathBuf,
    },
    /// Resurrect where the Session's folder is gone **and** no repository root is known, so
    /// there is nowhere honest to resume it. Remedy: restore the folder, or Summon elsewhere.
    ///
    /// Also the refusal for a Session that recorded **no folder at all** — an empty `folder`,
    /// which is a different matter with a different remedy and gets its own sentence
    /// (`resurrection_folder_gone`, ADR-0008).
    ResurrectionFolderGone {
        /// The Card that was to be resurrected.
        card: CardId,
        /// The folder its Session recorded, which is no longer available — or **empty**, when the
        /// Session never recorded one. Empty is an honest absence, never a stand-in path, and the
        /// two cases render as two different sentences.
        folder: PathBuf,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Raise on a Session that already has a Card and is not buried — nothing would change.
    /// Reported rather than silently succeeding (No Silent Failures).
    AlreadyRaised {
        /// The Session that is already Raised.
        card: CardId,
    },
    /// Rename to a blank alias (empty, or whitespace only): it would hide the native title
    /// behind nothing and write an empty title into the harness's own store.
    BlankAlias {
        /// The Card that was to be renamed.
        card: CardId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// Collapse or expand of a Crypt this tick does not draw — an id from a stale frame, or one
    /// no tick ever rendered. `plan` does not add it on the way past.
    UnknownCrypt {
        /// The Crypt that was named.
        crypt: CryptId,
    },
    /// `gentle project add` of a project already added (Rule Pj): the record is already in the state
    /// asked for. Reported, exit 0.
    AlreadyAdded {
        /// The project.
        crypt: CryptId,
    },
    /// A hide of a project already hidden (Rule Pj). Reported, exit 0.
    AlreadyHidden {
        /// The project.
        crypt: CryptId,
    },
    /// An unhide of a project that is not hidden (Rule Pj). Reported, exit 0.
    NotHidden {
        /// The project.
        crypt: CryptId,
    },
    /// A hide of `(no folder)` (Rule Pj, step0-r7 F-3): its identity is the empty path, which the
    /// persisted absolute-path keys cannot spell. Its Sessions can be Buried instead.
    CannotHideNoFolder,
    /// [`Intent::GoToChamber`] on a worktree row this tick does not have (r5 F-5): the choice was
    /// captured from an older frame. Nothing is spawned, activated or moved.
    UnknownChamber {
        /// The worktree row.
        chamber: ChamberId,
    },
    /// [`Intent::GoToChamber`] to a place that is no longer among the worktree's places.
    PlaceGone {
        /// The worktree row.
        chamber: ChamberId,
        /// The pane that was chosen.
        pane: PaneId,
    },
    /// [`Intent::SummonWithChamber`] beside a place in the Shadowrealm: a Summon never lands
    /// beside a parked pane.
    PlaceParked {
        /// The worktree row.
        chamber: ChamberId,
        /// The pane that was chosen.
        pane: PaneId,
    },
    /// A new shell at a worktree whose folder is not known to be present.
    ChamberFolderUnavailable {
        /// The worktree row.
        chamber: ChamberId,
        /// What this tick knows of its folder.
        folder: crate::git_facts::GitAnswer<crate::git_facts::FolderPresence>,
    },
    /// [`Intent::Zoom`] with no `$WEZTERM_PANE` ([`OwnPaneFact::NotInWezterm`], Rule Z):
    /// agentlemancer is not running in a `WezTerm` pane, so there is nothing of its own to zoom.
    NotInsideWezterm,
    /// [`Intent::Zoom`] while the latest accepted tick does not list agentlemancer's own pane
    /// ([`OwnPaneFact::Unobserved`]). Nothing is zoomed; the next tick may list it.
    OwnPaneUnobserved {
        /// The pane `$WEZTERM_PANE` names.
        pane: PaneId,
    },
    /// [`Intent::Zoom`] read from a tick accepted [`FRESH_TICK_MILLIS`] or more ago
    /// ([`OwnPaneFact::Stale`]): its zoom direction is not acted on (R30's bound).
    OwnPaneStale {
        /// Milliseconds since that tick was accepted — carried as read.
        age_millis: u64,
    },
    /// The Card has no **Lineage** fold to open or close: nothing is folded behind it this tick
    /// (Rule F). Refused rather than written, because a fold entry for a Card with no fold would
    /// outlive the reason it was made.
    NothingFolded {
        /// The Card that was named.
        card: CardId,
        /// The Card's own title this tick, so the rendering can prefer it over the raw id.
        title: String,
    },
    /// The fold is already in the requested state, so the write would change nothing (Rule F).
    /// Reported rather than saved, so no action is announced that did nothing.
    FoldUnchanged {
        /// The fold in question.
        fold: Fold,
        /// The state that was asked for, and that the fold is already in.
        folded: bool,
    },
    /// A worktree whose path is not UTF-8 cannot be folded (Rule F, R8): `state.json`
    /// records a fold by its path as a string, so the fold would fail every later save. Nothing
    /// is written.
    FoldUnsavable {
        /// The worktree that was named.
        chamber: ChamberId,
    },
    /// Bury on a Card the recorded tracking does not hold as tracked — most often one that is
    /// already buried. There is nothing to untrack, so the write would change nothing.
    ///
    /// Unreachable when `tracking` is the `TrackingState` this tick's `reconcile` returned
    /// (everything in `Derived` is tracked there), and refused rather than saved unchanged for
    /// the same reason as Rule K's `AlreadyRaised`: a `SaveTracking` that rewrites the record
    /// byte-for-byte would be announced as an action that did something. Self-healing — the
    /// next tick's `reconcile` raises what it renders.
    NotRaised {
        /// The Card that was to be buried.
        card: CardId,
        /// Whether it is already recorded as buried — the common case, and worth saying out
        /// loud rather than leaving the user to guess which kind of "not tracked" this is.
        buried: bool,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// A **cast** named a pane this tick's facts do not describe (`ADR-0017`, Rule Tg).
    ///
    /// The M6 cross-check, applied to the target: [`PlanFacts::target`] must be `Some` and must
    /// name the very pane [`Placement::AtPane`] carries. `None`, or a mismatch, means the pane
    /// vanished between the gesture and the plan — or, the failure direction the check actually
    /// exists for, that a caller paired one keystroke's Card with another keystroke's pane.
    ///
    /// Refused rather than fallen back to an ordinary arrival: a cast is *a destination the user
    /// pointed at*, and landing somewhere else because the destination went away would be
    /// agentlemancer choosing a place nobody asked for. The Portal's own fallback is the opposite
    /// ruling for the opposite reason (`ADR-0005`) — a Portal is a standing preference, a cast is
    /// one gesture.
    TargetUnobserved {
        /// The Card the cast was aimed at.
        card: CardId,
        /// The pane it was aimed at.
        pane: PaneId,
        /// The Card's own title this tick — see [`RefusalReason::NotDead`]'s own `title` field.
        title: String,
    },
    /// `Intent::Undo` with nothing valid to restore (`ADR-0020`, D3): no Bury this process has
    /// seen, a slot already spent by an earlier `Undo`, or a standing that moved on since (the
    /// Card was Raised from the Finder, or the tracking store changed underneath). One reason
    /// for all three: each is "there is no undo to perform", and none of them names a Card the
    /// UI can point at — the slot itself carries no on-screen row.
    NothingToUndo,
    /// `Intent::ArchiveWorktree`, re-planned at the confirmed seam, found the chamber no longer
    /// the one thing it was offered as (`ADR-0020`, D6, D10).
    ArchiveRefused(ArchiveRefusal),
    /// `Intent::RemoveWorktree` was refused by Rule Rw's gates, before any write (`ADR-0043`).
    RemovalRefused(crate::worktree_remove::RemovalRefusal),
    /// `Intent::Sweep` with no checked row (`ADR-0045`); the UI refuses it first.
    SweepNothingChecked,
}

/// Why a re-planned `Intent::ArchiveWorktree` was refused (`ADR-0020`, D6, D10) — one payload
/// type rather than three more `RefusalReason` variants, because all three answer the same
/// question ("is this still the chamber the offer named?") and the fourth reuses D10's own gate
/// verbatim rather than saying it a second way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveRefusal {
    /// A Raised Card is in the chamber again — the offer's own premise no longer holds.
    ChamberRepopulated,
    /// The folder named by the offer no longer exists.
    FolderGone,
    /// The folder is no longer a linked worktree at all (or is the main checkout, D11 — never
    /// reachable through an offer this program raised itself, only through a hand-built
    /// `Intent`).
    NoLongerLinkedWorktree,
    /// D10's gate, re-run fresh, no longer answers safe.
    Unsafe(ArchiveSafetyRefusal),
}

/// Which of a refusal's two renderings is being written — the footer's **remedy-first budget**
/// (`ADR-0007`).
///
/// The sidebar's footer wraps to a bounded handful of lines and then truncates, so at
/// `agentlemancer_ui::render::MIN_WIDTH` there is room for three short lines and not one word more.
/// Cutting the full sentence there takes the *last* clause, which is the remedy — the only part of
/// a refusal a user can act on. So the renderer asks for [`Self::Compact`] instead, and the clause
/// that pays is the explanation in the middle.
///
/// Both forms are written in the same function, from the same facts, so they cannot drift apart
/// and the short one cannot start claiming something the long one does not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Every clause: what was refused, why, and the remedy.
    Full,
    /// What was refused — with the Card's own reference, never dropped — and the remedy. Shorter
    /// because it says less, never because it was cut: a compact form is a sentence somebody
    /// wrote, and it ends where it means to.
    Compact,
}

impl RefusalReason {
    /// The refusal in the fewest words that still carry **both** what was refused and what to do
    /// about it — for a footer with no room for the whole sentence (`ADR-0007`), in the
    /// canonical necromancer vocabulary.
    ///
    /// Never a truncation of this type's own `Display`, and never a claim `Display` does not make:
    /// the two are written side by side, one `Form` arm each, in the function that owns that
    /// variant's prose. A variant with nothing to shed returns the same words either way, which is
    /// the honest answer rather than an invented abbreviation.
    ///
    /// **This renders the necromancer column always.** A *user-facing* site must call
    /// [`Self::compact_in`] instead — this method stays fixed so every existing test, ADR
    /// quotation, and `Debug`-adjacent path keeps reading the canonical wording (`ADR-0015`'s
    /// honest negative: this is a footgun no test can see).
    #[must_use]
    pub fn compact(&self) -> String {
        self.compact_in(Words::Necromancer)
    }

    /// The compact form, in `words` — the vocabulary-taking rendering a user-facing site should
    /// call. See [`Self::compact`] for why that one stays fixed instead.
    #[must_use]
    pub fn compact_in(&self, words: Words) -> String {
        RefusalIn(self, Form::Compact, words).to_string()
    }

    /// The full form, in `words` — the vocabulary-taking rendering a user-facing site should
    /// call instead of `to_string()` (`Display`), which stays fixed on the necromancer column
    /// (`ADR-0015`'s honest negative: this is a footgun no test can see).
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        RefusalIn(self, Form::Full, words).to_string()
    }

    /// The one rendering both forms go through — dispatch only, one free function per variant.
    ///
    /// Every arm delegates rather than spelling its message inline: each variant now carries two
    /// renderings times two vocabularies, and a `match` holding all of them would be the longest
    /// thing in the crate by a wide margin — an arm nobody re-reads before changing it is an arm
    /// whose forms drift.
    fn render(&self, f: &mut fmt::Formatter<'_>, form: Form, words: Words) -> fmt::Result {
        match self {
            Self::UnknownCard { card } => unknown_card(f, card, form, words),
            Self::NotDead { card, state, title } => not_dead(f, card, *state, title, form, words),
            Self::CardIsDead { card, title } => card_is_dead(f, card, title, form, words),
            Self::PaneNotVerified { card, state, title } => {
                pane_not_verified(f, card, *state, title, form, words)
            }
            Self::JumpIntoShadowrealm { card, title } => {
                jump_into_shadowrealm(f, card, title, form, words)
            }
            Self::Detached { card, state, title } => detached(f, card, *state, title, form, words),
            Self::JustSpawned {
                card,
                millis,
                title,
            } => just_spawned(f, card, *millis, title, form, words),
            Self::CallJustSpawned {
                card,
                millis,
                title,
            } => call_just_spawned(f, card, *millis, title, form, words),
            Self::Contested { card, panes, title } => contested(f, card, panes, title, form, words),
            Self::NothingToCall { card, title } => nothing_to_call(f, card, title, form, words),
            Self::CallPaneNotVerified { card, state, title } => {
                call_pane_not_verified(f, card, *state, title, form, words)
            }
            Self::NothingToSlay { card, title } => nothing_to_slay(f, card, title, form, words),
            Self::NoAttributableProcess { card, state, title } => {
                no_attributable_process(f, card, *state, title, form, words)
            }
            Self::FolderUnavailable { folder } => folder_unavailable(f, folder, form, words),
            Self::ResurrectionFolderGone {
                card,
                folder,
                title,
            } => resurrection_folder_gone(f, card, folder, title, form, words),
            Self::AlreadyRaised { card } => already_raised(f, card, words),
            Self::BlankAlias { card, title } => blank_alias(f, card, title, form, words),
            Self::UnknownCrypt { crypt } => unknown_group(f, crypt, form, words),
            Self::NothingFolded { card, title } => nothing_folded(f, card, title, form, words),
            Self::FoldUnchanged { fold, folded } => fold_unchanged(f, fold, *folded, words),
            Self::FoldUnsavable { chamber } => fold_unsavable(f, chamber, form, words),
            Self::NotRaised {
                card,
                buried,
                title,
            } => not_raised(f, card, *buried, title, form, words),
            Self::TargetUnobserved { card, pane, title } => {
                target_unobserved(f, card, *pane, title, form, words)
            }
            Self::NothingToUndo => nothing_to_undo(f, form, words),
            Self::AlreadyAdded { crypt } => project_unchanged(f, crypt, "already added", words),
            Self::AlreadyHidden { crypt } => project_unchanged(f, crypt, "already hidden", words),
            Self::NotHidden { crypt } => project_unchanged(f, crypt, "not hidden", words),
            Self::CannotHideNoFolder => cannot_hide_no_folder(f, form, words),
            Self::UnknownChamber { chamber } => unknown_chamber(f, chamber, form, words),
            Self::PlaceGone { chamber, pane } => place_gone(f, chamber, *pane, form, words),
            Self::PlaceParked { chamber, pane } => place_parked(f, chamber, *pane, form, words),
            Self::ChamberFolderUnavailable { chamber, folder } => {
                chamber_folder_unavailable(f, chamber, folder, form, words)
            }
            Self::NotInsideWezterm => zoom_not_inside_wezterm(f, form, words),
            Self::OwnPaneUnobserved { pane } => own_pane_unobserved(f, *pane, form, words),
            Self::OwnPaneStale { age_millis } => own_pane_stale(f, *age_millis, form, words),
            Self::ArchiveRefused(reason) => archive_refused(f, reason, form, words),
            Self::RemovalRefused(reason) => match form {
                Form::Full => f.write_str(&reason.full_in(words)),
                Form::Compact => f.write_str(&reason.compact_in(words)),
            },
            Self::SweepNothingChecked => {
                f.write_str(crate::lexicon::Phrase::SweepNothingChecked.display(words))
            }
        }
    }
}

/// agentlemancer's own pane in `words`: CONTEXT.md names agentlemancer's own place "the necromancer"
/// (Call, "Bring a living Session's pane to the necromancer"), which the plain column spells
/// as agentlemancer. `zoom` itself is `zoom` in both vocabularies.
const fn own_pane_words(words: Words) -> &'static str {
    match words {
        Words::Necromancer => "the necromancer's pane",
        Words::Plain => "agentlemancer's pane",
    }
}

/// [`RefusalReason::NotInsideWezterm`]'s rendering (Rule Z).
fn zoom_not_inside_wezterm(f: &mut fmt::Formatter<'_>, form: Form, words: Words) -> fmt::Result {
    let own = own_pane_words(words);
    match form {
        Form::Full => write!(
            f,
            "cannot zoom: agentlemancer is not running inside WezTerm ($WEZTERM_PANE is not set), so \
             there is no {own} to zoom"
        ),
        Form::Compact => write!(f, "cannot zoom: not inside WezTerm"),
    }
}

/// [`RefusalReason::OwnPaneUnobserved`]'s rendering (Rule Z).
fn own_pane_unobserved(
    f: &mut fmt::Formatter<'_>,
    pane: PaneId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let own = own_pane_words(words);
    let pane = pane.as_u64();
    match form {
        Form::Full => write!(
            f,
            "cannot zoom: {own} ({pane}) is not in this tick's pane list; nothing was zoomed — \
             wait for the next tick"
        ),
        Form::Compact => write!(
            f,
            "cannot zoom pane {pane}: not listed; wait for the next tick"
        ),
    }
}

/// [`RefusalReason::OwnPaneStale`]'s rendering (Rule Z): says how long the list has not
/// refreshed, to the tenth of a second, so the reason is checkable.
fn own_pane_stale(
    f: &mut fmt::Formatter<'_>,
    age_millis: u64,
    form: Form,
    words: Words,
) -> fmt::Result {
    let own = own_pane_words(words);
    let age = format!("{}.{}s", age_millis / 1000, age_millis % 1000 / 100);
    match form {
        Form::Full => write!(
            f,
            "cannot zoom: the pane list last refreshed {age} ago, too long ago to know which way \
             {own} is zoomed; nothing was zoomed — wait for the next tick"
        ),
        Form::Compact => write!(f, "cannot zoom: list {age} old; wait for the next tick"),
    }
}

/// [`RefusalReason::NothingToUndo`]'s rendering (Rule U, D3).
///
/// `Words::Necromancer`/`Words::Plain` are written out as two separate arms wherever they render
/// identically (D17's own rule: never a merged `|` pattern, even when the two columns happen to
/// coincide) — `#[expect(clippy::match_same_arms)]` is the deliberate cost of that rule (`F16-I3`).
#[expect(
    clippy::match_same_arms,
    reason = "each vocabulary's sentence is its own arm, even where the two read the same"
)]
fn nothing_to_undo(f: &mut fmt::Formatter<'_>, form: Form, words: Words) -> fmt::Result {
    match (form, words) {
        (Form::Full, Words::Necromancer) => write!(
            f,
            "nothing to undo: no Bury this session has seen is still waiting to be undone",
        ),
        (Form::Full, Words::Plain) => write!(
            f,
            "nothing to undo: no hide this session has seen is still waiting to be undone",
        ),
        (Form::Compact, Words::Necromancer) => write!(f, "nothing to undo"),
        (Form::Compact, Words::Plain) => write!(f, "nothing to undo"),
    }
}

/// [`RefusalReason::ArchiveRefused`]'s rendering (Rule Ar, D6, D10) — the three re-derivation
/// cases render inline; [`ArchiveRefusal::Unsafe`] delegates to [`ArchiveSafetyRefusal`]'s own
/// rendering, so D10's gate is never worded twice.
///
/// D17's own rule (never a merged `|` pattern, even when the two columns coincide) means several
/// `Compact` arms below are two separate, identical-bodied arms rather than one — deliberate
/// (`F16-I3`).
#[expect(
    clippy::match_same_arms,
    reason = "each vocabulary's sentence is its own arm, even where the two read the same"
)]
fn archive_refused(
    f: &mut fmt::Formatter<'_>,
    reason: &ArchiveRefusal,
    form: Form,
    words: Words,
) -> fmt::Result {
    match reason {
        ArchiveRefusal::Unsafe(unsafe_reason) => match form {
            Form::Full => write!(f, "{}", unsafe_reason.full_in(words)),
            Form::Compact => write!(f, "{}", unsafe_reason.compact_in(words)),
        },
        ArchiveRefusal::ChamberRepopulated => match (form, words) {
            (Form::Full, Words::Necromancer) => write!(
                f,
                "the worktree was not removed: a Card is tracked there again",
            ),
            (Form::Full, Words::Plain) => write!(
                f,
                "the worktree was not deleted: a row is shown there again",
            ),
            (Form::Compact, Words::Necromancer) => write!(f, "worktree occupied again"),
            (Form::Compact, Words::Plain) => write!(f, "worktree shown again"),
        },
        // O1 (`ADR-0043`): Rule Ar reads `PlanFacts::folder_exists`, which cannot tell "absent"
        // from "unreadable", so the words claim exactly what was observed.
        ArchiveRefusal::FolderGone => match (form, words) {
            (Form::Full, Words::Necromancer) => write!(
                f,
                "the worktree was not removed: its folder is gone or could not be read"
            ),
            (Form::Full, Words::Plain) => write!(
                f,
                "the worktree was not deleted: it is gone or could not be read"
            ),
            (Form::Compact, Words::Necromancer) => write!(f, "folder gone or unreadable"),
            (Form::Compact, Words::Plain) => write!(f, "folder gone or unreadable"),
        },
        // O2 (`ADR-0043`): the enrich's toplevel probe reads a failed probe as `None`, so the
        // words claim only that it could not be confirmed.
        ArchiveRefusal::NoLongerLinkedWorktree => match (form, words) {
            (Form::Full, Words::Necromancer) => write!(
                f,
                "the worktree was not removed: it could not be confirmed as a linked worktree",
            ),
            (Form::Full, Words::Plain) => write!(
                f,
                "the worktree was not deleted: it could not be confirmed as a linked worktree",
            ),
            (Form::Compact, Words::Necromancer) => {
                write!(f, "not confirmed a linked worktree")
            }
            (Form::Compact, Words::Plain) => {
                write!(f, "not confirmed a linked worktree")
            }
        },
    }
}

/// [`RefusalReason::full_in`]/[`RefusalReason::compact_in`]'s `Display` shim, so a chosen form
/// and vocabulary are written straight into a formatter instead of through a second,
/// `String`-building spelling of the same `match`.
struct RefusalIn<'a>(&'a RefusalReason, Form, Words);

impl fmt::Display for RefusalIn<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.render(f, self.1, self.2)
    }
}

impl fmt::Display for RefusalReason {
    /// The full form, in the canonical necromancer vocabulary — see
    /// [`RefusalReason::full_in`] for the vocabulary-taking rendering a user-facing site should
    /// call instead.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.render(f, Form::Full, Words::Necromancer)
    }
}

/// [`RefusalReason::UnknownCard`]'s rendering (Rule A).
fn unknown_card(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference("", &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "no Card for {session} ({}) in this tick — it may be buried, never Raised, or gone",
            card.harness.wire_name(),
        ),
        // No remedy exists for this one, so what survives beside the reference is the honest
        // ambiguity — which is the nearest thing to a remedy a user has here.
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "no Card for {session} in this tick — buried, never Raised, or gone",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "no row for {session} ({}) in this tick — it may be hidden, never shown, or gone",
            card.harness.wire_name(),
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "no row for {session} in this tick — hidden, never shown, or gone",
        ),
    }
}

/// [`RefusalReason::NotDead`]'s rendering (Rule R).
fn not_dead(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    state: CardState,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let state = state_label(state);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Resurrect {session}: it is {state}, not Dead — only a Dead Card is \
             resurrected, and resurrecting a live agent would duplicate it",
        ),
        (Words::Necromancer, Form::Compact) => {
            write!(f, "cannot Resurrect {session}: it is {state}, not Dead")
        }
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Resume {session}: it is {state}, not Dead — only a Dead row is \
             resumed, and resuming a live agent would duplicate it",
        ),
        (Words::Plain, Form::Compact) => {
            write!(f, "cannot Resume {session}: it is {state}, not Dead")
        }
    }
}

/// [`RefusalReason::CardIsDead`]'s rendering (Rule J) — the remedy is the come-here gesture, and
/// it is what the compact form is built around (`ADR-0005`: `enter` is Jump and only Jump).
fn card_is_dead(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Jump to {session}: it is Dead, with no live pane to jump to; \
             press backspace to resurrect it here instead",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Jump to {session}: Dead; press backspace to Resurrect it here",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot go to {session}: it is Dead, with no live pane to go to; \
             press backspace to resume it here instead",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot go to {session}: Dead; press backspace to Resume it here",
        ),
    }
}

/// [`RefusalReason::FolderUnavailable`]'s rendering (Rule S).
///
/// The folder is rendered whole in **both** forms: it is the subject of the sentence, not a
/// description of it, and a path shortened to fit is the one thing `ADR-0007` rules out.
fn folder_unavailable(
    f: &mut fmt::Formatter<'_>,
    folder: &Path,
    form: Form,
    words: Words,
) -> fmt::Result {
    let folder = folder.display();
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Summon in {folder}: that folder was not confirmed to exist; \
             choose one that does",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Summon in {folder}: not confirmed to exist; choose another",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Start in {folder}: that folder was not confirmed to exist; \
             choose one that does",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot Start in {folder}: not confirmed to exist; choose another",
        ),
    }
}

/// [`RefusalReason::ResurrectionFolderGone`]'s rendering (Rule R).
///
/// **Two shapes, because the refusal has two causes and only one of them names a folder**
/// (ADR-0008). The ordinary one is a folder that was recorded and has since gone — a deleted
/// worktree, an unmounted volume — and there the path is the subject of the sentence. The other
/// is a Session whose folder was **never recorded at all**: a Claude Code background run with no
/// transcript, no Catalog row, and an empty `cwd`. Rendering that through the first shape produced
/// the sentence this arm exists to delete — "its folder&nbsp;&nbsp;is gone", an empty
/// interpolation, followed by a remedy ("restore the folder") naming a thing the user has no way
/// to identify.
///
/// The empty case therefore states what is actually the matter and offers the one action that
/// works on such a Card: Bury it. No path is invented to fill the gap, and neither form claims a
/// repository root was consulted — for a Session with no folder there was nothing to consult.
fn resurrection_folder_gone(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    folder: &Path,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    if folder.as_os_str().is_empty() {
        return match (words, form) {
            (Words::Necromancer, Form::Full) => write!(
                f,
                "cannot Resurrect {session}: this Session's folder was never recorded, so there \
                 is nowhere to resurrect it; Bury it if you no longer want it in the list",
            ),
            (Words::Necromancer, Form::Compact) => write!(
                f,
                "cannot Resurrect {session}: no folder was ever recorded; Bury it",
            ),
            (Words::Plain, Form::Full) => write!(
                f,
                "cannot Resume {session}: this session's folder was never recorded, so there \
                 is nowhere to resume it; Hide it if you no longer want it in the list",
            ),
            (Words::Plain, Form::Compact) => write!(
                f,
                "cannot Resume {session}: no folder was ever recorded; Hide it",
            ),
        };
    }
    let folder = folder.display();
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Resurrect {session}: its folder {folder} is gone and no repository root is \
             known; restore the folder, or Summon a fresh Session elsewhere",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Resurrect {session}: {folder} is gone; restore it, or Summon elsewhere",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Resume {session}: its folder {folder} is gone and no repository root is \
             known; restore the folder, or Start a fresh session elsewhere",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot Resume {session}: {folder} is gone; restore it, or Start elsewhere",
        ),
    }
}

/// [`RefusalReason::AlreadyRaised`]'s rendering (Rule K) — one clause long in either form, so
/// there is nothing to shed and it takes no [`Form`].
fn already_raised(f: &mut fmt::Formatter<'_>, card: &CardId, words: Words) -> fmt::Result {
    let session = session_reference("", &card.session);
    match words {
        Words::Necromancer => write!(f, "{session} already has a Card; nothing to Raise"),
        Words::Plain => write!(f, "{session} already has a row; nothing to Show"),
    }
}

/// [`RefusalReason::BlankAlias`]'s rendering (Rule N).
fn blank_alias(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Rename {session} to a blank alias: its Card would show no title at \
             all; type a name, or leave the native title in place",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Rename {session} to a blank alias: its row would show no title at \
             all; type a name, or leave the native title in place",
        ),
        // Identical in both vocabularies: the compact form names no domain word once the
        // full sentence's "Card"/"row" clause is gone.
        (Words::Necromancer | Words::Plain, Form::Compact) => {
            write!(f, "cannot Rename {session} to a blank alias; type a name")
        }
    }
}

/// [`RefusalReason::UnknownCrypt`]'s rendering (Rule C).
///
/// Wave A rename (`ADR-0015`): the necromancer column
/// now says "Crypt" here too — the residue is closed. The plain column already said "folder".
fn unknown_group(
    f: &mut fmt::Formatter<'_>,
    group: &CryptId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let path = group.as_path().display();
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "no Crypt at {path} in the recorded order — it may not have been rendered yet; \
             nothing was collapsed or expanded",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "no Crypt at {path} in the recorded order; nothing changed",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "no folder at {path} in the recorded order — it may not have been rendered yet; \
             nothing was collapsed or expanded",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "no folder at {path} in the recorded order; nothing changed",
        ),
    }
}

/// [`RefusalReason::FoldUnchanged`]'s rendering (Rule F) — the fold's name is the whole
/// sentence and the rest is four words, so there is nothing to shed and it takes no [`Form`].
///
/// Wave A rename (`ADR-0015`): "Crypt" renders in the
/// necromancer column here too — see [`unknown_group`].
fn fold_unchanged(
    f: &mut fmt::Formatter<'_>,
    fold: &Fold,
    folded: bool,
    words: Words,
) -> fmt::Result {
    match fold {
        Fold::Crypt(group) => {
            let path = group.as_path().display();
            let state = if folded { "collapsed" } else { "expanded" };
            let noun = match words {
                Words::Necromancer => "Crypt",
                Words::Plain => "folder",
            };
            write!(
                f,
                "the {noun} at {path} is already {state}; nothing to change"
            )
        }
        Fold::Chamber(chamber) => {
            let (path, noun) = chamber_words(chamber, words);
            let state = if folded { "folded" } else { "open" };
            write!(
                f,
                "the {noun} at {} is already {state}; nothing to change",
                path.as_str()
            )
        }
        Fold::Lineage(card) => {
            let session = session_reference("", &card.session);
            // "folded", never "hidden": the necromancer column avoids "hide" (Bury's word).
            let state = if folded { "folded" } else { "showing" };
            match words {
                Words::Necromancer => write!(
                    f,
                    "{session}'s lineage is already {state}; nothing to change"
                ),
                Words::Plain => write!(
                    f,
                    "{session}'s older sessions are already {state}; nothing to change",
                ),
            }
        }
    }
}

/// [`RefusalReason::FoldUnsavable`]'s rendering (Rule F, R8).
fn fold_unsavable(
    f: &mut fmt::Formatter<'_>,
    chamber: &ChamberId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let (path, noun) = chamber_words(chamber, words);
    let path = path.as_str();
    match form {
        Form::Full => write!(
            f,
            "cannot fold the {noun} at {path}: its path is not UTF-8, so state.json could not \
             record the fold; nothing changed"
        ),
        Form::Compact => write!(f, "cannot fold {path}: its path is not UTF-8"),
    }
}

/// [`RefusalReason::AlreadyAdded`], [`RefusalReason::AlreadyHidden`] and
/// [`RefusalReason::NotHidden`]'s rendering (Rule Pj): the path is the whole sentence, so there
/// is nothing to shed and it takes no [`Form`]. The path is another program's text and is minted
/// inert at the interpolation (`ADR-0026`).
fn project_unchanged(
    f: &mut fmt::Formatter<'_>,
    crypt: &CryptId,
    state: &str,
    words: Words,
) -> fmt::Result {
    let path = crate::domain::InertText::from_untrusted(&crypt.as_path().to_string_lossy());
    let noun = match words {
        Words::Necromancer => "the Crypt",
        Words::Plain => "the project",
    };
    write!(
        f,
        "{noun} at {} is {state}; nothing to change",
        path.as_str()
    )
}

/// A worktree row's path, minted inert (`ADR-0026`), and its noun in `words`.
fn chamber_words(chamber: &ChamberId, words: Words) -> (crate::domain::InertText, &'static str) {
    (
        crate::domain::InertText::from_untrusted(&chamber.as_path().to_string_lossy()),
        match words {
            Words::Necromancer => "Chamber",
            Words::Plain => "worktree",
        },
    )
}

/// [`RefusalReason::UnknownChamber`]'s rendering.
fn unknown_chamber(
    f: &mut fmt::Formatter<'_>,
    chamber: &ChamberId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let (path, noun) = chamber_words(chamber, words);
    let path = path.as_str();
    match form {
        Form::Full => write!(
            f,
            "no {noun} at {path} in this tick's list — it was hidden or removed since; nothing \
             was opened"
        ),
        Form::Compact => write!(f, "no {noun} at {path} now; nothing opened"),
    }
}

/// [`RefusalReason::PlaceGone`]'s rendering.
fn place_gone(
    f: &mut fmt::Formatter<'_>,
    chamber: &ChamberId,
    pane: PaneId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let (path, noun) = chamber_words(chamber, words);
    let path = path.as_str();
    let pane = pane.as_u64();
    match form {
        Form::Full => write!(
            f,
            "pane {pane} is no longer in the {noun} at {path}; nothing was focused — choose again"
        ),
        Form::Compact => write!(f, "pane {pane} left {path}; choose again"),
    }
}

/// [`RefusalReason::PlaceParked`]'s rendering.
fn place_parked(
    f: &mut fmt::Formatter<'_>,
    _chamber: &ChamberId,
    pane: PaneId,
    form: Form,
    words: Words,
) -> fmt::Result {
    let pane = pane.as_u64();
    match (form, words) {
        (Form::Full, Words::Necromancer) => write!(
            f,
            "pane {pane} is in the Shadowrealm now — a Summon never lands beside a parked pane; \
             press s again"
        ),
        (Form::Full, Words::Plain) => write!(
            f,
            "pane {pane} is parked now — a new session never starts beside a parked pane; \
             press s again"
        ),
        (Form::Compact, _) => write!(f, "pane {pane} is parked; press s again"),
    }
}

/// [`RefusalReason::ChamberFolderUnavailable`]'s rendering: why no shell can open there.
fn chamber_folder_unavailable(
    f: &mut fmt::Formatter<'_>,
    chamber: &ChamberId,
    folder: &crate::git_facts::GitAnswer<crate::git_facts::FolderPresence>,
    form: Form,
    words: Words,
) -> fmt::Result {
    use crate::git_facts::{FolderPresence, GitAnswer};
    let (path, noun) = chamber_words(chamber, words);
    let path = path.as_str();
    let why = match folder {
        GitAnswer::Known {
            value: FolderPresence::Gone,
            ..
        } => "its folder is gone".to_owned(),
        GitAnswer::Known {
            value: FolderPresence::Present,
            ..
        } => "its folder was present, but not when this was decided".to_owned(),
        GitAnswer::Unknown(failure) => format!(
            "its folder could not be read: {}",
            crate::domain::InertText::from_untrusted(&failure.found).as_str()
        ),
        GitAnswer::NotAsked => "its folder has not been looked at yet".to_owned(),
        GitAnswer::NotApplicable(_) => "it has no folder".to_owned(),
    };
    match form {
        Form::Full => write!(
            f,
            "cannot open a shell at the {noun} {path}: {why}; nothing was opened"
        ),
        Form::Compact => write!(f, "no shell at {path}: {why}"),
    }
}

/// [`RefusalReason::CannotHideNoFolder`]'s rendering (Rule Pj, step0-r7 F-3).
fn cannot_hide_no_folder(f: &mut fmt::Formatter<'_>, form: Form, words: Words) -> fmt::Result {
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "(no folder) holds Sessions whose folder was never recorded; it has no path to hide. \
             Bury them instead"
        ),
        (Words::Necromancer, Form::Compact) => {
            write!(f, "(no folder) cannot be hidden; Bury its Sessions")
        }
        (Words::Plain, Form::Full) => write!(
            f,
            "(no folder) holds sessions whose folder was never recorded; it has no path to hide. \
             Hide them instead"
        ),
        (Words::Plain, Form::Compact) => {
            write!(f, "(no folder) cannot be hidden; hide its sessions")
        }
    }
}

/// [`RefusalReason::NothingFolded`]'s rendering (Rule Ln).
fn nothing_folded(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "{session} has no lineage folded behind it — nothing to show or hide",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "{session} has no older sessions folded behind it — nothing to show or hide",
        ),
        // Identical in both vocabularies: "lineage"/"older sessions" is exactly the clause
        // the compact form sheds.
        (Words::Necromancer | Words::Plain, Form::Compact) => {
            write!(f, "{session}: nothing folded")
        }
    }
}

/// [`RefusalReason::NotRaised`]'s rendering (Rule B).
fn not_raised(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    buried: bool,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    // "not Raised"/"not shown", never "not tracked": Track is retired as the verb (CONTEXT.md
    // "Raise"), and the rendering says so too — "untrack" is the record-level word
    // (`TrackingState`), never a word this Card-facing refusal may use (QA finding, 2026-08-10).
    //
    // `why` depends on `(words, buried)` alone, never on `form` — computed once here rather than
    // once per `(words, form)` arm below, where the Full and Compact arms of the same vocabulary
    // used to carry the identical `if buried {..} else {..}` twice.
    let why = match (words, buried) {
        (Words::Necromancer, true) => "already buried",
        (Words::Necromancer, false) => "not Raised",
        (Words::Plain, true) => "already hidden",
        (Words::Plain, false) => "not shown",
    };
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Bury {session}: it is {why}, so there is nothing to Bury"
        ),
        (Words::Necromancer, Form::Compact) => write!(f, "cannot Bury {session}: it is {why}"),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Hide {session}: it is {why}, so there is nothing to Hide"
        ),
        (Words::Plain, Form::Compact) => write!(f, "cannot Hide {session}: it is {why}"),
    }
}

/// [`RefusalReason::TargetUnobserved`]'s rendering (Rule Tg, `ADR-0017`).
///
/// Names the pane by id and nothing else. Every other pane-naming surface renders
/// `agentlemancer_ui::describe_pane`'s whole sentence — "your `zsh` pane in /Users/you/git/agentlemancer" —
/// but that sentence is built from *an observation*, and the entire content of this refusal is
/// that there is no observation. Describing the pane here would be inventing exactly the fact
/// whose absence is the message.
fn target_unobserved(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    pane: PaneId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let pane = pane.as_u64();
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot cast {session} at pane {pane}: this tick did not observe that pane, so \
             there is nowhere to land it; arm it again and point at a pane that is still there",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot cast {session} at pane {pane}: not observed this tick; arm it again",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot send {session} to pane {pane}: this tick did not observe that pane, so \
             there is nowhere to land it; pick it again and point at a pane that is still there",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot send {session} to pane {pane}: not observed this tick; pick it again",
        ),
    }
}

/// [`RefusalReason::NothingToCall`]'s rendering (Rule P).
fn nothing_to_call(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Call {session}: it is Dead, so there is no live pane to bring here; \
             Resurrect it instead — that brings it here",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Call {session}: Dead; Resurrect it to bring it here",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Bring {session} here: it is Dead, so there is no live pane to bring here; \
             Resume it instead — that brings it here",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot Bring {session} here: Dead; Resume it to bring it here",
        ),
    }
}

/// [`RefusalReason::CallPaneNotVerified`]'s rendering (Rule P).
fn call_pane_not_verified(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    state: CardState,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let state = state_label(state);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Call {session}: it is {state}, but none of its panes was verified this tick, so \
             there is nothing to bring here yet; the next tick may verify one",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Call {session}: no pane verified yet; wait for the next tick",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Bring {session} here: it is {state}, but none of its panes was verified \
             this tick, so there is nothing to bring here yet; the next tick may verify one",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot Bring {session} here: no pane verified yet; wait for the next tick",
        ),
    }
}

/// [`RefusalReason::Detached`]'s rendering (Rules J and P).
///
/// The remedies that suggest themselves are the two this refusal may **never** name: Resurrect is
/// refused on a living Card ([`RefusalReason::NotDead`]) and the come-here gesture on a living
/// Card is Call, which is this refusal again — either would walk the user into a second refusal
/// (the variant's own documentation carries the ruling). So it says what is true, says that no
/// later tick changes it, and then names the one action that *does* work on a Card there is
/// nowhere to go to: **Bury**, which untracks it and touches the running Session not at all
/// (CONTEXT.md "Bury").
fn detached(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    state: CardState,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let state = state_label(state);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot go to {session}: it is {state} with no terminal of its own — a detached or \
             background run, so there is no pane anywhere to jump to or bring here, now or later. \
             Bury it if you no longer want it in the list",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot go to {session}: no terminal, now or later; Bury it if you no longer want it",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot go to {session}: it is {state} with no terminal of its own — a detached or \
             background run, so there is no pane anywhere to jump to or bring here, now or later. \
             Hide it if you no longer want it in the list",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot go to {session}: no terminal, now or later; Hide it if you no longer want it",
        ),
    }
}

/// [`RefusalReason::JustSpawned`]'s rendering (Rules R and P) — the refusal that says agentlemancer
/// already did the thing, and deliberately offers no way to do it twice.
///
/// The age is rendered in whole seconds, floored, because that is the resolution the fact has:
/// the receipt is at most three quarters of a minute old by construction, and a millisecond count
/// would read as a precision the user cannot act on. A negative age (a stamp from the future —
/// `reconcile`'s Rule F carries them as read rather than clamping) renders as `0s`, which is the
/// honest floor of "just now" without inventing a direction for a clock that is wrong.
fn just_spawned(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    millis: i64,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let seconds = millis.max(0) / 1_000;
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "already starting {session}: agentlemancer resumed it {seconds}s ago and it has not \
             reported in yet, so this would start a second process on one Session; wait for the \
             next few ticks, or press s to Summon a genuinely new Session here",
        ),
        // Both honest ways forward survive here, and the explanation of *why* there is no third
        // one is what pays for them: a user who is told only "already starting" presses the key
        // again, which is the exact press this refusal exists to stop.
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "already resumed {session} {seconds}s ago; wait, or press s to Summon a new one",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "already starting {session}: agentlemancer resumed it {seconds}s ago and it has not \
             reported in yet, so this would start a second process on one session; wait for the \
             next few ticks, or press s to Start a genuinely new session here",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "already resumed {session} {seconds}s ago; wait, or press s to Start a new one",
        ),
    }
}

/// [`RefusalReason::PaneNotVerified`]'s rendering (Rule J).
fn pane_not_verified(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    state: CardState,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let state = state_label(state);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Jump to {session}: it is {state}, but none of its panes was verified this \
             tick, so there is nowhere to jump yet; the next tick may verify one",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Jump to {session}: no pane verified yet; wait for the next tick",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot go to {session}: it is {state}, but none of its panes was verified this \
             tick, so there is nowhere to go yet; the next tick may verify one",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot go to {session}: no pane verified yet; wait for the next tick",
        ),
    }
}

/// [`RefusalReason::JumpIntoShadowrealm`]'s rendering (Rule J).
fn jump_into_shadowrealm(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Jump to {session}: its pane is in the shadowrealm, which is where \
             things go to stay out of sight; press backspace to bring it here instead",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Jump to {session}: shadowrealm; press backspace to bring it here",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot go to {session}: its pane is parked, out of sight; press backspace to \
             bring it here instead",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot go to {session}: parked; press backspace to bring it here",
        ),
    }
}

/// [`RefusalReason::CallJustSpawned`]'s rendering (Rule P) — the smaller, truer half of
/// [`just_spawned`]: a Call moves a pane, so the only thing missing is the pane.
fn call_just_spawned(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    millis: i64,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let seconds = millis.max(0) / 1_000;
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot bring {session} here yet: agentlemancer started a pane for it {seconds}s ago and \
             nothing has linked it to this Session yet, so there is nothing to move; the next few \
             ticks will link one",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot bring {session} here yet: agentlemancer started a pane for it {seconds}s ago and \
             nothing has linked it to this session yet, so there is nothing to move; the next few \
             ticks will link one",
        ),
        // Identical in both vocabularies: "Session"/"session" is exactly the clause the
        // compact form sheds.
        (Words::Necromancer | Words::Plain, Form::Compact) => write!(
            f,
            "cannot bring {session} here yet: its pane started {seconds}s ago; wait",
        ),
    }
}

/// [`RefusalReason::Contested`]'s rendering (Rules J, P and X) — the one sentence that states
/// what `reconcile` knows and stops, because the honest remedy is not agentlemancer's to perform.
fn contested(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    panes: &[PaneId],
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let count = panes.len();
    let list = pane_list(panes);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "will not act on {session}: {count} processes are running this one Session right now, \
             in {list} — agentlemancer will not choose between them, and ending the wrong one loses \
             that agent's work. Go to one of those panes and quit that agent yourself; the Card \
             is whole again as soon as one is left",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "will not act on {session}: {count} processes are running this one session right now, \
             in {list} — agentlemancer will not choose between them, and ending the wrong one loses \
             that agent's work. Go to one of those panes and quit that agent yourself; the row \
             is whole again as soon as one is left",
        ),
        // The pane list *is* the remedy here — the user walks to one of them — so it survives
        // with the instruction, and the reasoning is what pays. Identical in both vocabularies:
        // neither "Session"/"session" nor "Card"/"row" survives into the compact form.
        (Words::Necromancer | Words::Plain, Form::Compact) => write!(
            f,
            "will not act on {session}: it runs {count} times; quit one, in {list}",
        ),
    }
}

/// `pane 8 and pane 9`, or `pane 8, pane 9 and pane 11` — [`contested`]'s only helper.
///
/// Spelled out rather than debug-printed because this sentence is the whole remedy: a user reads
/// it and walks to those panes, so it has to read like something a person wrote.
fn pane_list(panes: &[PaneId]) -> String {
    let names: Vec<String> = panes
        .iter()
        .map(|pane| format!("pane {}", pane.as_u64()))
        .collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => "no pane this tick could place".to_owned(),
    }
}

/// [`RefusalReason::NothingToSlay`]'s rendering (Rule X).
fn nothing_to_slay(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Slay {session}: it is Dead — its agent has already ended, so there is \
             nothing to ask",
        ),
        (Words::Necromancer, Form::Compact) => {
            write!(f, "cannot Slay {session}: it is Dead — already ended")
        }
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Quit {session}: it is Dead — its agent has already ended, so there is \
             nothing to ask",
        ),
        (Words::Plain, Form::Compact) => {
            write!(f, "cannot Quit {session}: it is Dead — already ended")
        }
    }
}

/// [`RefusalReason::NoAttributableProcess`]'s rendering (Rule X) — the refusal with no remedy
/// but the next tick, and deliberately so.
fn no_attributable_process(
    f: &mut fmt::Formatter<'_>,
    card: &CardId,
    state: CardState,
    title: &str,
    form: Form,
    words: Words,
) -> fmt::Result {
    let session = session_reference(title, &card.session);
    let state = state_label(state);
    let harness = card.harness.wire_name();
    match (words, form) {
        (Words::Necromancer, Form::Full) => write!(
            f,
            "cannot Slay {session}: it is {state}, but this tick cannot identify exactly one \
             {harness} process for it, and agentlemancer never signals a process it is not sure of; \
             the next tick may identify one",
        ),
        (Words::Necromancer, Form::Compact) => write!(
            f,
            "cannot Slay {session}: no single process to signal; wait for the next tick",
        ),
        (Words::Plain, Form::Full) => write!(
            f,
            "cannot Quit {session}: it is {state}, but this tick cannot identify exactly one \
             {harness} process for it, and agentlemancer never signals a process it is not sure of; \
             the next tick may identify one",
        ),
        (Words::Plain, Form::Compact) => write!(
            f,
            "cannot Quit {session}: no single process to signal; wait for the next tick",
        ),
    }
}

/// The plain label of a Card state, for the one-sentence renderings above.
///
/// Exhaustive by hand rather than derived, so a new state cannot slip into a message as a
/// debug spelling (CONTEXT.md "Card states": the labels stay plain).
const fn state_label(state: CardState) -> &'static str {
    match state {
        CardState::Dead => "Dead",
        CardState::Busy => "Busy",
        CardState::Waiting => "Waiting",
        CardState::Idle => "Idle",
        CardState::Unknown => "Unknown",
        CardState::Done => "Done",
    }
}

/// Turns one `Intent` into what to do about it, against this tick's truth.
///
/// Pure and infallible: no I/O, no clock, no randomness, no `Result`, and no mutation of any
/// argument — `tracking` is borrowed and any change comes back as a
/// [`Command::SaveTracking`] holding an edited copy. The rules are Rules A, S, R, J, P, X, B, K,
/// N, C, Ln, and M in the module documentation; that text is the contract, not a summary of it.
///
/// Determinism is part of the promise: the same four arguments always produce the same
/// `Planned`, and the returned `Vec<Command>` is ordered — for Rename, the local alias is
/// saved before the native write-through is attempted.
#[must_use]
pub fn plan(
    intent: Intent,
    derived: &Derived,
    tracking: &TrackingState,
    facts: &PlanFacts,
) -> Planned {
    match intent {
        Intent::Summon {
            harness,
            folder,
            placement,
        } => plan_summon(harness, folder, placement, facts),
        Intent::Resurrect {
            card,
            placement,
            confirmed,
        } => plan_resurrect(card, placement, confirmed, derived, facts),
        Intent::Jump { card } => plan_jump(card, derived),
        Intent::Call { card, placement } => plan_call(card, placement, derived, facts),
        Intent::Slay { card, confirmed } => plan_slay(card, confirmed, derived),
        Intent::Bury { card } => plan_bury(card, derived, tracking),
        Intent::Undo { candidate } => plan_undo(tracking, candidate.as_ref()),
        Intent::ArchiveWorktree {
            folder,
            detached_head,
            toplevel,
        } => plan_archive_worktree(
            &folder,
            toplevel.as_deref(),
            derived,
            facts,
            tracking,
            detached_head.as_ref(),
        ),
        Intent::RemoveWorktree {
            folder,
            facts: removal,
            answer,
        } => plan_remove_worktree(&folder, removal.as_deref(), &answer, derived, tracking),
        Intent::ForceRemoveWorktree {
            offer,
            typed,
            facts,
            loss,
            locked,
        } => plan_force_remove_worktree(
            &offer,
            &typed,
            (facts.as_deref(), loss.as_deref(), locked.as_ref()),
            derived,
            tracking,
        ),
        Intent::Sweep {
            crypt,
            picks,
            answer,
        } => plan_sweep(crypt, picks, answer, derived),
        Intent::Raise { session } => plan_raise(session, tracking),
        Intent::Rename { card, alias } => plan_rename(card, alias, derived, tracking),
        Intent::SetFold { fold, folded } => plan_set_fold(fold, folded, derived, tracking),
        Intent::AddCrypt { crypt } => plan_project(ProjectVerb::Add, crypt, tracking),
        Intent::HideCrypt { crypt } => plan_project(ProjectVerb::Hide, crypt, tracking),
        Intent::UnhideCrypt { crypt } => plan_project(ProjectVerb::Unhide, crypt, tracking),
        Intent::GoToChamber { chamber, choice } => plan_go_to_chamber(&chamber, choice, derived),
        Intent::Zoom => plan_zoom(facts.own_pane),
        Intent::SummonWithChamber {
            harness,
            chamber,
            title,
            landing,
        } => plan_summon_with_chamber(harness, chamber, title, landing, derived, facts),
    }
}

/// Rule Z: one [`Command::SetZoom`] the opposite way from what the fresh observation of
/// agentlemancer's own pane says, or the refusal naming why there is none.
fn plan_zoom(own_pane: OwnPaneFact) -> Planned {
    let refuse = |reason| {
        Planned::Refuse(Refusal {
            refused: Intent::Zoom,
            reason,
        })
    };
    match own_pane {
        OwnPaneFact::Observed { pane, zoomed } => Planned::Do(
            Command::SetZoom {
                pane: crate::ports::OwnPane(pane),
                zoom: if zoomed {
                    crate::ports::Zoom::Out
                } else {
                    crate::ports::Zoom::In
                },
            },
            Vec::new(),
        ),
        OwnPaneFact::Stale { age, .. } => refuse(RefusalReason::OwnPaneStale { age_millis: age }),
        OwnPaneFact::Unobserved { pane } => refuse(RefusalReason::OwnPaneUnobserved { pane }),
        OwnPaneFact::NotInWezterm => refuse(RefusalReason::NotInsideWezterm),
    }
}

/// Rule C's refusal, or `None` when the Card is not contested — the one gate Jump, Call and Slay
/// share.
///
/// A free function rather than three copies because all three ask the identical question of the
/// identical field and must give the identical answer; `refused` is the only thing that differs,
/// and it is the `Intent` the caller was already holding.
fn contested_refusal(found: &Card, refused: Intent) -> Option<Planned> {
    let contested = found.contested.as_ref()?;
    Some(Planned::Refuse(Refusal {
        refused,
        reason: RefusalReason::Contested {
            card: found.id.clone(),
            panes: contested.panes(),
            title: found.title.clone(),
        },
    }))
}

/// The Card named `id` in this tick's `Derived`, or `None` when it is absent (Rule A).
fn find_card<'a>(derived: &'a Derived, id: &CardId) -> Option<&'a Card> {
    derived.cards.iter().find(|card| card.id == *id)
}

/// Whether `facts` was actually gathered for `folder` — `plan_summon`'s and `plan_resurrect`'s
/// shared guard (M6). A mismatch is refused
/// exactly like `folder_exists: false`, by the caller treating this as the confirmation it
/// withholds: nothing here invents a folder, and nothing here trusts one it cannot vouch for.
fn facts_are_for(facts: &PlanFacts, folder: &std::path::Path) -> bool {
    facts.folder == folder
}

/// Rule S — Summon.
fn plan_summon(
    harness: HarnessKind,
    folder: PathBuf,
    placement: Placement,
    facts: &PlanFacts,
) -> Planned {
    if facts.folder_exists && facts_are_for(facts, &folder) {
        Planned::Do(
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness,
                cwd: folder,
                kind: SpawnKind::Fresh,
                placement,
                // A fresh Session has no folder of its own yet, so there is none to be gone.
            }),
            Vec::new(),
        )
    } else {
        Planned::Refuse(Refusal {
            refused: Intent::Summon {
                harness,
                folder: folder.clone(),
                placement,
            },
            reason: RefusalReason::FolderUnavailable { folder },
        })
    }
}

/// Rule Sl — Summon landing with a worktree (`ADR-0044`). The folder is Rule S's check: present
/// and gathered for this very folder. A new tab needs nothing more — the worktree `n` just
/// created is drawn by the next gather — while a split beside a place needs the row drawn, the
/// place among its places this tick and not parked.
fn plan_summon_with_chamber(
    harness: HarnessKind,
    chamber: ChamberId,
    title: Option<crate::domain::InertText>,
    landing: LandingChoice,
    derived: &Derived,
    facts: &PlanFacts,
) -> Planned {
    let refuse = |chamber: ChamberId, title, reason| {
        Planned::Refuse(Refusal {
            refused: Intent::SummonWithChamber {
                harness,
                chamber,
                title,
                landing,
            },
            reason,
        })
    };
    let folder = chamber.as_path();
    if !(facts.folder_exists && facts_are_for(facts, folder)) {
        let reason = RefusalReason::FolderUnavailable {
            folder: folder.to_path_buf(),
        };
        return refuse(chamber, title, reason);
    }
    let cwd = folder.to_path_buf();
    match landing {
        LandingChoice::NewTab => Planned::Do(
            Command::SpawnLanding(LandingSpawn {
                harness,
                cwd,
                at: LandingAt::NewTab { title },
            }),
            Vec::new(),
        ),
        LandingChoice::Beside(pane) => {
            let Some(row) = derived
                .crypts
                .iter()
                .flat_map(|crypt| &crypt.chambers)
                .find(|row| row.id == chamber)
            else {
                let reason = RefusalReason::UnknownChamber {
                    chamber: chamber.clone(),
                };
                return refuse(chamber, title, reason);
            };
            match row.places.iter().find(|place| place.pane.pane() == pane) {
                None => {
                    let reason = RefusalReason::PlaceGone {
                        chamber: chamber.clone(),
                        pane,
                    };
                    refuse(chamber, title, reason)
                }
                Some(place) if place.parked => {
                    let reason = RefusalReason::PlaceParked {
                        chamber: chamber.clone(),
                        pane,
                    };
                    refuse(chamber, title, reason)
                }
                Some(place) => Planned::Do(
                    Command::SpawnLanding(LandingSpawn {
                        harness,
                        cwd,
                        at: LandingAt::Beside(place.pane.clone()),
                    }),
                    Vec::new(),
                ),
            }
        }
    }
}

/// Rule R — Resurrect.
fn plan_resurrect(
    card: CardId,
    placement: Placement,
    confirmed: bool,
    derived: &Derived,
    facts: &PlanFacts,
) -> Planned {
    let refused = |card: CardId| Intent::Resurrect {
        card,
        placement,
        confirmed,
    };
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::UnknownCard { card },
        });
    };

    // Rule R's receipt clause (`ADR-0007`), checked before `NotDead`: by the time a receipt
    // exists `reconcile` already reads the Card as `Unknown`, so a naive ordering would answer
    // `NotDead` — true, and useless, because its remedy says nothing about the pane already on
    // its way. `PlanFacts::just_spawned` is read directly rather than through `found.state`
    // because it may be a keystroke younger than the tick `derived` was built from.
    if let Some(millis) = facts.just_spawned {
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::JustSpawned {
                card,
                millis,
                title,
            },
        });
    }

    if found.state != CardState::Dead {
        let state = found.state;
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::NotDead { card, state, title },
        });
    }

    // Rule Tg (`ADR-0017`): a cast names a pane, and the facts must be *for that pane*. Checked
    // before the folder chain below, because the target's own `cwd` is one of that chain's rungs.
    if let Some(pane) = cast_target(placement)
        && !target_facts_are_for(facts, pane)
    {
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::TargetUnobserved { card, pane, title },
        });
    }

    let card_folder = found.folder.clone();
    let title = found.title.clone();
    let facts_match = facts_are_for(facts, &card_folder);
    // **Resurrect opens what can open** (`ADR-0017`). Three rungs, in this order, and the third
    // is new: the Session's own folder, then the repository root, then — only for a **cast** —
    // the target pane's own working directory. The cast rung is last because it is the one the
    // user did not name: pointing at a pane says where the Session should *appear*, and only
    // where nothing else can answer does it also say where it should *live*.
    let cwd = if facts.folder_exists && facts_match {
        card_folder.clone()
    } else if facts_match && let RepoRoot::Root(root) = &facts.repo_root {
        root.clone()
    } else if let Some(cwd) = cast_target(placement)
        .and(facts.target.as_ref())
        .and_then(|target| target.cwd.clone())
    {
        cwd
    } else {
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::ResurrectionFolderGone {
                card: card.clone(),
                folder: card_folder,
                title,
            },
        });
    };
    // The one fact the shell cannot re-derive without repeating this whole chain: whether the
    // Session is opening anywhere other than the folder it remembers. `Some` is what earns the
    // adopted-home clause (Claude Code) or the read-only warning (opencode).
    let gone_folder = (cwd != card_folder).then_some(card_folder);

    // Rule R's Lineage clause (`ADR-0012`): a Superseded Card's Resurrect forks a new line rather
    // than rejoining the one the user is probably looking for, and the surface says so before it
    // happens — checked last, after every hard refusal above, so the question is never asked for
    // an action that could not run anyway.
    if found.lineage.superseded && !confirmed {
        return Planned::NeedsConfirm(Confirmation {
            on_confirm: Intent::Resurrect {
                card: card.clone(),
                placement,
                confirmed: true,
            },
            reason: ConfirmationReason::ResurrectSuperseded { card, title },
            default: ConfirmationDefault::Yes,
        });
    }

    let harness = card.harness;
    let session = card.session.clone();
    Planned::Do(
        Command::Spawn(SpawnRequest {
            harness,
            cwd,
            kind: SpawnKind::Resume { session },
            placement,
            gone_folder,
        }),
        Vec::new(),
    )
}

/// The pane a **cast** is aimed at, or `None` for every ordinary arrival (`ADR-0017`).
///
/// The one place a [`Placement`] is destructured for its target, so no rule can read the target
/// from one placement and its own decision from another. Exhaustive, no `_` arm: a placement added
/// later must say whether it names a pane.
const fn cast_target(placement: Placement) -> Option<PaneId> {
    match placement {
        Placement::SplitRight | Placement::NewTab | Placement::NewWindow => None,
        Placement::AtPane(pane) => Some(pane),
    }
}

/// Whether `facts` describes the pane a cast named — Rule Tg's cross-check (`ADR-0017`).
///
/// The target's twin of [`facts_are_for`], and it exists for the same M6 reason: `plan` cannot go
/// and observe the pane itself, so instead of trusting that the shell observed the *right* one, it
/// compares. `None` is a mismatch, not a pass — a caller who gathered no target facts gathered no
/// evidence, and the honest reading of no evidence is that the pane was not observed.
fn target_facts_are_for(facts: &PlanFacts, pane: PaneId) -> bool {
    facts
        .target
        .as_ref()
        .is_some_and(|target| target.pane == pane)
}

/// Rule J — Jump.
fn plan_jump(card: CardId, derived: &Derived) -> Planned {
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: Intent::Jump { card: card.clone() },
            reason: RefusalReason::UnknownCard { card },
        });
    };

    let state = found.state;
    let pane = found.pane.clone();
    let title = found.title.clone();
    // Rule C first, ahead of everything including the Shadowrealm: with two processes running one
    // Session there is no "the" pane to go to, and whichever one a rule below happened to name
    // would be a coin toss the user cannot see.
    if let Some(refusal) = contested_refusal(found, Intent::Jump { card: card.clone() }) {
        return refusal;
    }
    // Rule W: a Card whose pane is parked is not somewhere to go — the whole point of the
    // Shadowrealm is that the user is *not* looking at it. Checked before the state, because it
    // is true whatever the agent in there happens to be doing.
    if found.shadowrealm {
        return Planned::Refuse(Refusal {
            refused: Intent::Jump { card: card.clone() },
            reason: RefusalReason::JumpIntoShadowrealm { card, title },
        });
    }
    match state {
        CardState::Dead => Planned::Refuse(Refusal {
            refused: Intent::Jump { card: card.clone() },
            reason: RefusalReason::CardIsDead { card, title },
        }),
        CardState::Busy
        | CardState::Waiting
        | CardState::Idle
        | CardState::Unknown
        | CardState::Done => match pane {
            Some(pane) => Planned::Do(Command::Activate(pane), Vec::new()),
            // Rule Dt before the generic refusal: a detached Session has no pane because it has
            // no *terminal*, so "the next tick may verify it" would be a promise no tick can
            // keep (ADR-0006). The better-informed refusal wins.
            None if found.detached => Planned::Refuse(Refusal {
                refused: Intent::Jump { card: card.clone() },
                reason: RefusalReason::Detached { card, state, title },
            }),
            None => Planned::Refuse(Refusal {
                refused: Intent::Jump { card: card.clone() },
                reason: RefusalReason::PaneNotVerified { card, state, title },
            }),
        },
    }
}

/// Rule P — Call.
fn plan_call(card: CardId, placement: Placement, derived: &Derived, facts: &PlanFacts) -> Planned {
    let refused = |card: CardId| Intent::Call { card, placement };
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::UnknownCard { card },
        });
    };

    // Rule C, first for Rule J's reason verbatim.
    if let Some(refusal) = contested_refusal(found, refused(card.clone())) {
        return refusal;
    }

    // Rule Tg (`ADR-0017`), checked after Contested and before everything a *later* tick could
    // change: a target that was never observed is not a race the user should be asked to re-run
    // into, it is a destination that is not there.
    if let Some(pane) = cast_target(placement)
        && !target_facts_are_for(facts, pane)
    {
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::TargetUnobserved { card, pane, title },
        });
    }

    // Rule P's receipt clause (`ADR-0007`), and note what it is **not** conditioned on: the
    // receipt alone refuses nothing here. A Call is a pane move — it can never start a process —
    // so the only thing a fresh spawn can cost it is the pane, and a Card the argv channel
    // already linked (which can happen on the very next tick) is Called like any other. Checked
    // ahead of the state so a `Dead` Card whose spawn has not landed answers this instead of
    // `NothingToCall`, whose remedy is a Resurrect that Rule R would then refuse — walking the
    // user into a second refusal is the defect `Detached`'s own prose already refuses to repeat.
    // `detached` is left ahead of it: "there is no terminal, now or ever" outranks "a pane is
    // coming".
    if found.pane.is_none()
        && !found.detached
        && let Some(millis) = facts.just_spawned
    {
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::CallJustSpawned {
                card,
                millis,
                title,
            },
        });
    }

    let state = found.state;
    let pane = found.pane.clone();
    let title = found.title.clone();
    match state {
        CardState::Dead => Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::NothingToCall { card, title },
        }),
        CardState::Busy
        | CardState::Waiting
        | CardState::Idle
        | CardState::Unknown
        | CardState::Done => match pane {
            Some(pane) => Planned::Do(Command::MovePane { pane, placement }, Vec::new()),
            // Rule Dt, exactly as Rule J applies it: there is no pane to move because there is no
            // terminal for one to be in, and no later tick changes that.
            None if found.detached => Planned::Refuse(Refusal {
                refused: refused(card.clone()),
                reason: RefusalReason::Detached { card, state, title },
            }),
            None => Planned::Refuse(Refusal {
                refused: refused(card.clone()),
                reason: RefusalReason::CallPaneNotVerified { card, state, title },
            }),
        },
    }
}

/// Rule X — Slay.
///
/// The order of the three gates is contract, not incident: both refusals are decided before the
/// question is asked, so nobody confirms an action that was never going to happen (Rule B's own
/// ordering, for the same reason).
fn plan_slay(card: CardId, confirmed: bool, derived: &Derived) -> Planned {
    let refused = |card: CardId| Intent::Slay { card, confirmed };
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::UnknownCard { card },
        });
    };

    let state = found.state;
    let agent = found.agent.clone();
    let title = found.title.clone();
    match state {
        CardState::Dead => {
            return Planned::Refuse(Refusal {
                refused: refused(card.clone()),
                reason: RefusalReason::NothingToSlay { card, title },
            });
        }
        CardState::Busy
        | CardState::Waiting
        | CardState::Idle
        | CardState::Unknown
        | CardState::Done => {}
    }

    // Rule C, ahead of the attribution gate. `NoAttributableProcess` would also fire here and it
    // is *true* — this tick cannot identify exactly one process — but its remedy, "the next tick
    // may identify one", is a promise no tick can keep while both bodies run, and this is the one
    // action where following the wrong answer ends somebody's work. The better-informed refusal
    // wins, and it is the same one Jump and Call give.
    if let Some(refusal) = contested_refusal(found, refused(card.clone())) {
        return refusal;
    }

    // The only way to a `SignalAgent` is through a process `reconcile` attributed this tick.
    // There is deliberately no branch that constructs one from anything else.
    let Some(process) = agent else {
        return Planned::Refuse(Refusal {
            refused: refused(card.clone()),
            reason: RefusalReason::NoAttributableProcess { card, state, title },
        });
    };

    if !confirmed {
        return Planned::NeedsConfirm(Confirmation {
            on_confirm: Intent::Slay {
                card: card.clone(),
                confirmed: true,
            },
            reason: ConfirmationReason::SlayLive {
                card,
                state,
                process,
                title,
            },
            default: ConfirmationDefault::Yes,
        });
    }

    Planned::Do(Command::SignalAgent { process }, Vec::new())
}

/// A copy of `tracking` with `card` moved from `tracked` into `buried` (Rule B).
///
/// It leaves `adopted` alone, which is the whole point of that set: this is **the user burying**,
/// so the burial carries no adoption provenance and Rule T will never resurface it on its own
/// (`ADR-0011`). Burying a Card the first-start pass had already buried is not reachable — a
/// buried Card has no sidebar entry to Bury — but if it were, the record would still have to move
/// to the user, so the removal below is stated rather than assumed.
pub(crate) fn bury_in_tracking(tracking: &TrackingState, card: &CardId) -> TrackingState {
    let mut next = tracking.clone();
    // One insert, not three: recording `Standing::Buried` for `card` already replaces whatever it
    // was before (`Standing::Raised`, and there is no separate `adopted` entry left to remove —
    // M1).
    next.standing.insert(card.clone(), Standing::Buried);
    next
}

/// Rule B — Bury.
///
/// Asks nothing, in any state (`ADR-0020`, D1): the confirmation this rule used to raise for a
/// live Card is gone, not bypassed — `ConfirmationReason::ArchiveWorktree` is the only
/// `NeedsConfirm` this whole module still raises for an untracking action, and it is raised by
/// the shell, after the fact, never by this function.
fn plan_bury(card: CardId, derived: &Derived, tracking: &TrackingState) -> Planned {
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: Intent::Bury { card: card.clone() },
            reason: RefusalReason::UnknownCard { card },
        });
    };

    // A Card the record does not track has nothing to untrack, and saving the record unchanged
    // would announce an action that did nothing (Rule B).
    if !tracking.tracked().contains(&card) {
        let buried = tracking.buried().contains(&card);
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: Intent::Bury { card: card.clone() },
            reason: RefusalReason::NotRaised {
                card,
                buried,
                title,
            },
        });
    }

    Planned::Do(
        Command::SaveTracking(bury_in_tracking(tracking, &card)),
        Vec::new(),
    )
}

/// Rule U — Undo (`ADR-0020`, D3).
///
/// `candidate` is [`Intent::Undo`]'s own payload — the shell's one-step, in-memory record of the
/// latest successfully persisted Bury, re-attached by `Shell::act` immediately before this is
/// called — never derived here, because whether a Bury *completed* is a fact about what actually
/// got written, not something this pure function could reconstruct from a tick's truth. Refuses
/// honestly, never silently doing nothing, when there is no candidate at all, or when `tracking`
/// no longer agrees with what that Bury actually wrote — the Card was Raised again from the
/// Finder, or the store changed underneath.
fn plan_undo(tracking: &TrackingState, candidate: Option<&UndoCandidate>) -> Planned {
    let Some(candidate) = candidate else {
        return Planned::Refuse(Refusal {
            refused: Intent::Undo { candidate: None },
            reason: RefusalReason::NothingToUndo,
        });
    };
    let stale = || {
        Planned::Refuse(Refusal {
            refused: Intent::Undo {
                candidate: Some(candidate.clone()),
            },
            reason: RefusalReason::NothingToUndo,
        })
    };

    let mut next = tracking.clone();
    match candidate {
        UndoCandidate::Bury {
            card,
            previous,
            set_to,
        } => {
            // D3: the slot is valid only while this tick's record still holds exactly what that
            // Bury wrote — otherwise the Card was Raised again from the Finder, or the store
            // changed underneath, and restoring over it would undo the user's newer choice.
            if tracking.standing(card) != Some(*set_to) {
                return stale();
            }
            next.standing.insert(card.clone(), *previous);
        }
        UndoCandidate::HideCrypt { crypt } => {
            // The same rule for a hide: valid only while the project is still hidden.
            if !next.crypts_hidden.remove(crypt) {
                return stale();
            }
        }
    }
    Planned::Do(Command::SaveTracking(next), Vec::new())
}

/// Rule Gw — go to a worktree (`ADR-0031`, F-14). Revalidates the UI's choice
/// against this tick's `Derived` (r5 F-5): a row no longer drawn is [`RefusalReason::UnknownChamber`],
/// a place no longer among its places is [`RefusalReason::PlaceGone`], and a new shell needs the
/// folder **known** present. A parked place is Called (its pane moved to the default arrival);
/// any other place is activated.
fn plan_go_to_chamber(chamber: &ChamberId, choice: GoChoice, derived: &Derived) -> Planned {
    let refuse = |reason| {
        Planned::Refuse(Refusal {
            refused: Intent::GoToChamber {
                chamber: chamber.clone(),
                choice,
            },
            reason,
        })
    };
    let Some(row) = derived
        .crypts
        .iter()
        .flat_map(|crypt| &crypt.chambers)
        .find(|row| row.id == *chamber)
    else {
        return refuse(RefusalReason::UnknownChamber {
            chamber: chamber.clone(),
        });
    };
    let placement = match choice {
        GoChoice::Place(pane) => {
            return match row.places.iter().find(|place| place.pane.pane() == pane) {
                Some(place) if place.parked => Planned::Do(
                    Command::MovePane {
                        pane: place.pane.clone(),
                        placement: Placement::SplitRight,
                    },
                    Vec::new(),
                ),
                Some(place) => Planned::Do(Command::Activate(place.pane.clone()), Vec::new()),
                None => refuse(RefusalReason::PlaceGone {
                    chamber: chamber.clone(),
                    pane,
                }),
            };
        }
        GoChoice::NewTab => ShellPlacement::NewTab,
        GoChoice::InPortal => ShellPlacement::Portal,
    };
    match &row.folder {
        crate::git_facts::GitAnswer::Known {
            value: crate::git_facts::FolderPresence::Present,
            ..
        } => Planned::Do(
            Command::SpawnShell(ShellSpawnRequest {
                cwd: chamber.as_path().to_path_buf(),
                placement,
            }),
            Vec::new(),
        ),
        folder @ (crate::git_facts::GitAnswer::Known { .. }
        | crate::git_facts::GitAnswer::Unknown(_)
        | crate::git_facts::GitAnswer::NotAsked
        | crate::git_facts::GitAnswer::NotApplicable(_)) => {
            refuse(RefusalReason::ChamberFolderUnavailable {
                chamber: chamber.clone(),
                folder: folder.clone(),
            })
        }
    }
}

/// Which of the three project writes [`plan_project`] plans (`ADR-0031`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectVerb {
    /// [`Intent::AddCrypt`].
    Add,
    /// [`Intent::HideCrypt`].
    Hide,
    /// [`Intent::UnhideCrypt`].
    Unhide,
}

impl ProjectVerb {
    /// The [`Intent`] this verb plans for `crypt`.
    #[must_use]
    pub fn intent(self, crypt: CryptId) -> Intent {
        match self {
            Self::Add => Intent::AddCrypt { crypt },
            Self::Hide => Intent::HideCrypt { crypt },
            Self::Unhide => Intent::UnhideCrypt { crypt },
        }
    }
}

/// Rule Pj — add, hide and unhide a project (`ADR-0031`). Each is one [`Command::SaveTracking`];
/// asking for the state the record is already in is refused, never silently written, and
/// `(no folder)` (the empty path the persisted keys cannot spell) cannot be hidden.
///
/// [`plan`] routes the three project intents here. It is public because these writes read no
/// [`Derived`]: `gentle project` plans through it directly, with no tick to reconcile.
#[must_use]
pub fn plan_project(verb: ProjectVerb, crypt: CryptId, tracking: &TrackingState) -> Planned {
    let mut next = tracking.clone();
    let refusal = match verb {
        ProjectVerb::Add => {
            (!next.crypts_added.insert(crypt.clone())).then(|| RefusalReason::AlreadyAdded {
                crypt: crypt.clone(),
            })
        }
        ProjectVerb::Hide if crypt.as_path().as_os_str().is_empty() => {
            Some(RefusalReason::CannotHideNoFolder)
        }
        ProjectVerb::Hide => {
            (!next.crypts_hidden.insert(crypt.clone())).then(|| RefusalReason::AlreadyHidden {
                crypt: crypt.clone(),
            })
        }
        ProjectVerb::Unhide => {
            (!next.crypts_hidden.remove(&crypt)).then(|| RefusalReason::NotHidden {
                crypt: crypt.clone(),
            })
        }
    };
    match refusal {
        Some(reason) => Planned::Refuse(Refusal {
            refused: verb.intent(crypt),
            reason,
        }),
        None => Planned::Do(Command::SaveTracking(next), Vec::new()),
    }
}

/// Rule Ar — the archive write (`ADR-0020`, D6, D9-D11).
///
/// Re-derives and re-probes from this tick's own facts rather than trusting the offer that led
/// here (D6): the chamber must still be a linked worktree with no Raised Card in it, and D10's
/// gate (`detached_head`, [`Intent::ArchiveWorktree`]'s own payload, freshly probed by
/// `Shell::act` immediately before this is called) must still answer safe, or this refuses
/// **without calling the port** at all — the pattern every other confirmation in this module
/// already follows ([`ConfirmationReason::SlayLive`]'s own doc), applied to a path instead of a
/// pid.
///
/// # Builder's contract (`F14-I2`'s own fix)
///
/// 1. `facts.folder_exists` false → `ArchiveRefusal::FolderGone`.
/// 2. Else, `toplevel != Some(&folder)` (a fresh `git rev-parse --show-toplevel` answer for
///    `folder`, [`Intent::ArchiveWorktree::toplevel`]'s own doc explains why this cannot be
///    derived from `facts.repo_root` alone) → `ArchiveRefusal::NoLongerLinkedWorktree`. This is
///    the check that refuses an *ordinary subdirectory* of a repository (one whose ancestor walk
///    still resolves a root, but which is not itself a worktree's toplevel) — a case
///    `facts.repo_root: RepoRoot::Root(_)` alone cannot distinguish from a genuine worktree.
/// 3. Else, **the repopulation check reads `tracking`, not raw `derived.cards` membership**: a
///    Card counts as occupying this chamber only when `facts.chamber_of.get(&card.id) ==
///    Some(&ChamberId::new(folder.clone()))` **and** `!tracking.is_buried(&card.id)` — the second
///    clause is `F14-I2`'s own fix for the immediate post-Bury seam, where `derived.cards` is
///    still this tick's **pre-Bury** snapshot and would otherwise still list the very Card whose
///    Bury raised this offer as if it still occupied the chamber. Any such Card →
///    `ArchiveRefusal::ChamberRepopulated`.
/// 4. Else, `archive_safety(detached_head)` (already implemented) must be `Safe`, or this refuses
///    `ArchiveRefusal::Unsafe(reason)` with D10's own reason.
/// 5. Only once all four pass: `crate::domain::WorktreeTarget::mint(root, folder.clone())` (using
///    `facts.repo_root`'s `RepoRoot::Root(root)` — step 2 already proved `folder` **is** a
///    worktree toplevel, so the only way `mint` can still return `None` here is `root == folder`,
///    D11's main-checkout case, refused the same way) and plan
///    `Command::RemoveWorktree { target }`.
fn plan_archive_worktree(
    folder: &Path,
    toplevel: Option<&Path>,
    derived: &Derived,
    facts: &PlanFacts,
    tracking: &TrackingState,
    detached_head: Option<&DetachedHeadFacts>,
) -> Planned {
    let refuse = |reason: ArchiveRefusal| {
        Planned::Refuse(Refusal {
            refused: Intent::ArchiveWorktree {
                folder: folder.to_path_buf(),
                detached_head: detached_head.copied(),
                toplevel: toplevel.map(Path::to_path_buf),
            },
            reason: RefusalReason::ArchiveRefused(reason),
        })
    };

    // 1. D6 — the folder the offer named must still exist.
    if !facts.folder_exists {
        return refuse(ArchiveRefusal::FolderGone);
    }

    // 2. D6/F14-I2 — `folder` must still be the toplevel of a linked worktree, freshly probed:
    // this is the check that refuses an ordinary subdirectory of a repository, which an ancestor
    // walk to `facts.repo_root` alone cannot tell apart from a genuine worktree.
    if toplevel != Some(folder) {
        return refuse(ArchiveRefusal::NoLongerLinkedWorktree);
    }

    // 3. F14-I2 — repopulation reads `tracking`, not raw `derived.cards` membership: a Card
    //    occupies this chamber only when this tick's map names it here AND the record does not
    //    already bury it, so a stale pre-Bury snapshot row reads as no occupant at all.
    let chamber_id = ChamberId::new(folder.to_path_buf());
    let repopulated = derived.cards.iter().any(|card| {
        facts.chamber_of.get(&card.id) == Some(&chamber_id) && !tracking.is_buried(&card.id)
    });
    if repopulated {
        return refuse(ArchiveRefusal::ChamberRepopulated);
    }

    // 4. D10 — the gate, re-run at the confirmed seam over the fresh probe; git's own refusal
    //    (dirty, untracked, locked) is still the authority, but this gate refuses first.
    if let ArchiveSafety::Unsafe(reason) = archive_safety(detached_head) {
        return refuse(ArchiveRefusal::Unsafe(reason));
    }

    // 5. D6/D11 — mint the target from this tick's repository root. Step 2 already proved
    //    `folder` is a worktree toplevel, so the only way `mint` can still return `None` is
    //    `root == folder`, the main checkout, refused the same way.
    let RepoRoot::Root(root) = &facts.repo_root else {
        return refuse(ArchiveRefusal::NoLongerLinkedWorktree);
    };
    let Some(target) = WorktreeTarget::mint(root.clone(), folder.to_path_buf()) else {
        return refuse(ArchiveRefusal::NoLongerLinkedWorktree);
    };

    Planned::Do(Command::RemoveWorktree { target }, Vec::new())
}

/// Did burying `buried` leave a linked-worktree chamber with no Raised Card in it
/// (`ADR-0020`, D4, D5)?
///
/// Pure and direct, over the tick's own truth — never over what the sidebar happens to be
/// drawing: `cards` is this tick's [`Derived::cards`] **before** the bury took effect (it still
/// lists `buried`), and `chamber_of` is the same per-tick map [`PlanFacts::chamber_of`] carries.
/// `None` when `buried` names no chamber at all (the main checkout, or no repository — D6, D11:
/// there is nothing here for a [`crate::domain::WorktreeTarget`] to be minted from).
///
/// A **collapsed Crypt** and a **folded lineage ancestor** cannot make a chamber look empty here
/// by construction: `cards` is `Derived::cards`, which neither collapsing nor folding ever
/// removes anything from — collapsing hides rows in the sidebar's own render pass, and a folded
/// Dead ancestor is carried inside its head Card's own `lineage.folded`, never as a
/// [`Derived::cards`] entry of its own. The one case that needs an explicit check is the
/// opposite shape: `buried` was itself a lineage head with ancestors folded behind it — those
/// ancestors have no [`Derived::cards`] entry to be counted by at all, so a fold non-empty on
/// the very Card being buried is read as "this chamber is still occupied by what it hides".
#[must_use]
pub fn chamber_emptied_by_bury(
    buried: &CardId,
    cards: &[Card],
    chamber_of: &std::collections::BTreeMap<CardId, ChamberId>,
) -> Option<ChamberId> {
    // D6, D11: `buried` naming no chamber at all — the main checkout, or no repository — means
    // there is nothing here a `WorktreeTarget` could be minted from.
    let chamber = chamber_of.get(buried)?;

    // D5: any other Card this tick still places in the same chamber occupies it — Dead included,
    // "empty" never means "empty except for what you can see". A Card `chamber_of` names that
    // `Derived::cards` does not carry is an already-buried Catalog entry and never blocks.
    let occupied_by_another = cards
        .iter()
        .any(|card| card.id != *buried && chamber_of.get(&card.id) == Some(chamber));
    if occupied_by_another {
        return None;
    }

    // D5: `buried`'s own folded ancestors ride inside its head Card's `lineage.folded`, never as
    // `Derived::cards` entries of their own — a fold non-empty on the very Card being buried is
    // "this chamber is still occupied by what it hides".
    let fold_non_empty = cards
        .iter()
        .any(|card| card.id == *buried && !card.lineage.folded.is_empty());
    if fold_non_empty {
        return None;
    }

    Some(chamber.clone())
}

/// L21 on `ADR-0020`'s offer (`ADR-0043`): a Bury may offer the removal of the worktree it
/// emptied only when the Card it buried was observed Dead this tick (before the Bury —
/// `Unknown` counts as living). `true`: no offer. The removal's scope is
/// [`crate::worktree_remove::scope_refusal`]'s, which the shell asks beside this.
#[must_use]
pub fn bury_offer_blocked(buried: &CardId, cards: &[Card]) -> bool {
    cards
        .iter()
        .any(|card| card.id == *buried && card.state != CardState::Dead)
}

/// Rule Rw — a removal the operator asked for (`ADR-0043`): gates in order, each a refusal that
/// writes nothing; then the dialog (`Ask`) or the removal (`Dialog`, `Direct`).
///
/// 1. no facts → `NotObserved`;
/// 2. the folder gone, unreadable or unobserved;
/// 3. git could not say, or the folder is not a worktree's own toplevel;
/// 4. the main checkout (the target cannot be minted);
/// 5. the listing unread, the target's place on disk unknown, another worktree (or the
///    repository) beneath it, a living Session in it whether or not it has a Card, or a
///    Harness's Catalog unread — [`scope_refusal`], the same function ADR-0020's offer runs;
/// 6. `ADR-0020` D10's gate.
///
/// Then the branch verdict decides the branch step, and every Dead Raised Card in it (with its
/// folded ancestors) is Buried with it.
#[expect(
    clippy::too_many_lines,
    reason = "the removal gates in their documented order, then the branch verdict"
)]
fn plan_remove_worktree(
    folder: &Path,
    facts: Option<&crate::worktree_remove::RemovalFacts>,
    answer: &crate::worktree_remove::RemoveAnswer,
    derived: &Derived,
    tracking: &TrackingState,
) -> Planned {
    use crate::git_facts::{FolderPresence, GitAnswer};
    use crate::worktree_remove::{
        BranchChoice, BranchDeletion, BranchLine, BranchStep, BranchVerdict, KeepReason,
        Membership, RemovalRefusal, RemoveAnswer, RepoReading, WorktreeRemoval, branch_verdict,
        occupants, open_panes, scope_refusal,
    };
    let refuse = |reason: RemovalRefusal| {
        Planned::Refuse(Refusal {
            refused: Intent::RemoveWorktree {
                folder: folder.to_path_buf(),
                facts: facts.cloned().map(Box::new),
                answer: answer.clone(),
            },
            reason: RefusalReason::RemovalRefused(reason),
        })
    };
    let folder_buf = || folder.to_path_buf();

    // 1.
    let Some(facts) = facts else {
        return refuse(RemovalRefusal::NotObserved);
    };
    // 2. Absent and unreadable kept apart: a permission denial is never "gone".
    match &facts.folder {
        GitAnswer::Known {
            value: FolderPresence::Present,
            ..
        } => {}
        GitAnswer::Known {
            value: FolderPresence::Gone,
            ..
        } => {
            return refuse(RemovalRefusal::FolderGone {
                folder: folder_buf(),
            });
        }
        GitAnswer::Unknown(failure) => {
            return refuse(RemovalRefusal::FolderUnread {
                folder: folder_buf(),
                found: failure.found.clone(),
            });
        }
        GitAnswer::NotAsked | GitAnswer::NotApplicable(_) => {
            return refuse(RemovalRefusal::NotObserved);
        }
    }
    // 3. git could not say is never "not a worktree".
    let root = match &facts.repo {
        RepoReading::Repository { root, toplevel } if toplevel == folder => root,
        RepoReading::Repository { .. } | RepoReading::NotARepository => {
            return refuse(RemovalRefusal::NotAWorktree {
                folder: folder_buf(),
            });
        }
        RepoReading::Unread { found } => {
            return refuse(RemovalRefusal::RepoUnread {
                folder: folder_buf(),
                found: found.clone(),
            });
        }
        RepoReading::NotAsked => return refuse(RemovalRefusal::NotObserved),
    };
    // 4. The main checkout stays unconstructable as a target.
    let Some(target) = WorktreeTarget::mint(root.clone(), folder_buf()) else {
        return refuse(RemovalRefusal::MainCheckout {
            folder: folder_buf(),
        });
    };
    // 5–6c. The one scope function, shared with ADR-0020's offer.
    if let Some(reason) = scope_refusal(folder, facts, &derived.cards) {
        return refuse(reason);
    }
    let inside: Vec<&Card> = occupants(&derived.cards, facts, folder)
        .into_iter()
        .filter_map(|(card, found)| (found == Membership::In).then_some(card))
        .collect();
    // 7. D10.
    if let ArchiveSafety::Unsafe(reason) = archive_safety(facts.detached_head.as_ref()) {
        return refuse(RemovalRefusal::Unreferenced(reason));
    }
    let verdict = branch_verdict(facts);

    // The Bury set: every Dead Raised Card in it, and its folded Dead ancestors.
    let raised = tracking.tracked();
    let mut buried: Vec<(CardId, String)> = Vec::new();
    for card in &inside {
        if !raised.contains(&card.id) {
            continue;
        }
        if !buried.iter().any(|(id, _)| id == &card.id) {
            buried.push((card.id.clone(), card.title.clone()));
        }
        for ancestor in &card.lineage.folded {
            if raised.contains(ancestor) && !buried.iter().any(|(id, _)| id == ancestor) {
                buried.push((ancestor.clone(), String::new()));
            }
        }
    }

    let deletion = |branch: &crate::git_facts::BranchName,
                    tip: &crate::git_facts::Oid,
                    evidence: &crate::worktree_remove::MergeEvidence,
                    base: &Option<crate::git_facts::BaseBranch>| {
        BranchStep::Delete(BranchDeletion {
            root: root.clone(),
            branch: branch.clone(),
            tip: tip.clone(),
            evidence: evidence.clone(),
            base: base.clone(),
        })
    };
    let fresh_branch = |verdict: &BranchVerdict| match verdict {
        BranchVerdict::Proven { branch, .. } | BranchVerdict::NotProven { branch, .. } => {
            branch.clone()
        }
    };

    let answered = match answer {
        RemoveAnswer::Confirmed { choice, shown } => Some(crate::worktree_remove::Answered {
            choice: choice.clone(),
            shown: (**shown).clone(),
        }),
        RemoveAnswer::Ask | RemoveAnswer::Dialog(_) | RemoveAnswer::Direct { .. } => None,
    };
    let step = match answer {
        RemoveAnswer::Ask => {
            let (choice, line) = match &verdict {
                None => (BranchChoice::NoBranch, None),
                Some(BranchVerdict::Proven {
                    branch,
                    tip,
                    evidence,
                    ..
                }) => (
                    BranchChoice::Checked {
                        branch: branch.clone(),
                        tip: tip.clone(),
                    },
                    Some(BranchLine::Proven {
                        branch: branch.clone(),
                        evidence: evidence.clone(),
                        checked: true,
                    }),
                ),
                Some(BranchVerdict::NotProven { branch, .. }) => (
                    BranchChoice::NotProven {
                        branch: branch.clone(),
                    },
                    Some(BranchLine::NotProven {
                        branch: branch.clone(),
                    }),
                ),
            };
            let worktree = folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Planned::NeedsConfirm(Confirmation {
                on_confirm: Intent::RemoveWorktree {
                    folder: folder_buf(),
                    facts: None,
                    answer: RemoveAnswer::Dialog(choice),
                },
                reason: ConfirmationReason::RemoveWorktree {
                    worktree,
                    branch: line,
                    open_panes: open_panes(facts, folder),
                    buried: buried.len(),
                },
                default: ConfirmationDefault::No,
            });
        }
        RemoveAnswer::Direct { delete_branch } => match (&verdict, delete_branch) {
            (None, true) => return refuse(RemovalRefusal::DetachedNoBranch),
            (None, false) => BranchStep::NoBranch,
            (Some(verdict), false) => BranchStep::Keep {
                branch: fresh_branch(verdict),
                why: KeepReason::NotAsked,
            },
            (
                Some(BranchVerdict::NotProven {
                    branch, why, pr, ..
                }),
                true,
            ) => {
                return refuse(RemovalRefusal::BranchNotProven {
                    branch: branch.clone(),
                    why: why.clone(),
                    pr: pr.clone(),
                });
            }
            (
                Some(BranchVerdict::Proven {
                    branch,
                    tip,
                    evidence,
                    base,
                }),
                true,
            ) => deletion(branch, tip, evidence, base),
        },
        RemoveAnswer::Dialog(choice) | RemoveAnswer::Confirmed { choice, .. } => match choice {
            BranchChoice::NoBranch => {
                verdict
                    .as_ref()
                    .map_or(BranchStep::NoBranch, |fresh| BranchStep::Keep {
                        branch: fresh_branch(fresh),
                        why: KeepReason::NoLongerOnBranch,
                    })
            }
            BranchChoice::NotProven { branch } => BranchStep::Keep {
                branch: branch.clone(),
                why: KeepReason::NotProven,
            },
            BranchChoice::Unchecked { branch, .. } => BranchStep::Keep {
                branch: branch.clone(),
                why: KeepReason::Unchecked,
            },
            BranchChoice::Checked { branch, tip } => {
                let keep = |why: KeepReason| BranchStep::Keep {
                    branch: branch.clone(),
                    why,
                };
                match &verdict {
                    Some(BranchVerdict::Proven {
                        branch: fresh,
                        tip: now,
                        evidence,
                        base,
                    }) if fresh == branch => {
                        if now == tip {
                            deletion(branch, tip, evidence, base)
                        } else {
                            keep(KeepReason::Moved {
                                from: tip.clone(),
                                to: now.clone(),
                            })
                        }
                    }
                    Some(BranchVerdict::NotProven {
                        branch: fresh,
                        tip: Some(now),
                        ..
                    }) if fresh == branch && now != tip => keep(KeepReason::Moved {
                        from: tip.clone(),
                        to: now.clone(),
                    }),
                    Some(BranchVerdict::NotProven { branch: fresh, .. }) if fresh == branch => {
                        keep(KeepReason::NoLongerProven)
                    }
                    Some(BranchVerdict::Proven { .. } | BranchVerdict::NotProven { .. }) | None => {
                        keep(KeepReason::NoLongerOnBranch)
                    }
                }
            }
        },
    };

    let bury = (!buried.is_empty()).then(|| {
        buried.iter().fold(tracking.clone(), |next, (id, _)| {
            bury_in_tracking(&next, id)
        })
    });
    Planned::Do(
        Command::RemoveRequestedWorktree {
            removal: Box::new(WorktreeRemoval {
                target,
                branch: step,
                answered,
                bury,
                buried,
            }),
        },
        Vec::new(),
    )
}

/// Rule Ft — `d`'s typed confirmation (`ADR-0055`). In order: the typed bytes equal the offer's
/// raw basename; the plain removal is planned again, from the first dialog's own answer, on the
/// **fresh** facts — Rule Rw's gates, the scope gates, gates 5′/5″, a living or Buried running
/// agent, a moved tip keeping the branch — and its refusal is returned as it is; its target is the
/// one the operator confirmed; the lock; and the loss set's bytes. Only then is the capability
/// minted, holding that fresh removal. A same-status content edit passes the byte comparison and
/// is deleted (the amended residual): no content is read or hashed.
fn plan_force_remove_worktree(
    offer: &crate::worktree_remove::ForceOffer,
    typed: &str,
    fresh: (
        Option<&crate::worktree_remove::RemovalFacts>,
        Option<&crate::worktree_remove::LossReading>,
        Option<&crate::worktree_remove::LockReading>,
    ),
    derived: &Derived,
    tracking: &TrackingState,
) -> Planned {
    use crate::worktree_remove::{
        ConfirmedForce, LockReading, LossReading, RemovalRefusal, RemoveAnswer,
    };
    let (facts, loss, locked) = fresh;
    let refuse = |reason: RemovalRefusal| {
        Planned::Refuse(Refusal {
            refused: Intent::ForceRemoveWorktree {
                offer: Box::new(offer.clone()),
                typed: typed.to_owned(),
                facts: facts.cloned().map(Box::new),
                loss: loss.cloned().map(Box::new),
                locked: locked.cloned(),
            },
            reason: RefusalReason::RemovalRefused(reason),
        })
    };
    if typed.as_bytes() != offer.name().as_bytes() {
        return refuse(RemovalRefusal::NameMismatch {
            name: offer.name().to_owned(),
        });
    }
    let removal = match plan_remove_worktree(
        offer.target().toplevel(),
        facts,
        &RemoveAnswer::Dialog(offer.answered().choice().clone()),
        derived,
        tracking,
    ) {
        Planned::Do(Command::RemoveRequestedWorktree { removal }, rest) if rest.is_empty() => {
            *removal
        }
        Planned::Refuse(Refusal {
            reason: RefusalReason::RemovalRefused(reason),
            ..
        }) => return refuse(reason),
        // `Dialog` never asks and never plans another command: fail closed on anything else.
        _ => return refuse(RemovalRefusal::NotObserved),
    };
    if removal.target() != offer.target() {
        return refuse(RemovalRefusal::ForceTargetMoved);
    }
    match locked {
        Some(LockReading::Unlocked) => {}
        Some(LockReading::Locked) => return refuse(RemovalRefusal::ForceLocked),
        Some(LockReading::Unread { .. }) | None => {
            return refuse(RemovalRefusal::ForceLossUnread);
        }
    }
    match loss {
        Some(LossReading::Read(now)) if now.same_bytes(offer.loss()) => {}
        Some(LossReading::Read(_)) => return refuse(RemovalRefusal::ForceLossChanged),
        Some(LossReading::Unread { .. }) | None => {
            return refuse(RemovalRefusal::ForceLossUnread);
        }
    }
    Planned::Do(
        Command::ForceRemoveWorktree {
            force: Box::new(ConfirmedForce::mint(removal)),
        },
        Vec::new(),
    )
}

/// Rule Rw for one row of a sweep (`ADR-0045`): exactly [`plan`]'s `Intent::RemoveWorktree` arm
/// with `facts` present — the survey asks it with `RemoveAnswer::Ask`, each row's turn with
/// `RemoveAnswer::Dialog(choice)` — so a sweep row is decided by the same gates, in the same
/// order, as `d`.
#[must_use]
pub fn plan_removal_row(
    folder: &Path,
    facts: &crate::worktree_remove::RemovalFacts,
    answer: &crate::worktree_remove::RemoveAnswer,
    derived: &Derived,
    tracking: &TrackingState,
) -> Planned {
    plan_remove_worktree(folder, Some(facts), answer, derived, tracking)
}

/// Rule Sw — the sweep's question and its Yes (`ADR-0045`).
///
/// 1. the project is not among this tick's Crypts → [`RefusalReason::UnknownCrypt`];
/// 2. no row checked → [`RefusalReason::SweepNothingChecked`];
/// 3. `Ask` → one [`Confirmation`] (default No) re-submitting the same intent with `Yes`;
/// 4. `Yes` → [`Command::StartSweep`].
///
/// No gate of Rule Rw runs here: each row is decided at its own turn, on facts read then.
fn plan_sweep(
    crypt: CryptId,
    picks: Vec<SweepPick>,
    answer: SweepAnswer,
    derived: &Derived,
) -> Planned {
    let Some(known) = derived.crypts.iter().find(|known| known.id == crypt) else {
        return Planned::Refuse(Refusal {
            refused: Intent::Sweep {
                crypt: crypt.clone(),
                picks,
                answer,
            },
            reason: RefusalReason::UnknownCrypt { crypt },
        });
    };
    if picks.is_empty() {
        return Planned::Refuse(Refusal {
            refused: Intent::Sweep {
                crypt,
                picks,
                answer,
            },
            reason: RefusalReason::SweepNothingChecked,
        });
    }
    let project = known.title.clone();
    match answer {
        SweepAnswer::Ask => Planned::NeedsConfirm(Confirmation {
            on_confirm: Intent::Sweep {
                crypt,
                picks: picks.clone(),
                answer: SweepAnswer::Yes,
            },
            reason: ConfirmationReason::Sweep { project, picks },
            default: ConfirmationDefault::No,
        }),
        SweepAnswer::Yes => Planned::Do(
            Command::StartSweep {
                crypt,
                project,
                picks,
            },
            Vec::new(),
        ),
    }
}

/// The one-off gate D10 adds beside git's own refusal: a detached `HEAD` carrying commits no
/// ref holds — the single case git *permits* and work is genuinely lost, because the branch is
/// never deleted (D11) but a detached `HEAD` holds nothing back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveSafety {
    /// Safe to offer, and safe to run — as far as this gate is concerned; git's own refusal
    /// (dirty, untracked, locked) is still the authority (D9).
    Safe,
    /// Not offered, and not run.
    Unsafe(ArchiveSafetyRefusal),
}

/// D10's two refusals, kept as **two distinct cases** (`ADR-0020`, D17b): "danger was found" and
/// "the probe could not answer" are different facts and must not render alike.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveSafetyRefusal {
    /// A detached `HEAD` carries `count` commits no branch, tag, or remote holds.
    UnreferencedCommits {
        /// How many — always greater than zero; zero is [`ArchiveSafety::Safe`].
        count: u64,
    },
    /// The probe errored, was unavailable, or timed out — "cannot prove it is safe" fails
    /// closed, exactly like [`ArchiveSafety::Unsafe`]'s sibling case, for a different reason.
    ProbeInconclusive,
}

impl ArchiveSafetyRefusal {
    /// The notice's whole sentence, in `words` — used both by the shell's standing notice at
    /// offer time (before any `Intent` exists) and by [`RefusalReason::ArchiveRefused`]'s own
    /// rendering at the confirmed seam, so the two moments never say this two different ways.
    #[must_use]
    pub fn full_in(&self, words: Words) -> String {
        ArchiveSafetyIn(self, words).to_string()
    }

    /// The remedy-first short form, in `words`, for a footer with no room for the whole
    /// sentence — see [`RefusalReason::compact_in`] for why a *user-facing* site calls this
    /// rather than any bare rendering.
    ///
    /// D17's own rule (never a merged `|` pattern, even when the two columns coincide) means both
    /// arms below are two separate, identical-bodied arms rather than one — deliberate (`F16-I3`).
    #[must_use]
    #[expect(
        clippy::match_same_arms,
        reason = "each vocabulary's sentence is its own arm, even where the two read the same"
    )]
    pub fn compact_in(&self, words: Words) -> String {
        match (self, words) {
            (Self::UnreferencedCommits { count }, Words::Necromancer) => {
                format!("{count} unreferenced commit(s) would be lost")
            }
            (Self::UnreferencedCommits { count }, Words::Plain) => {
                format!("{count} unreferenced commit(s) would be lost")
            }
            (Self::ProbeInconclusive, Words::Necromancer) => {
                "could not confirm the worktree is safe to delete".to_owned()
            }
            (Self::ProbeInconclusive, Words::Plain) => {
                "could not confirm the worktree is safe to delete".to_owned()
            }
        }
    }
}

struct ArchiveSafetyIn<'a>(&'a ArchiveSafetyRefusal, Words);

impl fmt::Display for ArchiveSafetyIn<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.0, self.1) {
            (ArchiveSafetyRefusal::UnreferencedCommits { count }, Words::Necromancer) => write!(
                f,
                "the worktree was not offered for archiving: its HEAD is detached and carries \
                 {count} commit(s) no branch, tag, or remote holds — removing it would lose \
                 them for good",
            ),
            (ArchiveSafetyRefusal::UnreferencedCommits { count }, Words::Plain) => write!(
                f,
                "the folder was not offered for deletion: its HEAD is detached and carries \
                 {count} commit(s) no branch, tag, or remote holds — deleting it would lose \
                 them for good",
            ),
            (ArchiveSafetyRefusal::ProbeInconclusive, Words::Necromancer) => write!(
                f,
                "the worktree was not offered for archiving: agentlemancer could not confirm its \
                 HEAD holds no commits of its own",
            ),
            (ArchiveSafetyRefusal::ProbeInconclusive, Words::Plain) => write!(
                f,
                "the folder was not offered for deletion: agentlemancer could not confirm its HEAD \
                 holds no commits of its own",
            ),
        }
    }
}

/// D10's own gate, run over a fresh probe (or its absence) — never over a stale one (`ADR-0020`).
///
/// `None` is "the probe could not answer": unavailable, errored, or timed out — fails closed,
/// exactly like a positive count, and for the same reason (D10: "cannot prove it is safe" ⇒ no
/// offer, no run).
#[must_use]
pub fn archive_safety(probe: Option<&DetachedHeadFacts>) -> ArchiveSafety {
    match probe {
        // D10: "cannot prove it is safe" fails closed, exactly like a positive count — the probe
        // errored, was unavailable, or timed out.
        None => ArchiveSafety::Unsafe(ArchiveSafetyRefusal::ProbeInconclusive),
        Some(facts) if facts.unreferenced_commits > 0 => {
            ArchiveSafety::Unsafe(ArchiveSafetyRefusal::UnreferencedCommits {
                count: facts.unreferenced_commits,
            })
        }
        // A `HEAD` only `--not --branches --tags --remotes` nowhere can only ever be a
        // detached `HEAD` with nothing of its own — the count alone is D10's whole answer.
        Some(_) => ArchiveSafety::Safe,
    }
}

/// D17(e) — the Bury success line: what the footer says once a Bury's own `SaveTracking`
/// actually succeeds (`ADR-0020`, D3, A3). Bury's `_Plain_` is *Hide, hidden* (CONTEXT.md).
///
/// `title` is the Card's own **stored** title, exactly as `Card::title` carries it — never
/// re-read from native state at this seam (D17e) — passed through the central
/// [`crate::domain::scrub_title_text`] here, its one home, and then rendered through the same
/// no-title fallback every other Session reference already uses
/// ([`crate::domain::session_reference`]), so a hostile alias or opencode title can reach this
/// exact sentence and still come out safe.
///
/// Full and compact read identically — the sentence is already as short as `done_tiered`'s
/// two-tier budgeting exists for.
#[must_use]
pub fn bury_done_summary(title: &str, session: &SessionId, words: Words) -> (String, String) {
    let scrubbed = crate::domain::scrub_title_text(title).unwrap_or_default();
    let reference = session_reference(&scrubbed, session);
    let line = match words {
        Words::Necromancer => format!("buried {reference} · u to undo"),
        Words::Plain => format!("hid {reference} · u to undo"),
    };
    (line.clone(), line)
}

/// The project-hide success line: what the footer says once a header `h`'s own `SaveTracking`
/// lands (`ADR-0031`, R3). The hide earns the same one-step `u` slot a Bury does, so its line
/// names the undo the same way [`bury_done_summary`]'s does.
///
/// `title` is the Crypt's display title (`Crypt::title`, a folder name — foreign text), passed
/// through the central [`crate::domain::scrub_title_text`]; a title that scrubs to nothing is
/// left out rather than quoted empty. Full and compact read identically.
#[must_use]
pub fn hide_done_summary(title: &str, words: Words) -> (String, String) {
    let noun = match words {
        Words::Necromancer => "Crypt",
        Words::Plain => "project",
    };
    let line = match crate::domain::scrub_title_text(title) {
        Some(scrubbed) if !scrubbed.is_empty() => {
            format!("hid the {noun} \"{scrubbed}\" · u to undo")
        }
        Some(_) | None => format!("hid the {noun} · u to undo"),
    };
    (line.clone(), line)
}

/// Rule K — Raise.
fn plan_raise(session: CardId, tracking: &TrackingState) -> Planned {
    let already_raised = tracking.standing(&session) == Some(Standing::Raised);
    if already_raised {
        return Planned::Refuse(Refusal {
            refused: Intent::Raise {
                session: session.clone(),
            },
            reason: RefusalReason::AlreadyRaised { card: session },
        });
    }

    let mut next = tracking.clone();
    // One insert: recording `Standing::Raised` already replaces `Buried` or `AdoptedBurial` if
    // either was there — there is no separate `adopted` entry left over to remove (`ADR-0011`,
    // M1).
    next.standing.insert(session, Standing::Raised);
    Planned::Do(Command::SaveTracking(next), Vec::new())
}

/// Rule N — Rename.
fn plan_rename(
    card: CardId,
    alias: String,
    derived: &Derived,
    tracking: &TrackingState,
) -> Planned {
    let Some(found) = find_card(derived, &card) else {
        return Planned::Refuse(Refusal {
            refused: Intent::Rename {
                card: card.clone(),
                alias,
            },
            reason: RefusalReason::UnknownCard { card },
        });
    };

    if alias.trim().is_empty() {
        let title = found.title.clone();
        return Planned::Refuse(Refusal {
            refused: Intent::Rename {
                card: card.clone(),
                alias,
            },
            reason: RefusalReason::BlankAlias { card, title },
        });
    }

    let mut next = tracking.clone();
    next.aliases.insert(card.clone(), alias.clone());
    Planned::Do(
        Command::SaveTracking(next),
        vec![Command::RenameNative { card, title: alias }],
    )
}

/// Rule F — `SetFold`.
fn plan_set_fold(fold: Fold, folded: bool, derived: &Derived, tracking: &TrackingState) -> Planned {
    let refuse = |fold: Fold, reason| {
        Planned::Refuse(Refusal {
            refused: Intent::SetFold { fold, folded },
            reason,
        })
    };
    match &fold {
        Fold::Crypt(group) => {
            if !derived.crypts.iter().any(|crypt| crypt.id == *group) {
                let crypt = group.clone();
                return refuse(fold, RefusalReason::UnknownCrypt { crypt });
            }
        }
        Fold::Chamber(chamber) => {
            let drawn = derived
                .crypts
                .iter()
                .flat_map(|crypt| &crypt.chambers)
                .any(|row| row.id == *chamber);
            if !drawn {
                let chamber = chamber.clone();
                return refuse(fold, RefusalReason::UnknownChamber { chamber });
            }
        }
        Fold::Lineage(card) => {
            let Some(found) = derived.cards.iter().find(|found| found.id == *card) else {
                let card = card.clone();
                return refuse(fold, RefusalReason::UnknownCard { card });
            };
            if found.lineage.folded.is_empty() {
                let reason = RefusalReason::NothingFolded {
                    card: card.clone(),
                    title: found.title.clone(),
                };
                return refuse(fold, reason);
            }
        }
    }

    if tracking.is_folded(&fold) == folded {
        let reason = RefusalReason::FoldUnchanged {
            fold: fold.clone(),
            folded,
        };
        return refuse(fold, reason);
    }

    let mut next = tracking.clone();
    match &fold {
        Fold::Crypt(group) => {
            if folded {
                next.collapsed.insert(group.clone());
            } else {
                next.collapsed.remove(group);
            }
        }
        Fold::Chamber(chamber) => {
            if folded {
                if chamber.as_path().to_str().is_none() {
                    let reason = RefusalReason::FoldUnsavable {
                        chamber: chamber.clone(),
                    };
                    return refuse(fold, reason);
                }
                next.folded_chambers.insert(chamber.clone());
            } else {
                next.folded_chambers.remove(chamber);
            }
        }
        Fold::Lineage(card) => {
            if folded {
                next.lineage_expanded.remove(card);
            } else {
                next.lineage_expanded.insert(card.clone());
            }
        }
    }
    Planned::Do(Command::SaveTracking(next), Vec::new())
}

#[cfg(test)]
mod tests {
    use super::{
        Command, Confirmation, ConfirmationDefault, ConfirmationReason, Intent, PlanFacts, Planned,
        Refusal, RefusalReason, RepoRoot, SpawnKind, SpawnRequest, plan,
    };
    use crate::domain::{
        AttributedProcess, Card, CardId, CardState, Contested, Crypt, CryptId, Fold, HarnessKind,
        PaneId, Placement, SessionId, StateReason, TickId, TrackingState, TrackingStateParts,
        VerifiedPane,
    };
    use crate::ports::Pid;
    use crate::reconcile::Derived;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::PathBuf;

    /// The placement every fixture that does not care about placement uses — the default every
    /// un-modified key sends (ADR-0004).
    const PLACE: Placement = Placement::SplitRight;

    /// Every placement, so "the one the Intent carried is the one the Command gets" is checked
    /// over the whole set rather than for one variant.
    const PLACEMENTS: [Placement; 3] = [
        Placement::SplitRight,
        Placement::NewTab,
        Placement::NewWindow,
    ];

    /// The pid the live scaffold's Card is attributed to.
    const AGENT_PID: u32 = 4321;

    /// The tick every fixture derives from; a `VerifiedPane` is only a target for this tick.
    const TICK: u64 = 7;
    const PROJ: &str = "/w/proj";
    const WORKTREE: &str = "/w/proj-fix";
    /// A second Crypt's folder, so "a Card never moves into another Crypt" is testable.
    const OTHER_PROJ: &str = "/w/other";
    /// The pane the live scaffold's Card sits in.
    const LIVE_PANE: u64 = 3;
    /// A second Card's pane, so "never another Card's pane" is testable.
    const OTHER_PANE: u64 = 4;

    /// Every state that is not `Dead` — the ones `is_alive` covers, `Unknown` included.
    const ALIVE_STATES: [CardState; 4] = [
        CardState::Busy,
        CardState::Waiting,
        CardState::Idle,
        CardState::Unknown,
    ];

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

    /// A target minted for this tick — the shape `reconcile` hangs on a live Card.
    fn pane(id: u64) -> VerifiedPane {
        VerifiedPane::for_test(PaneId::new(id), TickId::new(TICK))
    }

    /// An attribution minted for this tick — the shape `reconcile`'s Rule P hangs on a live
    /// Card whose pane held exactly one process of its own harness.
    fn agent(id: &CardId, pid: u32) -> AttributedProcess {
        AttributedProcess::for_test(Pid::new(pid), TickId::new(TICK), id.harness)
    }

    /// A Card as `reconcile` normally renders one: an attributed process exactly when there is
    /// a pane to have found it on (Rule P condition 1), and never otherwise.
    fn card(id: &CardId, state: CardState, pane: Option<VerifiedPane>, folder: &str) -> Card {
        let attributed = pane.as_ref().map(|_| agent(id, AGENT_PID));
        Card {
            id: id.clone(),
            state,
            // Rule S's ordinary outcome: `plan` never reads the reason, so a Card built for a
            // planning test carries the one that says nothing more than its state does.
            reason: StateReason::SignalsAgree,
            cause: None,
            pane,
            agent: attributed,
            title: "native title".to_owned(),
            folder: PathBuf::from(folder),
            worktree: None,
            shadowrealm: false,
            detached: false,
            contested: None,
            lineage: crate::domain::CardLineage::default(),
        }
    }

    /// A Card whose pane is verified but whose agent process this tick could **not** identify —
    /// every ambiguous shape Rule P refuses on, as `plan` sees them: one `None`.
    fn card_without_agent(
        id: &CardId,
        state: CardState,
        pane: Option<VerifiedPane>,
        folder: &str,
    ) -> Card {
        Card {
            agent: None,
            ..card(id, state, pane, folder)
        }
    }

    /// A Card whose Session is alive with no terminal of its own — `reconcile`'s Rule Dt: no
    /// pane, and the badge that says the pane is not merely missing this tick.
    fn detached_card(id: &CardId, state: CardState, folder: &str) -> Card {
        Card {
            detached: true,
            contested: None,
            ..card_without_agent(id, state, None, folder)
        }
    }

    /// A **Superseded** Card (`ADR-0012`): another Session was proven to continue it, so its
    /// Resurrect must ask before forking a new line.
    fn superseded_card(
        id: &CardId,
        state: CardState,
        pane: Option<VerifiedPane>,
        folder: &str,
    ) -> Card {
        Card {
            lineage: crate::domain::CardLineage {
                superseded: true,
                folded: Vec::new(),
            },
            ..card(id, state, pane, folder)
        }
    }

    /// This tick's truth, with one Crypt per distinct folder so the fixture is internally
    /// consistent even though `plan` reads only the Cards.
    fn derived(cards: Vec<Card>) -> Derived {
        let mut crypts: Vec<Crypt> = Vec::new();
        for c in &cards {
            let id = CryptId::new(c.folder.clone());
            if let Some(crypt) = crypts.iter_mut().find(|g| g.id == id) {
                crypt.cards.push(c.id.clone());
            } else {
                crypts.push(Crypt {
                    id,
                    title: c.folder.display().to_string(),
                    cards: vec![c.id.clone()],
                    kind: crate::domain::CryptKind::Folder,
                    hidden: false,
                    chambers: Vec::new(),
                });
            }
        }
        Derived {
            tick: TickId::new(TICK),
            crypts,
            cards,
            hidden_crypts: Vec::new(),
        }
    }

    fn tracking(
        tracked: &[&CardId],
        buried: &[&CardId],
        aliases: &[(&CardId, &str)],
    ) -> TrackingState {
        TrackingState::from_parts(TrackingStateParts {
            tracked: tracked.iter().map(|id| (*id).clone()).collect(),
            buried: buried.iter().map(|id| (*id).clone()).collect(),
            adopted: BTreeSet::new(),
            aliases: aliases
                .iter()
                .map(|(id, alias)| ((*id).clone(), (*alias).to_owned()))
                .collect(),
            group_order: vec![CryptId::new(PathBuf::from(PROJ))],
            collapsed: BTreeSet::new(),
            card_order: BTreeMap::new(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    fn group_id(folder: &str) -> CryptId {
        CryptId::new(PathBuf::from(folder))
    }

    /// This tick's truth with the Crypts and their render order stated explicitly.
    fn derived_with_crypts(crypts: &[(&str, &[&CardId])]) -> Derived {
        let mut rendered = Vec::new();
        let mut cards = Vec::new();
        for (folder, members) in crypts {
            for id in *members {
                cards.push(card(id, CardState::Idle, None, folder));
            }
            rendered.push(Crypt {
                id: group_id(folder),
                title: (*folder).to_owned(),
                cards: members.iter().map(|id| (*id).clone()).collect(),
                kind: crate::domain::CryptKind::Folder,
                hidden: false,
                chambers: Vec::new(),
            });
        }
        Derived {
            tick: TickId::new(TICK),
            crypts: rendered,
            cards,
            hidden_crypts: Vec::new(),
        }
    }

    /// Tracking with the Crypt order, collapse, and per-Crypt card order stated — the record a
    /// Rule C write edits.
    fn ordered_tracking(
        tracked: &[&CardId],
        group_order: &[&str],
        collapsed: &[&str],
        card_order: &[(&str, &[&CardId])],
    ) -> TrackingState {
        TrackingState::from_parts(TrackingStateParts {
            tracked: tracked.iter().map(|id| (*id).clone()).collect(),
            buried: BTreeSet::new(),
            adopted: BTreeSet::new(),
            aliases: BTreeMap::new(),
            group_order: group_order.iter().map(|f| group_id(f)).collect(),
            collapsed: collapsed.iter().map(|f| group_id(f)).collect(),
            card_order: card_order
                .iter()
                .map(|(folder, ids)| {
                    (
                        group_id(folder),
                        ids.iter().map(|id| (*id).clone()).collect(),
                    )
                })
                .collect(),
            lineage_expanded: std::collections::BTreeSet::new(),
            seen: std::collections::BTreeMap::new(),
            crypts_added: std::collections::BTreeSet::new(),
            crypts_hidden: std::collections::BTreeSet::new(),
            folded_chambers: std::collections::BTreeSet::new(),
        })
    }

    /// The facts for an `Intent` that concerns no folder — `plan` must ignore every field.
    fn no_folder_facts() -> PlanFacts {
        PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            folder: PathBuf::new(),
            folder_exists: false,
            repo_root: RepoRoot::NotARepository,
            just_spawned: None,
            own_pane: crate::plan::OwnPaneFact::NotInWezterm,
        }
    }

    fn folder_present() -> PlanFacts {
        PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            folder: PathBuf::from(PROJ),
            folder_exists: true,
            repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
            just_spawned: None,
            own_pane: crate::plan::OwnPaneFact::NotInWezterm,
        }
    }

    /// The facts for a Card agentlemancer resumed `millis` ago (`ADR-0007`).
    fn just_spawned_facts(millis: i64) -> PlanFacts {
        PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            just_spawned: Some(millis),
            ..folder_present()
        }
    }

    // ---- The come-here gesture on a Session agentlemancer just resumed (`ADR-0007`) -------------

    #[test]
    fn resurrect_on_a_session_agentlemancer_just_resumed_is_refused_not_repeated() {
        let dead = claude("s-dead");
        let intent = Intent::Resurrect {
            card: dead.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent,
            &derived(vec![card(&dead, CardState::Dead, None, PROJ)]),
            &tracking(&[&dead], &[], &[]),
            &just_spawned_facts(4_000),
        );

        match &refusal(&planned).reason {
            RefusalReason::JustSpawned { card, millis, .. } => {
                assert_eq!(card, &dead);
                assert_eq!(*millis, 4_000);
            }
            other => panic!("the second press must never plan a second Spawn, got {other:?}"),
        }
        assert!(
            refusal(&planned).reason.to_string().contains("Summon"),
            "the honest way to get another agent here is a Session that really is a new one: {}",
            refusal(&planned).reason
        );
    }

    #[test]
    fn the_receipt_refusal_outranks_not_dead_so_the_better_informed_answer_wins() {
        // By the time a receipt exists, `reconcile` reads the Card as Unknown (`JustSpawned`), so
        // the refusal a naive ordering would produce is `NotDead` — true, and useless: its remedy
        // is "wait for the next tick, or Bury", which says nothing about the pane already
        // starting. Same ordering rule ADR-0006 established for `Detached`.
        let card_id = claude("s-starting");
        let planned = plan(
            Intent::Resurrect {
                card: card_id.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&card_id, CardState::Unknown, None, PROJ)]),
            &tracking(&[&card_id], &[], &[]),
            &just_spawned_facts(1_500),
        );

        assert!(
            matches!(refusal(&planned).reason, RefusalReason::JustSpawned { .. }),
            "got {:?}",
            refusal(&planned).reason
        );
    }

    #[test]
    fn call_on_a_just_resumed_session_with_no_pane_yet_says_the_pane_is_coming() {
        // The come-here gesture's other half — and a *smaller* claim than Resurrect's, corrected
        // after the wave-19 review: a Call is a pane move, so a fresh receipt costs it the pane
        // and nothing else. The refusal must say that, and must not say a second process would be
        // started, which a Call can never do.
        let card_id = opencode("s-starting");
        let planned = plan(
            Intent::Call {
                card: card_id.clone(),
                placement: PLACE,
            },
            &derived(vec![card(&card_id, CardState::Unknown, None, PROJ)]),
            &tracking(&[&card_id], &[], &[]),
            &just_spawned_facts(2_000),
        );

        match &refusal(&planned).reason {
            RefusalReason::CallJustSpawned { card, millis, .. } => {
                assert_eq!(card, &card_id);
                assert_eq!(*millis, 2_000);
            }
            other => panic!("got {other:?}"),
        }
        let said = refusal(&planned).reason.to_string();
        assert!(
            !said.contains("second process") && !said.contains("Summon"),
            "a pane move cannot start a process, and Summon answers a question nobody asked: \
             {said}"
        );
        assert!(
            said.contains("nothing to move"),
            "what is actually missing is the pane: {said}"
        );
    }

    /// A Card `reconcile` badged **Contested** — two bodies, panes 8 and 9 (Rule C).
    fn contested_card(id: &CardId, pane: Option<VerifiedPane>) -> Card {
        Card {
            contested: Some(Contested {
                first: PaneId::new(8),
                second: PaneId::new(9),
                rest: Vec::new(),
            }),
            ..card(id, CardState::Idle, pane, PROJ)
        }
    }

    #[test]
    fn every_action_on_a_contested_card_states_the_fact_and_names_both_panes() {
        // The user's own machine on 2026-08-09: two `opencode --session <id>` processes for one
        // Session. Jump, Call and Slay all answer the same refusal, because the fact is one fact
        // — and it is checked first, so none of them falls through to a sentence that promises a
        // later tick will sort it out. Nothing here will sort itself out.
        let id = opencode("ses_01dc78c5");
        let derived = derived(vec![contested_card(&id, None)]);
        let tracking = tracking(&[&id], &[], &[]);

        for intent in [
            Intent::Jump { card: id.clone() },
            Intent::Call {
                card: id.clone(),
                placement: PLACE,
            },
            Intent::Slay {
                card: id.clone(),
                confirmed: false,
            },
        ] {
            let planned = plan(intent.clone(), &derived, &tracking, &folder_present());

            match &refusal(&planned).reason {
                RefusalReason::Contested { card, panes, .. } => {
                    assert_eq!(card, &id);
                    assert_eq!(*panes, vec![PaneId::new(8), PaneId::new(9)]);
                }
                other => panic!("{intent:?} must refuse as Contested, got {other:?}"),
            }
            let said = refusal(&planned).reason.to_string();
            assert!(
                said.contains("pane 8 and pane 9"),
                "the panes are the whole remedy — the user walks to them: {said}"
            );
            assert!(
                said.contains("2 processes"),
                "and the fact itself is stated, not implied: {said}"
            );
            assert!(
                !said.contains("next tick"),
                "no later tick resolves this, and promising one is the defect: {said}"
            );
        }
    }

    #[test]
    fn slay_on_a_contested_card_never_reaches_the_confirmation() {
        // The gate order that matters most: agentlemancer must not offer to end one of two bodies it
        // cannot tell apart. The refusal comes before the question, so nobody confirms a
        // `SIGTERM` aimed at a coin toss (Rule X's own ordering rule, for its own reason).
        let id = opencode("ses_01dc78c5");
        let planned = plan(
            Intent::Slay {
                card: id.clone(),
                confirmed: true,
            },
            &derived(vec![contested_card(&id, None)]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert!(
            matches!(refusal(&planned).reason, RefusalReason::Contested { .. }),
            "even a re-submitted confirmation is refused: {:?}",
            refusal(&planned).reason
        );
    }

    #[test]
    fn a_contested_card_is_refused_even_when_a_pane_was_somehow_verified() {
        // Rule V ordinarily mints nothing here, but a stale hook claim this tick re-earned can
        // still name one of the two panes (the wave-19 review's second repro). That pane is *a*
        // body, not *the* Session, so Rule C is checked ahead of it — going there would silently
        // pick one of two, which is the whole thing this refusal exists to refuse.
        let id = opencode("ses_01dc78c5");
        let planned = plan(
            Intent::Jump { card: id.clone() },
            &derived(vec![contested_card(&id, Some(pane(8)))]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert!(
            matches!(refusal(&planned).reason, RefusalReason::Contested { .. }),
            "got {:?}",
            refusal(&planned).reason
        );
    }

    #[test]
    fn a_fresh_receipt_never_refuses_a_call_whose_pane_is_already_verified() {
        // The wave-19 review's own repro, inverted into the contract: the argv channel can link a
        // pane on the very next tick, and from then on this Card is Called — and sent with `t`/`w`
        // — like any other. A receipt is not a 45-second freeze on a Session.
        let card_id = opencode("s-linked");
        for placement in PLACEMENTS {
            let planned = plan(
                Intent::Call {
                    card: card_id.clone(),
                    placement,
                },
                &derived(vec![card(&card_id, CardState::Idle, Some(pane(9)), PROJ)]),
                &tracking(&[&card_id], &[], &[]),
                &just_spawned_facts(2_000),
            );

            assert_eq!(
                commands(&planned),
                [Command::MovePane {
                    pane: pane(9),
                    placement
                }],
                "a verified pane is a pane to move, receipt or no receipt"
            );
        }
    }

    #[test]
    fn a_fresh_receipt_still_refuses_resurrect_for_its_whole_window() {
        // The asymmetry, pinned so it cannot drift back into symmetry: Resurrect *can* start a
        // second process on one Session, so its refusal stands whether or not a pane has been
        // linked. Rule R keeps the full window; Rule P does not.
        let card_id = opencode("s-linked");
        let planned = plan(
            Intent::Resurrect {
                card: card_id.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&card_id, CardState::Idle, Some(pane(9)), PROJ)]),
            &tracking(&[&card_id], &[], &[]),
            &just_spawned_facts(2_000),
        );

        assert!(
            matches!(refusal(&planned).reason, RefusalReason::JustSpawned { .. }),
            "got {:?}",
            refusal(&planned).reason
        );
    }

    #[test]
    fn an_expired_receipt_leaves_resurrect_exactly_as_armed_as_it_was_before() {
        // `just_spawned: None` is what an expired receipt looks like from here — the shell drops
        // it, so `plan` never sees an age it would have to compare. Nothing about this path may
        // change: expiry restores today's behaviour with no residue.
        let dead = claude("s-dead");
        let planned = plan(
            Intent::Resurrect {
                card: dead.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&dead, CardState::Dead, None, PROJ)]),
            &tracking(&[&dead], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            commands(&planned),
            [Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from(PROJ),
                kind: SpawnKind::Resume {
                    session: dead.session.clone()
                },
                placement: PLACE,
            })]
        );
    }

    /// The commands of a `Do`, `first` then `rest` flattened into one `Vec`, or a failure naming
    /// what came back instead.
    fn commands(planned: &Planned) -> Vec<Command> {
        match planned {
            Planned::Do(first, rest) => std::iter::once(first.clone())
                .chain(rest.iter().cloned())
                .collect(),
            other => panic!("expected Do, got {other:?}"),
        }
    }

    fn refusal(planned: &Planned) -> &Refusal {
        match planned {
            Planned::Refuse(refusal) => refusal,
            other => panic!("expected Refuse, got {other:?}"),
        }
    }

    // ---- casting (Rule Tg, `ADR-0017`) ------------------------------------------------------

    /// The pane every cast test aims at.
    const TARGET: u64 = 88;

    /// Facts describing the target pane, with `cwd` as given.
    fn target_facts(cwd: Option<&str>) -> crate::target::TargetFacts {
        crate::target::TargetFacts {
            pane: PaneId::new(TARGET),
            cwd: cwd.map(PathBuf::from),
            commands: vec!["zsh".to_owned()],
            harness: None,
            raised_card: None,
        }
    }

    /// A live Card with a verified pane, for the Call half of the cast.
    fn live_card(id: &CardId) -> Card {
        card(
            id,
            CardState::Idle,
            Some(VerifiedPane::for_test(PaneId::new(5), TickId::new(TICK))),
            PROJ,
        )
    }

    #[test]
    fn a_cast_carries_its_target_through_to_the_command_unexamined() {
        let id = claude("s-cast");
        let planned = plan(
            Intent::Call {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
            },
            &derived(vec![live_card(&id)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: Some(target_facts(Some(PROJ))),
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        match &commands(&planned)[..] {
            [Command::MovePane { placement, .. }] => assert_eq!(
                *placement,
                Placement::AtPane(PaneId::new(TARGET)),
                "`plan` chooses whether an action happens, never where the user wanted it"
            ),
            other => panic!("expected one MovePane, got {other:?}"),
        }
    }

    #[test]
    fn a_call_cast_at_a_pane_no_facts_describe_is_refused_rather_than_landed_elsewhere() {
        let id = claude("s-cast");
        let planned = plan(
            Intent::Call {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
            },
            &derived(vec![live_card(&id)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        assert!(
            matches!(
                refusal(&planned).reason,
                RefusalReason::TargetUnobserved { .. }
            ),
            "a destination the user pointed at is not something to substitute for: {planned:?}"
        );
    }

    #[test]
    fn a_cast_whose_facts_describe_a_different_pane_is_refused() {
        // The M6 failure direction, applied to the target: one keystroke's Card paired with
        // another keystroke's pane compiles and would otherwise act.
        let id = claude("s-cast");
        let mut facts = target_facts(Some(PROJ));
        facts.pane = PaneId::new(TARGET + 1);
        let planned = plan(
            Intent::Call {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
            },
            &derived(vec![live_card(&id)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: Some(facts),
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        assert!(matches!(
            refusal(&planned).reason,
            RefusalReason::TargetUnobserved { .. }
        ));
    }

    #[test]
    fn a_gone_folder_resurrect_cast_at_a_pane_adopts_that_panes_own_cwd() {
        // `ADR-0017`, "Gone-folder Resurrect is split-light": the folder is gone *and* no
        // repository root is known, which is exactly the case that used to refuse outright.
        let id = claude("s-homeless");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: Some(target_facts(Some("/w/elsewhere"))),
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::NotARepository,
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        match &commands(&planned)[..] {
            [Command::Spawn(request)] => {
                assert_eq!(request.cwd, PathBuf::from("/w/elsewhere"));
                assert_eq!(
                    request.gone_folder,
                    Some(PathBuf::from(WORKTREE)),
                    "the request must carry what the shell needs to say the folder was adopted"
                );
            }
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn the_repository_root_still_outranks_the_target_pane_as_a_new_home() {
        // The cast rung is *last*: pointing at a pane says where the Session should appear, and
        // only where nothing else can answer does it also say where it should live.
        let id = claude("s-worktree");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: Some(target_facts(Some("/w/elsewhere"))),
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        match &commands(&planned)[..] {
            [Command::Spawn(request)] => assert_eq!(request.cwd, PathBuf::from(PROJ)),
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_resurrect_that_opens_where_the_session_remembers_carries_no_gone_folder() {
        let id = claude("s-home");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        match &commands(&planned)[..] {
            [Command::Spawn(request)] => assert_eq!(
                request.gone_folder, None,
                "`Some` is a claim that the Session opened somewhere it does not remember"
            ),
            other => panic!("expected one Spawn, got {other:?}"),
        }
    }

    #[test]
    fn a_gone_folder_cast_at_a_pane_with_no_cwd_is_still_refused() {
        // An unobservable `cwd` is not a folder. Nothing is invented to fill the gap — the same
        // ruling `resurrection_folder_gone`'s empty-folder arm already makes.
        let id = claude("s-homeless");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: Placement::AtPane(PaneId::new(TARGET)),
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: Some(target_facts(None)),
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::Unknown,
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );
        assert!(matches!(
            refusal(&planned).reason,
            RefusalReason::ResurrectionFolderGone { .. }
        ));
    }

    /// The one `SaveTracking` of a `Do`, or a failure naming what came back instead.
    fn saved(planned: &Planned) -> &TrackingState {
        match planned {
            Planned::Do(Command::SaveTracking(tracking), rest) if rest.is_empty() => tracking,
            other => panic!("expected exactly one SaveTracking, got {other:?}"),
        }
    }

    // ---- Summon (Rule S) --------------------------------------------------------------------

    #[test]
    fn summon_spawns_a_fresh_session_in_the_chosen_folder() {
        // actions.feature: "Summon starts a fresh Session".
        let intent = Intent::Summon {
            harness: HarnessKind::ClaudeCode,
            folder: PathBuf::from(PROJ),
            placement: PLACE,
        };

        let planned = plan(
            intent,
            &derived(Vec::new()),
            &tracking(&[], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::Spawn(SpawnRequest {
                    gone_folder: None,
                    harness: HarnessKind::ClaudeCode,
                    cwd: PathBuf::from(PROJ),
                    kind: SpawnKind::Fresh,
                    placement: PLACE,
                }),
                Vec::new()
            ),
            "one Spawn and nothing else: the Session's id is the program's to mint, so no \
             tracking is written until a later tick observes it"
        );
    }

    #[test]
    fn summon_is_plannable_for_every_program() {
        for harness in HarnessKind::ALL {
            let planned = plan(
                Intent::Summon {
                    harness,
                    folder: PathBuf::from(PROJ),
                    placement: PLACE,
                },
                &derived(Vec::new()),
                &tracking(&[], &[], &[]),
                &folder_present(),
            );

            assert_eq!(
                commands(&planned),
                [Command::Spawn(SpawnRequest {
                    gone_folder: None,
                    harness,
                    cwd: PathBuf::from(PROJ),
                    kind: SpawnKind::Fresh,
                    placement: PLACE,
                })]
            );
        }
    }

    #[test]
    fn summon_into_an_unconfirmed_folder_is_refused_with_the_folder_named() {
        let intent = Intent::Summon {
            harness: HarnessKind::ClaudeCode,
            folder: PathBuf::from(WORKTREE),
            placement: PLACE,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::FolderUnavailable {
                    folder: PathBuf::from(WORKTREE),
                },
            }),
            "Summon never falls back to the repository root — that is Resurrect's rule, and \
             starting a fresh Session somewhere the user did not choose would be a guess"
        );
    }

    #[test]
    fn summon_is_refused_when_the_gathered_facts_are_for_a_different_folder() {
        // M-d: `facts_are_for`'s
        // whole reason to exist — `folder_exists: true` alone must never be trusted, because it
        // says nothing about *which* folder was actually stat'd. A future refactor that hoists
        // the shell's stat out of the per-keystroke path and ends up racing two folders' facts
        // together would, without this guard, spawn into `PROJ` while believing it honoured the
        // user's choice of `WORKTREE` — this test is the one that would catch it regressing.
        let intent = Intent::Summon {
            harness: HarnessKind::ClaudeCode,
            folder: PathBuf::from(WORKTREE),
            placement: PLACE,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::FolderUnavailable {
                    folder: PathBuf::from(WORKTREE),
                },
            }),
            "facts gathered for PROJ must never be read as confirming WORKTREE, however \
             `folder_exists` answers"
        );
    }

    // ---- Resurrect (Rule R) -----------------------------------------------------------------

    #[test]
    fn resurrect_resumes_a_dead_session_in_its_own_folder() {
        // actions.feature: "Resurrect resumes a Dead Session".
        let id = claude("s-dead");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::Spawn(SpawnRequest {
                    gone_folder: None,
                    harness: HarnessKind::ClaudeCode,
                    cwd: PathBuf::from(PROJ),
                    kind: SpawnKind::Resume {
                        session: SessionId::new("s-dead".to_owned()),
                    },
                    placement: PLACE,
                }),
                Vec::new()
            ),
            "exactly one Spawn, resuming the same Session id: the existing Card re-animates \
             and no second Card appears, so no tracking is written"
        );
    }

    #[test]
    fn resurrect_on_a_superseded_card_asks_first_and_forks_a_new_line() {
        // ADR-0012: resuming a Superseded Card does not rejoin the line that continues it, so
        // the surface asks first — a normal Dead Card (the test above) never does.
        let id = claude("s-superseded");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent,
            &derived(vec![superseded_card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            planned,
            Planned::NeedsConfirm(Confirmation {
                on_confirm: Intent::Resurrect {
                    card: id.clone(),
                    placement: PLACE,
                    confirmed: true,
                },
                reason: ConfirmationReason::ResurrectSuperseded {
                    card: id,
                    title: "native title".to_owned(),
                },
                default: ConfirmationDefault::Yes,
            }),
            "a Superseded Card's Resurrect stops to ask before it forks a new line"
        );
    }

    #[test]
    fn the_resurrect_superseded_confirmation_says_it_forks_a_new_line() {
        let card = claude("s-superseded");
        let wording = ConfirmationReason::ResurrectSuperseded {
            card,
            title: String::new(),
        }
        .to_string();
        assert!(
            wording.contains("forks a new line"),
            "the settled design (ADR-0012): the UI says so before it does it: {wording}"
        );
    }

    #[test]
    fn resurrect_on_a_superseded_card_answered_confirmed_resumes_it() {
        let id = claude("s-superseded");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: PLACE,
                confirmed: true,
            },
            &derived(vec![superseded_card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::Spawn(SpawnRequest {
                    gone_folder: None,
                    harness: HarnessKind::ClaudeCode,
                    cwd: PathBuf::from(PROJ),
                    kind: SpawnKind::Resume {
                        session: SessionId::new("s-superseded".to_owned()),
                    },
                    placement: PLACE,
                }),
                Vec::new()
            ),
            "re-submitting the confirmed Intent runs exactly the same Spawn an ordinary \
             Resurrect would"
        );
    }

    #[test]
    fn resurrect_falls_back_to_the_repository_root_when_the_folder_is_gone() {
        // actions.feature: "Resurrect falls back to the repository root when the folder is gone".
        let id = claude("s-worktree");
        let planned = plan(
            Intent::Resurrect {
                card: id.clone(),
                placement: PLACE,
                confirmed: false,
            },
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        assert_eq!(
            commands(&planned),
            [Command::Spawn(SpawnRequest {
                // The Session is opening somewhere other than the folder it remembers, which is
                // the whole content of this test — now stated in the request as well (`ADR-0017`),
                // so the shell can say so without re-deriving the fallback chain.
                gone_folder: Some(PathBuf::from(WORKTREE)),
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from(PROJ),
                kind: SpawnKind::Resume {
                    session: SessionId::new("s-worktree".to_owned()),
                },
                placement: PLACE,
            })],
            "the deleted worktree is replaced by the repository root, decided here and purely"
        );
    }

    #[test]
    fn resurrect_is_refused_when_the_folder_is_gone_and_no_repository_root_is_known() {
        let id = claude("s-nowhere");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(WORKTREE),
                folder_exists: false,
                repo_root: RepoRoot::NotARepository,
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::ResurrectionFolderGone {
                    card: id,
                    folder: PathBuf::from(WORKTREE),
                    title: "native title".to_owned(),
                },
            }),
            "with nowhere honest to resume, nothing is spawned — a folder nobody chose is a guess"
        );
    }

    #[test]
    fn resurrect_is_refused_when_the_gathered_facts_are_for_a_different_folder() {
        // M-d: `plan_resurrect`'s own `facts_are_for` guard, mirroring the Summon test above.
        // `facts.repo_root` here answers `Root(PROJ)` — the *fallback* Resurrect would otherwise
        // take when `folder_exists` is false — but the facts were gathered for `WORKTREE`, the
        // Card's own folder, not `PROJ`, so neither the primary nor the fallback path may be
        // trusted: both branches of `plan_resurrect`'s `cwd` computation read `facts_match`
        // first, and this pins that neither one bypasses it.
        let id = claude("s-mismatched-facts");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Dead, None, WORKTREE)]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::from(PROJ),
                folder_exists: true,
                repo_root: RepoRoot::Root(PathBuf::from(PROJ)),
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::ResurrectionFolderGone {
                    card: id,
                    folder: PathBuf::from(WORKTREE),
                    title: "native title".to_owned(),
                },
            }),
            "facts gathered for PROJ must never resume a Card whose own folder is WORKTREE, \
             however `folder_exists`/`repo_root` answer"
        );
    }

    #[test]
    fn a_session_that_recorded_no_folder_is_refused_in_words_a_user_can_act_on() {
        // ADR-0008's ghost: a Claude Code background run with no transcript, no Catalog row and
        // no folder. The old sentence interpolated the empty path — "its folder  is gone" — and
        // told the user to restore something it could not name. Both forms now say what is
        // actually the matter, and offer the one action that works on such a Card.
        let id = claude("e110002e");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Dead, None, "")]),
            &tracking(&[&id], &[], &[]),
            &PlanFacts {
                chamber_of: std::collections::BTreeMap::new(),
                target: None,
                folder: PathBuf::new(),
                folder_exists: false,
                repo_root: RepoRoot::NotARepository,
                just_spawned: None,
                own_pane: crate::plan::OwnPaneFact::NotInWezterm,
            },
        );

        let Planned::Refuse(refusal) = planned else {
            panic!("a Session with no folder must be refused, got {planned:?}")
        };
        assert_eq!(
            refusal.reason,
            RefusalReason::ResurrectionFolderGone {
                card: id,
                folder: PathBuf::new(),
                title: "native title".to_owned(),
            },
        );

        for rendered in [refusal.reason.to_string(), refusal.reason.compact()] {
            assert!(
                rendered.contains("folder"),
                "the refusal still says what is missing: {rendered}"
            );
            assert!(
                rendered.contains("Bury"),
                "the remedy is the one action that works here: {rendered}"
            );
            assert!(
                !rendered.contains("is gone"),
                "nothing is claimed to have gone: nothing was ever recorded: {rendered}"
            );
            assert!(
                !rendered.contains("  "),
                "no empty path is interpolated into the sentence: {rendered:?}"
            );
        }
    }

    #[test]
    fn resurrect_refuses_a_live_card_and_names_the_state_found() {
        // actions.feature: "Resurrect refuses a live card" — every alive state, Unknown included,
        // because Unknown means the Session could not be ruled out as alive.
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let intent = Intent::Resurrect {
                card: id.clone(),
                placement: PLACE,
                confirmed: false,
            };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]),
                &tracking(&[&id], &[], &[]),
                &folder_present(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::NotDead {
                        card: id,
                        state,
                        title: "native title".to_owned(),
                    },
                }),
                "{state:?}: refused, with the state carried as data, and nothing spawned"
            );
        }
    }

    #[test]
    fn resurrect_refuses_a_card_absent_from_this_tick() {
        let id = claude("s-vanished");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: id },
            }),
            "Rule A: acting on a Card this tick does not show would be acting on a memory"
        );
    }

    // ---- Jump (Rule J) ----------------------------------------------------------------------

    #[test]
    fn jump_focuses_the_verified_pane_of_every_alive_state() {
        // actions.feature: "Jump focuses the card's pane". Unknown-with-a-pane is included by
        // design: Unknown says we cannot tell what the agent is doing, not where it is.
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let planned = plan(
                Intent::Jump { card: id.clone() },
                &derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Do(Command::Activate(pane(LIVE_PANE)), Vec::new()),
                "{state:?}: the Card's own this-tick pane is the target"
            );
        }
    }

    #[test]
    fn jump_refuses_a_card_in_the_shadowrealm_and_names_the_gesture_that_works() {
        // Rule W: the Shadowrealm is where things go to stay out of sight, so Jump would take
        // the user to the one place the design promises never to take them. The remedy is the
        // come-here gesture, which un-parks it into the Portal.
        let id = claude("s-parked");
        let parked = Card {
            shadowrealm: true,
            ..card(&id, CardState::Waiting, Some(pane(7)), PROJ)
        };
        let intent = Intent::Jump { card: id.clone() };

        let planned = plan(
            intent.clone(),
            &derived(vec![parked]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::JumpIntoShadowrealm {
                    card: id,
                    title: "native title".to_owned(),
                },
            }),
            "checked before the state: a Waiting Session in the Shadowrealm is still Waiting, \
             and this refusal is about where it is, not what it is"
        );
        let rendered = RefusalReason::JumpIntoShadowrealm {
            card: claude("s-parked"),
            title: String::new(),
        }
        .to_string();
        assert!(rendered.contains("shadowrealm"), "{rendered}");
        assert!(
            rendered.contains("backspace"),
            "the remedy must name a key the user can press: {rendered}"
        );
    }

    #[test]
    fn a_card_in_the_shadowrealm_can_still_be_called_back() {
        // The symmetry ADR-0005 rests on (portal_pane_mechanics.rs Q5c): un-parking is the same
        // rotation with the roles swapped, so Rule P needs no special case at all.
        let id = claude("s-parked");
        let parked = Card {
            shadowrealm: true,
            ..card(&id, CardState::Busy, Some(pane(7)), PROJ)
        };

        let planned = plan(
            Intent::Call {
                card: id.clone(),
                placement: Placement::SplitRight,
            },
            &derived(vec![parked]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        match planned {
            Planned::Do(command, rest) => assert_eq!(
                (command, rest),
                (
                    Command::MovePane {
                        pane: pane(7),
                        placement: Placement::SplitRight,
                    },
                    Vec::new()
                )
            ),
            other => panic!("a parked Card must still be Callable, got {other:?}"),
        }
    }

    #[test]
    fn jump_refuses_a_dead_card() {
        // actions.feature: "Jump refuses a Dead card".
        let id = claude("s-dead");
        let intent = Intent::Jump { card: id.clone() };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::CardIsDead {
                    card: id.clone(),
                    title: "native title".to_owned(),
                },
            })
        );
        // FIX 7: the old wording ("Resurrect it first") named an action with no key of its own —
        // `enter` used to Resurrect a Dead Card, but `ADR-0005` reassigned it to Jump-only. The
        // remedy must name the gesture that actually works instead.
        let rendered = RefusalReason::CardIsDead {
            card: id,
            title: String::new(),
        }
        .to_string();
        assert!(
            rendered.contains("backspace"),
            "the remedy must name a key the user can press: {rendered}"
        );
    }

    #[test]
    fn jump_refuses_a_dead_superseded_ancestor_in_the_very_same_words() {
        // QA, wave 31: `enter` on a *folded* Dead ancestor read as a silent no-op. Nothing here
        // was ever silent — being Superseded, and being folded behind a head, are facts about the
        // sidebar's shape, and `plan` has no case for either. A folded ancestor is a Card like
        // any other and Rule J refuses it exactly like any other Dead Card, word for word. Pinned
        // so nobody "fixes" the silence by inventing a second Jump refusal here: the real defect
        // was the folded row never rendering the shake (`agentlemancer-ui`), and the fork nuance a
        // Superseded Card deserves belongs to `ResurrectSuperseded`, which is the confirmation
        // this refusal's own remedy leads to (`ADR-0012`: the surface says so before it does it).
        let head = claude("s-head");
        let id = claude("s-ancestor");
        let ancestor = Card {
            lineage: crate::domain::CardLineage {
                superseded: true,
                folded: Vec::new(),
            },
            ..card(&id, CardState::Dead, None, PROJ)
        };
        let folding_head = Card {
            lineage: crate::domain::CardLineage {
                superseded: false,
                folded: vec![id.clone()],
            },
            ..card(&head, CardState::Idle, Some(pane(3)), PROJ)
        };
        let intent = Intent::Jump { card: id.clone() };

        let planned = plan(
            intent.clone(),
            &derived(vec![folding_head, ancestor]),
            &tracking(&[&head, &id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::CardIsDead {
                    card: id.clone(),
                    title: "native title".to_owned(),
                },
            }),
            "a refusal, never a `None` and never silence"
        );
        assert_eq!(
            RefusalReason::CardIsDead {
                card: id,
                title: "the old line".to_owned(),
            }
            .to_string(),
            "cannot Jump to \"the old line\": it is Dead, with no live pane to jump to; \
             press backspace to resurrect it here instead",
        );
    }

    #[test]
    fn jump_refuses_a_live_card_with_no_pane_verified_this_tick() {
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let intent = Intent::Jump { card: id.clone() };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, state, None, PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::PaneNotVerified {
                        card: id,
                        state,
                        title: "native title".to_owned(),
                    },
                }),
                "{state:?}: alive but unlocated — the honest answer is that there is nothing \
                 to focus, never another pane"
            );
        }
    }

    #[test]
    fn jump_never_focuses_another_cards_pane() {
        // actions.feature: "Jump on a just-vanished pane fails cleanly" — plan's half of it.
        // The pane may be gone by the time the mux is called; that outcome is the shell's to
        // surface. What plan guarantees is that no *other* pane is focused instead.
        let target = claude("s-target");
        let other = opencode("s-other");
        let this_tick = derived(vec![
            card(&target, CardState::Busy, None, PROJ),
            card(&other, CardState::Busy, Some(pane(OTHER_PANE)), PROJ),
        ]);

        let planned = plan(
            Intent::Jump {
                card: target.clone(),
            },
            &this_tick,
            &tracking(&[&target, &other], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: Intent::Jump {
                    card: target.clone()
                },
                reason: RefusalReason::PaneNotVerified {
                    card: target,
                    state: CardState::Busy,
                    title: "native title".to_owned(),
                },
            })
        );
    }

    #[test]
    fn jump_and_call_on_a_detached_card_refuse_with_the_refusal_that_knows_why() {
        // ADR-0006: the defect was a detached Session answering `PaneNotVerified`, whose remedy
        // is "the next tick may verify one" — a promise no tick can keep for a process with no
        // controlling terminal. Rule Dt is checked first so the better-informed refusal wins.
        let target = claude("s-detached");
        let this_tick = derived(vec![detached_card(
            &target,
            CardState::Busy,
            "/home/u/proj",
        )]);
        let tracking = tracking(&[&target], &[], &[]);

        for intent in [
            Intent::Jump {
                card: target.clone(),
            },
            Intent::Call {
                card: target.clone(),
                placement: Placement::SplitRight,
            },
        ] {
            let planned = plan(intent.clone(), &this_tick, &tracking, &no_folder_facts());

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::Detached {
                        card: target.clone(),
                        state: CardState::Busy,
                        title: "native title".to_owned(),
                    },
                }),
                "one fact, one refusal, for both halves of \"I go to it / it comes to me\""
            );
        }
    }

    #[test]
    fn a_live_card_that_is_merely_unlocated_still_gets_the_next_tick_refusal() {
        // The other side of the same gate: `detached: false` with no pane is the ordinary
        // "not verified this tick", whose remedy is honest and must not be replaced.
        let target = claude("s-somewhere");
        let this_tick = derived(vec![card_without_agent(
            &target,
            CardState::Busy,
            None,
            "/home/u/proj",
        )]);

        let planned = plan(
            Intent::Jump {
                card: target.clone(),
            },
            &this_tick,
            &tracking(&[&target], &[], &[]),
            &no_folder_facts(),
        );

        assert!(
            matches!(
                planned,
                Planned::Refuse(Refusal {
                    reason: RefusalReason::PaneNotVerified { .. },
                    ..
                })
            ),
            "{planned:?}"
        );
    }

    #[test]
    fn the_detached_refusal_promises_nothing_it_cannot_keep_and_names_the_one_remedy_that_works() {
        // Its prose is a decision (ADR-0006): Resurrect is refused on a living Card and the
        // come-here gesture *is* this refusal, so naming either would walk the user into a
        // second refusal. Bury is the one action that works on a Card there is nowhere to go
        // to — it untracks the Card and leaves the Session running, untouched.
        let rendered = RefusalReason::Detached {
            card: claude("s1"),
            state: CardState::Busy,
            title: "the background run".to_owned(),
        }
        .to_string();

        assert!(
            rendered.starts_with("cannot go to \"the background run\""),
            "{rendered}"
        );
        assert!(rendered.contains("no terminal"), "{rendered}");
        assert!(rendered.contains("now or later"), "{rendered}");
        assert!(
            rendered.contains("Bury"),
            "the one remedy that is not itself refused: {rendered}"
        );
        assert!(
            !rendered.contains("next tick"),
            "the false promise this variant exists to remove: {rendered}"
        );
        assert!(
            !rendered.contains("Resurrect") && !rendered.contains("backspace"),
            "and no remedy `plan` would itself refuse: {rendered}"
        );
    }

    #[test]
    fn no_planned_command_ever_names_a_pane_absent_from_this_tick() {
        // Blast Radius as discipline, not just as typestate: sweep every Intent over a fixture
        // and assert that any Activate names a pane this tick's Derived actually carries.
        let live = claude("s-live");
        let dead = opencode("s-dead");
        let this_tick = derived(vec![
            card(&live, CardState::Busy, Some(pane(LIVE_PANE)), PROJ),
            card(&dead, CardState::Dead, None, PROJ),
        ]);
        let known: Vec<VerifiedPane> = this_tick
            .cards
            .iter()
            .filter_map(|c| c.pane.clone())
            .collect();
        let state = tracking(&[&live, &dead], &[], &[]);

        let intents = vec![
            Intent::Jump { card: live.clone() },
            Intent::Jump { card: dead.clone() },
            Intent::Resurrect {
                card: dead.clone(),
                placement: PLACE,
                confirmed: false,
            },
            Intent::Bury { card: live.clone() },
            Intent::Rename {
                card: live.clone(),
                alias: "alias".to_owned(),
            },
            Intent::Raise {
                session: dead.clone(),
            },
            Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from(PROJ),
                placement: PLACE,
            },
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
        ];

        for intent in intents {
            let planned = plan(intent.clone(), &this_tick, &state, &folder_present());
            if let Planned::Do(first, rest) = planned {
                for command in std::iter::once(first).chain(rest) {
                    if let Command::Activate(target) = command {
                        assert!(
                            known.contains(&target),
                            "{intent:?} planned Activate on a pane no Card carried this tick"
                        );
                    }
                }
            }
        }
    }

    // ---- Call (Rule P) ----------------------------------------------------------------------

    #[test]
    fn call_moves_the_verified_pane_of_every_alive_state_to_the_asked_placement() {
        // arrivals.feature: "Call brings a living Session's pane here". Unknown-with-a-pane is
        // included for Rule J's reason verbatim: Unknown says we cannot tell what the agent is
        // doing, not where it is — and moving a pane touches no observed process.
        for state in ALIVE_STATES {
            for placement in PLACEMENTS {
                let id = claude("s-live");
                let planned = plan(
                    Intent::Call {
                        card: id.clone(),
                        placement,
                    },
                    &derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]),
                    &tracking(&[&id], &[], &[]),
                    &no_folder_facts(),
                );

                assert_eq!(
                    planned,
                    Planned::Do(
                        Command::MovePane {
                            pane: pane(LIVE_PANE),
                            placement,
                        },
                        Vec::new()
                    ),
                    "{state:?} / {placement:?}: the Card's own this-tick pane, moved where the \
                     key asked — nothing spawned, nothing signalled"
                );
            }
        }
    }

    #[test]
    fn call_never_spawns_and_never_signals() {
        // The whole point of Call being a *move*: one pty. A Spawn here would duplicate the
        // Session, and a SignalAgent would end the very agent the user asked to see.
        let id = claude("s-live");
        let planned = plan(
            Intent::Call {
                card: id.clone(),
                placement: PLACE,
            },
            &derived(vec![card(
                &id,
                CardState::Busy,
                Some(pane(LIVE_PANE)),
                PROJ,
            )]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        for command in commands(&planned) {
            match command {
                Command::MovePane { .. } => {}
                Command::Spawn(_)
                | Command::Activate(_)
                | Command::SignalAgent { .. }
                | Command::SaveTracking(_)
                | Command::RenameNative { .. }
                | Command::RemoveWorktree { .. }
                | Command::RemoveRequestedWorktree { .. }
                | Command::ForceRemoveWorktree { .. }
                | Command::StartSweep { .. }
                | Command::SpawnShell(_)
                | Command::SpawnLanding(_)
                | Command::SetZoom { .. } => {
                    panic!("Call emitted {command:?}; a move is its only effect")
                }
            }
        }
    }

    #[test]
    fn call_refuses_a_dead_card_and_points_at_resurrect() {
        // arrivals.feature: "Call refuses a Dead Card".
        let id = claude("s-dead");
        let intent = Intent::Call {
            card: id.clone(),
            placement: PLACE,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::NothingToCall {
                    card: id,
                    title: "native title".to_owned(),
                },
            })
        );
        assert!(
            RefusalReason::NothingToCall {
                card: claude("s-dead"),
                title: String::new(),
            }
            .to_string()
            .contains("Resurrect"),
            "the remedy is the action that would work"
        );
    }

    #[test]
    fn call_refuses_a_live_card_with_no_pane_verified_this_tick() {
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let intent = Intent::Call {
                card: id.clone(),
                placement: PLACE,
            };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, state, None, PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::CallPaneNotVerified {
                        card: id,
                        state,
                        title: "native title".to_owned(),
                    },
                }),
                "{state:?}: alive but unlocated — there is nothing to bring here, and never \
                 another Card's pane"
            );
        }
    }

    #[test]
    fn call_never_moves_another_cards_pane() {
        let target = claude("s-target");
        let other = opencode("s-other");

        let planned = plan(
            Intent::Call {
                card: target.clone(),
                placement: PLACE,
            },
            &derived(vec![
                card(&target, CardState::Busy, None, PROJ),
                card(&other, CardState::Busy, Some(pane(OTHER_PANE)), PROJ),
            ]),
            &tracking(&[&target, &other], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            refusal(&planned).reason,
            RefusalReason::CallPaneNotVerified {
                card: target,
                state: CardState::Busy,
                title: "native title".to_owned(),
            },
            "the neighbouring Card's pane is not a fallback"
        );
    }

    #[test]
    fn call_refuses_a_card_absent_from_this_tick() {
        let id = claude("s-vanished");
        let intent = Intent::Call {
            card: id.clone(),
            placement: PLACE,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: id },
            })
        );
    }

    // ---- Slay (Rule X) --------------------------------------------------------------------

    #[test]
    fn slay_asks_first_and_then_signals_exactly_the_attributed_process() {
        // arrivals.feature: "Slay asks before ending a living Session". The confirmed path is
        // the `Intent` the question carried, re-submitted verbatim — never one the UI composed.
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let this_tick = derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]);
            let state_of_record = tracking(&[&id], &[], &[]);

            let asked = plan(
                Intent::Slay {
                    card: id.clone(),
                    confirmed: false,
                },
                &this_tick,
                &state_of_record,
                &no_folder_facts(),
            );

            assert_eq!(
                asked,
                Planned::NeedsConfirm(Confirmation {
                    on_confirm: Intent::Slay {
                        card: id.clone(),
                        confirmed: true,
                    },
                    reason: ConfirmationReason::SlayLive {
                        card: id.clone(),
                        state,
                        process: agent(&id, AGENT_PID),
                        title: "native title".to_owned(),
                    },
                    default: ConfirmationDefault::Yes,
                }),
                "{state:?}: every living state is asked about, Unknown included"
            );

            let Planned::NeedsConfirm(confirmation) = asked else {
                panic!("just asserted a NeedsConfirm");
            };
            let done = plan(
                confirmation.on_confirm,
                &this_tick,
                &state_of_record,
                &no_folder_facts(),
            );

            assert_eq!(
                done,
                Planned::Do(
                    Command::SignalAgent {
                        process: agent(&id, AGENT_PID),
                    },
                    Vec::new()
                ),
                "{state:?}: one signal, to the process reconcile attributed, and nothing else"
            );
        }
    }

    #[test]
    fn slay_touches_no_tracking_and_no_pane() {
        // Slay ends a process. It does not untrack the Card (that is Bury), does not close or
        // move the pane, and does not spawn a replacement.
        let id = claude("s-live");
        let planned = plan(
            Intent::Slay {
                card: id.clone(),
                confirmed: true,
            },
            &derived(vec![card(
                &id,
                CardState::Busy,
                Some(pane(LIVE_PANE)),
                PROJ,
            )]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        for command in commands(&planned) {
            match command {
                Command::SignalAgent { .. } => {}
                Command::Spawn(_)
                | Command::Activate(_)
                | Command::MovePane { .. }
                | Command::SaveTracking(_)
                | Command::RenameNative { .. }
                | Command::RemoveWorktree { .. }
                | Command::RemoveRequestedWorktree { .. }
                | Command::ForceRemoveWorktree { .. }
                | Command::StartSweep { .. }
                | Command::SpawnShell(_)
                | Command::SpawnLanding(_)
                | Command::SetZoom { .. } => {
                    panic!("Slay emitted {command:?}; one signal is its only effect")
                }
            }
        }
    }

    #[test]
    fn slay_refuses_a_dead_card_before_asking_anything() {
        // Nothing to ask, so nobody is asked: the refusal is checked before the question, the
        // same ordering Rule B uses.
        for confirmed in [false, true] {
            let id = claude("s-dead");
            let intent = Intent::Slay {
                card: id.clone(),
                confirmed,
            };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::NothingToSlay {
                        card: id,
                        title: "native title".to_owned(),
                    },
                }),
                "confirmed: {confirmed} — a Dead Card is refused either way"
            );
        }
    }

    #[test]
    fn slay_refuses_every_shape_in_which_the_process_is_not_certain() {
        // The rule this test exists for (prime directive): a wrong SIGTERM cannot be undone, so
        // *every* way `reconcile`'s Rule P declines to name a process — no verified pane, no
        // tty, an unreadable process table, nothing of this harness on the tty, or two
        // candidates — arrives here as one `agent: None`, and every one of them is refused.
        // Confirming does not unlock it: the answer to "are you sure" cannot supply evidence.
        for state in ALIVE_STATES {
            for confirmed in [false, true] {
                for pane_this_tick in [None, Some(pane(LIVE_PANE))] {
                    let id = claude("s-live");
                    let intent = Intent::Slay {
                        card: id.clone(),
                        confirmed,
                    };

                    let planned = plan(
                        intent.clone(),
                        &derived(vec![card_without_agent(&id, state, pane_this_tick, PROJ)]),
                        &tracking(&[&id], &[], &[]),
                        &no_folder_facts(),
                    );

                    assert_eq!(
                        planned,
                        Planned::Refuse(Refusal {
                            refused: intent,
                            reason: RefusalReason::NoAttributableProcess {
                                card: id,
                                state,
                                title: "native title".to_owned(),
                            },
                        }),
                        "{state:?} / confirmed: {confirmed}: with no attributed process there \
                         is nothing agentlemancer will signal, and no question worth asking"
                    );
                }
            }
        }
    }

    #[test]
    fn slay_never_signals_another_cards_process() {
        let target = claude("s-target");
        let other = opencode("s-other");

        let planned = plan(
            Intent::Slay {
                card: target.clone(),
                confirmed: true,
            },
            &derived(vec![
                card_without_agent(&target, CardState::Busy, Some(pane(LIVE_PANE)), PROJ),
                card(&other, CardState::Busy, Some(pane(OTHER_PANE)), PROJ),
            ]),
            &tracking(&[&target, &other], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            refusal(&planned).reason,
            RefusalReason::NoAttributableProcess {
                card: target,
                state: CardState::Busy,
                title: "native title".to_owned(),
            },
            "the neighbouring Card's process is not a fallback — refusing is the only answer"
        );
    }

    #[test]
    fn slay_refuses_a_card_absent_from_this_tick() {
        let id = claude("s-vanished");
        let intent = Intent::Slay {
            card: id.clone(),
            confirmed: true,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: id },
            }),
            "Rule A: a Card this tick does not show is a memory, and its pid is a memory too"
        );
    }

    #[test]
    fn bury_and_slay_never_borrow_each_others_names() {
        // The sharper replacement for the blanket "slay" ban that used to sit in the avoided
        // word list: the two are different actions with different consequences, so neither may
        // ever be described in the other's word (CONTEXT.md "Bury", "Slay").
        let id = claude("s-a");
        let not_raised = RefusalReason::NotRaised {
            card: id.clone(),
            buried: true,
            title: String::new(),
        }
        .to_string();
        let nothing_to_undo = RefusalReason::NothingToUndo.to_string();
        let slay = ConfirmationReason::SlayLive {
            card: id.clone(),
            state: CardState::Busy,
            process: agent(&id, AGENT_PID),
            title: String::new(),
        }
        .to_string();
        let nothing_to_slay = RefusalReason::NothingToSlay {
            card: id,
            title: String::new(),
        }
        .to_string();

        for text in [&not_raised, &nothing_to_undo] {
            assert!(
                !text.to_lowercase().contains("slay"),
                "Bury is never called Slay: {text}"
            );
        }
        for text in [&slay, &nothing_to_slay] {
            assert!(
                !text.to_lowercase().contains("bury") && !text.to_lowercase().contains("untrack"),
                "Slay is never called Bury: {text}"
            );
        }
    }

    #[test]
    fn the_slay_question_names_the_session_and_rules_out_sigkill() {
        // Errors Are Written for Agents, applied to a question: the user is told exactly which
        // Session is about to lose its agent, and that the signal is the gentle one — because
        // "ask it to end" and "kill it" are different promises.
        let id = claude("s-live");
        let rendered = ConfirmationReason::SlayLive {
            card: id.clone(),
            state: CardState::Busy,
            process: agent(&id, AGENT_PID),
            title: String::new(),
        }
        .to_string();

        assert!(rendered.contains("s-live"), "{rendered}");
        assert!(rendered.contains("SIGTERM"), "{rendered}");
        assert!(rendered.contains("never SIGKILL"), "{rendered}");
    }

    #[test]
    fn the_slay_confirmation_never_shows_a_pid_the_user_cannot_re_verify() {
        // FIX7: the pid is captured at question time by *this* tick's Rule P, but Slay
        // re-plans fresh from whatever tick the user's answer lands in — a different pid may be
        // attributed by then (the agent restarted, or the observation simply changed). Showing
        // the old one would let the text the user consented to go stale, and a pid is not
        // something a user can check against their own process list the way a Session name is.
        // Two different pids must render identically: nothing about the text may depend on it.
        let id = claude("s-live");
        let with_one_pid = ConfirmationReason::SlayLive {
            card: id.clone(),
            state: CardState::Busy,
            process: agent(&id, AGENT_PID),
            title: String::new(),
        }
        .to_string();
        let with_another_pid = ConfirmationReason::SlayLive {
            card: id.clone(),
            state: CardState::Busy,
            process: agent(&id, AGENT_PID + 1),
            title: String::new(),
        }
        .to_string();

        assert!(
            !with_one_pid.contains(&AGENT_PID.to_string()),
            "{with_one_pid}"
        );
        assert_eq!(
            with_one_pid, with_another_pid,
            "the question's text must not depend on which pid was attributed this tick"
        );
    }

    // ---- Placement --------------------------------------------------------------------------

    #[test]
    fn every_arrival_carries_the_placement_it_was_asked_for_unchanged() {
        // `plan` decides *whether*, never *where*: the placement the Intent carried is the one
        // the Command gets, for all three arrivals and all three placements (ADR-0004).
        let dead = claude("s-dead");
        let live = claude("s-live");

        for placement in PLACEMENTS {
            let summoned = plan(
                Intent::Summon {
                    harness: HarnessKind::ClaudeCode,
                    folder: PathBuf::from(PROJ),
                    placement,
                },
                &derived(Vec::new()),
                &tracking(&[], &[], &[]),
                &folder_present(),
            );
            match commands(&summoned).as_slice() {
                [Command::Spawn(request)] => assert_eq!(request.placement, placement),
                other => panic!("expected one Spawn, got {other:?}"),
            }

            let resurrected = plan(
                Intent::Resurrect {
                    card: dead.clone(),
                    placement,
                    confirmed: false,
                },
                &derived(vec![card(&dead, CardState::Dead, None, PROJ)]),
                &tracking(&[&dead], &[], &[]),
                &folder_present(),
            );
            match commands(&resurrected).as_slice() {
                [Command::Spawn(request)] => assert_eq!(request.placement, placement),
                other => panic!("expected one Spawn, got {other:?}"),
            }

            let called = plan(
                Intent::Call {
                    card: live.clone(),
                    placement,
                },
                &derived(vec![card(
                    &live,
                    CardState::Idle,
                    Some(pane(LIVE_PANE)),
                    PROJ,
                )]),
                &tracking(&[&live], &[], &[]),
                &no_folder_facts(),
            );
            match commands(&called).as_slice() {
                [
                    Command::MovePane {
                        placement: asked, ..
                    },
                ] => assert_eq!(*asked, placement),
                other => panic!("expected one MovePane, got {other:?}"),
            }
        }
    }

    // ---- Bury (Rule B) ----------------------------------------------------------------------

    #[test]
    fn burying_a_card_needs_no_confirmation_and_only_saves_tracking() {
        // actions.feature: "Bury a Dead card" — the Card leaves the sidebar, the Session stays
        // in the Catalog, and nothing at all is done to the Session. Name-only rename
        // (`ADR-0020`, R-tests item 3): this now describes every Bury, not a Dead-only special
        // case, so the assertion is unchanged.
        let id = claude("s-dead");
        let planned = plan(
            Intent::Bury { card: id.clone() },
            &derived(vec![card(&id, CardState::Dead, None, PROJ)]),
            &tracking(&[&id], &[], &[(&id, "my alias")]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::SaveTracking(tracking(&[], &[&id], &[(&id, "my alias")])),
                Vec::new()
            ),
            "one SaveTracking, moving the id from tracked to buried; the alias survives so \
             tracking it again restores what the user had"
        );
    }

    #[test]
    fn burying_a_live_card_untracks_immediately_with_no_confirmation() {
        // Retargeted (`ADR-0020`, D1, R-tests item 1): the confirmation this test used to assert
        // is the one `ConfirmationReason::BuryLive` removed. Every alive state, Unknown
        // included (`CardState::is_alive` rules that a Session we could not rule out as live is
        // untracked, never assumed dead) — the new contract asks nothing at all.
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let planned = plan(
                Intent::Bury { card: id.clone() },
                &derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Do(
                    Command::SaveTracking(tracking(&[], &[&id], &[])),
                    Vec::new()
                ),
                "{state:?}: no NeedsConfirm — Bury saves tracking directly, in every state"
            );
        }
    }

    #[test]
    fn a_bury_of_a_live_card_untracks_it_and_leaves_the_session_running() {
        // Retargeted (`ADR-0020`, R-tests item 2): the `confirmed` distinction this test used to
        // exercise no longer exists — kept is the part that still means something, that burial
        // never touches the Session.
        for state in ALIVE_STATES {
            let id = claude("s-live");
            let planned = plan(
                Intent::Bury { card: id.clone() },
                &derived(vec![card(&id, state, Some(pane(LIVE_PANE)), PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                commands(&planned),
                [Command::SaveTracking(tracking(&[], &[&id], &[]))],
                "{state:?}: SaveTracking is the only Command — burial never touches the Session, \
                 so the agent keeps running unaffected"
            );
        }
    }

    #[test]
    fn bury_refuses_a_card_absent_from_this_tick() {
        let id = claude("s-gone");
        let intent = Intent::Bury { card: id.clone() };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[], &[&id], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: id },
            }),
            "there is nothing to hide from the sidebar that the sidebar does not show"
        );
    }

    #[test]
    fn burying_a_card_the_record_does_not_raise_is_refused_rather_than_saved_unchanged() {
        // Both no-change shapes: already buried, and simply absent from `tracked`. Either way the
        // write would rewrite the record byte-for-byte, which Rules K and C already refuse to
        // announce as an action.
        for (buried_already, alive) in [(true, false), (false, true)] {
            let id = claude("s-untracked");
            let state = if alive {
                CardState::Busy
            } else {
                CardState::Dead
            };
            let buried_ids: &[&CardId] = if buried_already { &[&id] } else { &[] };
            let intent = Intent::Bury { card: id.clone() };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, state, None, PROJ)]),
                &tracking(&[], buried_ids, &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::NotRaised {
                        card: id,
                        buried: buried_already,
                        title: "native title".to_owned(),
                    },
                }),
                "buried_already={buried_already}: refused, and refused *before* any \
                 confirmation is asked — a question whose answer changes nothing is not asked"
            );
        }
    }

    // ---- Raise (Rule K) ---------------------------------------------------------------------

    #[test]
    fn raising_a_buried_session_unburies_it() {
        // actions.feature: "Raise a buried Session again" — from the Catalog, so the Session is
        // deliberately absent from this tick's Derived.
        let id = opencode("s-buried");
        let planned = plan(
            Intent::Raise {
                session: id.clone(),
            },
            &derived(Vec::new()),
            &tracking(&[], &[&id], &[(&id, "my alias")]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::SaveTracking(tracking(&[&id], &[], &[(&id, "my alias")])),
                Vec::new()
            ),
            "un-buried and Raised in one write; the alias set before burial is still there"
        );
    }

    #[test]
    fn raising_an_unraised_catalogued_session_gives_it_a_card() {
        let id = opencode("s-catalogued");
        let planned = plan(
            Intent::Raise {
                session: id.clone(),
            },
            &derived(Vec::new()),
            &tracking(&[], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [Command::SaveTracking(tracking(&[&id], &[], &[]))]
        );
    }

    #[test]
    fn raising_an_already_raised_session_is_refused_rather_than_silently_doing_nothing() {
        let id = claude("s-raised");
        let intent = Intent::Raise {
            session: id.clone(),
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::AlreadyRaised { card: id },
            }),
            "an empty Do would be reported as a successful action that changed nothing"
        );
    }

    // ---- Rename (Rule N) --------------------------------------------------------------------

    #[test]
    fn rename_saves_the_alias_before_attempting_the_native_write_through() {
        // actions.feature: "Rename sets a local alias immediately" + "Rename writes through to
        // the harness where supported". Both Commands, in this order, always.
        let id = claude("s-named");
        let planned = plan(
            Intent::Rename {
                card: id.clone(),
                alias: "my alias".to_owned(),
            },
            &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Do(
                Command::SaveTracking(tracking(&[&id], &[], &[(&id, "my alias")])),
                vec![Command::RenameNative {
                    card: id,
                    title: "my alias".to_owned(),
                }],
            ),
            "the local alias is durable first, so a failed write-through can never cost the \
             user the rename they asked for"
        );
    }

    #[test]
    fn rename_asks_every_program_to_follow_and_predicts_none() {
        // "Failed write-through keeps the alias and surfaces the failure": plan emits the
        // attempt for every harness and never guesses capability — RenameError::Unsupported is
        // an outcome the shell reports, not something plan pre-judges.
        for id in [claude("s-cc"), opencode("s-oc")] {
            let planned = plan(
                Intent::Rename {
                    card: id.clone(),
                    alias: "my alias".to_owned(),
                },
                &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                commands(&planned),
                [
                    Command::SaveTracking(tracking(&[&id], &[], &[(&id, "my alias")])),
                    Command::RenameNative {
                        card: id.clone(),
                        title: "my alias".to_owned(),
                    },
                ],
                "{id:?}: both Commands, whatever the program"
            );
        }
    }

    #[test]
    fn rename_records_the_alias_verbatim() {
        let id = claude("s-named");
        let alias = "  spaced  MiXeD  ";
        let planned = plan(
            Intent::Rename {
                card: id.clone(),
                alias: alias.to_owned(),
            },
            &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [
                Command::SaveTracking(tracking(&[&id], &[], &[(&id, alias)])),
                Command::RenameNative {
                    card: id,
                    title: alias.to_owned(),
                },
            ],
            "no trimming, no normalization: what the user typed is what the Card shows"
        );
    }

    #[test]
    fn rename_replaces_an_existing_alias() {
        let id = claude("s-named");
        let planned = plan(
            Intent::Rename {
                card: id.clone(),
                alias: "second".to_owned(),
            },
            &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
            &tracking(&[&id], &[], &[(&id, "first")]),
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [
                Command::SaveTracking(tracking(&[&id], &[], &[(&id, "second")])),
                Command::RenameNative {
                    card: id,
                    title: "second".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn rename_to_a_blank_alias_is_refused() {
        for alias in ["", "   ", "\t\n"] {
            let id = claude("s-named");
            let intent = Intent::Rename {
                card: id.clone(),
                alias: alias.to_owned(),
            };

            let planned = plan(
                intent.clone(),
                &derived(vec![card(&id, CardState::Idle, None, PROJ)]),
                &tracking(&[&id], &[], &[]),
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::BlankAlias {
                        card: id,
                        title: "native title".to_owned(),
                    },
                }),
                "{alias:?}: a blank alias would hide the native title behind nothing and write \
                 an empty title into the program's own store"
            );
        }
    }

    #[test]
    fn rename_refuses_a_card_absent_from_this_tick() {
        let id = claude("s-gone");
        let intent = Intent::Rename {
            card: id.clone(),
            alias: "my alias".to_owned(),
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[&id], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: id },
            })
        );
    }

    // ---- SetFold on a Lineage (Rule F) ------------------------------------------------------

    /// A head Card with `count` ancestors folded behind it.
    fn head_card(id: &CardId, folded: &[&CardId]) -> Card {
        Card {
            lineage: crate::domain::CardLineage {
                superseded: false,
                folded: folded.iter().map(|id| (*id).clone()).collect(),
            },
            ..card(id, CardState::Idle, None, PROJ)
        }
    }

    #[test]
    fn opening_a_lineage_fold_records_the_choice() {
        let head = claude("s-head");
        let ancestor = claude("s-ancestor");
        let before = tracking(&[&head, &ancestor], &[], &[]);

        let planned = plan(
            Intent::SetFold {
                fold: Fold::Lineage(head.clone()),
                folded: false,
            },
            &derived(vec![head_card(&head, &[&ancestor])]),
            &before,
            &no_folder_facts(),
        );

        let mut after = before.clone();
        after.lineage_expanded.insert(head);
        assert_eq!(commands(&planned), [Command::SaveTracking(after)]);
    }

    #[test]
    fn closing_a_lineage_fold_removes_the_entry_rather_than_leaving_a_dead_one() {
        let head = claude("s-head");
        let ancestor = claude("s-ancestor");
        let mut before = tracking(&[&head, &ancestor], &[], &[]);
        before.lineage_expanded.insert(head.clone());

        let planned = plan(
            Intent::SetFold {
                fold: Fold::Lineage(head.clone()),
                folded: true,
            },
            &derived(vec![head_card(&head, &[&ancestor])]),
            &before,
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [Command::SaveTracking(tracking(
                &[&head, &ancestor],
                &[],
                &[]
            ))]
        );
    }

    #[test]
    fn a_card_with_nothing_folded_behind_it_is_refused_rather_than_recorded() {
        // A fold entry for a Card with no fold would outlive the reason it was made — and the
        // badge that would have explained it is not on screen either.
        let lonely = claude("s-lonely");
        let intent = Intent::SetFold {
            fold: Fold::Lineage(lonely.clone()),
            folded: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![card(&lonely, CardState::Idle, None, PROJ)]),
            &tracking(&[&lonely], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::NothingFolded {
                    card: lonely,
                    title: "native title".to_owned(),
                },
            })
        );
    }

    #[test]
    fn asking_for_the_fold_state_it_is_already_in_is_refused_never_silently_written() {
        // The never-a-silent-no-op ruling Rule F gives every fold: a `SaveTracking` that
        // rewrites the file byte-for-byte would be reported as an action that did something.
        let head = claude("s-head");
        let ancestor = claude("s-ancestor");
        let intent = Intent::SetFold {
            fold: Fold::Lineage(head.clone()),
            folded: true,
        };

        let planned = plan(
            intent.clone(),
            &derived(vec![head_card(&head, &[&ancestor])]),
            &tracking(&[&head, &ancestor], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::FoldUnchanged {
                    fold: Fold::Lineage(head),
                    folded: true,
                },
            })
        );
    }

    #[test]
    fn a_lineage_fold_for_a_card_absent_from_this_tick_is_refused() {
        let gone = claude("s-gone");
        let intent = Intent::SetFold {
            fold: Fold::Lineage(gone.clone()),
            folded: false,
        };

        let planned = plan(
            intent.clone(),
            &derived(Vec::new()),
            &tracking(&[&gone], &[], &[]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCard { card: gone },
            })
        );
    }

    // ---- SetFold on a Crypt (Rule F) --------------------------------------------------------

    #[test]
    fn collapsing_a_known_group_records_the_choice() {
        let a = claude("s-a");
        let before = ordered_tracking(&[&a], &[PROJ], &[], &[(PROJ, &[&a])]);

        let planned = plan(
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
            &derived_with_crypts(&[(PROJ, &[&a])]),
            &before,
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [Command::SaveTracking(ordered_tracking(
                &[&a],
                &[PROJ],
                &[PROJ],
                &[(PROJ, &[&a])]
            ))],
            "collapse is a persisted user choice, so one SaveTracking is the whole action"
        );
    }

    #[test]
    fn expanding_a_collapsed_group_records_the_choice() {
        let a = claude("s-a");
        let before = ordered_tracking(&[&a], &[PROJ], &[PROJ], &[(PROJ, &[&a])]);

        let planned = plan(
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: false,
            },
            &derived_with_crypts(&[(PROJ, &[&a])]),
            &before,
            &no_folder_facts(),
        );

        assert_eq!(
            commands(&planned),
            [Command::SaveTracking(ordered_tracking(
                &[&a],
                &[PROJ],
                &[],
                &[(PROJ, &[&a])]
            ))]
        );
    }

    #[test]
    fn setting_a_group_to_the_collapse_state_it_already_has_is_refused() {
        // Rule F's idempotent case, decided by the same never-a-silent-no-op rule as Rule K:
        // an empty Do — or a SaveTracking that rewrites the file unchanged — would be reported
        // as an action that did something.
        for (already, asked) in [(vec![PROJ], true), (Vec::new(), false)] {
            let a = claude("s-a");
            let before = ordered_tracking(&[&a], &[PROJ], &already, &[(PROJ, &[&a])]);
            let intent = Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: asked,
            };

            let planned = plan(
                intent.clone(),
                &derived_with_crypts(&[(PROJ, &[&a])]),
                &before,
                &no_folder_facts(),
            );

            assert_eq!(
                planned,
                Planned::Refuse(Refusal {
                    refused: intent,
                    reason: RefusalReason::FoldUnchanged {
                        fold: Fold::Crypt(group_id(PROJ)),
                        folded: asked,
                    },
                }),
                "asking for collapsed={asked} when it already is must be visible, not silent"
            );
        }
    }

    #[test]
    fn set_group_collapsed_refuses_a_group_the_tracking_does_not_know() {
        let a = claude("s-a");
        let intent = Intent::SetFold {
            fold: Fold::Crypt(group_id(OTHER_PROJ)),
            folded: true,
        };

        let planned = plan(
            intent.clone(),
            &derived_with_crypts(&[(PROJ, &[&a])]),
            &ordered_tracking(&[&a], &[PROJ], &[], &[(PROJ, &[&a])]),
            &no_folder_facts(),
        );

        assert_eq!(
            planned,
            Planned::Refuse(Refusal {
                refused: intent,
                reason: RefusalReason::UnknownCrypt {
                    crypt: group_id(OTHER_PROJ),
                },
            }),
            "reconcile appends every rendered Group to the order, so an id that is not there \
             came from a stale frame — plan does not add it on the way past"
        );
    }

    #[test]
    fn set_group_collapsed_changes_nothing_but_the_collapsed_set() {
        let a = claude("s-a");
        let before = ordered_tracking(&[&a], &[PROJ, OTHER_PROJ], &[OTHER_PROJ], &[(PROJ, &[&a])]);

        let planned = plan(
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
            &derived_with_crypts(&[(PROJ, &[&a])]),
            &before,
            &no_folder_facts(),
        );

        let after = saved(&planned);
        assert_eq!(after.tracked(), before.tracked());
        assert_eq!(after.buried(), before.buried());
        assert_eq!(after.aliases(), before.aliases());
        assert_eq!(after.group_order(), before.group_order());
        assert_eq!(after.card_order(), before.card_order());
        assert_eq!(
            after.collapsed(),
            &BTreeSet::from([group_id(PROJ), group_id(OTHER_PROJ)]),
            "the asked-for Group joins the collapsed set; another Group's collapse is untouched"
        );
    }

    // ---- Purity, and the shape of the answers -----------------------------------------------

    #[test]
    fn plan_never_mutates_the_tracking_state_it_was_handed() {
        let live = claude("s-live");
        let buried = opencode("s-buried");
        let this_tick = derived(vec![card(
            &live,
            CardState::Busy,
            Some(pane(LIVE_PANE)),
            PROJ,
        )]);
        let before = tracking(&[&live], &[&buried], &[(&live, "alias")]);

        for intent in [
            Intent::Bury { card: live.clone() },
            Intent::Raise {
                session: buried.clone(),
            },
            Intent::Rename {
                card: live.clone(),
                alias: "renamed".to_owned(),
            },
            Intent::Jump { card: live.clone() },
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
        ] {
            let _planned = plan(intent, &this_tick, &before, &no_folder_facts());
            assert_eq!(
                before,
                tracking(&[&live], &[&buried], &[(&live, "alias")]),
                "the argument is borrowed; every change comes back inside SaveTracking"
            );
        }
    }

    #[test]
    fn a_planned_do_is_never_empty() {
        // An empty Do would be an action reported as successful that changed nothing. Since L3
        // reshaped `Planned::Do` from
        // `Do(Vec<Command>)` to `Do(Command, Vec<Command>)`, this is no longer a fact any `Do`
        // value *could* violate — `Planned::Do()` with no first `Command` does not parse, let
        // alone compile — so the assertion below can never fail. It is kept, unweakened, as the
        // shape test the review's remedy calls for: a future edit that regresses `Do` back to a
        // bare `Vec<Command>` would make this loop meaningful again rather than deleting the
        // coverage outright.
        let id = claude("s-live");
        let this_tick = derived(vec![card(
            &id,
            CardState::Idle,
            Some(pane(LIVE_PANE)),
            PROJ,
        )]);
        let state = tracking(&[&id], &[], &[]);

        for intent in [
            Intent::Jump { card: id.clone() },
            Intent::Bury { card: id.clone() },
            Intent::Rename {
                card: id.clone(),
                alias: "alias".to_owned(),
            },
            Intent::Summon {
                harness: HarnessKind::ClaudeCode,
                folder: PathBuf::from(PROJ),
                placement: PLACE,
            },
            Intent::SetFold {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
        ] {
            // `if let`, not a bare match: this loop's whole claim is about the *shape* of a `Do`
            // when `plan` produces one, same as before L3, and never about which intents must
            // produce one.
            if let Planned::Do(first, rest) =
                plan(intent.clone(), &this_tick, &state, &folder_present())
            {
                let commands: Vec<Command> = std::iter::once(first).chain(rest).collect();
                assert!(!commands.is_empty(), "{intent:?} planned an empty Do");
            }
        }
    }

    #[test]
    fn refusals_carry_the_facts_they_rest_on_into_their_rendering() {
        // The reason is data first; the rendering must not lose what the data says (an honest
        // display names the state found, not just "refused").
        let id = claude("s-live");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };
        let planned = plan(
            intent,
            &derived(vec![card(&id, CardState::Waiting, None, PROJ)]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        let refusal = refusal(&planned);
        assert_eq!(
            refusal.reason,
            RefusalReason::NotDead {
                card: id,
                state: CardState::Waiting,
                title: "native title".to_owned(),
            }
        );
        let rendered = refusal.reason.to_string();
        assert!(
            rendered.contains("Waiting") && rendered.contains("native title"),
            "the rendering must name the state found and the Session — by its title, since \
             this Card has one: {rendered}"
        );
    }

    #[test]
    fn a_refusal_names_the_session_by_short_id_when_the_card_has_no_title() {
        // The other half of `refusals_carry_the_facts_they_rest_on_into_their_rendering`: a
        // Card with no title (native or alias) falls back to the shortened session id, never
        // the raw one — `session_reference`'s own rule, exercised end to end through `plan`.
        let id = claude("s-live");
        let intent = Intent::Resurrect {
            card: id.clone(),
            placement: PLACE,
            confirmed: false,
        };
        let untitled = Card {
            title: String::new(),
            ..card(&id, CardState::Waiting, None, PROJ)
        };
        let planned = plan(
            intent,
            &derived(vec![untitled]),
            &tracking(&[&id], &[], &[]),
            &folder_present(),
        );

        let rendered = refusal(&planned).reason.to_string();
        assert!(
            rendered.contains("session s-live"),
            "no title: the short id fallback names the Session: {rendered}"
        );
    }

    /// One value of every [`RefusalReason`] variant, so a rendering check covers the whole enum
    /// rather than whichever variants were current when it was written.
    fn every_refusal_reason(card: &CardId) -> Vec<RefusalReason> {
        vec![
            RefusalReason::UnknownCard { card: card.clone() },
            RefusalReason::NotDead {
                card: card.clone(),
                state: CardState::Busy,
                title: String::new(),
            },
            RefusalReason::CardIsDead {
                card: card.clone(),
                title: String::new(),
            },
            RefusalReason::PaneNotVerified {
                card: card.clone(),
                state: CardState::Unknown,
                title: String::new(),
            },
            RefusalReason::JumpIntoShadowrealm {
                card: card.clone(),
                title: String::new(),
            },
            RefusalReason::Detached {
                card: card.clone(),
                state: CardState::Unknown,
                title: String::new(),
            },
            RefusalReason::NothingToCall {
                card: card.clone(),
                title: String::new(),
            },
            RefusalReason::CallPaneNotVerified {
                card: card.clone(),
                state: CardState::Busy,
                title: String::new(),
            },
            RefusalReason::NothingToSlay {
                card: card.clone(),
                title: String::new(),
            },
            RefusalReason::NoAttributableProcess {
                card: card.clone(),
                state: CardState::Unknown,
                title: String::new(),
            },
            RefusalReason::FolderUnavailable {
                folder: PathBuf::from(PROJ),
            },
            RefusalReason::ResurrectionFolderGone {
                card: card.clone(),
                folder: PathBuf::from(WORKTREE),
                title: String::new(),
            },
            RefusalReason::AlreadyRaised { card: card.clone() },
            RefusalReason::BlankAlias {
                card: card.clone(),
                title: String::new(),
            },
            RefusalReason::UnknownCrypt {
                crypt: group_id(PROJ),
            },
            RefusalReason::FoldUnchanged {
                fold: Fold::Crypt(group_id(PROJ)),
                folded: true,
            },
            RefusalReason::FoldUnchanged {
                fold: Fold::Chamber(crate::domain::ChamberId::new(PathBuf::from(WORKTREE))),
                folded: true,
            },
            RefusalReason::FoldUnchanged {
                fold: Fold::Lineage(card.clone()),
                folded: true,
            },
            RefusalReason::FoldUnsavable {
                chamber: crate::domain::ChamberId::new(PathBuf::from(WORKTREE)),
            },
            RefusalReason::NotRaised {
                card: card.clone(),
                buried: true,
                title: String::new(),
            },
        ]
    }

    #[test]
    fn every_rendering_uses_the_vocabulary_and_none_of_the_words_context_avoids() {
        // CONTEXT.md's "Avoid" lists apply to what the user reads, not only to identifiers: no
        // rendering may call Jump "focus", Bury "delete", Summon "launch", and so on. Checked
        // word-wise, so a legitimate longer word can never trip it.
        //
        // Deliberately not on the list: "folder" (the domain word for a real directory —
        // Card::folder — banned only as a synonym for *Crypt*) and "resume"/"resumed" in the
        // NotDead rendering's "resurrected/resurrecting" sense, which is absent by construction.
        //
        // "slay" left this list in 2026-08 (ADR-0005) and was replaced by a sharper check
        // below: it is now an action of its own, so the blanket ban would forbid Slay naming
        // itself. What the ban was really protecting — "never call Bury *slay*" — is asserted
        // directly instead, in `bury_and_slay_never_borrow_each_others_names`.
        const AVOIDED: [&str; 40] = [
            "kill",
            "terminate",
            "tool",
            "assistant",
            "conversation",
            "chat",
            "instance",
            "entry",
            "item",
            "tile",
            "graveyard",
            "history",
            "archive",
            "section",
            "plugin",
            "stale",
            "degraded",
            "spawn",
            "launch",
            "start",
            "revive",
            "restart",
            "resume",
            "delete",
            "dismiss",
            "remove",
            "goto",
            "focus",
            "activate",
            "retitle",
            "relabel",
            // Call's Avoid list (CONTEXT.md): fetch, grab, attach. ("summon" is also on that
            // list, but only as a verb for Call — Summon is a legitimate action name of its own
            // used throughout this module's rendering, so it is not blanket-banned here.)
            "fetch",
            "grab",
            "attach",
            // Slay's Avoid list (CONTEXT.md), alongside "kill"/"terminate" above.
            "stop",
            // Slay's Avoid list also names Banish, which is a different action (CONTEXT.md).
            "banish",
            // Shadowrealm's Avoid list (CONTEXT.md). "crypt" left this list 2026-08-12: it is
            // now the Crypt facility's own name, and CONTEXT.md says the two are never
            // confusable — a Crypt is a place on screen, the Shadowrealm is a place panes go.
            "limbo",
            "parking",
            "hidden",
            // Banish's own Avoid list: a pane is *sent* somewhere, never put away.
            "stash",
        ];

        let card = claude("s-a");
        let refusals = every_refusal_reason(&card);

        // Both forms of every refusal: the QA finding this test was strengthened for (2026-08-10)
        // was a bug the *compact* form carried that the full form did not (`RefusalReason::
        // Detached`'s compact rendering said "untrack it"; nothing here ever asked `.compact()`
        // its own question before).
        let mut rendered: Vec<String> = refusals
            .iter()
            .flat_map(|reason| [reason.to_string(), reason.compact()])
            .collect();
        // `ConfirmationReason::ArchiveWorktree` and `RefusalReason::{NothingToUndo,
        // ArchiveRefused}` are deliberately NOT added to this sweep (`ADR-0020`'s honest
        // negatives): D7 mandates the dialog's exact text, "Delete the worktree ...", and
        // CONTEXT.md's Avoid lists ban both "delete" and "archive" globally, not scoped to any
        // one action. Widening this test to cover them would need a named exemption, which is a
        // human ruling this run's extent does not license — recorded as a parked dispute rather
        // than silently resolved either way.
        rendered.push(
            ConfirmationReason::SlayLive {
                card: card.clone(),
                state: CardState::Busy,
                process: agent(&card, AGENT_PID),
                title: String::new(),
            }
            .to_string(),
        );

        for text in &rendered {
            let words: Vec<String> = text
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect();
            for avoided in AVOIDED {
                assert!(
                    !words.iter().any(|word| word == avoided),
                    "{text:?} uses the avoided word {avoided:?}"
                );
            }
            // "track" alone, as a SUBSTRING of any word rather than whole-word equality
            // (Raise's own Avoid list, CONTEXT.md): a whole-word check, matching only the bare
            // word "track", cannot see "untracks", "untracked", or "tracking" — exactly the
            // shape of the QA finding this line exists to close (three renderings said
            // "untrack(s)" and slipped past the word-wise check above unnoticed). Scoped to
            // this crate's own rendered refusal/confirmation prose, where CONTEXT.md's Raise
            // promise binds — not a blanket rule over the whole codebase: `agentlemancer::doctor`'s
            // state.json-record notices ("tracking not saved", "tracking not reloaded",
            // "tracking not read") are the ADR's own explicit record-naming exception
            // (`TrackingState`, `tracked()`, state.json's own `tracked` key), live in a
            // different crate, and are asserted nowhere near this test.
            assert!(
                !words.iter().any(|word| word.contains("track")),
                "{text:?} uses a word containing \"track\" — CONTEXT.md's Raise promise \
                 retires the morpheme from this crate's rendered prose, \"un-\"/\"-ing\" \
                 included"
            );
        }
    }

    #[test]
    fn the_refusals_that_name_an_action_name_it_by_its_own_word() {
        // The user reads the action's name, never a paraphrase: "cannot Jump to …", not
        // "cannot focus …" (CONTEXT.md "Actions").
        let card = claude("s-a");
        let cases = [
            (
                RefusalReason::CardIsDead {
                    card: card.clone(),
                    title: String::new(),
                },
                "Jump",
            ),
            (
                RefusalReason::NothingToCall {
                    card: card.clone(),
                    title: String::new(),
                },
                "Call",
            ),
            (
                RefusalReason::CallPaneNotVerified {
                    card: card.clone(),
                    state: CardState::Busy,
                    title: String::new(),
                },
                "Call",
            ),
            (
                RefusalReason::NothingToSlay {
                    card: card.clone(),
                    title: String::new(),
                },
                "Slay",
            ),
            (
                RefusalReason::NoAttributableProcess {
                    card: card.clone(),
                    state: CardState::Busy,
                    title: String::new(),
                },
                "Slay",
            ),
            (
                RefusalReason::PaneNotVerified {
                    card: card.clone(),
                    state: CardState::Busy,
                    title: String::new(),
                },
                "Jump",
            ),
            (
                RefusalReason::NotDead {
                    card: card.clone(),
                    state: CardState::Busy,
                    title: String::new(),
                },
                "Resurrect",
            ),
            (
                RefusalReason::ResurrectionFolderGone {
                    card: card.clone(),
                    folder: PathBuf::from(WORKTREE),
                    title: String::new(),
                },
                "Resurrect",
            ),
            (
                RefusalReason::FolderUnavailable {
                    folder: PathBuf::from(PROJ),
                },
                "Summon",
            ),
            (RefusalReason::AlreadyRaised { card: card.clone() }, "Raise"),
            (
                RefusalReason::BlankAlias {
                    card: card.clone(),
                    title: String::new(),
                },
                "Rename",
            ),
            (
                RefusalReason::NotRaised {
                    card: card.clone(),
                    buried: true,
                    title: String::new(),
                },
                "Bury",
            ),
        ];

        for (reason, action) in cases {
            let rendered = reason.to_string();
            assert!(
                rendered.contains(action),
                "{reason:?} must name {action}, got {rendered}"
            );
        }
    }

    #[test]
    fn the_confirmations_that_name_an_action_name_it_by_its_own_word() {
        // Split from the refusals above only to stay under one screen: same claim
        // (CONTEXT.md "Actions"), for the `ConfirmationReason` variants that still ask about a
        // CONTEXT.md action. `ArchiveWorktree` is deliberately not one of them (`ADR-0020`,
        // A12): its only domain noun is *worktree*, already the Chamber entry's `_Plain_` word,
        // and D7's dialog is checked verbatim elsewhere
        // (`the_archive_confirmation_is_byte_identical_in_both_vocabularies`).
        let card = claude("s-a");
        assert!(
            ConfirmationReason::SlayLive {
                card: card.clone(),
                state: CardState::Busy,
                process: agent(&card, AGENT_PID),
                title: String::new(),
            }
            .to_string()
            .contains("Slay"),
            "the confirmation asks the question by the action's own name"
        );
        assert!(
            ConfirmationReason::ResurrectSuperseded {
                card: card.clone(),
                title: String::new(),
            }
            .to_string()
            .contains("Resurrect"),
            "the confirmation asks the question by the action's own name"
        );
    }

    #[test]
    fn the_group_and_order_refusals_render_the_facts_they_carry() {
        let cases = [
            (
                RefusalReason::UnknownCrypt {
                    crypt: group_id(OTHER_PROJ),
                },
                OTHER_PROJ,
            ),
            (
                RefusalReason::FoldUnchanged {
                    fold: Fold::Crypt(group_id(PROJ)),
                    folded: true,
                },
                "collapsed",
            ),
            (
                RefusalReason::FoldUnchanged {
                    fold: Fold::Crypt(group_id(PROJ)),
                    folded: false,
                },
                "expanded",
            ),
            (
                RefusalReason::FoldUnchanged {
                    fold: Fold::Chamber(crate::domain::ChamberId::new(PathBuf::from(WORKTREE))),
                    folded: true,
                },
                "is already folded",
            ),
            (
                RefusalReason::FoldUnchanged {
                    fold: Fold::Lineage(claude("s-head")),
                    folded: false,
                },
                "lineage is already showing",
            ),
            (
                RefusalReason::FoldUnsavable {
                    chamber: crate::domain::ChamberId::new(PathBuf::from(WORKTREE)),
                },
                "not UTF-8",
            ),
        ];

        for (reason, expected) in cases {
            let rendered = reason.to_string();
            assert!(
                rendered.contains(expected),
                "{reason:?} must render {expected:?}, got {rendered}"
            );
        }
    }

    #[test]
    fn a_resumed_spawn_names_the_card_it_resumes_and_a_fresh_one_names_none() {
        let fresh = SpawnRequest {
            gone_folder: None,
            harness: HarnessKind::ClaudeCode,
            cwd: PathBuf::from(PROJ),
            kind: SpawnKind::Fresh,
            placement: PLACE,
        };
        let resumed = SpawnRequest {
            gone_folder: None,
            harness: HarnessKind::Opencode,
            cwd: PathBuf::from(PROJ),
            kind: SpawnKind::Resume {
                session: SessionId::new("s-dead".to_owned()),
            },
            placement: PLACE,
        };

        assert_eq!(
            fresh.resumed_card(),
            None,
            "a fresh Session has no id until its program mints one"
        );
        assert_eq!(
            resumed.resumed_card(),
            Some(opencode("s-dead")),
            "the pairing happens in one place, so a spawn cannot be attributed to another \
             program's Card"
        );
    }
}

/// Wave B (`ADR-0015`): the lexicon routing pin for `RefusalReason` and `ConfirmationReason`.
///
/// A separate module rather than an addition to `mod tests` above, so this wave's fixtures never
/// have to agree with that module's much larger scaffold (`Card`, `Derived`, `plan` itself) —
/// every `RefusalReason`/`ConfirmationReason` variant is built directly, by hand, from nothing
/// more than a `CardId` and a `CryptId`.
#[cfg(test)]
mod lexicon_routing {
    use super::{ArchiveRefusal, ArchiveSafetyRefusal, ConfirmationReason, RefusalReason};
    use crate::domain::{
        AttributedProcess, CardId, CardState, CryptId, HarnessKind, PaneId, SessionId,
    };
    use crate::lexicon::Words;
    use crate::ports::Pid;
    use std::path::PathBuf;

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    fn crypt() -> CryptId {
        CryptId::new(PathBuf::from("/w/proj"))
    }

    /// Non-empty on purpose: every `RefusalReason`/`ConfirmationReason` variant renders through
    /// `session_reference`, and a non-empty title is the common case this test exercises.
    fn title() -> String {
        "a title".to_owned()
    }

    /// Every `RefusalReason` variant, once each — the exhaustive `match` just below (no `_` arm)
    /// is what keeps this list honest: a variant added later fails to compile here rather than
    /// being silently skipped, the same discipline `refusal_kind` (`crate::run`) already holds
    /// itself to.
    fn all_refusal_reasons() -> Vec<RefusalReason> {
        let mut reasons = refusal_reasons_named_by_state();
        reasons.extend(refusal_reasons_named_by_crypt_or_fold());
        reasons
    }

    /// The half of [`all_refusal_reasons`] whose variants carry a `CardState` or a pane fact —
    /// split out purely to keep [`all_refusal_reasons`] itself under `clippy::too_many_lines`,
    /// never because these twelve belong to a different category than the other twelve.
    fn refusal_reasons_named_by_state() -> Vec<RefusalReason> {
        let card = card();
        vec![
            RefusalReason::UnknownCard { card: card.clone() },
            RefusalReason::NotDead {
                card: card.clone(),
                state: CardState::Busy,
                title: title(),
            },
            RefusalReason::CardIsDead {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::PaneNotVerified {
                card: card.clone(),
                state: CardState::Waiting,
                title: title(),
            },
            RefusalReason::JumpIntoShadowrealm {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::Detached {
                card: card.clone(),
                state: CardState::Idle,
                title: title(),
            },
            RefusalReason::JustSpawned {
                card: card.clone(),
                millis: 3_000,
                title: title(),
            },
            RefusalReason::CallJustSpawned {
                card: card.clone(),
                millis: 3_000,
                title: title(),
            },
            RefusalReason::Contested {
                card: card.clone(),
                panes: vec![PaneId::new(8), PaneId::new(9)],
                title: title(),
            },
            RefusalReason::NothingToCall {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::CallPaneNotVerified {
                card: card.clone(),
                state: CardState::Busy,
                title: title(),
            },
            RefusalReason::NothingToSlay {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::NoAttributableProcess {
                card: card.clone(),
                state: CardState::Waiting,
                title: title(),
            },
        ]
    }

    /// The other half of [`all_refusal_reasons`] — folders, Crypts, and folds — see
    /// [`refusal_reasons_named_by_state`]'s own doc for why this is split at all.
    #[expect(
        clippy::too_many_lines,
        reason = "one literal list, one entry per variant"
    )]
    fn refusal_reasons_named_by_crypt_or_fold() -> Vec<RefusalReason> {
        let card = card();
        let crypt = crypt();
        vec![
            RefusalReason::FolderUnavailable {
                folder: PathBuf::from("/w/gone"),
            },
            RefusalReason::ResurrectionFolderGone {
                card: card.clone(),
                folder: PathBuf::from("/w/gone"),
                title: title(),
            },
            RefusalReason::AlreadyRaised { card: card.clone() },
            RefusalReason::BlankAlias {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::UnknownCrypt {
                crypt: crypt.clone(),
            },
            RefusalReason::NothingFolded {
                card: card.clone(),
                title: title(),
            },
            RefusalReason::FoldUnchanged {
                fold: crate::domain::Fold::Crypt(crypt.clone()),
                folded: true,
            },
            RefusalReason::FoldUnchanged {
                fold: crate::domain::Fold::Chamber(crate::domain::ChamberId::new(PathBuf::from(
                    "/w/repo-fix",
                ))),
                folded: false,
            },
            RefusalReason::FoldUnchanged {
                fold: crate::domain::Fold::Lineage(card.clone()),
                folded: true,
            },
            RefusalReason::FoldUnsavable {
                chamber: crate::domain::ChamberId::new(PathBuf::from("/w/repo-fix")),
            },
            RefusalReason::NotRaised {
                card: card.clone(),
                buried: false,
                title: title(),
            },
            RefusalReason::TargetUnobserved {
                card: card.clone(),
                pane: PaneId::new(9),
                title: title(),
            },
            RefusalReason::NothingToUndo,
            RefusalReason::ArchiveRefused(ArchiveRefusal::ChamberRepopulated),
            RefusalReason::ArchiveRefused(ArchiveRefusal::FolderGone),
            RefusalReason::ArchiveRefused(ArchiveRefusal::NoLongerLinkedWorktree),
            RefusalReason::ArchiveRefused(ArchiveRefusal::Unsafe(
                ArchiveSafetyRefusal::UnreferencedCommits { count: 3 },
            )),
            RefusalReason::ArchiveRefused(ArchiveRefusal::Unsafe(
                ArchiveSafetyRefusal::ProbeInconclusive,
            )),
            RefusalReason::AlreadyAdded {
                crypt: CryptId::new(PathBuf::from("/home/u/notes")),
            },
            RefusalReason::AlreadyHidden {
                crypt: CryptId::new(PathBuf::from("/home/u/old")),
            },
            RefusalReason::NotHidden {
                crypt: CryptId::new(PathBuf::from("/home/u/old")),
            },
            RefusalReason::CannotHideNoFolder,
            RefusalReason::UnknownChamber {
                chamber: crate::domain::ChamberId::new(PathBuf::from("/w/repo-fix")),
            },
            RefusalReason::PlaceGone {
                chamber: crate::domain::ChamberId::new(PathBuf::from("/w/repo-fix")),
                pane: PaneId::new(7),
            },
            RefusalReason::PlaceParked {
                chamber: crate::domain::ChamberId::new(PathBuf::from("/w/repo-fix")),
                pane: PaneId::new(7),
            },
            RefusalReason::ChamberFolderUnavailable {
                chamber: crate::domain::ChamberId::new(PathBuf::from("/w/repo-fix")),
                folder: crate::git_facts::GitAnswer::NotAsked,
            },
            RefusalReason::NotInsideWezterm,
            RefusalReason::OwnPaneUnobserved {
                pane: PaneId::new(7),
            },
            RefusalReason::OwnPaneStale { age_millis: 2_500 },
            RefusalReason::RemovalRefused(crate::worktree_remove::RemovalRefusal::LivingAgent {
                card: card.clone(),
                title: title(),
                state: CardState::Busy,
            }),
            RefusalReason::RemovalRefused(crate::worktree_remove::RemovalRefusal::LivingUncarded {
                card: card.clone(),
                title: title(),
                standing: Some(crate::domain::Standing::Buried),
                reading: crate::domain::UncardedReading::Alive,
            }),
        ]
    }

    /// Exhaustive, no `_` arm: forces a compile error the moment a `RefusalReason` variant is
    /// added without a matching entry in [`all_refusal_reasons`] above.
    fn assert_every_variant_is_listed(reason: &RefusalReason) {
        match reason {
            RefusalReason::UnknownCard { .. }
            | RefusalReason::NotDead { .. }
            | RefusalReason::CardIsDead { .. }
            | RefusalReason::PaneNotVerified { .. }
            | RefusalReason::JumpIntoShadowrealm { .. }
            | RefusalReason::Detached { .. }
            | RefusalReason::JustSpawned { .. }
            | RefusalReason::CallJustSpawned { .. }
            | RefusalReason::Contested { .. }
            | RefusalReason::NothingToCall { .. }
            | RefusalReason::CallPaneNotVerified { .. }
            | RefusalReason::NothingToSlay { .. }
            | RefusalReason::NoAttributableProcess { .. }
            | RefusalReason::FolderUnavailable { .. }
            | RefusalReason::ResurrectionFolderGone { .. }
            | RefusalReason::AlreadyRaised { .. }
            | RefusalReason::BlankAlias { .. }
            | RefusalReason::UnknownCrypt { .. }
            | RefusalReason::NothingFolded { .. }
            | RefusalReason::FoldUnchanged { .. }
            | RefusalReason::FoldUnsavable { .. }
            | RefusalReason::NotRaised { .. }
            | RefusalReason::TargetUnobserved { .. }
            | RefusalReason::NothingToUndo
            | RefusalReason::ArchiveRefused(_)
            | RefusalReason::AlreadyAdded { .. }
            | RefusalReason::AlreadyHidden { .. }
            | RefusalReason::NotHidden { .. }
            | RefusalReason::CannotHideNoFolder
            | RefusalReason::UnknownChamber { .. }
            | RefusalReason::PlaceGone { .. }
            | RefusalReason::PlaceParked { .. }
            | RefusalReason::ChamberFolderUnavailable { .. }
            | RefusalReason::NotInsideWezterm
            | RefusalReason::OwnPaneUnobserved { .. }
            | RefusalReason::OwnPaneStale { .. }
            | RefusalReason::SweepNothingChecked
            | RefusalReason::RemovalRefused(_) => {}
        }
    }

    #[test]
    fn full_in_and_compact_in_necromancer_equal_display_and_compact_for_every_variant() {
        // `Words::Necromancer` is the strongest kind of default: choosing it must render
        // byte-identically to what `Display`/`compact` already wrote (`ADR-0015`).
        for reason in all_refusal_reasons() {
            assert_every_variant_is_listed(&reason);
            assert_eq!(
                reason.full_in(Words::Necromancer),
                reason.to_string(),
                "{reason:?}"
            );
            assert_eq!(
                reason.compact_in(Words::Necromancer),
                reason.compact(),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn full_in_plain_differs_from_full_in_necromancer_for_every_variant() {
        // Every variant's full sentence names at least one word the plain column spells
        // differently (`Card`/row, `Jump`/go to, `Bury`/Hide, the Wave A residue's own
        // `Group`/folder, …) — asserted per variant, explicitly, rather than as one blanket
        // "some differ somewhere" claim, so a future edit that quietly stops translating one
        // variant fails exactly on that variant.
        for reason in all_refusal_reasons() {
            assert_ne!(
                reason.full_in(Words::Plain),
                reason.full_in(Words::Necromancer),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn card_is_dead_reads_go_to_never_go_to_to() {
        // The exact failure mode `ADR-0015` names: a naive word-substitution turning "Jump" into
        // "go to" inside a template that already ends "…to jump to" produces "…to go to to".
        // This variant is where that bug would show first.
        let reason = RefusalReason::CardIsDead {
            card: card(),
            title: title(),
        };
        assert_eq!(
            reason.full_in(Words::Plain),
            "cannot go to \"a title\": it is Dead, with no live pane to go to; press backspace \
             to resume it here instead",
        );
        assert!(!reason.full_in(Words::Plain).contains("to go to to"));
    }

    #[test]
    fn not_dead_plain_sentence_is_exact() {
        let reason = RefusalReason::NotDead {
            card: card(),
            state: CardState::Busy,
            title: title(),
        };
        assert_eq!(
            reason.full_in(Words::Plain),
            "cannot Resume \"a title\": it is Busy, not Dead — only a Dead row is resumed, and \
             resuming a live agent would duplicate it",
        );
    }

    #[test]
    fn nothing_to_call_plain_sentence_is_exact() {
        let reason = RefusalReason::NothingToCall {
            card: card(),
            title: title(),
        };
        assert_eq!(
            reason.full_in(Words::Plain),
            "cannot Bring \"a title\" here: it is Dead, so there is no live pane to bring here; \
             Resume it instead — that brings it here",
        );
    }

    #[test]
    fn detached_plain_sentence_is_exact() {
        let reason = RefusalReason::Detached {
            card: card(),
            state: CardState::Idle,
            title: title(),
        };
        assert_eq!(
            reason.full_in(Words::Plain),
            "cannot go to \"a title\": it is Idle with no terminal of its own — a detached or \
             background run, so there is no pane anywhere to jump to or bring here, now or \
             later. Hide it if you no longer want it in the list",
        );
    }

    #[test]
    fn contested_plain_sentence_is_exact() {
        let reason = RefusalReason::Contested {
            card: card(),
            panes: vec![PaneId::new(8), PaneId::new(9)],
            title: title(),
        };
        assert_eq!(
            reason.full_in(Words::Plain),
            "will not act on \"a title\": 2 processes are running this one session right now, \
             in pane 8 and pane 9 — agentlemancer will not choose between them, and ending the wrong \
             one loses that agent's work. Go to one of those panes and quit that agent \
             yourself; the row is whole again as soon as one is left",
        );
    }

    #[test]
    fn not_raised_plain_sentence_is_exact() {
        let not_shown = RefusalReason::NotRaised {
            card: card(),
            buried: false,
            title: title(),
        };
        assert_eq!(
            not_shown.full_in(Words::Plain),
            "cannot Hide \"a title\": it is not shown, so there is nothing to Hide",
        );
        let already_hidden = RefusalReason::NotRaised {
            card: card(),
            buried: true,
            title: title(),
        };
        assert_eq!(
            already_hidden.full_in(Words::Plain),
            "cannot Hide \"a title\": it is already hidden, so there is nothing to Hide",
        );
    }

    fn process() -> AttributedProcess {
        AttributedProcess::for_test(
            Pid::new(4321),
            crate::domain::TickId::new(7),
            card().harness,
        )
    }

    /// Every `ConfirmationReason` variant, exhaustively — the same shape as
    /// [`all_refusal_reasons`], and the same reason: a variant added later must be given an arm
    /// below before this compiles.
    fn all_confirmation_reasons() -> Vec<ConfirmationReason> {
        vec![
            ConfirmationReason::ArchiveWorktree {
                worktree: "fix-1234".to_owned(),
            },
            ConfirmationReason::SlayLive {
                card: card(),
                state: CardState::Waiting,
                process: process(),
                title: title(),
            },
            ConfirmationReason::ResurrectSuperseded {
                card: card(),
                title: title(),
            },
            ConfirmationReason::RemoveWorktree {
                worktree: "fix-1234".to_owned(),
                branch: None,
                open_panes: (0, Vec::new()),
                buried: 1,
            },
            ConfirmationReason::Sweep {
                project: "repo".to_owned(),
                picks: vec![super::SweepPick {
                    folder: PathBuf::from("/w/repo-fix"),
                    choice: crate::worktree_remove::BranchChoice::NoBranch,
                    open_panes: (0, Vec::new()),
                    buried: 1,
                }],
            },
        ]
    }

    fn assert_every_confirmation_variant_is_listed(reason: &ConfirmationReason) {
        match reason {
            ConfirmationReason::ArchiveWorktree { .. }
            | ConfirmationReason::SlayLive { .. }
            | ConfirmationReason::ResurrectSuperseded { .. }
            | ConfirmationReason::Sweep { .. }
            | ConfirmationReason::RemoveWorktree { .. } => {}
        }
    }

    #[test]
    fn confirmation_reason_full_in_necromancer_equals_display_for_every_variant() {
        for reason in all_confirmation_reasons() {
            assert_every_confirmation_variant_is_listed(&reason);
            assert_eq!(
                reason.full_in(Words::Necromancer),
                reason.to_string(),
                "{reason:?}"
            );
        }
    }

    #[test]
    fn confirmation_reason_full_in_plain_differs_from_necromancer_for_every_variant() {
        // The single exemption is `ArchiveWorktree` (`ADR-0020`, D7): the archive dialog is
        // byte-identical in both vocabularies, deliberately — asserted `eq` rather than
        // skipped, so a future drift apart fails here too. `assert_ne!` is preserved for every
        // other `ConfirmationReason`.
        for reason in all_confirmation_reasons() {
            if matches!(reason, ConfirmationReason::ArchiveWorktree { .. }) {
                assert_eq!(
                    reason.full_in(Words::Plain),
                    reason.full_in(Words::Necromancer),
                    "{reason:?}"
                );
                continue;
            }
            assert_ne!(
                reason.full_in(Words::Plain),
                reason.full_in(Words::Necromancer),
                "{reason:?}"
            );
        }
    }
}

/// Rule Sl (`ADR-0044`): a Summon landing with its worktree.
#[cfg(test)]
mod landing_tests {
    use super::*;
    use crate::domain::{
        Chamber, Crypt, CryptKind, InertText, ListingProvenance, ListingState, Place, TabId,
        TickId, TreeKind, WindowId,
    };
    use crate::git_facts::{ChamberFacts, GitAnswer};

    const FIX: &str = "/w/repo-fix";

    fn place(pane: u64, parked: bool) -> Place {
        Place {
            pane: VerifiedPane::for_test(PaneId::new(pane), TickId::new(1)),
            window: WindowId::new(1),
            tab: TabId::new(pane),
            parked,
            tab_title: None,
            cwd: PathBuf::from(FIX),
            card: None,
        }
    }

    fn derived(places: Vec<Place>) -> Derived {
        let row = Chamber {
            id: ChamberId::new(PathBuf::from(FIX)),
            short: "repo-fix".to_owned(),
            title: "repo-fix".to_owned(),
            branch: None,
            main: false,
            tree: TreeKind::Working,
            folder: GitAnswer::NotAsked,
            hidden: false,
            created: GitAnswer::NotAsked,
            head: GitAnswer::NotAsked,
            locked: GitAnswer::NotAsked,
            prunable: GitAnswer::NotAsked,
            listing: ListingProvenance::Resolved,
            location: GitAnswer::NotAsked,
            upstream: GitAnswer::NotAsked,
            facts: ChamberFacts::not_asked(),
            cards: Vec::new(),
            places,
        };
        Derived {
            tick: TickId::new(1),
            crypts: vec![Crypt {
                id: CryptId::new(PathBuf::from("/w/repo")),
                title: "repo".to_owned(),
                kind: CryptKind::Repository {
                    base: GitAnswer::NotAsked,
                    listing: ListingState::NotAsked,
                },
                hidden: false,
                chambers: vec![row],
                cards: Vec::new(),
            }],
            cards: Vec::new(),
            hidden_crypts: Vec::new(),
        }
    }

    fn facts(folder: &str, exists: bool) -> PlanFacts {
        PlanFacts {
            chamber_of: std::collections::BTreeMap::new(),
            target: None,
            folder: PathBuf::from(folder),
            folder_exists: exists,
            repo_root: RepoRoot::NotARepository,
            just_spawned: None,
            own_pane: OwnPaneFact::NotInWezterm,
        }
    }

    fn land(landing: LandingChoice, derived: &Derived, facts: &PlanFacts) -> Planned {
        let title = Some(InertText::from_untrusted("ψ repo-fix"));
        plan(
            Intent::SummonWithChamber {
                harness: HarnessKind::ClaudeCode,
                chamber: ChamberId::new(PathBuf::from(FIX)),
                title,
                landing,
            },
            derived,
            &TrackingState::default(),
            facts,
        )
    }

    fn refusal(planned: Planned) -> RefusalReason {
        match planned {
            Planned::Refuse(refusal) => refusal.reason,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_new_tab_needs_only_the_folder_and_carries_the_title_even_for_a_row_not_drawn_yet() {
        // The worktree `n` just created is drawn by the next gather: no row, still a new tab.
        let nothing_drawn = Derived {
            crypts: Vec::new(),
            ..derived(Vec::new())
        };
        for rows in [derived(Vec::new()), nothing_drawn] {
            let Planned::Do(Command::SpawnLanding(spawn), rest) =
                land(LandingChoice::NewTab, &rows, &facts(FIX, true))
            else {
                panic!("a new tab is planned");
            };
            assert_eq!(rest, Vec::new());
            assert_eq!(spawn.cwd, PathBuf::from(FIX));
            assert_eq!(spawn.harness, HarnessKind::ClaudeCode);
            assert_eq!(
                spawn.at,
                LandingAt::NewTab {
                    title: Some(InertText::from_untrusted("ψ repo-fix"))
                }
            );
        }
    }

    #[test]
    fn a_missing_folder_or_facts_for_another_folder_are_refused_for_either_landing() {
        let rows = derived(vec![place(3, false)]);
        for landing in [LandingChoice::NewTab, LandingChoice::Beside(PaneId::new(3))] {
            for facts in [facts(FIX, false), facts("/w/elsewhere", true)] {
                assert_eq!(
                    refusal(land(landing, &rows, &facts)),
                    RefusalReason::FolderUnavailable {
                        folder: PathBuf::from(FIX)
                    }
                );
            }
        }
    }

    #[test]
    fn a_split_beside_a_place_of_this_tick_is_planned_with_the_verified_pane() {
        let rows = derived(vec![place(3, false), place(4, false)]);
        let planned = land(
            LandingChoice::Beside(PaneId::new(4)),
            &rows,
            &facts(FIX, true),
        );
        assert_eq!(
            planned,
            Planned::Do(
                Command::SpawnLanding(LandingSpawn {
                    harness: HarnessKind::ClaudeCode,
                    cwd: PathBuf::from(FIX),
                    at: LandingAt::Beside(VerifiedPane::for_test(PaneId::new(4), TickId::new(1))),
                }),
                Vec::new()
            )
        );
    }

    #[test]
    fn a_split_beside_a_gone_a_parked_or_an_undrawn_place_is_refused_naming_which() {
        let rows = derived(vec![place(3, false), place(4, true)]);
        let chamber = ChamberId::new(PathBuf::from(FIX));
        assert_eq!(
            refusal(land(
                LandingChoice::Beside(PaneId::new(9)),
                &rows,
                &facts(FIX, true)
            )),
            RefusalReason::PlaceGone {
                chamber: chamber.clone(),
                pane: PaneId::new(9)
            }
        );
        assert_eq!(
            refusal(land(
                LandingChoice::Beside(PaneId::new(4)),
                &rows,
                &facts(FIX, true)
            )),
            RefusalReason::PlaceParked {
                chamber: chamber.clone(),
                pane: PaneId::new(4)
            }
        );
        let undrawn = Derived {
            crypts: Vec::new(),
            ..derived(Vec::new())
        };
        assert_eq!(
            refusal(land(
                LandingChoice::Beside(PaneId::new(3)),
                &undrawn,
                &facts(FIX, true)
            )),
            RefusalReason::UnknownChamber { chamber }
        );
    }

    #[test]
    fn the_parked_refusal_names_the_pane_and_says_to_press_s_again_in_both_vocabularies() {
        let reason = RefusalReason::PlaceParked {
            chamber: ChamberId::new(PathBuf::from(FIX)),
            pane: PaneId::new(4),
        };
        assert_eq!(
            reason.full_in(Words::Necromancer),
            "pane 4 is in the Shadowrealm now — a Summon never lands beside a parked pane; press s again"
        );
        assert_eq!(
            reason.full_in(Words::Plain),
            "pane 4 is parked now — a new session never starts beside a parked pane; press s again"
        );
    }
}
