//! The nine port traits — `Mux`, `ProcessInspector`, `OpenFileProbe`, `HarnessAdapter`,
//! `WorktreeRemover`, `WorktreePruner`, `WorktreeCreator`, `BranchDeleter`, and `LedgerReader`
//! (with its `LedgerReaderSet`, from the private `ledger` submodule) — and the observation and
//! error types their signatures need.
//!
//! Definitions only: this module contains no I/O and no decisions. It is the seam between
//! the pure core and the shell, so everything crossing it is owned data (`String`, `Vec`,
//! `PathBuf`) and every identifier is a newtype (PRINCIPLES.md "Ownership before
//! cleverness", "Types").
//!
//! Four ports vary by external implementation (ARCHITECTURE.md "Dependency strategy"):
//! `Mux` varies with *how we talk to* `WezTerm`, `ProcessInspector` with the OS process
//! table, `OpenFileProbe` with the OS file table (ADR-0028), `HarnessAdapter` with the
//! Harness itself. Anything with a cheap local
//! substitute — our own data dir, a **read** of `git`, the terminal — is concrete, not a port.
//! [`WorktreeRemover`], [`WorktreePruner`], [`WorktreeCreator`] and [`BranchDeleter`] each have
//! a single real adapter and were added for a different reason (`ADR-0020`, `ADR-0042`,
//! `ADR-0043`, `ADR-0056`): they are the program's only git writes — the destructive removal,
//! the prune of stale registrations, the creation that runs the repository's own hooks, and the
//! local branch deletion — and their own docs explain why that earns each a seam a read never
//! needed. [`LedgerReader`] is a port by `ADR-0049`.
//!
//! Observations are values, not views: each one describes what was true at the instant it
//! was read and is stale the moment it is returned. Nothing here carries a `TickId`; the
//! tick is stamped once, by the shell, on the `TickSnapshot` that bundles a whole pass, so
//! an observation can never claim a tick it was not gathered in. That is what makes
//! `VerifiedPane` minting trustworthy (ARCHITECTURE.md "Cross-cutting invariants").
//!
//! Every port is best-effort by documented policy: it reads other programs' processes,
//! files, and databases, all of which change under us by design (Hyrum's Law). Degradation
//! is therefore *data* — `HarnessReach`, `Option` fields, `skipped` vectors — never a
//! fabricated value and never a panic (No Silent Failures).

use std::io;
use std::path::PathBuf;

use crate::domain::{
    AttributedProcess, CardId, HarnessKind, PaneId, Placement, SessionId, SessionListing,
    SkippedSession, TabId, Timestamp, VerifiedPane, WindowId,
};
use crate::lineage::LineageFacts;

#[cfg(feature = "fakes")]
pub mod fakes;

mod ledger;
pub use ledger::{
    DuplicateLedgerReader, LEDGER_CHUNK_BYTES, LedgerReadError, LedgerReader, LedgerReaderSet,
    LedgerReaders, LedgerRequest, LedgerStep, LedgerWatchPlan, ReadBudget, ReadCost, Retry,
};

/// The name of a terminal device, as the reporting harness spells it.
///
/// The join between the two OS-facing ports: `Mux` reports which tty a pane is attached to,
/// `ProcessInspector` reports which processes are attached to a tty, and matching them is
/// how a Session's process is tied to a pane.
///
/// Opaque and verbatim — no normalization, no `/dev/` prefixing, no validation. Two
/// spellings of one device (`ttys004` and `/dev/ttys004`) are therefore two *different*
/// names, and matching them is a bug in the production adapters, not something this type
/// papers over: normalizing here would let a mismatch pass silently, which is how a Card
/// ends up pointing at the wrong pane (prime directive, Parse Don't Validate — the parse
/// happens once, in the adapter that knows the platform's spelling).
///
/// Ordering is lexicographic and carries no meaning beyond keying ordered maps.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TtyName(String);

impl TtyName {
    /// Wraps a tty name exactly as the reporting harness wrote it.
    #[must_use]
    pub fn new(name: String) -> Self {
        Self(name)
    }

    /// The raw name — for building the process-inspection invocation and for comparison
    /// against the mux's own spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// An OS process id, as observed.
///
/// Observed only, and deliberately weak evidence: a pid is recycled by the OS, and the
/// files that name one (Claude Code's `sessions/<pid>.json`) outlive the process they
/// describe. A pid therefore never establishes that a Session is alive on its own — that
/// requires a `ProcessObservation` for the same pid in the same pass, and even then it is
/// one signal among several (Defense in Depth). Never a guess: when the corroboration is
/// missing, the Card is `Unknown`, not `Idle`.
///
/// Unsigned because every process listing agentlemancer reads prints a positive decimal;
/// ordering is numeric and means nothing but identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pid(u32);

impl Pid {
    /// Wraps an observed process id.
    #[must_use]
    pub const fn new(pid: u32) -> Self {
        Self(pid)
    }

    /// The raw pid — for correlating against a harness's own pid-keyed files, for display,
    /// and (only ever through an [`AttributedProcess`]) for
    /// building Slay's `kill` invocation.
    ///
    /// **Amended 2026-08 (ADR-0004).** This doc used to read "never for signalling: agentlemancer
    /// never sends a signal to an observed process". Slay makes that false, and the honest
    /// statement is narrower and stronger: agentlemancer signals a process only on the user's direct,
    /// confirmed command, only `SIGTERM`, and only a pid that arrived inside an
    /// `AttributedProcess` — which nothing outside this crate can mint. A bare `Pid` still
    /// signals nothing, anywhere.
    #[must_use]
    pub const fn as_u32(self) -> u32 {
        self.0
    }
}

/// The mux workspace agentlemancer banishes panes into — the **Shadowrealm**'s whole identity
/// (`ADR-0009`'s 2026-08-10 addendum).
///
/// Lives here, in the pure core, rather than beside the `wezterm cli` argv builders that write
/// it, because it is what **Rule W reads**: being in the Shadowrealm is an observation about a
/// pane ([`PaneObservation::workspace`]), not a remembered id, and the rule that decides the badge
/// may not depend on an adapter crate. The production adapter names this constant when it builds
/// the Banish invocation, so the string written and the string read are one value.
///
/// A one-way door in the weak sense that matters: it is what a `SwitchToWorkspace` binding in a
/// user's own `wezterm.lua` has to spell, and renaming it would strand every window a previous
/// agentlemancer banished into. Deliberately the same word as the tab title agentlemancer still writes as a
/// courtesy, and deliberately not that constant — the two are different doors
/// (`workspace_hiding_mechanics.rs`'s own note on this).
pub const SHADOWREALM_WORKSPACE: &str = "shadowrealm";

/// The name `WezTerm` gives the workspace every window starts in, and therefore the workspace of
/// every pane nobody placed anywhere — verified literal (`workspace_hiding_mechanics.rs`'s `Q1b`, and
/// `wezterm cli spawn --help`: "The default name is \"default\"").
///
/// Two uses, both of which need the *name* rather than "not the Shadowrealm": it is the target
/// `gentle shadowrealm release` renames the Shadowrealm into (`rename-workspace shadowrealm default`,
/// which merges — `workspace_hiding_mechanics.rs`'s `Q4c`), and it is what a report says a released window
/// went back to.
pub const DEFAULT_WORKSPACE: &str = "default";

/// One pane as the mux reported it in one pass.
///
/// A plain observation: the pane existed when the snapshot was taken and may be gone
/// already. It is not an action target — acting requires the `VerifiedPane` typestate that
/// `reconcile` mints from the current tick's observations.
///
/// `tab` and `window` are carried because focus across OS windows is best-effort
/// (`wezterm#3542`): the honest surfacing of that limitation needs to know which window a
/// pane lives in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneObservation {
    /// The pane's id.
    pub pane: PaneId,
    /// The tab the pane belongs to.
    pub tab: TabId,
    /// The OS window the pane's tab belongs to.
    pub window: WindowId,
    /// The **workspace** of the window this pane's tab belongs to, exactly as `wezterm cli list`
    /// reports it — literally [`DEFAULT_WORKSPACE`] for a window nobody placed anywhere.
    ///
    /// This is the Shadowrealm's whole identity (`ADR-0009`'s 2026-08-10 addendum): Rule W badges
    /// a Card whose verified pane reports [`SHADOWREALM_WORKSPACE`], and Rule J refuses Jump into
    /// one, from **this** observation alone — nothing is remembered, nothing is adopted, and no
    /// title is read back. `WezTerm` draws one workspace at a time and does not draw the others at
    /// all, which is what makes "alive, still working, out of sight" true of the window as well as
    /// of the pane.
    ///
    /// A property of the *window*, not of the pane: two panes in one window always agree, whichever
    /// tab they sit in (`workspace_hiding_mechanics.rs`'s `Q1b`). Owned `String` and not an `Option`: every
    /// entry of every listing carries it, and a production adapter that cannot read one fails the
    /// **whole** call (`MuxError::Unparseable`) rather than defaulting it — a defaulted
    /// `"default"` would silently un-badge every banished Card and switch off a refusal that is
    /// true, which is the fabrication `parse_pane_list` already refuses to perform for `cwd` and
    /// `tty`.
    pub workspace: String,
    /// The pane's working directory, already stripped from the mux's `file://` URL form by
    /// the production adapter (Parse, Don't Validate — downstream code cannot re-encounter
    /// the raw URL). `None` when the mux reported none, or reported a remote host: an
    /// honest absence, so the pane simply joins no Crypt rather than joining a guessed one.
    pub cwd: Option<PathBuf>,
    /// The tty this pane is attached to, used to join against `ProcessObservation`. `None`
    /// when the mux reported none — the pane's processes are then unknowable, which
    /// derives `Unknown`, never `Dead`.
    pub tty: Option<TtyName>,
    /// The title of the tab this pane belongs to, exactly as `wezterm cli list` reports it.
    /// `None` when the mux reported none.
    ///
    /// **Amended `ADR-0009` (2026-08-10 addendum).** This field used to be what a *remembered*
    /// Shadowrealm `TabId` was confirmed against before being trusted for anything (FIX 4) — that
    /// whole scheme retired with the tab-based Shadowrealm: being banished is read from
    /// [`Self::workspace`] alone, nothing is remembered, and this field is never read back by
    /// agentlemancer to find or confirm anything.
    /// `agentlemancer_system::wezterm::SHADOWREALM_TAB_TITLE` is still written on every banished tab,
    /// purely as a courtesy for a user who visits the Shadowrealm — set, never read.
    pub tab_title: Option<String>,
    /// Whether this pane is **its own tab's** active pane — what `WezTerm` calls keyboard focus
    /// (`docs/wezterm.md`: "whichever pane currently has terminal keyboard focus; it changes
    /// every time you click or use a pane-navigation key").
    ///
    /// The one focus fact `wezterm cli list` reports, and the whole basis of touch-to-target
    /// (`ADR-0017`). Read as a `bool` rather than an `Option<bool>` for the same reason
    /// `PaneGeometry` reads `is_zoomed` that way: a listing with no such field is an older mux,
    /// and `false` is the honest reading of "this pane was never reported active".
    ///
    /// **Per tab, and that is a real limit — but the limit is narrower than "one per tab".**
    /// *At most* one pane per tab carries it, and a tab may report **none**: the committed
    /// fixture (`agentlemancer-ui`'s own targeting suite, and the listing QA captured) holds a whole
    /// window every one of whose panes is inactive, which is what an unfocused window looks like.
    /// This doc asserted "exactly one" until that fixture disproved it (`ADR-0017`, D7).
    ///
    /// Nothing in `wezterm cli` names a window's active **tab** (`ADR-0005`, spike Q3c), and
    /// nothing names the active **window** either. So this can never answer "which pane is the
    /// user looking at" across tabs or windows, and every rule built on it must **under-report
    /// rather than guess** — `agentlemancer_ui::touched_pane` states its own version of that, and
    /// builds a *transition* out of this field rather than trusting the level.
    pub is_active: bool,
    /// Whether this pane is the **zoomed** pane of its tab, as `wezterm cli list` reports it
    /// (`is_zoomed`). A tab with a zoomed pane shows that pane alone, which is what A3's
    /// zoom clause reads: focus on a zoomed tab looks at the zoomed pane only (`ADR-0029`).
    /// `false` for a listing with no such field — an older mux — exactly as `is_active` reads.
    pub is_zoomed: bool,
    /// The pane's own title, as set by the process running in it via `OSC 0` — distinct
    /// from [`Self::tab_title`], which is the tab's title. `None` when the mux reported none.
    ///
    /// The omp Harness's documented state grammar (`π <` busy, `π >` idle, `π !` waiting) is
    /// written into this field by the running omp process and read back by
    /// `agentlemancer_core::reconcile::pane_title_signal` (the pane-title input channel,
    /// `ARC 13`). It is another program's bytes: it reaches a terminal only through the
    /// inert boundary, and it is never liveness.
    pub pane_title: Option<String>,
}

/// What `wezterm cli list-clients` said about focus this tick (`ADR-0029`, Q6 seq 2).
///
/// Only [`Self::Known`] is a focus claim; `reconcile` joins its pane to this tick's
/// [`PaneObservation`] for the tab and zoom facts. Every other reading — and a `Known` pane no
/// observation names — clears nothing, so an absence can never read as *looked at*. The known
/// limit: `focused_pane_id` persists when `WezTerm` loses OS focus (measured on the operator's
/// machine, A-Q21), and nothing in the listing marks the loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusReading {
    /// Every listed client that names a focused pane names this one.
    Known(PaneId),
    /// The mux listed no client at all — a headless mux (`[]`, measured).
    NoClients,
    /// Clients were listed, and none carried a non-null `focused_pane_id`.
    NoFocusField,
    /// Several clients named distinct focused panes; none is picked.
    Ambiguous,
    /// The listing could not be obtained or parsed this tick — the shell's mapping of a
    /// [`MuxError`] from [`Mux::focus`].
    Unreachable,
}

/// The mux's own report that this process's pane would draw over a sibling — how many columns
/// it may draw before it does (2026-09-08, the Arc 7 live smoke).
///
/// **What it describes.** `WezTerm` nightly `20260810` can leave a pane's *terminal* size wider
/// than the room the tab's layout gives it: a `--top-level` sidebar in an already-split tab
/// reports the whole region's width, and a Banish out of that tab leaves it there for good
/// (`docs/wezterm-notes.md`, "2026-09-08"). The pane then paints its full width across its neighbours —
/// the sidebar drawn "almost fullscreen, layered on top". The pty is the only size a TUI can ask
/// for, so the report has to come from the mux, which knows both numbers.
///
/// **Under-report, never guess.** An adapter that cannot see geometry answers `None`, and so does
/// one whose report shows no intrusion; a `Some` is a positive claim, from one listing, that the
/// own pane's rect runs into `neighbour`'s left edge in the same tab at overlapping rows. A zoomed
/// tab never produces one — a zoomed pane's reported rect does not describe where it sits
/// (`investigate_overlay.rs`, Q4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawLimit {
    /// How many columns the own pane may draw from its left edge before the divider in front of
    /// `neighbour` — the width the layout actually gave it.
    pub columns: u16,
    /// The width the mux reports for the own pane — the number the pty is lying with.
    pub reported: u64,
    /// The nearest pane to the right whose region the reported width runs into.
    pub neighbour: PaneId,
    /// That pane's left edge inside the tab, in cells.
    pub neighbour_left: u64,
}

/// One process the process table reported in one pass — on a tty, or on none at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessObservation {
    /// The process id.
    pub pid: Pid,
    /// The tty it is attached to — the same spelling that was asked for, passed through
    /// verbatim so the join against `PaneObservation::tty` cannot drift.
    ///
    /// `None` for a process with **no controlling terminal**: a detached or background agent
    /// (`claude bg-pty-host`, a daemon, a scripted run), which the process table reports with an
    /// empty tty column (`??` on macOS, `?` under procps). Such a process is observed and
    /// reported rather than dropped, because a Session's own harness store can name its pid and
    /// `reconcile`'s Rule L1 needs that pid to be *findable* to confirm it is running — a
    /// detached Session that was never listed had no liveness path at all.
    ///
    /// An absent tty is an absence in every join, and deliberately so: every per-tty rule
    /// (Rule L2's occupancy, Rule V's C-tty pool, Rule P's Slay candidates) matches
    /// `Some(tty) == Some(tty)` and therefore never sees these processes. A process on no tty
    /// occupies no pane, and it must never become the occupant — or the Slay target — of one.
    pub tty: Option<TtyName>,
    /// The kernel's own accounting name for the process (`ucomm`), verbatim. Carried for
    /// diagnostics and display: truncated by both kernels (16 bytes on macOS, 15 on Linux) and,
    /// for a process that re-execs into a versioned binary named by its version string (see
    /// `args`), not even the harness's name at all — `agentlemancer_system::ps` documents exactly
    /// this with a live example. The core deliberately applies no heuristics to this field: no
    /// state, and no classification of what harness owns the process, is ever derived from it
    /// here — the one classification `reconcile` reads is `harness`, and the shell computed
    /// that. Correlating a Session to a process for liveness still happens by pid and tty
    /// (Rule L, Rule V), never by inspecting `command` or `args`.
    pub command: String,
    /// The process's argv, space-joined, exactly as the process table's `args` column printed
    /// it — `argv[0]` (the executable path or bare name the process was invoked with) followed
    /// by its arguments, verbatim and unparsed. Requested *last* in the `ps` invocation
    /// (`agentlemancer_system::ps`) so that an argument containing spaces cannot shift where the
    /// pid or `command` column was read from.
    ///
    /// Like `command`, this is carried for diagnostics and display, and it is the material the
    /// conservative, evidence-based harness-attribution rule in
    /// `agentlemancer_agents::recognition::recognize_agent_process` reads — path components of
    /// `argv[0]`/`argv[1]`, never a substring search over the whole line. The core still never
    /// classifies from this field itself; it reads the shell's verdict in `harness`.
    pub args: String,
    /// Which Harness this process **is**, as the shell attributed it — the one
    /// classification `reconcile` consumes about a process, computed outside the core because
    /// recognizing an install layout is knowledge about the machine, not about the domain.
    ///
    /// Filled by `agentlemancer::gather` for every observation that reaches a `TickSnapshot`, using
    /// `agentlemancer_agents::recognition::recognize_agent_process` over this observation's own
    /// `args` and `command`. `ProcessInspector` implementations do not have to fill it (the
    /// production `ps` adapter leaves it `None`): attribution is applied once, at the single
    /// funnel into the snapshot, so it cannot differ between inspectors.
    ///
    /// `None` is a claim with a bounded meaning, not a shrug: *this process's own command line
    /// and accounting name do not name a supported Harness*, by exact component match.
    /// `reconcile`'s Rule L2 uses exactly that reading — an occupied pane whose processes are
    /// all `None` is a pane the Session's harness is not in — so the field is the one input
    /// where an install layout the recognizer has never seen can cost a Card its liveness.
    /// That failure direction is analysed, and deliberately accepted, in `core::reconcile`'s
    /// Rule L2.
    pub harness: Option<HarnessKind>,
    /// Whether this process is a known terminal-session forwarder — `tmux`, `screen`, `ssh`, and
    /// the like (`agentlemancer_system::ps::forwards_sessions` names the exact set) — whose presence
    /// on a tty means the real workload may live on a *different* pty than the one this tty
    /// belongs to: the pane holds only the forwarding client, while the agent runs inside the
    /// multiplexer or on the far end of the connection.
    ///
    /// Filled by `agentlemancer::gather` for every observation that reaches a `TickSnapshot`, in the
    /// same funnel that fills `harness` — `ProcessInspector` implementations do not have to fill
    /// it, and the production `ps` adapter and every fake leave it `false`, exactly as they leave
    /// `harness` `None`.
    ///
    /// `reconcile`'s Rule L2 reads this as a carve-out, not as evidence of a Harness: a
    /// pane occupied *only* by processes attributed to no Harness but at least one of which
    /// forwards sessions still counts as occupied for liveness — the old, pre-attribution
    /// behavior — because the tty this module sees is legitimately not the whole story (a nested
    /// tmux/screen/ssh session inside a `WezTerm` pane runs its real workload on a pty this pass
    /// never inspects). `core::reconcile`'s Rule L2 documents the carve-out in full.
    pub forwards_sessions: bool,
    /// The **Session this process's own command line names**, harness-qualified — read back out
    /// of `args` by the adapter that would have written it there (`ADR-0002`'s 2026-08-09
    /// addendum, "a process's own argv is a sixth signal").
    ///
    /// Filled by `agentlemancer::gather`, in the same single funnel that fills `harness`, and only for
    /// a process that funnel already attributed: the adapter asked is the one whose `harness()`
    /// equals this observation's `harness`, so a process whose `argv[0]` is not that harness's own
    /// binary is never even parsed. `ProcessInspector` implementations do not fill it, and every
    /// fake leaves it `None`, exactly as they leave `harness`.
    ///
    /// **An observation, never a claim.** A hook event's `pane` is whatever `$WEZTERM_PANE` held
    /// in some process's environment, which every descendant inherits (`ADR-0002`'s 2026-08-09
    /// addendum on the reporter's guard); this is the kernel's own record of how *this* process
    /// was invoked, read in the same pass that establishes the process is running. That is why
    /// `reconcile` lets it mint a pane link (Rule L1's second leg, feeding Rule V's C-tty) where a
    /// stale hook claim alone may not.
    ///
    /// **omp's one addition (Arc 13 ruling Q14, ADR-0028 "The terminal breadcrumb").** For an
    /// omp process whose command line names nothing, `gather` may fill this from omp's own
    /// per-terminal breadcrumb instead — only when that process is the one omp on its tty. The
    /// crumb is omp's record of the Session it adopted on that terminal, read in the same pass;
    /// it carries exactly the argv hint's standing here, and the omp open-file proof overrides
    /// either.
    ///
    /// `None` is the ordinary answer and an honest absence covering all of: this process is not a
    /// Harness, its harness's adapter recognizes no Session in its command line (and, for omp, no
    /// breadcrumb applies), and — for
    /// Claude Code always — the adapter deliberately declines to answer (a resumed Claude Code
    /// Session forks a *new* id, so the id on the command line is the predecessor's; ADR-0002's
    /// addendum records that rejection in full).
    ///
    /// A `CardId` naming a Session no other signal family knows about contributes **nothing**:
    /// `reconcile` never adds a candidate Card from this field and never auto-Tracks from it.
    pub names_session: Option<CardId>,
}

