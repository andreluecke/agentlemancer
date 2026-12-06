//! Interpreting a `Command` — the only place in agentlemancer that acts on the world.
//!
//! # One outcome per `Command`
//!
//! The invariant this module exists to make structural (ARCHITECTURE.md, "Cross-cutting
//! invariants"): **every executed `Command` yields exactly one reported outcome — success or
//! surfaced failure — and a port error is an outcome, never a panic.**
//!
//! It is enforced by the signature rather than by discipline: [`execute`] takes one `Command`
//! and *returns* one [`ActionOutcome`]. There is no path through it that reports twice, and
//! none that reports nothing — the compiler will not let a match arm fall through without a
//! value.
//!
//! # One `Intent` can be several `Command`s, and the flash is one line
//!
//! `plan` answers with a *vector*: Rename saves the local alias and then writes it through to
//! the harness's own store. That is where the invariant above needs a second half, because
//! [`UiState::report`](agentlemancer_ui::UiState::report) replaces the flash each time it is called
//! — so reporting the commands one by one would let the last command's success quietly erase
//! the first one's failure, and the user would read `Rename: "new title" — claude-code updated
//! too` for an alias that was never saved.
//!
//! [`execute_all`] therefore runs the batch and returns every outcome in a [`Batch`], which
//! answers the one question the flash has room for: **the first failure if there was one, and
//! the last success otherwise** ([`Batch::surfaced`]). First rather than last, because the
//! earliest failure is the one that explains the rest — a native write-through that failed
//! because the alias before it never got saved is a consequence, not the news. Nothing is
//! dropped: [`Batch::failures`] carries them all to the notices.
//!
//! # Why the action's name is a parameter
//!
//! `Command` is deliberately anonymous about *why* it exists: `Command::SaveTracking` is the
//! same value whether the user buried a Card, renamed one, or moved one. The user's vocabulary
//! for what they just did lives with the `Intent`, so the run loop passes it in and every
//! outcome is phrased in the words the user pressed a key for (CONTEXT.md's vocabulary
//! verbatim: "Bury", "Resurrect", "Jump", …) rather than in the vocabulary of the effect.
//!
//! # What is not here
//!
//! No decisions. Which `Command`s to run is `core::plan`'s answer, taken before anything is
//! attempted (Pure Core, Imperative Shell: parse, then decide, then act, never interleaved).
//! `execute` does not check whether a folder still exists, whether a Card is really Dead, or
//! whether a pane is still there — the first two were decided from this tick's truth, and the
//! third is the residual TOCTOU window inherent to polling (ADR-0001), whose honest backstop is
//! the `MuxError` this module turns into a visible failure.

use agentlemancer_core::domain::{
    CardId, HarnessKind, InertText, PaneId, Placement, Timestamp, VerifiedPane, WorktreeTarget,
};
use agentlemancer_core::git_facts::{FolderPresence, GitAnswer};
use agentlemancer_core::landing::Landing;
use agentlemancer_core::lexicon::{Term, Words};
use agentlemancer_core::plan::{
    Command, LandingAt, LandingSpawn, ShellPlacement, ShellSpawnRequest, SpawnKind, SpawnRequest,
};
use agentlemancer_core::ports::{
    Argv, ArrivalGesture, HarnessAdapter, Mux, MuxError, PaneObservation, PortalArrival,
    PortalArrived, ProcessInspector, SpawnProgram, SpawnReceipt, SpawnSpec, WorktreeRemover, Zoom,
};
use agentlemancer_core::worktree_remove::ForceOffer;
use agentlemancer_store::Store;
use agentlemancer_ui::{
    ActionOutcome, FooterMessage, Notice, NoticeScope, NoticeSeverity, PaneOccupant,
};

use crate::config::{ArrivalMode, Config};
use crate::portal::ValidatedPortal;
use crate::sidecar::Portal;

/// The five things a `Command` can be aimed at.
///
/// Borrowed for the length of one execution: nothing here is owned or remembered, so an
/// outcome cannot outlive the ports that produced it.
pub struct Effects<'a> {
    /// The mux, for Spawn, Activate, and `MovePane`.
    pub mux: &'a dyn Mux,
    /// The process table, for `SignalAgent` — the one `Command` that reaches into the observed
    /// world's processes, and the only use this field has here (the tick's own inspection goes
    /// through `crate::gather`, not through `execute`).
    pub processes: &'a dyn ProcessInspector,
    /// One adapter per supported Harness, searched by `harness()`.
    pub adapters: &'a [Box<dyn HarnessAdapter>],
    /// agentlemancer's own tracking store.
    pub store: &'a Store,
    /// The user's `config.toml`, loaded once at startup (`crate::run::Shell::open`). Consulted
    /// by [`arrive`] for where a default arrival lands: under
    /// [`ArrivalMode::AppendRight`] it agrees with the `Placement` `plan` already decided, and
    /// under [`ArrivalMode::Portal`] it turns that same `Placement::SplitRight` into a
    /// Portal rotation instead.
    pub config: &'a Config,
    /// The Portal, confirmed against **this tick's own** pane observations
    /// ([`crate::portal::validate_portal`]) before this `Effects` was ever built — the typestate
    /// that makes "act only on a Portal validated this tick" the type, not a doc comment (H5).
    /// Read only under [`ArrivalMode::Portal`]; what a rotation leaves behind comes back on
    /// [`Batch::portal`], as the raw [`Portal`] the sidecar persists, for the shell to save.
    pub portal: ValidatedPortal,
    /// Why `portal.pane`, even though designated, must not be used for *this* arrival — checked
    /// by the shell before this call, using state `execute` itself does not hold (`self.panes`,
    /// `self.own_pane`). `None` is the ordinary case: whatever `portal.pane` says, standing.
    pub portal_disqualified: Option<PortalDisqualification>,
    /// This TUI process's own pane, or `None` when it could not be determined — the same value
    /// the shell threads into every `UiView` so the Portal picker excludes it (FIX 5).
    ///
    /// Read only by auto-designation (`ADR-0007`), as the third of the three exclusion layers: the
    /// picker never offers it, [`disqualification`] refuses a designated Portal that is it, and a
    /// pane that arrived here never becomes the Portal if it somehow is it. Structural rather than
    /// expected — an arrival cannot land in the sidebar's own pane — because the alternative is a
    /// rotation that splits the sidebar and banishes agentlemancer itself.
    pub own_pane: Option<PaneId>,
    /// Every pane this tick observed, in the mux's own order — read only by [`describe`]'s
    /// human-pane-naming lookups (`ADR-0007`), never for placement decisions (those are `plan`'s
    /// and the mux's own). The same `panes` every `UiView` carries.
    pub panes: &'a [PaneObservation],
    /// Best-effort "who lives there" for every pane in `panes`, same tick, same lookup key
    /// (`PaneOccupant::pane`) — [`describe`]'s other half. The same `occupants` every `UiView`
    /// carries.
    pub occupants: &'a [PaneOccupant],
    /// The wall clock the shell stamped this action with — time as data all the way to the seam,
    /// so this module reads no clock and a receipt's `at` is testable.
    pub now: Timestamp,
    /// The vocabulary this action's outcome prose is written in (`ADR-0015`).
    pub words: Words,
    /// Whether a Jump, or a landing beside a place, in another `WezTerm` window can ask for that
    /// window to be raised (`ADR-0036`, `ADR-0044`), and how. Read by `Command::Activate` and
    /// `Command::SpawnLanding`.
    pub window_raise: WindowRaise<'a>,
    /// The removal write: `Command::RemoveWorktree`'s and `Command::RemoveRequestedWorktree`'s
    /// port (`ADR-0020`, `ADR-0043`).
    pub worktree_remover: &'a dyn WorktreeRemover,
    /// The branch write: `Command::RemoveRequestedWorktree`'s `git branch -D` (`ADR-0043`).
    pub branch_deleter: &'a dyn agentlemancer_core::ports::BranchDeleter,
    /// The read-backs a removal's outcome is told from (`ADR-0043`, the outcome rule).
    pub removal_reader: &'a dyn crate::removal::RemovalReader,
}

/// Whether a Jump can ask `WezTerm` to raise another window (`ADR-0036`).
///
/// `wezterm cli activate-pane` makes a pane active in its window but cannot raise that window on
/// a compositor that leaves raising to the GUI itself (Wayland). The bridge's handler can; it is
/// asked by agentlemancer writing one escape to its **own** terminal.
#[derive(Clone, Copy)]
pub enum WindowRaise<'a> {
    /// The installed bridge module answers a focus request — it carries a focus token
    /// (`agentlemancer_system::bridge::installed_focus_token`): this writes the request for one pane,
    /// with that token, to agentlemancer's own terminal, flushed — in the shell,
    /// `crate::terminal::request_window_raise`, called on the UI thread between two frames.
    Bridge(&'a dyn Fn(&RaiseAsked) -> std::io::Result<()>),
    /// No module, an older one, or one that cannot be read — or no terminal of agentlemancer's own to
    /// write to (the one-shot CLI). Nothing can raise another window.
    Unavailable,
}

/// A focus request about to be written (`ADR-0036`, `ADR-0044`): the pane it names and the two outcomes the shell
/// may show in place of the asked one once `wezterm cli list-clients` has had its say (`ADR-0038`). Neither
/// says a window was *raised*: a client's focused pane persists when `WezTerm` loses OS focus, so two readings prove
/// only what the client reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RaiseAsked {
    /// The pane the request names.
    pub pane: PaneId,
    /// What the footer says once two consecutive fresh readings name the pane: its client reports it focused.
    pub reported: ActionOutcome,
    /// What the footer says when the deadline passes without them: its client does not report it focused.
    pub unreported: ActionOutcome,
}

/// Where a Jump's target sits relative to agentlemancer's own pane, from this tick's listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowReach {
    /// The same `WezTerm` window as agentlemancer's own pane.
    Same,
    /// Another `WezTerm` window — the target's, which is not agentlemancer's own.
    Other,
    /// agentlemancer's own pane or the target is not in this tick's listing: the windows cannot be
    /// told apart, so nothing is claimed about them.
    Unknown,
}

/// [`WindowReach`] for `pane`, from `effects.panes` and `effects.own_pane`.
fn window_reach(effects: &Effects<'_>, pane: PaneId) -> WindowReach {
    let window_of = |pane: PaneId| {
        effects
            .panes
            .iter()
            .find(|observed| observed.pane == pane)
            .map(|observed| observed.window)
    };
    match (effects.own_pane.and_then(window_of), window_of(pane)) {
        (Some(own), Some(target)) if own == target => WindowReach::Same,
        (Some(_), Some(_)) => WindowReach::Other,
        (None, _) | (_, None) => WindowReach::Unknown,
    }
}

/// A landed activation's outcome, claiming only what happened (`ADR-0036`): in agentlemancer's own
/// window (or windows it cannot tell apart) the words are what they always were; in another
/// window it either asked `WezTerm` to raise that window — the escape written after the
/// activation, never before — or says it cannot, naming the install command. Never "focused" for
/// a window nobody confirmed was raised.
fn jumped(effects: &Effects<'_>, action: &str, pane: PaneId) -> ActionOutcome {
    let described = describe(effects, pane);
    let bare = agentlemancer_ui::bare_pane(pane);
    match (window_reach(effects, pane), effects.window_raise) {
        (
            WindowReach::Same | WindowReach::Unknown,
            WindowRaise::Bridge(_) | WindowRaise::Unavailable,
        ) => done_tiered(
            action,
            &format!("focused {described}"),
            &format!("focused {bare}"),
        ),
        (WindowReach::Other, WindowRaise::Bridge(request)) => {
            let asked = RaiseAsked {
                pane,
                reported: reported(effects, action, pane),
                unreported: unreported(effects, action, pane),
            };
            match request(&asked) {
                Ok(()) => done_tiered(
                    action,
                    &format!(
                        "{described} is active in another window; asked WezTerm to raise that \
                         window"
                    ),
                    &format!("asked WezTerm to raise {bare}'s window"),
                ),
                Err(error) => done_tiered(
                    action,
                    &format!(
                        "{described} is active in another window; asking WezTerm to raise that \
                         window failed: {}",
                        inert_error(&error)
                    ),
                    &format!("{bare} is active in another window; raising it failed"),
                ),
            }
        }
        (WindowReach::Other, WindowRaise::Unavailable) => done_tiered(
            action,
            &format!(
                "{described} is active in another window, which agentlemancer cannot raise — `gentle \
                 integration install wezterm` lets it"
            ),
            &format!("{bare} is active in another window — `gentle integration install wezterm`"),
        ),
    }
}

/// The Jump's flash once two consecutive fresh `list-clients` readings name the target pane (`ADR-0038`, A19):
/// the same subject `jumped` named, now saying what the client reports — never that a window was raised. Composed
/// here, beside the asked form, from the same [`Effects`] the Jump ran with; the shell shows it only while the Jump's
/// own flash is still up.
#[must_use]
fn reported(effects: &Effects<'_>, action: &str, pane: PaneId) -> ActionOutcome {
    let described = describe(effects, pane);
    let bare = agentlemancer_ui::bare_pane(pane);
    done_tiered(
        action,
        &format!("{described} is active in another window; its client reports that pane focused"),
        &format!("client reports {bare} focused"),
    )
}

/// The Jump's flash when the deadline passes with no such pair of readings (A19).
#[must_use]
fn unreported(effects: &Effects<'_>, action: &str, pane: PaneId) -> ActionOutcome {
    let described = describe(effects, pane);
    let bare = agentlemancer_ui::bare_pane(pane);
    done_tiered(
        action,
        &format!(
            "{described} is active in another window; its client does not report that pane focused"
        ),
        &format!("client does not report {bare} focused"),
    )
}

/// Why a designated Portal must not be rotated through for one arrival — checked and refused
/// **before** anything is attempted, never after a side effect (FIX 5's defense in depth, FIX 6).
///
/// Distinct from "the Portal is gone" ([`fell_back`]): here the Portal pane is real and present, but
/// using it would be a lie or a self-inflicted wound rather than a stale reference. Both variants
/// fall back to appending at the right edge, exactly like a gone Portal, because the arrival itself
/// — the thing the user asked for — is unaffected by which pane the *previous* occupant would
/// have displaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalDisqualification {
    /// The Portal is this TUI process's own pane. Rotating into it would split the sidebar and
    /// banish agentlemancer itself — the picker already excludes agentlemancer's own pane from its
    /// candidates (`agentlemancer_ui::UiView::pickable_panes`), so reaching this variant means the
    /// Portal was designated another way (`gentle portal`) or the TUI's own pane identity changed since.
    OwnPane,
    /// The Portal's own pane sits inside the (validated) Shadowrealm workspace. Banishing a
    /// displaced occupant into a workspace that is already the Shadowrealm is not a rotation this
    /// project has a story for — the Shadowrealm is where things go, never where the Portal is.
    InShadowrealm,
}

impl PortalDisqualification {
    /// Why this pane may not be the Portal — the **fact alone**, with no remedy and no claim
    /// about what was done instead.
    ///
    /// Split out from [`Self::detail`] so it can be composed. [`auto_designate`] states this
    /// reason inside a sentence that already carries its own remedy, and pasting a second,
    /// differently-scoped remedy into that produced prose contradicting itself: "this arrival was
    /// appended at the right edge instead", inside a notice about a pane that had already been
    /// appended, followed by two different "designate one" instructions.
    const fn why(self) -> &'static str {
        match self {
            Self::OwnPane => {
                "it is agentlemancer's own pane, and rotating into it would split the sidebar and \
                 banish agentlemancer itself"
            }
            Self::InShadowrealm => {
                "it is inside the Shadowrealm, where things go to be out of sight rather than to \
                 receive arrivals"
            }
        }
    }

    /// The remedy-bearing prose for this refusal — what the notice says happened and what to do,
    /// in `words` (`ADR-0015`).
    fn detail(self, words: Words) -> &'static str {
        match (self, words) {
            (Self::OwnPane, Words::Necromancer) => {
                "the designated Portal pane is agentlemancer's own pane; rotating into it would \
                 split the sidebar and banish agentlemancer itself, so this arrival was appended at \
                 the right edge instead — designate a different pane with `gentle portal` in the pane \
                 you want, or press `p` in the sidebar"
            }
            (Self::OwnPane, Words::Plain) => {
                "the designated landing pane is agentlemancer's own pane; rotating into it would \
                 split the sidebar and banish agentlemancer itself, so this arrival was appended at \
                 the right edge instead — designate a different pane with `gentle portal` in the pane \
                 you want, or press `p` in the sidebar"
            }
            (Self::InShadowrealm, Words::Necromancer) => {
                "the designated Portal pane is inside the Shadowrealm; sending a displaced \
                 Session there makes no sense, so this arrival was appended at the right edge \
                 instead — designate a Portal outside the Shadowrealm with `gentle portal` in the pane \
                 you want, or press `p` in the sidebar"
            }
            (Self::InShadowrealm, Words::Plain) => {
                "the designated landing pane is inside parking; sending a displaced session \
                 there makes no sense, so this arrival was appended at the right edge instead — \
                 designate a landing pane outside parking with `gentle portal` in the pane you want, \
                 or press `p` in the sidebar"
            }
        }
    }
}

impl Effects<'_> {
    /// The adapter that speaks for `harness`, or `None` when this build has none wired in.
    ///
    /// `None` is reported as a failed action rather than panicked on: a mis-wired shell must
    /// surface the gap, and there is nothing about a missing adapter that the user's terminal
    /// should die for.
    fn adapter(&self, harness: HarnessKind) -> Option<&dyn HarnessAdapter> {
        self.adapters
            .iter()
            .map(AsRef::as_ref)
            .find(|adapter| adapter.harness() == harness)
    }
}

/// Renders `pane` the way a person recognizes it — [`agentlemancer_ui::describe_pane`], from this
/// tick's own `effects.panes`/`effects.occupants` (`ADR-0007`). The single lookup every prose
/// surface in this module goes through, so no two of them can drift.
///
/// A pane not in `effects.panes` yet — one agentlemancer itself just placed, this instant — degrades
/// to the bare id, exactly as `describe_pane` documents: there is no observation of it yet, and
/// describing it further would be an invention.
fn describe(effects: &Effects<'_>, pane: PaneId) -> String {
    let observed = effects.panes.iter().find(|observed| observed.pane == pane);
    let occupant = effects
        .occupants
        .iter()
        .find(|occupant| occupant.pane == pane);
    agentlemancer_ui::describe_pane(pane, observed, occupant)
}

/// What a rotation displaced from the Portal, in the one noun that is **certainly** true of it:
/// `Session` when this tick can say so, `pane` otherwise.
///
/// **"Session" is CONTEXT.md vocabulary and this is where it was being spent on things that are
/// not one** (QA, wave 21): a Portal is very often a plain shell the user designated with
/// `gentle portal` before ever putting an agent in it, and a rotation announcing that "the Session that
/// was there is in the Shadowrealm" claimed a Session that `gentle doctor` could not show — the prime
/// directive's "never lie about state", in a success flash.
///
/// The check is [`PaneOccupant::card_title`], which is `Some` exactly when a **tracked Card's
/// verified pane** is this pane — built once per tick by `crate::run`'s `pane_occupants` from
/// `Derived::cards`, and the very same list [`describe`] is already reading at this call site. No
/// second derivation, and nothing here that can disagree with `reconcile`.
///
/// `None` is not "not a Session": it also covers a Session whose pane this tick could not verify.
/// So the fallback has to be true of *both*, and it is — the pane is parked and the process on it
/// was never touched, which makes "the pane that was there is in the Shadowrealm, still running"
/// correct for a shell and for a Session alike. An absence, never a guess.
fn displaced(effects: &Effects<'_>, pane: PaneId) -> &'static str {
    let tracked = effects
        .occupants
        .iter()
        .any(|occupant| occupant.pane == pane && occupant.card_title.is_some());
    if tracked {
        Term::Session.display(effects.words)
    } else {
        "pane"
    }
}

/// One `Command`'s whole result: the outcome it must report, plus anything the shell has to
/// remember afterwards.
///
/// The second field exists because a Portal rotation changes two things the shell owns —
/// which pane is the Portal, and which tab the Shadowrealm is — and those are facts to persist,
/// not outcomes to render. Keeping them apart is what lets "one outcome per `Command`" stay
/// literally true (module docs) while a `Command` can still teach the shell something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Executed {
    /// The single outcome this `Command` reports.
    pub outcome: ActionOutcome,
    /// What a Portal rotation left behind, or `None` when this `Command` was not one.
    pub portal: Option<Portal>,
    /// Degradations this `Command` worked around rather than failed on — today only "the
    /// designated Portal is gone, so this arrival was appended at the right edge instead".
    ///
    /// Kept apart from the outcome because the action *did* happen: reporting it as
    /// [`ActionOutcome::Failed`] would claim nothing arrived, and reporting nothing at all would
    /// hide that agentlemancer silently did something other than what the config asked for
    /// (No Silent Failures).
    pub degradations: Vec<Notice>,
    /// The receipt this `Command` earned, or `None` — `Some` **iff** this was a `Command::Spawn`
    /// that *resumed* a Session **and the mux reported a pane for it** (`ADR-0007`).
    ///
    /// "Reported a pane" is two arms, not one, and the second is the wave-19 review's correction:
    /// the mux's `Ok`, **and** [`MuxError::BanishFailedAfterArrival`], whose entire meaning is that
    /// the newcomer arrived and only the *previous occupant* could not be parked. A process was
    /// started in both, so both leave a receipt — withholding one from the second would re-arm
    /// exactly the press this field exists to stop, on the arrival that went least smoothly.
    /// Everything that genuinely failed to start anything — the mux unreachable, the `cwd` gone,
    /// a Portal that could not be resolved before anything was attempted — leaves nothing, which is
    /// what keeps an immediate retry of a *failed* spawn correct.
    ///
    /// The one-outcome invariant in the type: a receipt is built only in an arm that read a pane
    /// id out of the mux's own answer, and there is no other path that can produce one — so
    /// "agentlemancer remembers a spawn that never happened" is not a state this module can reach.
    /// A fresh Session (Summon) earns none: it has no Session id yet, so there is no Card to hang
    /// a receipt on, and a second Summon is a second Session by design.
    pub receipt: Option<SpawnReceipt>,
    /// The pane the mux reported for a spawn this `Command` started, whatever the result beside it —
    /// the truthful metadata of every real newcomer (`ADR-0054`). `None` for a
    /// refused, failed or unavailable spawn (no pane was reported), for a shell, an activation and a
    /// move. Whether it earns an effect is [`SpawnArrival::clean`] alone.
    pub arrived: Option<SpawnArrival>,
}

/// A real newcomer: the pane a spawn started, and whether its outcome was a clean success.
///
/// A new name beside [`Arrival`] (the spawn's *decision*, which this does not touch): this is only
/// the outcome's metadata. `clean` is decided in [`spawn_arrival`], once, from the arm's outcome
/// and degradations — a partial success (a pane that arrived but was not activated, a Banish that
/// failed after the arrival, a portal-gone fallback, a landing's title fault) says something is
/// wrong with it and earns no success animation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpawnArrival {
    /// The pane the mux reported.
    pub pane: PaneId,
    /// Whether the arm's own outcome was `Done` with no degradation beside it.
    pub clean: bool,
}

/// The one place eligibility for an effect is decided: `pane` arrived, and it is a *clean* arrival
/// exactly when `outcome` is [`ActionOutcome::Done`] and no degradation came with it.
fn spawn_arrival(pane: PaneId, outcome: &ActionOutcome, degradations: &[Notice]) -> SpawnArrival {
    SpawnArrival {
        pane,
        clean: matches!(outcome, ActionOutcome::Done { .. }) && degradations.is_empty(),
    }
}

impl Executed {
    /// The ordinary case: one outcome, nothing for the shell to remember.
    fn plain(outcome: ActionOutcome) -> Self {
        Self {
            outcome,
            portal: None,
            degradations: Vec::new(),
            receipt: None,
            arrived: None,
        }
    }
}

/// Runs one `Command` and reports exactly what happened.
///
/// `action` is the user's word for what they asked for, used in every phrasing.
///
/// Exhaustive match on `Command`, no `_` arm: a new kind of effect must be given an
/// implementation *and* an outcome here before it can compile.
#[must_use]
pub fn execute(effects: &Effects<'_>, action: &str, command: Command) -> Executed {
    match command {
        Command::Spawn(request) => spawn(effects, action, &request),
        Command::SpawnShell(request) => spawn_shell(effects, action, &request),
        Command::SpawnLanding(request) => spawn_landing(effects, action, &request),
        Command::Activate(pane) => Executed::plain(match effects.mux.activate(&pane) {
            Ok(()) => jumped(effects, action, pane.pane()),
            Err(error) => port_failed(action, &error),
        }),
        Command::SetZoom { pane, zoom } => {
            // What was done, never the state it left: the flash outlives an implicit unzoom (a
            // split, a Summon), and "fills its tab" would then be a lie (desk check, 2026-10-16).
            Executed::plain(match effects.mux.set_zoom(&pane, zoom) {
                Ok(()) => done(
                    action,
                    match zoom {
                        Zoom::In => "zoomed agentlemancer's pane",
                        Zoom::Out => "unzoomed agentlemancer's pane",
                    },
                ),
                Err(error) => port_failed(action, &error),
            })
        }
        Command::MovePane { pane, placement } => move_pane(effects, action, &pane, placement),
        Command::SignalAgent { process } => {
            Executed::plain(match effects.processes.terminate(&process) {
                // "asked", not "ended": SIGTERM is a request, and whether the agent honoured it is
                // the next tick's observation to make, not this line's to claim (prime directive —
                // never lie about state).
                Ok(()) => done(
                    action,
                    &format!(
                        "asked {} process {} to end",
                        process.harness().wire_name(),
                        process.pid().as_u32()
                    ),
                ),
                Err(error) => port_failed(action, &error),
            })
        }
        Command::SaveTracking(tracking) => Executed::plain(match effects.store.save(&tracking) {
            Ok(()) => done(action, "saved"),
            Err(error) => port_failed(action, &error),
        }),
        Command::RenameNative { card, title } => {
            Executed::plain(rename_native(effects, action, &card, &title))
        }
        Command::RemoveWorktree { target } => remove_worktree(
            effects.worktree_remover,
            effects.removal_reader,
            action,
            &target,
            effects.words,
        ),
        Command::RemoveRequestedWorktree { removal } => {
            requested_removal(effects, action, &removal).0
        }
        Command::ForceRemoveWorktree { force } => forced_removal(effects, action, &force).0,
        // A sweep is started by the shell (`Shell::act`), which runs its rows off the UI thread;
        // it never reaches here (`ADR-0045`). Named rather than swept into a `_` arm.
        Command::StartSweep { .. } => Executed::plain(failed(
            action,
            "a sweep is started by the shell, not executed",
        )),
    }
}