/// One spawn agentlemancer itself performed, with the moment it succeeded — the shell's bounded memory
/// of a Session it just resumed, before any signal about it can exist (`ADR-0007`).
///
/// Time as data, like everything else the pure core weighs: the receipt carries `at`, and both
/// consumers ask [`Self::is_fresh`] against the tick's own `now`. It exists because the window
/// between a resume and that Session's first observable signal is *unbounded* for a harness with
/// no start event (`core::plan`'s Rule R states the incident in full), and a Card that is honestly
/// `Dead` in that window arms a second Resurrect that puts a second process on one Session.
///
/// **Minted iff the spawn succeeded**, in the same step that reports the outcome, from the pane id
/// the mux answered with — never reconstructed later from a pane that appeared, and never from a
/// spawn that failed, which is what keeps an immediate retry of a *failed* spawn correct.
///
/// Only a **resume** mints one. A fresh Session (Summon) has no id yet, so there is no Card to
/// hang a receipt on, and a second Summon is a second Session by definition — the hazard this
/// type closes is two processes on *one* Session, which only a resume can create.
///
/// Held in memory for the run and never persisted: its whole lifetime is shorter than the restart
/// that would need it, and the data dir's layout is a one-way door (`ADR-0007`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnReceipt {
    /// The Card whose Session was resumed — harness-qualified through
    /// `plan::SpawnRequest::resumed_card`, the one place a spawn is paired back to a Card.
    pub card: CardId,
    /// The pane the mux minted or moved, exactly as it answered. Carried so a report can say
    /// where to look; nothing derives a pane *link* from it, because a pane id agentlemancer was told
    /// about is not a pane this tick observed (Rule V mints links, and only from a snapshot).
    pub pane: PaneId,
    /// When the spawn succeeded, on the shell's own clock.
    pub at: Timestamp,
}

impl SpawnReceipt {
    /// Whether this receipt is still inside
    /// [`SPAWN_RECEIPT_VALIDITY_MILLIS`](crate::reconcile::SPAWN_RECEIPT_VALIDITY_MILLIS) at
    /// `now`.
    ///
    /// The single place that question is answered, so `reconcile`'s Rule D and `plan`'s Rules R
    /// and P cannot disagree about whether the same receipt is live. Freshness is Rule F's, with
    /// its clock-skew tolerance, so a stamp from the future is a contradiction rather than an
    /// eternity.
    #[must_use]
    pub const fn is_fresh(&self, now: Timestamp) -> bool {
        crate::reconcile::is_fresh(
            now,
            self.at,
            crate::reconcile::SPAWN_RECEIPT_VALIDITY_MILLIS,
        )
    }

    /// The receipt's age in milliseconds at `now` — what
    /// [`StateReason::JustSpawned`](crate::domain::StateReason::JustSpawned) and
    /// [`RefusalReason::JustSpawned`](crate::plan::RefusalReason::JustSpawned) render. Carried as
    /// read, never clamped, exactly as `StateReason::NoSignal`'s own age is.
    #[must_use]
    pub fn age_millis(&self, now: Timestamp) -> i64 {
        now.saturating_millis_since(self.at)
    }
}

/// Whether a Harness's own session store could be reached at all in one pass.
///
/// The reason an empty `HarnessObservation::sessions` is never ambiguous. "No sessions" and
/// "could not look" are different claims, and conflating them is exactly the lie the prime
/// directive forbids: it would turn a locked database into a screenful of `Dead` Cards.
/// `reconcile` matches on this before concluding anything from an absence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessReach {
    /// The store was read. Possibly *partially* — individual unreadable entries are in
    /// `HarnessObservation::skipped` — but the listing is a positive claim about what the
    /// harness holds.
    Read,
    /// The store is not there: the harness is not installed, or has never run. An empty
    /// listing is then correct and not a degradation.
    Absent {
        /// Where the adapter looked, so the user can tell "not installed" from "installed
        /// somewhere else".
        path: PathBuf,
    },
    /// The store exists but could not be opened at all — permissions, a locked database, a
    /// shape the adapter does not recognize. An empty listing here says nothing about the
    /// harness's Sessions, and previously known Cards must not be declared `Dead` on the
    /// strength of it.
    Unreadable {
        /// The store the adapter failed to open.
        path: PathBuf,
        /// What the adapter expected to be able to do there, in prose an agent can act on.
        expected: String,
        /// What it found instead.
        found: String,
    },
}

/// Which kind of source produced a corroborating signal.
///
/// Present so that `reconcile` can require *independent* sources before claiming a state
/// (Defense in Depth): two signals from the same source are one signal, and reading one
/// file twice must never look like corroboration. Closed set, matched exhaustively — adding
/// a source breaks every weighing site, which is the point.
///
/// Hook events are deliberately absent: they arrive through `FoldedEvents`, a separate
/// signal family with its own freshness, and are the one source that can distinguish
/// `Waiting` from `Busy`.
///
/// Ordered only so that `reconcile` can key ordered maps and sets by source while it counts
/// independence deterministically; the variant order carries no meaning — no source outranks
/// another, and nothing may read a precedence into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SignalSource {
    /// The harness's own per-process status file — Claude Code's `sessions/<pid>.json`.
    /// Undocumented internals: it may vanish or change shape between the harness's minor
    /// versions (ADR-0002 demotes it to corroboration for exactly that reason).
    StatusFile,
    /// The modification time of the Session's transcript. Says the Session was touched and
    /// nothing about what it is doing.
    Transcript,
    /// The harness's own session database or index — opencode's `SQLite` rows.
    SessionStore,
    /// omp's open session file, read from the process's file descriptors. The pid's open
    /// depth-2 `<ts>_<uuid>.jsonl` under the omp agent root's sessions directory: proof the
    /// process currently owns that Session, the same rule on Linux and macOS.
    OmpFd,
}

/// What a Harness reports a Session is doing, in its own terms.
///
/// Deliberately *not* a `CardState`: it is one input among several, and only `reconcile`
/// decides what a Card says. Mapping this straight onto a state would make a single stale
/// file able to claim `Idle` while the agent is `Waiting` — the cardinal sin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivityHint {
    /// The harness reports it is working.
    Working,
    /// The harness reports it needs a human — a permission prompt or a question.
    NeedsAttention,
    /// The harness reports it finished and sits at its prompt.
    AtPrompt,
    /// The harness reported a value this agentlemancer does not recognize — a newer harness
    /// version, or a field that changed shape. Recorded with what was found so the Card
    /// degrades to `Unknown` visibly instead of being guessed into a state, and so the
    /// report says which value to teach the adapter (Errors Are Written for Agents).
    Unrecognized {
        /// The unrecognized value, verbatim.
        found: String,
    },
}

/// What a corroborating signal actually claims.
///
/// Small on purpose: an adapter may only report what its source literally said. Anything
/// that requires combining sources — "alive", "busy", "stale" — is a conclusion, and
/// conclusions are `reconcile`'s alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Evidence {
    /// The source names an OS process as owning this Session. Not liveness on its own: the
    /// pid must also appear in this pass's `ProcessObservation`s, because these files
    /// outlive their processes and pids are recycled.
    Process {
        /// The pid the source named.
        pid: Pid,
    },
    /// The source reports the harness's own view of what the Session is doing.
    Activity(ActivityHint),
    /// The source shows only that the Session was touched, with no statement about what it
    /// is doing — transcript mtime's entire content. Meaningful only together with
    /// `SessionSignal::observed_at`, and never a state by itself.
    Touched,
    /// Claude Code's transcript **ends with the operator's refusal of a permission request**:
    /// walking its newest records backwards past every non-conversational and sidechain record,
    /// the first is `system` `turn_duration` and the next is the `user` record whose content is
    /// the single text block `[Request interrupted by user for tool use]` (2.1.303) or the bare
    /// `[Request interrupted by user]` (2.1.312) (`ADR-0040`). Stamped
    /// with that marker record's own timestamp, never the file's mtime.
    ///
    /// A literal reading and never a claim in Rule S: it is read by `reconcile`'s Rule Tr alone,
    /// and alone it proves nothing (a queued subagent dialog writes the same ending, run 9).
    RefusalEndedTurn,
    /// Claude Code's status file for `pid` says `idle`, stamped with its own `statusUpdatedAt`
    /// (`ADR-0040`). Read by Rule Tr alone, never a claim in Rule S: the same file's `status`
    /// still reaches Rule S as the unrecognized activity hint it always was.
    IdleSince {
        /// The pid the status file's own name carries.
        pid: Pid,
    },
}

/// One corroborating signal about one Session, as read in one pass.
///
/// Zero-config evidence that patches hook gaps and covers Sessions started before the
/// Integration was installed (ADR-0002). Never authoritative: hooks are the primary state
/// source, these are corroboration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSignal {
    /// Which Session this is about. Unqualified: the harness is the enclosing
    /// `HarnessObservation`'s, named in exactly one place —
    /// `HarnessObservation::card_id` is how it becomes a `CardId`.
    pub session: SessionId,
    /// Which kind of source produced it, so independence can be required.
    pub source: SignalSource,
    /// When the *evidence* was produced — a file's mtime, a row's timestamp — not when it
    /// was read. `None` means the source exposes no trustworthy stamp, and a signal whose
    /// age is unknown can never be treated as fresh (No Silent Failures: absence is
    /// recorded, never substituted with "now").
    pub observed_at: Option<Timestamp>,
    /// What the source said.
    pub evidence: Evidence,
}

/// One Harness's whole answer for one pass: its slice of the Catalog, its
/// corroborating signals, and everything it could not read.
///
/// Total by construction — `HarnessAdapter::observe` returns this and cannot fail.
/// There is no error variant because a harness that is half-readable must still contribute
/// what it has: failure is per-entry (`skipped`) or per-store (`reach`), never per-pass.
/// That is what keeps one reshaped file from blanking the sidebar.
///
/// Invariant the adapter owns: every `SessionListing::id`'s harness and every
/// `SkippedSession::harness` here equals `harness`. The signals cannot violate it — they
/// carry a bare `SessionId` and are qualified through `card_id`.
///
/// `signals` is a `Vec`, not a map: a Session may legitimately have several signals in one
/// pass, including *contradictory* ones (a stale status file naming a dead pid next to a
/// fresh transcript). Collapsing them to one per Session would silently pick a winner at
/// the port, where the least information exists; `reconcile` weighs them all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessObservation {
    /// Which harness this observation is about.
    pub harness: HarnessKind,
    /// The `now` the shell handed to `observe`, recorded so a pass is self-describing when
    /// several programs are polled in sequence. Not for the adapter to do freshness
    /// arithmetic with — that is `reconcile`'s, over `TickSnapshot::now`.
    pub at: Timestamp,
    /// Whether the harness's own store could be reached, so an empty `sessions` is never
    /// mistaken for a claim that the harness has no Sessions.
    pub reach: HarnessReach,
    /// The Sessions this harness holds, in the order the adapter read them.
    pub sessions: Vec<SessionListing>,
    /// Corroborating signals about those Sessions, in read order. May be empty (no
    /// zero-config signal was available) and may hold several per Session.
    pub signals: Vec<SessionSignal>,
    /// Entries that could not be read, with position, expectation, and finding — recorded
    /// rather than dropped, and never replaced by a fabricated `SessionListing`.
    pub skipped: Vec<SkippedSession>,
    /// What this harness's own files prove about **Lineage** — which of its Sessions continues
    /// which (`ADR-0012`), one entry per Session the adapter could answer for.
    ///
    /// Byte-level answers only: an adapter reports what it *found*
    /// ([`Presence`](crate::lineage::Presence)) and never what it concluded. The predicate, the
    /// walk, and every refusal to guess live in [`crate::lineage`], which the shell runs over
    /// every harness's facts together.
    ///
    /// **Empty is a positive claim**, not a gap: a harness whose Sessions cannot fork —
    /// opencode's compaction is strictly in place, so one Session keeps one id forever — reports
    /// none, and so does a harness whose store could not be reached at all (`reach` already says
    /// so). Nothing downstream may read emptiness as "unknown lineage" and guess one.
    pub lineage: Vec<LineageFacts>,
    /// Ids this harness's store **positively** holds as something other than a Session — read,
    /// classified, and found not to be a conversation a human has or can resume. opencode's
    /// task-tool subagent runs are the one case today: rows of its `session` table whose
    /// `parent_id` is set (`ADR-0012`).
    ///
    /// Unqualified, like `signals`: the harness is this observation's, and `card_id` qualifies.
    ///
    /// **A claim, never an absence.** An id merely missing from `sessions` is not here, because
    /// "deleted", "not created yet", and "not a Session" are three different facts and only the
    /// last licenses forgetting it. `reconcile` mints no Card for these ids — not from a hook event,
    /// not from a pane their parent's process occupies — and drops whatever tracking it already
    /// holds for them. Empty whenever `reach` is not `Read`, and for a harness whose store makes no
    /// such distinction.
    pub non_sessions: Vec<SessionId>,
}

impl HarnessObservation {
    /// Qualifies a bare `SessionId` from this observation's `signals` into a `CardId`.
    ///
    /// The single place that pairing happens, so a signal can never be attributed to
    /// another harness's Card — a mix-up that would resume the wrong Session.
    #[must_use]
    pub fn card_id(&self, session: &SessionId) -> CardId {
        CardId {
            harness: self.harness,
            session: session.clone(),
        }
    }
}

/// A command line to run, harness first.
///
/// Non-empty by construction: the harness and its arguments are separate fields, so
/// "argv with nothing to exec" cannot be built (Parse, Don't Validate). This type is a
/// **vector, never a command string**: an adapter builds it word by word and never quotes,
/// escapes, or joins anything.
///
/// **Amended 2026-08-10 (`ADR-0010`), 2026-11-12.** This doc used to end "no shell is involved
/// anywhere". One is now, at the far end: the production `Mux` composes these words into
/// `/bin/zsh -l -i -c "exec '<harness>' '<arg>'…"`, so an agent is found the way the user's own
/// shell finds it rather than the way the mux server's inherited `PATH` does. That composition
/// lives in exactly one place (`agentlemancer_system::login_shell`), which single-quotes every
/// word, writes each `'` inside a word as `'\''` and **refuses** a NUL — so a folder name with a
/// space, a Session id with a quote or a prompt holding `$(…)` cannot become an injection.
/// Adapters are unaffected: they still build a vector, verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argv {
    harness: String,
    args: Vec<String>,
}

impl Argv {
    /// Builds a command line from the harness to exec and its arguments, both verbatim.
    #[must_use]
    pub fn new(harness: String, args: Vec<String>) -> Self {
        Self { harness, args }
    }

    /// The harness to exec — a name to resolve on `PATH` or an absolute path, exactly as
    /// the adapter supplied it.
    #[must_use]
    pub fn harness(&self) -> &str {
        &self.harness
    }

    /// The arguments, without the harness. Empty for a bare invocation.
    #[must_use]
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// The whole command line with the harness first — the form a spawn call needs.
    /// Guaranteed non-empty.
    #[must_use]
    pub fn to_vec(&self) -> Vec<String> {
        let mut all = Vec::with_capacity(self.args.len() + 1);
        all.push(self.harness.clone());
        all.extend(self.args.iter().cloned());
        all
    }
}

/// What to run, where, and where the resulting pane goes — for Summon and Resurrect.
///
/// **Amended 2026-08 (ADR-0004).** This type used to have no placement, and the mux's own
/// default (a new tab in the window of `$WEZTERM_PANE`) was the whole answer. Arrivals are now
/// placed deliberately, by the key the user pressed, and `SplitRight` — not a new tab — is the
/// default for all three of Call, Resurrect and Summon.
///
/// `cwd` may no longer exist by the time the mux acts — that race is inherent to polling, and
/// the resulting `MuxError` is surfaced as the action's outcome rather than pre-empted by a
/// check that could only be stale too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnSpec {
    /// The folder to start the pane in. `plan` has already substituted the repository root
    /// when a Session's own folder is gone (CONTEXT.md "Resurrect").
    pub cwd: PathBuf,
    /// What runs there: a harness's own resume or fresh-session invocation, or the terminal's
    /// default program (a shell opened at a worktree, `ADR-0031`).
    pub program: SpawnProgram,
    /// Where the new pane is put, relative to the necromancer's own window.
    pub placement: Placement,
}

/// What a new pane runs (r2 F-8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpawnProgram {
    /// `WezTerm`'s own default program: no argv is passed at all, so the user's configured shell
    /// opens — never an agent, and never through agentlemancer's login-shell wrapper.
    Default,
    /// A Harness's command line, run through the login-shell wrapper (`ADR-0010`).
    Argv(Argv),
}

/// A Summon prompt: a `summon` Step's first message, passed as **one argument of the Harness's own
/// command line** (never typed into the pane, ADR-0057 slice 2). Owned; non-empty and NUL-free by
/// construction. Core never builds or reads a Harness argument from it: each adapter spells its own
/// form in [`HarnessAdapter::summon_argv`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummonPrompt(String);

impl SummonPrompt {
    /// The prompt, or `None` when `text` is empty or holds a NUL character.
    #[must_use]
    pub fn new(text: String) -> Option<Self> {
        if text.is_empty() || text.contains('\0') {
            None
        } else {
            Some(Self(text))
        }
    }

    /// The prompt's bytes, exactly as given.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Why one Harness cannot start with a given prompt as its literal first message — named by what
/// goes wrong, never by a Harness (standing clause 2; ADR-0057 slice 2, F64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptRefusal {
    /// The whole prompt is the name of one of the Harness's own commands, which it would run
    /// instead of starting a session.
    CommandName,
    /// The prompt starts with `/`, which the Harness leaves in its input box without sending it.
    SlashFirst,
}

/// The Harness-owned question "can this Harness start with this prompt literally?", passed to
/// core's checks as a function pointer so core never learns a Harness's command line.
pub type PromptJudge = fn(HarnessKind, &str) -> Option<PromptRefusal>;

/// Where a Spell Step's new pane is opened relative to an earlier Step's pane (`ADR-0057`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    /// Beside the anchor, on its right (`--right`).
    Right,
    /// Below the anchor (`--bottom`).
    Down,
    /// Beside the anchor, on its left (`--left`).
    Left,
    /// Above the anchor (`--top`).
    Up,
}

/// The new pane's share of its anchor, in whole per cent: 10 to 90 (`ADR-0057`, measured).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitPercent(u8);

impl SplitPercent {
    /// The smallest accepted share.
    pub const MIN: u8 = 10;
    /// The largest accepted share.
    pub const MAX: u8 = 90;

    /// The share, or `None` outside [`Self::MIN`]..=[`Self::MAX`].
    #[must_use]
    pub const fn new(percent: u8) -> Option<Self> {
        if percent >= Self::MIN && percent <= Self::MAX {
            Some(Self(percent))
        } else {
            None
        }
    }

    /// The share in per cent.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// A split beside an explicit anchor pane: never a focused-pane fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplitPlacement {
    /// The pane the new one opens beside — an earlier Step's published `pane` Result.
    pub anchor: PaneId,
    /// Which side of the anchor.
    pub direction: SplitDirection,
    /// The new pane's share; `None` leaves it to the mux (half).
    pub percent: Option<SplitPercent>,
}

/// Where one Spell Step's pane opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutAt {
    /// A new tab in the window of the cockpit's own pane.
    NewTab,
    /// A new window.
    NewWindow,
    /// A split beside an explicit anchor pane.
    Split(SplitPlacement),
}

/// What a `pane` Step's pane does after its Hosted command ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneThen {
    /// The pane stays open as an interactive login shell (the Kept shell).
    KeepShell,
    /// The pane's shell ends with the command.
    Close,
}

/// The complete environment of the `wezterm cli` process that asks for a Hosted command's pane:
/// nothing else is added (measured: a spawned pane receives its client's environment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnEnvironment(Vec<(std::ffi::OsString, std::ffi::OsString)>);

impl SpawnEnvironment {
    /// An environment of exactly these variables.
    #[must_use]
    pub fn new(vars: Vec<(std::ffi::OsString, std::ffi::OsString)>) -> Self {
        Self(vars)
    }

    /// The variables, in order.
    #[must_use]
    pub fn vars(&self) -> &[(std::ffi::OsString, std::ffi::OsString)] {
        &self.0
    }
}

/// A `pane` Step's command, run in the pane's login shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostedCommand {
    /// zsh source, literal.
    pub command: String,
    /// What the pane does when the command ends.
    pub then: PaneThen,
    /// The environment of the spawning `wezterm cli` process.
    pub environment: SpawnEnvironment,
}

/// What a layout spawn runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayoutProgram {
    /// A Harness's command line through the login shell (`ADR-0010`), with the cockpit's own
    /// environment — as every Summon.
    Agent(Argv),
    /// A `pane` Step's Hosted command, with the Step's explicit environment.
    Hosted(HostedCommand),
}

/// What one Spell Step asks `WezTerm` to open (ADR-0057 slice 2). A separate request from
/// [`SpawnSpec`] so no Card path acquires a size, an anchor or an environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSpawn {
    /// The folder the pane starts in.
    pub cwd: PathBuf,
    /// What runs there.
    pub program: LayoutProgram,
    /// Where it opens.
    pub at: LayoutAt,
}

/// Everything the mux must be told to perform one **Portal arrival**: which pane is currently
/// the Portal.
///
/// The Portal choreography is not a [`Placement`] because it is not a *place* — it is a
/// two-step rotation (`ADR-0005`): the incoming pane splits into the Portal pane's own region, and
/// the pane that was there is **banished** to the Shadowrealm, alive and still working. The first
/// step needs state the pure core deliberately does not hold — a pane the user designated
/// (`gentle portal`, or the in-TUI picker) — which the shell owns, in a sidecar, and hands in here.
/// The second step needs nothing remembered at all: the Shadowrealm is a `WezTerm` **workspace**,
/// and being in it is an observation the mux makes fresh on every call (`ADR-0009`'s 2026-08-10
/// addendum), not a tab id this type used to carry.
///
/// `portal` is a bare [`PaneId`], not a [`VerifiedPane`]: it is not a Card's pane and no `Card`
/// carries it, so `reconcile` never mints a target for it. The honest consequence, documented
/// rather than papered over — a designated Portal pane may have closed since it was designated —
/// is that the mux resolves it against a *fresh* pane list before touching anything and refuses
/// (`MuxError::MoveTargetUnresolved`) when it is not there, so the caller can fall back to
/// appending at the right edge and say why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PortalArrival {
    /// The pane currently serving as the Portal — the region the newcomer inherits.
    pub portal: PaneId,
    /// **Whose gesture this is**, so the one refusal the caller cannot reword speaks the caller's
    /// own words (`ADR-0017`, B4).
    ///
    /// The orphan guard (`MuxError::MoveWithinOneTab`) is raised *inside* the rotation, with a
    /// remedy the mux composes; QA found a user casting at a pane in their Session's own tab being
    /// told it was "already in the **Portal**'s own tab" — in a playground with no Portal
    /// designated at all. The choreography is shared on purpose and must stay shared; what cannot
    /// be shared is the sentence.
    pub gesture: ArrivalGesture,
}

/// Which gesture a [`PortalArrival`] is carrying out — the one thing the shared choreography must
/// say differently for each (`ADR-0017`).
///
/// Exhaustive, no `_` arm: a third way to rotate a pane must decide what its own refusals say
/// before it compiles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalGesture {
    /// A **Portal** rotation: a standing preference the user designated once (`ADR-0005`).
    Portal,
    /// A **cast**: one destination the user pointed at, for one arrival (`ADR-0017`).
    Cast,
}

impl ArrivalGesture {
    /// The remedy a `--move-pane-id` refused by the orphan guard should offer — the pane is
    /// already in the destination's own tab, so nothing was attempted (`ADR-0005`, "the orphan").
    ///
    /// Written whole per gesture rather than assembled, for the same reason every refusal in this
    /// workspace is: a template with the noun swapped reads like neither sentence.
    #[must_use]
    pub const fn already_in_destination_tab(self) -> &'static str {
        match self {
            Self::Portal => "it is already in the Portal's own tab; Jump to it instead",
            Self::Cast => "it is already in that pane's own tab; Jump to it instead",
        }
    }
}

/// What one Portal arrival actually did — the facts the shell must remember afterwards.
///
/// Reported rather than assumed: the shell writes all of it back into its sidecar, so the next
/// arrival rotates against what really happened rather than against what was intended.
///
/// **Amended `ADR-0009` (2026-08-10 addendum).** This type used to carry `shadowrealm: TabId`,
/// the tab the previous occupant was banished into. Nothing is remembered about the Shadowrealm
/// any more — being in it is an observation ([`PaneObservation::workspace`]) the *next* caller
/// makes fresh, not a fact this arrival hands back — so the field is gone rather than renamed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalArrived {
    /// The pane that is now the Portal — the newcomer.
    pub portal: PaneId,
    /// The newcomer's own tty, from the same fresh listing that placed it. Carried so the shell
    /// can witness the *new* occupant exactly as an explicit `gentle portal`/picker designation does
    /// (`crate` — the shell's sidecar, not this crate — is where the witness is kept and later
    /// validated): a `WezTerm` restart between now and the next rotation resets pane ids to
    /// zero, and a witness is what tells a recycled id apart from the pane this call actually
    /// placed. `None` when this mux could not observe a tty for the newcomer — an honest
    /// absence, not a reason to fail an arrival that has already landed.
    pub portal_tty: Option<TtyName>,
    /// The newcomer's own working directory, from the same fresh listing — the secondary half
    /// of the same witness. `None` under the same honest-absence rule as `portal_tty`.
    pub portal_cwd: Option<PathBuf>,
}

/// One file an Integration install would write whole.
///
/// Whole-file, never a patch: what the user is shown before confirming is byte-for-byte
/// what lands (Fail at Install Time). `before` is both the diff the user reads and the
/// drift check `apply_integration` re-runs — a config that changed since planning aborts
/// untouched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedWrite {
    /// The exact file that will be written. Missing parent directories are created as part
    /// of applying this write.
    pub path: PathBuf,
    /// The file's content as read while planning, or `None` if it did not exist. Anything
    /// else on disk at apply time is drift: `IntegrationError::PlanStale`, nothing written.
    pub before: Option<String>,
    /// The exact content that will replace it, including every field of the user's that
    /// agentlemancer does not understand — those are preserved, never dropped.
    pub after: String,
}

/// Everything an Integration install would do, and nothing else will happen.
///
/// Produced by `HarnessAdapter::plan_integration_install` with no side effects, shown
/// verbatim to the user, then handed back to `apply_integration`.
///
/// Lives here rather than in `agentlemancer-agents` because the port trait in this crate
/// references it: the plan is part of the seam's vocabulary, not of either adapter's internals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// Which harness's Integration this plan installs. `apply_integration` refuses a plan
    /// belonging to another harness instead of writing it into the wrong config.
    pub harness: HarnessKind,
    /// The writes, in the order they will be applied. Empty means the Integration is
    /// already installed exactly as this agentlemancer would write it — applying is then a
    /// no-op, and the user is told it was already installed.
    pub writes: Vec<PlannedWrite>,
}

impl InstallPlan {
    /// Whether this plan would change nothing, i.e. the Integration is already installed as
    /// this agentlemancer writes it.
    ///
    /// Defined once here so "already installed" is one claim rather than an `is_empty()`
    /// check re-derived at every call site (idempotent install, ADR-0002).
    #[must_use]
    pub fn is_already_installed(&self) -> bool {
        self.writes.is_empty()
    }
}

/// Boundary error for the `Mux` port.
///
/// Retriable-vs-terminal is structural — `retriable` matches on the variant, never on a
/// message (PRINCIPLES.md "Errors"). Every variant names the invocation it came from, so a
/// report is actionable without ambient context.
#[derive(Debug, thiserror::Error)]
pub enum MuxError {
    /// The mux could not be reached at all: the binary is missing, or the mux is not
    /// answering. Retriable — the mux may come back, and a tick that cannot see panes keeps
    /// the previous card list visible instead of declaring everything `Dead`.
    #[error("mux unavailable at {}: {source}; expected a runnable wezterm binary", bin.display())]
    Unavailable {
        /// The binary that could not be run.
        bin: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The call did not finish inside its bound. Retriable, and never fatal: the poll loop
    /// must not wedge because the mux hung.
    #[error("`wezterm {argv:?}` timed out after {after_millis}ms")]
    Timeout {
        /// The arguments passed to the mux.
        argv: Vec<String>,
        /// The bound that was exceeded, in milliseconds.
        after_millis: u64,
    },
    /// The mux ran and refused. Terminal for this call: the mux answered, and what made it
    /// refuse — a pane that vanished between verification and action — is a fact about the
    /// world that the next tick re-derives rather than something a retry fixes.
    #[error("`wezterm {argv:?}` failed: {stderr}")]
    CommandFailed {
        /// The arguments passed to the mux.
        argv: Vec<String>,
        /// The mux's own error output, verbatim.
        stderr: String,
    },
    /// The mux answered in a shape the adapter does not recognize. Terminal for this call,
    /// and reported with position, expectation, and finding so the parser can be taught.
    #[error("unparseable output of `wezterm {argv:?}`: expected {expected}, found {found}")]
    Unparseable {
        /// The arguments whose output could not be parsed — the position.
        argv: Vec<String>,
        /// What the adapter expected to parse, in prose an agent can act on.
        expected: String,
        /// What it found instead.
        found: String,
    },
    /// The necromancer's own window or tab, or an anchor pane within it, could not be resolved
    /// before the mux was asked to do anything — nothing was moved or spawned. Two callers
    /// produce this: a `Placement::NewTab` move resolving its destination *window*, and a
    /// `Placement::SplitRight` arrival (move or spawn) resolving the rightmost pane in the
    /// necromancer's own *tab* to split against (a tab, not a window, because `split-pane`
    /// splits within one tab's own pane tree and a window commonly holds several). Both share
    /// one root cause — `$WEZTERM_PANE` was unset or not a decimal pane id, or a fresh
    /// `list_panes`/pane-geometry read did not include that pane — and `SplitRight` additionally
    /// reports this when its tab holds no eligible pane to anchor against (every candidate
    /// zoomed, or the tab empty).
    ///
    /// Terminal, and deliberately never bypassed: neither caller may fall back to an unresolved
    /// default — `move-pane-to-new-tab` with no `--window-id` lets `wezterm` guess a destination
    /// window from the pane being moved instead of from the necromancer's own, and
    /// `split-pane --top-level --right` with no `--pane-id` anchors implicitly at
    /// `$WEZTERM_PANE`, which never moves and so overlaps by the third such arrival. Both are the
    /// exact bugs this variant exists to make impossible to paper over (ADR-0004, amended 2026-08
    /// twice).
    #[error(
        "cannot resolve the necromancer's own window to move the pane into: expected {expected}, \
         found {found}"
    )]
    MoveTargetUnresolved {
        /// What was needed to resolve the destination window, in prose an agent can act on.
        expected: String,
        /// What was found instead.
        found: String,
    },
    /// The move would have been a `split-pane --move-pane-id` whose source pane is **already in
    /// the destination pane's tab** — the one `WezTerm` shape that does not merely fail but
    /// *orphans* the pane, and nothing was attempted.
    ///
    /// Verified, not hypothesised (`crates/agentlemancer-e2e/tests/portal_pane_mechanics.rs`, `Q5b`):
    /// `wezterm cli` exits non-zero with "cannot split!" **and tears the source pane out of its
    /// tab anyway**. The pane keeps running and stays addressable by id, but it vanishes from
    /// `wezterm cli list` entirely — a live agent the sidebar can no longer see, which is
    /// precisely the state the prime directive forbids agentlemancer to create.
    ///
    /// Measured on `WezTerm` `20240203-110809-5046fc22`; nightly `20260810-043511-e723cf50` moves
    /// the pane cleanly instead (`docs/wezterm-notes.md`, field report 2026-08-11). This refusal is kept
    /// on every build: nothing here can know which one is answering, and the refusal costs the
    /// user a Jump they were already able to make.
    ///
    /// Terminal, and made unreachable rather than merely caught: the production adapter cannot
    /// *spell* an unguarded `--move-pane-id` invocation (see `agentlemancer_system::wezterm`'s
    /// `GuardedMove`), so this variant is what that guard answers with when a fresh pane list
    /// shows the move would be within one tab.
    #[error(
        "pane {pane} is already in tab {tab}, which is where this move would put it; \
         wezterm refuses such a move and orphans the pane in the attempt, so nothing was \
         attempted — {remedy}"
    )]
    MoveWithinOneTab {
        /// The pane that would have been moved.
        pane: u64,
        /// The tab it is already in — the destination.
        tab: u64,
        /// What to do instead, in prose an agent can act on.
        remedy: String,
    },
    /// A Portal rotation's arrival half **landed** — the newcomer already occupies the Portal
    /// — and only the banish half (sending the previous occupant to the Shadowrealm) failed.
    ///
    /// Structurally distinct from [`Self::MoveTargetUnresolved`] on purpose: that variant is a
    /// promise that nothing was attempted, and `rotate_portal`'s banish half runs strictly after
    /// the arrival half has already succeeded, so nothing that half raises may be spelled as
    /// `MoveTargetUnresolved` without the promise becoming a lie. A caller cannot mistake this
    /// for "safe to retry the arrival" — retrying would spawn or move the newcomer a *second*
    /// time into a Portal it already occupies, which is exactly the double-spawn this variant
    /// exists to make unreachable.
    ///
    /// Reported as the arrival's own **success**, with a degradation notice naming both panes
    /// (`crate::execute` in the shell — the port itself makes no claim about how a caller
    /// chooses to surface this, only that it must not be confused with "nothing happened").
    #[error(
        "pane {newcomer} landed in the Portal, but banishing the previous occupant (pane \
         {occupant}) to the Shadowrealm failed: {reason}"
    )]
    BanishFailedAfterArrival {
        /// The pane that is now the Portal — the arrival that succeeded.
        newcomer: u64,
        /// The pane that could not be banished — still wherever the failed attempt left it.
        occupant: u64,
        /// What went wrong banishing it, in prose an agent can act on.
        reason: String,
    },
    /// An arrival **landed** — the pane exists, and if it was a spawn the process is running —
    /// and only the focus-follow that was to end it failed (`ADR-0017`, B7).
    ///
    /// Structurally distinct for [`Self::BanishFailedAfterArrival`]'s exact reason, applied to a
    /// different step: a caller that mapped this to a bare failure would mint **no
    /// [`SpawnReceipt`]** for a process that really started, `PlanFacts::just_spawned` would never
    /// arm, and the very next keystroke could resume the same Session a second time — the
    /// Contested shape the receipt exists to prevent.
    ///
    /// Ranks *below* [`Self::BanishFailedAfterArrival`]: when both halves fail, the banish is what
    /// is reported, because a pane left unbanished is a live agent the sidebar can no longer place
    /// while an unactivated arrival is only a user still looking at the sidebar.
    ///
    /// Terminal, like every other post-arrival error: the arrival must never be retried.
    #[error("pane {newcomer} arrived, but focusing it failed: {reason}")]
    ArrivedButNotActivated {
        /// The pane that arrived — the half that succeeded, and the pane a receipt names.
        newcomer: u64,
        /// What went wrong focusing it, in prose an agent can act on.
        reason: String,
    },
    /// The Harness's own command line could not be composed into the login-shell command
    /// every spawn runs (`ADR-0010`), so **nothing was spawned**.
    ///
    /// Raised before any subprocess exists, like [`Self::MoveWithinOneTab`]: an adapter's
    /// [`Argv`] holds a word with a NUL, which cannot be given to a shell at all (a single quote
    /// is escaped, never refused). A backstop: a Spell's NUL is refused at its check and a
    /// configured path at startup.
    ///
    /// Terminal: the same argv composes the same way next tick.
    #[error(
        "cannot compose the login-shell command line for this spawn: expected {expected}, \
         found {found}; nothing was spawned"
    )]
    ArgvUnquotable {
        /// What a composable command line looks like, in prose an agent can act on.
        expected: String,
        /// The word that could not be composed, and what is wrong with it.
        found: String,
    },
}

impl MuxError {
    /// Whether making the same call again could plausibly succeed.
    ///
    /// Retriable means "the world may be different in a moment": the mux was unreachable or
    /// slow. Terminal means the mux answered, so the caller must surface the failure as this
    /// action's outcome rather than loop on it (One outcome per Command).
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. } | Self::Timeout { .. } => true,
            Self::CommandFailed { .. }
            | Self::Unparseable { .. }
            | Self::MoveTargetUnresolved { .. }
            | Self::MoveWithinOneTab { .. }
            | Self::BanishFailedAfterArrival { .. }
            | Self::ArrivedButNotActivated { .. }
            | Self::ArgvUnquotable { .. } => false,
        }
    }
}