/// `Command::RemoveRequestedWorktree`'s outcome (`ADR-0043`): `removal::carry_out`'s report as
/// the footer pair — done when the worktree is gone, failed otherwise — and one `Degraded`
/// notice carrying every line whenever the report is not clean. The report itself is returned
/// too, for the shell to adopt the Bury from.
///
/// **Rule Fo (`ADR-0055`)**: only a removal that came from `d`'s own dialog
/// (`removal.answered()`), whose git refusal completed and was read back still listed with its
/// folder present, can arm a forced offer: the loss set is read through the remover's own
/// environment and the lock from a fresh listing. A refusal that arms none says why in one more
/// line of the notice.
fn requested_removal(
    effects: &Effects<'_>,
    action: &str,
    removal: &agentlemancer_core::worktree_remove::WorktreeRemoval,
) -> (
    Executed,
    crate::removal::RemovalReport,
    Option<Box<agentlemancer_core::worktree_remove::ForceOffer>>,
) {
    let report = crate::removal::carry_out(removal, &removal_ports(effects));
    let ports = (effects.worktree_remover, effects.removal_reader);
    let (offer, no_offer) = match force_after_refusal(ports, removal, &report) {
        Forceable::NotApplicable => (None, None),
        Forceable::Offer(offer) => (Some(offer), None),
        Forceable::NoOffer(why) => (None, Some(why.line())),
    };
    let executed = removal_executed(effects, action, &report, no_offer);
    (executed, report, offer)
}

/// `Command::ForceRemoveWorktree`'s outcome (`ADR-0055`): the same steps and the same report as
/// [`requested_removal`] with the one `--force` as step 1; no offer is ever made after it.
fn forced_removal(
    effects: &Effects<'_>,
    action: &str,
    force: &agentlemancer_core::worktree_remove::ConfirmedForce,
) -> (Executed, crate::removal::RemovalReport) {
    let report = crate::removal::carry_out_forced(force, &removal_ports(effects));
    let executed = removal_executed(effects, action, &report, None);
    (executed, report)
}

/// The ports one removal crosses, from this action's effects.
fn removal_ports<'a>(effects: &'a Effects<'a>) -> crate::removal::RemovalPorts<'a> {
    crate::removal::RemovalPorts {
        remover: effects.worktree_remover,
        deleter: effects.branch_deleter,
        reader: effects.removal_reader,
        store: Some(effects.store),
    }
}

/// What a refused removal's read-back leaves of a forced offer (`ADR-0055`, Rule Fo).
enum Forceable {
    /// Not a completed refusal of `d`'s own plain attempt: no offer and no line.
    NotApplicable,
    /// Git refused, the work it protects is known and the worktree unlocked.
    Offer(Box<agentlemancer_core::worktree_remove::ForceOffer>),
    /// Git refused, and no forced deletion is offered, for this reason.
    NoOffer(agentlemancer_core::worktree_remove::NoForce),
}

/// Rule Fo: whether `report` — what a plain removal from `d`'s dialog came to — arms an offer.
fn force_after_refusal(
    (remover, reader): (&dyn WorktreeRemover, &dyn crate::removal::RemovalReader),
    removal: &agentlemancer_core::worktree_remove::WorktreeRemoval,
    report: &crate::removal::RemovalReport,
) -> Forceable {
    use crate::removal::{RemoverSaid, Worktree};
    let Some(answered) = removal.answered() else {
        return Forceable::NotApplicable;
    };
    let Worktree::AfterError { said, world } = &report.worktree else {
        return Forceable::NotApplicable;
    };
    let refused = match said {
        RemoverSaid::GitWrote { stderr } => Some(stderr.trim().to_owned()),
        RemoverSaid::GitWroteNothing => None,
        RemoverSaid::NotRun { .. }
        | RemoverSaid::TimedOut { .. }
        | RemoverSaid::Signaled { .. }
        | RemoverSaid::FolderMissing => {
            return Forceable::NotApplicable;
        }
    };
    let present = matches!(
        world.folder,
        GitAnswer::Known {
            value: FolderPresence::Present,
            ..
        }
    );
    if !(matches!(world.listed, Ok(true)) && present) {
        return Forceable::NotApplicable;
    }
    let target = removal.target();
    let loss = remover.read_loss(target);
    let lock = reader.lock(target.root(), target.toplevel());
    match agentlemancer_core::worktree_remove::offer_force(target, answered, refused, loss, &lock) {
        Ok(offer) => Forceable::Offer(Box::new(offer)),
        Err(why) => Forceable::NoOffer(why),
    }
}

/// A removal report as the footer pair and, when it is not clean, one `Degraded` notice carrying
/// every line (`extra`, when there is one, after git's).
fn removal_executed(
    effects: &Effects<'_>,
    action: &str,
    report: &crate::removal::RemovalReport,
    extra: Option<String>,
) -> Executed {
    let (full, compact) = report.summary(effects.words);
    let outcome = if report.worktree.gone() {
        ActionOutcome::Done {
            summary: FooterMessage {
                full,
                compact: compact.clone(),
            },
        }
    } else {
        failed(action, &compact)
    };
    let degradations = if report.clean() {
        Vec::new()
    } else {
        let mut lines: Vec<String> = report
            .lines(effects.words)
            .iter()
            .map(crate::removal::Line::detail)
            .collect();
        lines.extend(extra);
        vec![Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Action,
            summary: compact,
            detail: lines.join("\n"),
        }]
    };
    Executed {
        arrived: None,
        outcome,
        portal: None,
        degradations,
        receipt: None,
    }
}

/// One `Command`, and the removal report (and forced offer) when it was a requested removal.
fn execute_one(
    effects: &Effects<'_>,
    action: &str,
    command: Command,
) -> (
    Executed,
    Option<crate::removal::RemovalReport>,
    Option<Box<ForceOffer>>,
) {
    match command {
        Command::RemoveRequestedWorktree { removal } => {
            let (executed, report, offer) = requested_removal(effects, action, &removal);
            (executed, Some(report), offer)
        }
        Command::ForceRemoveWorktree { force } => {
            let (executed, report) = forced_removal(effects, action, &force);
            (executed, Some(report), None)
        }
        Command::Spawn(_)
        | Command::SpawnShell(_)
        | Command::SpawnLanding(_)
        | Command::Activate(_)
        | Command::SetZoom { .. }
        | Command::MovePane { .. }
        | Command::SignalAgent { .. }
        | Command::SaveTracking(_)
        | Command::RenameNative { .. }
        | Command::StartSweep { .. }
        | Command::RemoveWorktree { .. } => (execute(effects, action, command), None, None),
    }
}

/// `Command::RemoveWorktree`'s outcome — `ADR-0020`'s offer (D9, D17d), read back on every
/// error (`ADR-0043`, the outcome rule).
///
/// On `Ok(())` the footer is `agentlemancer_core::ports::worktree_removed_summary`, as `ADR-0020`
/// built it. On `Err` the world is read back (`removal::read_back`: the listing and the folder)
/// and only that is said: gone → done, with one `Degraded` notice whose detail is W3 and what git
/// or the runner said; anything else → failed with F3's compact line, and one `Degraded` notice
/// whose detail is the W-line for what was read, then what git or the runner said — never a
/// claim about the folder taken from the error (operator ruling O1). Nothing here retries or
/// escalates to `-f`.
fn remove_worktree(
    remover: &dyn WorktreeRemover,
    reader: &dyn crate::removal::RemovalReader,
    action: &str,
    target: &WorktreeTarget,
    words: Words,
) -> Executed {
    let name = target
        .toplevel()
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match remover.remove(target) {
        Ok(()) => {
            let (full, compact) = agentlemancer_core::ports::worktree_removed_summary(&name, words);
            Executed::plain(ActionOutcome::Done {
                summary: FooterMessage { full, compact },
            })
        }
        Err(error) => {
            let report = crate::removal::RemovalReport {
                name: name.clone(),
                path: target.toplevel().to_path_buf(),
                buried: Vec::new(),
                worktree: crate::removal::Worktree::AfterError {
                    said: crate::removal::RemoverSaid::of(&error),
                    world: crate::removal::read_back(reader, target),
                },
                bury: crate::removal::Bury::None,
                branch: crate::removal::Branch::None,
            };
            let detail = report
                .lines(words)
                .iter()
                .map(crate::removal::Line::detail)
                .collect::<Vec<String>>()
                .join("\n");
            let (outcome, summary) = if report.worktree.gone() {
                let (full, compact) = agentlemancer_core::ports::worktree_removed_summary(
                    InertText::from_untrusted(&name).as_str(),
                    words,
                );
                (
                    ActionOutcome::Done {
                        summary: FooterMessage {
                            full,
                            compact: compact.clone(),
                        },
                    },
                    compact,
                )
            } else {
                let (_, compact) = report.summary(words);
                (failed(action, &compact), compact)
            };
            Executed {
                arrived: None,
                outcome,
                portal: None,
                degradations: vec![Notice {
                    severity: NoticeSeverity::Degraded,
                    scope: NoticeScope::Action,
                    summary,
                    detail,
                }],
                receipt: None,
            }
        }
    }
}

/// Every outcome of one `Intent`'s commands, in the order they ran.
///
/// Exists so that "one outcome per `Command`" survives a multi-command action: the outcomes are
/// all kept, and the single line the flash has room for is chosen once, here, rather than by
/// whichever call site reported last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Batch {
    /// One outcome per `Command`, in execution order. Never shorter than the command list.
    pub outcomes: Vec<ActionOutcome>,
    /// What the last Portal rotation in this batch left behind, for the shell to persist —
    /// or `None` when the batch held no rotation. The *last*, because a batch that somehow held
    /// two rotations ends with the world the second one made.
    pub portal: Option<Portal>,
    /// Every degradation the batch worked around, in order (see [`Executed::degradations`]).
    pub degradations: Vec<Notice>,
    /// Every [`SpawnReceipt`] this batch earned, in execution order — the shell's whole input for
    /// remembering what it just started (`ADR-0007`). Ordinarily empty or one long; a batch holds
    /// several `Command`s only for Rename, which spawns nothing.
    pub receipts: Vec<SpawnReceipt>,
    /// Every real newcomer this batch started — clean or not ([`SpawnArrival`]) — in execution
    /// order: the shell's input for the Summon and Resurrect effects, which only a clean one earns.
    pub arrivals: Vec<SpawnArrival>,
    /// The requested removal's report, when the batch carried one (`ADR-0043`): the shell adopts
    /// its Bury and clears the undo slot from it.
    pub removal: Option<crate::removal::RemovalReport>,
    /// The forced deletion `d`'s refusal armed (`ADR-0055`), when the batch's requested removal
    /// was refused by git and what it protects is known: the shell opens the typed second
    /// dialog over it.
    pub force_offer: Option<Box<ForceOffer>>,
}

impl Batch {
    /// The one outcome the flash shows: the first failure, else the last outcome.
    ///
    /// `None` only for an empty batch — which `plan` never produces (`Planned::Do` is never
    /// empty), but which is answered honestly rather than by an invented success.
    #[must_use]
    pub fn surfaced(&self) -> Option<&ActionOutcome> {
        self.failures().next().or_else(|| self.outcomes.last())
    }

    /// Every outcome that failed, in order — all of them, for the notices.
    pub fn failures(&self) -> impl Iterator<Item = &ActionOutcome> {
        self.outcomes.iter().filter(|outcome| match outcome {
            ActionOutcome::Failed { .. } => true,
            // Exhaustive, no `_` arm: a new outcome must be classified as failure-or-not here,
            // because that classification is what decides whether the user is warned.
            ActionOutcome::Done { .. }
            | ActionOutcome::Refused(_)
            | ActionOutcome::Unavailable { .. } => false,
        })
    }
}

/// Runs every `Command` of one action, in order, and keeps every outcome.
///
/// Runs the whole batch even after a failure: the commands `plan` emits are independent effects
/// rather than a transaction, and stopping early would leave the *later* ones neither done nor
/// reported. Rename is the case that matters — a failed alias save must not silently cancel the
/// native write-through the user also asked for.
#[must_use]
pub fn execute_all(effects: &Effects<'_>, action: &str, commands: Vec<Command>) -> Batch {
    let mut batch = Batch {
        outcomes: Vec::with_capacity(commands.len()),
        portal: None,
        degradations: Vec::new(),
        receipts: Vec::new(),
        arrivals: Vec::new(),
        removal: None,
        force_offer: None,
    };
    for command in commands {
        let (executed, removal, offer) = execute_one(effects, action, command);
        if removal.is_some() {
            batch.removal = removal;
        }
        if offer.is_some() {
            batch.force_offer = offer;
        }
        batch.outcomes.push(executed.outcome);
        if let Some(portal) = executed.portal {
            batch.portal = Some(portal);
        }
        batch.degradations.extend(executed.degradations);
        batch.receipts.extend(executed.receipt);
        batch.arrivals.extend(executed.arrived);
    }
    batch
}

/// Asks the harness's own adapter for the command line, then asks the mux for a pane.
///
/// The split the core drew: `SpawnRequest` says *which harness, where, and fresh or resumed*,
/// because that is all a pure core can decide; only an `HarnessAdapter` can build the
/// `Argv` that invokes that harness's resume or fresh-session machinery. Where the pane lands is
/// decided just below, by [`arrival_placement`] — the config's own answer to the question,
/// consulted here rather than earlier because this is the one place a `SpawnSpec` is built.
#[expect(
    clippy::too_many_lines,
    reason = "one arm per way an arrival can land, each with its receipt and pane"
)]
fn spawn(effects: &Effects<'_>, action: &str, request: &SpawnRequest) -> Executed {
    let Some(adapter) = effects.adapter(request.harness) else {
        return Executed::plain(no_adapter(action, request.harness));
    };
    let argv: Argv = match &request.kind {
        SpawnKind::Fresh => adapter.summon_argv(None),
        SpawnKind::Resume { session } => adapter.resume_argv(session),
    };
    let spec = SpawnSpec {
        cwd: request.cwd.clone(),
        program: SpawnProgram::Argv(argv),
        placement: request.placement,
    };

    // **One site, every arrival** (`ADR-0017`, B6). The gone-folder clause used to live inside
    // the cast's own arm, which made it true of `ADR-0017`'s sentence and false of the rule that
    // the notice is delivered *at Resurrect*, not at cast-Resurrect. An ordinary come-here on a
    // Session whose worktree had been deleted opened silently in the repository root and said
    // nothing about it. Wrapped around the whole `match` so no arm can be the one that forgets.
    let mut landed: Option<PaneId> = None;
    let executed = match arrival_of(effects, request.placement) {
        Arrival::Plain => {
            let (outcome, pane, degradations) = append(effects, action, &spec);
            landed = pane;
            Executed {
                arrived: None,
                outcome,
                portal: None,
                degradations,
                receipt: pane.and_then(|pane| receipt_for(effects, request, pane)),
            }
        }
        Arrival::NoPortal => {
            let (outcome, pane, unfocused) = append(effects, action, &spec);
            landed = pane;
            let (portal, clause, mut degradations) = adopt(effects, pane);
            degradations.extend(unfocused);
            if portal.is_none() {
                // Only while nothing was adopted: once this arrival *is* the Portal, the remedy
                // "designate one" is no longer the news, and repeating it would send the user to
                // fix something agentlemancer just fixed.
                degradations.insert(0, no_portal_designated_notice(effects.words));
            }
            Executed {
                arrived: None,
                outcome: also(outcome, clause),
                portal,
                degradations,
                receipt: pane.and_then(|pane| receipt_for(effects, request, pane)),
            }
        }
        Arrival::Disqualified(reason) => {
            let (outcome, pane, unfocused) = append(effects, action, &spec);
            landed = pane;
            let (portal, clause, mut degradations) = adopt(effects, pane);
            degradations.extend(unfocused);
            // Said whether or not the newcomer was adopted: the designation the *user* made is
            // still wrong, and a Portal silently replaced would leave them believing it stood.
            degradations.insert(0, disqualified_portal_notice(reason, effects.words));
            Executed {
                arrived: None,
                outcome: also(outcome, clause),
                portal,
                degradations,
                receipt: pane.and_then(|pane| receipt_for(effects, request, pane)),
            }
        }
        Arrival::Cast(arrival) => cast_spawn(effects, action, request, &spec, arrival),
        Arrival::Rotate(arrival) => match effects.mux.spawn_into_portal(&spec, arrival) {
            Ok(arrived) => {
                landed = Some(arrived.portal);
                let receipt = receipt_for(effects, request, arrived.portal);
                Executed {
                    receipt,
                    ..rotated(effects, action, arrival.portal, arrived, "started")
                }
            }
            Err(MuxError::BanishFailedAfterArrival {
                newcomer,
                occupant,
                reason,
            }) => {
                // The arrival half landed, so it earns its receipt exactly as a clean rotation
                // does: the newcomer is real and the user is looking at it (FIX 1). What failed
                // was parking the *previous* occupant, which says nothing about the Session that
                // just started.
                landed = Some(PaneId::new(newcomer));
                let receipt = receipt_for(effects, request, PaneId::new(newcomer));
                Executed {
                    receipt,
                    ..rotated_with_banish_failure(
                        effects, action, "started", newcomer, occupant, &reason,
                    )
                }
            }
            // The other post-arrival failure, same rule (`ADR-0017`, B7/D3).
            Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
                landed = Some(PaneId::new(newcomer));
                let (outcome, notice) =
                    arrived_unactivated(effects, action, "started", newcomer, &reason);
                Executed {
                    receipt: receipt_for(effects, request, PaneId::new(newcomer)),
                    portal: None,
                    degradations: vec![notice],
                    outcome,
                    arrived: None,
                }
            }
            Err(error) if portal_gone(&error) => {
                let (outcome, pane, unfocused) = append(effects, action, &spec);
                landed = pane;
                let (portal, clause, degradations) = adopt(effects, pane);
                let mut fallen = fell_back(effects, outcome, arrival.portal, &error);
                fallen.degradations.extend(degradations);
                fallen.degradations.extend(unfocused);
                Executed {
                    outcome: also(fallen.outcome, clause),
                    portal,
                    receipt: pane.and_then(|pane| receipt_for(effects, request, pane)),
                    degradations: fallen.degradations,
                    arrived: None,
                }
            }
            Err(error) => Executed::plain(port_failed(action, &error)),
        },
    };
    let mut executed = with_gone_folder_clause(effects, executed, request);
    // Decided last, in one place, after every arm's outcome and degradations (gone-folder clause
    // included) are built: the cast's arm reports its pane through `arrived`.
    if let Some(pane) = landed.or(executed.arrived.map(|arrival| arrival.pane)) {
        executed.arrived = Some(spawn_arrival(
            pane,
            &executed.outcome,
            &executed.degradations,
        ));
    }
    executed
}

/// [`Command::SpawnShell`]: `WezTerm`'s default program at a worktree's folder (`ADR-0031`, r2 F-8).
///
/// No Harness, no Session and **no receipt**: nothing here is a Session agentlemancer could resume, so
/// none is fabricated. A new tab is a plain spawn; the Portal choice rotates through the
/// designated Portal exactly as an arrival does, and with no valid Portal it is unavailable —
/// never silently opened somewhere else.
fn spawn_shell(effects: &Effects<'_>, action: &str, request: &ShellSpawnRequest) -> Executed {
    let spec = |placement| SpawnSpec {
        cwd: request.cwd.clone(),
        program: SpawnProgram::Default,
        placement,
    };
    match request.placement {
        ShellPlacement::NewTab => {
            let (outcome, _pane, degradations) = append(effects, action, &spec(Placement::NewTab));
            Executed {
                arrived: None,
                outcome,
                portal: None,
                degradations,
                receipt: None,
            }
        }
        ShellPlacement::Portal => {
            let (Some(portal), None) = (effects.portal.pane(), effects.portal_disqualified) else {
                return Executed::plain(ActionOutcome::Unavailable {
                    action: action.to_owned(),
                    reason: match effects.words {
                        Words::Necromancer => "no usable Portal is designated".to_owned(),
                        Words::Plain => "no usable landing pane is set".to_owned(),
                    },
                });
            };
            let arrival = PortalArrival {
                portal,
                gesture: ArrivalGesture::Portal,
            };
            match effects
                .mux
                .spawn_into_portal(&spec(Placement::SplitRight), arrival)
            {
                Ok(arrived) => rotated(effects, action, portal, arrived, "opened"),
                Err(MuxError::BanishFailedAfterArrival {
                    newcomer,
                    occupant,
                    reason,
                }) => rotated_with_banish_failure(
                    effects, action, "opened", newcomer, occupant, &reason,
                ),
                Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
                    let (outcome, notice) =
                        arrived_unactivated(effects, action, "opened", newcomer, &reason);
                    Executed {
                        arrived: None,
                        outcome,
                        portal: None,
                        degradations: vec![notice],
                        receipt: None,
                    }
                }
                Err(error) => Executed::plain(port_failed(action, &error)),
            }
        }
    }
}

/// [`Command::SpawnLanding`]: a fresh Session landing with its worktree (L7, `ADR-0044`, Rule
/// Sl) — a new tab at its folder, titled when `plan` carried a title, or a split beside one of
/// its places.
///
/// The split is the port's own `Placement::AtPane`, handed **straight to `Mux::spawn`**, never
/// through [`arrive`], whose `AtPane` is a cast with a Banish: here nothing moves and nothing is
/// parked. The outcome rule is `gentle summon`'s (`ADR-0042` R4, `crate::summon`): a spawn that did
/// not end cleanly is told from a fresh listing, an activation or a title that failed is read back
/// before it is called a fault, and a fault makes the outcome `Failed`. A split beside a place in
/// another window asks the bridge to raise it, the request carrying the newcomer, the anchor's
/// window and the words a report shows ([`RaiseAsked`]); "raised" is said by nothing — only what the
/// client's report, never a raise. No receipt: a fresh Session has no id yet.
fn spawn_landing(effects: &Effects<'_>, action: &str, request: &LandingSpawn) -> Executed {
    let Some(adapter) = effects.adapter(request.harness) else {
        return Executed::plain(no_adapter(action, request.harness));
    };
    let (placement, title) = match &request.at {
        LandingAt::NewTab { title } => (Placement::NewTab, title.as_ref()),
        LandingAt::Beside(pane) => (Placement::AtPane(pane.pane()), None),
    };
    let spec = SpawnSpec {
        cwd: request.cwd.clone(),
        program: SpawnProgram::Argv(adapter.summon_argv(None)),
        placement,
    };
    let folder = InertText::from_untrusted(&request.cwd.to_string_lossy())
        .as_str()
        .to_owned();
    let (newcomer, not_activated) = match effects.mux.spawn(&spec) {
        Ok(pane) => (pane, None),
        Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
            (PaneId::new(newcomer), Some(reason))
        }
        Err(error) => {
            let appeared = effects
                .mux
                .list_panes()
                .map(|after| crate::summon::appeared_since(&request.cwd, effects.panes, &after));
            return Executed::plain(failed(
                action,
                &crate::summon::failed_spawn_line(
                    &error,
                    &folder,
                    &appeared,
                    crate::summon::SpawnSubject::Agent,
                ),
            ));
        }
    };

    let mut faults = Vec::new();
    if let Some(reason) = not_activated
        && let Some(fault) =
            crate::summon::activation_fault(newcomer, &reason, &effects.mux.list_panes())
    {
        faults.push(fault);
    }
    if let Some(title) = title
        && let Err(error) = effects.mux.set_tab_title(newcomer, title)
    {
        let titled = effects.mux.list_panes().map(|after| {
            after.iter().any(|pane| {
                pane.pane == newcomer && pane.tab_title.as_deref() == Some(title.as_str())
            })
        });
        if let Some(fault) = crate::summon::title_fault(title, &error, &titled) {
            faults.push(fault);
        }
    }

    let outcome = landing_outcome(effects, action, request, newcomer, &faults);
    // The newcomer is real whatever followed (a fault makes the outcome `Failed`: no effect).
    let arrived = Some(spawn_arrival(newcomer, &outcome, &[]));
    Executed {
        arrived,
        ..Executed::plain(outcome)
    }
}