/// Boundary error for the `ProcessInspector` port.
///
/// Note what is *not* an error here: a tty with no processes, and a tty that no longer
/// exists, both yield `Ok(vec![])`. Absence is data.
#[derive(Debug, thiserror::Error)]
pub enum ProcessInspectError {
    /// The inspector itself could not be run. Retriable next tick.
    #[error("process inspector unavailable at {}: {source}", bin.display())]
    Unavailable {
        /// The binary that could not be run.
        bin: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The inspection did not finish inside its bound. Retriable.
    #[error("`{argv:?}` timed out after {after_millis}ms")]
    Timeout {
        /// The arguments passed to the inspector.
        argv: Vec<String>,
        /// The bound that was exceeded, in milliseconds.
        after_millis: u64,
    },
    /// The inspector ran and failed. Terminal for this call.
    #[error("`{argv:?}` failed: {stderr}")]
    CommandFailed {
        /// The arguments passed to the inspector.
        argv: Vec<String>,
        /// The inspector's own error output, verbatim.
        stderr: String,
    },
    /// The listing was not in the expected shape. Terminal for this call; the tty is the
    /// position.
    #[error(
        "unparseable process listing for tty {}: expected {expected}, found {found}",
        tty.as_str()
    )]
    Unparseable {
        /// The tty whose listing could not be parsed.
        tty: TtyName,
        /// What the adapter expected each row to look like.
        expected: String,
        /// What it found instead.
        found: String,
    },
    /// A listing that belongs to no single tty was not in the expected shape — the answer to
    /// [`ProcessInspector::processes_without_tty`], whose whole subject is processes that have
    /// no tty to name as the position. Terminal for this call.
    ///
    /// Its own variant rather than an [`Self::Unparseable`] carrying a stand-in tty: there is no
    /// tty, and inventing a name for one would be the sort of plausible-looking placeholder this
    /// crate refuses everywhere else.
    #[error("unparseable process listing: expected {expected}, found {found}")]
    UnparseableListing {
        /// What the adapter expected each row to look like.
        expected: String,
        /// What it found instead.
        found: String,
    },
}

impl ProcessInspectError {
    /// Whether making the same call again could plausibly succeed.
    ///
    /// A terminal inspection failure derives `Unknown`, never `Dead`: not being able to see
    /// a tty's processes is not evidence that there are none.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. } | Self::Timeout { .. } => true,
            Self::CommandFailed { .. }
            | Self::Unparseable { .. }
            | Self::UnparseableListing { .. } => false,
        }
    }
}

/// Boundary error for Slay's one write into the observed world: the `SIGTERM`.
///
/// Its own type rather than a [`ProcessInspectError`] variant, because the two boundaries make
/// different promises: an inspection that fails costs a Card its state, while a signal that
/// fails costs nothing at all — the agent simply keeps running, exactly as it was. Every variant
/// here therefore means **no signal was delivered**, and the honest report is "the Session is
/// still running", never "it may or may not have ended".
///
/// A process that had already exited arrives here as [`Self::Refused`], carrying the OS's own
/// "no such process" verbatim, and that is deliberate: telling "already gone" apart from "not
/// yours to signal" would mean matching on the signalling harness's prose, which is exactly the
/// kind of wording-dependence `agentlemancer_system` refuses everywhere else (its `ps` adapter tells
/// a vanished tty from a real failure by asking the filesystem, never by reading the message).
/// There is no portable structural equivalent for a pid, so the honest answer is the OS's own
/// words plus the one fact that is certain either way: nothing was signalled.
///
/// Every variant except [`Self::Timeout`] therefore means **no signal was delivered**; `Timeout`
/// means delivery is honestly unknown — the call may have reached the OS after the bound was
/// judged exceeded — and is reported as such rather than folded into either outcome.
#[derive(Debug, thiserror::Error)]
pub enum TerminateError {
    /// The signalling binary could not be run at all. Retriable; nothing was signalled.
    #[error("cannot signal: {} could not be run: {source}", bin.display())]
    Unavailable {
        /// The binary that could not be run.
        bin: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The call did not finish inside its bound, so whether the signal was delivered is
    /// unknown. Retriable, and reported as unknown rather than as either outcome.
    #[error("`{argv:?}` timed out after {after_millis}ms; whether the signal arrived is unknown")]
    Timeout {
        /// The arguments passed to the signalling binary.
        argv: Vec<String>,
        /// The bound that was exceeded, in milliseconds.
        after_millis: u64,
    },
    /// The signalling harness ran and reported a failure — the process had already exited, or
    /// it belongs to another user. Terminal; nothing was signalled and the agent is untouched.
    ///
    /// The two causes are not told apart, on purpose (see this type's own doc): the harness's
    /// own words are carried verbatim instead of being classified by matching on them.
    #[error("`{argv:?}` was refused: {stderr}; nothing was signalled")]
    Refused {
        /// The arguments passed to the signalling binary.
        argv: Vec<String>,
        /// The binary's own error output, verbatim.
        stderr: String,
    },
    /// Refused before any subprocess ran: the pid to signal was 0. `kill(2)` gives pid 0 the
    /// special meaning "every process in the caller's own process group" — signalling it would
    /// hit agentlemancer's own process group, not the one process Slay named — so no `kill`
    /// invocation is ever built for it. Terminal; nothing was signalled.
    ///
    /// `reconcile`'s Rule P never mints an [`AttributedProcess`]
    /// with pid 0 (documented there); this variant is the second, independent refusal, at the
    /// production `ProcessInspector`'s own shell-out boundary, for the same structural reason —
    /// defense in depth applied to the one signal this harness ever sends.
    #[error(
        "refusing to signal pid 0: kill(2) treats it as \"this process's own process group\", not one process; nothing was signalled"
    )]
    ZeroPid,
}

impl TerminateError {
    /// Whether making the same call again could plausibly succeed.
    ///
    /// `Refused` is terminal: the signalling harness answered, and neither "already gone" nor
    /// "not yours" changes on a retry. `ZeroPid` is terminal too: the pid does not become
    /// nonzero on a retry.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. } | Self::Timeout { .. } => true,
            Self::Refused { .. } | Self::ZeroPid => false,
        }
    }
}

/// Boundary error for the native write-through half of Rename.
///
/// Every variant is an outcome the user sees, because the local alias is applied either
/// way: this error explains why the *harness's own* title did not follow, and never blocks
/// the rename the user asked for (CONTEXT.md "Rename").
#[derive(Debug, thiserror::Error)]
pub enum RenameError {
    /// The harness has no native rename mechanism. Terminal, and entirely expected — not a
    /// malfunction.
    #[error("{} has no native rename; the local alias still applies", harness.wire_name())]
    Unsupported {
        /// The harness that offers none.
        harness: HarnessKind,
    },
    /// The harness's store does not hold this Session — it was removed by the harness, or
    /// the id came from another machine. Terminal.
    #[error("session {} is not in {}'s store", session.as_str(), harness.wire_name())]
    UnknownSession {
        /// The harness whose store was searched.
        harness: HarnessKind,
        /// The Session that was not found.
        session: SessionId,
    },
    /// The store is in use by the harness right now. Retriable: agentlemancer waits rather than
    /// forcing a write into a database another process holds (do no harm to the observed).
    #[error("{} is locked by its program: {detail}; retry", path.display())]
    Locked {
        /// The store that is locked.
        path: PathBuf,
        /// What the lock attempt reported, verbatim.
        detail: String,
    },
    /// Reading or writing the store failed. Retriable.
    #[error("rename write to {} failed: {source}", path.display())]
    Io {
        /// The store that could not be written.
        path: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The store is not shaped the way the adapter expects, so agentlemancer refuses to write
    /// into it. Terminal — corrupting another harness's session data is the failure mode
    /// that matters most (prime directive).
    #[error("{} is not shaped as expected: expected {expected}, found {found}", path.display())]
    Unexpected {
        /// The store that was refused.
        path: PathBuf,
        /// What the adapter expected to find there.
        expected: String,
        /// What it found instead.
        found: String,
    },
    /// The harness *does* have a native rename mechanism — unlike `Unsupported` — but
    /// agentlemancer's adapter does not implement the write-through to it yet. An honest
    /// deferral, not a limitation of the harness: naming the gap as "not yet implemented"
    /// rather than "unsupported" means an agent reading this error is told the truth about
    /// where the missing capability lives (Errors Are Written for Agents).
    ///
    /// Terminal for *this* call — retrying immediately cannot succeed — but not terminal in
    /// the way `Unsupported` is: this variant becomes obsolete for a harness once its
    /// write-through is built, whereas `Unsupported`'s message stays true forever. Today
    /// opencode's adapter returns it for every rename: the write-through to opencode's own
    /// session title is not built.
    #[error(
        "{} supports renaming, but agentlemancer's write-through for it is not implemented yet; \
         the local alias still applies",
        harness.wire_name()
    )]
    NotYetImplemented {
        /// The harness whose native rename agentlemancer has not wired up yet.
        harness: HarnessKind,
    },
}

impl RenameError {
    /// Whether attempting the same write again could plausibly succeed.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Locked { .. } | Self::Io { .. } => true,
            Self::Unsupported { .. }
            | Self::UnknownSession { .. }
            | Self::Unexpected { .. }
            | Self::NotYetImplemented { .. } => false,
        }
    }
}

/// Boundary error for planning, applying, and removing an Integration.
///
/// Every terminal variant means *nothing was written*: install validates first and aborts
/// untouched on anything unexpected (Fail at Install Time). Not an error: an Integration
/// that is already installed — that is an `InstallPlan` with no writes.
#[derive(Debug, thiserror::Error)]
pub enum IntegrationError {
    /// The user's config could not be parsed, so agentlemancer will not rewrite it. Terminal;
    /// nothing was written.
    #[error(
        "{} could not be parsed: expected {expected}, found {found}; \
         nothing was written — fix the file and re-run install",
        path.display()
    )]
    ConfigUnparseable {
        /// The config file that could not be parsed — the position.
        path: PathBuf,
        /// What the installer expected the file to contain.
        expected: String,
        /// What it found instead.
        found: String,
    },
    /// The config parsed but holds something the installer will not touch — a foreign hook
    /// entry, a conflicting agentlemancer entry from another version. Terminal; nothing was
    /// written.
    #[error(
        "{} holds something install will not modify: expected {expected}, found {found}; \
         nothing was written",
        path.display()
    )]
    ConfigUnexpected {
        /// The config file that was refused — the position.
        path: PathBuf,
        /// What the installer expected at that location.
        expected: String,
        /// What it found instead.
        found: String,
    },
    /// The config changed between planning and applying, so the plan the user approved no
    /// longer describes reality. Terminal; nothing was written — re-run install.
    #[error(
        "{} changed since the plan was shown: expected {expected}, found {found}; \
         nothing was written — re-run install",
        path.display()
    )]
    PlanStale {
        /// The config file that drifted — the position.
        path: PathBuf,
        /// The content the plan recorded while planning.
        expected: String,
        /// The content found at apply time.
        found: String,
    },
    /// A read or write failed. Retriable; a partial write is never left behind (writes are
    /// atomic per file).
    #[error("integration file {} failed: {source}", path.display())]
    Io {
        /// The file involved.
        path: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The plan handed to `apply_integration` belongs to a different harness. Terminal, and
    /// surfaced rather than panicked on: a mis-wired shell must not write one harness's
    /// hooks into another's config.
    #[error(
        "install plan is for {}, but this adapter is {}",
        found.wire_name(),
        expected.wire_name()
    )]
    ProgramMismatch {
        /// The harness whose adapter was asked to apply the plan.
        expected: HarnessKind,
        /// The harness the plan was built for.
        found: HarnessKind,
    },
}

impl IntegrationError {
    /// Whether repeating the same operation could plausibly succeed.
    ///
    /// Terminal here always means the user's config is byte-for-byte unchanged, so a
    /// terminal error is safe to report and stop on.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Io { .. } => true,
            Self::ConfigUnparseable { .. }
            | Self::ConfigUnexpected { .. }
            | Self::PlanStale { .. }
            | Self::ProgramMismatch { .. } => false,
        }
    }
}

/// Which way [`Mux::set_zoom`] turns `WezTerm`'s zoom of agentlemancer's own pane (`ADR-0033`).
///
/// An absolute direction, never a toggle: the shell reads this tick's `is_zoomed` for its own
/// pane and `plan` chooses the opposite, so a reading one tick stale sends a direction the pane is
/// already in — a no-op — rather than inverting what the user asked for (R1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    /// `zoom-pane --zoom`: agentlemancer's pane takes its whole tab, the tab's other panes hidden.
    In,
    /// `zoom-pane --unzoom`: the tab's other panes come back and agentlemancer's pane its old size.
    Out,
}

/// agentlemancer's **own** pane (`$WEZTERM_PANE`), as this tick's list observed it — the only pane
/// [`Mux::set_zoom`] accepts (R2).
///
/// A typestate like [`VerifiedPane`]: minted only by `plan` from
/// [`crate::plan::OwnPaneFact::Observed`], so zooming a remembered id, or somebody else's pane,
/// does not compile outside this crate:
///
/// ```compile_fail
/// use agentlemancer_core::domain::PaneId;
/// use agentlemancer_core::ports::OwnPane;
/// let forged = OwnPane(PaneId::new(1));
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OwnPane(pub(crate) PaneId);

impl OwnPane {
    /// The pane, for building the `wezterm cli` invocation at the edge.
    #[must_use]
    pub const fn pane(self) -> PaneId {
        self.0
    }

    /// Mints an own pane without any observation — **test kit only**, compiled only under
    /// `cfg(test)` or the `fakes` feature, exactly as [`VerifiedPane::for_test`]. A value from here
    /// asserts nothing about any tick.
    #[cfg(any(test, feature = "fakes"))]
    #[must_use]
    pub const fn for_test(pane: PaneId) -> Self {
        Self(pane)
    }
}

/// Port: everything agentlemancer needs from the `WezTerm` mux.
///
/// What varies behind it is *how we talk to* `WezTerm` — today `wezterm cli` shell-outs;
/// the Lua bridge is a named future second production adapter (ADR-0001).
///
/// Contract for every implementation:
/// - Calls are synchronous and bounded by a timeout; none of them blocks the poll loop
///   indefinitely.
/// - Nothing signals, writes to, or otherwise touches an observed *process* (prime
///   directive). `list_panes` and `activate` never poke the observed.
/// - `Send + Sync` and `&self`-only, so one instance can be shared across the poll,
///   watcher, and action paths without interior mutability at the seam.
///
/// **Amended 2026-08 (ADR-0004).** This contract used to read "the observed are never poked" with
/// no exception. `move_pane` is now that exception: on the user's explicit Call command it moves a
/// pane — a window-manager operation on `WezTerm`'s own state — to the necromancer's window. It
/// still never signals or writes to the *process* inside the pane, and the agent is never told;
/// the prime directive is about the observed process, not about the pane `WezTerm` holds it in.
///
/// Used behind `dyn`, so it stays object-safe: no generic methods, no `Self` returns.
pub trait Mux: Send + Sync {
    /// Every pane the mux knows about, in one pass.
    ///
    /// A snapshot: the observations describe the instant they were taken and expire when
    /// the next tick's snapshot replaces them. An empty vector is a positive claim that the
    /// mux reported no panes, never a stand-in for a failed call.
    ///
    /// # Errors
    ///
    /// `MuxError::Unavailable` or `Timeout` when the mux could not be reached — retriable,
    /// and the caller keeps the previous card list rather than fabricating one.
    /// `CommandFailed` or `Unparseable` when it answered unusably; both carry the
    /// invocation, and `Unparseable` also what was expected and found.
    fn list_panes(&self) -> Result<Vec<PaneObservation>, MuxError>;

    /// [`Self::list_panes`] plus, from the **same** listing, whether `own` may draw its full
    /// reported width ([`DrawLimit`]) — one crossing, not two, because the worker asks this every
    /// gather (`ADR-0024` keeps `wezterm cli list` to one per tick).
    ///
    /// Default: the plain listing and no limit, which is the honest answer of an adapter that
    /// has no geometry to read (every test double, and any mux that reports none). `own` is
    /// `None` when the process does not know its own pane; the limit is then `None` too.
    ///
    /// # Errors
    ///
    /// Exactly [`Self::list_panes`]'s.
    fn list_panes_with_draw_limit(
        &self,
        own: Option<PaneId>,
    ) -> Result<(Vec<PaneObservation>, Option<DrawLimit>), MuxError> {
        let _ = own;
        Ok((self.list_panes()?, None))
    }

    /// Starts a new pane running `spec.program` in `spec.cwd` — the mechanism behind Summon
    /// and Resurrect — and reports the pane the mux minted.
    ///
    /// The returned `PaneId` is an observation like any other: it is not a verified action
    /// target until a later tick sees it.
    ///
    /// `Placement::SplitRight` alone requires the implementation to resolve an explicit anchor
    /// pane first (see `agentlemancer_system::wezterm::WeztermCli::resolve_split_right_anchor`'s
    /// doc); it never falls back to a form that lets the mux guess.
    ///
    /// # Errors
    ///
    /// `MuxError::CommandFailed` when the mux refused — most often because `spec.cwd` no
    /// longer exists, a race inherent to polling. `Unavailable` or `Timeout` when the mux
    /// could not be reached. `MoveTargetUnresolved` when a `SplitRight` arrival could not
    /// resolve its anchor pane first — an honest refusal, never a guess.
    fn spawn(&self, spec: &SpawnSpec) -> Result<PaneId, MuxError>;

    /// Focuses a pane verified in the current tick — the mechanism behind Jump.
    ///
    /// Takes a `VerifiedPane`, so the compiler rules out focusing a remembered pane id
    /// (Blast Radius). Best-effort across `macOS` OS windows (`wezterm#3542`): where the
    /// mux cannot raise another OS window, that limitation is surfaced as this call's
    /// outcome and never silently swallowed.
    ///
    /// # Errors
    ///
    /// `MuxError::CommandFailed` when the pane is gone — the residual window between
    /// verification and action. `Unavailable` or `Timeout` when the mux could not be
    /// reached.
    fn activate(&self, pane: &VerifiedPane) -> Result<(), MuxError>;

    /// Titles the tab holding `pane` — a new tab `gentle summon` opened at a worktree (`ADR-0042`,
    /// L7). The title is agentlemancer-made text with every foreign part already minted inert.
    ///
    /// # Errors
    ///
    /// `CommandFailed` when the pane is gone; `Unavailable` or `Timeout` when the mux is
    /// unreachable.
    fn set_tab_title(&self, pane: PaneId, title: &crate::domain::InertText)
    -> Result<(), MuxError>;

    /// Moves a pane verified in the current tick to `placement` — the mechanism behind Call.
    ///
    /// **A move, not a copy and not a re-spawn.** One pty, one running agent: the pane the user
    /// was already looking at arrives here, keeping its scrollback and its process (ADR-0004).
    /// Nothing is signalled and nothing is restarted, so an agent mid-answer is undisturbed by
    /// changing where its pane hangs.
    ///
    /// Takes a `VerifiedPane` for the same reason `activate` does: the compiler rules out moving
    /// a remembered pane id, which here would mean dragging somebody else's pane across their
    /// screen (Blast Radius).
    ///
    /// `Placement::NewTab` requires the implementation to resolve the necromancer's own window
    /// before issuing the move, and `Placement::SplitRight` requires resolving an explicit
    /// anchor pane within it (see `agentlemancer_system::wezterm::WeztermCli::move_pane`'s doc for
    /// the full asymmetry across all three placements); neither ever falls back to a form that
    /// lets the mux guess. `NewWindow` alone needs no resolution.
    ///
    /// # Errors
    ///
    /// `MuxError::CommandFailed` when the pane is gone, or when the mux refuses the move — the
    /// residual window between verification and action. `Unavailable` or `Timeout` when the mux
    /// could not be reached. `MoveTargetUnresolved` when a `NewTab` move could not resolve the
    /// necromancer's own destination window, or a `SplitRight` move could not resolve its anchor
    /// pane, first — an honest refusal, never a guess. `MoveWithinOneTab` when a `SplitRight`
    /// move's pane already sits in the resolved anchor's own tab. On every one of them the pane
    /// is left exactly where it was.
    ///
    /// **`NewTab` and `NewWindow` follow the pane to its destination**, activating it once the
    /// move has landed: those two placements are the user saying "send it *somewhere*", and a
    /// send that leaves the user staring at the tab the pane just left is a send they have to go
    /// looking for (`ADR-0005`). That is explicit, user-facing navigation and is deliberately
    /// *not* the rule for a background Banish (see [`Self::move_pane_into_portal`]). Raising another
    /// OS window is best-effort (`wezterm#3542`), exactly as for [`Self::activate`]; a follow
    /// that fails is surfaced as this call's outcome, never swallowed.
    fn move_pane(&self, pane: &VerifiedPane, placement: Placement) -> Result<(), MuxError>;

    /// Starts a new pane **in the Portal**, banishing the Portal's previous occupant to the
    /// Shadowrealm — Resurrect's and Summon's arrival under `arrivals.mode = "portal"`.
    ///
    /// The choreography is fixed and verified (`portal_pane_mechanics.rs` Q1a/Q1c/Q3a, `ADR-0005`):
    /// the newcomer splits *into* the Portal pane's own region first, and only then is the
    /// previous occupant moved out — that order is what makes the newcomer inherit the region
    /// exactly, with no stored geometry to reproduce. `spec.placement` is ignored: this call
    /// *is* the placement.
    ///
    /// **The previous occupant is never signalled, never closed, and never told.** It keeps its
    /// pty, its process, and its scrollback; it is only somewhere else, still working
    /// (CONTEXT.md "Banish"). Banishing it must not change which tab the user is looking at, so an
    /// implementation may use only non-activating operations for that half; the arrival half may
    /// activate the Portal, which is what the user asked for.
    ///
    /// # Errors
    ///
    /// `MuxError::MoveTargetUnresolved` when, and **only** when, `arrival.portal` is not in a fresh
    /// pane list taken before anything else was attempted — the designated Portal pane has closed,
    /// nothing was done, and the caller must fall back honestly rather than picking another pane.
    /// This promise is structural, not a convention: once the newcomer has landed in the Portal,
    /// nothing this call does afterwards may be spelled as `MoveTargetUnresolved`, because a
    /// caller that treated it as "nothing happened" would spawn the newcomer a second time.
    ///
    /// `MoveWithinOneTab` when the guard finds a `--move-pane-id` step would orphan a pane —
    /// also before the newcomer has landed. `CommandFailed`, `Unavailable`, `Timeout`, and
    /// `Unparseable` exactly as [`Self::spawn`], for the arrival half only.
    ///
    /// `BanishFailedAfterArrival` when, and only when, the newcomer has already landed in the
    /// Portal and the *banish* half — sending the previous occupant to the Shadowrealm — is what
    /// failed. The caller must treat this as the arrival's own success (the thing the user asked
    /// for did happen) and never retry it: a failure part-way through banishing leaves the mux in
    /// whatever state the failing step reached, and the next tick observes that honestly rather
    /// than this call claiming a rollback it cannot perform.
    fn spawn_into_portal(
        &self,
        spec: &SpawnSpec,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError>;

    /// Moves a pane verified in the current tick **into the Portal**, banishing the Portal's
    /// previous occupant to the Shadowrealm — Call's arrival under
    /// `arrivals.mode = "portal"`, and the come-here direction as well.
    ///
    /// Symmetric to [`Self::spawn_into_portal`] in every respect, and to the come-here direction
    /// too (`portal_pane_mechanics.rs` Q5c: banishing and bringing back are the same operation
    /// with the two panes' roles swapped), so calling this for a Card already sitting in the
    /// Shadowrealm brings it back with no special case at all.
    ///
    /// A **move**, like [`Self::move_pane`]: one pty, one running agent, nothing signalled.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn_into_portal`]. Additionally `MoveWithinOneTab` when `pane` already sits in
    /// the Portal pane's own tab — including when it *is* the Portal pane, which would otherwise ask
    /// the mux to split a pane against itself.
    fn move_pane_into_portal(
        &self,
        pane: &VerifiedPane,
        arrival: PortalArrival,
    ) -> Result<PortalArrived, MuxError>;

    /// Renames the Shadowrealm workspace back to [`DEFAULT_WORKSPACE`] — the guaranteed way back
    /// into every hidden window at once, `gentle shadowrealm release`'s whole mechanism (`ADR-0009`'s
    /// 2026-08-10 addendum, `workspace_hiding_mechanics.rs`'s `Q4c`).
    ///
    /// **The second one-outcome invariant of that addendum: decide and report from a fresh listing
    /// taken *before* the rename, never from the rename's own exit code.** `wezterm cli
    /// rename-workspace` on a workspace that does not exist is not refused — it exits zero and
    /// changes nothing — so an implementation that read the rename's `Result` to decide whether
    /// anything was released would announce a release that never happened. An implementation
    /// therefore takes its own listing, answers [`ShadowrealmRelease::Empty`] and runs the rename
    /// **not at all** when it shows nothing banished, or runs the rename exactly once and answers
    /// [`ShadowrealmRelease::Released`] naming what that listing found.
    ///
    /// # Errors
    ///
    /// Whatever the listing itself can raise (`Unavailable`, `Timeout`, `CommandFailed`,
    /// `Unparseable`) — the rename is never attempted on a listing that failed. `CommandFailed`
    /// when the rename itself is refused; unlike the no-op case above, a refusal here **is** a real
    /// failure, since the listing just proved there was something to release.
    fn release_shadowrealm(&self) -> Result<ShadowrealmRelease, MuxError>;

    /// The text currently visible in a pane verified this tick — **screen corroboration**'s one
    /// reach into the world (`ADR-0013`).
    ///
    /// A **read**, and the narrowest kind: it asks the mux what its own terminal model holds for
    /// that pane and touches neither the pane nor the process inside it. Nothing is written,
    /// nothing is signalled, nothing is activated, and the observed harness cannot tell it
    /// happened — the prime directive's "do no harm to the observed" is untouched by it.
    ///
    /// Takes a [`VerifiedPane`] for the same reason [`Self::activate`] does: the compiler rules
    /// out reading a *remembered* pane id, which after a `WezTerm` restart would be reading a
    /// stranger's terminal (Blast Radius). It is also what keeps the caller honest about cost —
    /// the value can only come from a Card `reconcile` minted one for this tick.
    ///
    /// **Exactly what is visible now, and nothing behind it.** Both Harnesses' TUIs are
    /// alternate-screen programs, and `crates/agentlemancer-e2e/tests/screen_text_recognition.rs` verified that no
    /// `--start-line` reaches past an alternate screen: an implementation must not try to widen
    /// this with scrollback, because there is none to widen it with.
    ///
    /// **One process spawn per call** for the production adapter (8-13 ms, measured in the same
    /// spike). Callers bound how often they ask; see
    /// [`screen::plan_probes`](crate::screen::plan_probes).
    ///
    /// # Errors
    ///
    /// `MuxError::CommandFailed` when the pane is gone — the residual window between verification
    /// and the read, exactly as for [`Self::activate`] — or when the mux refuses for any other
    /// reason it words itself. `Unavailable` or `Timeout` when the mux could not be reached, and
    /// `Unparseable` when what came back was not text. **Every one of them means the channel said
    /// nothing**, which is what an unrecognized screen means too: a caller must degrade to
    /// `Unknown`, never to a state and never to a failed tick.
    fn read_screen(&self, pane: &VerifiedPane) -> Result<String, MuxError>;

    /// Reads the visible text of the selected agent's pane for the cockpit preview
    /// (`ADR-0034`) — that, and nothing else.
    ///
    /// **A distinct value path from [`Self::read_screen`]** (R8): the engine's read never
    /// feeds the preview, and the preview's text never reaches the rule engine. The two are
    /// separate methods so that a fake can script them apart, the e2e shim can count them apart,
    /// and a trace can tell which one ran — a shared method would let one quietly stand in for
    /// the other.
    ///
    /// Takes a [`VerifiedPane`] for [`Self::read_screen`]'s reason: the compiler rules out
    /// reading a *remembered* pane id, which after a `WezTerm` restart would be reading a
    /// stranger's terminal (Blast Radius).
    ///
    /// **One process spawn per call** for the production adapter, with no retry and no
    /// follow-up; the preview lane bounds how often it asks.
    ///
    /// # Errors
    ///
    /// As [`Self::read_screen`]: `MuxError::CommandFailed` when the pane is gone or the mux
    /// refuses, `Unavailable` or `Timeout` when it could not be reached, and `Unparseable` when
    /// what came back was not text. Every one of them becomes one fixed preview label
    /// (`PreviewFailure`); the error's own words, stderr included, never leave the preview lane.
    fn read_preview(&self, pane: &VerifiedPane) -> Result<String, MuxError>;

    /// Zooms agentlemancer's own pane to its whole tab, or back — the mechanism behind `z`
    /// (`ADR-0033`). `zoom` is absolute ([`Zoom`]); there is no toggle form.
    ///
    /// Takes an [`OwnPane`], so the compiler rules out zooming any pane but the one this process
    /// runs in, as this tick observed it. Hides and restores the tab's other panes; moves,
    /// signals and closes nothing.
    ///
    /// # Errors
    ///
    /// `MuxError::CommandFailed` when the mux refused (the pane gone since the tick), and
    /// `Unavailable` or `Timeout` when it could not be reached.
    fn set_zoom(&self, pane: &OwnPane, zoom: Zoom) -> Result<(), MuxError>;

    /// Which pane the GUI clients are focused on — one `wezterm cli list-clients --format json`
    /// call (`ADR-0029`, Q6). `idle_time` is never read.
    ///
    /// Called exactly once per tick by the shell. Only [`FocusReading::Known`] is a focus claim;
    /// every other reading clears nothing.
    ///
    /// # Errors
    ///
    /// `Timeout`, `Unavailable` or `CommandFailed` when the mux could not answer, and
    /// `Unparseable` when the listing was not the JSON shape expected. The shell records the
    /// error and maps it to [`FocusReading::Unreachable`]; a focus error never fails a tick.
    fn focus(&self) -> Result<FocusReading, MuxError>;

    /// Opens one Spell Step's pane and reports the pane `WezTerm` minted. Activates nothing: a
    /// Spell's one activation is its final focus ([`Self::activate_spawned`]).
    ///
    /// A split names an explicit anchor pane and never falls back to the focused one.
    ///
    /// # Errors
    ///
    /// `CommandFailed` when `WezTerm` refused (a vanished anchor, a missing folder); `Unavailable`
    /// or `Timeout` when it could not be reached; `ArgvUnquotable` when a word holds NUL.
    fn spawn_layout(&self, request: &LayoutSpawn) -> Result<PaneId, MuxError>;

    /// Brings a pane this process just created to the front: exactly one `activate-pane`, no `activate-tab` and
    /// no listing before it (with a GUI client attached the `activate-tab` + `activate-pane` pair did not hold the
    /// focus, `WezTerm` #4390 and #4693 — ADR-0057). Takes a bare [`PaneId`] because the id
    /// is the Spell's own newcomer, never a remembered Card's.
    ///
    /// # Errors
    ///
    /// The first failing `wezterm cli` call's error.
    fn activate_spawned(&self, pane: PaneId) -> Result<(), MuxError>;
}

/// What `gentle shadowrealm release` found and did, decided from one fresh listing taken **before**
/// the rename that would release it (`ADR-0009`'s 2026-08-10 addendum, [`Mux::release_shadowrealm`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShadowrealmRelease {
    /// That listing showed no pane in the Shadowrealm at all. No rename was run — there was
    /// nothing to release, and `wezterm cli rename-workspace` on a workspace that does not exist
    /// would have exited zero and changed nothing, which is exactly the silent non-event this
    /// variant exists to say out loud instead.
    Empty,
    /// These panes, held by these windows, were in the Shadowrealm and are now back in
    /// [`DEFAULT_WORKSPACE`]. Panes rather than Cards, deliberately: a banished pane may hold no
    /// Session agentlemancer knows about, and naming Cards here would claim a join this call never
    /// made.
    Released {
        /// The panes that were released, ascending.
        panes: Vec<PaneId>,
        /// The hidden windows that held them, ascending.
        windows: Vec<WindowId>,
    },
}

/// Port: the OS process table — read every tick, and written to in exactly one place.
///
/// Its own port because it varies with the *operating system*, not with `WezTerm` — ports
/// are grouped by what varies together, never by "both happen to be shell-outs". The
/// production adapter shells out to `ps` and to `kill`; tests substitute
/// `fakes::FakeProcessTable`, because there is no local stand-in for a real process table and
/// no test may ever signal a real process.
///
/// **Amended 2026-08 (ADR-0004).** This trait's contract used to be "read-only: no
/// implementation may signal or alter a process it observes". Slay makes that false, and the
/// honest contract is narrower:
///
/// - `processes_on_tty` is read-only, and is the only method the poll loop ever calls. Nothing
///   on the tick path can signal anything.
/// - [`Self::terminate`] is the single write, reachable only from a user's direct, confirmed
///   Slay, and it can only be aimed at an
///   [`AttributedProcess`] — a value nothing outside
///   `agentlemancer-core` can mint, and that `reconcile` mints only when this tick proves the process
///   is the named Card's own Harness. There is no way to spell "signal this pid".
///
/// The name is left as `ProcessInspector`: renaming a port ripples through every doc and
/// adapter that names it, and the trait's contract — not its identifier — is what callers are
/// held to. Recorded here rather than left as a silent mismatch.
pub trait ProcessInspector: Send + Sync {
    /// The processes attached to `tty`, in the order the process table listed them.
    ///
    /// `Ok(vec![])` for a tty with no processes *and* for a tty that no longer exists:
    /// absence is data, and the caller distinguishes "nothing there" from "could not look"
    /// by the `Result`, not by an empty vector.
    ///
    /// # Errors
    ///
    /// `ProcessInspectError::Unavailable` or `Timeout` when the inspector could not be run
    /// — retriable. `CommandFailed` or `Unparseable` when it answered unusably;
    /// `Unparseable` names the tty, what was expected, and what was found. A failure here
    /// derives `Unknown`, never `Dead`.
    fn processes_on_tty(
        &self,
        tty: &TtyName,
    ) -> Result<Vec<ProcessObservation>, ProcessInspectError>;

    /// Every process the table reports with **no controlling terminal**, in its own order, each
    /// carrying `tty: None`.
    ///
    /// Read-only, and called once per tick beside the per-tty lookups. It exists because the
    /// ttys worth inspecting are learned from the panes, so a Session running detached — no
    /// terminal, no pane, no tty — was invisible to every tick and could never have the pid its
    /// own harness store names confirmed as running (`reconcile`'s Rule L1). Absence of a pid was
    /// therefore being read as death for exactly the Sessions the process table can still see
    /// perfectly well.
    ///
    /// Implementations report what the table said and classify nothing, as everywhere else in
    /// this trait: which of these processes is a Harness is the shell's attribution
    /// (`agentlemancer::gather`), and what any of it means about a Session is `reconcile`'s.
    ///
    /// `Ok(vec![])` is an answer — a machine on which nothing runs detached — and is told apart
    /// from "could not look" by the `Result`, never by the emptiness of the vector.
    ///
    /// # Errors
    ///
    /// The same failures as [`Self::processes_on_tty`], except that no tty can be named as the
    /// position of a parse failure — there is none — so an unusable listing is
    /// [`ProcessInspectError::UnparseableListing`]. A failure here derives `Unknown`, never
    /// `Dead`: it makes this tick's view of the process table incomplete, exactly as a failed
    /// per-tty lookup does.
    fn processes_without_tty(&self) -> Result<Vec<ProcessObservation>, ProcessInspectError>;

    /// Asks one attributed agent process to end — the mechanism behind Slay.
    ///
    /// **`SIGTERM` and nothing else, ever.** Not `SIGKILL`, not a second signal after a
    /// timeout, not closing the pane out from under it: the agent is *asked*, on the user's
    /// direct command, and whether it takes the time to flush its transcript and exit cleanly is
    /// its own business (prime directive — do no harm to the observed; ADR-0004). An agent that
    /// ignores the signal keeps running, and the next tick says so honestly.
    ///
    /// The pane is left alone. Slay ends a Session's process; what happens to the pane
    /// afterwards is the shell's and the user's, not agentlemancer's.
    ///
    /// Implementations must signal exactly `process.pid()` and nothing else — no process group,
    /// no children, no negative pid. The blast radius of this call is one process.
    ///
    /// # Errors
    ///
    /// `TerminateError::Refused` when the signalling harness answered with a failure — the
    /// process exited between this tick and the signal, or belongs to another user; its own
    /// words are carried verbatim. `Unavailable` or `Timeout` when the signalling binary could
    /// not be run or did not finish. On every variant except `Timeout`, nothing was signalled.
    fn terminate(&self, process: &AttributedProcess) -> Result<(), TerminateError>;
}

/// Why a pid's open files could not be listed — every variant degrades that pid to "no fd
/// evidence", never to a guess (ADR-0028).
#[derive(Debug, thiserror::Error)]
pub enum OpenFilesError {
    /// The pid's file table was there but could not be read whole: an entry that is not a
    /// readable link, a permission refusal, or the probe exiting non-zero. One unreadable
    /// entry spoils the whole answer, because the entry nobody could read might have been a
    /// second Session — "exactly one" cannot be claimed over a partial table.
    #[error("open files of pid {pid:?} were not readable: {reason}")]
    Unreadable {
        /// The pid asked about.
        pid: Pid,
        /// What failed, in the probe's own words.
        reason: String,
    },
    /// The probe itself could not run (no `lsof` on `PATH`, no procfs mounted).
    #[error("the open-file probe {probe:?} could not run: {reason}")]
    Unavailable {
        /// The probe that was asked — a path to `lsof` or to the procfs root.
        probe: PathBuf,
        /// What failed, in the probe's own words.
        reason: String,
    },
}

/// Why one fact about a live process could not be had (ADR-0059): every variant is an absence — the consumer reads
/// "unknown", never a guess and never "elsewhere" or "older".
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProcessFactError {
    /// The OS refused or had nothing: the pid is gone (vanished, reaped), the read was denied (another user's
    /// process), or the probe exited non-zero. `reason` is the OS's or probe's own words.
    #[error("pid {pid:?}: {reason}")]
    Unreadable {
        /// The pid asked about.
        pid: Pid,
        /// What failed, in the OS's or probe's own words.
        reason: String,
    },
    /// The OS answered, but not with something usable: a working folder that is relative, not UTF-8, marked
    /// `(deleted)` by Linux, or annotated or escaped by lsof; a start that is unparseable or after "now".
    #[error("pid {pid:?}: unusable answer: {found}")]
    Unusable {
        /// The pid asked about.
        pid: Pid,
        /// What was found, in words.
        found: String,
    },
    /// The probe itself could not run (no procfs, no `lsof`/`ps`, a timeout, an architecture whose `USER_HZ` is
    /// not known).
    #[error("the probe {probe:?} could not run: {reason}")]
    Unavailable {
        /// The probe that was asked — a path to a program or to a procfs file.
        probe: PathBuf,
        /// What failed, in the probe's own words.
        reason: String,
    },
}