/// The outcome of a landing that started a pane (`ADR-0044`): the head, the raise
/// clause and the faults composed in one place. Faults make the outcome `Failed`, as `gentle summon`
/// exits 1 for them; a split beside a place in another window asks the bridge to raise it, the
/// request carrying the newcomer, the anchor's window and the words a confirmation shows.
fn landing_outcome(
    effects: &Effects<'_>,
    action: &str,
    request: &LandingSpawn,
    newcomer: PaneId,
    faults: &[String],
) -> ActionOutcome {
    let (anchor, title) = match &request.at {
        LandingAt::NewTab { title } => (None, title.as_ref()),
        LandingAt::Beside(pane) => (Some(pane.pane()), None),
    };
    let folder = InertText::from_untrusted(&request.cwd.to_string_lossy())
        .as_str()
        .to_owned();
    let verb = match effects.words {
        Words::Necromancer => "summoned",
        Words::Plain => "started",
    };
    let token = agentlemancer_agents::hook::harness_token(request.harness);
    let (place, short_place) = match (anchor, title) {
        (Some(anchor), _) => (
            format!("beside pane {} in its tab", anchor.as_u64()),
            format!("beside pane {}", anchor.as_u64()),
        ),
        (None, title) => (
            crate::summon::where_words(Landing::NewTab, title),
            title.map_or_else(
                || "a new tab".to_owned(),
                |title| format!("a new tab \"{}\"", title.as_str()),
            ),
        ),
    };
    let head = format!(
        "{verb} {token} in {folder}: pane {}, {place}",
        newcomer.as_u64()
    );
    let short_head = format!("{verb} {token}: pane {}, {short_place}", newcomer.as_u64());
    // Faults make the outcome `Failed`, as `gentle summon` exits 1 for them; a confirmation composes
    // its clause with the same faults, so it never hides one.
    let outcome_with = |full: &str, compact: &str| {
        if faults.is_empty() {
            done_tiered(
                action,
                &format!("{head}{full}"),
                &format!("{short_head}{compact}"),
            )
        } else {
            failed(
                action,
                &format!("{head}{full} — but {}", faults.join("; and ")),
            )
        }
    };
    let reach = anchor.map_or(WindowReach::Same, |anchor| window_reach(effects, anchor));
    match (reach, effects.window_raise) {
        (WindowReach::Same | WindowReach::Unknown, _) => outcome_with("", ""),
        (WindowReach::Other, WindowRaise::Unavailable) => {
            let (full, compact) = raise_clause(&RaiseTold::Unavailable);
            outcome_with(&full, &compact)
        }
        (WindowReach::Other, WindowRaise::Bridge(raise)) => {
            let asked = RaiseAsked {
                pane: newcomer,
                reported: outcome_with(
                    "; it is in another window — its client reports that pane focused",
                    "; client reports it focused",
                ),
                unreported: outcome_with(
                    "; it is in another window — its client does not report that pane focused",
                    "; client does not report it focused",
                ),
            };
            let told = match raise(&asked) {
                Ok(()) => RaiseTold::Asked,
                Err(error) => RaiseTold::Failed(inert_error(&error)),
            };
            let (full, compact) = raise_clause(&told);
            outcome_with(&full, &compact)
        }
    }
}

/// What became of the request to raise a landing's other window (`ADR-0036`, `ADR-0044`): the
/// bridge cannot, was asked, or the request could not be written. Never "raised": nothing the cockpit can read says
/// that (`ADR-0038`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RaiseTold {
    /// No installed bridge raises windows, or there is no terminal to ask through.
    Unavailable,
    /// The request was written; what the client reports of it is read later.
    Asked,
    /// The request could not be written; the inert reason.
    Failed(String),
}

/// The clause a landing's outcome (and a Spell's `summon` Step) adds for a newcomer in another
/// window: the full words and the compact ones.
pub(crate) fn raise_clause(told: &RaiseTold) -> (String, String) {
    match told {
        RaiseTold::Unavailable => (
            "; it is in another window, which agentlemancer cannot raise — `gentle integration install \
             wezterm` lets it"
                .to_owned(),
            " — in another window; `gentle integration install wezterm`".to_owned(),
        ),
        RaiseTold::Asked => (
            "; it is in another window — asked WezTerm to raise that window".to_owned(),
            "; asked WezTerm to raise its window".to_owned(),
        ),
        RaiseTold::Failed(reason) => (
            format!(
                "; it is in another window — asking WezTerm to raise that window failed: {reason}"
            ),
            "; raising its window failed".to_owned(),
        ),
    }
}

/// Appends the **gone-folder clause** to a spawn's outcome, when this spawn opened a Session
/// somewhere other than the folder it remembers (`ADR-0017`, B6).
///
/// The single site, wrapped around every arrival arm at once: `ADR-0017`'s rule is that the
/// notice is delivered *at Resurrect*, so a come-here, a `t`, a Portal rotation and a cast must
/// all say it. Only [`SpawnRequest::gone_folder`] decides whether there is anything to say, and
/// `plan` is the only thing that fills it.
///
/// Silent on a failed outcome, by [`also_owned`]'s own rule: a Session that did not open has not
/// adopted a folder, and saying it had would be a claim about something that did not happen.
fn with_gone_folder_clause(
    effects: &Effects<'_>,
    executed: Executed,
    request: &SpawnRequest,
) -> Executed {
    let Some(gone) = &request.gone_folder else {
        return executed;
    };
    Executed {
        outcome: also_owned(
            executed.outcome,
            &gone_folder_clause(effects, request.harness, gone, &request.cwd),
        ),
        ..executed
    }
}

/// The plain, non-rotating spawn: whatever `Placement` `plan` decided, at the mux.
///
/// Returns the pane the mux minted alongside the outcome, `None` when nothing was placed. Both
/// things that happen after a successful arrival need it and neither may re-derive it: the
/// [`SpawnReceipt`] this spawn earns, and auto-designation of the newcomer as the Portal
/// (`ADR-0007`). A pane id the mux answered with is the only honest source for either — a later
/// pane listing could name a pane somebody else opened in the meantime.
fn append(
    effects: &Effects<'_>,
    action: &str,
    spec: &SpawnSpec,
) -> (ActionOutcome, Option<PaneId>, Vec<Notice>) {
    match effects.mux.spawn(spec) {
        Ok(pane) => (
            done(action, &format!("started in pane {}", pane.as_u64())),
            Some(pane),
            Vec::new(),
        ),
        // **The pane is real; only focusing it failed** (`ADR-0017`, B7/D3). Reported through
        // [`arrived_unactivated`] — a `Done` plus a notice, never a flat failure — *and* handed
        // back, so the caller mints the receipt a started process has earned. Answering `None`
        // here is what let a retry mint the Contested shape.
        Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
            let (outcome, notice) =
                arrived_unactivated(effects, action, "started", newcomer, &reason);
            (outcome, Some(PaneId::new(newcomer)), vec![notice])
        }
        Err(error) => (port_failed(action, &error), None, Vec::new()),
    }
}

/// The [`SpawnReceipt`] a successful spawn earns, or `None` for a fresh Session.
///
/// The single place a receipt is minted, called only from the arms that read the mux's `Ok`
/// (`ADR-0007`'s one-outcome invariant). `SpawnRequest::resumed_card` is what makes it `None` for
/// Summon: a fresh Session has no id yet, so there is no Card to hang a receipt on.
fn receipt_for(
    effects: &Effects<'_>,
    request: &SpawnRequest,
    pane: PaneId,
) -> Option<SpawnReceipt> {
    request.resumed_card().map(|card| SpawnReceipt {
        card,
        pane,
        at: effects.now,
    })
}

/// Call's effect: a move, rotated through the Portal or placed as `plan` decided.
#[expect(clippy::too_many_lines, reason = "one arm per way a move can land")]
fn move_pane(
    effects: &Effects<'_>,
    action: &str,
    pane: &VerifiedPane,
    placement: Placement,
) -> Executed {
    let arrival = match arrival_of(effects, placement) {
        Arrival::Plain => {
            let (outcome, _placed, degradations) = moved_plainly(effects, action, pane, placement);
            return Executed {
                arrived: None,
                outcome,
                portal: None,
                degradations,
                receipt: None,
            };
        }
        Arrival::NoPortal => {
            let (outcome, placed, unfocused) = moved_plainly(effects, action, pane, placement);
            let (portal, clause, mut degradations) = adopt(effects, placed);
            degradations.extend(unfocused);
            if portal.is_none() {
                degradations.insert(0, no_portal_designated_notice(effects.words));
            }
            return Executed {
                arrived: None,
                outcome: also(outcome, clause),
                portal,
                degradations,
                receipt: None,
            };
        }
        Arrival::Disqualified(reason) => {
            let (outcome, placed, unfocused) = moved_plainly(effects, action, pane, placement);
            let (portal, clause, mut degradations) = adopt(effects, placed);
            degradations.extend(unfocused);
            degradations.insert(0, disqualified_portal_notice(reason, effects.words));
            return Executed {
                arrived: None,
                outcome: also(outcome, clause),
                portal,
                degradations,
                receipt: None,
            };
        }
        Arrival::Cast(arrival) => {
            // The move half of a cast, with the same one-outcome invariant and the same absence
            // of a fallback arm as the spawn half above.
            return match effects.mux.move_pane_into_portal(pane, arrival) {
                Ok(arrived) => cast_moved(effects, action, arrival.portal, &arrived),
                Err(MuxError::BanishFailedAfterArrival {
                    newcomer,
                    occupant,
                    reason,
                }) => Executed {
                    portal: None,
                    ..rotated_with_banish_failure(
                        effects, action, "moved", newcomer, occupant, &reason,
                    )
                },
                // **The pane has already moved, and the occupant is already Banished**
                // (`ADR-0017`, D3). A flat failure here lied about both, and — because
                // `UiState::settle_cast` reads the batch's failures — kept the Session armed,
                // inviting a *second* cast of a Session that had already moved.
                Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
                    let (outcome, notice) =
                        arrived_unactivated(effects, action, "moved", newcomer, &reason);
                    Executed {
                        arrived: None,
                        outcome,
                        portal: None,
                        degradations: vec![notice],
                        receipt: None,
                    }
                }
                Err(error) => Executed::plain(port_failed(action, &error)),
            };
        }
        Arrival::Rotate(arrival) => arrival,
    };
    match effects.mux.move_pane_into_portal(pane, arrival) {
        Ok(arrived) => rotated(effects, action, arrival.portal, arrived, "moved"),
        Err(MuxError::BanishFailedAfterArrival {
            newcomer,
            occupant,
            reason,
        }) => rotated_with_banish_failure(effects, action, "moved", newcomer, occupant, &reason),
        Err(error) if portal_gone(&error) => {
            let (outcome, placed, unfocused) = moved_plainly(effects, action, pane, placement);
            let (portal, clause, degradations) = adopt(effects, placed);
            let mut fallen = fell_back(effects, outcome, arrival.portal, &error);
            fallen.degradations.extend(degradations);
            fallen.degradations.extend(unfocused);
            Executed {
                arrived: None,
                outcome: also(fallen.outcome, clause),
                portal,
                receipt: None,
                degradations: fallen.degradations,
            }
        }
        // The same post-arrival rule the spawn half keeps (`ADR-0017`, D3).
        Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
            let (outcome, notice) =
                arrived_unactivated(effects, action, "moved", newcomer, &reason);
            Executed {
                arrived: None,
                outcome,
                portal: None,
                degradations: vec![notice],
                receipt: None,
            }
        }
        Err(error) => Executed::plain(port_failed(action, &error)),
    }
}

/// The plain, non-rotating move.
///
/// Returns the pane that landed, `None` when the move failed — [`append`]'s contract, for the
/// same reason. A move keeps the pane's id (that is what makes it a move and not a re-spawn), so
/// the pane that arrived is the pane that was asked for.
fn moved_plainly(
    effects: &Effects<'_>,
    action: &str,
    pane: &VerifiedPane,
    placement: Placement,
) -> (ActionOutcome, Option<PaneId>, Vec<Notice>) {
    match effects.mux.move_pane(pane, placement) {
        Ok(()) => (
            done_tiered(
                action,
                &format!(
                    "{} moved {}",
                    describe(effects, pane.pane()),
                    placement_summary(placement)
                ),
                &format!(
                    "{} moved {}",
                    agentlemancer_ui::bare_pane(pane.pane()),
                    placement_summary(placement)
                ),
            ),
            Some(pane.pane()),
            Vec::new(),
        ),
        // The pane moved; only focusing it failed (`ADR-0017`, D3). Reported as the move it was,
        // with the notice carrying what did not happen.
        Err(MuxError::ArrivedButNotActivated { newcomer, reason }) => {
            let (outcome, notice) =
                arrived_unactivated(effects, action, "moved", newcomer, &reason);
            (outcome, Some(PaneId::new(newcomer)), vec![notice])
        }
        Err(error) => (port_failed(action, &error), None, Vec::new()),
    }
}

/// What one arrival is, once the config and the remembered Portal have both been consulted.
///
/// Three answers, not two, because "there is no Portal designated" is a *degradation* the user must
/// be told about, while "this is not a Portal arrival at all" is entirely ordinary. Collapsing
/// them into one `None` is exactly how the mode would silently stop working.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arrival {
    /// Place it where `plan` decided: the user is on `append-right`, or pressed `t`/`w`, which
    /// say "send it somewhere" outright and which no mode reinterprets (`ADR-0005`).
    Plain,
    /// Rotate it through the Portal.
    Rotate(PortalArrival),
    /// **A cast** (`ADR-0017`): rotate it through a pane the user pointed at, one shot. The mux
    /// choreography is byte-identical to [`Self::Rotate`]'s — that is the whole design — and the
    /// two are distinct here for the two things that differ afterwards: a cast **writes no
    /// sidecar** (pointing at a pane once is not designating it), and it says so in its own
    /// words rather than the Portal's.
    Cast(PortalArrival),
    /// The mode is `portal` but no Portal has been designated: append at the right edge for
    /// this arrival, and say so with the remedy ([`no_portal_designated_notice`]).
    NoPortal,
    /// The mode is `portal`, a Portal **is** designated, but the shell refused to hand it to
    /// the mux at all (FIX 5/6, [`PortalDisqualification`]): append at the right edge, and say
    /// exactly why.
    Disqualified(PortalDisqualification),
}

/// Which of the four this arrival is.
fn arrival_of(effects: &Effects<'_>, decided: Placement) -> Arrival {
    // **A cast rotates, always** (`ADR-0017`), before `[arrivals] mode` is even consulted: the
    // user pointed at a pane, and "the arrival takes that pane's spot, the occupant is Banished"
    // is what pointing at it *means*. Reading the mode here would make a cast do two different
    // things on two machines for a reason the user never expressed. It is one-shot and changes
    // no sidecar — `Executed::portal` stays `None` on this path, which is what
    // `cast_rotated` is for.
    if let Placement::AtPane(target) = decided {
        return Arrival::Cast(PortalArrival {
            portal: target,
            gesture: ArrivalGesture::Cast,
        });
    }
    if !rotates(effects.config, decided) {
        return Arrival::Plain;
    }
    match (effects.portal.pane(), effects.portal_disqualified) {
        (Some(_), Some(reason)) => Arrival::Disqualified(reason),
        (Some(pane), None) => Arrival::Rotate(PortalArrival {
            portal: pane,
            gesture: ArrivalGesture::Portal,
        }),
        (None, _) => Arrival::NoPortal,
    }
}

/// Whether this arrival is a Portal rotation at all.
///
/// Exhaustive on both enums, no `_` arm: a new [`ArrivalMode`] must decide what it does with
/// every `Placement`, and a new `Placement` must decide whether the Portal applies to it.
const fn rotates(config: &Config, decided: Placement) -> bool {
    match config.arrivals.mode {
        ArrivalMode::AppendRight => false,
        ArrivalMode::Portal => match decided {
            // The default arrival — the one the mode is about.
            Placement::SplitRight => true,
            // "Send it somewhere" is the user overriding the mode for this one arrival — and a
            // cast, which never reaches here at all (`arrival_of` answers `AtPane` before
            // consulting the mode) but whose honest answer to *is this a **Portal** rotation* is
            // the same `false`: a cast rotates through a pane the user pointed at, which is not
            // the Portal and never becomes it.
            Placement::NewTab | Placement::NewWindow | Placement::AtPane(_) => false,
        },
    }
}

/// Whether a failed rotation failed *because the designated Portal pane is not there* — the one
/// error the caller answers by falling back to appending at the right edge.
///
/// Structural, on the variant, never on the message (PRINCIPLES.md "Errors"):
/// `MoveTargetUnresolved` is what `Mux::spawn_into_portal` documents for exactly that case, and it
/// is raised before anything at all has been done. Every other error means the mux was reached
/// and something else went wrong, which is reported rather than worked around — retrying an
/// arrival that may have half-happened would be the guess this project does not make.
///
/// `BanishFailedAfterArrival` is **never** this case, and cannot be made to look like it: it is a
/// distinct variant precisely so that the newcomer already sitting in the Portal can never be
/// mistaken for "nothing was attempted" and spawned or moved a second time (FIX 1). Callers must
/// match it before calling `portal_gone` at all — see [`spawn`] and [`move_pane`].
const fn portal_gone(error: &MuxError) -> bool {
    match error {
        MuxError::MoveTargetUnresolved { .. } => true,
        MuxError::Unavailable { .. }
        | MuxError::Timeout { .. }
        | MuxError::CommandFailed { .. }
        | MuxError::Unparseable { .. }
        | MuxError::MoveWithinOneTab { .. }
        | MuxError::BanishFailedAfterArrival { .. }
        // Also never this case, and for `BanishFailedAfterArrival`'s reason: the arrival landed
        // (`ADR-0017`, B7). Falling back would place it a second time.
        | MuxError::ArrivedButNotActivated { .. }
        // `ADR-0010`: the argv could not be composed for the login shell, which the *fallback*
        // path would compose exactly the same way. Falling back would be trying the identical
        // refusal in a different pane.
        | MuxError::ArgvUnquotable { .. } => false,
    }
}

/// A rotation that landed: the outcome the user reads, and everything the shell must remember.
///
/// `arrived.portal_tty`/`portal_cwd` become the new witness (FIX 3): the newcomer is now the Portal's
/// occupant, and this mux call is itself the fresh observation that witnesses it — exactly the
/// same standing an explicit `gentle portal`/picker designation has, and the only way a *second*
/// rotation later this run can still validate against the newcomer rather than immediately
/// treating its own predecessor's landing as "no witness, no Portal".
/// Resurrect's half of a **cast**: the spawn, rotated through the pane the user pointed at.
///
/// **The one-outcome invariant** (`ADR-0017`): a cast either completed at the target or nothing
/// moved and a refusal is drawn. There is deliberately **no fallback arm** here — unlike the
/// Portal's, which appends at the right edge when its pane is gone — because a cast is *a
/// destination the user pointed at*, and landing somewhere else would be agentlemancer choosing a place
/// nobody asked for. `MoveTargetUnresolved` is raised before anything is attempted
/// ([`Mux::spawn_into_portal`]'s own contract), so a vanished target costs nothing but the
/// refusal.
fn cast_spawn(
    effects: &Effects<'_>,
    action: &str,
    request: &SpawnRequest,
    spec: &SpawnSpec,
    arrival: PortalArrival,
) -> Executed {
    match effects.mux.spawn_into_portal(spec, arrival) {
        Ok(arrived) => {
            let receipt = receipt_for(effects, request, arrived.portal);
            Executed {
                receipt,
                arrived: Some(SpawnArrival {
                    pane: arrived.portal,
                    clean: false,
                }),
                ..cast_rotated(effects, action, arrival.portal, &arrived)
            }
        }
        Err(MuxError::BanishFailedAfterArrival {
            newcomer,
            occupant,
            reason,
        }) => {
            // The arrival half landed, so it earns its receipt exactly as a clean rotation does
            // (FIX 1). What failed was parking the previous occupant, which says nothing about
            // the Session that just started — and nothing about the Portal either, which a cast
            // never writes.
            let receipt = receipt_for(effects, request, PaneId::new(newcomer));
            Executed {
                receipt,
                portal: None,
                arrived: Some(SpawnArrival {
                    pane: PaneId::new(newcomer),
                    clean: false,
                }),
                ..rotated_with_banish_failure(
                    effects, action, "started", newcomer, occupant, &reason,
                )
            }
        }
        Err(error) => Executed::plain(port_failed(action, &error)),
    }
}

/// A completed **cast**: what happened, in the cast's own words, and **no sidecar** (`ADR-0017`).
///
/// `portal: None` is the load-bearing half. [`rotated`] returns `Some`, which is how the Portal
/// remembers where its own arrivals land; a cast must not, because pointing at a pane once is not
/// designating it, and a user who cast a Session at their editor's neighbour would otherwise find
/// every later arrival landing there too.
///
/// The **gone-folder clause** is not here: it is [`with_gone_folder_clause`]'s, wrapped around
/// every arrival arm at once (`ADR-0017`, B6). It lived here first, which made it true of a cast
/// and silently false of every other way a Session can be Resurrected.
fn cast_rotated(
    effects: &Effects<'_>,
    action: &str,
    displaced_pane: PaneId,
    arrived: &PortalArrived,
) -> Executed {
    cast_landed(effects, action, displaced_pane, arrived, "started")
}

/// A completed **cast** of a living Session's pane — the Call half, which opens no folder and so
/// carries no gone-folder clause.
fn cast_moved(
    effects: &Effects<'_>,
    action: &str,
    displaced_pane: PaneId,
    arrived: &PortalArrived,
) -> Executed {
    cast_landed(effects, action, displaced_pane, arrived, "moved")
}

/// The sentence both halves of a completed cast share.
fn cast_landed(
    effects: &Effects<'_>,
    action: &str,
    displaced_pane: PaneId,
    arrived: &PortalArrived,
    verb: &str,
) -> Executed {
    let displaced = displaced(effects, displaced_pane);
    Executed {
        arrived: None,
        outcome: done_tiered(
            action,
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} in {}; the {displaced} that was there is in the Shadowrealm, still \
                     running",
                    describe(effects, arrived.portal)
                ),
                Words::Plain => format!(
                    "{verb} in {}; the {displaced} that was there is parked, still running",
                    describe(effects, arrived.portal)
                ),
            },
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} into {}; the {displaced} there is in the Shadowrealm, still running",
                    agentlemancer_ui::bare_pane(arrived.portal)
                ),
                Words::Plain => format!(
                    "{verb} into {}; the {displaced} there is parked, still running",
                    agentlemancer_ui::bare_pane(arrived.portal)
                ),
            },
        ),
        // **No sidecar.** See this function's caller's own doc.
        portal: None,
        degradations: Vec::new(),
        receipt: None,
    }
}

/// The clause a Resurrect adds when the Session's own folder is gone — **split-light**, one fact
/// and two sentences (`ADR-0017`, probed empirically 2026-08-15).
///
/// - **Claude Code** resumes into its launch cwd (machine-wide id lookup since 2.1.223), so the
///   folder this spawn opened in becomes the Session's *new home*, and the clause names it. That
///   is a change to the user's own data, made because they pointed at a pane, and it is said out
///   loud rather than discovered later.
/// - **opencode**'s stored `directory` governs absolutely — the probe had the agent itself run
///   `pwd` from a different launch directory and it printed the stored one — so the launch cwd is
///   irrelevant and the Session opens **read-only**: the TUI shows history, and every prompt fails
///   at `SystemPrompt.environment` until the folder is restored or the Session re-homed. The clause
///   names opencode's own remedies, because agentlemancer performs none of them.
///
/// A **footer clause, never a popup**: a confirmation dialog is for a decision, and this is news
/// about something that has already happened correctly. Tiered, so the remedy survives
/// `MIN_WIDTH` (`ADR-0007`'s remedy-first budget).
fn gone_folder_clause(
    effects: &Effects<'_>,
    harness: HarnessKind,
    gone: &std::path::Path,
    opened_in: &std::path::Path,
) -> OwnedClause {
    let gone = gone.display();
    let opened_in = opened_in.display();
    match (harness, effects.words) {
        (HarnessKind::ClaudeCode | HarnessKind::Omp, Words::Necromancer) => OwnedClause {
            full: format!("{gone} is gone, so this Session's home is now {opened_in}"),
            compact: format!("home is now {opened_in}"),
        },
        (HarnessKind::ClaudeCode | HarnessKind::Omp, Words::Plain) => OwnedClause {
            full: format!("{gone} is gone, so this session's folder is now {opened_in}"),
            compact: format!("folder is now {opened_in}"),
        },
        // Dated and versioned on purpose: upstream PR #41190 ("tolerate missing directories") may
        // make these Sessions fully work, and this sentence must be re-verified rather than
        // inherited when it does.
        (HarnessKind::Opencode, Words::Necromancer) => OwnedClause {
            full: format!(
                "{gone} is gone and opencode keeps its own folder, so this Session opened \
                 read-only — restore it, or use opencode's /move or export+import"
            ),
            compact: "read-only: its folder is gone; /move or export+import".to_owned(),
        },
        (HarnessKind::Opencode, Words::Plain) => OwnedClause {
            full: format!(
                "{gone} is gone and opencode keeps its own folder, so this session opened \
                 read-only — restore it, or use opencode's /move or export+import"
            ),
            compact: "read-only: its folder is gone; /move or export+import".to_owned(),
        },
    }
}

fn rotated(
    effects: &Effects<'_>,
    action: &str,
    displaced_pane: PaneId,
    arrived: PortalArrived,
    verb: &str,
) -> Executed {
    let displaced = displaced(effects, displaced_pane);
    Executed {
        arrived: None,
        // The Shadowrealm clause is the *news*: whatever the user was not looking at just moved
        // out of sight, and "still running" is the reassurance that makes that acceptable rather
        // than alarming. So the pane description is what the compact tier spends (`ADR-0007`).
        outcome: done_tiered(
            action,
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} in the Portal ({}); the {displaced} that was there is in the \
                     Shadowrealm, still running",
                    describe(effects, arrived.portal)
                ),
                Words::Plain => format!(
                    "{verb} in the landing pane ({}); the {displaced} that was there is \
                     parked, still running",
                    describe(effects, arrived.portal)
                ),
            },
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} into {}; the {displaced} there is in the Shadowrealm, still running",
                    agentlemancer_ui::bare_pane(arrived.portal)
                ),
                Words::Plain => format!(
                    "{verb} into {}; the {displaced} there is parked, still running",
                    agentlemancer_ui::bare_pane(arrived.portal)
                ),
            },
        ),
        portal: Some(Portal {
            pane: Some(arrived.portal),
            witness: Some(crate::sidecar::PortalWitness {
                tty: arrived.portal_tty,
                cwd: arrived.portal_cwd,
            }),
        }),
        degradations: Vec::new(),
        // Filled by the caller, which knows whether this arrival was a resume: this function only
        // knows a rotation landed.
        receipt: None,
    }
}

/// A rotation whose arrival half landed but whose banish half failed (FIX 1,
/// `MuxError::BanishFailedAfterArrival`): reported as the arrival's own **success** — the newcomer
/// is real, and the user is looking at it — with a degradation notice naming both panes and what
/// to check, never as [`ActionOutcome::Failed`], which would hide that a pane was already
/// created or moved and invite a caller to retry into an already-occupied Portal.
///
/// Nothing about the Shadowrealm is remembered any more (`ADR-0009`'s 2026-08-10 addendum), so
/// there is nothing here to forget: the next tick's own observation is the whole story, whatever
/// this failure left the previous occupant's pane sitting in. The Portal itself is not in
/// question — the newcomer already occupies it — so `portal.pane` is set unconditionally.
fn rotated_with_banish_failure(
    effects: &Effects<'_>,
    action: &str,
    verb: &str,
    newcomer: u64,
    occupant: u64,
    reason: &str,
) -> Executed {
    let newcomer_pane = PaneId::new(newcomer);
    let occupant_pane = PaneId::new(occupant);
    let occupant_described = describe(effects, occupant_pane);
    // The same noun rule the flash follows ([`displaced`]): the pane that could not be parked is
    // just as often a shell the user designated as it is a Session.
    let displaced = displaced(effects, occupant_pane);
    // The mux's own words (`wezterm cli`'s stderr), minted where they meet this prose (`ADR-0026`).
    let reason = InertText::from_untrusted(reason);
    let reason = reason.as_str();
    Executed {
        arrived: None,
        outcome: done_tiered(
            action,
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} in the Portal ({})",
                    describe(effects, newcomer_pane)
                ),
                Words::Plain => format!(
                    "{verb} in the landing pane ({})",
                    describe(effects, newcomer_pane)
                ),
            },
            &match effects.words {
                Words::Necromancer => format!(
                    "{verb} in the Portal ({})",
                    agentlemancer_ui::bare_pane(newcomer_pane)
                ),
                Words::Plain => format!(
                    "{verb} in the landing pane ({})",
                    agentlemancer_ui::bare_pane(newcomer_pane)
                ),
            },
        ),
        portal: Some(Portal {
            pane: Some(newcomer_pane),
            // No witness (FIX 3): this troubled a rotation already, so the next one is left to
            // re-confirm rather than trust a landing this call itself could not fully vouch for.
            // The visible cost is exactly `no_portal_designated_notice`'s remedy — `gentle portal` again,
            // or `p` — on the *next* arrival only, never a silent misfire.
            witness: None,
        }),
        degradations: vec![Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Mux,
            // Names no domain word ("park" is ordinary English here, not `Term::Banish`, which
            // has no rendered site — `ADR-0015`'s honest negative), so it is the same sentence in
            // both vocabularies.
            summary: "arrived, but could not park the previous occupant".to_owned(),
            detail: format!(
                "{} is now in the Portal; the {displaced} that was there before \
                 ({occupant_described}) could not be moved to the Shadowrealm: {reason}; it is \
                 still running, wherever it landed — check {occupant_described} and move it to \
                 the Shadowrealm yourself if it did not get there, or designate a Portal again \
                 with `gentle portal` in the pane you want, or press `p` in the sidebar",
                describe(effects, newcomer_pane)
            ),
        }],
        // Filled by the caller: the arrival half landed, and whether it was a resume is the
        // caller's fact, not this function's.
        receipt: None,
    }
}

/// The arrival **landed** and only the focus-follow failed (`ADR-0017`, B7/D3) — reported the way
/// [`rotated_with_banish_failure`] reports its own half-failure, and for the same reason.
///
/// A `Done` outcome plus a degradation notice, never a flat `Failed`. Three things turn on it:
///
/// - **What happened is what is said.** The pane is there; for a Call it has *moved*, and for a
///   cast its occupant has already been Banished. Reporting that as a failure is a lie about the
///   world in the direction that matters most.
/// - **The arming settles as landed** (`UiState::settle_cast`, which reads
///   [`Batch::failures`]). A flat failure kept the Session armed and invited a *second* cast of a
///   Session that had already moved.
/// - **Nothing is silent.** The notice carries what failed, verbatim, and the remedy is the one
///   the user can act on: the pane is right there, and focusing it is one keystroke.
///
/// Whole sentences per vocabulary (`ADR-0015`), which is what D8(a) required of the prose this
/// replaces — it read `"started in pane {n}, but focusing it failed: {reason}"` in both.
fn arrived_unactivated(
    effects: &Effects<'_>,
    action: &str,
    verb: &str,
    newcomer: u64,
    reason: &str,
) -> (ActionOutcome, Notice) {
    let pane = PaneId::new(newcomer);
    // **The same sentence in both vocabularies, on purpose** — the shape `Term::pair` already
    // takes for `detached`/`contested`: these are plain English words for a plain English fact,
    // and a synonym invented only to make the other column look busy would be a worse word chosen
    // for a worse reason (`ADR-0015`). Note what is *not* in them: "focus" is on CONTEXT.md's
    // Avoid list for Jump, so neither column uses it about the user's own attention. What failed
    // is the mux call; what the user is told is that they were not taken there.
    //
    // The **detail** below is a different matter and does branch: its remedy names Jump, which is
    // a domain word with two spellings.
    let outcome = done_tiered(
        action,
        &format!(
            "{verb} in {}, but you were not taken there",
            describe(effects, pane)
        ),
        &format!(
            "{verb} in {}, you were not taken there",
            agentlemancer_ui::bare_pane(pane)
        ),
    );
    // The mux's own words (`wezterm cli`'s stderr), minted where they meet this prose (`ADR-0026`).
    let reason = InertText::from_untrusted(reason);
    let reason = reason.as_str();
    let notice = Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: "arrived, but you were not taken there".to_owned(),
        detail: match effects.words {
            Words::Necromancer => format!(
                "{} is there and running; asking the mux to activate it failed: {reason}; \
                 go to it yourself, or Jump to its Card",
                describe(effects, pane)
            ),
            Words::Plain => format!(
                "{} is there and running; asking the mux to activate it failed: {reason}; \
                 go to it yourself, or use its row to go there",
                describe(effects, pane)
            ),
        },
    };
    (outcome, notice)
}

/// A rotation that could not happen because the designated Portal pane is gone: the arrival
/// happened at the right edge instead, and the user is told so, with the remedy.
///
/// The remembered Portal is **not** cleared here. Forgetting it would be a second guess on top of
/// the first: the pane may be gone because `WezTerm` restarted, in which case the next `gentle portal`
/// is the honest fix, and quietly emptying the sidecar would hide that a Portal was ever
/// designated.
fn fell_back(
    effects: &Effects<'_>,
    outcome: ActionOutcome,
    portal: PaneId,
    error: &MuxError,
) -> Executed {
    // The mux's own words, minted where they meet this prose (`ADR-0026`).
    let error = inert_error(error);
    Executed {
        arrived: None,
        outcome,
        portal: None,
        degradations: vec![Notice {
            severity: NoticeSeverity::Degraded,
            scope: NoticeScope::Mux,
            summary: match effects.words {
                Words::Necromancer => "Portal unavailable",
                Words::Plain => "landing pane unavailable",
            }
            .to_owned(),
            detail: match effects.words {
                Words::Necromancer => format!(
                    "expected the designated Portal {} to still be there, found: {error}; this \
                     arrival was appended at the right edge instead — designate a Portal again \
                     with `gentle portal` in the pane you want, or press `p` in the sidebar",
                    describe(effects, portal)
                ),
                Words::Plain => format!(
                    "expected the designated landing pane {} to still be there, found: {error}; \
                     this arrival was appended at the right edge instead — designate a landing \
                     pane again with `gentle portal` in the pane you want, or press `p` in the \
                     sidebar",
                    describe(effects, portal)
                ),
            },
        }],
        // Filled by the caller, which knows whether the fallback placement it just performed was
        // a resume and which pane it landed in.
        receipt: None,
    }
}

/// The notice for a Portal arrival with no Portal designated at all.
///
/// Its own function, and reachable from `crate::doctor`, because "there is no Portal" is not a mux
/// failure: nothing was attempted, so there is no `MuxError` to quote — only a setup step the user
/// has not taken yet (Fail at Install Time, applied to a mode rather than an install). `doctor`
/// prints this same wording for the same situation, from here, so the two cannot drift.
#[must_use]
pub fn no_portal_designated_notice(words: Words) -> Notice {
    Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: match words {
            Words::Necromancer => "no Portal designated",
            Words::Plain => "no landing pane designated",
        }
        .to_owned(),
        detail: match words {
            Words::Necromancer => {
                "`arrivals.mode = \"portal\"` is set, but no pane has been \
                 designated as the Portal, so arrivals are being appended at the right edge \
                 instead — run `gentle portal` in the pane you want, or press `p` in the sidebar to \
                 pick one"
            }
            Words::Plain => {
                "`arrivals.mode = \"portal\"` is set, but no pane has been \
                 designated as the landing pane, so arrivals are being appended at the right \
                 edge instead — run `gentle portal` in the pane you want, or press `p` in the \
                 sidebar to pick one"
            }
        }
        .to_owned(),
    }
}

/// The notice for a Portal arrival whose designated Portal was refused before anything was
/// attempted (FIX 5/6, [`PortalDisqualification`]).
fn disqualified_portal_notice(reason: PortalDisqualification, words: Words) -> Notice {
    Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: match words {
            Words::Necromancer => "Portal refused",
            Words::Plain => "landing pane refused",
        }
        .to_owned(),
        detail: reason.detail(words).to_owned(),
    }
}

/// Writes the new title through to the owning harness's own store.
///
/// Every failure here — including "this harness has no native rename" — is reported as the
/// action's outcome and changes nothing about the local alias, which `plan` already recorded in
/// the `SaveTracking` that precedes this command. That is why a failure is honest rather than
/// alarming: the rename the user asked for *did* happen in agentlemancer.
///
/// `RenameNative` is always the last command in a Rename's batch (`core::plan::plan_rename`), so
/// its outcome is what [`Batch::surfaced`] shows on an all-success run — the flash a rename ever
/// gets. The success summary names the new title itself, first, rather than only naming the
/// harness that got the write-through: a flash that says "claude-code updated too" and nothing
/// else confirms that *something* happened without confirming *what*, which is exactly the gap
/// that once let a mistyped rename go unnoticed.
fn rename_native(effects: &Effects<'_>, action: &str, card: &CardId, title: &str) -> ActionOutcome {
    let Some(adapter) = effects.adapter(card.harness) else {
        return no_adapter(action, card.harness);
    };
    match adapter.rename_session(&card.session, title) {
        Ok(()) => done(
            action,
            &format!("\"{title}\" — {} updated too", card.harness.wire_name()),
        ),
        Err(error) => port_failed(action, &error),
    }
}

/// Where a placement puts a pane, in the words an outcome line has room for.
///
/// Exhaustive, no `_` arm: a new placement must be given a phrasing before it compiles, so an
/// arrival can never be reported as having landed somewhere it did not.
const fn placement_summary(placement: Placement) -> &'static str {
    match placement {
        Placement::SplitRight => "here",
        Placement::NewTab => "to a new tab",
        Placement::NewWindow => "to a new window",
        // No pane id: this string is a *clause* inside an outcome line that already names the
        // landing pane in full through `describe`, and repeating the id would spend the compact
        // tier's budget saying one thing twice (`ADR-0007`).
        Placement::AtPane(_) => "there",
    }
}

/// The outcome for a harness this build has no adapter for.
fn no_adapter(action: &str, harness: HarnessKind) -> ActionOutcome {
    failed(
        action,
        &format!(
            "no adapter for {} is wired into this agentlemancer: expected one of the supported \
             Harnesses, found none for that harness",
            harness.wire_name()
        ),
    )
}

/// Whether a *witness-confirmed* Portal pane must still be refused before the mux ever sees it
/// (FIX 5's defense in depth, FIX 6) — checked against `own_pane` and, using `panes`, against
/// whether the Portal itself already sits in the Shadowrealm.
///
/// Takes the bare candidate pane rather than a whole [`Portal`] or [`ValidatedPortal`]: this
/// gate's only input is *which pane*, and it has two callers with two different reasons to
/// already hold one — the shell hands in a [`ValidatedPortal::pane`], already confirmed against
/// this tick's own observations (`crate::portal::validate_portal`); [`auto_designate`] hands in a
/// pane it is *about* to designate, before any witness has been recorded for it at all. A
/// `&Portal`/`&ValidatedPortal` parameter would have forced one of those two shapes on the other
/// caller for no reason this gate needs — it never reads a witness, only a pane id.
///
/// **Amended `ADR-0009` (2026-08-10 addendum).** The Shadowrealm check used to compare `panes`
/// against a remembered tab id on `portal`. Nothing is remembered any more: it reads `panes`'
/// `workspace` field directly, exactly as `core::reconcile`'s Rule W does.
///
/// Lives here rather than in `crate::run` because it now has **two** callers — the shell, before
/// it hands a Portal to an arrival, and [`auto_designate`], before it lets an arrival *become* the
/// Portal (`ADR-0007`'s third exclusion layer). Two callers, one rule, and no second spelling of it.
#[must_use]
pub fn disqualification(
    candidate: Option<PaneId>,
    own_pane: Option<PaneId>,
    panes: &[PaneObservation],
) -> Option<PortalDisqualification> {
    let designated = candidate?;
    if Some(designated) == own_pane {
        return Some(PortalDisqualification::OwnPane);
    }
    let in_shadowrealm = panes.iter().any(|pane| {
        pane.pane == designated
            && pane.workspace == agentlemancer_core::ports::SHADOWREALM_WORKSPACE
    });
    in_shadowrealm.then_some(PortalDisqualification::InShadowrealm)
}

/// What [`auto_designate`] decided about the pane an arrival just landed in.
///
/// Two answers, never a silent third: either the pane becomes the Portal, or it does not and
/// the user is told why (No Silent Failures — a mode that quietly stops adopting arrivals is the
/// same defect `Arrival::NoPortal` exists to make visible).
#[derive(Debug, Clone, PartialEq, Eq)]
enum Designation {
    /// The pane is the Portal from now on. The whole [`Portal`] to persist, witnessed.
    Adopted(Box<Portal>),
    /// It is not, and this says why.
    Declined(Notice),
}

/// The Portal a **non-rotating Portal arrival** earns: the pane it just landed in
/// (`ADR-0007`, "a Portal arrival that finds no valid Portal becomes the Portal").
///
/// Called only from the three arms that append at the right edge *while* `arrivals.mode` is
/// `portal` — no Portal designated, the designation disqualified, or the designated pane gone —
/// and only with a pane the mux confirmed it placed. Never from `append-right` mode, and never
/// from `t`/`w`, which are the user overriding the mode for one arrival.
///
/// **One outcome: designation happens iff the placement succeeded.** The caller has the mux's own
/// `Ok` in hand before it calls this, so an arrival that failed to place cannot move the Portal.
///
/// The fresh [`Mux::list_panes`] is not optional and not a nicety: a pane created this instant is
/// in no earlier listing, and a `Portal` with no witness is treated downstream as no Portal at
/// all ([`crate::sidecar::Portal::witness`]) — so adopting without one would designate
/// something the very next arrival would refuse to use. A listing that fails means no designation
/// and a notice: nothing is designated on evidence that was not obtained.
///
fn auto_designate(effects: &Effects<'_>, pane: PaneId) -> Designation {
    let panes = match effects.mux.list_panes() {
        Ok(panes) => panes,
        Err(error) => {
            return Designation::Declined(portal_not_adopted(
                effects,
                pane,
                &format!(
                    "the pane list could not be read afterwards: {}",
                    inert_error(&error)
                ),
            ));
        }
    };
    let Some(witness) = crate::sidecar::PortalWitness::observe(pane, &panes) else {
        return Designation::Declined(portal_not_adopted(
            effects,
            pane,
            "it was not in the pane list taken straight afterwards, so there is nothing to \
             witness it by",
        ));
    };
    let candidate = Portal {
        pane: Some(pane),
        witness: Some(witness),
    };
    // The third exclusion layer, run against the pane about to be designated rather than against
    // one already designated. Structurally unreachable for an arrival — nothing lands in the
    // sidebar's own pane or in the Shadowrealm — and checked anyway, because the cost of being
    // wrong is a rotation that banishes agentlemancer itself.
    if let Some(reason) = disqualification(candidate.pane, effects.own_pane, &panes) {
        return Designation::Declined(portal_not_adopted(effects, pane, reason.why()));
    }
    Designation::Adopted(Box::new(candidate))
}

/// The notice for an arrival that landed but could not be adopted as the Portal.
///
/// Named from `effects.panes` — this tick's own, *pre*-arrival snapshot — never the fresh listing
/// [`auto_designate`] just took: a pane placed this instant is in neither, and describing it
/// further than the bare id would be an invention (`ADR-0007`).
fn portal_not_adopted(effects: &Effects<'_>, pane: PaneId, found: &str) -> Notice {
    Notice {
        severity: NoticeSeverity::Degraded,
        scope: NoticeScope::Mux,
        summary: match effects.words {
            Words::Necromancer => "arrival not adopted as the Portal",
            Words::Plain => "arrival not adopted as the landing pane",
        }
        .to_owned(),
        detail: match effects.words {
            Words::Necromancer => format!(
                "this arrival landed in {}, but it did not become the Portal: {found}; \
                 arrivals keep appending at the right edge until a Portal is designated — run \
                 `gentle portal` in the pane you want, or press `p` in the sidebar",
                describe(effects, pane)
            ),
            Words::Plain => format!(
                "this arrival landed in {}, but it did not become the landing pane: {found}; \
                 arrivals keep appending at the right edge until a landing pane is designated — \
                 run `gentle portal` in the pane you want, or press `p` in the sidebar",
                describe(effects, pane)
            ),
        },
    }
}

/// [`auto_designate`] for an arrival that may not have landed at all — the form every call site
/// wants.
///
/// `placed` is `None` when the mux refused the fallback placement, and then **nothing is
/// designated and nothing is said**: there is no pane, the arrival already reported its own
/// failure, and a second line about the Portal would be noise on top of it. This is the whole
/// of `ADR-0007`'s "designation happens iff the placement succeeded", in one `?`.
fn adopt(
    effects: &Effects<'_>,
    placed: Option<PaneId>,
) -> (Option<Portal>, Option<Clause>, Vec<Notice>) {
    let Some(pane) = placed else {
        return (None, None, Vec::new());
    };
    adopted(auto_designate(effects, pane), effects.words)
}

/// A clause a successful outcome gains on top of the summary it already has — in the same two
/// forms the summary itself has ([`FooterMessage`], `ADR-0007`).
///
/// Two forms rather than one because this clause is the **news**: "it is now your Portal" is
/// the whole reason the line is worth reading, and it arrives *after* a summary that has already
/// spent the budget naming a pane. A single form would be the first thing a narrow footer cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Clause {
    /// The whole clause.
    full: &'static str,
    /// The news alone, for a footer with no room for the rest of it.
    compact: &'static str,
}

/// Folds an [`auto_designate`] answer into the pieces an [`Executed`] is built from: what to
/// persist, what the flash says on top of the outcome it already has, and what to warn about.
///
/// Exhaustive on [`Designation`], no `_` arm, so a third answer must decide all three.
fn adopted(
    designation: Designation,
    words: Words,
) -> (Option<Portal>, Option<Clause>, Vec<Notice>) {
    match designation {
        Designation::Adopted(portal) => (
            Some(*portal),
            Some(match words {
                Words::Necromancer => Clause {
                    full: "it is now your Portal — the next arrival rotates into it",
                    compact: "it is now your Portal",
                },
                Words::Plain => Clause {
                    full: "it is now your landing pane — the next arrival rotates into it",
                    compact: "it is now your landing pane",
                },
            }),
            Vec::new(),
        ),
        Designation::Declined(notice) => (None, None, vec![notice]),
    }
}

/// Appends a clause to a successful outcome's summary, leaving every other outcome untouched.
///
/// Exhaustive, no `_` arm: only [`ActionOutcome::Done`] has a summary to extend, and a failure or
/// a refusal must never acquire a sentence claiming something also succeeded. Each form of the
/// clause lands on the matching form of the summary, so the compact tier stays compact rather
/// than gaining the full clause and overflowing the budget it exists to fit inside.
/// [`Clause`]'s owned twin, for a clause that interpolates a path (`ADR-0017`).
///
/// A second type rather than widening [`Clause`] to `String`: `Clause`'s whole population is
/// fixed prose that a `&'static str` states exactly, and turning it into an allocation for every
/// existing site to pay would be a cost taken to avoid naming one honest difference.
#[derive(Debug, Clone, PartialEq, Eq)]
struct OwnedClause {
    /// The whole clause.
    full: String,
    /// The news alone, for a footer with no room for the rest of it.
    compact: String,
}

/// [`also`], for an [`OwnedClause`] — the same rule, on a clause that owns its strings.
fn also_owned(outcome: ActionOutcome, clause: &OwnedClause) -> ActionOutcome {
    match outcome {
        ActionOutcome::Done { summary } => ActionOutcome::Done {
            summary: FooterMessage::tiered(
                format!("{}; {}", summary.full, clause.full),
                format!("{}; {}", summary.compact, clause.compact),
            ),
        },
        outcome => outcome,
    }
}

fn also(outcome: ActionOutcome, clause: Option<Clause>) -> ActionOutcome {
    match (outcome, clause) {
        (ActionOutcome::Done { summary }, Some(clause)) => ActionOutcome::Done {
            summary: FooterMessage::tiered(
                format!("{}; {}", summary.full, clause.full),
                format!("{}; {}", summary.compact, clause.compact),
            ),
        },
        (outcome, _) => outcome,
    }
}

/// The one spelling of a successful outcome with nothing to shed — a summary that names no pane
/// and carries no news past what happened.
fn done(action: &str, summary: &str) -> ActionOutcome {
    ActionOutcome::Done {
        summary: FooterMessage::same(format!("{action}: {summary}")),
    }
}

/// The one spelling of a successful outcome in **both** of the forms a narrow footer chooses
/// between (`ADR-0007`, [`FooterMessage`]).
///
/// Every summary that names a pane comes through here, because that is exactly where the budget
/// used to go: [`describe`]'s deliberately-verbatim absolute path is sixty cells that push the
/// *news* — "it is now your Portal", "the pane that was there is in the Shadowrealm, still
/// running" — past the truncation mark at any ordinary sidebar width. `full` says the whole
/// sentence; `compact` says the same thing about `pane N`.
///
/// Both are composed here, from the same facts, in one call: there is no path that produces one
/// form without the other, so they cannot drift.
fn done_tiered(action: &str, full: &str, compact: &str) -> ActionOutcome {
    ActionOutcome::Done {
        summary: FooterMessage::tiered(format!("{action}: {full}"), format!("{action}: {compact}")),
    }
}

/// The one spelling of a failed outcome — the port's own message, never reworded.
fn failed(action: &str, detail: &str) -> ActionOutcome {
    ActionOutcome::Failed {
        action: action.to_owned(),
        detail: detail.to_owned(),
    }
}

/// [`failed`] for a port's error: its `Display` carries another program's bytes (`wezterm cli`'s
/// stderr, an unparseable answer's `found`, an OS error's text), so it is minted here, where it
/// is interpolated into the footer (`ADR-0026`).
fn port_failed(action: &str, error: &impl std::fmt::Display) -> ActionOutcome {
    failed(action, &inert_error(error))
}

/// A port error's words, minted for presentation (`ADR-0026`). The whole `Display` is one value
/// here: agentlemancer's own wording in it is title text, which the value policy leaves untouched, and
/// `{:?}`-escaped argv is plain ASCII, so nothing is encoded twice.
fn inert_error(error: &impl std::fmt::Display) -> String {
    InertText::from_untrusted(&error.to_string())
        .as_str()
        .to_owned()
}

#[cfg(test)]
mod arrival_tests {
    //! [`spawn_arrival`]: the one place an arrival earns (or is refused) an effect.

    use super::*;

    fn done() -> ActionOutcome {
        ActionOutcome::Done {
            summary: agentlemancer_ui::FooterMessage::same("started".to_owned()),
        }
    }

    #[test]
    fn only_a_done_outcome_with_no_degradation_beside_it_is_a_clean_arrival() {
        let pane = PaneId::new(9);
        assert!(spawn_arrival(pane, &done(), &[]).clean);
        let notice = Notice::action_failed("start".to_owned(), "the Banish failed".to_owned());
        assert!(
            !spawn_arrival(pane, &done(), &[notice]).clean,
            "a success that says something is wrong with it earns no animation"
        );
        let failed = ActionOutcome::Failed {
            action: "start".to_owned(),
            detail: "no tab title".to_owned(),
        };
        let arrival = spawn_arrival(pane, &failed, &[]);
        assert!(!arrival.clean);
        assert_eq!(arrival.pane, pane, "the newcomer is real whatever followed");
    }
}

#[cfg(test)]
mod tests {
    /// The one clock reading every test in this module hands to [`Effects::now`] — arbitrary, and
    /// arbitrary is the point: nothing here reads a clock, so the value only has to be the same
    /// one a receipt is expected to carry back.
    pub(super) const TEST_NOW: Timestamp = Timestamp::new(1_700_000_000_000);