/// When a process started, as an interval on the wall clock that holds the true start (ADR-0059): the start is
/// strictly after `earliest` and strictly before `latest`. Both are whole milliseconds, `earliest` rounded down and
/// `latest` rounded up, so the interval only ever widens. Its width is the measurement's uncertainty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessStart {
    /// No later than one millisecond before the true start.
    pub earliest: Timestamp,
    /// No earlier than one millisecond after the true start.
    pub latest: Timestamp,
    /// `true` when the OS gave the start only to the whole second (macOS's `lstart`; the interval is then
    /// `[S, S + 1 s)` and `earliest` is `S − 1 ms`), `false` when the interval is a few hundredths of a second wide
    /// (Linux). It is how a consumer's order against the start is decided, in one place
    /// (`Breadcrumb::written_after`) — no consumer branches on the platform (operator ruling O1).
    pub whole_second: bool,
}

/// Port: the paths one process holds open — the one seam both operating systems' fd probes
/// sit behind (Linux reads `/proc/<pid>/fd`; macOS runs `lsof -n -P -a -p <pid> -Fn`), so
/// what consumes the answer cannot tell the two apart (ADR-0028).
///
/// Read-only. Paths are returned **as the operating system spelled them** — not
/// canonicalised: comparing them against a root (lsof's `/private/tmp/…` against omp's own
/// `/tmp/…`) is the consumer's job, done once, the same way for both probes. Order is the
/// probe's own and means nothing; a path open on two fds appears twice. The trait also answers two facts about
/// the process itself — its working folder and its start — asked only where a consumer needs them (ADR-0059).
pub trait OpenFileProbe: Send + Sync {
    /// Every path `pid` holds open right now, non-file entries (sockets, pipes, anonymous
    /// inodes) included as whatever path text the probe printed.
    ///
    /// # Errors
    ///
    /// [`OpenFilesError::Unreadable`] when any entry of the pid's table could not be read
    /// (a partial table is never returned); [`OpenFilesError::Unavailable`] when the probe
    /// could not run at all.
    fn open_files(&self, pid: Pid) -> Result<Vec<PathBuf>, OpenFilesError>;

    /// `pid`'s own working folder, now: absolute and UTF-8, as the OS spells it (not canonicalised — the consumer
    /// resolves its physical form, ADR-0043). Read only at a worktree removal's decision (ADR-0059).
    ///
    /// # Errors
    ///
    /// [`ProcessFactError`]: every variant is an absence, never a guess.
    fn working_folder(&self, pid: Pid) -> Result<PathBuf, ProcessFactError>;

    /// When `pid` started, as an interval on the wall clock (ADR-0059). Read only for an omp process a terminal
    /// breadcrumb is about to name (ADR-0028's 2026-11-16 amendment).
    ///
    /// # Errors
    ///
    /// [`ProcessFactError`]: every variant is an absence, never a guess.
    fn started(&self, pid: Pid) -> Result<ProcessStart, ProcessFactError>;
}

/// Port: one Harness, behind the Adapter seam (ADR-0002).
///
/// A real seam by the YAGNI seam test — Claude Code, opencode, and omp all exist. What varies
/// behind it is the *harness*: where its Sessions live, how it resumes one, what its
/// extension mechanism is. The hostile files themselves are locally substituted *inside*
/// each adapter (a temp `~/.claude` tree, a temp fixture database, a temp omp agent root),
/// so no filesystem port is needed.
///
/// Best-effort by documented policy (Hyrum's Law): these are other programs' internals and
/// they change under us by design. Every gap is data in the return value — a `HarnessReach`,
/// a `skipped` entry, an `ActivityHint::Unrecognized` — never a guess, never a panic, and
/// never a fabricated state.
///
/// Writing into a harness's domain happens in exactly two places on this trait —
/// `rename_session` and `apply_integration`/`uninstall_integration` — and both are
/// user-initiated. Nothing else here writes anything.
pub trait HarnessAdapter: Send + Sync {
    /// Which harness this adapter speaks for. Constant for the adapter's lifetime; the
    /// `harness` field of everything it returns equals this.
    fn harness(&self) -> HarnessKind;

    /// One observation pass: this harness's slice of the Catalog plus per-Session
    /// corroborating signals.
    ///
    /// Infallible by design — it never fails as a whole, because a harness that is only
    /// half-readable must still contribute what it has. Per-entry failures land in
    /// `HarnessObservation::skipped` with path, expectation, and finding; a store that
    /// could not be opened at all is a `HarnessReach`, so an empty listing is never
    /// mistaken for "this harness has no Sessions".
    ///
    /// `now` is the shell's stamp for this pass, recorded on the observation. Adapters must
    /// not do freshness arithmetic with it: deciding what is stale is `reconcile`'s, over
    /// the whole snapshot.
    fn observe(&self, now: Timestamp) -> HarnessObservation;

    /// The command line that invokes this harness's own *resume* mechanism for `session` —
    /// the machinery Resurrect runs (CONTEXT.md: "resume" is the harness's word, Resurrect
    /// the user's).
    ///
    /// Pure: it builds a command line and checks nothing. Whether the Session still exists
    /// is decided from observations, not here.
    fn resume_argv(&self, session: &SessionId) -> Argv;

    /// The command line that starts a fresh Session — the machinery Summon runs. The new
    /// Session's id is minted by the harness, not by agentlemancer, and is learned from a later
    /// observation pass.
    ///
    /// With `prompt`, the same invocation with the prompt as the Harness's own first message,
    /// **one adapter-built argument** and the last word of the line (never keystrokes, never a
    /// print or headless mode — `ADR-0057` slice 2). Each adapter documents its form beside its
    /// implementation; `None` is byte-identical to the invocation without a prompt.
    fn summon_argv(&self, prompt: Option<&SummonPrompt>) -> Argv;

    /// The Session **this harness's own resume invocation** names, parsed back out of a running
    /// process's command line — [`resume_argv`](Self::resume_argv) read in reverse
    /// (`ADR-0002`'s 2026-08-09 addendum).
    ///
    /// `args` is a process's whole argv, space-joined, exactly as
    /// [`ProcessObservation::args`] carries it. Pure, total, and cheap: it parses a string and
    /// reaches for nothing.
    ///
    /// **Positive recognition or nothing.** An implementation may answer `Some` only on an exact
    /// token match of its own resume flag followed by a non-empty argument — never a substring
    /// search, never "the last thing that looks like an id", never a guess from a shape it does
    /// not recognize. Anything else is `None`, which costs exactly what not looking costs. This
    /// reads another harness's command line, which is a surface it never promised (Hyrum's Law),
    /// so a parse that could be wrong must not happen at all.
    ///
    /// **`None` is a legitimate permanent answer.** `claude_code` returns it unconditionally and
    /// on purpose: a resumed Claude Code Session forks a *new* id, so the id in `claude --resume
    /// <id>` names the predecessor, and linking a live process to it would revive the
    /// immortal-`Idle` lie `reconcile`'s Rule L2 lapse exists to remove.
    ///
    /// The caller (`agentlemancer::gather`) asks only the adapter whose [`harness`](Self::harness)
    /// already matches the process's own attribution, so an implementation may assume the argv
    /// belongs to its own harness — and must still answer `None` on anything it cannot read.
    fn session_in_argv(&self, args: &str) -> Option<SessionId>;

    /// Writes a new title through to the harness's own store.
    ///
    /// Best-effort *and* explicitly user-triggered: the local alias is applied by `plan`
    /// regardless, so this failing changes what the harness shows, never what agentlemancer
    /// shows. Implementations must refuse rather than write into a store whose shape they
    /// do not recognize (prime directive: do no harm to the observed).
    ///
    /// # Errors
    ///
    /// `RenameError::Unsupported` when the harness has no native rename — an expected
    /// outcome, not a malfunction. `UnknownSession` when its store does not hold the
    /// Session. `Locked` or `Io` when the write could not happen now — retriable.
    /// `Unexpected` when the store is not shaped as expected, in which case nothing was
    /// written.
    fn rename_session(&self, session: &SessionId, title: &str) -> Result<(), RenameError>;

    /// Validates the user's config and returns exactly what installing this harness's
    /// Integration would write — with no side effects whatsoever (Fail at Install Time).
    ///
    /// A plan with no writes means the Integration is already installed as this agentlemancer
    /// writes it. Unknown fields in the user's config are preserved in the planned content,
    /// never dropped.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnparseable` or `ConfigUnexpected` on anything the
    /// installer does not recognize — reported with path, expectation, and finding, with
    /// the config untouched. `Io` when the config could not be read.
    fn plan_integration_install(&self) -> Result<InstallPlan, IntegrationError>;

    /// Applies a plan previously produced by `plan_integration_install` and shown to the
    /// user.
    ///
    /// Idempotent: applying an already-applied plan writes nothing. Aborts untouched if the
    /// config drifted since planning, and refuses a plan built for another harness instead
    /// of writing it into the wrong config.
    ///
    /// # Errors
    ///
    /// `IntegrationError::PlanStale` when the config changed since planning — nothing
    /// written, re-run install. `ProgramMismatch` when `plan.harness` is not this adapter's.
    /// `Io` when a write failed.
    fn apply_integration(&self, plan: &InstallPlan) -> Result<(), IntegrationError>;

    /// Removes exactly what installing wrote, leaving every unrelated part of the user's
    /// config intact.
    ///
    /// Idempotent: uninstalling an absent Integration succeeds and changes nothing.
    ///
    /// # Errors
    ///
    /// `IntegrationError::ConfigUnparseable` or `ConfigUnexpected` when the config cannot
    /// be edited safely — nothing is written, so a partial uninstall is never left behind.
    /// `Io` when a write failed.
    fn uninstall_integration(&self) -> Result<(), IntegrationError>;
}

/// Every structural way `git worktree remove` can fail to even report a git message
/// (`ADR-0020`, D16, D17d) — "a real quote, or a typed reason", never a fabricated or empty
/// quote in between.
///
/// `Display` (via `thiserror`) stays pinned to the necromancer column, exactly like every other
/// user-facing type in this crate (`ADR-0015`) — a user-facing caller must use
/// [`Self::full_in`]/[`Self::compact_in`] instead, never `to_string()`.
#[derive(Debug, thiserror::Error)]
pub enum WorktreeRemoveError {
    /// `git` could not be run at all. Retriable; nothing was removed.
    #[error("cannot remove: {} could not be run: {source}", bin.display())]
    Unavailable {
        /// The binary that could not be run.
        bin: PathBuf,
        /// The underlying OS failure.
        #[source]
        source: io::Error,
    },
    /// The call did not finish inside its bound. Retriable, and reported as unknown rather
    /// than as either outcome.
    #[error("`{argv:?}` timed out after {after_millis}ms")]
    Timeout {
        /// The arguments passed to `git`.
        argv: Vec<String>,
        /// The bound that was exceeded, in milliseconds.
        after_millis: u64,
    },
    /// `git` was ended by a signal before it finished (`ExitStatus::code() == None`). Terminal and
    /// **not a refusal**: no completed refusal authorises a forced deletion (`ADR-0055`), whatever
    /// the process had written to stderr by then — which is therefore never read, quoted or
    /// classified. The world is re-read as for every error; nothing is retried.
    #[error("`{argv:?}` was ended by a signal ({signal:?}) before it finished")]
    Signaled {
        /// The arguments passed to `git`.
        argv: Vec<String>,
        /// The signal's number, where the platform reports it.
        signal: Option<i32>,
    },
    /// The worktree's own folder no longer exists. Terminal; structural, told apart from a
    /// `git` refusal rather than inferred from its wording.
    #[error("{} no longer exists", folder.display())]
    FolderGone {
        /// The worktree folder that was to be removed.
        folder: PathBuf,
    },
    /// `git` ran and refused, with a **usable** message (D16: non-empty, not whitespace-only,
    /// valid UTF-8) — the only case whose text a caller may quote to the user verbatim. Terminal;
    /// nothing was removed.
    ///
    /// **Intended to be reached only via [`Self::command_failed`]**, never by naming this
    /// variant directly — usability is decided once, at that constructor, from git's raw stderr
    /// bytes, so production code never re-applies D16's test at each render site (F8-I7's own
    /// finding: a bare `Vec<u8>` field let a caller skip the check and quote empty or
    /// invalid-UTF-8 stderr through `Display` unconditionally). **Not type-enforced**, corrected
    /// here per `F20-I4`: this is a `pub enum`, and Rust gives every variant's fields the same
    /// visibility as the enum itself, so nothing stops a caller in any crate from writing
    /// `CommandFailed { argv, stderr }` directly (this crate's own tests do exactly that, on
    /// purpose, to build fixtures) — unlike [`crate::domain::WorktreeTarget`]'s `pub(crate)`
    /// fields, an enum has no per-variant privacy to lean on. The production adapter
    /// (`agentlemancer_system::worktree_remove::GitWorktreeRemover`) is written to go through
    /// `command_failed` always; [`Self::full_in`]/[`Self::compact_in`] scrub at render time
    /// regardless (`F18-I1`), precisely because construction can't be the only guarantee.
    #[error("`{argv:?}` was refused: {stderr}")]
    CommandFailed {
        /// The arguments passed to `git`.
        argv: Vec<String>,
        /// git's own stderr, trimmed, valid UTF-8, guaranteed non-empty by construction.
        stderr: String,
    },
    /// `git` ran and refused, but its stderr was empty, whitespace-only, or not valid UTF-8 —
    /// D16's "not a quote" case. Terminal; nothing was removed. Never carries a fabricated or
    /// empty quote — [`Self::full_in`]/[`Self::compact_in`] speak instead.
    #[error("`{argv:?}` was refused with no usable message")]
    CommandFailedUnusable {
        /// The arguments passed to `git`.
        argv: Vec<String>,
    },
}

/// What `git worktree remove` being ended by a signal reads as, after the word "git": agentlemancer's
/// own words, never git's stderr.
#[must_use]
pub fn signal_words(signal: Option<i32>) -> String {
    match signal {
        Some(number) => format!("was ended by signal {number} before it finished"),
        None => "was ended by a signal before it finished".to_owned(),
    }
}

/// One line of git's own stderr, scrubbed for display: the same control-character discipline
/// wave 30 established for native titles (`crate::domain::is_title_text`) — never
/// `crate::domain::scrub_title_text`, which collapses whitespace and would erase a multi-line
/// message's own structure (D16, `F18-I1`).
fn scrub_stderr_line(line: &str) -> String {
    line.chars()
        .filter(|ch| crate::domain::is_title_text(*ch))
        .collect()
}

/// The whole of git's own stderr, scrubbed line by line and rejoined with its own newlines
/// intact — [`scrub_stderr_line`] applied to every line, never to the whole text at once (which
/// would flatten it).
fn scrub_stderr(text: &str) -> String {
    text.lines()
        .map(scrub_stderr_line)
        .collect::<Vec<String>>()
        .join("\n")
}

impl WorktreeRemoveError {
    /// The one place D16's "usable" test is applied: non-empty after trimming, and valid UTF-8.
    /// `stderr` is git's own raw bytes; this is the **intended** path to [`Self::CommandFailed`]
    /// or [`Self::CommandFailedUnusable`] — not the type-enforced one (see [`Self::CommandFailed`]'s
    /// own doc, `F20-I4`) — so every well-behaved caller gets the same answer for the same bytes.
    #[must_use]
    pub fn command_failed(argv: Vec<String>, stderr: &[u8]) -> Self {
        match std::str::from_utf8(stderr) {
            Ok(text) if !text.trim().is_empty() => Self::CommandFailed {
                argv,
                stderr: text.trim().to_owned(),
            },
            _ => Self::CommandFailedUnusable { argv },
        }
    }

    /// Retriable-vs-terminal, structural (D16, mirroring `RepoProbeError`'s own split): a
    /// caller may retry `Unavailable`/`Timeout`, never the other two.
    #[must_use]
    pub const fn retriable(&self) -> bool {
        match self {
            Self::Unavailable { .. } | Self::Timeout { .. } => true,
            Self::FolderGone { .. }
            | Self::Signaled { .. }
            | Self::CommandFailed { .. }
            | Self::CommandFailedUnusable { .. } => false,
        }
    }

    /// The whole sentence, in `words` (`ADR-0020`, D17d) — the structural cases' own two-column
    /// prose; a **usable** `CommandFailed`'s own `stderr` is quoted in both columns, unreworded
    /// (D9, D16: git's own words are never translated or routed through `Words`) but passed
    /// through `scrub_stderr` first, per line, so a hostile control or bidi-format byte in
    /// another program's stderr can never speak to agentlemancer's own terminal (the same discipline
    /// wave 30 established for native titles, corrected onto this render site by `F18-I1`: an
    /// earlier round scrubbed only the notices-list copy of this text and left the footer's own
    /// `compact_in` reading raw bytes).
    #[must_use]
    pub fn full_in(&self, words: crate::lexicon::Words) -> String {
        use crate::lexicon::Words;
        match (self, words) {
            (Self::Unavailable { bin, .. }, Words::Necromancer) => format!(
                "the worktree could not be removed: {} could not be run",
                bin.display()
            ),
            (Self::Unavailable { bin, .. }, Words::Plain) => format!(
                "the folder could not be deleted: {} could not be run",
                bin.display()
            ),
            (Self::Timeout { .. }, Words::Necromancer) => {
                "the worktree could not be removed: git did not answer in time".to_owned()
            }
            (Self::Timeout { .. }, Words::Plain) => {
                "the folder could not be deleted: git did not answer in time".to_owned()
            }
            (Self::Signaled { signal, .. }, Words::Necromancer) => format!(
                "the worktree was not removed: git {}",
                signal_words(*signal)
            ),
            (Self::Signaled { signal, .. }, Words::Plain) => {
                format!("the folder was not deleted: git {}", signal_words(*signal))
            }
            (Self::FolderGone { folder }, Words::Necromancer) => {
                format!(
                    "the worktree was not removed: {} is already gone",
                    folder.display()
                )
            }
            (Self::FolderGone { folder }, Words::Plain) => {
                format!(
                    "the folder was not deleted: {} is already gone",
                    folder.display()
                )
            }
            (Self::CommandFailed { stderr, .. }, Words::Necromancer | Words::Plain) => {
                scrub_stderr(stderr)
            }
            (Self::CommandFailedUnusable { .. }, Words::Necromancer) => {
                "the worktree was not removed: git refused it but gave no readable reason"
                    .to_owned()
            }
            (Self::CommandFailedUnusable { .. }, Words::Plain) => {
                "the folder was not deleted: git refused it but gave no readable reason".to_owned()
            }
        }
    }

    /// The remedy-first short form, in `words`, for a footer with no room for the whole
    /// sentence (mirroring `ArchiveSafetyRefusal::compact_in`'s own precedent).
    ///
    /// D17's own rule (never a merged `|` pattern, even when the two columns coincide) means
    /// several arms below are two separate, identical-bodied arms rather than one — deliberate
    /// (`F16-I3`). `CommandFailed`'s own arm stays merged: git's own stderr is the one documented
    /// exemption from this rule (D9, D16 — never translated, quoted verbatim or not at all).
    #[must_use]
    #[expect(
        clippy::match_same_arms,
        reason = "each vocabulary's sentence is its own arm, even where the two read the same"
    )]
    pub fn compact_in(&self, words: crate::lexicon::Words) -> String {
        use crate::lexicon::Words;
        match (self, words) {
            (Self::Unavailable { .. }, Words::Necromancer) => "git could not be run".to_owned(),
            (Self::Unavailable { .. }, Words::Plain) => "git could not be run".to_owned(),
            (Self::Timeout { .. }, Words::Necromancer) => "git timed out".to_owned(),
            (Self::Timeout { .. }, Words::Plain) => "git timed out".to_owned(),
            (Self::Signaled { .. }, Words::Necromancer) => "git was ended by a signal".to_owned(),
            (Self::Signaled { .. }, Words::Plain) => "git was ended by a signal".to_owned(),
            (Self::FolderGone { .. }, Words::Necromancer) => "folder already gone".to_owned(),
            (Self::FolderGone { .. }, Words::Plain) => "folder already gone".to_owned(),
            // git's own first line, exactly as D16 asks for the footer tier — usable stderr may
            // itself be multi-line, and only the first line fits a ~40-cell footer. Git's own
            // words are never translated (D9, D16) — the one documented exemption from this
            // module's own per-vocabulary-arm rule. Scrubbed like `full_in`'s own copy (`F18-I1`):
            // the footer is a render site exactly like the notices list, and control/bidi bytes
            // reach it the same way.
            (Self::CommandFailed { stderr, .. }, Words::Necromancer | Words::Plain) => {
                scrub_stderr_line(stderr.lines().next().unwrap_or(stderr.as_str()))
            }
            (Self::CommandFailedUnusable { .. }, Words::Necromancer) => {
                "git refused, no reason given".to_owned()
            }
            (Self::CommandFailedUnusable { .. }, Words::Plain) => {
                "git refused, no reason given".to_owned()
            }
        }
    }
}