    use super::{
        Effects, PortalDisqualification, RaiseAsked, WindowRaise, disqualified_portal_notice, done,
        execute, execute_all, fell_back, no_portal_designated_notice, reported,
        rotated_with_banish_failure, rotates, unreported,
    };
    use crate::config::{
        ArrivalMode, ArrivalsConfig, Config, HarnessesConfig, HintMode, PortalConfig, ThemeConfig,
    };
    use crate::portal::ValidatedPortal;
    use crate::sidecar::Portal;
    use crate::test_doubles::{RenameAnswer, StubAdapter};
    use agentlemancer_core::domain::{
        AttributedProcess, CardId, HarnessKind, InertText, PaneId, Placement, SessionId, TabId,
        TickId, Timestamp, TrackingState, VerifiedPane, WindowId,
    };
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::plan::{Command, LandingAt, LandingSpawn, SpawnKind, SpawnRequest};
    use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable, MuxCall};
    use agentlemancer_core::ports::{
        HarnessAdapter, MuxError, PaneObservation, Pid, TerminateError, TtyName,
    };
    use agentlemancer_store::Store;
    use agentlemancer_ui::{ActionOutcome, Notice, NoticeSeverity, PaneOccupant};
    use agentlemancer_ui::{GlyphTier, PerState, ThemeChoice};
    use std::path::PathBuf;
    use std::sync::LazyLock;
    use tempfile::TempDir;

    /// The config every test that does not care about it passes to [`Effects`] — the schema's
    /// own default, exactly what a missing `config.toml` produces.
    pub(super) static DEFAULT_CONFIG: LazyLock<Config> = LazyLock::new(|| Config {
        arrivals: ArrivalsConfig {
            mode: ArrivalMode::AppendRight,
        },
        portal: PortalConfig { animation: false },
        hints: HintMode::Once,
        programs: HarnessesConfig {
            claude: None,
            opencode: None,
            omp: None,
        },
        theme: ThemeConfig {
            name: ThemeChoice::ColdCrypt,
            tier: GlyphTier::Unicode,
            per_state: PerState::Distinct,
            ..ThemeConfig::default()
        },
        worktrees: crate::config::WorktreesConfig {
            hide: Vec::new(),
            path: None,
        },
        github: crate::config::GithubConfig {
            pull_requests: true,
            hosts: Vec::new(),
        },
        list: crate::config::ListConfig {
            dead: agentlemancer_ui::DeadAgents::Shown,
            sections: agentlemancer_ui::Sections::Shown,
            animation: agentlemancer_ui::Animation::On,
        },
    });

    /// The same config with the Portal arrival mode switched on.
    static PORTAL_CONFIG: LazyLock<Config> = LazyLock::new(|| Config {
        arrivals: ArrivalsConfig {
            mode: ArrivalMode::Portal,
        },
        portal: PortalConfig { animation: false },
        hints: HintMode::Once,
        programs: HarnessesConfig {
            claude: None,
            opencode: None,
            omp: None,
        },
        theme: ThemeConfig {
            name: ThemeChoice::ColdCrypt,
            tier: GlyphTier::Unicode,
            per_state: PerState::Distinct,
            ..ThemeConfig::default()
        },
        worktrees: crate::config::WorktreesConfig {
            hide: Vec::new(),
            path: None,
        },
        github: crate::config::GithubConfig {
            pull_requests: true,
            hosts: Vec::new(),
        },
        list: crate::config::ListConfig {
            dead: agentlemancer_ui::DeadAgents::Shown,
            sections: agentlemancer_ui::Sections::Shown,
            animation: agentlemancer_ui::Animation::On,
        },
    });

    /// [`execute`]'s one reported outcome, for the tests that are about the outcome alone.
    ///
    /// A helper rather than `.outcome` at each site so those tests keep reading as "run this
    /// command, look at what it said" — the Portal bookkeeping [`Executed`] also carries has
    /// its own tests below.
    fn execute_outcome(effects: &Effects<'_>, action: &str, command: Command) -> ActionOutcome {
        execute(effects, action, command).outcome
    }

    fn claude(rename: RenameAnswer) -> Vec<Box<dyn HarnessAdapter>> {
        vec![Box::new(
            StubAdapter::new(HarnessKind::ClaudeCode).with_rename(rename),
        )]
    }

    pub(super) fn temp() -> TempDir {
        match TempDir::new() {
            Ok(dir) => dir,
            Err(error) => panic!("a temp dir must be creatable, got {error:?}"),
        }
    }

    pub(super) fn store_in(dir: &TempDir) -> Store {
        match Store::open(dir.path().to_path_buf()) {
            Ok(store) => store,
            Err(error) => panic!("opening a temp store must succeed, got {error:?}"),
        }
    }

    fn card() -> CardId {
        CardId {
            harness: HarnessKind::ClaudeCode,
            session: SessionId::new("s1".to_owned()),
        }
    }

    #[test]
    fn every_command_variant_yields_exactly_one_outcome() {
        // The invariant, checked over the whole enum: `execute` returns one `ActionOutcome`, so
        // "no silent drops" is structural rather than a habit. Adding a variant fails to compile
        // in `execute` until it has an implementation and an outcome.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let commands = vec![
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/tmp"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
            Command::Activate(VerifiedPane::for_test(PaneId::new(3), TickId::new(1))),
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(3), TickId::new(1)),
                placement: Placement::SplitRight,
            },
            Command::SignalAgent {
                process: agent_process(),
            },
            Command::SaveTracking(TrackingState::default()),
            Command::RenameNative {
                card: card(),
                title: "new".to_owned(),
            },
        ];

        for command in commands {
            match execute_outcome(&effects, "Test", command) {
                ActionOutcome::Done { summary } => {
                    assert!(summary.full.starts_with("Test: "), "{summary:?}");
                }
                other => panic!("every command must succeed against healthy ports, got {other:?}"),
            }
        }
    }

    /// A resume whose Session's own folder is gone, opening somewhere else.
    fn homeless_resume(placement: Placement) -> SpawnRequest {
        SpawnRequest {
            gone_folder: Some(PathBuf::from("/w/proj-fix")),
            harness: HarnessKind::ClaudeCode,
            cwd: PathBuf::from("/w/proj"),
            kind: SpawnKind::Resume {
                session: SessionId::new("s1".to_owned()),
            },
            placement,
        }
    }

    #[test]
    fn a_gone_folder_resurrect_says_so_on_every_arrival_path() {
        // B6. The clause lived inside the *cast's* own arm, which made it true of `ADR-0017`'s
        // sentence and false of the rule — "delivered as a footer notice **at Resurrect**".
        // An ordinary come-here on a Session whose worktree had been deleted opened silently in
        // the repository root and said nothing about it.
        let dir = temp();
        let store = store_in(&dir);
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);

        for (config, placement, path) in [
            (&*DEFAULT_CONFIG, Placement::SplitRight, "append-right"),
            (&*DEFAULT_CONFIG, Placement::NewTab, "a new tab"),
            (&*DEFAULT_CONFIG, Placement::NewWindow, "a new window"),
            (&*PORTAL_CONFIG, Placement::SplitRight, "a Portal rotation"),
            (
                &*DEFAULT_CONFIG,
                Placement::AtPane(PaneId::new(9)),
                "a cast",
            ),
        ] {
            let mux = FakeMux::new();
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let outcome = execute_outcome(
                &effects,
                "Resurrect",
                Command::Spawn(homeless_resume(placement)),
            );

            match outcome {
                ActionOutcome::Done { summary } => assert!(
                    summary.full.contains("/w/proj-fix") && summary.full.contains("/w/proj"),
                    "{path} must name the folder that is gone and the one adopted: {summary:?}"
                ),
                other => panic!("{path} must land: {other:?}"),
            }
        }
    }

    #[test]
    fn a_resurrect_that_opened_where_it_remembers_says_nothing_about_folders() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let request = SpawnRequest {
            gone_folder: None,
            ..homeless_resume(Placement::SplitRight)
        };
        match execute_outcome(&effects, "Resurrect", Command::Spawn(request)) {
            ActionOutcome::Done { summary } => assert!(
                !summary.full.contains("gone"),
                "`None` is the claim that nothing was adopted: {summary:?}"
            ),
            other => panic!("expected Done, got {other:?}"),
        }
    }

    #[test]
    fn a_spawn_that_arrived_but_could_not_be_focused_still_mints_its_receipt() {
        // B7. Mapping this to a bare failure minted **no** `SpawnReceipt` for a process that had
        // really started — `PlanFacts::just_spawned` never armed, and the very next keystroke was
        // free to resume the same Session a second time, which is the Contested shape the receipt
        // exists to prevent.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.fail_next_spawn(MuxError::ArrivedButNotActivated {
            newcomer: 42,
            reason: "the mux refused the activation".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let executed = execute(
            &effects,
            "Resurrect",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                ..homeless_resume(Placement::SplitRight)
            }),
        );

        let receipt = executed
            .receipt
            .unwrap_or_else(|| panic!("a started process earns a receipt whatever else failed"));
        assert_eq!(receipt.pane, PaneId::new(42));
        // Amended by D3: it is reported as the arrival it was — a `Done` naming what happened —
        // with the notice carrying what did not. A flat failure lied about a running process and,
        // through `Batch::failures`, kept a cast armed that had already landed.
        assert!(
            matches!(executed.outcome, ActionOutcome::Done { .. }),
            "the process is running; reporting a failure lies: {:?}",
            executed.outcome
        );
        assert!(
            !executed.degradations.is_empty(),
            "and nothing is silent: what failed is still said"
        );
    }

    #[test]
    fn a_spawn_arrival_is_clean_only_for_a_whole_success_and_absent_for_a_refused_spawn() {
        // `ADR-0054`: `arrived` is `Some` exactly where a newcomer is real, and `clean` is false
        // for every arm that carries a degradation — so only a whole success earns an effect.
        let dir = temp();
        let store = store_in(&dir);
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let run = |mux: &FakeMux| {
            let effects = Effects {
                mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &DEFAULT_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };
            execute_all(
                &effects,
                "Resurrect",
                vec![Command::Spawn(SpawnRequest {
                    gone_folder: None,
                    ..homeless_resume(Placement::SplitRight)
                })],
            )
        };

        let whole = run(&FakeMux::new());
        assert!(
            whole.degradations.is_empty(),
            "the control spawns whole: {:?}",
            whole.degradations
        );
        assert!(
            matches!(whole.arrivals.as_slice(), [arrival] if arrival.clean),
            "a whole success is one clean arrival: {:?}",
            whole.arrivals
        );

        let unactivated = FakeMux::new();
        unactivated.fail_next_spawn(MuxError::ArrivedButNotActivated {
            newcomer: 42,
            reason: "the mux refused the activation".to_owned(),
        });
        let batch = run(&unactivated);
        assert_eq!(
            batch
                .arrivals
                .iter()
                .map(|arrival| (arrival.pane, arrival.clean))
                .collect::<Vec<_>>(),
            vec![(PaneId::new(42), false)],
            "a newcomer that arrived but was not activated is real and earns no effect"
        );

        let refused = FakeMux::new();
        refused.fail_next_spawn(MuxError::CommandFailed {
            argv: vec!["spawn".to_owned()],
            stderr: "no such pane".to_owned(),
        });
        let batch = run(&refused);
        assert!(
            batch.arrivals.is_empty(),
            "a spawn the mux refused has no newcomer: {:?}",
            batch.arrivals
        );
    }

    #[test]
    fn a_move_that_arrived_but_could_not_be_focused_is_reported_as_the_move_it_was() {
        // D3. Both cast move paths mapped every `Err` to a flat failure — for a Call-cast that
        // meant the Session had **moved** and the occupant had **already been Banished**, while
        // the footer said the action failed. Worse, `UiState::settle_cast` reads the batch's
        // failures, so a flat failure kept the Session armed and invited a *second* cast of a
        // Session that had already moved.
        let dir = temp();
        let store = store_in(&dir);
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);

        for (config, placement, path) in [
            (&*DEFAULT_CONFIG, Placement::SplitRight, "a plain move"),
            (&*PORTAL_CONFIG, Placement::SplitRight, "a Portal rotation"),
            (
                &*DEFAULT_CONFIG,
                Placement::AtPane(PaneId::new(9)),
                "a cast",
            ),
        ] {
            let mux = FakeMux::new();
            mux.fail_next_move_pane(MuxError::ArrivedButNotActivated {
                newcomer: 12,
                reason: "the mux refused the activation".to_owned(),
            });
            mux.fail_next_portal_arrival(MuxError::ArrivedButNotActivated {
                newcomer: 12,
                reason: "the mux refused the activation".to_owned(),
            });
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let executed = execute(
                &effects,
                "Call",
                Command::MovePane {
                    pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(1)),
                    placement,
                },
            );

            match &executed.outcome {
                ActionOutcome::Done { summary } => assert!(
                    summary.full.contains("moved"),
                    "{path} must say the pane moved: {summary:?}"
                ),
                other => panic!("{path} moved the pane; reporting a failure lies: {other:?}"),
            }
            assert!(
                !executed.degradations.is_empty(),
                "{path} must still say what did not happen — nothing is silent"
            );
        }
    }

    #[test]
    fn an_arrival_that_could_not_be_focused_is_never_counted_as_a_failure() {
        // The half `settle_cast` reads: `Batch::failures` must be empty, or the arming survives a
        // cast that landed and the next keystroke can cast the same Session again.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        // A cast's move goes through `move_pane_into_portal`, never `move_pane` — so this is the
        // hook that reaches the arm under test. Using `fail_next_move_pane` here made the whole
        // assertion vacuous: the fake simply succeeded and the batch had no failure either way.
        mux.fail_next_portal_arrival(MuxError::ArrivedButNotActivated {
            newcomer: 12,
            reason: "the mux refused the activation".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let batch = execute_all(
            &effects,
            "Call",
            vec![Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(1)),
                placement: Placement::AtPane(PaneId::new(9)),
            }],
        );
        assert!(
            batch
                .degradations
                .iter()
                .any(|notice| notice.summary.contains("not taken there")),
            "the arm under test must actually have run: {:?}",
            batch.degradations
        );

        assert!(
            batch.failures().next().is_none(),
            "a landed arrival is not a failure, and `settle_cast` reads exactly this"
        );
    }

    /// The one process `reconcile` would have attributed to `card()`.
    fn agent_process() -> AttributedProcess {
        AttributedProcess::for_test(Pid::new(4321), TickId::new(1), HarnessKind::ClaudeCode)
    }

    #[test]
    fn a_call_moves_the_pane_where_it_was_asked_and_never_spawns() {
        // ADR-0004: Call is a move. Nothing is started, so nothing here reaches the adapters for
        // a command line — only the mux, and only to move.
        for (placement, expected) in [
            (Placement::SplitRight, "here"),
            (Placement::NewTab, "to a new tab"),
            (Placement::NewWindow, "to a new window"),
        ] {
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &DEFAULT_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let outcome = execute_outcome(
                &effects,
                "Call",
                Command::MovePane {
                    pane: VerifiedPane::for_test(PaneId::new(9), TickId::new(4)),
                    placement,
                },
            );

            match outcome {
                ActionOutcome::Done { summary } => {
                    assert!(summary.full.contains(expected), "{summary:?}");
                    assert!(summary.full.contains('9'), "{summary:?}");
                }
                other => panic!("a healthy mux must accept the move, got {other:?}"),
            }
            assert_eq!(
                mux.calls(),
                vec![MuxCall::MovePane {
                    pane: PaneId::new(9),
                    tick: TickId::new(4),
                    placement,
                }],
                "the pane verified in *that* tick, moved exactly once"
            );
            assert!(
                processes.signalled().is_empty(),
                "Call signals nothing — that is Slay's business, and only on request"
            );
        }
    }

    /// A `PaneObservation` for pane 9, with a folder — the same shape [`describe`] looks up in
    /// `Effects::panes`.
    fn call_target_pane() -> PaneObservation {
        PaneObservation {
            is_active: false,
            pane: PaneId::new(9),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from("/w/agentlemancer")),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }
    }

    #[test]
    fn observed_cwd_and_process_command_reach_execute_as_inert_text() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let mut pane = call_target_pane();
        pane.cwd = Some(PathBuf::from("/w/hostile-\u{202e}-cwd"));
        let panes = [pane];
        let occupants = [PaneOccupant {
            pane: PaneId::new(9),
            harness: None,
            card_title: None,
            command: Some("hostile-\u{202e}-command".to_owned()),
            commands: vec!["hostile-\u{202e}-command".to_owned()],
        }];
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &panes,
            occupants: &occupants,
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(9), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );
        match outcome {
            ActionOutcome::Done { summary } => {
                assert!(
                    !summary.full.contains('\u{202e}'),
                    "execute must not hand bidi-format text to a footer outcome: {summary:?}"
                );
                assert!(summary.full.contains("<U+202E>"), "{summary:?}");
            }
            other => panic!("a healthy mux must accept the move, got {other:?}"),
        }
    }

    #[test]
    fn a_call_names_the_pane_the_way_the_picker_does_when_it_was_observed_this_tick() {
        // `ADR-0007`: every prose surface that names a pane the user already has calls
        // `agentlemancer_ui::describe_pane`, from `Effects::panes`/`Effects::occupants` — this is
        // `moved_plainly`'s own share of that contract.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let panes = [call_target_pane()];
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &panes,
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(9), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );

        match outcome {
            ActionOutcome::Done { summary } => {
                assert!(
                    summary
                        .full
                        .contains("the pane in /w/agentlemancer (pane 9) moved here"),
                    "{summary:?}"
                );
            }
            other => panic!("a healthy mux must accept the move, got {other:?}"),
        }
    }

    #[test]
    fn a_call_names_the_pane_bare_when_this_tick_never_observed_it() {
        // The same call, with an empty `Effects::panes` — a pane not yet in any listing keeps
        // the bare id, exactly as `describe_pane` documents, rather than an invented description.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(9), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );

        match outcome {
            ActionOutcome::Done { summary } => {
                assert_eq!(summary.full, "Call: pane 9 moved here");
                assert_eq!(
                    summary.compact, summary.full,
                    "a summary already down to the bare id has nothing left to shed"
                );
            }
            other => panic!("a healthy mux must accept the move, got {other:?}"),
        }
    }

    #[test]
    fn a_jump_names_the_pane_the_way_the_picker_does() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let panes = [call_target_pane()];
        let occupants = [PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(9),
            harness: None,
            card_title: Some("fix the sidebar".to_owned()),
            command: None,
        }];
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &panes,
            occupants: &occupants,
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Jump",
            Command::Activate(VerifiedPane::for_test(PaneId::new(9), TickId::new(4))),
        );

        match outcome {
            ActionOutcome::Done { summary } => {
                assert_eq!(
                    summary.full,
                    "Jump: focused your fix the sidebar pane in /w/agentlemancer (pane 9)"
                );
                assert_eq!(
                    summary.compact, "Jump: focused pane 9",
                    "the compact tier keeps the id and spends the description (`ADR-0007`)"
                );
            }
            other => panic!("a healthy mux must accept the activation, got {other:?}"),
        }
    }

    /// The bridge's focus request (`ADR-0036`): agentlemancer's own pane (2) in window 1 and the Jump's target (9) in
    /// `target_window` — the listing a Jump reads to tell windows apart.
    fn jump_panes(target_window: u64) -> [PaneObservation; 2] {
        [
            PaneObservation {
                pane: PaneId::new(2),
                is_active: true,
                ..call_target_pane()
            },
            PaneObservation {
                window: WindowId::new(target_window),
                ..call_target_pane()
            },
        ]
    }

    /// The [`Effects`] of a Jump from agentlemancer's own pane 2 to pane 9 through `mux`, handed to
    /// `with`.
    fn with_jump_effects<R>(
        mux: &FakeMux,
        panes: &[PaneObservation],
        window_raise: WindowRaise<'_>,
        with: impl FnOnce(&Effects<'_>) -> R,
    ) -> R {
        let dir = temp();
        let store = store_in(&dir);
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let occupants = [PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(9),
            harness: None,
            card_title: Some("fix the sidebar".to_owned()),
            command: None,
        }];
        let effects = Effects {
            mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: Some(PaneId::new(2)),
            panes,
            occupants: &occupants,
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };
        with(&effects)
    }

    /// One Jump from agentlemancer's own pane 2 to pane 9, verified in tick 4, through `mux`.
    fn jump_to_nine(
        mux: &FakeMux,
        panes: &[PaneObservation],
        window_raise: WindowRaise<'_>,
    ) -> ActionOutcome {
        with_jump_effects(mux, panes, window_raise, |effects| {
            execute_outcome(
                effects,
                "Jump",
                Command::Activate(VerifiedPane::for_test(PaneId::new(9), TickId::new(4))),
            )
        })
    }

    /// A `Done` outcome's two tiers, or a panic naming what came instead.
    fn jump_tiers(outcome: ActionOutcome) -> (String, String) {
        match outcome {
            ActionOutcome::Done { summary } => (summary.full, summary.compact),
            other => panic!("a healthy mux must accept the activation, got {other:?}"),
        }
    }

    /// The bridge's focus request (`ADR-0036`): a Jump into agentlemancer's own window — or between windows agentlemancer
    /// cannot tell apart, its own pane unlisted — reads as it always has, bridge or not, and
    /// writes nothing to agentlemancer's terminal.
    #[test]
    fn a_jump_in_its_own_window_reads_as_today_and_asks_for_no_raise() {
        let mux = FakeMux::new();
        let written = std::cell::RefCell::new(Vec::<u8>::new());
        let record = |asked: &RaiseAsked| {
            crate::terminal::write_window_raise(
                &mut *written.borrow_mut(),
                &agentlemancer_system::bridge::FocusToken::from_bytes([0; 16]),
                asked.pane,
            )
        };
        let today = (
            "Jump: focused your fix the sidebar pane in /w/agentlemancer (pane 9)".to_owned(),
            "Jump: focused pane 9".to_owned(),
        );
        let [_, elsewhere] = jump_panes(5);
        for window_raise in [WindowRaise::Bridge(&record), WindowRaise::Unavailable] {
            assert_eq!(
                jump_tiers(jump_to_nine(&mux, &jump_panes(1), window_raise)),
                today
            );
            assert_eq!(
                jump_tiers(jump_to_nine(
                    &mux,
                    std::slice::from_ref(&elsewhere),
                    window_raise
                )),
                today
            );
        }
        assert!(written.borrow().is_empty(), "{:?}", written.borrow());
    }

    /// The bridge's focus request (`ADR-0036`): a Jump into another window writes the focus-request escape for
    /// exactly that pane to agentlemancer's own terminal — after the mux activated it, never before —
    /// and says it *asked* `WezTerm` to raise that window, never that it was focused. A write that
    /// fails is said so; a refused activation writes nothing.
    #[test]
    fn a_jump_into_another_window_with_the_bridge_asks_wezterm_to_raise_it() {
        let mux = FakeMux::new();
        let written = std::cell::RefCell::new(Vec::<u8>::new());
        let record = |asked: &RaiseAsked| {
            assert_eq!(
                mux.calls().last(),
                Some(&MuxCall::Activate {
                    pane: asked.pane,
                    tick: TickId::new(4)
                }),
                "the window is asked for only after the mux activated the pane"
            );
            crate::terminal::write_window_raise(
                &mut *written.borrow_mut(),
                &agentlemancer_system::bridge::FocusToken::from_bytes([0; 16]),
                asked.pane,
            )
        };
        assert_eq!(
            jump_tiers(jump_to_nine(
                &mux,
                &jump_panes(5),
                WindowRaise::Bridge(&record)
            )),
            (
                "Jump: your fix the sidebar pane in /w/agentlemancer (pane 9) is active in another \
                 window; asked WezTerm to raise that window"
                    .to_owned(),
                "Jump: asked WezTerm to raise pane 9's window".to_owned()
            )
        );
        assert_eq!(
            written.borrow().as_slice(),
            b"\x1b]1337;SetUserVar=agentlemancer_focus=MDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDA6OQ==\x07"
        );
        written.borrow_mut().clear();

        let broken = |_asked: &RaiseAsked| Err(std::io::Error::other("stdout is closed"));
        assert_eq!(
            jump_tiers(jump_to_nine(
                &mux,
                &jump_panes(5),
                WindowRaise::Bridge(&broken)
            )),
            (
                "Jump: your fix the sidebar pane in /w/agentlemancer (pane 9) is active in another \
                 window; asking WezTerm to raise that window failed: stdout is closed"
                    .to_owned(),
                "Jump: pane 9 is active in another window; raising it failed".to_owned()
            )
        );

        mux.fail_next_activate(MuxError::CommandFailed {
            argv: vec!["activate-pane".to_owned()],
            stderr: "no such pane".to_owned(),
        });
        assert!(matches!(
            jump_to_nine(&mux, &jump_panes(5), WindowRaise::Bridge(&record)),
            ActionOutcome::Failed { .. }
        ));
        assert!(written.borrow().is_empty(), "{:?}", written.borrow());
    }

    /// `ADR-0038` (A19): once two fresh `list-clients` readings name the pane (or the deadline passes with
    /// none), the Jump's words name the same subject its asked words did and say what the client reports — in both
    /// tiers, and never that a window was raised.
    #[test]
    fn a_client_report_says_what_the_client_shows_and_never_raised() {
        let mux = FakeMux::new();
        let record = |_asked: &RaiseAsked| Ok(());
        for window_raise in [WindowRaise::Bridge(&record), WindowRaise::Unavailable] {
            assert_eq!(
                jump_tiers(with_jump_effects(
                    &mux,
                    &jump_panes(5),
                    window_raise,
                    |effects| reported(effects, "Jump", PaneId::new(9))
                )),
                (
                    "Jump: your fix the sidebar pane in /w/agentlemancer (pane 9) is active in another \
                     window; its client reports that pane focused"
                        .to_owned(),
                    "Jump: client reports pane 9 focused".to_owned()
                )
            );
            assert_eq!(
                jump_tiers(with_jump_effects(
                    &mux,
                    &jump_panes(5),
                    window_raise,
                    |effects| unreported(effects, "Jump", PaneId::new(9))
                )),
                (
                    "Jump: your fix the sidebar pane in /w/agentlemancer (pane 9) is active in another \
                     window; its client does not report that pane focused"
                        .to_owned(),
                    "Jump: client does not report pane 9 focused".to_owned()
                )
            );
        }
        assert!(
            mux.calls().is_empty(),
            "composing the words acts on nothing"
        );
    }

    /// A landing from agentlemancer's own pane 2 (window 1), the anchor pane 9 in `anchor_window`, the
    /// spawn answering pane 41 — a pane in no listing taken before the spawn (`ADR-0044`, D1).
    fn land(
        mux: &FakeMux,
        anchor_window: u64,
        window_raise: WindowRaise<'_>,
        at: LandingAt,
    ) -> ActionOutcome {
        mux.set_spawned_pane(PaneId::new(41));
        with_jump_effects(mux, &jump_panes(anchor_window), window_raise, |effects| {
            execute_outcome(
                effects,
                "Summon",
                Command::SpawnLanding(LandingSpawn {
                    harness: HarnessKind::ClaudeCode,
                    cwd: PathBuf::from("/w/repo-fix"),
                    at,
                }),
            )
        })
    }

    fn beside_nine() -> LandingAt {
        LandingAt::Beside(VerifiedPane::for_test(PaneId::new(9), TickId::new(4)))
    }

    /// `ADR-0044`: the split beside a place is the port's own `AtPane` handed straight to
    /// `spawn` — no Banish, no move, no activation of another pane — and the words are
    /// `gentle summon`'s.
    #[test]
    fn a_landing_beside_a_place_splits_it_through_the_port_with_no_banish_and_says_where() {
        let mux = FakeMux::new();
        let outcome = land(&mux, 1, WindowRaise::Unavailable, beside_nine());
        let calls = mux.calls();
        assert!(
            matches!(
                calls.as_slice(),
                [MuxCall::Spawn(spec)] if spec.placement == Placement::AtPane(PaneId::new(9))
                    && spec.cwd.as_path() == std::path::Path::new("/w/repo-fix")
            ),
            "{calls:?}"
        );
        let (full, compact) = jump_tiers(outcome);
        assert_eq!(
            full,
            "Summon: summoned claude in /w/repo-fix: pane 41, beside pane 9 in its tab"
        );
        assert_eq!(compact, "Summon: summoned claude: pane 41, beside pane 9");
    }

    #[test]
    fn a_landing_in_a_new_tab_titles_the_tab_and_names_the_title() {
        let mux = FakeMux::new();
        let title = InertText::from_untrusted("ψ fix");
        let outcome = land(
            &mux,
            1,
            WindowRaise::Unavailable,
            LandingAt::NewTab { title: Some(title) },
        );
        let calls = mux.calls();
        assert!(
            matches!(
                calls.as_slice(),
                [MuxCall::Spawn(spec), MuxCall::SetTabTitle { pane, title }]
                    if spec.placement == Placement::NewTab && *pane == PaneId::new(41) && title == "ψ fix"
            ),
            "{calls:?}"
        );
        let (full, compact) = jump_tiers(outcome);
        assert_eq!(
            full,
            "Summon: summoned claude in /w/repo-fix: pane 41, a new tab titled \"ψ fix\""
        );
        assert_eq!(
            compact,
            "Summon: summoned claude: pane 41, a new tab \"ψ fix\""
        );

        let mux = FakeMux::new();
        let untitled = land(
            &mux,
            1,
            WindowRaise::Unavailable,
            LandingAt::NewTab { title: None },
        );
        assert!(
            !mux.calls()
                .iter()
                .any(|call| matches!(call, MuxCall::SetTabTitle { .. })),
            "no title, no set-tab-title"
        );
        assert_eq!(
            jump_tiers(untitled).1,
            "Summon: summoned claude: pane 41, a new tab"
        );
    }

    /// D1: the request names the spawned newcomer — in no listing the shell holds — and the
    /// the words a report shows; "raised" is never said.
    #[test]
    fn a_landing_beside_a_place_in_another_window_asks_for_the_newcomer_in_the_anchors_window() {
        let mux = FakeMux::new();
        let asked_with = std::cell::RefCell::new(None::<RaiseAsked>);
        let record = |asked: &RaiseAsked| {
            *asked_with.borrow_mut() = Some(asked.clone());
            Ok(())
        };
        let outcome = land(&mux, 5, WindowRaise::Bridge(&record), beside_nine());
        let Some(asked) = asked_with.borrow().clone() else {
            panic!("a request was written");
        };
        assert_eq!(asked.pane, PaneId::new(41));
        let (full, compact) = jump_tiers(outcome);
        assert!(
            full.ends_with("; it is in another window — asked WezTerm to raise that window"),
            "{full}"
        );
        assert!(
            compact.ends_with("; asked WezTerm to raise its window"),
            "{compact}"
        );
        let (reported_full, reported_compact) = jump_tiers(asked.reported);
        assert!(
            reported_full
                .ends_with("; it is in another window — its client reports that pane focused"),
            "{reported_full}"
        );
        assert!(
            reported_compact.ends_with("; client reports it focused"),
            "{reported_compact}"
        );
        let (unreported_full, unreported_compact) = jump_tiers(asked.unreported);
        assert!(
            unreported_full.ends_with(
                "; it is in another window — its client does not report that pane focused"
            ),
            "{unreported_full}"
        );
        assert!(
            unreported_compact.ends_with("; client does not report it focused"),
            "{unreported_compact}"
        );
        for said in [
            &reported_full,
            &reported_compact,
            &unreported_full,
            &unreported_compact,
        ] {
            assert!(!said.contains("raised"), "nothing says raised: {said}");
        }

        // No bridge: the cause is named, nothing is written.
        let mux = FakeMux::new();
        let (full, compact) = jump_tiers(land(&mux, 5, WindowRaise::Unavailable, beside_nine()));
        assert!(full.ends_with("; it is in another window, which agentlemancer cannot raise — `gentle integration install wezterm` lets it"), "{full}");
        assert!(
            compact.ends_with(" — in another window; `gentle integration install wezterm`"),
            "{compact}"
        );

        // A failed write says so and claims nothing.
        let mux = FakeMux::new();
        let broken = |_asked: &RaiseAsked| Err(std::io::Error::other("stdout is closed"));
        let (full, compact) =
            jump_tiers(land(&mux, 5, WindowRaise::Bridge(&broken), beside_nine()));
        assert!(
            full.ends_with("asking WezTerm to raise that window failed: stdout is closed"),
            "{full}"
        );
        assert!(
            compact.ends_with("; raising its window failed"),
            "{compact}"
        );

        // The same window: nothing asked, nothing said.
        let mux = FakeMux::new();
        let nothing_asked = std::cell::Cell::new(false);
        let never = |_asked: &RaiseAsked| {
            nothing_asked.set(true);
            Ok(())
        };
        let (full, _) = jump_tiers(land(&mux, 1, WindowRaise::Bridge(&never), beside_nine()));
        assert!(
            !nothing_asked.get() && !full.contains("another window"),
            "{full}"
        );
    }

    /// `ADR-0044`: a spawn that did not end cleanly is told from a fresh
    /// listing; an activation that failed after the pane arrived is a fault — `Failed`, as
    /// `gentle summon` exits 1 — and a confirmation never hides it.
    #[test]
    fn a_landing_whose_spawn_or_activation_failed_is_failed_and_a_confirmation_keeps_the_fault() {
        let mux = FakeMux::new();
        mux.fail_next_spawn(MuxError::CommandFailed {
            argv: vec!["split-pane".to_owned()],
            stderr: "no such pane".to_owned(),
        });
        let ActionOutcome::Failed { detail, .. } =
            land(&mux, 1, WindowRaise::Unavailable, beside_nine())
        else {
            panic!("a refused spawn is Failed");
        };
        assert!(
            detail.contains("WezTerm did not start the pane"),
            "{detail}"
        );

        let mux = FakeMux::new();
        mux.fail_next_spawn(MuxError::ArrivedButNotActivated {
            newcomer: 41,
            reason: "no such pane".to_owned(),
        });
        let confirmed_with = std::cell::RefCell::new(None::<ActionOutcome>);
        let record = |asked: &RaiseAsked| {
            *confirmed_with.borrow_mut() = Some(asked.reported.clone());
            Ok(())
        };
        let ActionOutcome::Failed { detail, .. } =
            land(&mux, 5, WindowRaise::Bridge(&record), beside_nine())
        else {
            panic!("an unactivated newcomer is a fault");
        };
        assert!(
            detail.contains("WezTerm did not bring it to the front"),
            "{detail}"
        );
        assert!(
            detail.contains("asked WezTerm to raise that window"),
            "{detail}"
        );
        let Some(ActionOutcome::Failed {
            detail: confirmed, ..
        }) = confirmed_with.borrow().clone()
        else {
            panic!("the confirmed words are the landing's own outcome, faults kept");
        };
        assert!(
            confirmed.contains("WezTerm did not bring it to the front"),
            "{confirmed}"
        );
        assert!(
            confirmed.contains("its client reports that pane focused"),
            "{confirmed}"
        );
    }

    /// The bridge's focus request (`ADR-0036`): without a module that answers one, a Jump into another window writes
    /// nothing and says the pane is active in a window agentlemancer cannot raise, naming the install command.
    #[test]
    fn a_jump_into_another_window_without_the_bridge_says_it_cannot_raise_it() {
        let mux = FakeMux::new();
        assert_eq!(
            jump_tiers(jump_to_nine(&mux, &jump_panes(5), WindowRaise::Unavailable)),
            (
                "Jump: your fix the sidebar pane in /w/agentlemancer (pane 9) is active in another \
                 window, which agentlemancer cannot raise — `gentle integration install wezterm` lets it"
                    .to_owned(),
                "Jump: pane 9 is active in another window — `gentle integration install wezterm`"
                    .to_owned()
            )
        );
    }

    #[test]
    fn a_slay_signals_exactly_the_attributed_process_and_says_it_only_asked() {
        // "asked … to end", never "ended": SIGTERM is a request, and claiming the agent is gone
        // before a tick has observed it would be the lie the prime directive forbids.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Slay",
            Command::SignalAgent {
                process: agent_process(),
            },
        );

        match outcome {
            ActionOutcome::Done { summary } => {
                assert!(summary.full.contains("asked"), "{summary:?}");
                assert!(summary.full.contains("4321"), "{summary:?}");
                assert!(summary.full.contains("claude-code"), "{summary:?}");
                assert!(
                    !summary.full.contains("ended it") && !summary.full.contains("killed"),
                    "the outcome may not claim more than a request was made: {summary:?}"
                );
            }
            other => panic!("a healthy process table must accept the signal, got {other:?}"),
        }
        assert_eq!(
            processes.signalled(),
            vec![agent_process()],
            "exactly one process, exactly the one plan named"
        );
        assert!(
            mux.calls().is_empty(),
            "Slay touches no pane at all: not moved, not focused, not closed"
        );
    }

    #[test]
    fn a_refused_signal_is_an_outcome_carrying_the_ports_own_words() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        processes.fail_next_terminate(TerminateError::Refused {
            argv: vec![
                "/bin/kill".to_owned(),
                "-TERM".to_owned(),
                "4321".to_owned(),
            ],
            stderr: "kill: 4321: No such process".to_owned(),
        });
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Slay",
            Command::SignalAgent {
                process: agent_process(),
            },
        );

        match outcome {
            ActionOutcome::Failed { action, detail } => {
                assert_eq!(action, "Slay");
                assert!(detail.contains("No such process"), "{detail}");
                assert!(
                    detail.contains("nothing was signalled"),
                    "the user must learn the agent is untouched: {detail}"
                );
            }
            other => panic!("a refused signal must be surfaced, got {other:?}"),
        }
    }

    /// Makes `dir` unwritable, so `Store::save`'s temp write fails — the only honest way to
    /// exercise a failing store without mocking one. Returns whether it worked: running as root
    /// ignores directory permissions, and a test that silently passed there would be worthless.
    #[cfg(unix)]
    fn make_unwritable(dir: &std::path::Path) -> bool {
        use std::os::unix::fs::PermissionsExt as _;
        let readonly = std::fs::Permissions::from_mode(0o500);
        std::fs::set_permissions(dir, readonly).is_ok()
            && std::fs::write(dir.join("probe"), b"x").is_err()
    }

    /// Puts `dir` back, so the temp directory can be cleaned up.
    #[cfg(unix)]
    fn make_writable(dir: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }

    #[cfg(unix)]
    #[test]
    fn a_later_success_never_masks_an_earlier_failure_in_the_same_action() {
        // Rename is two commands: save the local alias, then write it through to the harness's
        // own store. Reporting them one by one would let the second one's success replace the
        // first one's failure on the flash, and the user would read "Rename: claude-code updated
        // too" for an alias that was never saved.
        let dir = temp();
        let store = store_in(&dir);
        if !make_unwritable(dir.path()) {
            make_writable(dir.path());
            panic!("this test needs a directory it cannot write to; run it as a normal user");
        }

        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let batch = {
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &DEFAULT_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };
            execute_all(
                &effects,
                "Rename",
                vec![
                    Command::SaveTracking(TrackingState::default()),
                    Command::RenameNative {
                        card: card(),
                        title: "new".to_owned(),
                    },
                ],
            )
        };
        make_writable(dir.path());

        match batch.outcomes.as_slice() {
            [ActionOutcome::Failed { .. }, ActionOutcome::Done { .. }] => {}
            other => panic!("the save must fail and the write-through still run, got {other:?}"),
        }
        match batch.surfaced() {
            Some(ActionOutcome::Failed { action, detail }) => {
                assert_eq!(action, "Rename");
                assert!(!detail.is_empty(), "the store's own message must survive");
            }
            other => panic!("the failure must be what the user is shown, got {other:?}"),
        }
        assert_eq!(batch.failures().count(), 1, "every failure is recorded");
    }

    #[test]
    fn a_batch_with_no_failure_surfaces_its_last_outcome() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let batch = execute_all(
            &effects,
            "Rename",
            vec![
                Command::SaveTracking(TrackingState::default()),
                Command::RenameNative {
                    card: card(),
                    title: "new".to_owned(),
                },
            ],
        );

        match batch.surfaced() {
            Some(ActionOutcome::Done { summary }) => {
                assert!(summary.full.contains("claude-code"), "{summary:?}");
            }
            other => panic!("an all-successful batch reports its last step, got {other:?}"),
        }
        assert_eq!(batch.failures().count(), 0);
    }

    #[test]
    fn a_successful_rename_names_the_new_title_in_its_flash() {
        // The rename overlay's confirmation flash: a rename used to surface only "claude-code
        // updated too", which confirms *something* happened without confirming *what* — exactly
        // the gap that let a mistyped rename go unnoticed. The new title itself must be in what
        // the user reads, title-first.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let batch = execute_all(
            &effects,
            "Rename",
            vec![
                Command::SaveTracking(TrackingState::default()),
                Command::RenameNative {
                    card: card(),
                    title: "fix wezterm".to_owned(),
                },
            ],
        );

        match batch.surfaced() {
            Some(ActionOutcome::Done { summary }) => {
                // `done()` prefixes every summary with the action's own word ("Rename: "), which
                // `UiState::report` renders verbatim as the flash — so "title-first" means right
                // after that prefix, not at the very start of the string.
                assert!(
                    summary.full.starts_with("Rename: \"fix wezterm\""),
                    "the new title must lead the summary (right after the action word), got \
                     {summary:?}"
                );
                assert!(summary.full.contains("claude-code"), "{summary:?}");
            }
            other => panic!("a successful rename must confirm the new title, got {other:?}"),
        }
    }

    /// `SpawnShell` (r2 F-8): `WezTerm`'s default program at the folder, in a new tab; no Harness is
    /// asked and no receipt is minted. The Portal choice with no usable Portal is unavailable and
    /// asks the mux nothing.
    #[test]
    fn a_shell_spawn_runs_the_default_program_and_mints_no_receipt() {
        use agentlemancer_core::plan::{ShellPlacement, ShellSpawnRequest};
        use agentlemancer_core::ports::{SpawnProgram, SpawnSpec};
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters: Vec<Box<dyn HarnessAdapter>> = Vec::new();
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Plain,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };
        let shell = |placement| {
            Command::SpawnShell(ShellSpawnRequest {
                cwd: PathBuf::from("/w/repo-fix"),
                placement,
            })
        };

        let batch = execute_all(&effects, "Go to", vec![shell(ShellPlacement::NewTab)]);
        assert!(
            matches!(batch.outcomes.as_slice(), [ActionOutcome::Done { .. }]),
            "{:?}",
            batch.outcomes
        );
        assert!(batch.receipts.is_empty(), "a shell is no Session");
        match mux.calls().as_slice() {
            [MuxCall::Spawn(spec)] => assert_eq!(
                spec,
                &SpawnSpec {
                    cwd: PathBuf::from("/w/repo-fix"),
                    program: SpawnProgram::Default,
                    placement: Placement::NewTab,
                }
            ),
            other => panic!("exactly one default-program spawn, got {other:?}"),
        }

        let outcome = execute_outcome(&effects, "Go to", shell(ShellPlacement::Portal));
        assert!(
            matches!(outcome, ActionOutcome::Unavailable { .. }),
            "{outcome:?}"
        );
        assert_eq!(
            mux.calls().len(),
            1,
            "the unavailable Portal asked the mux nothing"
        );
    }

    #[test]
    fn a_port_error_becomes_a_failed_outcome_carrying_the_ports_own_message() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        mux.fail_next_spawn(MuxError::CommandFailed {
            argv: vec!["cli".to_owned(), "spawn".to_owned()],
            stderr: "no such pane".to_owned(),
        });
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Resurrect",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/tmp"),
                kind: SpawnKind::Resume {
                    session: SessionId::new("s1".to_owned()),
                },
                placement: Placement::SplitRight,
            }),
        );

        match outcome {
            ActionOutcome::Failed { action, detail } => {
                assert_eq!(action, "Resurrect");
                assert!(detail.contains("no such pane"), "{detail}");
            }
            other => panic!("a refused spawn must be a Failed outcome, got {other:?}"),
        }
    }

    #[test]
    fn a_resurrect_asks_its_own_programs_adapter_for_the_resume_command_line() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let _outcome = execute_outcome(
            &effects,
            "Resurrect",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Resume {
                    session: SessionId::new("odd id".to_owned()),
                },
                placement: Placement::SplitRight,
            }),
        );

        match mux.calls().as_slice() {
            [MuxCall::Spawn(spec)] => {
                assert_eq!(spec.cwd, PathBuf::from("/w"));
                let agentlemancer_core::ports::SpawnProgram::Argv(argv) = &spec.program else {
                    panic!("a Resurrect runs its Harness, got {:?}", spec.program);
                };
                assert_eq!(
                    argv.to_vec(),
                    vec![
                        "stub".to_owned(),
                        "--resume".to_owned(),
                        "odd id".to_owned()
                    ],
                    "the session id reaches argv verbatim, never re-quoted"
                );
            }
            other => panic!("exactly one spawn must be attempted, got {other:?}"),
        }
    }

    #[test]
    fn a_native_rename_that_is_unsupported_is_an_outcome_not_a_crash() {
        // The local alias was already saved by the `SaveTracking` that precedes this command, so
        // the user's rename stands; this only says the harness's own title did not follow.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Unsupported);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Rename",
            Command::RenameNative {
                card: card(),
                title: "new".to_owned(),
            },
        );

        match outcome {
            ActionOutcome::Failed { action, detail } => {
                assert_eq!(action, "Rename");
                assert!(detail.contains("alias"), "{detail}");
            }
            other => panic!("an unsupported rename must be surfaced, got {other:?}"),
        }
    }

    #[test]
    fn a_command_for_a_program_with_no_adapter_is_reported_rather_than_panicked_on() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let outcome = execute_outcome(
            &effects,
            "Summon",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::Opencode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
        );

        match outcome {
            ActionOutcome::Failed { detail, .. } => {
                assert!(detail.contains("opencode"), "{detail}");
                assert!(detail.contains("found none"), "{detail}");
            }
            other => panic!("a missing adapter must be surfaced, got {other:?}"),
        }
        assert!(
            mux.calls().is_empty(),
            "nothing may be attempted at the mux without a command line to run"
        );
    }

    #[test]
    fn append_right_never_rotates_and_portal_rotates_only_the_default_arrival() {
        // The whole of the mode's reach, in one table. `t` and `w` say "send it somewhere"
        // outright and no mode reinterprets that (ADR-0005), so exactly one cell is `true`.
        for decided in [
            Placement::SplitRight,
            Placement::NewTab,
            Placement::NewWindow,
        ] {
            assert!(
                !rotates(&DEFAULT_CONFIG, decided),
                "append-right rotates nothing: {decided:?}"
            );
        }
        assert!(rotates(&PORTAL_CONFIG, Placement::SplitRight));
        assert!(!rotates(&PORTAL_CONFIG, Placement::NewTab));
        assert!(!rotates(&PORTAL_CONFIG, Placement::NewWindow));
    }

    /// An `Effects` over these ports, in Portal mode, remembering `portal`.
    macro_rules! portal_effects {
        ($mux:expr, $processes:expr, $adapters:expr, $store:expr, $portal:expr) => {
            Effects {
                mux: $mux,
                processes: $processes,
                adapters: $adapters,
                store: $store,
                config: &PORTAL_CONFIG,
                portal: $portal,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            }
        };
    }

    #[test]
    fn a_portal_arrival_rotates_through_the_portal_and_reports_what_to_remember() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.set_spawned_pane(PaneId::new(42));
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(
            &mux,
            &processes,
            &adapters,
            &store,
            ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
        );

        let executed = execute(
            &effects,
            "Resurrect",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
        );

        match mux.calls().as_slice() {
            [MuxCall::SpawnIntoPortal { arrival, .. }] => {
                assert_eq!(arrival.portal, PaneId::new(5));
            }
            other => panic!("exactly one rotation must be attempted, got {other:?}"),
        }
        assert_eq!(
            executed.portal,
            Some(Portal {
                pane: Some(PaneId::new(42)),
                witness: Some(crate::sidecar::PortalWitness {
                    tty: None,
                    cwd: None,
                }),
            }),
            "the shell must be told what the rotation actually did, not what it intended"
        );
        assert!(
            executed.degradations.is_empty(),
            "expected `executed.degradations` to be empty, got {:?}",
            executed.degradations
        );
        match executed.outcome {
            ActionOutcome::Done { summary } => {
                assert!(summary.full.contains("Portal"), "{summary:?}");
                assert!(
                    summary.full.contains("still running"),
                    "the banished Session's agent is untouched, and the user must be told: \
                     {summary:?}"
                );
            }
            other => panic!("a healthy rotation must succeed, got {other:?}"),
        }
    }

    /// Slice-6 review F-4: "in the Portal" from the go-to picker, through `execute_all` with a
    /// valid designated Portal. One `spawn_into_portal` of `WezTerm`'s default program at the
    /// worktree's folder; the Portal's occupant is parked and the newcomer becomes the Portal; no
    /// Harness and no receipt, in the clean rotation and in both post-arrival half-failures; and a
    /// rotation that failed before arriving is reported, never retried or opened elsewhere.
    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "Four mux answers, each with its whole batch spelled out."
    )]
    fn a_shell_spawn_in_the_portal_rotates_it_with_the_default_program_and_mints_no_receipt() {
        use agentlemancer_core::plan::{ShellPlacement, ShellSpawnRequest};
        use agentlemancer_core::ports::{SpawnProgram, SpawnSpec};
        let shell_in_portal = || {
            vec![Command::SpawnShell(ShellSpawnRequest {
                cwd: PathBuf::from("/w/repo-fix"),
                placement: ShellPlacement::Portal,
            })]
        };
        let one_default_rotation = |mux: &FakeMux| match mux.calls().as_slice() {
            [MuxCall::SpawnIntoPortal { spec, arrival }] => {
                assert_eq!(
                    spec,
                    &SpawnSpec {
                        cwd: PathBuf::from("/w/repo-fix"),
                        program: SpawnProgram::Default,
                        placement: Placement::SplitRight,
                    }
                );
                assert_eq!(arrival.portal, PaneId::new(5));
            }
            other => panic!("exactly one rotation of the default program, got {other:?}"),
        };
        let dir = temp();
        let store = store_in(&dir);
        let processes = FakeProcessTable::new();
        let adapters: Vec<Box<dyn HarnessAdapter>> = Vec::new();
        let portal = || ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1));

        // A clean rotation: the occupant parked, the newcomer the Portal, witnessed by this call.
        let mux = FakeMux::new();
        mux.set_spawned_pane(PaneId::new(42));
        mux.set_portal_witness(None, Some(PathBuf::from("/w/repo-fix")));
        let effects = portal_effects!(&mux, &processes, &adapters, &store, portal());
        let batch = execute_all(&effects, "Go to", shell_in_portal());
        one_default_rotation(&mux);
        match batch.outcomes.as_slice() {
            [ActionOutcome::Done { summary }] => {
                assert!(summary.full.contains("opened in the Portal"), "{summary:?}");
                assert!(
                    summary.full.contains("Shadowrealm, still running"),
                    "{summary:?}"
                );
            }
            other => panic!("a healthy rotation succeeds, got {other:?}"),
        }
        assert_eq!(
            batch.portal,
            Some(Portal {
                pane: Some(PaneId::new(42)),
                witness: Some(crate::sidecar::PortalWitness {
                    tty: None,
                    cwd: Some(PathBuf::from("/w/repo-fix")),
                }),
            })
        );
        assert_eq!(batch.receipts, Vec::new(), "a shell is no Session");
        assert_eq!(batch.degradations, Vec::new());

        // The newcomer landed but the occupant could not be parked: still a success, the newcomer
        // still the Portal (unwitnessed), the failure said, nothing retried, no receipt.
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::BanishFailedAfterArrival {
            newcomer: 42,
            occupant: 5,
            reason: "wezterm refused the move".to_owned(),
        });
        let effects = portal_effects!(&mux, &processes, &adapters, &store, portal());
        let batch = execute_all(&effects, "Go to", shell_in_portal());
        one_default_rotation(&mux);
        assert!(
            matches!(batch.outcomes.as_slice(), [ActionOutcome::Done { .. }]),
            "{:?}",
            batch.outcomes
        );
        assert_eq!(
            batch.portal,
            Some(Portal {
                pane: Some(PaneId::new(42)),
                witness: None,
            })
        );
        match batch.degradations.as_slice() {
            [notice] => assert!(
                notice.detail.contains("wezterm refused the move"),
                "{}",
                notice.detail
            ),
            other => panic!("the unparked occupant is said once, got {other:?}"),
        }
        assert_eq!(batch.receipts, Vec::new());

        // The newcomer landed but the user was not taken there: a success with the notice, the
        // Portal not re-pointed by a landing this call could not finish, no receipt.
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::ArrivedButNotActivated {
            newcomer: 42,
            reason: "the mux refused the activation".to_owned(),
        });
        let effects = portal_effects!(&mux, &processes, &adapters, &store, portal());
        let batch = execute_all(&effects, "Go to", shell_in_portal());
        one_default_rotation(&mux);
        match batch.outcomes.as_slice() {
            [ActionOutcome::Done { summary }] => {
                assert!(summary.full.contains("not taken there"), "{summary:?}");
            }
            other => panic!("the shell really did open, got {other:?}"),
        }
        assert_eq!(batch.portal, None);
        match batch.degradations.as_slice() {
            [notice] => assert!(
                notice.detail.contains("the mux refused the activation"),
                "{}",
                notice.detail
            ),
            other => panic!("the unfinished landing is said once, got {other:?}"),
        }
        assert_eq!(batch.receipts, Vec::new());

        // The Portal pane was not there: reported, and never opened somewhere else instead.
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::MoveTargetUnresolved {
            expected: "the Portal pane 5 to be there".to_owned(),
            found: "no such pane".to_owned(),
        });
        let effects = portal_effects!(&mux, &processes, &adapters, &store, portal());
        let batch = execute_all(&effects, "Go to", shell_in_portal());
        one_default_rotation(&mux);
        assert!(
            matches!(batch.outcomes.as_slice(), [ActionOutcome::Failed { .. }]),
            "{:?}",
            batch.outcomes
        );
        assert_eq!(batch.portal, None);
        assert_eq!(batch.receipts, Vec::new());
    }

    #[test]
    fn a_portal_arrival_with_none_designated_appends_and_says_so_with_the_remedy() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(&mux, &processes, &adapters, &store, ValidatedPortal::NONE);

        let executed = execute(
            &effects,
            "Summon",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
        );

        // Two calls now, not one: the append, then the fresh listing auto-designation needs to
        // witness the pane it just placed (`ADR-0007`). The listing is deliberately *after* the
        // placement — a pane created this instant is in no earlier list.
        match mux.calls().as_slice() {
            [MuxCall::Spawn(spec), MuxCall::ListPanes] => {
                assert_eq!(spec.placement, Placement::SplitRight);
            }
            other => panic!("it must fall back to a plain append, got {other:?}"),
        }
        // This `FakeMux` reports no panes, so the newcomer cannot be witnessed and is *not*
        // adopted — which is the honest half of the same rule: nothing is designated on evidence
        // that was not obtained. The remedy notice therefore still stands, exactly as before.
        assert!(
            executed.portal.is_none(),
            "an unwitnessable newcomer is never adopted as the Portal"
        );
        match executed.degradations.as_slice() {
            [notice, not_adopted] => {
                assert_eq!(notice.severity, NoticeSeverity::Degraded);
                assert!(notice.detail.contains("gentle portal"), "{}", notice.detail);
                assert!(
                    notice.detail.contains("press `p`"),
                    "the notice must name the picker key by full word, not just any letter p: {}",
                    notice.detail
                );
                assert!(
                    not_adopted.detail.contains("did not become the Portal"),
                    "and why it was not adopted either: {}",
                    not_adopted.detail
                );
            }
            other => panic!("the user must be told the mode is not working, got {other:?}"),
        }
    }

    #[test]
    fn a_portal_arrival_with_none_designated_adopts_the_pane_it_landed_in() {
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        // The newcomer as the fresh listing sees it: this is what witnesses the designation.
        mux.set_panes(vec![PaneObservation {
            is_active: false,
            pane: PaneId::new(1),
            tab: TabId::new(3),
            tab_title: None,
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            tty: Some(TtyName::new("ttys009".to_owned())),
            cwd: Some(PathBuf::from("/w")),
            pane_title: None,
            is_zoomed: false,
        }]);
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(&mux, &processes, &adapters, &store, ValidatedPortal::NONE);

        let executed = execute(
            &effects,
            "Summon",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
        );

        match executed.portal {
            Some(ref portal) => {
                assert_eq!(portal.pane, Some(PaneId::new(1)));
                assert_eq!(
                    portal
                        .witness
                        .as_ref()
                        .and_then(|witness| witness.tty.clone()),
                    Some(TtyName::new("ttys009".to_owned())),
                    "witnessed from the same listing that adopted it, or the next arrival would \
                     refuse it"
                );
            }
            None => panic!("the newcomer becomes the Portal"),
        }
        assert!(
            executed.degradations.is_empty(),
            "the mode is working now: the remedy the user is told about must not be to fix it, \
             got {:?}",
            executed.degradations
        );
        match executed.outcome {
            ActionOutcome::Done { ref summary } => assert!(
                summary.full.contains("Portal"),
                "the flash must say the arrival became the Portal: {summary:?}"
            ),
            ref other => panic!("the arrival itself succeeded, got {other:?}"),
        }
    }

    #[test]
    fn a_portal_pane_that_is_gone_falls_back_to_appending_rather_than_picking_another() {
        // ADR-0005: never guess a Portal. The arrival still happens — at the right edge — and the
        // notice names both ways to designate one again.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::MoveTargetUnresolved {
            expected: "the designated Portal pane 5".to_owned(),
            found: "3 panes, none with that id".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(
            &mux,
            &processes,
            &adapters,
            &store,
            ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
        );

        let executed = execute(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );

        // The rotation, the append, then the listing auto-designation witnesses the newcomer with
        // (`ADR-0007`). This `FakeMux` reports no panes, so nothing is adopted and the remembered
        // Portal is left exactly as it was — ADR-0005's "the remembered Portal is not cleared".
        match mux.calls().as_slice() {
            [
                MuxCall::MovePaneIntoPortal { .. },
                MuxCall::MovePane { placement, .. },
                MuxCall::ListPanes,
            ] => {
                assert_eq!(*placement, Placement::SplitRight);
            }
            other => panic!("the rotation is tried, then the append, got {other:?}"),
        }
        match executed.outcome {
            ActionOutcome::Done { .. } => {}
            other => panic!("the pane did arrive, so this is not a failure: {other:?}"),
        }
        match executed.degradations.as_slice() {
            [notice, not_adopted] => {
                assert!(notice.detail.contains("gentle portal"), "{}", notice.detail);
                assert!(
                    not_adopted.detail.contains("did not become the Portal"),
                    "{}",
                    not_adopted.detail
                );
            }
            other => panic!("the fall-back must be surfaced, got {other:?}"),
        }
        assert!(
            executed.portal.is_none(),
            "a failed rotation whose newcomer could not be witnessed teaches the shell nothing \
             new to remember"
        );
    }

    #[test]
    fn a_rotation_that_failed_for_any_other_reason_is_a_failure_not_a_fall_back() {
        // Only "the Portal pane is not there" is worked around. Anything else means the mux was
        // reached and something happened; retrying the arrival could double it.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::CommandFailed {
            argv: vec!["cli".to_owned(), "split-pane".to_owned()],
            stderr: "No space for split!".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(
            &mux,
            &processes,
            &adapters,
            &store,
            ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
        );

        let executed = execute(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );

        match executed.outcome {
            ActionOutcome::Failed { detail, .. } => {
                assert!(detail.contains("No space for split"), "{detail}");
            }
            other => panic!("it must be surfaced, not worked around, got {other:?}"),
        }
        assert_eq!(
            mux.calls().len(),
            1,
            "nothing is retried: the arrival may already have half-happened"
        );
    }

    #[test]
    fn a_park_failure_after_a_call_arrival_is_success_not_a_second_move() {
        // FIX 1 (BLOCKER): `BanishFailedAfterArrival` means the newcomer already landed in the
        // Portal. Before this fix `portal_gone` could not tell that apart from "nothing was
        // attempted" and would fall back to a *second* move/spawn — this pins the inverse: no
        // second mux call, and the outcome is a success carrying a degradation notice that names
        // both panes.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.fail_next_portal_arrival(MuxError::BanishFailedAfterArrival {
            newcomer: 12,
            occupant: 5,
            reason: "wezterm refused the move".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(
            &mux,
            &processes,
            &adapters,
            &store,
            ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
        );

        let executed = execute(
            &effects,
            "Call",
            Command::MovePane {
                pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                placement: Placement::SplitRight,
            },
        );

        assert_eq!(
            mux.calls().len(),
            1,
            "the arrival already landed; nothing may be retried or re-attempted, got {:?}",
            mux.calls()
        );
        match executed.outcome {
            ActionOutcome::Done { summary } => {
                assert!(summary.full.contains("12"), "{summary:?}");
            }
            other => panic!("the newcomer really did arrive, so this is a success, got {other:?}"),
        }
        match executed.degradations.as_slice() {
            [notice] => {
                assert!(notice.detail.contains("12"), "{}", notice.detail);
                assert!(notice.detail.contains('5'), "{}", notice.detail);
                assert!(
                    notice.detail.contains("wezterm refused the move"),
                    "{}",
                    notice.detail
                );
            }
            other => panic!("the degradation must be surfaced, got {other:?}"),
        }
        assert_eq!(
            executed.portal,
            Some(Portal {
                pane: Some(PaneId::new(12)),
                witness: None,
            }),
            "the Portal really is occupied by the newcomer; the Shadowrealm tab is not guessed at"
        );
    }

    #[test]
    fn a_park_failure_names_the_displaced_occupant_the_way_the_picker_does_when_it_was_observed() {
        // `ADR-0007`: the rotation's own displaced-occupant/park-failure notice is one of the
        // named prose surfaces — this exercises `rotated_with_banish_failure` directly, with the
        // previous occupant's pane populated in `Effects::panes` (unlike the newcomer, which is
        // brand new and stays bare — covered by `a_park_failure_after_a_call_arrival_is_success_
        // not_a_second_move` above).
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let panes = [PaneObservation {
            is_active: false,
            pane: PaneId::new(5),
            tab: TabId::new(1),
            window: WindowId::new(1),
            workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
            cwd: Some(PathBuf::from("/w/agentlemancer")),
            tty: Some(TtyName::new("ttys004".to_owned())),
            tab_title: None,
            pane_title: None,
            is_zoomed: false,
        }];
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &panes,
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let executed = rotated_with_banish_failure(
            &effects,
            "Call",
            "moved",
            12,
            5,
            "wezterm refused the move",
        );

        match executed.outcome {
            ActionOutcome::Done { summary } => {
                assert!(summary.full.contains("pane 12"), "{summary:?}");
            }
            other => panic!("the arrival half landed, so this is a success: {other:?}"),
        }
        match executed.degradations.as_slice() {
            [notice] => {
                assert!(notice.detail.contains("pane 12"), "{}", notice.detail);
                assert!(
                    notice
                        .detail
                        .contains("the pane in /w/agentlemancer (pane 5)"),
                    "the displaced occupant, observed this tick, is named in full: {}",
                    notice.detail
                );
            }
            other => panic!("the degradation must be surfaced, got {other:?}"),
        }
    }

    /// `ADR-0026`: `wezterm cli`'s stderr is another program's bytes. Every footer and notice
    /// that quotes a mux error — a failed command, a park failure, an arrival that did not take
    /// the user there, a Portal that was gone — carries it minted, never raw.
    #[test]
    fn mux_error_text_reaches_footers_and_notices_minted() {
        const HOSTILE: &str = "no such pane\u{1b}]0;pwned\u{7}\u{202e}\nforged line";
        fn assert_inert(text: &str) {
            for raw in ['\u{1b}', '\u{7}', '\u{202e}', '\n'] {
                assert!(!text.contains(raw), "{raw:?} survived: {text:?}");
            }
            assert!(
                text.contains("<U+001B>"),
                "the ESC is shown encoded: {text:?}"
            );
            assert!(
                text.contains("forged line"),
                "the readable rest stays: {text:?}"
            );
        }
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };
        let hostile = || agentlemancer_core::ports::MuxError::CommandFailed {
            argv: vec!["activate-pane".to_owned()],
            stderr: HOSTILE.to_owned(),
        };

        mux.fail_next_activate(hostile());
        match execute_outcome(
            &effects,
            "Jump",
            Command::Activate(VerifiedPane::for_test(PaneId::new(9), TickId::new(1))),
        ) {
            ActionOutcome::Failed { detail, .. } => assert_inert(&detail),
            other => panic!("a refused activate is a failure, got {other:?}"),
        }

        let parked = rotated_with_banish_failure(&effects, "Call", "moved", 12, 5, HOSTILE);
        let (_, unactivated) = super::arrived_unactivated(&effects, "Call", "moved", 12, HOSTILE);
        let gone = fell_back(
            &effects,
            super::done("Call", "moved"),
            PaneId::new(3),
            &hostile(),
        );
        for notices in [parked.degradations, vec![unactivated], gone.degradations] {
            match notices.as_slice() {
                [notice] => assert_inert(&notice.detail),
                other => panic!("one notice each, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_park_failure_after_a_spawn_arrival_is_success_not_a_second_spawn() {
        // The Resurrect/Summon half of FIX 1: the same invariant, through `spawn_into_portal`.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        mux.set_spawned_pane(PaneId::new(42));
        mux.fail_next_portal_arrival(MuxError::BanishFailedAfterArrival {
            newcomer: 42,
            occupant: 5,
            reason: "wezterm refused the move".to_owned(),
        });
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = portal_effects!(
            &mux,
            &processes,
            &adapters,
            &store,
            ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
        );

        let executed = execute(
            &effects,
            "Resurrect",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::SplitRight,
            }),
        );

        match mux.calls().as_slice() {
            [MuxCall::SpawnIntoPortal { .. }] => {}
            other => panic!(
                "exactly one spawn attempt — never a second `claude` process for the same \
                 arrival, got {other:?}"
            ),
        }
        match executed.outcome {
            ActionOutcome::Done { .. } => {}
            other => panic!("the pane really did arrive, so this is a success: {other:?}"),
        }
        assert_eq!(executed.degradations.len(), 1);
        assert_eq!(
            executed.portal,
            Some(Portal {
                pane: Some(PaneId::new(42)),
                witness: None,
            })
        );
    }

    #[test]
    fn a_send_somewhere_is_never_rotated_even_in_portal_mode() {
        for placement in [Placement::NewTab, Placement::NewWindow] {
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let effects = portal_effects!(
                &mux,
                &processes,
                &adapters,
                &store,
                ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1))
            );

            let _executed = execute(
                &effects,
                "Call",
                Command::MovePane {
                    pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                    placement,
                },
            );

            match mux.calls().as_slice() {
                [
                    MuxCall::MovePane {
                        placement: asked, ..
                    },
                ] => assert_eq!(*asked, placement),
                other => panic!("`t`/`w` must reach the mux unrotated, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_spawn_is_placed_through_the_configs_own_arrival_decision() {
        // End-to-end through `execute`, not just the pure helper: a real `Effects` carrying a
        // real `Config` reaches the mux's own `SpawnSpec`.
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let _outcome = execute_outcome(
            &effects,
            "Summon",
            Command::Spawn(SpawnRequest {
                gone_folder: None,
                harness: HarnessKind::ClaudeCode,
                cwd: PathBuf::from("/w"),
                kind: SpawnKind::Fresh,
                placement: Placement::NewTab,
            }),
        );

        match mux.calls().as_slice() {
            [MuxCall::Spawn(spec)] => assert_eq!(spec.placement, Placement::NewTab),
            other => panic!("exactly one spawn must be attempted, got {other:?}"),
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "One sweep over every notice; the word list is most of it."
    )]
    fn every_notice_uses_the_vocabulary_and_none_of_the_words_context_avoids() {
        // NIT 20: the same sweep `agentlemancer-ui`'s key map runs, extended to the shell's own
        // user-facing notice strings — CONTEXT.md's "Avoid" lists bind what the user reads
        // wherever it is written, not only in the key map that first teaches the words.
        const AVOIDED: [&str; 37] = [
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
            "spawn",
            "launch",
            "start",
            "revive",
            "restart",
            "resume",
            "kill",
            "terminate",
            "goto",
            "fetch",
            "grab",
            "attach",
            "stop",
            "delete",
            "dismiss",
            "remove",
            "activate",
            "retitle",
            "relabel",
            // Shadowrealm's Avoid list (CONTEXT.md) — "Portal"/"portal" is the one
            // carve-out, stripped below exactly as `agentlemancer-ui`'s sweep strips it.
            "limbo",
            "parking",
            "crypt",
            "hidden",
        ];

        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &[],
            now: TEST_NOW,
            words: Words::Necromancer,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        let notices: Vec<Notice> = vec![
            no_portal_designated_notice(Words::Necromancer),
            disqualified_portal_notice(PortalDisqualification::OwnPane, Words::Necromancer),
            disqualified_portal_notice(PortalDisqualification::InShadowrealm, Words::Necromancer),
            fell_back(
                &effects,
                done("Call", "moved"),
                PaneId::new(5),
                &MuxError::MoveTargetUnresolved {
                    expected: "the designated Portal pane".to_owned(),
                    found: "3 panes, none with that id".to_owned(),
                },
            )
            .degradations
            .remove(0),
            rotated_with_banish_failure(
                &effects,
                "Call",
                "moved",
                12,
                5,
                "wezterm refused the move",
            )
            .degradations
            .remove(0),
        ];

        for notice in &notices {
            let text = format!("{} {}", notice.summary, notice.detail).to_lowercase();
            let stripped = text.replace("Portal", "").replace("portal", "");
            let words: Vec<&str> = stripped
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|word| !word.is_empty())
                .collect();
            for avoided in AVOIDED {
                assert!(
                    !words.contains(&avoided),
                    "{:?} uses the avoided word {avoided:?}: {text}",
                    notice.summary
                );
            }
        }
    }

    #[test]
    fn portal_notice_summaries_and_the_displaced_noun_translate_in_plain_words() {
        // Wave B (`ADR-0015`): the four Portal-notice *summaries* this wave routed, plus
        // `displaced`'s own earned noun (`Session`/`session`, `ADR-0007`'s QA finding) — the
        // necromancer spelling is what `Display`/`compact`-adjacent call sites keep
        // byte-identical everywhere else in this crate, so this only checks the plain column
        // actually differs. Detail bodies are deliberately out of this wave's scope and stay
        // as written (`ADR-0015`'s own inventory).
        let dir = temp();
        let store = store_in(&dir);
        let mux = FakeMux::new();
        let processes = FakeProcessTable::new();
        let adapters = claude(RenameAnswer::Succeeds);
        let occupants = [PaneOccupant {
            commands: Vec::new(),
            pane: PaneId::new(5),
            harness: Some(HarnessKind::ClaudeCode),
            card_title: Some("tracked".to_owned()),
            command: None,
        }];
        let plain_effects = Effects {
            mux: &mux,
            processes: &processes,
            adapters: &adapters,
            store: &store,
            config: &DEFAULT_CONFIG,
            portal: ValidatedPortal::NONE,
            portal_disqualified: None,
            own_pane: None,
            panes: &[],
            occupants: &occupants,
            now: TEST_NOW,
            words: Words::Plain,
            window_raise: WindowRaise::Unavailable,
            worktree_remover: &crate::test_doubles::StubWorktreeRemover,
            branch_deleter: &crate::test_doubles::StubBranchDeleter,
            removal_reader: &crate::test_doubles::StubRemovalReader,
        };

        assert_eq!(
            no_portal_designated_notice(Words::Plain).summary,
            "no landing pane designated"
        );
        assert_eq!(
            disqualified_portal_notice(PortalDisqualification::OwnPane, Words::Plain).summary,
            "landing pane refused"
        );
        let fell = fell_back(
            &plain_effects,
            done("Call", "moved"),
            PaneId::new(5),
            &MuxError::MoveTargetUnresolved {
                expected: "the designated Portal pane".to_owned(),
                found: "3 panes, none with that id".to_owned(),
            },
        );
        assert_eq!(fell.degradations[0].summary, "landing pane unavailable");

        let rotated = rotated_with_banish_failure(
            &plain_effects,
            "Bring here",
            "started",
            12,
            5,
            "wezterm refused the move",
        );
        assert!(
            rotated.degradations[0]
                .detail
                .contains("the session that was there"),
            "a Session-occupied pane earns the plain noun too: {:?}",
            rotated.degradations[0].detail
        );
    }

    /// The footer's **remedy-first budget**, from the side that composes the prose (`ADR-0007`).
    ///
    /// These are the success lines' half of the same defect the refusal tiers close: a flash whose
    /// news — "it is now your Portal", "still running" — arrives after a pane description that
    /// has already spent the whole footer. The measurement is
    /// [`agentlemancer_ui::render::wrap_footer_message`], the same call the renderer makes, so what is
    /// pinned here is what is on screen and not an estimate of it.
    mod footer_budget {
        use super::{
            DEFAULT_CONFIG, PORTAL_CONFIG, RenameAnswer, TEST_NOW, claude, store_in, temp,
        };
        use crate::execute::{Effects, RaiseAsked, WindowRaise, execute};
        use crate::portal::ValidatedPortal;
        use agentlemancer_core::domain::{
            HarnessKind, PaneId, Placement, TabId, TickId, VerifiedPane, WindowId,
        };
        use agentlemancer_core::lexicon::Words;
        use agentlemancer_core::plan::{Command, SpawnKind, SpawnRequest};
        use agentlemancer_core::ports::fakes::{FakeMux, FakeProcessTable};
        use agentlemancer_core::ports::{PaneObservation, TtyName};
        use agentlemancer_ui::render::{FOOTER_MAX_LINES, wrap_footer_message};
        use agentlemancer_ui::{ActionOutcome, FooterMessage, PaneOccupant};
        use std::path::PathBuf;

        /// The pane a QA session actually designates: a real temp folder, spelled whole because
        /// `ADR-0007` refuses to shorten a path — sixty cells that used to eat the whole footer.
        const LONG_FOLDER: &str =
            "/private/var/folders/j7/9m2q1c0d5s3b4v6n8x0z1y2w0000gn/T/agentlemancer-e2e";

        fn long_pane(pane: u64) -> PaneObservation {
            PaneObservation {
                is_active: false,
                pane: PaneId::new(pane),
                tab: TabId::new(1),
                window: WindowId::new(1),
                workspace: agentlemancer_core::ports::DEFAULT_WORKSPACE.to_owned(),
                cwd: Some(PathBuf::from(LONG_FOLDER)),
                tty: Some(TtyName::new("ttys004".to_owned())),
                tab_title: None,
                pane_title: None,
                is_zoomed: false,
            }
        }

        fn zsh_in(pane: u64) -> PaneOccupant {
            PaneOccupant {
                commands: Vec::new(),
                pane: PaneId::new(pane),
                harness: None,
                card_title: None,
                command: Some("zsh".to_owned()),
            }
        }

        /// A pane the sidebar itself would name — `PaneOccupant::card_title` is `Some` exactly
        /// when a tracked Card's *verified* pane is this one.
        fn card_in(pane: u64, title: &str) -> PaneOccupant {
            PaneOccupant {
                commands: Vec::new(),
                pane: PaneId::new(pane),
                harness: Some(HarnessKind::ClaudeCode),
                card_title: Some(title.to_owned()),
                command: None,
            }
        }

        /// One Portal rotation's flash: the Portal is pane 5, holding whatever `occupants` say,
        /// and the newcomer lands in pane 12 — so what is displaced and what arrives are two
        /// different panes, the way a real rotation has them.
        fn rotation_summary(occupants: &[PaneOccupant]) -> FooterMessage {
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            mux.set_spawned_pane(PaneId::new(12));
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let panes = [long_pane(12), long_pane(5)];
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &PORTAL_CONFIG,
                portal: ValidatedPortal::for_test(Some(PaneId::new(5)), TickId::new(1)),
                portal_disqualified: None,
                own_pane: None,
                panes: &panes,
                occupants,
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            summary_of(
                execute(
                    &effects,
                    "Resurrect",
                    Command::Spawn(SpawnRequest {
                        gone_folder: None,
                        harness: HarnessKind::ClaudeCode,
                        cwd: PathBuf::from("/w"),
                        kind: SpawnKind::Fresh,
                        placement: Placement::SplitRight,
                    }),
                )
                .outcome,
            )
        }

        /// The footer as the renderer would draw `summary` at `width`, joined into one string.
        fn footer(summary: &FooterMessage, width: u16) -> String {
            let lines = wrap_footer_message(summary, width);
            assert!(
                lines.len() <= usize::from(FOOTER_MAX_LINES),
                "the budget is fixed at {FOOTER_MAX_LINES} lines: {lines:?}"
            );
            lines.join(" ")
        }

        /// The one `Done` summary a `Command` produced, or a panic naming what came instead.
        fn summary_of(outcome: ActionOutcome) -> FooterMessage {
            match outcome {
                ActionOutcome::Done { summary } => summary,
                other => panic!("this command must succeed against healthy ports, got {other:?}"),
            }
        }

        /// The bridge's two other-window Jump flashes (`ADR-0036`) keep their news at every
        /// supported width: that `WezTerm` was asked to raise the window, or that agentlemancer cannot
        /// and which command lets it — the pane id kept, nothing cut.
        #[test]
        fn a_jump_into_another_window_keeps_its_news_at_every_supported_width() {
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let own = PaneObservation {
                window: WindowId::new(7),
                ..long_pane(2)
            };
            let panes = [own, long_pane(12)];
            let occupants = [card_in(12, "fix the sidebar")];
            let accept = |_asked: &RaiseAsked| Ok(());
            for (window_raise, news) in [
                (WindowRaise::Bridge(&accept), "asked WezTerm to raise"),
                (
                    WindowRaise::Unavailable,
                    "`gentle integration install wezterm`",
                ),
            ] {
                let effects = Effects {
                    mux: &mux,
                    processes: &processes,
                    adapters: &adapters,
                    store: &store,
                    config: &DEFAULT_CONFIG,
                    portal: ValidatedPortal::NONE,
                    portal_disqualified: None,
                    own_pane: Some(PaneId::new(2)),
                    panes: &panes,
                    occupants: &occupants,
                    now: TEST_NOW,
                    words: Words::Necromancer,
                    window_raise,
                    worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                    branch_deleter: &crate::test_doubles::StubBranchDeleter,
                    removal_reader: &crate::test_doubles::StubRemovalReader,
                };
                let summary = summary_of(
                    execute(
                        &effects,
                        "Jump",
                        Command::Activate(VerifiedPane::for_test(PaneId::new(12), TickId::new(4))),
                    )
                    .outcome,
                );
                for width in [30, 49, 200] {
                    let footer = footer(&summary, width);
                    assert!(footer.contains(news), "{width} cells: {footer:?}");
                    assert!(footer.contains("pane 12"), "{width} cells: {footer:?}");
                    assert!(!footer.contains("focused"), "{width} cells: {footer:?}");
                    assert!(!footer.contains('…'), "{width} cells: {footer:?}");
                }
            }
        }

        #[test]
        fn an_auto_designation_flash_keeps_its_news_at_every_supported_width() {
            // A Call under `arrivals.mode = "portal"` with nothing designated yet: the pane it
            // lands in becomes the Portal, and *that* is the news. The pane description is what pays
            // for it at a real sidebar width.
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            mux.set_panes(vec![long_pane(12)]);
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let panes = [long_pane(12)];
            let occupants = [zsh_in(12)];
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &PORTAL_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &panes,
                occupants: &occupants,
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let summary = summary_of(
                execute(
                    &effects,
                    "Call",
                    Command::MovePane {
                        pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                        placement: Placement::SplitRight,
                    },
                )
                .outcome,
            );

            for width in [30, 49, 200] {
                let footer = footer(&summary, width);
                assert!(
                    footer.contains("it is now your Portal"),
                    "{width} cells: the news is what the flash is for: {footer:?}"
                );
                assert!(
                    footer.contains("pane 12"),
                    "{width} cells: the pane id degrades, but is never dropped: {footer:?}"
                );
                assert!(
                    !footer.contains('…'),
                    "{width} cells: a written shorter form, never a cut one: {footer:?}"
                );
            }
            assert!(
                footer(&summary, 200).contains(LONG_FOLDER),
                "with room for it, the pane is described the way the picker does"
            );
            assert!(
                !footer(&summary, 30).contains("/private"),
                "at MIN_WIDTH the description is what is spent, down to the bare id"
            );
        }

        #[test]
        fn an_auto_designation_flash_translates_in_plain_words() {
            // Wave B (`ADR-0015`): the same scenario as
            // `an_auto_designation_flash_keeps_its_news_at_every_supported_width`, in `words:
            // Words::Plain` — "landing pane", never "Portal".
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            mux.set_panes(vec![long_pane(12)]);
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let panes = [long_pane(12)];
            let occupants = [zsh_in(12)];
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &PORTAL_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &panes,
                occupants: &occupants,
                now: TEST_NOW,
                words: Words::Plain,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let summary = summary_of(
                execute(
                    &effects,
                    "Bring here",
                    Command::MovePane {
                        pane: VerifiedPane::for_test(PaneId::new(12), TickId::new(4)),
                        placement: Placement::SplitRight,
                    },
                )
                .outcome,
            );

            let footer = footer(&summary, 200);
            assert!(footer.contains("it is now your landing pane"), "{footer:?}");
        }

        #[test]
        fn a_rotation_flash_keeps_its_shadowrealm_reassurance_at_every_supported_width() {
            // Whatever was in the Portal is now out of sight. "Still running" is the whole
            // reassurance — without it, a user reads a rotation as having killed something.
            let summary = rotation_summary(&[zsh_in(5)]);

            for width in [30, 49, 200] {
                let footer = footer(&summary, width);
                assert!(
                    footer.contains("Shadowrealm") && footer.contains("still running"),
                    "{width} cells: where it went, and that it is unharmed: {footer:?}"
                );
                assert!(
                    footer.contains("pane 12"),
                    "{width} cells: the pane id degrades, but is never dropped: {footer:?}"
                );
                assert!(
                    !footer.contains('…'),
                    "{width} cells: a written shorter form, never a cut one: {footer:?}"
                );
            }
            assert!(
                footer(&summary, 200).contains(LONG_FOLDER),
                "with room for it, the Portal is described the way the picker does"
            );
        }

        #[test]
        fn a_rotation_calls_a_displaced_shell_a_pane_and_never_a_session() {
            // QA, wave 21: a Portal is very often a plain shell the user pointed `gentle portal` at
            // before ever putting an agent in it. Announcing that "the Session that was there" is
            // in the Shadowrealm claims a Session `gentle doctor` cannot show — the prime directive's
            // "never lie about state", in a success flash. `Session` is CONTEXT.md vocabulary and
            // is spent only on something this tick knows is one.
            let summary = rotation_summary(&[zsh_in(5)]);

            for form in [&summary.full, &summary.compact] {
                assert!(
                    form.contains("Shadowrealm") && form.contains("still running"),
                    "the reassurance is unchanged, only the noun: {form:?}"
                );
                assert!(
                    !form.contains("Session"),
                    "nothing here observed a Session: {form:?}"
                );
                assert!(
                    form.contains("the pane that was there") || form.contains("the pane there"),
                    "and what it is instead is true of any occupant: {form:?}"
                );
            }
        }

        #[test]
        fn a_rotation_still_says_session_when_this_tick_verified_one_there() {
            // The other half of the same rule: `PaneOccupant::card_title` is `Some` exactly when a
            // tracked Card's *verified* pane is this one, so the word is earned rather than
            // assumed — and it comes from the occupants list `describe` already reads at this
            // site, never a second derivation.
            let summary = rotation_summary(&[card_in(5, "fix the sidebar")]);

            for form in [&summary.full, &summary.compact] {
                assert!(
                    form.contains("Session") && form.contains("still running"),
                    "a Session displaced by a rotation is still called a Session: {form:?}"
                );
            }
        }

        #[test]
        fn a_summary_with_no_pane_to_shed_is_the_same_words_in_both_forms() {
            // `done` versus `done_tiered`: a line that names no pane has no clause to give up, and
            // claiming otherwise would mean a second, shorter spelling of it existed to drift.
            let dir = temp();
            let store = store_in(&dir);
            let mux = FakeMux::new();
            let processes = FakeProcessTable::new();
            let adapters = claude(RenameAnswer::Succeeds);
            let effects = Effects {
                mux: &mux,
                processes: &processes,
                adapters: &adapters,
                store: &store,
                config: &DEFAULT_CONFIG,
                portal: ValidatedPortal::NONE,
                portal_disqualified: None,
                own_pane: None,
                panes: &[],
                occupants: &[],
                now: TEST_NOW,
                words: Words::Necromancer,
                window_raise: WindowRaise::Unavailable,
                worktree_remover: &crate::test_doubles::StubWorktreeRemover,
                branch_deleter: &crate::test_doubles::StubBranchDeleter,
                removal_reader: &crate::test_doubles::StubRemovalReader,
            };

            let summary = summary_of(
                execute(
                    &effects,
                    "Summon",
                    Command::Spawn(SpawnRequest {
                        gone_folder: None,
                        harness: HarnessKind::ClaudeCode,
                        cwd: PathBuf::from("/w"),
                        kind: SpawnKind::Fresh,
                        placement: Placement::SplitRight,
                    }),
                )
                .outcome,
            );

            assert_eq!(summary.full, summary.compact);
        }
    }
}

/// Acceptance coverage for A8 (`ADR-0020`, D16, D17d): `remove_worktree`'s own two-tier
/// rendering, reaching this module's own crate-private function directly — a **new** module,
/// never the pre-existing `mod tests` above (that one is off limits to every run after the
/// architect; this mirrors `crates/agentlemancer/src/run.rs`'s own `archive_undo_tests`, the
/// precedent for exactly this pattern).
#[cfg(test)]
mod worktree_removal_tests {
    use super::remove_worktree;
    use crate::removal::{ProofInputs, RemovalReader};
    use agentlemancer_core::domain::WorktreeTarget;
    use agentlemancer_core::git_facts::{BranchName, GitFailure, Oid};
    use agentlemancer_core::lexicon::Words;
    use agentlemancer_core::ports::{WorktreeRemoveError, WorktreeRemover};
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    use agentlemancer_ui::{ActionOutcome, NoticeScope, NoticeSeverity};
    use std::path::{Path, PathBuf};

    /// Where the worktree's folder is, for `read_back`'s real `folder_presence`.
    enum Folder {
        Present,
        Gone,
        /// A regular file at the path: `folder_presence` reads it `Unknown`.
        Unreadable,
    }

    /// A temp root and a worktree folder in the state the test names.
    struct World {
        _dir: tempfile::TempDir,
        root: PathBuf,
        toplevel: PathBuf,
    }