/// D17's own carrier for a successful `Command::RemoveWorktree` (`ADR-0020`, A8) — the footer
/// line `execute::remove_worktree` reports on `Ok(())`, written out whole per vocabulary rather
/// than built from a shared template (`F18-I2`): necromancer names the worktree, plain names the
/// folder — the same word pairing `ArchiveRefusal`'s own prose already uses. `name` is the
/// worktree's own basename (`WorktreeTarget::toplevel()`'s file name) — full and compact read
/// identically, exactly like [`crate::plan::bury_done_summary`]'s own pair, since the sentence is
/// already as short as `done_tiered`'s two-tier budgeting exists for.
#[must_use]
pub fn worktree_removed_summary(name: &str, words: crate::lexicon::Words) -> (String, String) {
    use crate::lexicon::Words;
    let line = match words {
        Words::Necromancer => format!("{name} removed"),
        Words::Plain => format!("{name} deleted"),
    };
    (line.clone(), line)
}

/// Port: removing a linked git worktree — the removal write (`ADR-0020`, `ADR-0043`) and, only
/// for `d`'s typed second dialog, its one forced form (`ADR-0055`); the other git writes are
/// [`WorktreeCreator`] (`ADR-0042`), [`BranchDeleter`] (`ADR-0043`) and [`WorktreePruner`]
/// (`ADR-0056`). The plain [`Self::remove`] never carries `-f`.
///
/// Its own port, unlike the read-only `git` probing behind Crypts and Chambers
/// (`agentlemancer_system::repo_probe`, deliberately *not* a port: a real temp repository is a
/// cheaper, higher-fidelity substitute than any mock for a **read**). A **destructive** write
/// is different: `execute`'s own tests must be able to exercise every one of
/// [`WorktreeRemoveError`]'s structural cases — a `git` that will not run, a timeout, stderr
/// that is empty or not UTF-8 — without ever coaxing a real `git` binary into each of those
/// states, and a fake substitutable behind a trait is how every other rare or dangerous edge in
/// this codebase is made testable (the same argument `ProcessInspector::terminate` already
/// rests on).
///
/// `Send + Sync` and `&self`-only, matching `Mux`/`ProcessInspector`/`HarnessAdapter`.
pub trait WorktreeRemover: Send + Sync {
    /// Runs `git worktree remove <target.toplevel()>` from `target.root()`, plainly: no `-f`,
    /// no second attempt, no hand-rolled dirty check (D9). git's own refusal is the authority.
    ///
    /// # Errors
    ///
    /// See [`WorktreeRemoveError`]. On every variant, the worktree is untouched.
    fn remove(&self, target: &crate::domain::WorktreeTarget) -> Result<(), WorktreeRemoveError>;

    /// Reads what `git worktree remove --force` would destroy in `target` (`ADR-0055`), in this
    /// remover's own environment — the user's configuration and filters included, so the read
    /// agrees with git's own refusal — each call bounded by the remover's timeout. Never writes. A
    /// read that failed, timed out or was not understood is
    /// [`crate::worktree_remove::LossReading::Unread`], never an empty set.
    fn read_loss(
        &self,
        target: &crate::domain::WorktreeTarget,
    ) -> crate::worktree_remove::LossReading;

    /// Runs `git -C <root> worktree remove --force <toplevel>`: one `--force`, and only a
    /// [`crate::worktree_remove::ConfirmedForce`] — minted by `plan` after the typed name and
    /// every fresh gate — reaches it. Errors and folder checks exactly as [`Self::remove`].
    ///
    /// # Errors
    ///
    /// See [`WorktreeRemoveError`].
    fn force_remove(
        &self,
        force: &crate::worktree_remove::ConfirmedForce,
    ) -> Result<(), WorktreeRemoveError>;
}

/// The ways `git worktree prune` can fail to give an answer (`ADR-0056`). Raw bytes are kept for
/// the report to quote inert; none of it is parsed to decide.
#[derive(Debug, thiserror::Error)]
pub enum WorktreePruneError {
    /// `git` could not be run at all. Nothing ran.
    #[error("cannot prune: {} could not be run: {source}", bin.display())]
    NotStarted {
        /// The binary.
        bin: std::path::PathBuf,
        /// The OS error.
        source: std::io::Error,
    },
    /// git started and ran past its bound; the world is unknown until read back.
    #[error("`{argv:?}` did not finish within {after_millis} ms and was stopped")]
    Timeout {
        /// The invocation.
        argv: Vec<String>,
        /// The bound.
        after_millis: u64,
    },
    /// git started and its exit could not be read; the world is unknown until read back.
    #[error("lost track of `{argv:?}` after starting it: {source}")]
    Lost {
        /// The invocation.
        argv: Vec<String>,
        /// The OS error.
        source: std::io::Error,
    },
    /// git ran and exited non-zero (or by a signal).
    #[error("`{argv:?}` exited with {status:?}")]
    Exited {
        /// The invocation.
        argv: Vec<String>,
        /// The status; `None` for a signal.
        status: Option<i32>,
        /// git's stderr, raw.
        stderr: Vec<u8>,
        /// git's stdout, raw.
        stdout: Vec<u8>,
    },
    /// The dry run exited zero and wrote on stdout, a form it was never measured to have: its
    /// count is not read.
    #[error("`{argv:?}` wrote on stdout, which is not how it was measured to report")]
    UnexpectedOutput {
        /// The invocation.
        argv: Vec<String>,
        /// What it wrote, raw.
        stdout: Vec<u8>,
    },
}

/// What a clean `git worktree prune --verbose` wrote: git's verbose registration lines are on
/// stderr and stdout is expected empty (measured, git 2.47.3); both are kept and quoted inert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PruneOutput {
    /// git's stdout, raw.
    pub stdout: Vec<u8>,
    /// git's stderr, raw.
    pub stderr: Vec<u8>,
}

/// Port: pruning stale worktree registrations (`ADR-0056`) — the program's fourth git write and
/// the only one that deletes admin-dir entries. `Send + Sync` and `&self`-only, like
/// [`WorktreeRemover`].
pub trait WorktreePruner: Send + Sync {
    /// `git -C <root> worktree prune --dry-run --expire now --verbose`: how many registrations git
    /// itself would prune now. The count is the number of non-empty lines of **stderr** (counted,
    /// never classified); a non-empty stdout is an unknown output form,
    /// [`WorktreePruneError::UnexpectedOutput`], never read as zero. Read-only.
    ///
    /// # Errors
    ///
    /// See [`WorktreePruneError`]; a failed dry run proves nothing.
    fn would_prune(&self, root: &std::path::Path) -> Result<usize, WorktreePruneError>;

    /// `git -C <root> worktree prune --expire now --verbose`. Only a
    /// [`crate::prune::ConfirmedPrune`] reaches it.
    ///
    /// # Errors
    ///
    /// See [`WorktreePruneError`]; every failed or unread result is followed by the caller's
    /// read-back.
    fn prune(
        &self,
        confirmed: &crate::prune::ConfirmedPrune,
    ) -> Result<PruneOutput, WorktreePruneError>;
}

/// Port: creating a worktree with `git worktree add` — the write that runs the repository's own
/// hooks (`ADR-0042`). One call, one git process; it reads nothing back.
///
/// `Send + Sync` and `&self`-only, matching [`WorktreeRemover`].
pub trait WorktreeCreator: Send + Sync {
    /// Runs the one `git worktree add` `creation` describes, with the user's hooks enabled.
    /// A non-zero exit is a [`crate::worktree_create::GitRun`], not an error: a hook's failure
    /// leaves a created worktree behind, and only a read can say so.
    ///
    /// # Errors
    ///
    /// [`WorktreeCreateError`]. Only `NotStarted` says git's process never existed, and even
    /// then the caller re-reads the world before it says what is there (`ADR-0042`'s outcome
    /// rule); after `Timeout` or `Lost` git did start, its process group was killed, and the
    /// folder and branch may exist.
    fn create(
        &self,
        creation: &crate::worktree_create::WorktreeCreation,
    ) -> Result<crate::worktree_create::GitRun, WorktreeCreateError>;

    /// [`Self::create`] that gives up when `cancel` is requested (`ADR-0057`, a Spell's
    /// `worktree.add` Step only): git's process group is killed and reaped and the answer is
    /// [`WorktreeCreateError::Stopped`]; the caller then reads the world back as for a timeout.
    /// The default runs [`Self::create`] unless the request is already set: an adapter whose
    /// write cannot be interrupted midway (a scripted one) needs no more.
    ///
    /// # Errors
    ///
    /// As [`Self::create`], and `Stopped` after a requested stop.
    fn create_stoppable(
        &self,
        creation: &crate::worktree_create::WorktreeCreation,
        cancel: &CancelRequest,
    ) -> Result<crate::worktree_create::GitRun, WorktreeCreateError> {
        if cancel.is_requested() {
            return Err(WorktreeCreateError::Stopped { argv: Vec::new() });
        }
        self.create(creation)
    }
}