    fn world(folder: &Folder) -> World {
        let dir = super::tests::temp();
        let root = dir.path().join("repo");
        let toplevel = dir.path().join("fix-1234");
        let made = std::fs::create_dir_all(&root).and_then(|()| match folder {
            Folder::Present => std::fs::create_dir_all(&toplevel),
            Folder::Gone => Ok(()),
            Folder::Unreadable => std::fs::write(&toplevel, b"not a folder"),
        });
        if let Err(error) = made {
            panic!("the fixture must be creatable: {error}");
        }
        World {
            _dir: dir,
            root,
            toplevel,
        }
    }

    fn target(world: &World) -> WorktreeTarget {
        match WorktreeTarget::for_test(world.root.clone(), world.toplevel.clone()) {
            Some(target) => target,
            None => panic!("distinct root/toplevel must mint"),
        }
    }

    /// A listing that names the worktree, does not, or fails.
    struct Listing(Result<bool, &'static str>, PathBuf);

    impl RemovalReader for Listing {
        fn listed(&self, root: &Path) -> Result<Vec<PathBuf>, GitFailure> {
            match &self.0 {
                Ok(true) => Ok(vec![root.to_path_buf(), self.1.clone()]),
                Ok(false) => Ok(vec![root.to_path_buf()]),
                Err(found) => Err(GitFailure {
                    expected: "the listing".to_owned(),
                    found: (*found).to_owned(),
                    at: ElapsedMillis::new(0),
                }),
            }
        }

        fn branch_tip(
            &self,
            _root: &Path,
            _branch: &BranchName,
        ) -> Result<Option<Oid>, GitFailure> {
            panic!("the offer has no branch step")
        }

        fn proof_inputs(
            &self,
            _root: &Path,
            _branch: &BranchName,
        ) -> Result<ProofInputs, GitFailure> {
            panic!("the offer has no branch step")
        }

        fn lock(
            &self,
            _root: &Path,
            _toplevel: &Path,
        ) -> agentlemancer_core::worktree_remove::LockReading {
            agentlemancer_core::worktree_remove::LockReading::Unlocked
        }
    }

    /// A remover answering `error`, after doing `then` to the folder — "removes, then fails".
    struct Remover {
        answer: fn() -> Result<(), WorktreeRemoveError>,
        removes: bool,
    }

    impl WorktreeRemover for Remover {
        fn remove(&self, target: &WorktreeTarget) -> Result<(), WorktreeRemoveError> {
            if self.removes {
                let _ = std::fs::remove_dir_all(target.toplevel());
            }
            (self.answer)()
        }

        fn read_loss(
            &self,
            _target: &WorktreeTarget,
        ) -> agentlemancer_core::worktree_remove::LossReading {
            agentlemancer_core::worktree_remove::LossReading::Unread {
                found: "this double reads nothing".to_owned(),
            }
        }

        fn force_remove(
            &self,
            force: &agentlemancer_core::worktree_remove::ConfirmedForce,
        ) -> Result<(), WorktreeRemoveError> {
            self.remove(force.removal().target())
        }
    }

    fn refused() -> Result<(), WorktreeRemoveError> {
        Err(WorktreeRemoveError::CommandFailed {
            argv: vec!["git".to_owned(), "worktree".to_owned(), "remove".to_owned()],
            stderr: "fatal: 'fix-1234' contains modified or untracked files, use --force\n\
                     hint: commit first"
                .to_owned(),
        })
    }

    fn every_error() -> [fn() -> Result<(), WorktreeRemoveError>; 5] {
        [
            || {
                Err(WorktreeRemoveError::Unavailable {
                    bin: PathBuf::from("git"),
                    source: std::io::Error::new(std::io::ErrorKind::NotFound, "no git"),
                })
            },
            || {
                Err(WorktreeRemoveError::Timeout {
                    argv: vec!["git".to_owned()],
                    after_millis: 5_000,
                })
            },
            || {
                Err(WorktreeRemoveError::FolderGone {
                    folder: PathBuf::from("/elsewhere"),
                })
            },
            refused,
            || {
                Err(WorktreeRemoveError::CommandFailedUnusable {
                    argv: vec!["git".to_owned()],
                })
            },
        ]
    }

    #[test]
    fn a_success_names_the_worktree_and_earns_no_degradation() {
        for (words, expected) in [
            (Words::Necromancer, "fix-1234 removed"),
            (Words::Plain, "fix-1234 deleted"),
        ] {
            let world = world(&Folder::Gone);
            let remover = Remover {
                answer: || Ok(()),
                removes: false,
            };
            let reader = Listing(Ok(false), world.toplevel.clone());
            let executed = remove_worktree(&remover, &reader, "Delete", &target(&world), words);
            match executed.outcome {
                ActionOutcome::Done { summary } => {
                    assert_eq!(summary.full, expected, "words={words:?}");
                    assert_eq!(summary.compact, expected, "words={words:?}");
                }
                other => panic!("a successful removal must report Done: {other:?}"),
            }
            assert_eq!(executed.degradations, Vec::new());
        }
    }

    #[test]
    fn a_removal_that_removes_and_then_fails_reports_the_world_never_the_error_as_a_claim() {
        // Operator ruling O1: every error variant, git having removed the worktree before it
        // failed — the read-back says gone, so the report says done, names what git or the
        // runner said, and never claims the folder "could not be removed".
        for answer in every_error() {
            let world = world(&Folder::Present);
            let remover = Remover {
                answer,
                removes: true,
            };
            let reader = Listing(Ok(false), world.toplevel.clone());
            let executed = remove_worktree(
                &remover,
                &reader,
                "Delete",
                &target(&world),
                Words::Necromancer,
            );
            match &executed.outcome {
                ActionOutcome::Done { summary } => assert_eq!(summary.full, "fix-1234 removed"),
                other => panic!("the world shows it gone: {other:?}"),
            }
            let notice = &executed.degradations[0];
            assert_eq!(notice.severity, NoticeSeverity::Degraded);
            assert_eq!(notice.scope, NoticeScope::Action);
            assert!(
                notice
                    .detail
                    .contains("is gone, though git reported an error"),
                "{notice:?}"
            );
            for claim in ["could not be removed", "was not removed", "already gone"] {
                assert!(!notice.detail.contains(claim), "{claim}: {notice:?}");
            }
        }
    }

    #[test]
    fn a_refused_removal_says_what_was_read_back_and_what_git_wrote() {
        let world = world(&Folder::Present);
        let remover = Remover {
            answer: refused,
            removes: false,
        };
        let reader = Listing(Ok(true), world.toplevel.clone());
        let executed = remove_worktree(
            &remover,
            &reader,
            "Delete",
            &target(&world),
            Words::Necromancer,
        );
        match &executed.outcome {
            ActionOutcome::Failed { detail, .. } => {
                assert_eq!(detail, "fix-1234 was not removed");
            }
            other => panic!("git refused and the world shows it there: {other:?}"),
        }
        let detail = &executed.degradations[0].detail;
        let lines: Vec<&str> = detail.lines().collect();
        assert!(
            lines[0].starts_with("git did not remove the worktree "),
            "{detail}"
        );
        assert!(lines[0].ends_with("; it is still there"), "{detail}");
        assert_eq!(lines[1], "what git wrote:");
        assert_eq!(
            lines[2],
            "  fatal: 'fix-1234' contains modified or untracked files, use --force"
        );
        assert_eq!(lines[3], "  hint: commit first");
    }

    #[test]
    fn the_plain_vocabulary_shows_gits_lines_identically_because_git_is_never_translated() {
        let git_lines = |words| {
            let world = world(&Folder::Present);
            let remover = Remover {
                answer: refused,
                removes: false,
            };
            let reader = Listing(Ok(true), world.toplevel.clone());
            let executed = remove_worktree(&remover, &reader, "Delete", &target(&world), words);
            let detail = executed.degradations[0].detail.clone();
            detail
                .lines()
                .skip_while(|line| *line != "what git wrote:")
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        let necromancer = git_lines(Words::Necromancer);
        assert_eq!(necromancer.len(), 3, "{necromancer:?}");
        assert_eq!(git_lines(Words::Plain), necromancer);
    }

    #[test]
    fn every_error_with_every_world_earns_a_notice_stating_only_what_was_read() {
        let cases: [(Folder, Result<bool, &'static str>, &str); 5] = [
            (Folder::Present, Ok(false), "no longer lists the worktree"),
            (
                Folder::Gone,
                Ok(true),
                "is gone, but git still lists the worktree",
            ),
            (Folder::Unreadable, Ok(true), "still lists the worktree"),
            (
                Folder::Unreadable,
                Ok(false),
                "no longer lists the worktree",
            ),
            (Folder::Present, Err("refused"), "was removed is unknown"),
        ];
        for answer in every_error() {
            for (folder, listed, says) in &cases {
                let world = world(folder);
                let remover = Remover {
                    answer,
                    removes: false,
                };
                let reader = Listing(*listed, world.toplevel.clone());
                let executed =
                    remove_worktree(&remover, &reader, "Delete", &target(&world), Words::Plain);
                assert!(
                    matches!(executed.outcome, ActionOutcome::Failed { .. }),
                    "not gone: {executed:?}"
                );
                assert_eq!(executed.degradations.len(), 1, "{executed:?}");
                let detail = &executed.degradations[0].detail;
                assert!(detail.contains(says), "{says}: {detail}");
                for claim in [
                    "could not be removed",
                    "could not be deleted",
                    "already gone",
                ] {
                    assert!(!detail.contains(claim), "{claim}: {detail}");
                }
            }
        }
    }

    #[test]
    fn gits_raw_words_reach_the_notice_inert_never_filtered_away() {
        // Operator ruling O2: an ESC and a U+202E in git's stderr are both shown, escaped.
        let world = world(&Folder::Present);
        let remover = Remover {
            answer: || {
                Err(WorktreeRemoveError::CommandFailed {
                    argv: vec!["git".to_owned()],
                    stderr: "fatal: refused\u{1b}]0;pwned\u{07} \u{202e}evil".to_owned(),
                })
            },
            removes: false,
        };
        let reader = Listing(Ok(true), world.toplevel.clone());
        let executed = remove_worktree(
            &remover,
            &reader,
            "Delete",
            &target(&world),
            Words::Necromancer,
        );
        let detail = &executed.degradations[0].detail;
        assert!(
            !detail.contains('\u{1b}') && !detail.contains('\u{202e}'),
            "{detail:?}"
        );
        assert!(detail.contains("<U+001B>"), "{detail:?}");
        assert!(detail.contains("<U+202E>"), "{detail:?}");
        assert!(detail.contains("fatal: refused"), "{detail:?}");
    }
}

/// Rule Fo (`ADR-0055`): which results of `d`'s plain attempt arm a forced offer.
#[cfg(test)]
mod force_offer_tests {
    use std::path::{Path, PathBuf};

    use agentlemancer_core::domain::WorktreeTarget;
    use agentlemancer_core::git_facts::{BranchName, FolderPresence, GitAnswer, GitFailure, Oid};
    use agentlemancer_core::ports::{WorktreeRemoveError, WorktreeRemover};
    use agentlemancer_core::tick_schedule::ElapsedMillis;
    use agentlemancer_core::worktree_remove::{
        Answered, BranchChoice, BranchStep, ConfirmedForce, LockReading, LossReading, LossSet,
        NoForce, ShownDialog, WorktreeRemoval,
    };

    use super::{Forceable, force_after_refusal};
    use crate::removal::{
        Branch, Bury, ProofInputs, RemovalReader, RemovalReport, RemoverSaid, Worktree,
        WorktreeWorld,
    };

    /// A remover that reads `loss` and refuses everything else.
    struct Reads(fn() -> LossReading);

    impl WorktreeRemover for Reads {
        fn remove(&self, _target: &WorktreeTarget) -> Result<(), WorktreeRemoveError> {
            panic!("Rule Fo never removes")
        }
        fn read_loss(&self, _target: &WorktreeTarget) -> LossReading {
            (self.0)()
        }
        fn force_remove(&self, _force: &ConfirmedForce) -> Result<(), WorktreeRemoveError> {
            panic!("Rule Fo never forces")
        }
    }

    /// A reader whose lock is `lock`.
    struct Locked(LockReading);

    impl RemovalReader for Locked {
        fn listed(&self, _root: &Path) -> Result<Vec<PathBuf>, GitFailure> {
            panic!("Rule Fo reads no listing but the lock's")
        }
        fn branch_tip(
            &self,
            _root: &Path,
            _branch: &BranchName,
        ) -> Result<Option<Oid>, GitFailure> {
            panic!("no branch step")
        }
        fn proof_inputs(
            &self,
            _root: &Path,
            _branch: &BranchName,
        ) -> Result<ProofInputs, GitFailure> {
            panic!("no branch step")
        }
        fn lock(&self, _root: &Path, _toplevel: &Path) -> LockReading {
            self.0.clone()
        }
    }

    fn dirty() -> LossReading {
        LossSet::parse(b"? new.txt\0".to_vec(), Vec::new(), |_| Ok(true))
    }

    fn removal(from_dialog: bool) -> WorktreeRemoval {
        let target =
            WorktreeTarget::for_test(PathBuf::from("/w/repo"), PathBuf::from("/w/repo-feat"))
                .unwrap_or_else(|| panic!("a linked worktree"));
        let removal = WorktreeRemoval::for_test(target, BranchStep::NoBranch, None, Vec::new());
        if from_dialog {
            removal.with_answered(Answered::for_test(
                BranchChoice::NoBranch,
                ShownDialog {
                    branch: None,
                    open_panes: (0, Vec::new()),
                    buried: 0,
                },
            ))
        } else {
            removal
        }
    }

    fn world(listed: Result<bool, ()>, folder: FolderPresence) -> WorktreeWorld {
        WorktreeWorld {
            listed: listed.map_err(|()| GitFailure {
                expected: "the listing".to_owned(),
                found: "exit 128".to_owned(),
                at: ElapsedMillis::new(0),
            }),
            folder: GitAnswer::known(folder, ElapsedMillis::new(0)),
        }
    }

    fn report(said: RemoverSaid, world: WorktreeWorld) -> RemovalReport {
        RemovalReport {
            name: "repo-feat".to_owned(),
            path: PathBuf::from("/w/repo-feat"),
            buried: Vec::new(),
            worktree: Worktree::AfterError { said, world },
            bury: Bury::None,
            branch: Branch::None,
        }
    }

    fn git_wrote() -> RemoverSaid {
        RemoverSaid::GitWrote {
            stderr: "fatal: contains modified or untracked files\n".to_owned(),
        }
    }

    fn decide(removal: &WorktreeRemoval, report: &RemovalReport, lock: LockReading) -> Forceable {
        force_after_refusal((&Reads(dirty), &Locked(lock)), removal, report)
    }

    #[test]
    fn a_completed_refusal_of_d_read_back_listed_and_present_over_known_work_arms_the_offer() {
        let armed = decide(
            &removal(true),
            &report(git_wrote(), world(Ok(true), FolderPresence::Present)),
            LockReading::Unlocked,
        );
        let Forceable::Offer(offer) = armed else {
            panic!("an offer");
        };
        assert_eq!(offer.name(), "repo-feat");
        assert_eq!(
            offer.refused(),
            Some("fatal: contains modified or untracked files")
        );
        let silent = decide(
            &removal(true),
            &report(
                RemoverSaid::GitWroteNothing,
                world(Ok(true), FolderPresence::Present),
            ),
            LockReading::Unlocked,
        );
        let Forceable::Offer(offer) = silent else {
            panic!("an offer without git's words");
        };
        assert_eq!(offer.refused(), None);
    }

    #[test]
    fn every_other_result_arms_nothing_and_adds_no_line() {
        let present = || world(Ok(true), FolderPresence::Present);
        for (removal, report) in [
            // Not d's own dialog: the sweep, the CLI, the offer after a Bury.
            (removal(false), report(git_wrote(), present())),
            // Not started, timed out, folder missing: not a completed refusal.
            (
                removal(true),
                report(
                    RemoverSaid::NotRun {
                        bin: PathBuf::from("git"),
                        error: "no git".to_owned(),
                    },
                    present(),
                ),
            ),
            (
                removal(true),
                report(
                    RemoverSaid::TimedOut {
                        after_millis: 5_000,
                    },
                    present(),
                ),
            ),
            (removal(true), report(RemoverSaid::FolderMissing, present())),
            // Ended by a signal: not a completed refusal (D8.13), with or without a number.
            (
                removal(true),
                report(RemoverSaid::Signaled { signal: Some(15) }, present()),
            ),
            (
                removal(true),
                report(RemoverSaid::Signaled { signal: None }, present()),
            ),
            // Read-back: gone, partly gone, unread listing.
            (
                removal(true),
                report(git_wrote(), world(Ok(false), FolderPresence::Gone)),
            ),
            (
                removal(true),
                report(git_wrote(), world(Ok(true), FolderPresence::Gone)),
            ),
            (
                removal(true),
                report(git_wrote(), world(Err(()), FolderPresence::Present)),
            ),
        ] {
            assert!(matches!(
                decide(&removal, &report, LockReading::Unlocked),
                Forceable::NotApplicable
            ));
        }
        let mut removed = report(git_wrote(), present());
        removed.worktree = Worktree::Removed;
        assert!(matches!(
            decide(&removal(true), &removed, LockReading::Unlocked),
            Forceable::NotApplicable
        ));
    }

    #[test]
    fn a_refusal_that_arms_nothing_says_why_in_one_of_adr_0055s_lines() {
        let refused = report(git_wrote(), world(Ok(true), FolderPresence::Present));
        let reason = |lock| match decide(&removal(true), &refused, lock) {
            Forceable::NoOffer(why) => why.line(),
            Forceable::NotApplicable | Forceable::Offer(_) => panic!("a no-offer reason"),
        };
        assert_eq!(
            reason(LockReading::Locked),
            "no forced deletion is offered: it is locked"
        );
        assert_eq!(
            reason(LockReading::Unread {
                found: "no entry".to_owned()
            }),
            "no forced deletion is offered: what it holds could not be read"
        );
        let clean = |ports: (&dyn WorktreeRemover, &dyn RemovalReader)| {
            force_after_refusal(ports, &removal(true), &refused)
        };
        let empty = Reads(|| LossSet::parse(Vec::new(), Vec::new(), |_| Ok(true)));
        let Forceable::NoOffer(why) = clean((&empty, &Locked(LockReading::Unlocked))) else {
            panic!("no offer");
        };
        assert_eq!(why, NoForce::NotUncommittedWork);
        let unread = Reads(|| LossReading::Unread {
            found: "timed out".to_owned(),
        });
        let Forceable::NoOffer(why) = clean((&unread, &Locked(LockReading::Unlocked))) else {
            panic!("no offer");
        };
        assert_eq!(why, NoForce::Unread);
    }
}