/// A flag one thread raises to ask another to stop what it is doing (ADR-0057). Not a door: it is
/// never persisted or sent over a wire.
#[derive(Debug, Clone, Default)]
pub struct CancelRequest(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl CancelRequest {
    /// A request nobody has made.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks for the stop; every clone sees it.
    pub fn request(&self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the stop was asked for.
    #[must_use]
    pub fn is_requested(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// Why a creation returned no exit: whether git ever ran is the structural split.
#[derive(Debug, thiserror::Error)]
pub enum WorktreeCreateError {
    /// `Command::spawn` failed: no git process was started.
    #[error("could not start {}: {source}", bin.display())]
    NotStarted {
        /// The git binary.
        bin: PathBuf,
        /// The spawn error.
        #[source]
        source: std::io::Error,
    },
    /// git ran past the bound; its group was killed and reaped.
    #[error("{argv:?} did not finish within {after_millis} ms and was stopped")]
    Timeout {
        /// The argv, for the report.
        argv: Vec<String>,
        /// The bound.
        after_millis: u64,
    },
    /// git started, then its exit could not be read (`try_wait` failed — e.g. `ECHILD` under an
    /// inherited `SIGCHLD = SIG_IGN`); its group was killed and reaped best-effort.
    #[error("lost track of {argv:?} after starting it: {source}")]
    Lost {
        /// The argv, for the report.
        argv: Vec<String>,
        /// The `try_wait` error.
        #[source]
        source: std::io::Error,
    },
    /// A Spell's cancel request stopped git; its group was killed and reaped (`ADR-0057`).
    #[error("{argv:?} was stopped on request; its process group was killed and reaped")]
    Stopped {
        /// The argv, for the report (empty when the request preceded the process).
        argv: Vec<String>,
    },
    /// git exited — its status is known — and what it and its hooks wrote could not be read
    /// afterwards (`ADR-0044`): nothing was stopped, and only a read of the world says what is
    /// there.
    #[error("{argv:?} exited, and what it wrote could not be read: {source}")]
    Unread {
        /// The argv, for the report.
        argv: Vec<String>,
        /// The exit code; `None` when a signal ended git.
        code: Option<i32>,
        /// The read error.
        #[source]
        source: std::io::Error,
    },
}

/// Port: deleting one local branch with `git branch -D` — agentlemancer's third git write
/// (`ADR-0043`). Only a [`crate::worktree_remove::BranchDeletion`] reaches it, which only Rule Rw
/// mints from a proven-merged verdict; never `-d`, never a remote branch.
///
/// `Send + Sync` and `&self`-only, matching [`WorktreeRemover`].
pub trait BranchDeleter: Send + Sync {
    /// Runs `git -C <root> branch -D <branch>`. A non-zero exit is a
    /// [`crate::worktree_create::GitRun`], not an error: only a read can say what is there.
    ///
    /// # Errors
    ///
    /// [`BranchDeleteError`]: whether git ever ran. The caller reads the branch back after
    /// every result that is not a clean exit (`ADR-0042`'s outcome rule).
    fn delete(
        &self,
        deletion: &crate::worktree_remove::BranchDeletion,
    ) -> Result<crate::worktree_create::GitRun, BranchDeleteError>;
}

/// Why a branch deletion returned no exit: whether git ever ran is the structural split.
#[derive(Debug, thiserror::Error)]
pub enum BranchDeleteError {
    /// `Command::spawn` failed: no git process was started.
    #[error("could not start {}: {source}", bin.display())]
    NotStarted {
        /// The git binary.
        bin: PathBuf,
        /// The spawn error.
        #[source]
        source: std::io::Error,
    },
    /// git ran past the bound; its group was killed and reaped.
    #[error("{argv:?} did not finish within {after_millis} ms and was stopped")]
    Timeout {
        /// The argv, for the report.
        argv: Vec<String>,
        /// The bound.
        after_millis: u64,
    },
    /// git started, then its exit could not be read; its group was killed and reaped
    /// best-effort.
    #[error("lost track of {argv:?} after starting it: {source}")]
    Lost {
        /// The argv, for the report.
        argv: Vec<String>,
        /// The `try_wait` error.
        #[source]
        source: std::io::Error,
    },
}

#[cfg(test)]
mod tests {
    use super::{
        ActivityHint, Argv, ArrivalGesture, Evidence, HarnessAdapter, HarnessObservation,
        HarnessReach, InstallPlan, IntegrationError, Mux, MuxError, Pid, PlannedWrite,
        ProcessInspectError, ProcessInspector, RenameError, SessionSignal, SignalSource,
        SplitPercent, SummonPrompt, TtyName,
    };
    use crate::domain::{CardId, HarnessKind, SessionId, Timestamp};
    use std::io;
    use std::path::PathBuf;

    fn io_error() -> io::Error {
        io::Error::new(io::ErrorKind::NotFound, "no such file or directory")
    }

    fn observation(reach: HarnessReach, signals: Vec<SessionSignal>) -> HarnessObservation {
        HarnessObservation {
            harness: HarnessKind::ClaudeCode,
            at: Timestamp::new(1_700_000_000_000),
            reach,
            sessions: Vec::new(),
            signals,
            skipped: Vec::new(),
            lineage: Vec::new(),
            non_sessions: Vec::new(),
        }
    }

    fn signal(session: &str, source: SignalSource, evidence: Evidence) -> SessionSignal {
        SessionSignal {
            session: SessionId::new(session.to_owned()),
            source,
            observed_at: Some(Timestamp::new(1_700_000_000_000)),
            evidence,
        }
    }

    #[test]
    fn argv_puts_the_program_first_and_keeps_both_parts_verbatim() {
        let argv = Argv::new(
            "claude".to_owned(),
            vec!["--resume".to_owned(), " odd id ".to_owned()],
        );

        assert_eq!(argv.harness(), "claude");
        assert_eq!(argv.args(), ["--resume".to_owned(), " odd id ".to_owned()]);
        assert_eq!(
            argv.to_vec(),
            vec![
                "claude".to_owned(),
                "--resume".to_owned(),
                " odd id ".to_owned()
            ],
            "the spawn form is program-first, with arguments untouched"
        );
    }

    #[test]
    fn argv_of_a_bare_program_is_still_non_empty() {
        // Non-emptiness is the whole point of the type: there is no way to build an argv
        // with nothing to exec.
        let argv = Argv::new("opencode".to_owned(), Vec::new());

        assert!(argv.args().is_empty(), "expected an empty result");
        assert_eq!(argv.to_vec(), vec!["opencode".to_owned()]);
    }

    #[test]
    fn tty_names_are_verbatim_so_two_spellings_are_two_ttys() {
        let short = TtyName::new("ttys004".to_owned());
        let long = TtyName::new("/dev/ttys004".to_owned());

        assert_eq!(short.as_str(), "ttys004");
        assert_ne!(
            short, long,
            "no normalization here: the adapter that knows the platform spells it once"
        );
    }

    #[test]
    fn pids_round_trip_and_are_distinct_identities() {
        assert_eq!(Pid::new(4321).as_u32(), 4321);
        assert_ne!(Pid::new(1), Pid::new(2));
    }

    #[test]
    fn an_unreadable_program_store_is_distinguishable_from_an_empty_one() {
        // Both observations hold zero Sessions; only one of them *claims* the harness has
        // none. Conflating these would turn a locked database into a screen of Dead cards.
        let read = observation(HarnessReach::Read, Vec::new());
        let unreadable = observation(
            HarnessReach::Unreadable {
                path: PathBuf::from("/home/u/.claude"),
                expected: "a readable session directory".to_owned(),
                found: "permission denied".to_owned(),
            },
            Vec::new(),
        );
        let absent = observation(
            HarnessReach::Absent {
                path: PathBuf::from("/home/u/.claude"),
            },
            Vec::new(),
        );

        assert!(
            read.sessions.is_empty(),
            "expected `read.sessions` to be empty, got {:?}",
            read.sessions
        );
        assert!(
            unreadable.sessions.is_empty(),
            "expected `unreadable.sessions` to be empty, got {:?}",
            unreadable.sessions
        );
        assert_ne!(read, unreadable);
        assert_ne!(read, absent);
        assert_ne!(absent, unreadable);

        for obs in [read, absent, unreadable] {
            // Exhaustive, no `_` arm: a new reach forces every weighing site to decide
            // whether an empty listing may be believed.
            let believable = match &obs.reach {
                HarnessReach::Read => true,
                HarnessReach::Absent { path } => {
                    assert!(
                        !path.as_os_str().is_empty(),
                        "absence names where we looked"
                    );
                    true
                }
                HarnessReach::Unreadable {
                    path,
                    expected,
                    found,
                } => {
                    assert!(!path.as_os_str().is_empty());
                    assert!(!expected.is_empty(), "`expected` must not be empty");
                    assert!(!found.is_empty(), "`found` must not be empty");
                    false
                }
            };
            assert_eq!(
                believable,
                !matches!(obs.reach, HarnessReach::Unreadable { .. })
            );
        }
    }

    #[test]
    fn contradictory_signals_for_one_session_are_all_recorded() {
        // A stale status file naming a dead pid, next to a fresh transcript touch. The port
        // reports both; picking a winner is reconcile's job, where the most context is.
        let obs = observation(
            HarnessReach::Read,
            vec![
                signal(
                    "s1",
                    SignalSource::StatusFile,
                    Evidence::Process { pid: Pid::new(99) },
                ),
                signal("s1", SignalSource::Transcript, Evidence::Touched),
                signal(
                    "s1",
                    SignalSource::SessionStore,
                    Evidence::Activity(ActivityHint::AtPrompt),
                ),
            ],
        );

        assert_eq!(obs.signals.len(), 3);
        let sources: Vec<SignalSource> = obs.signals.iter().map(|s| s.source).collect();
        assert_eq!(
            sources,
            vec![
                SignalSource::StatusFile,
                SignalSource::Transcript,
                SignalSource::SessionStore
            ],
            "read order is preserved; independence is countable by source"
        );
    }

    #[test]
    fn a_signal_with_no_trustworthy_stamp_records_the_absence() {
        let unstamped = SessionSignal {
            session: SessionId::new("s1".to_owned()),
            source: SignalSource::Transcript,
            observed_at: None,
            evidence: Evidence::Touched,
        };

        assert_eq!(
            unstamped.observed_at, None,
            "no clock is substituted for a missing stamp"
        );
    }

    #[test]
    fn an_unrecognized_activity_value_is_kept_verbatim_instead_of_mapped() {
        let hint = ActivityHint::Unrecognized {
            found: "compacting".to_owned(),
        };

        // Exhaustive, no `_` arm: a new hint must be weighed everywhere, not defaulted.
        let recognized = match &hint {
            ActivityHint::Working | ActivityHint::NeedsAttention | ActivityHint::AtPrompt => true,
            ActivityHint::Unrecognized { found } => {
                assert_eq!(found, "compacting", "the report names the value to teach");
                false
            }
        };
        assert!(!recognized);
    }

    #[test]
    fn a_program_observation_qualifies_its_signals_with_its_own_program() {
        let obs = observation(
            HarnessReach::Read,
            vec![signal(
                "shared-id",
                SignalSource::Transcript,
                Evidence::Touched,
            )],
        );
        let session = SessionId::new("shared-id".to_owned());

        assert_eq!(
            obs.card_id(&session),
            CardId {
                harness: HarnessKind::ClaudeCode,
                session: session.clone(),
            }
        );
        assert_ne!(
            obs.card_id(&session),
            CardId {
                harness: HarnessKind::Opencode,
                session,
            },
            "session ids collide across programs; the enclosing observation disambiguates"
        );
    }

    #[test]
    fn an_install_plan_with_no_writes_means_already_installed() {
        let installed = InstallPlan {
            harness: HarnessKind::ClaudeCode,
            writes: Vec::new(),
        };
        let pending = InstallPlan {
            harness: HarnessKind::ClaudeCode,
            writes: vec![PlannedWrite {
                path: PathBuf::from("/home/u/.claude/settings.json"),
                before: Some("{}".to_owned()),
                after: "{\"hooks\":{}}".to_owned(),
            }],
        };

        assert!(installed.is_already_installed());
        assert!(!pending.is_already_installed());
    }

    #[test]
    fn a_planned_write_records_absence_of_a_prior_file_distinctly() {
        let fresh = PlannedWrite {
            path: PathBuf::from("/home/u/.config/opencode/plugins/agentlemancer.js"),
            before: None,
            after: "export const agentlemancer = {};".to_owned(),
        };
        let overwrite = PlannedWrite {
            before: Some(String::new()),
            ..fresh.clone()
        };

        assert_ne!(
            fresh, overwrite,
            "\"did not exist\" and \"existed and was empty\" are different drift baselines"
        );
    }

    #[test]
    fn mux_error_retriability_is_structural() {
        let errors = [
            MuxError::Unavailable {
                bin: PathBuf::from("/usr/bin/wezterm"),
                source: io_error(),
            },
            MuxError::Timeout {
                argv: vec!["cli".to_owned(), "list".to_owned()],
                after_millis: 2_000,
            },
            MuxError::CommandFailed {
                argv: vec!["cli".to_owned(), "activate-pane".to_owned()],
                stderr: "no such pane".to_owned(),
            },
            MuxError::Unparseable {
                argv: vec!["cli".to_owned(), "list".to_owned()],
                expected: "a JSON array of panes".to_owned(),
                found: "not json".to_owned(),
            },
            MuxError::MoveTargetUnresolved {
                expected: "$WEZTERM_PANE naming the necromancer's own pane".to_owned(),
                found: "not set".to_owned(),
            },
            MuxError::MoveWithinOneTab {
                pane: 12,
                tab: 3,
                remedy: "Jump to it instead".to_owned(),
            },
            MuxError::BanishFailedAfterArrival {
                newcomer: 12,
                occupant: 7,
                reason: "wezterm refused the move".to_owned(),
            },
            MuxError::ArrivedButNotActivated {
                newcomer: 12,
                reason: "wezterm refused the activation".to_owned(),
            },
            MuxError::ArgvUnquotable {
                expected: "every word to be spellable inside single quotes".to_owned(),
                found: "the word `a'b` holds a single quote".to_owned(),
            },
        ];

        for error in errors {
            // Exhaustive, no `_` arm: adding a variant fails to compile until its
            // retriability is decided here.
            let expected = match &error {
                MuxError::Unavailable { .. } | MuxError::Timeout { .. } => true,
                MuxError::CommandFailed { .. }
                | MuxError::Unparseable { .. }
                | MuxError::MoveTargetUnresolved { .. }
                | MuxError::MoveWithinOneTab { .. }
                | MuxError::BanishFailedAfterArrival { .. }
                | MuxError::ArrivedButNotActivated { .. }
                | MuxError::ArgvUnquotable { .. } => false,
            };
            assert_eq!(error.retriable(), expected, "{error}");
        }
    }

    #[test]
    fn the_cast_gestures_orphan_remedy_never_names_the_portal() {
        // `ADR-0017`, B4. The rotation choreography is shared by the Portal and by a cast, and
        // must stay shared — but its orphan-guard remedy is composed *inside* it, and QA saw a
        // cast user told their pane was "already in the Portal's own tab" in a playground with no
        // Portal designated at all. The sentence is the caller's, exhaustively.
        for gesture in [ArrivalGesture::Portal, ArrivalGesture::Cast] {
            let remedy = gesture.already_in_destination_tab();
            assert!(
                remedy.contains("Jump to it instead"),
                "every gesture offers the one remedy that works: {remedy}"
            );
            match gesture {
                ArrivalGesture::Portal => assert!(remedy.contains("Portal"), "{remedy}"),
                ArrivalGesture::Cast => assert!(
                    !remedy.contains("Portal"),
                    "a cast must never name a mechanism the user did not use: {remedy}"
                ),
            }
        }
    }

    #[test]
    fn banish_failed_after_arrival_names_both_panes_and_is_never_the_portal_gone_case() {
        // FIX 1: this variant exists so that a failure in the banish half of a Portal
        // rotation can never be spelled the same way as "nothing was attempted" — the two must
        // be structurally distinct, not distinguished by message text.
        let error = MuxError::BanishFailedAfterArrival {
            newcomer: 12,
            occupant: 7,
            reason: "wezterm refused the move".to_owned(),
        };
        let message = error.to_string();

        assert!(message.contains("pane 12"), "{message}");
        assert!(message.contains("pane 7"), "{message}");
        assert!(message.contains("landed"), "{message}");
        assert_ne!(
            std::mem::discriminant(&error),
            std::mem::discriminant(&MuxError::MoveTargetUnresolved {
                expected: String::new(),
                found: String::new(),
            }),
        );
    }

    #[test]
    fn the_within_one_tab_refusal_says_nothing_was_attempted_and_names_the_remedy() {
        // The orphaning hazard (portal_pane_mechanics.rs Q5b) is the one where "we tried and it
        // failed" would be a lie: wezterm tears the pane out of its tab as a side effect of the
        // failed attempt, so this error exists precisely to say the attempt never happened.
        let error = MuxError::MoveWithinOneTab {
            pane: 12,
            tab: 3,
            remedy: "it is already in the Portal's own tab; Jump to it instead".to_owned(),
        };
        let message = error.to_string();

        assert!(message.contains("pane 12"), "{message}");
        assert!(message.contains("tab 3"), "{message}");
        assert!(message.contains("nothing was attempted"), "{message}");
        assert!(message.contains("Jump to it instead"), "{message}");
    }

    #[test]
    fn mux_error_display_carries_position_expected_and_found() {
        let unavailable = MuxError::Unavailable {
            bin: PathBuf::from("/opt/wezterm"),
            source: io_error(),
        };
        let timeout = MuxError::Timeout {
            argv: vec!["cli".to_owned(), "list".to_owned()],
            after_millis: 1_500,
        };
        let failed = MuxError::CommandFailed {
            argv: vec!["cli".to_owned(), "activate-pane".to_owned()],
            stderr: "pane 7 not found".to_owned(),
        };
        let unparseable = MuxError::Unparseable {
            argv: vec!["cli".to_owned(), "list".to_owned()],
            expected: "a JSON array of panes".to_owned(),
            found: "<html>error</html>".to_owned(),
        };

        let message = unavailable.to_string();
        assert!(message.contains("/opt/wezterm"), "{message}");
        assert!(message.contains("no such file or directory"), "{message}");

        let message = timeout.to_string();
        assert!(message.contains("list"), "{message}");
        assert!(message.contains("1500"), "{message}");

        let message = failed.to_string();
        assert!(message.contains("activate-pane"), "{message}");
        assert!(message.contains("pane 7 not found"), "{message}");

        let message = unparseable.to_string();
        assert!(message.contains("list"), "position: {message}");
        assert!(message.contains("a JSON array of panes"), "{message}");
        assert!(message.contains("<html>error</html>"), "{message}");
    }

    #[test]
    fn process_inspect_error_retriability_is_structural() {
        let errors = [
            ProcessInspectError::Unavailable {
                bin: PathBuf::from("/bin/ps"),
                source: io_error(),
            },
            ProcessInspectError::Timeout {
                argv: vec!["ps".to_owned(), "-t".to_owned()],
                after_millis: 500,
            },
            ProcessInspectError::CommandFailed {
                argv: vec!["ps".to_owned(), "-t".to_owned()],
                stderr: "illegal option".to_owned(),
            },
            ProcessInspectError::Unparseable {
                tty: TtyName::new("ttys004".to_owned()),
                expected: "pid tty command per line".to_owned(),
                found: "a banner".to_owned(),
            },
            ProcessInspectError::UnparseableListing {
                expected: "tty pid command per line".to_owned(),
                found: "a banner".to_owned(),
            },
        ];

        for error in errors {
            let expected = match &error {
                ProcessInspectError::Unavailable { .. } | ProcessInspectError::Timeout { .. } => {
                    true
                }
                ProcessInspectError::CommandFailed { .. }
                | ProcessInspectError::Unparseable { .. }
                | ProcessInspectError::UnparseableListing { .. } => false,
            };
            assert_eq!(error.retriable(), expected, "{error}");
        }
    }

    #[test]
    fn process_inspect_error_display_names_the_tty_expected_and_found() {
        let unparseable = ProcessInspectError::Unparseable {
            tty: TtyName::new("/dev/ttys004".to_owned()),
            expected: "pid tty command per line".to_owned(),
            found: "ps: no such tty".to_owned(),
        };

        let message = unparseable.to_string();
        assert!(message.contains("/dev/ttys004"), "position: {message}");
        assert!(message.contains("pid tty command per line"), "{message}");
        assert!(message.contains("ps: no such tty"), "{message}");
    }

    #[test]
    fn rename_error_retriability_is_structural() {
        let errors = [
            RenameError::Unsupported {
                harness: HarnessKind::ClaudeCode,
            },
            RenameError::UnknownSession {
                harness: HarnessKind::Opencode,
                session: SessionId::new("gone".to_owned()),
            },
            RenameError::Locked {
                path: PathBuf::from("/home/u/.local/share/opencode/db"),
                detail: "database is locked".to_owned(),
            },
            RenameError::Io {
                path: PathBuf::from("/home/u/.local/share/opencode/db"),
                source: io_error(),
            },
            RenameError::Unexpected {
                path: PathBuf::from("/home/u/.local/share/opencode/db"),
                expected: "a session table with a title column".to_owned(),
                found: "no such table".to_owned(),
            },
            RenameError::NotYetImplemented {
                harness: HarnessKind::Opencode,
            },
        ];

        for error in errors {
            let expected = match &error {
                RenameError::Locked { .. } | RenameError::Io { .. } => true,
                RenameError::Unsupported { .. }
                | RenameError::UnknownSession { .. }
                | RenameError::Unexpected { .. }
                | RenameError::NotYetImplemented { .. } => false,
            };
            assert_eq!(error.retriable(), expected, "{error}");
        }
    }

    #[test]
    fn rename_error_display_names_the_program_session_and_position() {
        let unsupported = RenameError::Unsupported {
            harness: HarnessKind::ClaudeCode,
        };
        let unknown = RenameError::UnknownSession {
            harness: HarnessKind::Opencode,
            session: SessionId::new("ses_abc".to_owned()),
        };
        let unexpected = RenameError::Unexpected {
            path: PathBuf::from("/home/u/db"),
            expected: "a session table".to_owned(),
            found: "no such table".to_owned(),
        };
        let not_yet_implemented = RenameError::NotYetImplemented {
            harness: HarnessKind::Opencode,
        };

        let message = unsupported.to_string();
        assert!(message.contains("claude-code"), "{message}");
        assert!(
            message.contains("alias"),
            "the user must learn the alias still applies: {message}"
        );

        let message = unknown.to_string();
        assert!(message.contains("ses_abc"), "{message}");
        assert!(message.contains("opencode"), "{message}");

        let message = unexpected.to_string();
        assert!(message.contains("/home/u/db"), "position: {message}");
        assert!(message.contains("a session table"), "{message}");
        assert!(message.contains("no such table"), "{message}");

        let message = not_yet_implemented.to_string();
        assert!(message.contains("opencode"), "{message}");
        assert!(
            message.contains("not implemented"),
            "the deferral must be honest about whose gap this is: {message}"
        );
        assert!(
            !message.contains("no native rename"),
            "opencode does have one; that claim belongs to Unsupported only: {message}"
        );
        assert!(
            message.contains("alias"),
            "the user must learn the alias still applies: {message}"
        );
    }

    #[test]
    fn integration_error_retriability_is_structural() {
        let errors = [
            IntegrationError::ConfigUnparseable {
                path: PathBuf::from("/home/u/.claude/settings.json"),
                expected: "a JSON object".to_owned(),
                found: "trailing comma at line 4".to_owned(),
            },
            IntegrationError::ConfigUnexpected {
                path: PathBuf::from("/home/u/.claude/settings.json"),
                expected: "no foreign SessionStart hook".to_owned(),
                found: "a hook from another tool".to_owned(),
            },
            IntegrationError::PlanStale {
                path: PathBuf::from("/home/u/.claude/settings.json"),
                expected: "{}".to_owned(),
                found: "{\"hooks\":{}}".to_owned(),
            },
            IntegrationError::Io {
                path: PathBuf::from("/home/u/.claude/settings.json"),
                source: io_error(),
            },
            IntegrationError::ProgramMismatch {
                expected: HarnessKind::ClaudeCode,
                found: HarnessKind::Opencode,
            },
        ];

        for error in errors {
            let expected = match &error {
                IntegrationError::Io { .. } => true,
                IntegrationError::ConfigUnparseable { .. }
                | IntegrationError::ConfigUnexpected { .. }
                | IntegrationError::PlanStale { .. }
                | IntegrationError::ProgramMismatch { .. } => false,
            };
            assert_eq!(error.retriable(), expected, "{error}");
        }
    }

    #[test]
    fn integration_error_display_carries_position_expected_found_and_that_nothing_was_written() {
        let unparseable = IntegrationError::ConfigUnparseable {
            path: PathBuf::from("/home/u/.claude/settings.json"),
            expected: "a JSON object".to_owned(),
            found: "trailing comma at line 4".to_owned(),
        };
        let stale = IntegrationError::PlanStale {
            path: PathBuf::from("/home/u/.claude/settings.json"),
            expected: "{}".to_owned(),
            found: "{\"hooks\":{}}".to_owned(),
        };
        let mismatch = IntegrationError::ProgramMismatch {
            expected: HarnessKind::ClaudeCode,
            found: HarnessKind::Opencode,
        };

        let message = unparseable.to_string();
        assert!(message.contains("settings.json"), "position: {message}");
        assert!(message.contains("a JSON object"), "{message}");
        assert!(message.contains("trailing comma at line 4"), "{message}");
        assert!(
            message.contains("nothing was written"),
            "abort-untouched must be stated, not assumed: {message}"
        );

        let message = stale.to_string();
        assert!(message.contains("re-run install"), "remedy: {message}");
        assert!(message.contains("nothing was written"), "{message}");

        let message = mismatch.to_string();
        assert!(message.contains("claude-code"), "{message}");
        assert!(message.contains("opencode"), "{message}");
    }

    #[test]
    fn every_error_exposes_its_source_chain_where_it_wraps_one() {
        use std::error::Error as _;

        let mux = MuxError::Unavailable {
            bin: PathBuf::from("/usr/bin/wezterm"),
            source: io_error(),
        };
        let inspect = ProcessInspectError::Unavailable {
            bin: PathBuf::from("/bin/ps"),
            source: io_error(),
        };
        let rename = RenameError::Io {
            path: PathBuf::from("/home/u/db"),
            source: io_error(),
        };
        let integration = IntegrationError::Io {
            path: PathBuf::from("/home/u/.claude/settings.json"),
            source: io_error(),
        };

        assert!(mux.source().is_some());
        assert!(inspect.source().is_some());
        assert!(rename.source().is_some());
        assert!(integration.source().is_some());
        assert!(
            MuxError::Timeout {
                argv: Vec::new(),
                after_millis: 1,
            }
            .source()
            .is_none(),
            "a variant that wraps nothing must not invent a cause"
        );
    }

    #[test]
    fn the_ports_are_object_safe_and_shareable_across_the_loop_threads() {
        // Naming `dyn Port` at all proves object safety; the bound proves the poll,
        // watcher, and action paths can share one instance without interior mutability
        // at the seam.
        fn assert_shareable<T: Send + Sync + ?Sized>() {}

        assert_shareable::<dyn Mux>();
        assert_shareable::<dyn ProcessInspector>();
        assert_shareable::<dyn HarnessAdapter>();
        assert_shareable::<Box<dyn Mux>>();
        assert_shareable::<Box<dyn ProcessInspector>>();
        assert_shareable::<Box<dyn HarnessAdapter>>();
    }

    #[test]
    fn a_signalled_remover_is_terminal_and_speaks_its_own_words_never_stderr() {
        use crate::lexicon::Words;
        let signalled = super::WorktreeRemoveError::Signaled {
            argv: vec!["worktree".to_owned(), "remove".to_owned()],
            signal: Some(15),
        };
        assert!(!signalled.retriable());
        for words in [Words::Necromancer, Words::Plain] {
            assert!(signalled.full_in(words).contains("was ended by signal 15"));
        }
        let unnumbered = super::WorktreeRemoveError::Signaled {
            argv: Vec::new(),
            signal: None,
        };
        assert!(
            unnumbered
                .full_in(Words::Plain)
                .contains("was ended by a signal before it finished")
        );
        assert_eq!(
            signalled.compact_in(Words::Plain),
            "git was ended by a signal"
        );
    }

    #[test]
    fn a_summon_prompt_is_non_empty_and_nul_free_and_keeps_its_bytes() {
        assert_eq!(SummonPrompt::new(String::new()), None);
        assert_eq!(SummonPrompt::new("a\0b".to_owned()), None);
        let text = "--print it's $x;\n`y`";
        assert_eq!(
            SummonPrompt::new(text.to_owned())
                .as_ref()
                .map(SummonPrompt::as_str),
            Some(text)
        );
    }

    #[test]
    fn a_split_share_is_ten_to_ninety_per_cent() {
        for refused in [0, 9, 91, 100, 255] {
            assert_eq!(SplitPercent::new(refused), None, "{refused}");
        }
        for accepted in [10, 50, 90] {
            assert_eq!(
                SplitPercent::new(accepted).map(SplitPercent::get),
                Some(accepted)
            );
        }
    }
}
